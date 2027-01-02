use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    process::Stdio,
};

use crate::global_cache::save_cache;
use anyhow::{anyhow, bail};
use itertools::Itertools;
use serde_json::value::RawValue;
use tokio::{
    fs::{create_dir_all, metadata, remove_dir_all, File},
    io::AsyncWriteExt,
    process::Command,
};
use uuid::Uuid;
#[cfg(windows)]
use windmill_common::worker::copy_dir_recursively;
use windmill_common::{
    error::{self, Error},
    utils::calculate_hash,
    worker::{write_file, Connection},
};
use windmill_parser::Arg;
use windmill_queue::{append_logs, CanceledBy, MiniPulledJob};

use crate::{
    common::{
        build_command_with_isolation, copy_regular_file, create_args_and_out_file,
        get_reserved_variables, read_result, resolve_job_timeout, resolve_nsjail_timeout,
        resolve_nsjail_tmp_mount_block, script_envars, script_overrides, start_child_process,
        JobStagingDir, OccupancyMetrics, DEV_CONF_NSJAIL,
    },
    handle_child, is_sandboxing_enabled, read_ee_registry_bool_with_workspace_override,
    read_ee_registry_with_workspace_override,
    universal_pkg_installer::{par_install_language_dependencies_all_at_once, RequiredDependency},
    worker_utils::JobPingHeartbeat,
    COURSIER_CACHE_DIR, DISABLE_NUSER, JAVA_CACHE_DIR, JAVA_HOME_DIR, MAVEN_REPOS,
    NO_DEFAULT_MAVEN, NSJAIL_PATH, PATH_ENV, PROXY_ENVS,
};
use windmill_common::client::AuthedClient;

lazy_static::lazy_static! {
    static ref JAVA_CONCURRENT_DOWNLOADS: usize = std::env::var("JAVA_CONCURRENT_DOWNLOADS").ok().map(|flag| flag.parse().unwrap_or(20)).unwrap_or(20);
    static ref JAVA_PATH: String = std::env::var("JAVA_PATH").unwrap_or_else(|_| "/usr/bin/java".to_string());
    static ref JAVAC_PATH: String = std::env::var("JAVAC_PATH").unwrap_or_else(|_| "/usr/bin/javac".to_string());
    static ref CS_PATH: String = std::env::var("COURSIER_PATH").unwrap_or_else(|_| "/usr/bin/coursier".to_string());
    static ref STOREPASS: String = std::env::var("JAVA_STOREPASS").unwrap_or("123456".into());
    static ref TRUST_STORE_PATH: String = std::env::var("JAVA_TRUST_STORE_PATH").unwrap_or("/usr/local/share/ca-certificates/truststore.jks".into());
}

const NSJAIL_CONFIG_RUN_JAVA_CONTENT: &str = include_str!("../nsjail/run.java.config.proto");
const NSJAIL_CONFIG_BUILD_JAVA_CONTENT: &str = include_str!("../nsjail/build.java.config.proto");
const JAVA_SOURCES_DIR: &str = "src/main/java/net/script";
const JAVA_CLASSES_DIR: &str = "target";
const JAVA_GENERATED_SOURCES_DIR: &str = "generated-sources";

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
    pub shared_mount: &'a str,
    pub worker_name: &'a str,
    pub modules: Option<&'a HashMap<String, windmill_common::scripts::ScriptModule>>,
}

pub async fn handle_java_job<'a>(mut args: JobHandlerInput<'a>) -> Result<Box<RawValue>, Error> {
    // --- Prepare ---
    {
        prepare(&mut args).await?;
    }
    // --- Generate Lockfile ---

    let deps = resolve(
        &args.job.id,
        &args.inner_content,
        &args.job_dir,
        &args.conn,
        &args.job.workspace_id,
    )
    .await?;

    // --- Install ---

    let Installed { classpath, repository_dir } = install(&mut args, deps).await?;

    // --- Build .java files ---
    {
        compile(&mut args, &classpath, &repository_dir).await?;
    }
    // --- Run ---
    {
        run(&mut args, &classpath, &repository_dir).await?;
    }
    // --- Retrieve results ---
    {
        read_result(&args.job_dir, None).await
    }
}

async fn prepare<'a>(
    JobHandlerInput { job, conn, job_dir, client, .. }: &mut JobHandlerInput<'a>,
) -> Result<(), Error> {
    create_args_and_out_file(&client, job, job_dir, conn).await?;
    Ok(())
}

async fn write_sources(dir: &str, inner_content: &str) -> Result<(), Error> {
    let app_path = format!("{dir}/{JAVA_SOURCES_DIR}");
    create_dir_all(&app_path).await?;
    File::create(format!("{app_path}/App.java"))
        .await?
        .write_all(&wrap(inner_content)?.into_bytes())
        .await?;
    File::create(format!("{app_path}/Main.java"))
        .await?
        .write_all(
            &format!(
                "package net.script;\n{MINI_CLIENT_IMPORTS}\n{}\n{MINI_CLIENT}",
                inner_content
            )
            .into_bytes(),
        )
        .await?;
    Ok(())
}

