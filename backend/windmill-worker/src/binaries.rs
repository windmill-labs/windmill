//! Command-line tools a script asks for with `bin: <name>@<version>` in its leading comments.
//!
//! The worker installs the npm package holding the tool's binary once and gives it, read-only,
//! to the jobs of every workspace. That sharing is safe only as long as nothing a workspace
//! controls reaches an install: the packages are those listed below or by the operator, at an
//! exact version, from the instance's registry and never a workspace's own, and no package
//! script runs.

use std::{
    collections::HashMap,
    fs::File,
    io::Read,
    path::{Path, PathBuf},
    process::Stdio,
    time::{Duration, SystemTime},
};

use fs4::fs_std::FileExt;
use tokio::process::Command;
use windmill_common::{
    error::{self, Error},
    worker::{Connection, ROOT_CACHE_DIR},
};
use windmill_queue::{append_logs, CanceledBy, MiniPulledJob};
use windmill_worker_volumes::nsjail_str;

use crate::{
    bun_executor::{get_common_bun_proc_envs, write_bun_registry_config},
    common::{start_child_process, OccupancyMetrics},
    handle_child::handle_child,
    worker::{
        read_ee_registry, BUNFIG_INSTALL_SCOPES, BUN_CONFIG_HTTP_RETRY_COUNT, NPMRC,
        NPM_CONFIG_REGISTRY, WHITELIST_ENVS,
    },
    BUN_PATH, PROXY_ENVS,
};

lazy_static::lazy_static! {
    static ref CACHE_DIR: PathBuf = Path::new(&*ROOT_CACHE_DIR).join("binaries");

    /// Packages the operator provides, for workers that cannot reach an npm registry: a derived
    /// image or an init script unpacks each one into `<name>-<version>`. Never written to.
    static ref BUNDLED_DIR: PathBuf = std::env::var("BINARIES_BUNDLED_DIR")
        .unwrap_or_else(|_| "/usr/local/windmill-bin".to_string())
        .into();

    /// Past this, an install removes the least recently used binaries no job is using.
    static ref BINARIES_MAX_MB: u64 = std::env::var("BINARIES_MAX_MB")
        .ok()
        .and_then(|x| x.parse().ok())
        .unwrap_or(4096);

    /// What scripts can ask for: the tools below, and those of `BINARIES_EXTRA`, a JSON object
    /// of the same shape which can also replace one of them. An error leaves the built-in ones.
    static ref SOURCES: (HashMap<String, Source>, Option<String>) = {
        let mut sources = parse_sources(BUILT_IN).expect("built-in binaries are valid");
        let extra = std::env::var("BINARIES_EXTRA").unwrap_or_default();
        if extra.trim().is_empty() {
            return (sources, None);
        }
        match parse_sources(&extra) {
            Ok(extra) => {
                sources.extend(extra);
                (sources, None)
            }
            Err(e) => {
                let e = format!("BINARIES_EXTRA is ignored: {e}");
                tracing::error!("{e}");
                (sources, Some(e))
            }
        }
    };

    static ref NAME: regex::Regex = regex::Regex::new(r"^[a-z][a-z0-9]*(-[a-z0-9]+)*$").unwrap();

    /// The command by its path, or called by name with an option, as in `claude -p` or
    /// `["claude", "-p"]`.
    static ref CLAUDE_CALL: regex::Regex =
        regex::Regex::new(r#"/usr/bin/claude\b|(^|[\s;&|(`"'])claude["']?[\s,\[]+["']?-[a-z-]"#).unwrap();

    static ref EXACT_VERSION: regex::Regex =
        regex::Regex::new(r"^\d+\.\d+\.\d+(-[0-9A-Za-z.-]+)?$").unwrap();
}

/// `{os}`, `{arch}` and `{target}` are the worker's, as in `linux`, `x64` and
/// `x86_64-unknown-linux-musl`.
const BUILT_IN: &str = r#"{
    "amp": {
        "npm": "@ampcode/cli-{os}-{arch}@{version}",
        "path": "amp"
    },
    "claude": {
        "npm": "@anthropic-ai/claude-agent-sdk-{os}-{arch}@{version}",
        "path": "claude"
    },
    "cline": {
        "npm": "@cline/cli-{os}-{arch}@{version}",
        "path": "bin/cline"
    },
    "codex": {
        "npm": "@openai/codex@{version}-{os}-{arch}",
        "path": "vendor/{target}/bin/codex"
    },
    "copilot": {
        "npm": "@github/copilot-{os}-{arch}@{version}",
        "path": "copilot"
    },
    "droid": {
        "npm": "@factory/cli-{os}-{arch}@{version}",
        "path": "bin/droid"
    },
    "kilo": {
        "npm": "@kilocode/cli-{os}-{arch}@{version}",
        "path": "bin/kilo"
    },
    "opencode": {
        "npm": "opencode-{os}-{arch}@{version}",
        "path": "bin/opencode"
    }
}"#;

