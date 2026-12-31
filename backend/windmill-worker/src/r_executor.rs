use std::{
    collections::{BTreeMap, HashMap},
    process::Stdio,
};

use itertools::Itertools;
use tokio::{
    fs::{self, File},
    io::AsyncWriteExt,
    process::Command,
};
use uuid::Uuid;
use windmill_common::{
    client::AuthedClient,
    error::Error,
    jobs::JobKind,
    sensitive_log_masks,
    utils::calculate_hash,
    worker::{write_file, Connection, RlangAnnotations},
    workspace_dependencies::clean_lock_from_annotations,
};
use windmill_parser::Arg;
use windmill_queue::{append_logs, CanceledBy, MiniPulledJob};

use crate::{
    check_no_network_jailed,
    common::{
        build_command_with_isolation, create_args_and_out_file, get_reserved_variables,
        read_regular_file, read_result, resolve_nsjail_tmp_mount_block, script_envars,
        script_overrides, start_child_process, JobStagingDir, OccupancyMetrics, DEV_CONF_NSJAIL,
    },
    get_proxy_envs_for_lang, get_run_proxy_envs,
    handle_child::{self},
    is_sandboxing_enabled, nsjail_clone_newnet, read_ee_registry_with_workspace_override,
    universal_pkg_installer::{
        par_install_language_dependencies_seq, DependencyGraph, InstallDeps, RequiredDependency,
    },
    CRAN_REPO_URL, DISABLE_NUSER, HOME_ENV, NSJAIL_AVAILABLE, NSJAIL_PATH, PATH_ENV, PROXY_ENVS,
    R_CACHE_DIR, TRACING_PROXY_CA_CERT_PATH, WIN_ENVS,
};
use windmill_common::scripts::ScriptLang;

lazy_static::lazy_static! {
    static ref RSCRIPT_PATH: String = std::env::var("RSCRIPT_PATH").unwrap_or_else(|_| "/usr/bin/Rscript".to_string());
    static ref R_CONCURRENT_DOWNLOADS: usize = std::env::var("R_CONCURRENT_DOWNLOADS").ok().map(|flag| flag.parse().unwrap_or(5)).unwrap_or(5);
    static ref R_PROXY_ENVS: Vec<(String, String)> = {
        PROXY_ENVS
            .clone()
            .into_iter()
            .map(|(k, v)| (k.to_lowercase(), v))
            .collect()
    };
}

const DEFAULT_CRAN_REPO_URL: &str = "https://cloud.r-project.org";
const R_LIBS_SEPARATOR: &str = if cfg!(windows) { ";" } else { ":" };

/// Bumped whenever the shape of an installed-package directory or its instance-cache tarball
/// changes, or what a build is keyed by, so entries written under an earlier rule are never
/// found or reused.
const CACHE_LAYOUT_VERSION: &str = "v3";

/// A repository URL without its credentials or trailing slash, so a rotated mirror password or
/// a stray slash does not change the key it feeds.
fn normalize_repo_url(url: &str) -> String {
    let url = match url::Url::parse(url) {
        Ok(mut parsed) => {
            let _ = parsed.set_username("");
            let _ = parsed.set_password(None);
            parsed.to_string()
        }
        Err(_) => url.to_string(),
    };
    url.trim_end_matches('/').to_string()
}

/// The key of one package build in the directories and archives every workspace shares. It
/// names the package and, for it and each package it is built against, the version and the
/// repository it comes from: a build compiles against and loads those packages, so two locks
/// share a build only when all of them match. Builds made inside the install sandbox and builds
/// made without it never share a key.
fn package_build_key<'a>(
    built_from: impl IntoIterator<Item = (&'a str, &'a str, String)>,
    sandboxed: bool,
) -> String {
    let mut entries = built_from
        .into_iter()
        .map(|(name, version, repo)| format!("{name}@{version} {}", normalize_repo_url(&repo)))
        .collect_vec();
    entries.sort();
    entries.dedup();
    let isolation = if sandboxed {
        "sandboxed"
    } else {
        "unsandboxed"
    };
    format!("{isolation}-{}", calculate_hash(&entries.join("\n")))
}

/// Every package `root` is built against, through the lock's own dependency fields, as indexes
/// into `packages`. Dependencies the lock does not hold (base packages) are left out.
fn build_closure(packages: &[RenvPackage], root: usize) -> Vec<usize> {
    let index: HashMap<&str, usize> = packages
        .iter()
        .enumerate()
        .map(|(i, p)| (p.name.as_str(), i))
        .collect();
    let mut seen = std::collections::BTreeSet::new();
    let mut queue = vec![root];
    while let Some(i) = queue.pop() {
        for dep in &packages[i].dependencies {
            if let Some(&j) = index.get(dep.as_str()) {
                if j != root && seen.insert(j) {
                    queue.push(j);
                }
            }
        }
    }
    seen.into_iter().collect()
}

/// The packages a lock record names as dependencies: Depends, Imports, LinkingTo and renv's
/// Requirements, as names.
fn record_dependencies(pkg: &serde_json::Value) -> Vec<String> {
    let mut deps = vec![];
    for f in ["Depends", "Imports", "LinkingTo", "Requirements"] {
        let entries = match pkg.get(f) {
            Some(serde_json::Value::Array(a)) => a
                .iter()
                .filter_map(|v| v.as_str().map(str::to_string))
                .collect_vec(),
            Some(serde_json::Value::String(s)) => s.split(',').map(str::to_string).collect(),
            _ => vec![],
        };
        deps.extend(entries.iter().filter_map(|e| {
            e.split(|c: char| c.is_whitespace() || c == '(')
                .find(|s| !s.is_empty())
                .map(str::to_string)
        }));
    }
    deps.retain(|d| d != "R");
    deps.sort();
    deps.dedup();
    deps
}

/// The CRAN mirror configured for this workspace (or instance), if any.
///
/// renv echoes the full repository URL when a download fails, so credentials in it are
/// registered with the job's log masks before any R process sees the URL.
async fn configured_cran_repo_url(job_id: &Uuid, w_id: &str, conn: &Connection) -> Option<String> {
    let repo = read_ee_registry_with_workspace_override(
        CRAN_REPO_URL.read().await.clone(),
        "cran_repo_url",
        "CRAN repository url",
        job_id,
        w_id,
        conn,
    )
    .await
    .map(|s| s.trim().to_string())?;
    if let Ok(parsed) = url::Url::parse(&repo) {
        if let Some(password) = parsed.password() {
            sensitive_log_masks::register_secret_for_job(
                *job_id,
                &format!("{}:{}", parsed.username(), password),
            );
            sensitive_log_masks::register_secret_for_job(*job_id, password);
        } else if !parsed.username().is_empty() {
            // A bare userinfo is commonly a token.
            sensitive_log_masks::register_secret_for_job(*job_id, parsed.username());
        }
    }
    Some(repo)
}

/// The R a job runs under. A package built by one R `major.minor` is not loadable by another,
/// and renv picks the versions the running R supports, so this keys both the resolution cache
/// and the installed-package directories.
pub struct RRuntime {
    pub rscript: String,
    version: String,
}

lazy_static::lazy_static! {
    static ref R_VERSIONS: std::sync::Mutex<HashMap<String, String>> = Default::default();
}

impl RRuntime {
    /// Why this R cannot run code whose `#r: <version>` asks for another one.
    pub fn mismatch(&self, code: &str) -> Option<String> {
        let requested = requested_r_version(code)?;
        (!version_matches(&self.version, &requested)).then(|| {
            format!(
                "the script asks for R {requested} and this worker runs R {} ({}). Run it on a worker group whose RSCRIPT_PATH points to R {requested}, with a worker tag",
                self.version, self.rscript
            )
        })
    }

    pub async fn detect() -> Result<RRuntime, Error> {
        let rscript = if cfg!(windows) {
            "Rscript.exe".to_string()
        } else {
            RSCRIPT_PATH.clone()
        };
        Self::for_rscript(rscript).await
    }

    async fn for_rscript(rscript: String) -> Result<RRuntime, Error> {
        if let Some(version) = R_VERSIONS
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(&rscript)
        {
            return Ok(RRuntime { rscript, version: version.clone() });
        }
        let out = Command::new(&rscript)
            .args([
                "--vanilla",
                "-e",
                r#"cat("\n", R.version$major, ".", R.version$minor, "\n", sep = "")"#,
            ])
            .env_clear()
            .env("PATH", PATH_ENV.as_str())
            .envs(WIN_ENVS.to_vec())
            .stdin(Stdio::null())
            .output()
            .await
            .map_err(|e| Error::ExecutionErr(format!("could not run {rscript}: {e}")))?;
        let stdout = String::from_utf8_lossy(&out.stdout);
        let version = stdout.trim().lines().last().unwrap_or_default().to_string();
        let well_formed = version.split('.').count() >= 2
            && version
                .split('.')
                .all(|n| !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()));
        if !out.status.success() || !well_formed {
            return Err(Error::ExecutionErr(format!(
                "could not read the R version of {rscript}: {}",
                String::from_utf8_lossy(&out.stderr)
            )));
        }
        R_VERSIONS
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(rscript.clone(), version.clone());
        Ok(RRuntime { rscript, version })
    }

    /// `major.minor`, the granularity at which R requires packages to be reinstalled.
    pub fn minor(&self) -> String {
        self.version.split('.').take(2).join(".")
    }
}

/// What a script needs from its lock, as the resolution cache knows it.
struct RDeps {
    /// What the parser finds plus jsonlite, which the wrapper uses to read arguments and write
    /// the result. renv is left out: it ships with the image and locks never install it.
    packages: Vec<String>,
    /// `# pin: pkg@version` comments, which hold a package at that version whether the code
    /// uses it directly or through another package.
    pins: BTreeMap<String, String>,
}