/// A part of a Maven coordinate (group, artifact, version, attribute value): starts with a
/// letter, a digit or `_`, then only `.`, `-`, `+` besides those. Also what the install step
/// turns into a path under the repository dir, so `.`/`..` and option-like values are out.
fn is_coordinate_part(s: &str) -> bool {
    let mut chars = s.chars();
    chars
        .next()
        .is_some_and(|c| c.is_ascii_alphanumeric() || c == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-' | '+'))
}

/// A requirement's version: a coordinate part, or a Maven range such as `[1.0,2.0)`.
fn is_requirement_version(s: &str) -> bool {
    let Some(inner) = s
        .strip_prefix(['[', '('])
        .and_then(|s| s.strip_suffix([']', ')']))
    else {
        return is_coordinate_part(s);
    };
    let bounds = inner.split(',').collect_vec();
    bounds.len() <= 2
        && bounds.iter().any(|b| !b.is_empty())
        && bounds.iter().all(|b| b.is_empty() || is_coordinate_part(b))
}

/// Checks a `//requirements:` line is a dependency for Coursier to resolve and nothing else:
/// `group:artifact:version` (or Scala's `group::artifact:version` and
/// `group:::artifact:version`), the version possibly a range, optionally followed by
/// `,classifier=<c>`, `,type=<t>` or `,ext=<e>`. Repositories come only from the instance and
/// workspace settings.
fn validate_requirement(line: &str) -> Result<(), Error> {
    // a range's own comma is not an attribute separator
    let coordinate_end = line
        .find(|c| c == '[' || c == '(')
        .and_then(|start| line[start..].find([']', ')']).map(|end| start + end + 1))
        .unwrap_or(0);
    let (coordinate, attributes) = match line[coordinate_end..].find(',') {
        Some(i) => line.split_at(coordinate_end + i),
        None => (line, ""),
    };
    let mut attributes = attributes.split(',').skip(1);
    let parts = coordinate.split(':').collect_vec();
    let (group, artifact, version) = match parts[..] {
        [group, artifact, version]
        | [group, "", artifact, version]
        | [group, "", "", artifact, version] => (group, artifact, version),
        _ => ("", "", ""),
    };
    let valid = is_coordinate_part(group)
        && is_coordinate_part(artifact)
        && is_requirement_version(version)
        && attributes.all(|attribute| {
            attribute.split_once('=').is_some_and(|(key, value)| {
                matches!(key, "classifier" | "type" | "ext") && is_coordinate_part(value)
            })
        });
    if valid {
        Ok(())
    } else {
        Err(Error::ExecutionErr(format!(
            "invalid requirement `{line}`: expected a Maven coordinate `group:artifact:version` \
            (or `group::artifact:version` / `group:::artifact:version`, the version possibly a \
            range such as `[1.0,2.0)`), \
            optionally followed by `,classifier=<classifier>`, `,type=<type>` or `,ext=<extension>`"
        )))
    }
}

fn parse_requirements(code: &str) -> Result<Vec<String>, Error> {
    let Some((pos, _)) = code
        .lines()
        .find_position(|x| x.starts_with("//requirements:") || x.starts_with("// requirements:"))
    else {
        return Ok(vec![]);
    };
    code.lines()
        .skip(pos + 1)
        .map_while(|x| {
            x.starts_with("//")
                .then(|| x.replace("//", "").trim().to_owned())
        })
        .filter(|x| !x.is_empty())
        .map(|x| validate_requirement(&x).map(|()| x))
        .collect()
}

/// Returns the java home dir to use. If a workspace-specific maven_settings_xml
/// override exists, writes it to `job_dir/.m2/settings.xml` and returns `job_dir`.
/// Otherwise returns the global JAVA_HOME_DIR.
async fn get_java_home_with_ws_settings(
    job_id: &Uuid,
    w_id: &str,
    job_dir: &str,
    conn: &Connection,
) -> String {
    let ws_settings_xml = crate::workspace_registry_overrides(w_id, conn)
        .await
        .get_str("maven_settings_xml")
        .map(str::to_string);
    if let Some(ref content) = ws_settings_xml {
        if !content.trim().is_empty() {
            if cfg!(feature = "enterprise") {
                let m2_dir = format!("{job_dir}/.m2");
                if let Err(e) = create_dir_all(&m2_dir).await {
                    tracing::error!("Failed to create per-job .m2 directory: {e:#}");
                    return JAVA_HOME_DIR.to_string();
                }
                if let Err(e) =
                    windmill_common::worker::write_file(&m2_dir, "settings.xml", content)
                {
                    tracing::error!("Failed to write per-job Maven settings.xml: {e:#}");
                    return JAVA_HOME_DIR.to_string();
                }
                tracing::debug!(
                    "Using workspace-specific Maven settings.xml for job {} in workspace {}",
                    job_id,
                    w_id
                );
                return job_dir.to_string();
            } else {
                append_logs(
                    job_id,
                    w_id,
                    "Private registry (maven settings.xml) configuration ignored: this feature requires Windmill Enterprise Edition\n".to_string(),
                    conn,
                )
                .await;
            }
        }
    }
    JAVA_HOME_DIR.to_string()
}

pub async fn resolve<'a>(
    job_id: &Uuid,
    code: &str,
    job_dir: &str,
    conn: &Connection,
    w_id: &str,
) -> Result<String, Error> {
    let deps = {
        let specified_deps = parse_requirements(code)?;

        let mut deps = vec![
            // Default requirements
            "com.fasterxml.jackson.core:jackson-databind:2.9.8".to_owned(),
        ];
        deps.extend(specified_deps);
        deps.join("\n")
    };

    let ws_suffix = crate::workspace_registry_cache_suffix(w_id, conn).await;
    let req_hash = format!("java-{}{ws_suffix}", calculate_hash(&deps));
    if let Connection::Sql(db) = conn {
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
    let lock = {
        append_logs(
            job_id,
            w_id,
            format!("\n--- RESOLVING LOCKFILE ---\n"),
            &conn,
        )
        .await;

        let mut cmd = Command::new(if cfg!(windows) {
            "java"
        } else {
            JAVA_PATH.as_str()
        });
        let java_home = get_java_home_with_ws_settings(job_id, w_id, job_dir, conn).await;
        cmd.env_clear()
            .current_dir(job_dir.to_owned())
            .env("PATH", PATH_ENV.as_str())
            .env("HOME", &java_home)
            .env("COURSIER_CACHE", &*COURSIER_CACHE_DIR)
            .envs(PROXY_ENVS.clone());

        // Configure proxies
        {
            let jps = parse_proxy(PROXY_ENVS.clone())?;
            if let Some(val) = jps.https_host {
                cmd.arg(&format!("-Dhttps.proxyHost={}", val));
            }
            if let Some(val) = jps.https_port {
                cmd.arg(&format!("-Dhttps.proxyPort={}", val));
            }
            if let Some(val) = jps.http_host {
                cmd.arg(&format!("-Dhttp.proxyHost={}", val));
            }
            if let Some(val) = jps.http_port {
                cmd.arg(&format!("-Dhttp.proxyPort={}", val));
            }
            if let Some(val) = jps.no_proxy {
                cmd.arg(&format!("-Dhttp.nonProxyHosts=\"{}\"", val));
            }
        }
        cmd.arg(&format!("-Duser.home={}", java_home));
        if metadata(TRUST_STORE_PATH.clone()).await.is_ok() {
            cmd.args(&[
                &format!("-Djavax.net.ssl.trustStore={}", *TRUST_STORE_PATH),
                &format!("-Djavax.net.ssl.trustStorePassword={}", *STOREPASS),
            ]);
        }
        let no_default = get_no_default(*job_id, w_id, conn).await;
        cmd.args(&[
            "-jar",
            &CS_PATH,
            "resolve",
            &no_default,
            "--parallel",
            &format!("{}", *JAVA_CONCURRENT_DOWNLOADS),
            "--cache",
            &*COURSIER_CACHE_DIR,
        ])
        .args(&get_repos(job_id, w_id, conn).await)
        .arg("--")
        .args(&deps.split("\n").collect_vec())
        .stderr(Stdio::piped());

        #[cfg(windows)]
        {
            cmd.env("SystemRoot", crate::SYSTEM_ROOT.as_str())
                .env("USERPROFILE", crate::USERPROFILE_ENV.as_str())
                .env(
                    "TMP",
                    std::env::var("TMP").unwrap_or_else(|_| String::from("/tmp")),
                );
        }
        // The lockfile has to be read from a clean stdout, so this cannot go through handle_child's
        // polling loop. That leaves resolution with neither a ping nor a time bound of its own: it
        // needs the heartbeat not to be reaped as a zombie mid-resolution, and the timeout so a
        // wedged registry connection cannot park the job in `running` forever.
        let (timeout, ..) = resolve_job_timeout(conn, w_id, *job_id, None).await;
        let _heartbeat = JobPingHeartbeat::start(conn, *job_id, "java lockfile resolution");
        crate::common::restrict_network(cmd.as_std_mut());
        let output = windmill_common::child_process::output_with_timeout(cmd, timeout)
            .await?
            .ok_or_else(|| {
                Error::ExecutionErr(format!(
                    "resolving the java lockfile timed out after {}s",
                    timeout.as_secs()
                ))
            })?;
        // Check if the command was successful
        if output.status.success() {
            String::from_utf8(output.stdout).expect("Failed to convert output to String")
        } else {
            let stderr =
                String::from_utf8(output.stderr).expect("Failed to convert error output to String");
            return Err(error::Error::internal_err(stderr));
        }
    };

    if let Connection::Sql(db) = conn {
        sqlx::query!(
        "INSERT INTO pip_resolution_cache (hash, lockfile, expiration) VALUES ($1, $2, now() + ('5 mins')::interval) ON CONFLICT (hash) DO UPDATE SET lockfile = EXCLUDED.lockfile",
        req_hash,
            lock.clone(),
        )
        .fetch_optional(db)
        .await?;
    }

    append_logs(job_id, w_id, format!("\n{}", &lock), &conn).await;
    Ok(lock)
}

#[derive(Clone, Debug, PartialEq)]
struct Coordinate {
    group: String,
    artifact: String,
    version: String,
}

impl Coordinate {
    /// `group:artifact:version`, `group:artifact:type:version` or
    /// `group:artifact:type:classifier:version`, as coursier writes them.
    fn parse(coord: &str) -> Option<Self> {
        let parts = coord.split(':').collect_vec();
        if !(3..=5).contains(&parts.len()) {
            return None;
        }
        let (group, artifact, version) = (parts[0], parts[1], parts[parts.len() - 1]);
        [group, artifact, version]
            .into_iter()
            .all(is_coordinate_part)
            .then(|| Coordinate {
                group: group.to_owned(),
                artifact: artifact.to_owned(),
                version: version.to_owned(),
            })
    }

    fn components(&self) -> Vec<&str> {
        self.group
            .split('.')
            .chain([self.artifact.as_str(), self.version.as_str()])
            .collect()
    }
}

/// The directory a job's dependencies are installed in, one `<group as path>/<artifact>/
/// <version>` directory each, and the only part of the java cache its compile and run sandboxes
/// mount. Workspaces with registry overrides resolve against their own repositories, so they
/// get a directory of their own. `artifacts` rather than `JAVA_REPOSITORY_DIR`, together with
/// [`ARTIFACT_HANDLE_PREFIX`], keeps directories and object-store entries installed under an
/// earlier layout from being taken as installed.
fn repository_dir(ws_scope: Option<&str>) -> String {
    match ws_scope {
        None => format!("{}/artifacts/shared", *JAVA_CACHE_DIR),
        Some(scope) => format!("{}/artifacts/ws/{scope}", *JAVA_CACHE_DIR),
    }
}
const ARTIFACT_HANDLE_PREFIX: &str = "artifact";

struct Installed {
    classpath: String,
    repository_dir: String,
}

async fn install<'a>(
    JobHandlerInput { worker_name, job, conn, job_dir, .. }: &mut JobHandlerInput<'a>,
    deps: String,
) -> Result<Installed, Error> {
    let ws_scope = crate::workspace_registry_overrides(&job.workspace_id, conn)
        .await
        .cache_scope;
    let repository_dir = repository_dir(ws_scope.as_deref());
    let ws_suffix = ws_scope
        .map(|scope| format!(":ws:{scope}"))
        .unwrap_or_default();
    let deps = deps
        .lines()
        .map(|line| {
            let unparsed_dep = line.replace(":jar", "").replace(":lib", "");
            let mut it = unparsed_dep.split(":");

            match (it.next(), it.next(), it.next()) {
                (Some(group_id), Some(artifact_id), Some(version))
                    if [group_id, artifact_id, version]
                        .into_iter()
                        .all(is_coordinate_part) =>
                {
                    let path = format!(
                        "{repository_dir}/{}/{artifact_id}/{version}",
                        group_id.replace(".", "/")
                    );
                    Ok(RequiredDependency {
                        path,
                        _s3_handle: format!(
                            "{ARTIFACT_HANDLE_PREFIX}:{group_id}:{artifact_id}:{version}{ws_suffix}"
                        ),
                        display_name: format!("{artifact_id}:{version}"),
                        custom_payload: Coordinate {
                            group: group_id.to_owned(),
                            artifact: artifact_id.to_owned(),
                            version: version.to_owned(),
                        },
                    })
                }
                _ => anyhow::bail!("{line} is not parsable"),
            }
        })
        .collect::<anyhow::Result<Vec<RequiredDependency<_>>>>()?;

    let classpath = deps
        .clone()
        .into_iter()
        .map(|RequiredDependency { path, .. }| path + "/*")
        .collect_vec()
        .join(":")
        + ":target";

    #[cfg(windows)]
    let classpath = classpath.replace(":", ";");

    tracing::debug!(
        workspace_id = %job.workspace_id,
        "JAVA classpath: {}", &classpath
    );
    let java_home = get_java_home_with_ws_settings(&job.id, &job.workspace_id, job_dir, conn).await;
    let (repos, no_default, trust_store_metadata) = (
        get_repos(&job.id, &job.workspace_id, conn).await,
        get_no_default(job.id, &job.workspace_id, conn).await,
        metadata(TRUST_STORE_PATH.clone()).await,
    );
    let job_dir = job_dir.to_owned();
    let fetch_dir = format!("{}/tmp-fetch-{}", *JAVA_CACHE_DIR, Uuid::new_v4());
    // the report lists the file coursier fetched for each coordinate; it sits beside the
    // fetch dir so that it cannot be mistaken for a downloaded file
    let report_path = format!("{fetch_dir}.json");
    let (cmd_fetch_dir, postinstall_fetch_dir) = (fetch_dir.clone(), fetch_dir.clone());
    let (cmd_report_path, postinstall_report_path) = (report_path.clone(), report_path.clone());
    let installed = par_install_language_dependencies_all_at_once(
        deps,
        "java",
        "java",
        true,
        *JAVA_CONCURRENT_DOWNLOADS,
        true,
        move |dependencies| {
            let mut cmd = Command::new(if cfg!(windows) {
                "java"
            } else {
                JAVA_PATH.as_str()
            });
            let artifacts = dependencies
                .into_iter()
                .map(|RequiredDependency { custom_payload: c, .. }| {
                    format!("{}:{}:{}", c.group, c.artifact, c.version)
                })
                .collect::<Vec<String>>();
            cmd.env_clear()
                .current_dir(&job_dir)
                .env("PATH", PATH_ENV.as_str())
                .env("HOME", &java_home)
                .env("COURSIER_CACHE", &*COURSIER_CACHE_DIR)
                .envs(PROXY_ENVS.clone());
            // Configure proxies
            {
                let jps = parse_proxy(PROXY_ENVS.clone())?;
                if let Some(val) = jps.https_host {
                    cmd.arg(&format!("-Dhttps.proxyHost={}", val));
                }
                if let Some(val) = jps.https_port {
                    cmd.arg(&format!("-Dhttps.proxyPort={}", val));
                }
                if let Some(val) = jps.http_host {
                    cmd.arg(&format!("-Dhttp.proxyHost={}", val));
                }
                if let Some(val) = jps.http_port {
                    cmd.arg(&format!("-Dhttp.proxyPort={}", val));
                }
                if let Some(val) = jps.no_proxy {
                    cmd.arg(&format!("-Dhttp.nonProxyHosts=\"{}\"", val));
                }
            }

            cmd.arg(&format!("-Duser.home={}", java_home));
            if trust_store_metadata.is_ok() {
                cmd.args(&[
                    &format!("-Djavax.net.ssl.trustStore={}", *TRUST_STORE_PATH),
                    &format!("-Djavax.net.ssl.trustStorePassword={}", *STOREPASS),
                ]);
            }
            cmd.args(&[
                "-jar",
                &CS_PATH,
                "fetch",
                &no_default,
                "--quiet",
                "--parallel",
                &format!("{}", *JAVA_CONCURRENT_DOWNLOADS),
                "--cache",
                &cmd_fetch_dir,
                "--json-output-file",
                &cmd_report_path,
            ])
            .args(&repos)
            .arg("--intransitive")
            .args(artifacts)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
            #[cfg(windows)]
            {
                cmd.env("SystemRoot", crate::SYSTEM_ROOT.as_str())
                    .env("USERPROFILE", crate::USERPROFILE_ENV.as_str())
                    .env(
                        "TMP",
                        std::env::var("TMP").unwrap_or_else(|_| String::from("/tmp")),
                    );
            }

            Ok(cmd)
        },
        async move |dependencies| {
            Ok(move_to_repository(
                &postinstall_fetch_dir,
                &postinstall_report_path,
                &dependencies,
            )
            .await?)
        },
        &job.id,
        &job.workspace_id,
        worker_name,
        is_sandboxing_enabled(),
        conn,
    )
    .await;

    // coursier failing against the registry bails before the postinstall step ever runs, so the
    // cache it was writing into has to be reclaimed on every path out
    match remove_dir_all(&fetch_dir).await {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
            tracing::warn!("could not remove java fetch dir {fetch_dir}: {e}")
        }
        _ => {}
    }
    match tokio::fs::remove_file(&report_path).await {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
            tracing::warn!("could not remove java fetch report {report_path}: {e}")
        }
        _ => {}
    }
    installed?;
    Ok(Installed { classpath, repository_dir })
}