/// Names whose `WM_<NAME>_PATH` is a variable Windmill sets for other purposes.
const RESERVED_NAMES: [&str; 5] = ["flow", "job", "object", "schedule", "state"];

/// The package as installed, and the bun cache it was installed from, hard-linked to it.
const PACKAGE_DIR: &str = "node_modules/package";
const BUN_CACHE: &str = "bun_cache";

/// A staging directory this old was left by a worker that died.
const STAGING_MAX_AGE: Duration = Duration::from_secs(3600);

/// The npm package holding a tool, and the path of its binary in that package.
#[derive(Debug, Clone, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Source {
    npm: String,
    path: String,
}

fn parse_sources(json: &str) -> Result<HashMap<String, Source>, String> {
    let sources: HashMap<String, Source> =
        serde_json::from_str(json).map_err(|e| format!("invalid JSON: {e}"))?;
    for (name, source) in &sources {
        if !NAME.is_match(name) || RESERVED_NAMES.contains(&name.as_str()) {
            return Err(format!(
                "'{name}' cannot be used as a name: use lowercase letters, digits and dashes, \
                 other than {}",
                RESERVED_NAMES.join(", ")
            ));
        }
        // Without it, every version a script asks for would be the same package.
        if !source.npm.contains("{version}") {
            return Err(format!("the npm package of '{name}' has no {{version}}"));
        }
        let in_package = Path::new(&source.path)
            .components()
            .all(|c| matches!(c, std::path::Component::Normal(_)));
        if source.path.is_empty() || !in_package {
            return Err(format!("the path of '{name}' must be inside its package"));
        }
    }
    Ok(sources)
}

#[derive(Debug, PartialEq, Eq)]
struct Binary {
    name: String,
    version: String,
}

impl Binary {
    /// The npm package to install and the binary's path in it, on this worker's platform.
    fn resolve(&self, source: &Source) -> Option<(String, String)> {
        let (os, target_os) = match std::env::consts::OS {
            "linux" => ("linux", "unknown-linux-musl"),
            "macos" => ("darwin", "apple-darwin"),
            _ => return None,
        };
        let arch = match std::env::consts::ARCH {
            "x86_64" => "x64",
            "aarch64" => "arm64",
            _ => return None,
        };
        let target = format!("{}-{target_os}", std::env::consts::ARCH);
        let fill = |template: &str| {
            template
                .replace("{version}", &self.version)
                .replace("{os}", os)
                .replace("{arch}", arch)
                .replace("{target}", &target)
        };
        Some((fill(&source.npm), fill(&source.path)))
    }

    fn bundled_package(&self, path: &str) -> Option<PathBuf> {
        let package = BUNDLED_DIR.join(self.dir_name());
        package.join(path).is_file().then_some(package)
    }

    fn dir_name(&self) -> String {
        format!("{}-{}", self.name, self.version)
    }

    /// The package is part of the name: workers of another platform, or that list another
    /// package under this name, can share the cache.
    fn cache_entry(&self, package: &str) -> PathBuf {
        let hash = windmill_common::utils::calculate_hash(package);
        CACHE_DIR.join(format!("{}-{}", self.dir_name(), &hash[..12]))
    }

    /// The variable telling the script where the binary is.
    fn path_env(&self) -> String {
        format!("WM_{}_PATH", self.name.to_uppercase().replace('-', "_"))
    }
}