/// A lock the dependency job took from the workspace dependencies, marked by its header.
fn is_workspace_lock(lock: &str) -> bool {
    let header = format!(
        "{} workspace-dependencies",
        ScriptLang::Rlang.as_comment_lit()
    );
    lock.lines().any(|l| l.starts_with(&header))
}

/// A workspace renv.lock is run as written, never resolved again, so the versions stay the ones
/// the workspace chose: the packages the code uses that it does not hold are only reported.
/// Those may still load, from the R installation itself.
pub async fn check_workspace_lock(
    job_id: &Uuid,
    w_id: &str,
    code: &str,
    lock: &str,
    conn: &Connection,
) -> Result<(), Error> {
    let gaps = RDeps::parse(code)?.lock_gaps(lock).map_err(|e| {
        Error::ExecutionErr(format!(
            "the workspace dependencies are not a valid renv.lock: {e}"
        ))
    })?;
    let message = if gaps.is_empty() {
        "\nusing the workspace renv.lock\n".to_string()
    } else {
        format!(
            "\nusing the workspace renv.lock, which does not cover {}: add them to the workspace dependencies\n",
            gaps.join(", ")
        )
    };
    append_logs(job_id, w_id, message, conn).await;
    Ok(())
}

/// The `major.minor` of the R a lock was resolved under.
fn lock_r_minor(lockfile: &str) -> Option<String> {
    let lock: serde_json::Value = serde_json::from_str(lockfile).ok()?;
    let version = lock.get("R")?.get("Version")?.as_str()?;
    Some(version.split('.').take(2).join("."))
}

impl RDeps {
    fn parse(inner_content: &str) -> Result<RDeps, Error> {
        let mut packages = windmill_parse_helper::r_requirements_blocking(
            &windmill_parse_helper::ParseCtx::NONE,
            inner_content,
        )?
        .lines()
        .filter(|p| *p != "renv")
        .map(str::to_string)
        .collect_vec();
        if !packages.iter().any(|p| p == "jsonlite") {
            packages.push("jsonlite".to_string());
            packages.sort();
        }
        Ok(RDeps { packages, pins: parse_pins(inner_content)? })
    }

    /// The text the resolution cache is keyed on, apart from the R version and repository.
    fn cache_key(&self) -> String {
        let mut key = self.packages.join("\n");
        for (name, version) in &self.pins {
            key.push_str(&format!("\n#pin:{name}@{version}"));
        }
        key
    }

    /// How `lockfile` falls short of these needs: packages it does not list, and pinned
    /// packages it locks at another version.
    fn lock_gaps(&self, lockfile: &str) -> Result<Vec<String>, Error> {
        let locked = parse_renv_lock(lockfile)?
            .into_iter()
            .map(|p| (p.name, p.version))
            .collect::<HashMap<_, _>>();
        let mut gaps = self
            .packages
            .iter()
            .filter(|p| !locked.contains_key(*p))
            .cloned()
            .collect_vec();
        gaps.extend(self.unmet_pins(&locked));
        Ok(gaps)
    }

    /// The packages a resolve installs, which are exactly what the cache key names. Each must
    /// be a package name, which renv installs from the configured repository, rather than a
    /// remote such as `user/repo` or `url::...`.
    fn roots(&self) -> Result<Vec<String>, Error> {
        if let Some(bad) = self.packages.iter().find(|p| !is_r_package_name(p)) {
            return Err(Error::ExecutionErr(format!(
                "`{}` is not an R package name: R scripts install packages by name from the configured repository",
                bad.chars().take(100).collect::<String>()
            )));
        }
        Ok(self.packages.clone())
    }

    fn unmet_pins(&self, locked: &HashMap<String, String>) -> Vec<String> {
        self.pins
            .iter()
            .filter_map(|(name, version)| match locked.get(name) {
                Some(v) if v == version => None,
                Some(v) => Some(format!("{name}@{version} (locked {v})")),
                None => Some(format!("{name}@{version} (not locked)")),
            })
            .collect()
    }
}

/// R's own package-name grammar: letters, digits and dots, starting with a letter and not
/// ending with a dot.
fn is_r_package_name(name: &str) -> bool {
    name.len() >= 2
        && name.starts_with(|c: char| c.is_ascii_alphabetic())
        && !name.ends_with('.')
        && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '.')
}

lazy_static::lazy_static! {
    static ref PIN_RE: regex::Regex = regex::Regex::new(r"^#\s*pin:\s*(\S*)").unwrap();
}

fn parse_pins(code: &str) -> Result<BTreeMap<String, String>, Error> {
    let mut pins = BTreeMap::new();
    let comments =
        windmill_parse_helper::r_comments_blocking(&windmill_parse_helper::ParseCtx::NONE, code)?;
    for cap in comments.iter().filter_map(|c| PIN_RE.captures(c)) {
        let pin = &cap[1];
        let Some((name, version)) = pin.split_once('@') else {
            return Err(Error::ExecutionErr(format!(
                "invalid pin `{pin}`: expected `# pin: package@version`, e.g. `# pin: xgboost@1.0.0.2`"
            )));
        };
        validate_renv_package(name, version)?;
        if let Some(other) = pins.insert(name.to_string(), version.to_string()) {
            if other != version {
                return Err(Error::ExecutionErr(format!(
                    "{name} is pinned to both {other} and {version}"
                )));
            }
        }
    }
    Ok(pins)
}

lazy_static::lazy_static! {
    static ref R_VERSION_ANNOTATION: regex::Regex =
        regex::Regex::new(r"(?m)^#\s*r:\s*(\d+(?:\.\d+){0,2})\s*(?:#.*)?$").unwrap();
}

/// The version a `#r: 3.6` / `#r: 3.6.2` line asks for.
fn requested_r_version(code: &str) -> Option<String> {
    R_VERSION_ANNOTATION
        .captures(code)
        .map(|c| c[1].to_string())
}

fn version_components(version: &str) -> Vec<u32> {
    version.split('.').map(|n| n.parse().unwrap_or(0)).collect()
}

fn version_matches(version: &str, requested: &str) -> bool {
    let version = version_components(version);
    let requested = version_components(requested);
    version.len() >= requested.len() && version[..requested.len()] == requested[..]
}

const NSJAIL_CONFIG_RUN_R_CONTENT: &str = include_str!("../nsjail/run.r.config.proto");
const NSJAIL_CONFIG_INSTALL_R_CONTENT: &str = include_str!("../nsjail/install.r.config.proto");
const NSJAIL_CONFIG_LOCK_R_CONTENT: &str = include_str!("../nsjail/lock.r.config.proto");

/// Whether the resolve, install and run steps of an R script are jailed.
fn r_jailed(sandbox_annotation: bool) -> bool {
    !cfg!(windows) && (is_sandboxing_enabled() || sandbox_annotation)
}

#[allow(dead_code)]
pub(crate) struct JobHandlerInput<'a> {
    pub base_internal_url: &'a str,
    pub canceled_by: &'a mut Option<CanceledBy>,
    pub client: &'a AuthedClient,
    pub parent_runnable_path: Option<String>,
    pub conn: &'a Connection,
    pub envs: HashMap<String, String>,
    pub inner_content: &'a str,
    pub job: &'a MiniPulledJob,
    pub job_dir: &'a str,
    pub mem_peak: &'a mut i32,
    pub occupancy_metrics: &'a mut OccupancyMetrics,
    pub requirements_o: Option<&'a String>,
    /// The workspace renv.lock that applies to a script run without a deployed lock.
    pub workspace_lock: Option<String>,
    pub shared_mount: &'a str,
    pub worker_name: &'a str,
}