#[derive(serde::Deserialize)]
struct FetchReport {
    dependencies: Vec<FetchedArtifact>,
}

#[derive(serde::Deserialize)]
struct FetchedArtifact {
    coord: String,
    file: Option<String>,
}

/// Whether `file` is where coursier caches an artifact of `coordinate`:
/// `<fetch_dir>/<scheme>/<host>/<registry url path>/<group as path>/<artifact>/<version>/
/// <artifact>-<version>[-<classifier>].<ext>`.
fn is_artifact_of(fetch_dir: &Path, file: &Path, coordinate: &Coordinate) -> bool {
    let Ok(below) = file.strip_prefix(fetch_dir) else {
        return false;
    };
    let mut components = vec![];
    for component in below.components() {
        match component {
            std::path::Component::Normal(c) => match c.to_str() {
                Some(c) => components.push(c),
                None => return false,
            },
            _ => return false,
        }
    }
    let Some((file_name, dir)) = components.split_last() else {
        return false;
    };
    let expected_dir = coordinate.components();
    let Some(rest) = file_name
        .strip_prefix(&format!("{}-{}", coordinate.artifact, coordinate.version))
        .or_else(|| strip_snapshot_build(file_name, coordinate))
    else {
        return false;
    };
    let named_after_coordinate = match rest.strip_prefix('-') {
        Some(classified) => classified
            .split_once('.')
            .is_some_and(|(classifier, ext)| !classifier.is_empty() && !ext.is_empty()),
        None => rest.strip_prefix('.').is_some_and(|ext| !ext.is_empty()),
    };
    // at least a scheme and a host above the maven layout
    named_after_coordinate && dir.len() >= expected_dir.len() + 2 && dir.ends_with(&expected_dir)
}