/// The binaries named in the leading comments, and those that `sources` does not have. A line is
/// an annotation only when it names a known one followed by `@`, or an exact version, so that
/// prose such as `# bin: billing` stays a comment.
fn parse_annotations(
    code: &str,
    comment_prefix: &str,
    sources: &HashMap<String, Source>,
) -> Result<(Vec<Binary>, Vec<String>), String> {
    let mut binaries: Vec<Binary> = vec![];
    let mut unknown = vec![];
    if comment_prefix.is_empty() {
        return Ok((binaries, unknown));
    }
    for line in code.lines().map(str::trim) {
        if line.is_empty() || line.starts_with("<?php") {
            continue;
        }
        let Some(comment) = line.strip_prefix(comment_prefix) else {
            break;
        };
        let Some((name, version)) = comment
            .trim()
            .strip_prefix("bin:")
            .and_then(|spec| spec.trim().split_once('@'))
        else {
            continue;
        };
        let exact = EXACT_VERSION.is_match(version);
        if !sources.contains_key(name) {
            if exact && NAME.is_match(name) {
                unknown.push(name.to_string());
            }
            continue;
        }
        if !exact {
            return Err(format!(
                "Invalid annotation 'bin: {name}@{version}': an exact version is required, such as {name}@1.2.3"
            ));
        }
        if binaries.iter().any(|b| b.name == name) {
            return Err(format!("'bin: {name}' is requested more than once"));
        }
        binaries.push(Binary { name: name.to_string(), version: version.to_string() });
    }
    Ok((binaries, unknown))
}

/// In Windmill's images this is `docker/claude.sh`, which runs the version named in its own `bin:`
/// line. An image can have the real Claude Code there instead.
const CLAUDE_COMMAND: &str = "/usr/bin/claude";

/// The Claude Code that `code` needs without asking for it with `bin:`, because it was in the
/// images once: the version `command` names, when it is Windmill's script.
fn implied_claude(
    code: &str,
    requested: &[Binary],
    command: &Path,
    sources: &HashMap<String, Source>,
) -> Option<Binary> {
    if requested.iter().any(|b| b.name == "claude") || !CLAUDE_CALL.is_match(code) {
        return None;
    }
    let mut start = vec![];
    File::open(command)
        .ok()?
        .take(1024)
        .read_to_end(&mut start)
        .ok()?;
    let (binaries, _) = parse_annotations(std::str::from_utf8(&start).ok()?, "#", sources).ok()?;
    binaries.into_iter().find(|b| b.name == "claude")
}

/// The binaries installed for one job. Holding it keeps them from being removed.
#[derive(Default)]
pub(crate) struct JobBinaries {
    /// Bun caches holding the same packages, for the installs of a tool's SDK, which depends
    /// on them.
    pub(crate) bun_caches: Vec<PathBuf>,
    _in_use: Vec<File>,
}

/// Installs the binaries `code` asks for, then points the job at them: a variable in `envs` with
/// each one's path, and a read-only mount of its package at that same path in `mounts`.
pub(crate) async fn setup_binaries(
    code: &str,
    comment_prefix: &str,
    job: &MiniPulledJob,
    conn: &Connection,
    mem_peak: &mut i32,
    canceled_by: &mut Option<CanceledBy>,
    worker_name: &str,
    occupancy_metrics: &mut OccupancyMetrics,
    envs: &mut HashMap<String, String>,
    mounts: &mut String,
) -> error::Result<JobBinaries> {
    let mut job_binaries = JobBinaries::default();
    let (sources, sources_error) = &*SOURCES;
    let (binaries, unknown) =
        parse_annotations(code, comment_prefix, sources).map_err(Error::ExecutionErr)?;
    // Not an error: the line may be a comment that was never meant for Windmill.
    for name in unknown {
        let mut known: Vec<&str> = sources.keys().map(String::as_str).collect();
        known.sort();
        append_logs(
            &job.id,
            &job.workspace_id,
            format!(
                "\n'bin: {name}' is ignored: this worker only has {}. More can be listed in its \
                 BINARIES_EXTRA environment variable.{}\n",
                known.join(", "),
                sources_error
                    .as_ref()
                    .map(|e| format!(" {e}"))
                    .unwrap_or_default()
            ),
            conn,
        )
        .await;
    }
    let implied = implied_claude(code, &binaries, Path::new(CLAUDE_COMMAND), sources);
    let requested = binaries.len();
    for (i, binary) in binaries.into_iter().chain(implied).enumerate() {
        let Some((spec, path)) = binary.resolve(&sources[&binary.name]) else {
            return Err(Error::ExecutionErr(format!(
                "'bin: {}' is not available on this worker's platform ({} {})",
                binary.name,
                std::env::consts::OS,
                std::env::consts::ARCH
            )));
        };
        if let Some(bundled) = binary.bundled_package(&path) {
            expose(&binary, &bundled, &path, envs, mounts);
            continue;
        }
        let entry = binary.cache_entry(&spec);
        tokio::fs::create_dir_all(&*CACHE_DIR).await?;
        let in_use = lock_in_use(&entry).await?;
        let package = entry.join(PACKAGE_DIR);
        if !package.is_dir() {
            let installed = install(
                &binary,
                &spec,
                &entry,
                job,
                conn,
                mem_peak,
                canceled_by,
                worker_name,
                occupancy_metrics,
            )
            .await;
            match installed {
                // The script may only mention the command, which reports it when it does run.
                Err(e @ Error::ExitStatus(..)) if i >= requested => {
                    let e = install_error(&binary, &spec, e);
                    append_logs(&job.id, &job.workspace_id, format!("\n{e}\n"), conn).await;
                    continue;
                }
                installed => installed.map_err(|e| install_error(&binary, &spec, e))?,
            }
            tokio::task::spawn_blocking(|| evict(&CACHE_DIR, *BINARIES_MAX_MB << 20))
                .await
                .map_err(|e| Error::internal_err(format!("removing unused binaries: {e:#}")))?;
        }
        if !package.join(&path).is_file() {
            return Err(Error::ExecutionErr(format!(
                "The npm package {spec} has no file {path}, where the binary of {} is expected",
                binary.name
            )));
        }
        expose(&binary, &package, &path, envs, mounts);
        job_binaries.bun_caches.push(entry.join(BUN_CACHE));
        job_binaries._in_use.push(in_use);
    }
    Ok(job_binaries)
}