pub async fn handle_r_job<'a>(
    mut args: JobHandlerInput<'a>,
) -> Result<Box<sqlx::types::JsonRawValue>, Error> {
    let annotation = RlangAnnotations::parse(args.inner_content);

    if !std::path::Path::new(RSCRIPT_PATH.as_str()).exists() {
        return Err(Error::ExecutionErr(format!(
            "Rscript binary not found at '{}'. R is only available in the windmill-full (CE) or windmill-ee-full (EE) Docker images.",
            *RSCRIPT_PATH
        )));
    }

    if annotation.sandbox && NSJAIL_AVAILABLE.is_none() {
        return Err(Error::ExecutionErr(
            "Script has #sandbox annotation but nsjail is not available on this worker. \
            Please ensure nsjail is installed or remove the #sandbox annotation."
                .to_string(),
        ));
    }
    let jailed = r_jailed(annotation.sandbox);
    check_no_network_jailed(annotation.no_network, jailed)?;

    let runtime = RRuntime::detect().await?;
    if let Some(mismatch) = runtime.mismatch(args.inner_content) {
        return Err(Error::ExecutionErr(mismatch));
    }

    // --- Sourced scripts ---
    // Only a preview may name not yet deployed scripts: the args of a deployed run are the
    // caller's, who must not swap the code a deployed script sources.
    let temp_script_refs: Option<HashMap<String, String>> =
        if matches!(args.job.kind, JobKind::Preview) {
            args.job
                .args
                .as_ref()
                .and_then(|x| x.get("_TEMP_SCRIPT_REFS"))
                .and_then(|v| serde_json::from_str(v.get()).ok())
        } else {
            None
        };
    // A step nested in a flow's branch or loop resolves `./` from the flow, as its lock did.
    let script_path = crate::common::use_flow_root_path(args.job.runnable_path());
    let imports = source_imports(
        args.inner_content,
        &script_path,
        args.client,
        temp_script_refs.as_ref(),
    )
    .await?;
    if let Some((path, _, reason)) = imports.missing.iter().find(|(_, relative, _)| !relative) {
        return Err(Error::ExecutionErr(format!("source() of {path}: {reason}")));
    }
    let imports = imports.scripts;
    let local_root = if jailed {
        "/tmp/wm_imports".to_string()
    } else {
        format!("{}/wm_imports", args.job_dir)
    };
    let main_code = write_source_imports(
        args.job_dir,
        args.inner_content,
        &script_path,
        &imports,
        &local_root,
    )
    .await?;
    let deps_code = with_source_imports(args.inner_content, &imports);

    // --- Prepare ---
    {
        prepare(&args, &main_code).await?;
    }
    // --- Lockfile: the deployed one, else resolve ---
    // A lock that misses a package the code needs is resolved again rather than trusted: a lock
    // stored by a dependency job that scanned no code holds only renv, and a preview can carry
    // the lock of code since edited.
    let requirements = args
        .requirements_o
        .map(|l| l.trim())
        .filter(|l| !l.is_empty());
    let workspace_lock = match requirements {
        Some(lock) if is_workspace_lock(lock) => {
            Some(clean_lock_from_annotations(lock, ScriptLang::Rlang))
        }
        Some(_) => None,
        None => args.workspace_lock.take(),
    };
    let deployed_lock = match (workspace_lock, requirements) {
        (Some(lock), _) => {
            check_workspace_lock(
                &args.job.id,
                &args.job.workspace_id,
                &deps_code,
                &lock,
                args.conn,
            )
            .await?;
            Some(lock)
        }
        (None, Some(lock)) => {
            match RDeps::parse(&deps_code)?.lock_gaps(lock) {
                Ok(missing) if missing.is_empty() => {
                    if let Some(locked_r) = lock_r_minor(lock).filter(|v| *v != runtime.minor()) {
                        append_logs(
                            &args.job.id,
                            &args.job.workspace_id,
                            format!(
                                "\nthe script's lock was resolved under R {locked_r} and runs under R {}: its versions are installed as locked\n",
                                runtime.minor()
                            ),
                            args.conn,
                        )
                        .await;
                    }
                    Some(lock.to_string())
                }
                Ok(missing) => {
                    append_logs(
                        &args.job.id,
                        &args.job.workspace_id,
                        format!(
                            "\nthe script's lock does not cover {}: resolving again. Redeploy the script to store a complete lock.\n",
                            missing.join(", ")
                        ),
                        args.conn,
                    )
                    .await;
                    None
                }
                Err(e) => {
                    append_logs(
                        &args.job.id,
                        &args.job.workspace_id,
                        format!("\nthe script's lock is not a valid renv.lock ({e}): resolving again.\n"),
                        args.conn,
                    )
                    .await;
                    None
                }
            }
        }
        (None, None) => None,
    };
    let lockfile = match deployed_lock {
        Some(lock) => lock,
        None => {
            resolve(
                &args.job.id,
                &deps_code,
                args.mem_peak,
                args.canceled_by,
                args.job_dir,
                args.conn,
                args.worker_name,
                &args.job.workspace_id,
                annotation.renv_verbose,
                &runtime,
            )
            .await?
        }
    };
    // --- Install ---
    let r_libs_user = if !lockfile.is_empty() {
        Some(
            install(
                &mut args,
                &lockfile,
                annotation.renv_verbose,
                annotation.renv_install_verbose,
                &runtime,
                jailed,
            )
            .await?
            .join(R_LIBS_SEPARATOR),
        )
    } else {
        None
    };
    // --- Execute ---
    {
        run(
            &mut args,
            r_libs_user.as_deref(),
            jailed,
            annotation.no_network,
            &runtime,
        )
        .await?;
    }
    // --- Retrieve results ---
    {
        read_result(&args.job_dir, None).await
    }
}

/// What R code `source()`s, transitively, read through the API as the job so that its
/// permissions apply.
#[derive(Default)]
pub struct SourceImports {
    /// Each sourced script's path and code.
    pub scripts: Vec<(String, String)>,
    /// The imports that name no script the job can read: path, whether written `./` or `../`,
    /// and why.
    pub missing: Vec<(String, bool, String)>,
}

/// `temp_script_refs` maps a path to the hash of a script the CLI holds but has not deployed.
pub async fn source_imports(
    code: &str,
    script_path: &str,
    client: &AuthedClient,
    temp_script_refs: Option<&HashMap<String, String>>,
) -> Result<SourceImports, Error> {
    let mut found = SourceImports::default();
    let mut queue: Vec<(String, bool)> = windmill_parse_helper::r_source_imports_blocking(
        &windmill_parse_helper::ParseCtx::NONE,
        code,
        script_path,
    )?
    .into_iter()
    .map(|i| (i.path, i.relative))
    .collect();
    while let Some((path, relative)) = queue.pop() {
        if found.scripts.iter().any(|(p, _)| *p == path) {
            continue;
        }
        if let Some(missing) = found.missing.iter_mut().find(|(p, _, _)| *p == path) {
            missing.1 &= relative;
            continue;
        }
        let temp_hash = temp_script_refs
            .and_then(|refs| refs.get(&path))
            .map(|hash| format!("?temp_script_hash={hash}"))
            .unwrap_or_default();
        let url = format!(
            "{}/api/w/{}/scripts/raw/p/{path}.r{temp_hash}",
            client.base_internal_url, client.workspace
        );
        let response = client
            .get(&url, vec![])
            .await
            .map_err(|e| Error::ExecutionErr(format!("could not read the script {path}: {e}")))?;
        if !response.status().is_success() {
            let reason = format!(
                "no script there that this job can read ({})",
                response.status()
            );
            found.missing.push((path, relative, reason));
            continue;
        }
        let content = response
            .text()
            .await
            .map_err(|e| Error::ExecutionErr(format!("could not read the script {path}: {e}")))?;
        queue.extend(
            windmill_parse_helper::r_source_imports_blocking(
                &windmill_parse_helper::ParseCtx::NONE,
                &content,
                &path,
            )?
            .into_iter()
            .map(|i| (i.path, i.relative)),
        );
        found.scripts.push((path, content));
    }
    Ok(found)
}

/// The code package detection reads: the script's own and every script it sources.
pub fn with_source_imports(code: &str, imports: &[(String, String)]) -> String {
    let mut all = code.to_string();
    for (_, content) in imports {
        all.push('\n');
        all.push_str(content);
    }
    all
}

/// Points each `source()` of one of `scripts` at its file under `local_root`. Any other
/// `source()`, such as a `./` path that names a file next to the job, is left to R.
fn rewrite_source_imports(
    code: &str,
    script_path: &str,
    scripts: &[(String, String)],
    local_root: &str,
) -> Result<String, Error> {
    let mut code = code.to_string();
    for import in windmill_parse_helper::r_source_imports_blocking(
        &windmill_parse_helper::ParseCtx::NONE,
        &code,
        script_path,
    )?
    .into_iter()
    .rev()
    .filter(|i| scripts.iter().any(|(path, _)| *path == i.path))
    {
        let local = escape_r_double_quoted(&format!("{local_root}/{}.r", import.path));
        code.replace_range(import.range, &format!("\"{local}\""));
    }
    Ok(code)
}

/// Writes the sourced scripts under `{job_dir}/wm_imports` and returns the script's own code
/// with its `source()` calls pointed at them.
async fn write_source_imports(
    job_dir: &str,
    code: &str,
    script_path: &str,
    imports: &[(String, String)],
    local_root: &str,
) -> Result<String, Error> {
    for (path, content) in imports {
        let file = format!("{job_dir}/wm_imports/{path}.r");
        if let Some(dir) = std::path::Path::new(&file).parent() {
            fs::create_dir_all(dir).await?;
        }
        fs::write(
            &file,
            rewrite_source_imports(content, path, imports, local_root)?,
        )
        .await?;
    }
    rewrite_source_imports(code, script_path, imports, local_root)
}

pub async fn prepare<'a>(
    JobHandlerInput { job, conn, job_dir, client, .. }: &JobHandlerInput<'a>,
    code: &str,
) -> Result<(), Error> {
    create_args_and_out_file(&client, job, job_dir, conn).await?;
    File::create(format!("{}/main.r", job_dir))
        .await?
        .write_all(&wrap(code)?.into_bytes())
        .await?;

    // Create windmill client library for R
    let wm_lib_path = format!("{}/r_libs", *R_CACHE_DIR);
    fs::create_dir_all(&wm_lib_path).await?;
    {
        File::create(format!("{}/windmill.r", &wm_lib_path))
            .await?
            .write_all(
                r##"
# Windmill mini client methods for R
# Uses base R url() + readLines() to avoid requiring any extra R packages

.wm_fetch_raw <- function(url) {
    token <- Sys.getenv("WM_TOKEN")
    if (getRversion() >= "3.6.0") {
        con <- url(url, headers = c(Authorization = paste("Bearer", token)))
        on.exit(close(con))
        return(paste(readLines(con, warn = FALSE), collapse = "\n"))
    }
    # url() takes headers from R 3.6.0. Before that, curl reads the request from a config
    # on stdin, which keeps the token out of the process arguments (R stages that input in
    # its private temp dir). Each value is one quoted config line: a newline would start a
    # directive of its own, such as a second url the token is sent to.
    quote_config <- function(s) {
        if (grepl("[[:cntrl:]]", s)) stop("invalid character in a request to Windmill")
        paste0('"', gsub('"', '\\\\"', gsub("\\\\", "\\\\\\\\", s)), '"')
    }
    config <- c(
        paste0("url = ", quote_config(url)),
        paste0("header = ", quote_config(paste("Authorization: Bearer", token)))
    )
    out <- suppressWarnings(system2("curl", c("-sS", "--fail", "-K", "-"), stdout = TRUE, input = config))
    status <- attr(out, "status")
    if (!is.null(status) && status != 0) {
        stop(paste("request to", url, "failed with curl exit code", status))
    }
    paste(out, collapse = "\n")
}

get_variable <- function(path) {
    base_url <- Sys.getenv("BASE_INTERNAL_URL")
    workspace <- Sys.getenv("WM_WORKSPACE")
    url <- paste0(base_url, "/api/w/", workspace, "/variables/get_value/", path)
    jsonlite::fromJSON(.wm_fetch_raw(url))
}

get_resource <- function(path) {
    base_url <- Sys.getenv("BASE_INTERNAL_URL")
    workspace <- Sys.getenv("WM_WORKSPACE")
    url <- paste0(base_url, "/api/w/", workspace, "/resources/get_value_interpolated/", path)
    jsonlite::fromJSON(.wm_fetch_raw(url))
}
"##
                .as_bytes(),
            )
            .await?;
    }
    Ok(())
}