/// What follows `<artifact>-<base>-<yyyyMMdd.HHmmss>-<build>` in the name of a `<base>-SNAPSHOT`
/// file a repository serves under its timestamped build.
fn strip_snapshot_build<'a>(file_name: &'a str, coordinate: &Coordinate) -> Option<&'a str> {
    let base = coordinate.version.strip_suffix("-SNAPSHOT")?;
    let build = file_name.strip_prefix(&format!("{}-{base}-", coordinate.artifact))?;
    let digits = |s: &'a str, n: usize| {
        (s.len() >= n && s.as_bytes()[..n].iter().all(u8::is_ascii_digit)).then(|| &s[n..])
    };
    let rest = digits(build, 8)?.strip_prefix('.')?;
    let rest = digits(rest, 6)?.strip_prefix('-')?;
    let number_len = rest
        .find(|c: char| !c.is_ascii_digit())
        .unwrap_or(rest.len());
    (number_len > 0).then(|| &rest[number_len..])
}

/// Installs each dependency from the files coursier's fetch report gives for its coordinate,
/// into the `<group as path>/<artifact>/<version>` directory the classpath is built from. Only
/// those files are installed, and only when each sits at the coordinate's own path in the fetch
/// dir; a dependency with a file anywhere else fails the whole install. A module without an
/// artifact (a pom-only module, or one relocated to the coordinate listed beside it) is
/// installed as an empty directory.
async fn move_to_repository(
    fetch_dir: &str,
    report_path: &str,
    deps: &[RequiredDependency<Coordinate>],
) -> anyhow::Result<()> {
    let report: FetchReport = serde_json::from_slice(
        &tokio::fs::read(report_path)
            .await
            .map_err(|e| anyhow!("could not read coursier's fetch report {report_path}: {e}"))?,
    )
    .map_err(|e| anyhow!("could not parse coursier's fetch report {report_path}: {e}"))?;
    let fetch_dir = PathBuf::from(fetch_dir);

    let mut installs = vec![];
    let mut missing = vec![];
    for dep in deps {
        let files = report
            .dependencies
            .iter()
            .filter(|fetched| {
                Coordinate::parse(&fetched.coord).as_ref() == Some(&dep.custom_payload)
            })
            .filter_map(|fetched| fetched.file.as_deref().map(PathBuf::from))
            .collect_vec();
        if files
            .iter()
            .all(|f| is_artifact_of(&fetch_dir, f, &dep.custom_payload))
        {
            installs.push((dep, files));
        } else {
            missing.push(dep.display_name.as_str());
        }
    }
    if !missing.is_empty() {
        missing.sort();
        bail!(
            "the configured maven repositories did not serve: {}. \
            Coursier reported success but fetched their artifact outside their own path.",
            missing.join(", ")
        );
    }

    for (dep, files) in installs {
        match remove_dir_all(&dep.path).await {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e)?,
            _ => {}
        }
        create_dir_all(&dep.path).await?;
        for file in files {
            let name = file
                .file_name()
                .ok_or_else(|| anyhow!("{} has no file name", file.display()))?;
            copy_regular_file(
                &file.to_string_lossy(),
                &PathBuf::from(&dep.path).join(name).to_string_lossy(),
            )
            .await?;
        }
    }
    Ok(())
}