fn expose(
    binary: &Binary,
    package: &Path,
    path: &str,
    envs: &mut HashMap<String, String>,
    mounts: &mut String,
) {
    let path = package.join(path).to_string_lossy().into_owned();
    envs.insert(binary.path_env(), path);
    let package = nsjail_str(&package.to_string_lossy());
    mounts.push_str(&format!(
        "\nmount {{\n    src: {package}\n    dst: {package}\n    is_bind: true\n    rw: false\n}}\n"
    ));
}

fn install_error(binary: &Binary, spec: &str, e: Error) -> Error {
    // A canceled or timed out job is not a failed download.
    let Error::ExitStatus(..) = e else { return e };
    Error::ExecutionErr(format!(
        "Could not install {}@{}: see the job's logs for npm's answer. If this worker cannot \
         reach the npm registry, either set a registry that has {spec} in the instance settings \
         (Enterprise Edition), or unpack that npm package into {} on the worker, from its image \
         or an init script.",
        binary.name,
        binary.version,
        BUNDLED_DIR.join(binary.dir_name()).display()
    ))
}

fn lock_path(entry: &Path) -> PathBuf {
    let mut path = entry.as_os_str().to_owned();
    path.push(".lock");
    path.into()
}

/// Marks an entry as used now, and in use until the returned file is dropped. The lock file
/// outlives the entry: removing it would let two workers lock different files.
async fn lock_in_use(entry: &Path) -> error::Result<File> {
    let path = lock_path(entry);
    tokio::task::spawn_blocking(move || {
        let file = File::options().create(true).append(true).open(path)?;
        // Waits at most for another worker to finish removing this entry.
        FileExt::lock_shared(&file)?;
        file.set_modified(SystemTime::now())?;
        Ok::<_, std::io::Error>(file)
    })
    .await
    .map_err(|e| Error::internal_err(format!("locking a binary: {e:#}")))?
    .map_err(Error::from)
}

struct Staging(PathBuf);