pub async fn resolve<'a>(
    job_id: &Uuid,
    inner_content: &str,
    mem_peak: &mut i32,
    canceled_by: &mut Option<CanceledBy>,
    job_dir: &str,
    conn: &Connection,
    worker_name: &str,
    w_id: &str,
    verbose: bool,
    runtime: &RRuntime,
) -> Result<String, Error> {
    let deps = RDeps::parse(inner_content)?;
    let roots = deps.roots()?;
    // Also reached from dependency jobs, which have no job input to carry the decision.
    let jailed = r_jailed(RlangAnnotations::parse(inner_content).sandbox);

    let custom_repo = configured_cran_repo_url(job_id, w_id, conn).await;

    // A mirror resolves its own versions, and renv picks versions the running R supports, so
    // neither may share a cache entry with another. The prefix is bumped whenever what a
    // stored lock is resolved from changes, so earlier entries are no longer read.
    let mut key = format!("{}\n#r:{}", deps.cache_key(), runtime.minor());
    if let Some(repo) = &custom_repo {
        key.push_str(&format!("\n#repo:{repo}"));
    }
    let req_hash = format!("r2-{}", calculate_hash(&key));
    let repo_url = custom_repo.as_deref().unwrap_or(DEFAULT_CRAN_REPO_URL);
    if let Some(db) = conn.as_sql() {
        if let Some(cached) = sqlx::query_scalar!(
            "SELECT lockfile FROM pip_resolution_cache WHERE hash = $1",
            req_hash
        )
        .fetch_optional(db)
        .await?
        {
            return Ok(cached);
        }
    }

    append_logs(
        job_id,
        w_id,
        format!("\n--- RESOLVING R PACKAGES ---\n"),
        conn,
    )
    .await;

    // Resolving builds packages, so it runs in a staging directory of its own and the worker
    // takes back only renv.lock. renv is handed the packages the cache key names and no code:
    // a scan of the script would let two scripts with the same key resolve different locks.
    // Disable renv's own package cache — Windmill manages its own install cache.
    let staging = JobStagingDir::new(job_dir, "r-resolve").await?;
    let resolve_dir = staging.entry("project");
    fs::create_dir(&resolve_dir).await?;
    let resolve_script = format!(
        r#"options(
    repos = c(CRAN = "{repo_url}"),
    renv.verbose = {verbose_r},
    renv.config.cache.enabled = FALSE,
    renv.config.restart.enabled = FALSE,
    renv.config.synchronized.check = FALSE
)
renv::consent(provided = TRUE)
suppressMessages(renv::init(bare = TRUE, restart = FALSE))
pins <- c({pins})
pinned <- sub("@.*$", "", pins)
roots <- c({roots})
# One install, so renv resolves the pinned versions together with everything else: a separate
# install would either upgrade a pinned package another one depends on, or first fail on a
# latest version the running R cannot build.
suppressMessages(renv::install(c(pins, setdiff(roots, pinned)), prompt = FALSE))
suppressMessages(renv::snapshot(packages = union(roots, pinned), prompt = FALSE))
"#,
        verbose_r = if verbose { "TRUE" } else { "FALSE" },
        repo_url = escape_r_double_quoted(repo_url),
        // Names passed is_r_package_name.
        roots = roots.iter().map(|name| format!("\"{name}\"")).join(", "),
        // Names and versions passed validate_renv_package.
        pins = deps
            .pins
            .iter()
            .map(|(name, version)| format!("\"{name}@{version}\""))
            .join(", "),
    );

    write_file(&resolve_dir, "resolve.r", &resolve_script)?;

    let child = {
        let rscript_executable = runtime.rscript.as_str();
        let mut cmd = if jailed {
            // renv's root and R's temp dir are inside the staging dir (see the config): a
            // jailed resolve writes nothing that outlives it.
            let config = format!("{job_dir}/lock.r.config.proto");
            fs::write(
                &config,
                NSJAIL_CONFIG_LOCK_R_CONTENT
                    .replace("{STAGING_DIR}", &staging.path)
                    .replace("{CLONE_NEWUSER}", &(!*DISABLE_NUSER).to_string())
                    .replace("{TRACING_PROXY_CA_CERT_PATH}", &*TRACING_PROXY_CA_CERT_PATH)
                    .replace("#{DEV}", DEV_CONF_NSJAIL),
            )
            .await?;
            let mut cmd = Command::new(NSJAIL_PATH.as_str());
            cmd.args(["--config", &config, "--", rscript_executable]);
            cmd
        } else {
            Command::new(rscript_executable)
        };
        cmd.env_clear()
            .current_dir(&resolve_dir)
            .env("PATH", PATH_ENV.as_str())
            .envs((!jailed).then(|| ("RENV_PATHS_ROOT", format!("{}/renv", *R_CACHE_DIR))))
            .envs((!jailed).then(|| ("HOME", HOME_ENV.as_str())))
            .envs(&*crate::worker::WHITELIST_ENVS)
            .envs(WIN_ENVS.to_vec())
            .envs(R_PROXY_ENVS.clone())
            .arg("resolve.r")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let program = if jailed {
            NSJAIL_PATH.as_str()
        } else {
            rscript_executable
        };
        start_child_process(cmd, program, false).await?
    };
    let resolved = handle_child::handle_child(
        job_id,
        conn,
        mem_peak,
        canceled_by,
        child,
        jailed,
        worker_name,
        w_id,
        "r resolve",
        None,
        false,
        &mut None,
        None,
        None,
    )
    .await;
    if jailed {
        restore_dir_write_permissions(&staging.path).await;
    }
    resolved?;

    let mut lock = read_regular_file(&format!("{resolve_dir}/renv.lock")).await?;
    drop(staging);
    if custom_repo.is_some() {
        lock = strip_repo_credentials(lock);
    }
    let pinned = deps.pins.keys().cloned().collect_vec();
    check_resolved_lock(
        &lock,
        roots.iter().chain(pinned.iter()),
        &[repo_url, DEFAULT_CRAN_REPO_URL],
    )
    .map_err(|e| Error::ExecutionErr(format!("the resolved renv.lock was not used: {e}")))?;

    // A lock without a package the script needs must not be cached: every script with the same
    // package list would be served it until the entry expires.
    // renv reports a package it fails to build without failing, and goes on with the version
    // it had: a pin it could not honour must fail the job instead.
    let locked = parse_renv_lock(&lock)?
        .into_iter()
        .map(|p| (p.name, p.version))
        .collect::<HashMap<_, _>>();
    let unmet = deps.unmet_pins(&locked);
    if !unmet.is_empty() {
        return Err(Error::ExecutionErr(format!(
            "could not install the pinned {}: see the renv output above",
            unmet.join(", ")
        )));
    }
    let gaps = deps.lock_gaps(&lock)?;
    if !gaps.is_empty() {
        append_logs(
            job_id,
            w_id,
            format!(
                "renv did not resolve {}: the lock is not cached\n",
                gaps.join(", ")
            ),
            conn,
        )
        .await;
    } else if let Some(db) = conn.as_sql() {
        sqlx::query!(
            "INSERT INTO pip_resolution_cache (hash, lockfile, expiration) VALUES ($1, $2, now() + ('3 days')::interval) ON CONFLICT (hash) DO UPDATE SET lockfile = EXCLUDED.lockfile",
            req_hash,
            lock.clone(),
        ).fetch_optional(db).await?;
    }

    // Log a compact summary instead of the entire renv.lock JSON
    let pkg_count = serde_json::from_str::<serde_json::Value>(&lock)
        .ok()
        .and_then(|v| v.get("Packages")?.as_object().map(|o| o.len()))
        .unwrap_or(0);
    append_logs(
        job_id,
        w_id,
        format!("resolved {} packages\n", pkg_count),
        conn,
    )
    .await;
    Ok(lock)
}

/// renv write-protects its sandbox directory, which a jailed resolve keeps under the staging
/// dir: the owner's write bit is restored on every directory below `root` so the staging dir
/// can be removed. Links are not followed; the jail's processes have exited by now.
async fn restore_dir_write_permissions(root: &str) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let root = std::path::PathBuf::from(root);
        let _ = tokio::task::spawn_blocking(move || {
            let mut dirs = vec![root];
            while let Some(dir) = dirs.pop() {
                let Ok(meta) = std::fs::symlink_metadata(&dir) else {
                    continue;
                };
                if !meta.is_dir() {
                    continue;
                }
                let mode = meta.permissions().mode();
                if mode & 0o700 != 0o700 {
                    let _ = std::fs::set_permissions(
                        &dir,
                        std::fs::Permissions::from_mode(mode | 0o700),
                    );
                }
                if let Ok(entries) = std::fs::read_dir(&dir) {
                    dirs.extend(entries.flatten().map(|e| e.path()));
                }
            }
        })
        .await;
    }
    #[cfg(not(unix))]
    let _ = root;
}