async fn compile<'a>(
    JobHandlerInput {
        occupancy_metrics,
        mem_peak,
        canceled_by,
        worker_name,
        job,
        conn,
        job_dir,
        inner_content,
        requirements_o,
        modules,
        ..
    }: &mut JobHandlerInput<'a>,
    classpath: &'a str,
    repository_dir: &str,
) -> Result<(), Error> {
    // The cached artifact is the whole `target/` dir, and companion modules are written
    // into the job dir before this runs, so their content can land in it.
    fn compute_hash(
        code: &str,
        requirements_o: Option<&String>,
        modules: Option<&HashMap<String, windmill_common::scripts::ScriptModule>>,
    ) -> String {
        // length-prefixed so that no other split of the same bytes into code and lockfile
        // shares the key
        let base = format!(
            "{}:{code}{}",
            code.len(),
            requirements_o.map(String::as_str).unwrap_or_default()
        );
        crate::worker::artifact_cache_name(base, modules)
    }
    let ws_suffix = crate::workspace_registry_cache_suffix(&job.workspace_id, conn).await;
    let mut hash = compute_hash(inner_content, *requirements_o, *modules);
    hash.push_str(&ws_suffix);
    let bin_path = format!("{}/{hash}", *JAVA_CACHE_DIR);
    let remote_path = format!("java_jar/{hash}");
    let (cache, ..) = crate::global_cache::load_cache(&bin_path, &remote_path, true).await;

    if cache {
        let target = format!("{job_dir}/target");

        #[cfg(unix)]
        let symlink = std::os::unix::fs::symlink(&bin_path, &target);
        #[cfg(windows)]
        let symlink = copy_dir_recursively(&PathBuf::from(&bin_path), &PathBuf::from(&target));

        symlink.map_err(|e| {
            Error::ExecutionErr(format!(
                "could not copy cached binary from {bin_path} to {job_dir}/main: {e:?}"
            ))
        })?;
    } else {
        append_logs(
            &job.id,
            &job.workspace_id,
            format!("\n--- COMPILING .JAVA FILES\n"),
            &conn,
        )
        .await;
        compile_in_staging_dir(
            job,
            conn,
            job_dir,
            inner_content,
            classpath,
            repository_dir,
            worker_name,
            mem_peak,
            canceled_by,
            occupancy_metrics,
        )
        .await?;

        match save_cache(
            &bin_path,
            &format!("java_jar/{hash}"),
            &format!("{job_dir}/target"),
            true,
        )
        .await
        {
            Err(e) => {
                let em = format!(
                    "could not save {bin_path} to {} to java cache: {e:?}",
                    format!("{job_dir}/main"),
                );
                tracing::error!(em);
            }
            Ok(logs) => {
                tracing::trace!(logs);
            }
        }
    };

    Ok(())
}

/// Compiles the script in a staging directory under `job_dir` and puts the classes at
/// `{job_dir}/target`. When sandboxing is on, javac is jailed with only the staging directory
/// writable and the dependency repository read-only, and the worker takes back regular files
/// only. Annotation processors found on the dependency classpath run, so the sources they
/// generate go to a directory of their own rather than among the classes.
async fn compile_in_staging_dir(
    job: &MiniPulledJob,
    conn: &Connection,
    job_dir: &str,
    inner_content: &str,
    classpath: &str,
    repository_dir: &str,
    worker_name: &str,
    mem_peak: &mut i32,
    canceled_by: &mut Option<CanceledBy>,
    occupancy_metrics: &mut OccupancyMetrics,
) -> Result<(), Error> {
    let staging = JobStagingDir::new(job_dir, "javac").await?;
    write_sources(&staging.path, inner_content).await?;
    let javac_args = [
        "-s",
        JAVA_GENERATED_SOURCES_DIR,
        "-classpath",
        classpath,
        &format!("{JAVA_SOURCES_DIR}/Main.java"),
        &format!("{JAVA_SOURCES_DIR}/App.java"),
        "-d",
        JAVA_CLASSES_DIR,
    ]
    .map(str::to_owned);

    let jailed = !cfg!(windows) && is_sandboxing_enabled();
    let javac = if cfg!(windows) {
        "javac"
    } else {
        JAVAC_PATH.as_str()
    };
    #[allow(unused_mut)]
    let mut cmd = if jailed {
        let nsjail_timeout =
            resolve_nsjail_timeout(conn, &job.workspace_id, job.id, job.timeout).await;
        write_file(
            &staging.path,
            "build.config.proto",
            &NSJAIL_CONFIG_BUILD_JAVA_CONTENT
                .replace("{BUILD_DIR}", &staging.path)
                .replace("{REPOSITORY_DIR}", repository_dir)
                .replace("{CLONE_NEWUSER}", &(!*DISABLE_NUSER).to_string())
                .replace("{TIMEOUT}", &nsjail_timeout)
                .replace("#{DEV}", DEV_CONF_NSJAIL)
                .replace(
                    "{TMP_MOUNT_BLOCK}",
                    &resolve_nsjail_tmp_mount_block(&staging.path).await,
                ),
        )?;
        let mut cmd = Command::new(NSJAIL_PATH.as_str());
        cmd.args([
            "--config",
            &staging.entry("build.config.proto"),
            "--",
            javac,
        ])
        .args(&javac_args)
        .env_clear()
        .env("PATH", PATH_ENV.as_str());
        cmd
    } else {
        let mut cmd = Command::new(javac);
        cmd.args(&javac_args)
            .env_clear()
            .env("PATH", PATH_ENV.as_str())
            .env("HOME", &*JAVA_HOME_DIR);
        cmd
    };
    cmd.current_dir(&staging.path)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(windows)]
    {
        cmd.env("SystemRoot", crate::SYSTEM_ROOT.as_str())
            .env("USERPROFILE", crate::USERPROFILE_ENV.as_str())
            .env(
                "TMP",
                std::env::var("TMP").unwrap_or_else(|_| String::from("/tmp")),
            );
    }
    let child = start_child_process(
        cmd,
        if jailed {
            NSJAIL_PATH.as_str()
        } else {
            "javac"
        },
        false,
    )
    .await?;
    handle_child::handle_child(
        &job.id,
        conn,
        mem_peak,
        canceled_by,
        child,
        jailed,
        worker_name,
        &job.workspace_id,
        "javac",
        job.timeout,
        false,
        &mut Some(occupancy_metrics),
        None,
        None,
    )
    .await?;

    copy_class_output(
        &staging.entry(JAVA_CLASSES_DIR),
        &format!("{job_dir}/{JAVA_CLASSES_DIR}"),
    )
    .await
}