impl Drop for Staging {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

async fn install(
    binary: &Binary,
    spec: &str,
    entry: &Path,
    job: &MiniPulledJob,
    conn: &Connection,
    mem_peak: &mut i32,
    canceled_by: &mut Option<CanceledBy>,
    worker_name: &str,
    occupancy_metrics: &mut OccupancyMetrics,
) -> error::Result<()> {
    let label = format!("{}@{}", binary.name, binary.version);
    append_logs(
        &job.id,
        &job.workspace_id,
        format!("\n--- INSTALLING {label} ---\n"),
        conn,
    )
    .await;

    let staging = Staging(CACHE_DIR.join(format!(".staging-{}", job.id)));
    tokio::fs::create_dir_all(&staging.0).await?;
    let dir = staging.0.to_string_lossy().into_owned();
    tokio::fs::write(
        staging.0.join("package.json"),
        serde_json::json!({ "dependencies": { "package": format!("npm:{spec}") } }).to_string(),
    )
    .await?;

    let npmrc = instance_registry(&NPMRC, "npmrc", job, conn).await;
    let registry = instance_registry(&NPM_CONFIG_REGISTRY, "npm registry", job, conn).await;
    let scopes =
        instance_registry(&BUNFIG_INSTALL_SCOPES, "bunfig install scopes", job, conn).await;
    write_bun_registry_config(&dir, npmrc, registry, scopes)?;

    let mut cmd = Command::new(&*BUN_PATH);
    cmd.current_dir(&dir)
        .env_clear()
        .envs(PROXY_ENVS.clone())
        .envs(get_common_bun_proc_envs(None).await)
        .envs(&*WHITELIST_ENVS)
        // The worker's own bun cache can be written to by the installs of any workspace.
        .env("BUN_INSTALL_CACHE_DIR", staging.0.join(BUN_CACHE))
        .args(["install", "--ignore-scripts", "--no-save"])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if let Some(retries) = BUN_CONFIG_HTTP_RETRY_COUNT.as_ref() {
        cmd.env("BUN_CONFIG_HTTP_RETRY_COUNT", retries);
    }
    let child = start_child_process(cmd, &BUN_PATH, false).await?;
    handle_child(
        &job.id,
        conn,
        mem_peak,
        canceled_by,
        child,
        false,
        worker_name,
        &job.workspace_id,
        &format!("install of {label}"),
        None,
        false,
        &mut Some(occupancy_metrics),
        None,
        None,
    )
    .await?;

    // Only what jobs read is kept: the registry config may hold a token.
    let ready = staging.0.join("ready");
    tokio::fs::create_dir(&ready).await?;
    for kept in ["node_modules", BUN_CACHE] {
        tokio::fs::rename(staging.0.join(kept), ready.join(kept)).await?;
    }
    if let Err(e) = tokio::fs::rename(&ready, entry).await {
        // Another worker installed it first.
        if !entry.is_dir() {
            return Err(Error::internal_err(format!("installing {label}: {e:#}")));
        }
    }
    Ok(())
}

async fn instance_registry(
    setting: &tokio::sync::RwLock<Option<String>>,
    name: &str,
    job: &MiniPulledJob,
    conn: &Connection,
) -> Option<String> {
    let value = setting
        .read()
        .await
        .clone()
        .filter(|s| !s.trim().is_empty());
    read_ee_registry(value, name, &job.id, &job.workspace_id, conn).await
}

/// Removes the least recently used entries no job holds until the rest fit in `max` bytes.
fn evict(dir: &Path, max: u64) {
    let Ok(files) = std::fs::read_dir(dir) else {
        return;
    };
    let mut entries = vec![];
    for file in files.flatten() {
        let path = file.path();
        let Ok(meta) = file.metadata() else { continue };
        if !meta.is_dir() {
            continue;
        }
        if file.file_name().to_string_lossy().starts_with('.') {
            let age = meta.modified().ok().and_then(|m| m.elapsed().ok());
            if age.is_some_and(|age| age > STAGING_MAX_AGE) {
                let _ = std::fs::remove_dir_all(&path);
            }
            continue;
        }
        let last_used = std::fs::metadata(lock_path(&path))
            .and_then(|m| m.modified())
            .unwrap_or(SystemTime::UNIX_EPOCH);
        entries.push((last_used, dir_size(&path.join("node_modules")), path));
    }
    entries.sort();
    let mut total: u64 = entries.iter().map(|(_, size, _)| size).sum();
    for (_, size, path) in entries {
        if total <= max {
            break;
        }
        let Ok(lock) = File::options()
            .create(true)
            .append(true)
            .open(lock_path(&path))
        else {
            continue;
        };
        if !matches!(FileExt::try_lock_exclusive(&lock), Ok(true)) {
            continue;
        }
        // Renamed first: a removal cut short would leave an entry that looks installed. What is
        // left of a staging directory is removed by a later eviction.
        let removed = dir.join(format!(".staging-{}", uuid::Uuid::new_v4()));
        match std::fs::rename(&path, &removed) {
            Ok(()) => {
                total -= size;
                let _ = std::fs::remove_dir_all(&removed);
            }
            Err(e) => tracing::warn!("Could not remove {}: {e:#}", path.display()),
        }
    }
}

fn dir_size(dir: &Path) -> u64 {
    let Ok(files) = std::fs::read_dir(dir) else {
        return 0;
    };
    files
        .flatten()
        .filter_map(|f| Some((f.path(), f.metadata().ok()?)))
        .map(|(path, meta)| {
            if meta.is_dir() {
                dir_size(&path)
            } else {
                meta.len()
            }
        })
        .sum()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn annotations_need_a_known_binary_and_an_exact_version() {
        let sources = parse_sources(BUILT_IN).unwrap();
        let parse = |code: &str, prefix| parse_annotations(code, prefix, &sources);
        let binary =
            |name: &str, version: &str| Binary { name: name.into(), version: version.into() };
        assert_eq!(
            parse(
                "// sandbox\n// bin: claude@0.3.358\n// bin: billing@x\n// bin: codex\n// bin: jq@1.7.1\n\n//bin: codex@0.180.0-alpha.1\ncode()\n// bin: claude@9.9.9",
                "//",
            )
            .unwrap(),
            (
                vec![binary("claude", "0.3.358"), binary("codex", "0.180.0-alpha.1")],
                vec!["jq".to_string()]
            )
        );
        // The version ends up in a path and in an npm spec.
        for bad in ["latest", "^0.3.0", "0.3.358/../x", "1.2.3 || 2", ""] {
            assert!(parse(&format!("# bin: claude@{bad}"), "#").is_err());
        }
    }

    #[test]
    fn scripts_calling_the_claude_command_get_the_version_it_names() {
        let sources = parse_sources(BUILT_IN).unwrap();
        let command = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docker/claude.sh");
        let implied = |code: &str| implied_claude(code, &[], &command, &sources);
        for code in [
            r#"query({ options: { pathToClaudeCodeExecutable: "/usr/bin/claude" } })"#,
            "x=1\nclaude -p 'hi'",
            "out=$(claude --version)",
            r#"execSync("claude -p hi")"#,
            r#"spawn("claude", ["-p", prompt])"#,
            "subprocess.run(['claude', '-p', prompt])",
        ] {
            assert_eq!(implied(code).unwrap().name, "claude", "{code}");
        }
        for code in [
            "// volume: claude .claude",
            "model = 'claude-opus-5-6'",
            r#"["claude", "codex"]"#,
        ] {
            assert_eq!(implied(code), None, "{code}");
        }
        let requested = Binary { name: "claude".into(), version: "1.2.3".into() };
        assert_eq!(
            implied_claude("claude -p hi", &[requested], &command, &sources),
            None
        );
        // An image with the real binary there.
        let binary = std::env::current_exe().unwrap();
        assert_eq!(implied_claude("claude -p hi", &[], &binary, &sources), None);
    }

    #[test]
    fn listed_binaries_are_checked() {
        let one = |name: &str, package: &str, path: &str| {
            parse_sources(
                &serde_json::json!({ name: { "npm": package, "path": path } }).to_string(),
            )
        };
        assert!(one(
            "open-code",
            "opencode-{os}-{arch}@{version}",
            "bin/opencode"
        )
        .is_ok());
        for (name, package, path) in [
            ("job", "x@{version}", "x"),
            ("../x", "x@{version}", "x"),
            ("x", "x@1.2.3", "x"),
            ("x", "x@{version}", "../x"),
            ("x", "x@{version}", "/bin/sh"),
            ("x", "x@{version}", ""),
        ] {
            assert!(one(name, package, path).is_err(), "{name} {package} {path}");
        }
    }

    // Nothing is installed on Windows, where files opened for appending cannot be locked.
    #[cfg(unix)]
    #[test]
    fn eviction_spares_binaries_in_use() {
        let dir = std::env::temp_dir().join(format!("wm-binaries-{}", uuid::Uuid::new_v4()));
        let entry = |name: &str, secs: u64| {
            let path = dir.join(name);
            std::fs::create_dir_all(path.join(PACKAGE_DIR)).unwrap();
            std::fs::write(path.join(PACKAGE_DIR).join("bin"), [0; 100]).unwrap();
            let lock = File::create(lock_path(&path)).unwrap();
            lock.set_modified(SystemTime::UNIX_EPOCH + Duration::from_secs(secs))
                .unwrap();
            (path, lock)
        };
        let (oldest, in_use) = entry("claude-1", 1);
        FileExt::lock_shared(&in_use).unwrap();
        let (older, _) = entry("claude-2", 2);
        let (newest, _) = entry("codex-1", 3);

        evict(&dir, 200);
        assert!(oldest.is_dir() && !older.exists() && newest.is_dir());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