/// `renv::snapshot` records the `repos` option in the lockfile, which is stored as the
/// script's lock and readable by anyone who can see the script: credentials in the mirror
/// URL must not reach it. `install` takes the credentialed URL from the setting instead.
fn strip_repo_credentials(lock: String) -> String {
    let Ok(mut json) = serde_json::from_str::<serde_json::Value>(&lock) else {
        return lock;
    };
    let mut changed = false;
    if let Some(repos) = json
        .get_mut("R")
        .and_then(|r| r.get_mut("Repositories"))
        .and_then(|r| r.as_array_mut())
    {
        for repo in repos {
            let Some(url) = repo.get("URL").and_then(|u| u.as_str()) else {
                continue;
            };
            let Ok(mut parsed) = url::Url::parse(url) else {
                continue;
            };
            if parsed.username().is_empty() && parsed.password().is_none() {
                continue;
            }
            let _ = parsed.set_username("");
            let _ = parsed.set_password(None);
            repo["URL"] = serde_json::Value::String(parsed.to_string());
            changed = true;
        }
    }
    if !changed {
        return lock;
    }
    serde_json::to_string_pretty(&json).unwrap_or(lock)
}

struct RenvPackage {
    name: String,
    version: String,
    repo_url: String,
    /// Package names from the record's dependency fields (see `record_dependencies`)
    dependencies: Vec<String>,
}

/// Reject renv package names/versions that could break out of the R string
/// literal they are interpolated into (`renv::install("name@version", ...)`),
/// preventing command injection (CWE-78) via crafted renv.lock content.
/// CRAN package names are letters/digits/'.' starting with a letter; versions
/// are dotted numerics optionally with '-'/'_'/'+' separators.
fn validate_renv_package(name: &str, version: &str) -> Result<(), Error> {
    let name_ok = name
        .chars()
        .next()
        .map_or(false, |c| c.is_ascii_alphabetic())
        && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '.');
    let version_ok = !version.is_empty()
        && version
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | '+'));
    if !name_ok || !version_ok {
        return Err(Error::ExecutionErr(format!(
            "Invalid renv package name '{}' / version '{}': name must be alphanumeric or '.', \
             version alphanumeric or '.-_+'",
            name.chars().take(50).collect::<String>(),
            version.chars().take(50).collect::<String>(),
        )));
    }
    Ok(())
}

/// Escape a value for safe interpolation into an R double-quoted string literal:
/// backslash and double-quote are the only metacharacters inside `"..."`.
fn escape_r_double_quoted(s: &str) -> String {
    s.replace('\\', "\\\\").replace('"', "\\\"")
}

/// Parse renv.lock JSON and extract package info including dependency edges.
fn parse_renv_lock(lockfile: &str) -> Result<Vec<RenvPackage>, Error> {
    let lock: serde_json::Value = serde_json::from_str(lockfile)
        .map_err(|e| Error::ExecutionErr(format!("Failed to parse renv.lock: {}", e)))?;

    // Build repo name -> URL map from R.Repositories
    let mut repo_urls: HashMap<String, String> = HashMap::new();
    if let Some(repos) = lock
        .get("R")
        .and_then(|r| r.get("Repositories"))
        .and_then(|r| r.as_array())
    {
        for repo in repos {
            if let (Some(name), Some(url)) = (
                repo.get("Name").and_then(|v| v.as_str()),
                repo.get("URL").and_then(|v| v.as_str()),
            ) {
                repo_urls.insert(name.to_string(), url.to_string());
            }
        }
    }

    let packages = lock
        .get("Packages")
        .and_then(|p| p.as_object())
        .ok_or_else(|| Error::ExecutionErr("renv.lock missing Packages field".to_string()))?;

    let mut result = vec![];
    for (_name, pkg) in packages {
        let pkg_name = pkg
            .get("Package")
            .and_then(|v| v.as_str())
            .unwrap_or_default()
            .to_string();
        let version = pkg
            .get("Version")
            .and_then(|v| v.as_str())
            .unwrap_or_default()
            .to_string();
        let repo_name = pkg
            .get("Repository")
            .and_then(|v| v.as_str())
            .unwrap_or("CRAN");
        let repo_url = repo_urls
            .get(repo_name)
            .cloned()
            .unwrap_or_else(|| DEFAULT_CRAN_REPO_URL.to_string());

        let dependencies = record_dependencies(pkg);

        // Skip renv itself — it's already loaded and reinstalling it while
        // loaded triggers a noisy "Restart your R session" message.
        if !pkg_name.is_empty() && !version.is_empty() && pkg_name != "renv" {
            validate_renv_package(&pkg_name, &version)?;
            result.push(RenvPackage { name: pkg_name, version, repo_url, dependencies });
        }
    }
    Ok(result)
}

/// A repository URL as compared with the configured one: without credentials or a trailing
/// `/`, and without the `__linux__/<distro>` segments of Posit Package Manager's binary URLs,
/// which renv records in the source form (`/cran/__linux__/noble/latest` as `/cran/latest`).
fn repository_identity(url: &str) -> String {
    let normalized = normalize_repo_url(url);
    let Ok(mut parsed) = url::Url::parse(&normalized) else {
        return normalized;
    };
    let Some(segments) = parsed.path_segments() else {
        return normalized;
    };
    let segments = segments.collect_vec();
    let Some(i) = segments
        .iter()
        .position(|s| *s == "__linux__")
        .filter(|i| i + 1 < segments.len())
    else {
        return normalized;
    };
    let path = [&segments[..i], &segments[i + 2..]].concat().join("/");
    parsed.set_path(&path);
    parsed.to_string().trim_end_matches('/').to_string()
}

/// What a lock resolved from `roots` must be before it is used or stored in the resolution
/// cache: repository packages only, from repositories in `allowed_repos`, and only packages the
/// roots require, following the lock's own Depends, Imports and LinkingTo. Which version of each
/// package it locks is not checked against the repository.
fn check_resolved_lock<'a>(
    lockfile: &str,
    roots: impl IntoIterator<Item = &'a String>,
    allowed_repos: &[&str],
) -> Result<(), String> {
    let lock: serde_json::Value =
        serde_json::from_str(lockfile).map_err(|e| format!("not valid JSON ({e})"))?;
    let allowed = allowed_repos
        .iter()
        .map(|u| repository_identity(u))
        .collect_vec();
    let is_allowed = |url: &str| allowed.contains(&repository_identity(url));

    let mut repo_names = HashMap::new();
    for repo in lock
        .pointer("/R/Repositories")
        .and_then(|r| r.as_array())
        .into_iter()
        .flatten()
    {
        let name = repo
            .get("Name")
            .and_then(|v| v.as_str())
            .unwrap_or_default();
        let url = repo.get("URL").and_then(|v| v.as_str()).unwrap_or_default();
        if !is_allowed(url) {
            return Err(format!(
                "it names the repository {}, which is not the configured one",
                normalize_repo_url(url)
            ));
        }
        repo_names.insert(name.to_string(), url.to_string());
    }

    let packages = lock
        .get("Packages")
        .and_then(|p| p.as_object())
        .ok_or("it has no Packages field")?;
    let mut requires: HashMap<String, Vec<String>> = HashMap::new();
    for (key, pkg) in packages {
        let field = |f: &str| pkg.get(f).and_then(|v| v.as_str());
        let name = field("Package").unwrap_or(key);
        if name == "renv" {
            continue;
        }
        let from_repository = field("Source") == Some("Repository")
            && matches!(
                field("RemoteType"),
                None | Some("standard") | Some("repository")
            );
        if !from_repository {
            return Err(format!("{name} is not a package from the repository"));
        }
        let repo_ok = field("Repository")
            .is_some_and(|r| repo_names.contains_key(r) || is_allowed(r))
            && field("RemoteRepos").map_or(true, |r| is_allowed(r));
        if !repo_ok {
            return Err(format!("{name} is not from the configured repository"));
        }
        requires.insert(name.to_string(), record_dependencies(pkg));
    }

    let mut reached = std::collections::HashSet::new();
    let mut queue = roots.into_iter().cloned().collect_vec();
    while let Some(name) = queue.pop() {
        if let Some(deps) = requires.get(&name) {
            if reached.insert(name) {
                queue.extend(deps.iter().cloned());
            }
        }
    }
    if let Some(extra) = requires.keys().filter(|p| !reached.contains(*p)).min() {
        return Err(format!(
            "it holds {extra}, which none of the requested packages requires"
        ));
    }
    Ok(())
}