/// Copies what javac wrote under `src` to `dst`: class files, and the resources annotation
/// processors write beside them. Anything that is not a directory or a regular file is
/// refused, and links are not followed.
async fn copy_class_output(src: &str, dst: &str) -> Result<(), Error> {
    fn collect(dir: &Path, rel: &Path, out: &mut Vec<PathBuf>) -> Result<(), Error> {
        for entry in std::fs::read_dir(dir)? {
            let entry = entry?;
            let rel = rel.join(entry.file_name());
            let file_type = entry.file_type()?;
            if file_type.is_dir() {
                collect(&entry.path(), &rel, out)?;
            } else if file_type.is_file() {
                out.push(rel);
            } else {
                return Err(Error::ExecutionErr(format!(
                    "unexpected entry in the compiler output: {}",
                    rel.display()
                )));
            }
        }
        Ok(())
    }
    let (src_root, dst_root) = (PathBuf::from(src), PathBuf::from(dst));
    let classes = {
        let src_root = src_root.clone();
        tokio::task::spawn_blocking(move || {
            let mut out = vec![];
            collect(&src_root, Path::new(""), &mut out).map(|()| out)
        })
        .await
        .map_err(|e| Error::internal_err(format!("listing the compiler output failed: {e}")))??
    };
    for rel in classes {
        let dst = dst_root.join(&rel);
        if let Some(parent) = dst.parent() {
            create_dir_all(parent).await?;
        }
        copy_regular_file(
            &src_root.join(&rel).to_string_lossy(),
            &dst.to_string_lossy(),
        )
        .await?;
    }
    Ok(())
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
    classpath: &'a str,
    repository_dir: &str,
) -> Result<(), Error> {
    let reserved_variables =
        get_reserved_variables(job, &client.token, conn, parent_runnable_path.clone()).await?;

    let child = if !cfg!(windows) && is_sandboxing_enabled() {
        append_logs(
            &job.id,
            &job.workspace_id,
            format!("\n--- ISOLATED JAVA CODE EXECUTION ---\n"),
            &conn,
        )
        .await;

        let nsjail_timeout =
            resolve_nsjail_timeout(conn, &job.workspace_id, job.id, job.timeout).await;
        let mut cmd = Command::new(NSJAIL_PATH.as_str());
        cmd.env_clear()
            .current_dir(*job_dir)
            .env("PATH", PATH_ENV.as_str())
            .env("HOME", &*JAVA_HOME_DIR)
            .env("BASE_INTERNAL_URL", base_internal_url)
            .envs(&reserved_variables)
            .envs(crate::get_otel_context_envs(&job.id))
            .args(vec![
                "--config",
                "run.config.proto",
                "--",
                JAVA_PATH.as_str(),
            ]);
        if metadata(TRUST_STORE_PATH.clone()).await.is_ok() {
            cmd.args(&[
                &format!("-Djavax.net.ssl.trustStore={}", *TRUST_STORE_PATH),
                &format!("-Djavax.net.ssl.trustStorePassword={}", *STOREPASS),
            ]);
        }
        // Configure proxies
        {
            let jps = parse_proxy(crate::job_proxy_envs())?;
            if let Some(val) = jps.https_host {
                cmd.arg(&format!("-Dhttps.proxyHost={}", val));
            }
            if let Some(val) = jps.https_port {
                cmd.arg(&format!("-Dhttps.proxyPort={}", val));
            }
            if let Some(val) = jps.http_host {
                cmd.arg(&format!("-Dhttp.proxyHost={}", val));
            }
            if let Some(val) = jps.http_port {
                cmd.arg(&format!("-Dhttp.proxyPort={}", val));
            }
            if let Some(val) = jps.no_proxy {
                cmd.arg(&format!("-Dhttp.nonProxyHosts=\"{}\"", val));
            }
        }
        cmd.args(vec!["-classpath", &classpath, "net.script.App"]);
        cmd.stdout(Stdio::piped()).stderr(Stdio::piped());

        write_file(
            job_dir,
            "run.config.proto",
            &NSJAIL_CONFIG_RUN_JAVA_CONTENT
                .replace("{JOB_DIR}", job_dir)
                .replace("{REPOSITORY_DIR}", repository_dir)
                .replace("{SHARED_MOUNT}", &shared_mount)
                .replace("{CLONE_NEWUSER}", &(!*DISABLE_NUSER).to_string())
                .replace(
                    "{TMP_MOUNT_BLOCK}",
                    &resolve_nsjail_tmp_mount_block(job_dir).await,
                )
                .replace("{TIMEOUT}", &nsjail_timeout)
                .replace(
                    "{ENVARS}",
                    &script_envars(
                        &envs,
                        &cmd,
                        &script_overrides(
                            &["PATH", "HOME", "BASE_INTERNAL_URL"],
                            &reserved_variables,
                        ),
                    ),
                ),
        )?;
        start_child_process(cmd, NSJAIL_PATH.as_str(), false).await?
    } else {
        append_logs(
            &job.id,
            &job.workspace_id,
            format!("\n--- JAVA CODE EXECUTION ---\n"),
            &conn,
        )
        .await;

        let java_executable = if cfg!(windows) {
            "java"
        } else {
            JAVA_PATH.as_str()
        };

        let mut cmd = build_command_with_isolation(java_executable, &[]);
        cmd.env_clear()
            .current_dir(job_dir.to_owned())
            .env("PATH", PATH_ENV.as_str())
            .env("HOME", &*JAVA_HOME_DIR)
            .env("BASE_INTERNAL_URL", base_internal_url)
            .envs(envs)
            .envs(reserved_variables)
            .envs(crate::get_otel_context_envs(&job.id));
        if metadata(TRUST_STORE_PATH.clone()).await.is_ok() {
            cmd.args(&[
                &format!("-Djavax.net.ssl.trustStore={}", *TRUST_STORE_PATH),
                &format!("-Djavax.net.ssl.trustStorePassword={}", *STOREPASS),
            ]);
        }
        // Configure proxies
        {
            let jps = parse_proxy(crate::job_proxy_envs())?;
            if let Some(val) = jps.https_host {
                cmd.arg(&format!("-Dhttps.proxyHost={}", val));
            }
            if let Some(val) = jps.https_port {
                cmd.arg(&format!("-Dhttps.proxyPort={}", val));
            }
            if let Some(val) = jps.http_host {
                cmd.arg(&format!("-Dhttp.proxyHost={}", val));
            }
            if let Some(val) = jps.http_port {
                cmd.arg(&format!("-Dhttp.proxyPort={}", val));
            }
            if let Some(val) = jps.no_proxy {
                cmd.arg(&format!("-Dhttp.nonProxyHosts=\"{}\"", val));
            }
        }
        cmd.args(&["-classpath", &classpath, "net.script.App"])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());

        #[cfg(windows)]
        {
            cmd.env("SystemRoot", crate::SYSTEM_ROOT.as_str())
                .env("USERPROFILE", crate::USERPROFILE_ENV.as_str())
                .env(
                    "TMP",
                    std::env::var("TMP").unwrap_or_else(|_| String::from("/tmp")),
                );
        }
        start_child_process(cmd, java_executable, false).await?
    };
    handle_child::handle_child(
        &job.id,
        conn,
        mem_peak,
        canceled_by,
        child,
        is_sandboxing_enabled(),
        worker_name,
        &job.workspace_id,
        "java",
        job.timeout,
        false,
        &mut Some(occupancy_metrics),
        None,
        None,
    )
    .await?;
    Ok(())
}