/// Installs the lock's packages and returns the directories to put on the library path: one per
/// package, keyed by the R `major.minor` and `package_build_key`, so that builds sharing a
/// worker cache or the instance cache never see each other unless they would be identical.
async fn install<'a>(
    args: &mut JobHandlerInput<'a>,
    lockfile: &str,
    verbose: bool,
    install_verbose: bool,
    runtime: &RRuntime,
    jailed: bool,
) -> Result<Vec<String>, Error> {
    let lib_root = format!(
        "{}/r_site_library/{}/{}",
        *R_CACHE_DIR,
        CACHE_LAYOUT_VERSION,
        runtime.minor()
    );
    fs::create_dir_all(&lib_root).await?;

    let packages = parse_renv_lock(lockfile)?;

    // The configured mirror wins over the URL recorded in the lockfile, so a lockfile
    // resolved against CRAN still installs on an instance that can only reach the mirror.
    let custom_repo =
        configured_cran_repo_url(&args.job.id, &args.job.workspace_id, args.conn).await;
    let repo_of = |p: &RenvPackage| custom_repo.clone().unwrap_or_else(|| p.repo_url.clone());
    let closures = (0..packages.len())
        .map(|i| build_closure(&packages, i))
        .collect_vec();
    let keys = packages
        .iter()
        .zip(&closures)
        .map(|(p, closure)| {
            let built_from = std::iter::once(p).chain(closure.iter().map(|&j| &packages[j]));
            package_build_key(
                built_from.map(|q| (q.name.as_str(), q.version.as_str(), repo_of(q))),
                jailed,
            )
        })
        .collect_vec();
    let lib_dirs = packages
        .iter()
        .zip(&keys)
        .map(|(p, key)| format!("{lib_root}/{key}/{}_{}_outer", p.name, p.version))
        .collect_vec();
    if packages.is_empty() {
        return Ok(lib_dirs);
    }

    #[derive(Clone, Debug)]
    struct RPackagePayload {
        pkg: String,
        version: String,
        repo_url: String,
        /// The packages this one is built against, which a source build loads while installing.
        other_libs: Vec<String>,
    }

    // Build dependency graph for topological layering
    let mut graph = DependencyGraph::new();
    for (i, renv_pkg) in packages.iter().enumerate() {
        let handle = format!(
            "{}-{}-r{}-{}-{}",
            renv_pkg.name,
            renv_pkg.version,
            runtime.minor(),
            CACHE_LAYOUT_VERSION,
            keys[i]
        );
        // renv uses staged installation: it builds to a temp dir then rename()s onto
        // the target. If the target is a bind mount point, rename fails with
        // "target file already exists". We work around this by mounting the parent
        // (wrapper) dir at /install so renv can freely create /install/{pkg}/ via rename.
        let pkg_outer = lib_dirs[i].clone();
        let path = format!("{}/{}", pkg_outer, renv_pkg.name);
        let other_libs = closures[i]
            .iter()
            .map(|&j| lib_dirs[j].clone())
            .collect_vec();
        graph.insert(
            renv_pkg.name.clone(),
            RequiredDependency {
                path,
                _s3_handle: handle,
                display_name: format!("{} ({})", renv_pkg.name, renv_pkg.version),
                custom_payload: RPackagePayload {
                    pkg: renv_pkg.name.clone(),
                    version: renv_pkg.version.clone(),
                    repo_url: repo_of(renv_pkg),
                    other_libs,
                },
            },
            renv_pkg.dependencies.clone(),
        );
    }

    let job_dir = args.job_dir.to_owned();
    // A package build runs package code, which can leave files where the next R process reads
    // them at start-up. Each package gets a directory of its own under this one as its home,
    // /tmp and working directory, discarded with it after the install.
    let install_tmp = JobStagingDir::new(&job_dir, "r-install").await?;
    let install_tmp_path = install_tmp.path.clone();
    let rscript = runtime.rscript.clone();
    let lib_root_c = lib_root.clone();

    par_install_language_dependencies_seq(
        InstallDeps::Layered(graph),
        "r",
        "Rscript",
        false,
        *R_CONCURRENT_DOWNLOADS,
        move |dependency| {
            let job_dir = job_dir.clone();
            let install_home = format!("{install_tmp_path}/{}", dependency.custom_payload.pkg);
            std::fs::create_dir_all(&install_home)?;
            // pkg_outer is the wrapper dir mounted rw at /install inside nsjail.
            // renv creates /install/{pkg}/ inside it via staged rename.
            let pkg_outer = dependency
                .path
                .rsplit_once('/')
                .map(|(outer, _)| outer.to_string())
                .unwrap_or_default();
            std::fs::create_dir_all(&pkg_outer)?;

            let mut cmd = if jailed {
                let nsjail_proto = format!("{}.install.config.proto", Uuid::new_v4());
                let config_content = NSJAIL_CONFIG_INSTALL_R_CONTENT
                    .replace("{STAGING_DIR}", &install_home)
                    .replace("{PKG_DIR}", &pkg_outer)
                    .replace("{LIB_ROOT}", &lib_root_c)
                    .replace("{CLONE_NEWUSER}", &(!*DISABLE_NUSER).to_string())
                    .replace("{TRACING_PROXY_CA_CERT_PATH}", &*TRACING_PROXY_CA_CERT_PATH)
                    .replace("#{DEV}", DEV_CONF_NSJAIL);
                let _ = write_file(
                    &job_dir,
                    &nsjail_proto,
                    &config_content,
                )?;
                let mut cmd = Command::new(NSJAIL_PATH.as_str());
                cmd.args(vec![
                    "--config",
                    &format!("{job_dir}/{nsjail_proto}"),
                    "--",
                    rscript.as_str(),
                ]);
                cmd
            } else {
                Command::new(rscript.as_str())
            };

            let verbose_r = if verbose { "TRUE" } else { "FALSE" };
            let install_verbose_r = if install_verbose { "TRUE" } else { "FALSE" };
            let install_lib = if jailed { "/install".to_string() } else { pkg_outer.clone() };
            // The build reads no start-up file, user library or user Makevars: `--vanilla`
            // covers the Rscript process, and these variables the R processes it starts
            // (R CMD INSTALL and the processes that one starts), which do not get the flag.
            // Each names a file in this package's own home that does not exist, so R reads none.
            let home = if jailed { "/tmp".to_string() } else { install_home.clone() };
            let none = format!("{home}/.none");
            cmd.env_clear()
                .current_dir(&install_home)
                .env("PATH", PATH_ENV.as_str())
                // On Windows, renv needs SystemRoot (winsock init — without it DNS
                // and sockets fail) and LOCALAPPDATA to install.
                .envs(WIN_ENVS.to_vec())
                .envs(R_PROXY_ENVS.clone())
                .env("HOME", &home)
                .env("TMPDIR", &home)
                .env("RENV_PATHS_ROOT", format!("{home}/renv"))
                .envs(
                    [
                        "R_PROFILE_USER",
                        "R_ENVIRON_USER",
                        "R_PROFILE",
                        "R_ENVIRON",
                        "R_MAKEVARS_USER",
                        "R_LIBS_USER",
                    ]
                    .map(|var| (var, none.as_str())),
                )
                // The dependencies' libraries go through the environment, not the expression:
                // R silently ignores an -e over 10,000 bytes and exits 0, and a package with
                // many dependencies passes that in library paths alone.
                .env(
                    "WM_R_INSTALL_LIBS",
                    dependency.custom_payload.other_libs.join(R_LIBS_SEPARATOR),
                );
            cmd
                .args(&[
                    "--vanilla",
                    "-e",
                    &format!(
                        r#"options(repos = c(CRAN = "{repo}"), renv.verbose = {verbose_r}, renv.config.install.verbose = {install_verbose_r}, renv.config.restart.enabled = FALSE); renv::install("{pkg}@{version}", library = c("{lib}", strsplit(Sys.getenv("WM_R_INSTALL_LIBS"), .Platform$path.sep, fixed = TRUE)[[1]]), dependencies = FALSE)"#,
                        verbose_r = verbose_r,
                        install_verbose_r = install_verbose_r,
                        pkg = escape_r_double_quoted(&dependency.custom_payload.pkg),
                        version = escape_r_double_quoted(&dependency.custom_payload.version),
                        // Installs into the first library; a source build loads the package's
                        // dependencies from the others, which earlier layers installed.
                        lib = escape_r_double_quoted(&install_lib),
                        repo = escape_r_double_quoted(&dependency.custom_payload.repo_url),
                    ),
                    // install.packages fallback (no version pinning):
                    // &format!(
                    //     r#"install.packages("{pkg}", lib = "{lib}", repos = "{repo}", dependencies = FALSE, quiet = {quiet}, INSTALL_opts = "--no-test-load --no-lock")"#,
                    //     pkg = dependency.custom_payload.pkg,
                    //     lib = install_lib,
                    //     repo = dependency.custom_payload.repo_url,
                    //     quiet = quiet_flag,
                    // ),
                ])
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped());

            Ok(cmd)
        },
        None,
        &args.job.id,
        &args.job.workspace_id,
        args.worker_name,
        jailed,
        args.conn,
    )
    .await?;
    drop(install_tmp);

    Ok(lib_dirs)
}

async fn run<'a>(
    JobHandlerInput {
        occupancy_metrics,
        mem_peak,
        canceled_by,
        worker_name,
        job,
        conn,
        job_dir,
        shared_mount,
        client,
        envs,
        base_internal_url,
        parent_runnable_path,
        ..
    }: &mut JobHandlerInput<'a>,
    r_libs_user: Option<&str>,
    nsjail: bool,
    no_network: bool,
    runtime: &RRuntime,
) -> Result<(), Error> {
    let mut reserved_variables =
        get_reserved_variables(job, &client.token, conn, parent_runnable_path.clone()).await?;
    crate::strip_no_network_token(&mut reserved_variables, no_network);

    let child = if nsjail {
        append_logs(
            &job.id,
            &job.workspace_id,
            format!(
                "\n--- R CODE EXECUTION (nsjail) ---\n{}",
                if no_network { "no network\n" } else { "" }
            ),
            conn,
        )
        .await;

        let mut cmd = Command::new(NSJAIL_PATH.as_str());
        cmd.env_clear()
            .current_dir(*job_dir)
            .env("PATH", PATH_ENV.as_str())
            .env("BASE_INTERNAL_URL", base_internal_url)
            .envs(&reserved_variables)
            .envs(if no_network || !crate::passes_proxy_to_jobs() {
                vec![]
            } else {
                R_PROXY_ENVS.clone()
            })
            .envs(
                get_run_proxy_envs(
                    &ScriptLang::Rlang,
                    job.kind,
                    &job.id,
                    &job.workspace_id,
                    conn,
                    no_network,
                )
                .await?,
            );
        if let Some(lp) = r_libs_user {
            cmd.env("WM_R_LIBS", lp).env("R_LIBS_USER", lp);
        }
        cmd.args(vec![
            "--config",
            "run.config.proto",
            "--",
            runtime.rscript.as_str(),
            "main.r",
        ]);
        cmd.stdout(Stdio::piped()).stderr(Stdio::piped());

        write_file(
            job_dir,
            "run.config.proto",
            &NSJAIL_CONFIG_RUN_R_CONTENT
                .replace("{JOB_DIR}", job_dir)
                .replace("{SHARED_MOUNT}", &shared_mount)
                .replace("{R_CACHE_DIR}", &*R_CACHE_DIR)
                .replace("{TRACING_PROXY_CA_CERT_PATH}", &*TRACING_PROXY_CA_CERT_PATH)
                .replace("#{DEV}", DEV_CONF_NSJAIL)
                .replace(
                    "{TMP_MOUNT_BLOCK}",
                    &resolve_nsjail_tmp_mount_block(job_dir).await,
                )
                .replace("{CLONE_NEWUSER}", &(!*DISABLE_NUSER).to_string())
                .replace("{CLONE_NEWNET}", nsjail_clone_newnet(no_network))
                .replace(
                    "{ENVARS}",
                    &script_envars(
                        &envs,
                        &cmd,
                        &script_overrides(&["PATH", "BASE_INTERNAL_URL"], &reserved_variables),
                    ),
                ),
        )?;
        start_child_process(cmd, NSJAIL_PATH.as_str(), false).await?
    } else {
        append_logs(
            &job.id,
            &job.workspace_id,
            format!("\n--- R CODE EXECUTION ---\n"),
            conn,
        )
        .await;

        let rscript_executable = runtime.rscript.as_str();

        let args = vec!["main.r"];
        let mut cmd = build_command_with_isolation(rscript_executable, &args);

        cmd.env_clear()
            .current_dir(job_dir.to_owned())
            .env("PATH", PATH_ENV.as_str())
            .env("BASE_INTERNAL_URL", base_internal_url)
            .envs(reserved_variables)
            .envs(if crate::passes_proxy_to_jobs() {
                R_PROXY_ENVS.clone()
            } else {
                vec![]
            })
            .envs(
                get_proxy_envs_for_lang(
                    &ScriptLang::Rlang,
                    job.kind,
                    &job.id,
                    &job.workspace_id,
                    conn,
                )
                .await?,
            )
            .envs(envs);
        if let Some(lp) = r_libs_user {
            cmd.env("WM_R_LIBS", lp).env("R_LIBS_USER", lp);
        }

        cmd.stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());

        cmd.envs(WIN_ENVS.to_vec());
        start_child_process(cmd, rscript_executable, false).await?
    };
    handle_child::handle_child(
        &job.id,
        conn,
        mem_peak,
        canceled_by,
        child,
        nsjail,
        worker_name,
        &job.workspace_id,
        "r",
        job.timeout,
        false,
        &mut Some(occupancy_metrics),
        None,
        None,
    )
    .await?;
    Ok(())
}

fn wrap(inner_content: &str) -> Result<String, Error> {
    let sig = windmill_parse_helper::r_signature_blocking(
        &windmill_parse_helper::ParseCtx::NONE,
        inner_content,
    )?;
    let spread = sig
        .args
        .clone()
        .into_iter()
        .map(|Arg { name, .. }| format!("{name} = args${name}", name = name))
        .collect_vec()
        .join(", ");
    let wm_lib_path = format!("{}/r_libs/windmill.r", *R_CACHE_DIR);
    Ok(format!(
        r#"# An R's site Renviron may overwrite R_LIBS_USER (rocker images do), so the lock's
# libraries also come in through a variable of Windmill's own. R_LIBS_USER is still set for
# the R processes the script starts.
.libPaths(c(strsplit(Sys.getenv("WM_R_LIBS"), .Platform$path.sep, fixed = TRUE)[[1]], .libPaths()))
source("{wm_lib_path}")

suppressPackageStartupMessages({{
{inner_content}
}})

library(jsonlite)
args <- fromJSON("args.json")

tryCatch({{
    res <- main({spread})
    write(toJSON(res, auto_unbox = TRUE, null = "null"), "result.json")
}}, error = function(e) {{
    error_obj <- list(
        name = class(e)[1],
        message = conditionMessage(e),
        stack = paste(capture.output(traceback()), collapse = "\n")
    )
    write(toJSON(error_obj, auto_unbox = TRUE), "result.json")
    stop(e)
}})
"#,
        wm_lib_path = wm_lib_path,
        inner_content = inner_content,
        spread = spread,
    ))
}

#[cfg(test)]
mod tests {
    use super::{
        build_closure, check_resolved_lock, escape_r_double_quoted, package_build_key,
        parse_renv_lock, requested_r_version, restore_dir_write_permissions,
        rewrite_source_imports, strip_repo_credentials, validate_renv_package, version_matches,
        RDeps, DEFAULT_CRAN_REPO_URL,
    };

    #[test]
    fn test_rewrite_source_imports() {
        let code = "source(\"./lib/util\")\nsource(file = \"/f/shared/consts.r\", local = TRUE)\nsource(\"./data.R\")\n";
        // f/app/data is no script, so `./data.R` stays a file next to the job.
        let scripts = [
            ("f/app/lib/util".to_string(), String::new()),
            ("f/shared/consts".to_string(), String::new()),
        ];
        assert_eq!(
            rewrite_source_imports(code, "f/app/main", &scripts, "/tmp/wm_imports").unwrap(),
            "source(\"/tmp/wm_imports/f/app/lib/util.r\")\nsource(file = \"/tmp/wm_imports/f/shared/consts.r\", local = TRUE)\nsource(\"./data.R\")\n"
        );
    }

    #[test]
    fn test_r_version_annotation() {
        assert_eq!(
            requested_r_version("#r: 3.6\nmain <- function() 1").as_deref(),
            Some("3.6")
        );
        assert_eq!(
            requested_r_version("# r: 3.5.3\n").as_deref(),
            Some("3.5.3")
        );
        assert_eq!(
            requested_r_version("#r: 3.6  # old models\n").as_deref(),
            Some("3.6")
        );
        assert_eq!(requested_r_version("#r: 3.6x\n"), None);
        assert_eq!(requested_r_version("x <- 1 #r: 3.6\n"), None);
        assert_eq!(requested_r_version("#renv_verbose = true\n"), None);

        assert!(version_matches("3.6.2", "3.6"));
        assert!(version_matches("3.6.2", "3"));
        assert!(!version_matches("3.6.2", "3.6.3"));
        assert!(!version_matches("13.6.2", "3.6"));
        assert!(!version_matches("3.6", "3.6.2"));
    }

    #[test]
    fn test_a_lock_holding_only_renv_covers_nothing() {
        let deps = RDeps::parse("library(R6)\nx <- renv::status\nmain <- function() 1").unwrap();
        assert_eq!(deps.packages, vec!["R6", "jsonlite"]);
        let renv_only = r#"{"Packages": {"renv": {"Package": "renv", "Version": "1.2.0"}}}"#;
        assert_eq!(deps.lock_gaps(renv_only).unwrap(), vec!["R6", "jsonlite"]);
    }