#[derive(Default, Debug)]
struct JavaProxySettings {
    http_host: Option<String>,
    http_port: Option<String>,
    https_host: Option<String>,
    https_port: Option<String>,
    no_proxy: Option<String>,
}
fn parse_proxy(proxy_envs: Vec<(&'static str, String)>) -> anyhow::Result<JavaProxySettings> {
    let mut jps = JavaProxySettings::default();
    for (ident, mut val) in proxy_envs {
        match ident {
            "HTTPS_PROXY" => {
                if !val.contains("://") {
                    val = format!("https://{val}");
                }
                let mut url = url::Url::parse(&val)?;
                let port = url.port();
                {
                    url.set_port(None).unwrap_or_default();
                    let host = url.as_str().replace("https://", "").replace("http://", "");
                    jps.https_host = Some(host);
                    if let Some(port) = port {
                        jps.https_port = Some(format!("{}", port));
                    }
                }
            }
            "HTTP_PROXY" => {
                if val.contains("https://") {
                    bail!("HTTP_PROXY url cannot contain https scheme.");
                }
                if !val.contains("http://") {
                    val = format!("http://{val}");
                }
                let mut url = url::Url::parse(&val)?;
                let port = url.port();
                // Make sure port and schema is not included in final url
                {
                    url.set_port(None).unwrap_or_default();
                    jps.http_host = Some(url.as_str().replace("http://", ""));
                    if let Some(port) = port {
                        jps.https_port = Some(format!("{}", port));
                    }
                }
            }
            // Java uses | instead of ,
            "NO_PROXY" => jps.no_proxy = Some(val.replace(",", "|")),
            _ => {}
        }
    }

    Ok(jps)
}
async fn get_repos(job_id: &Uuid, w_id: &str, conn: &Connection) -> Vec<String> {
    read_ee_registry_with_workspace_override(
        MAVEN_REPOS.read().await.clone(),
        "maven_repos",
        "maven repos",
        job_id,
        w_id,
        conn,
    )
    .await
    .as_ref()
    .map(|repos| {
        repos
            .trim()
            .split_whitespace()
            .into_iter()
            .map(|el| vec!["--repository".to_owned(), el.to_owned()])
            .collect_vec()
    })
    .unwrap_or_default()
    .concat()
}

async fn get_no_default(job_id: Uuid, w_id: &str, conn: &Connection) -> String {
    let global_value = NO_DEFAULT_MAVEN.load(std::sync::atomic::Ordering::Relaxed);
    let value = read_ee_registry_bool_with_workspace_override(
        global_value,
        "no_default_maven",
        "no default maven",
        &job_id,
        w_id,
        conn,
    )
    .await;
    if value { "--no-default" } else { "-q" }.into()
}

/// Wraps content script
/// that upon execution reads args.json (which are piped and transformed from previous flow step or top level inputs)
/// Also wrapper takes output of program and serializes to result.json (Which windmill will know how to use later)
fn wrap(inner_content: &str) -> Result<String, Error> {
    let sig = windmill_parse_helper::java_signature_blocking(
        &windmill_parse_helper::ParseCtx::NONE,
        inner_content,
    )?;
    let ret_void = sig.returns_void;
    let spread = sig
        .main_sig
        .args
        .clone()
        .into_iter()
        .map(|Arg { name, .. }| {
            // Apply additional input transformation
            format!(" parsedArgs.{name}")
        })
        .collect_vec()
        .join(",");
    let args = sig
        .main_sig
        .args
        .clone()
        .into_iter()
        .map(|Arg { name, otyp, .. }| {
            // Apply additional input transformation
            format!("public {} {name};\n", otyp.unwrap())
        })
        .collect_vec()
        .join(" ");
    Ok(r#"
package net.script;
import com.fasterxml.jackson.databind.ObjectMapper;
import java.io.FileInputStream;
import java.io.InputStream;
import java.io.FileOutputStream;
import net.script.Main;

public class App{

  public static class Args {ARGS}

  public static void main(String[] args) {
    try {
      InputStream fileInputStream = new FileInputStream("args.json");
      ObjectMapper mapper = new ObjectMapper();
      Args parsedArgs = mapper.readValue(fileInputStream, Args.class);
      fileInputStream.close();
      {MAIN_HANDLER}
      FileOutputStream fileOutputStream = new FileOutputStream("result.json");
      mapper.writeValue(fileOutputStream, res);
      fileOutputStream.close();

    } catch (Exception e) { // Catching general Exception
        e.printStackTrace(); // Handle the exception
    }
  }
}
            "#
    .replace(
        "{MAIN_HANDLER}",
        if ret_void {
            "
            Main.main(SPREAD);
            Object res = null;
            "
        } else {
            "
            Object res = Main.main(SPREAD);
            "
        },
    )
    .replace("SPREAD", &spread)
    .replace("ARGS", &args))
}
const MINI_CLIENT_IMPORTS: &str = r#"
import java.net.URI;
import java.net.http.HttpClient;
import java.net.http.HttpRequest;
import java.net.http.HttpResponse;
"#;
const MINI_CLIENT: &str = r#"
class Wmill {
    public static String getVariable(String path) {
        var baseUrl = System.getenv("BASE_INTERNAL_URL");
        var workspace = System.getenv("WM_WORKSPACE");
        var uri = java.text.MessageFormat.format("{0}/api/w/{1}/variables/get_value/{2}", baseUrl, workspace, path);

        // Create an HttpRequest
        HttpRequest request = HttpRequest.newBuilder()
                .uri(URI.create(uri))
                .header("Authorization", "Bearer " + System.getenv("WM_TOKEN")) // Add the Authorization header
                .GET() // Set the request method to GET
                .build();

            // Send the request and get the response
        return HttpClient.newHttpClient().sendAsync(request, HttpResponse.BodyHandlers.ofString())
                .thenApply(HttpResponse::body)
                .join(); // Wait for the completion
    }
    public static String getResource(String path) {
        var baseUrl = System.getenv("BASE_INTERNAL_URL");
        var workspace = System.getenv("WM_WORKSPACE");
        var uri = java.text.MessageFormat.format("{0}/api/w/{1}/resources/get_value_interpolated/{2}", baseUrl, workspace, path);

        // Create an HttpRequest
        HttpRequest request = HttpRequest.newBuilder()
                .uri(URI.create(uri))
                .header("Authorization", "Bearer " + System.getenv("WM_TOKEN")) // Add the Authorization header
                .GET() // Set the request method to GET
                .build();

            // Send the request and get the response
        return HttpClient.newHttpClient().sendAsync(request, HttpResponse.BodyHandlers.ofString())
                .thenApply(HttpResponse::body)
                .join(); // Wait for the completion
    }
}
"#;

#[cfg(test)]
mod tests {
    use super::*;

    fn dep(repository_dir: &str, coord: &str) -> RequiredDependency<Coordinate> {
        let c = Coordinate::parse(coord).unwrap();
        RequiredDependency {
            path: format!(
                "{repository_dir}/{}/{}/{}",
                c.group.replace('.', "/"),
                c.artifact,
                c.version
            ),
            _s3_handle: coord.to_owned(),
            display_name: format!("{}:{}", c.artifact, c.version),
            custom_payload: c,
        }
    }

    async fn write(path: &str, content: &str) {
        let path = PathBuf::from(path);
        create_dir_all(path.parent().unwrap()).await.unwrap();
        tokio::fs::write(path, content).await.unwrap();
    }

    async fn write_report(path: &str, entries: &[(&str, Option<&str>)]) {
        let dependencies = entries
            .iter()
            .map(|(coord, file)| serde_json::json!({ "coord": coord, "file": file }))
            .collect_vec();
        write(
            path,
            &serde_json::json!({ "version": "0.1.0", "dependencies": dependencies }).to_string(),
        )
        .await;
    }

    async fn dir_listing(dir: &str) -> Vec<(String, String)> {
        let mut entries = tokio::fs::read_dir(dir).await.unwrap();
        let mut out = vec![];
        while let Some(entry) = entries.next_entry().await.unwrap() {
            out.push((
                entry.file_name().to_string_lossy().into_owned(),
                tokio::fs::read_to_string(entry.path()).await.unwrap(),
            ));
        }
        out.sort();
        out
    }

    #[test]
    fn requirements_are_maven_coordinates_only() {
        let code = |reqs: &str| format!("//requirements:\n{reqs}\npublic class Main {{}}");

        assert_eq!(
            parse_requirements(&code(
                "//com.google.code.gson:gson:2.10.1\n//\n// org.lwjgl:lwjgl:3.3.3,classifier=natives-linux,type=jar\n//commons-cli:commons-cli:1.5.0-SNAPSHOT"
            ))
            .unwrap(),
            vec![
                "com.google.code.gson:gson:2.10.1",
                "org.lwjgl:lwjgl:3.3.3,classifier=natives-linux,type=jar",
                "commons-cli:commons-cli:1.5.0-SNAPSHOT",
            ]
        );
        for line in [
            "org.foo:bar:[1.0,2.0)",
            "org.foo:bar:(,2.0],classifier=c",
            "org.foo:bar:[1.5]",
            "org.typelevel::cats-core:2.10.0",
            "org.scalameta:::semanticdb-scalac:4.8.15",
        ] {
            assert!(
                parse_requirements(&code(&format!("//{line}"))).is_ok(),
                "`{line}` was refused"
            );
        }
        assert!(parse_requirements("public class Main {}")
            .unwrap()
            .is_empty());

        for line in [
            "--repository=file:/repo",
            "-r",
            "org.foo:bar:1.0 --repository x",
            "org.foo:bar:1.0,url=http://host/bar.jar",
            "org.foo:bar:1.0,exclude=org.baz:*",
            "org.foo:bar:..",
            "org.foo:-bar:1.0",
            "org.foo:bar:[1.0,2.0),url=http://host/bar.jar",
            "org.foo:bar:[..,2.0)",
            "org.foo:bar:[,)",
            "org.foo:bar:[1,2,3]",
            "org.foo:bar",
            "org.foo:bar:1.0:compile",
            "org.foo:bar:1.0,classifier=",
        ] {
            assert!(
                parse_requirements(&code(&format!("//{line}"))).is_err(),
                "`{line}` was accepted"
            );
        }
    }

    /// A fetch dir as coursier leaves it: per-file bookkeeping, the artifact's own pom, the
    /// parent poms resolution read, and a probed repository that did not have the artifact.
    async fn fetch_dir_fixture(fetch_dir: &str) {
        let central = format!("{fetch_dir}/https/repo1.maven.org/maven2");
        let nexus = format!("{fetch_dir}/https/nexus.local/repository/maven-public");
        write(&format!("{central}/org/foo/bar/1/bar-1.jar"), "org.foo:bar").await;
        write(&format!("{central}/org/foo/bar/1/bar-1.pom"), "pom").await;
        write(&format!("{central}/org/foo/bar/1/.bar-1.jar.checked"), "").await;
        write(
            &format!("{central}/org/foo/foo-parent/3/foo-parent-3.pom"),
            "pom",
        )
        .await;
        write(
            &format!("{nexus}/com/org/foo/bar/1/bar-1.jar"),
            "com.org.foo:bar",
        )
        .await;
        write(&format!("{nexus}/com/org/foo/bar/1/.bar-1.jar.error"), "").await;
        write(&format!("{central}/com/org/foo/bar/1/.bar-1.jar.error"), "").await;
        write(
            &format!("{central}/org/lwjgl/lwjgl/3.3.3/lwjgl-3.3.3-natives-linux.jar"),
            "natives",
        )
        .await;
    }

    #[tokio::test]
    async fn each_dependency_installs_only_the_file_fetched_for_its_coordinate() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().to_str().unwrap();
        let (fetch_dir, report, repository_dir) = (
            format!("{root}/fetch"),
            format!("{root}/fetch.json"),
            format!("{root}/repository"),
        );
        fetch_dir_fixture(&fetch_dir).await;
        let central = format!("{fetch_dir}/https/repo1.maven.org/maven2");
        let nexus = format!("{fetch_dir}/https/nexus.local/repository/maven-public");
        let snapshot = format!("{nexus}/org/foo/snap/2-SNAPSHOT/snap-2-20261204.130850-5.jar");
        write(&snapshot, "snapshot").await;
        write_report(
            &report,
            &[
                (
                    "org.foo:bar:1",
                    Some(&format!("{central}/org/foo/bar/1/bar-1.jar")),
                ),
                (
                    "com.org.foo:bar:1",
                    Some(&format!("{nexus}/com/org/foo/bar/1/bar-1.jar")),
                ),
                (
                    "org.lwjgl:lwjgl:jar:natives-linux:3.3.3",
                    Some(&format!(
                        "{central}/org/lwjgl/lwjgl/3.3.3/lwjgl-3.3.3-natives-linux.jar"
                    )),
                ),
                ("org.foo:snap:2-SNAPSHOT", Some(&snapshot)),
                // pom-only
                ("org.foo:foo-parent:3", None),
            ],
        )
        .await;
        let deps = [
            "org.foo:bar:1",
            "com.org.foo:bar:1",
            "org.lwjgl:lwjgl:3.3.3",
            "org.foo:snap:2-SNAPSHOT",
            "org.foo:foo-parent:3",
            // relocated: coursier reports only the module it moved to
            "org.foo:relocated:1",
        ]
        .map(|c| dep(&repository_dir, c));

        move_to_repository(&fetch_dir, &report, &deps)
            .await
            .unwrap();

        let installed = [
            Some(("bar-1.jar", "org.foo:bar")),
            Some(("bar-1.jar", "com.org.foo:bar")),
            Some(("lwjgl-3.3.3-natives-linux.jar", "natives")),
            Some(("snap-2-20261204.130850-5.jar", "snapshot")),
            None,
            None,
        ];
        for (dep, installed) in deps.iter().zip(installed) {
            assert_eq!(
                dir_listing(&dep.path).await,
                installed
                    .map(|(name, content)| (name.to_owned(), content.to_owned()))
                    .into_iter()
                    .collect_vec(),
                "{}",
                dep.path
            );
        }
    }

    #[tokio::test]
    async fn install_fails_when_a_file_is_not_at_its_dependency_own_path() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().to_str().unwrap();
        let (fetch_dir, report, repository_dir) = (
            format!("{root}/fetch"),
            format!("{root}/fetch.json"),
            format!("{root}/repository"),
        );
        fetch_dir_fixture(&fetch_dir).await;
        let central = format!("{fetch_dir}/https/repo1.maven.org/maven2");
        let ok = (
            "org.lwjgl:lwjgl:3.3.3",
            format!("{central}/org/lwjgl/lwjgl/3.3.3/lwjgl-3.3.3-natives-linux.jar"),
        );

        for (coord, file) in [
            // the file of another artifact, version, or of a parent pom
            (
                "org.foo:bar:2",
                format!("{central}/org/foo/bar/1/bar-1.jar"),
            ),
            (
                "org.foo:foo-parent:3",
                format!("{central}/org/foo/bar/1/bar-1.jar"),
            ),
            (
                "org.foo:bar:1",
                format!("{central}/org/foo/foo-parent/3/foo-parent-3.pom"),
            ),
            // a file named after the coordinate in another group's directory
            (
                "org.foo:bar:1",
                format!("{central}/org/foo/baz/1/bar-1.jar"),
            ),
            // outside the fetch dir, or with no scheme and host above the maven layout
            ("org.foo:bar:1", format!("{root}/org/foo/bar/1/bar-1.jar")),
            (
                "org.foo:bar:1",
                format!("{fetch_dir}/org/foo/bar/1/bar-1.jar"),
            ),
            (
                "org.foo:bar:1",
                format!("{central}/org/foo/bar/1/../1/bar-1.jar"),
            ),
            // coursier's bookkeeping
            (
                "org.foo:bar:1",
                format!("{central}/org/foo/bar/1/.bar-1.jar.checked"),
            ),
            // a timestamped build of another version
            (
                "org.foo:snap:2-SNAPSHOT",
                format!("{central}/org/foo/snap/2-SNAPSHOT/snap-3-20261204.130850-5.jar"),
            ),
        ] {
            write_report(
                &report,
                &[(ok.0, Some(ok.1.as_str())), (coord, Some(file.as_str()))],
            )
            .await;
            let deps = [ok.0, coord].map(|c| dep(&repository_dir, c));

            let err = move_to_repository(&fetch_dir, &report, &deps)
                .await
                .expect_err(&format!("{coord} installed from {file:?}"))
                .to_string();

            assert!(
                err.contains(&deps[1].display_name),
                "unexpected error: {err}"
            );
            assert!(!err.contains("lwjgl"), "unexpected error: {err}");
            assert!(
                metadata(&repository_dir).await.is_err(),
                "something was installed before the install failed"
            );
        }
    }
}