    #[test]
    fn test_pins_key_the_cache_and_check_the_lock() {
        let code =
            "library(xgboost) # pin: xgboost@1.0.0.2\n# pin: Matrix@1.2-18\nmain <- function() 1\n";
        let deps = RDeps::parse(code).unwrap();
        assert!(deps
            .cache_key()
            .contains("#pin:Matrix@1.2-18\n#pin:xgboost@1.0.0.2"));

        let lock = r#"{"Packages": {
            "xgboost": {"Package": "xgboost", "Version": "1.7.8.1"},
            "Matrix": {"Package": "Matrix", "Version": "1.2-18"},
            "jsonlite": {"Package": "jsonlite", "Version": "1.8.8"}}}"#;
        assert_eq!(
            deps.lock_gaps(lock).unwrap(),
            vec!["xgboost@1.0.0.2 (locked 1.7.8.1)"]
        );

        let in_string = RDeps::parse("main <- function() \"# pin: R6@2.5.1\"\n").unwrap();
        assert!(in_string.pins.is_empty());

        for bad in [
            "# pin: xgboost",
            "# pin: x@1\n# pin: x@2",
            "# pin: x@1\");system(\"id",
        ] {
            assert!(RDeps::parse(bad).is_err(), "{bad:?} should be rejected");
        }
    }

    #[test]
    fn test_validate_renv_package_accepts_real() {
        for (n, v) in [
            ("ggplot2", "3.4.4"),
            ("data.table", "1.14.8"),
            ("Rcpp", "1.0.11"),
            ("renv", "1.0.3"),
            ("pkg", "1.2-3"),
            ("x", "0.9.8.9000"),
        ] {
            assert!(
                validate_renv_package(n, v).is_ok(),
                "{n}@{v} should be valid"
            );
        }
    }

    #[test]
    fn test_validate_renv_package_rejects_injection() {
        // name breakouts, version breakouts, leading non-letter, empty
        for (n, v) in [
            ("ggplot2\", library=system(\"id\"))#", "1.0"),
            ("ok", "1.0\"); system(\"id\"); (\""),
            ("ok", "1.0\\\"x"),
            ("9pkg", "1.0"),
            ("pkg name", "1.0"),
            ("ok", ""),
        ] {
            assert!(
                validate_renv_package(n, v).is_err(),
                "{n:?}@{v:?} should be rejected"
            );
        }
    }

    #[test]
    fn test_escape_r_double_quoted() {
        assert_eq!(escape_r_double_quoted(r#"a"b"#), r#"a\"b"#);
        assert_eq!(escape_r_double_quoted(r"a\b"), r"a\\b");
        // backslash escaped before quote so \" cannot be reinterpreted
        assert_eq!(escape_r_double_quoted(r#"\""#), r#"\\\""#);
    }

    #[test]
    fn test_parse_renv_lock_rejects_unsafe_name() {
        let lock = r#"{"Packages": {"evil": {"Package": "evil\"); system(\"id\"); (\"", "Version": "1.0"}}}"#;
        assert!(parse_renv_lock(lock).is_err());
    }

    #[test]
    fn test_parse_renv_lock_accepts_clean() {
        let lock = r#"{"Packages": {"ggplot2": {"Package": "ggplot2", "Version": "3.4.4"}}}"#;
        let pkgs = parse_renv_lock(lock).unwrap();
        assert_eq!(pkgs.len(), 1);
        assert_eq!(pkgs[0].name, "ggplot2");
    }

    #[test]
    fn test_roots_are_package_names() {
        let roots = RDeps::parse("library(dplyr)\nrequireNamespace(\"data.table\")\n")
            .unwrap()
            .roots()
            .unwrap();
        assert_eq!(roots, ["data.table", "dplyr", "jsonlite"]);
        for code in [
            "library(\"user/repo\")",
            "library(\"url::https://example.com/x.tar.gz\")",
            "requireNamespace(\"bioc::limma\")",
            "library(\"x\")",
        ] {
            assert!(RDeps::parse(code).unwrap().roots().is_err(), "{code}");
        }
    }

    #[test]
    fn test_resolved_lock_holds_only_requested_repository_packages() {
        let lock = |repo_url: &str, extra: &str| {
            format!(
                r#"{{"R": {{"Version": "4.6.1", "Repositories": [{{"Name": "CRAN", "URL": "{repo_url}"}}]}},
"Packages": {{
"renv": {{"Package": "renv", "Version": "1.2.0", "Source": "Repository", "Repository": "CRAN"}},
"lifecycle": {{"Package": "lifecycle", "Version": "1.0.5", "Source": "Repository", "Repository": "CRAN",
  "Depends": ["R (>= 3.6)"], "Imports": ["cli (>= 3.4.0)", "rlang (>= 1.1.0)"]}},
"cli": {{"Package": "cli", "Version": "3.6.6", "Source": "Repository", "Repository": "CRAN", "Imports": ["utils"]}},
"rlang": {{"Package": "rlang", "Version": "1.3.0", "Source": "Repository", "Repository": "CRAN"}}{extra}
}}}}"#
            )
        };
        let roots = ["lifecycle".to_string()];
        let mirror = "https://packages.example.com/cran";
        let allowed = [mirror, DEFAULT_CRAN_REPO_URL];
        let check = |l: &str| check_resolved_lock(l, &roots, &allowed);

        check(&lock(DEFAULT_CRAN_REPO_URL, "")).unwrap();
        check(&lock("https://packages.example.com/cran/", "")).unwrap();
        assert!(check(&lock("https://other.example.com", "")).is_err());

        let github = r#",
"gh": {"Package": "gh", "Version": "1.0", "Source": "GitHub", "RemoteType": "github"}"#;
        assert!(check(&lock(DEFAULT_CRAN_REPO_URL, github)).is_err());
        let other_repo = r#",
"x1": {"Package": "x1", "Version": "1.0", "Source": "Repository", "Repository": "https://other.example.com"}"#;
        assert!(check(&lock(DEFAULT_CRAN_REPO_URL, other_repo)).is_err());
        let unrequired = r#",
"glue": {"Package": "glue", "Version": "1.8.0", "Source": "Repository", "Repository": "CRAN"}"#;
        assert!(check(&lock(DEFAULT_CRAN_REPO_URL, unrequired)).is_err());

        // Posit Package Manager: the lock names the source URL of a configured binary URL, and
        // a binary may carry its binary URL in RemoteRepos.
        let ppm_binary = "https://packagemanager.posit.co/cran/__linux__/noble/latest";
        let ppm_allowed = [ppm_binary, DEFAULT_CRAN_REPO_URL];
        let ppm_check = |l: &str| check_resolved_lock(l, &roots, &ppm_allowed);
        let ppm_source = "https://packagemanager.posit.co/cran/latest";
        ppm_check(&lock(ppm_source, "")).unwrap();
        ppm_check(&lock(ppm_binary, "")).unwrap();
        let binary_dep = |repo: &str| {
            lock(ppm_source, "").replace(
                r#""Repository": "CRAN", "Imports": ["utils"]"#,
                &format!(r#""Repository": "CRAN", "RemoteRepos": "{repo}", "Imports": ["utils"]"#),
            )
        };
        ppm_check(&binary_dep(ppm_binary)).unwrap();
        ppm_check(&binary_dep(ppm_source)).unwrap();
        for other in [
            "https://other.example.com/cran/__linux__/noble/latest",
            "https://packagemanager.posit.co/bioconductor/__linux__/noble/latest",
        ] {
            assert!(ppm_check(&binary_dep(other)).is_err(), "{other}");
            assert!(ppm_check(&lock(other, "")).is_err(), "{other}");
        }
        assert!(check(&lock(ppm_source, "")).is_err());
    }

    #[test]
    fn test_package_build_key_covers_what_the_build_is_built_against() {
        let lock = |c_version: &str, c_repo: &str, d_version: &str| {
            format!(
                r#"{{"R": {{"Version": "4.4.1", "Repositories": [
                    {{"Name": "CRAN", "URL": "https://cloud.r-project.org"}},
                    {{"Name": "OTHER", "URL": "{c_repo}"}}]}},
                "Packages": {{
                "a": {{"Package": "a", "Version": "1.0", "Repository": "CRAN", "Depends": ["R (>= 4.0)"], "Imports": ["b (>= 1.0)", "utils"]}},
                "b": {{"Package": "b", "Version": "1.0", "Repository": "CRAN", "LinkingTo": "c"}},
                "c": {{"Package": "c", "Version": "{c_version}", "Repository": "OTHER"}},
                "d": {{"Package": "d", "Version": "{d_version}", "Repository": "CRAN"}}}}}}"#
            )
        };
        let key_of_a = |lock: &str, sandboxed: bool| {
            let packages = parse_renv_lock(lock).unwrap();
            let a = packages.iter().position(|p| p.name == "a").unwrap();
            let closure = build_closure(&packages, a);
            let built_from = std::iter::once(a).chain(closure).map(|i| &packages[i]);
            package_build_key(
                built_from.map(|p| (p.name.as_str(), p.version.as_str(), p.repo_url.clone())),
                sandboxed,
            )
        };
        let base = key_of_a(&lock("2.0", "https://other.example.com/cran", "1.0"), true);

        // A package the build does not use leaves the key, and so the shared build, unchanged.
        assert_eq!(
            base,
            key_of_a(&lock("2.0", "https://other.example.com/cran", "9.9"), true)
        );
        // Credentials and a trailing slash in a repository URL do not change it either.
        assert_eq!(
            base,
            key_of_a(
                &lock("2.0", "https://u:secret@other.example.com/cran/", "1.0"),
                true
            )
        );
        // A dependency reached through Imports then LinkingTo is part of it: its version and
        // its repository.
        assert_ne!(
            base,
            key_of_a(&lock("2.1", "https://other.example.com/cran", "1.0"), true)
        );
        assert_ne!(
            base,
            key_of_a(
                &lock("2.0", "https://elsewhere.example.com/cran", "1.0"),
                true
            )
        );
        // A build made outside the install sandbox never shares a key with one made inside it.
        assert_ne!(
            base,
            key_of_a(&lock("2.0", "https://other.example.com/cran", "1.0"), false)
        );
    }

    #[test]
    fn test_strip_repo_credentials() {
        let lock = r#"{"R":{"Version":"4.4.1","Repositories":[{"Name":"CRAN","URL":"https://u:s3cret@nexus.example.com/repository/cran"}]},"Packages":{}}"#;
        let stripped = strip_repo_credentials(lock.to_string());
        assert!(!stripped.contains("s3cret") && !stripped.contains("u:"));
        assert!(stripped.contains("https://nexus.example.com/repository/cran"));

        let clean =
            r#"{"R":{"Repositories":[{"Name":"CRAN","URL":"https://cloud.r-project.org"}]}}"#;
        assert_eq!(strip_repo_credentials(clean.to_string()), clean);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn staging_dir_with_write_protected_dirs_is_removed() {
        use std::os::unix::fs::PermissionsExt;
        let tmp = tempfile::tempdir().unwrap();
        let job_dir = tmp.path().to_str().unwrap();
        let staging = crate::common::JobStagingDir::new(job_dir, "r-resolve")
            .await
            .unwrap();
        let locked = std::path::Path::new(&staging.path).join(".cache/sandbox/lib");
        std::fs::create_dir_all(locked.join("pkg")).unwrap();
        std::fs::write(locked.join("pkg/DESCRIPTION"), "Package: pkg").unwrap();
        std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o555)).unwrap();
        let path = staging.path.clone();

        restore_dir_write_permissions(&path).await;
        drop(staging);
        for _ in 0..100 {
            if !std::path::Path::new(&path).exists() {
                return;
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
        panic!("{path} was not removed");
    }
}
