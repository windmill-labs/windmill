//! Coding agents a script asks for with `agent: <name>@<version>` in its leading comments.
//!
//! The worker installs the agent's platform package once and gives it, read-only, to the jobs
//! of every workspace. That sharing is safe only as long as nothing a workspace controls reaches
//! an install: the packages are the fixed list below, at an exact version, from the instance's
//! registry and never a workspace's own, and no package script runs.

use std::{
    collections::HashMap,
    fs::File,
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
    static ref AGENTS_DIR: PathBuf = Path::new(&*ROOT_CACHE_DIR).join("agents");

    /// Agents the operator provides, for workers that cannot reach an npm registry: a derived
    /// image or an init script unpacks each npm package into `<name>-<version>`. Never written to.
    static ref BUNDLED_DIR: PathBuf = std::env::var("AGENT_BINARIES_BUNDLED_DIR")
        .unwrap_or_else(|_| "/usr/local/agents".to_string())
        .into();

    /// Past this, installing an agent removes the least recently used ones no job is using.
    static ref AGENT_BINARIES_MAX_MB: u64 = std::env::var("AGENT_BINARIES_MAX_MB")
        .ok()
        .and_then(|x| x.parse().ok())
        .unwrap_or(4096);

    static ref EXACT_VERSION: regex::Regex =
        regex::Regex::new(r"^\d+\.\d+\.\d+(-[0-9A-Za-z.-]+)?$").unwrap();
}

/// The package as installed, and the bun cache it was installed from, hard-linked to it.
const PACKAGE_DIR: &str = "node_modules/agent";
const BUN_CACHE: &str = "bun_cache";

/// A staging directory this old was left by a worker that died.
const STAGING_MAX_AGE: Duration = Duration::from_secs(3600);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AgentKind {
    Claude,
    Codex,
}

#[derive(Debug, PartialEq, Eq)]
struct Agent {
    kind: AgentKind,
    version: String,
}

impl Agent {
    /// The npm spec of the package holding the binary, and the binary's path in it.
    fn package(&self) -> Option<(String, String)> {
        let version = &self.version;
        let (os, triple_os) = match std::env::consts::OS {
            "linux" => ("linux", "unknown-linux-musl"),
            "macos" => ("darwin", "apple-darwin"),
            _ => return None,
        };
        let arch = match std::env::consts::ARCH {
            "x86_64" => "x64",
            "aarch64" => "arm64",
            _ => return None,
        };
        Some(match self.kind {
            AgentKind::Claude => (
                format!("npm:@anthropic-ai/claude-agent-sdk-{os}-{arch}@{version}"),
                "claude".to_string(),
            ),
            AgentKind::Codex => (
                format!("npm:@openai/codex@{version}-{os}-{arch}"),
                format!("vendor/{}-{triple_os}/bin/codex", std::env::consts::ARCH),
            ),
        })
    }

    fn name(&self) -> &'static str {
        match self.kind {
            AgentKind::Claude => "claude",
            AgentKind::Codex => "codex",
        }
    }

    fn bundled_package(&self, binary: &str) -> Option<PathBuf> {
        let package = BUNDLED_DIR.join(format!("{}-{}", self.name(), self.version));
        package.join(binary).is_file().then_some(package)
    }

    /// The platform is part of the name: workers of different ones can share the cache.
    fn cache_entry(&self) -> PathBuf {
        AGENTS_DIR.join(format!(
            "{}-{}-{}-{}",
            self.name(),
            self.version,
            std::env::consts::OS,
            std::env::consts::ARCH
        ))
    }

    /// The variable telling the script where the binary is.
    fn path_env(&self) -> &'static str {
        match self.kind {
            AgentKind::Claude => "WM_CLAUDE_PATH",
            AgentKind::Codex => "WM_CODEX_PATH",
        }
    }
}

/// The agents named in the leading comments. A line is an annotation only when it names a known
/// agent followed by `@`, so that prose such as `# agent: billing` stays a comment.
fn parse_annotations(code: &str, comment_prefix: &str) -> Result<Vec<Agent>, String> {
    let mut agents: Vec<Agent> = vec![];
    if comment_prefix.is_empty() {
        return Ok(agents);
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
            .strip_prefix("agent:")
            .and_then(|spec| spec.trim().split_once('@'))
        else {
            continue;
        };
        let kind = match name {
            "claude" => AgentKind::Claude,
            "codex" => AgentKind::Codex,
            _ => continue,
        };
        if !EXACT_VERSION.is_match(version) {
            return Err(format!(
                "Invalid agent annotation '{name}@{version}': an exact version is required, such as {name}@1.2.3"
            ));
        }
        if agents.iter().any(|a| a.kind == kind) {
            return Err(format!("Agent '{name}' is requested more than once"));
        }
        agents.push(Agent { kind, version: version.to_string() });
    }
    Ok(agents)
}

/// Where the packages of the agents `code` asks for are mounted in its jail.
pub(crate) fn mount_points(code: &str, comment_prefix: &str) -> Vec<PathBuf> {
    parse_annotations(code, comment_prefix)
        .unwrap_or_default()
        .iter()
        .filter_map(|agent| {
            let (_, binary) = agent.package()?;
            Some(
                agent
                    .bundled_package(&binary)
                    .unwrap_or_else(|| agent.cache_entry().join(PACKAGE_DIR)),
            )
        })
        .collect()
}

/// The agents installed for one job. Holding it keeps them from being removed.
#[derive(Default)]
pub(crate) struct JobAgents {
    /// Bun caches holding the same packages, for the installs of an agent's SDK, which depends
    /// on them.
    pub(crate) bun_caches: Vec<PathBuf>,
    _in_use: Vec<File>,
}

/// Installs the agents `code` asks for, then points the job at them: a variable in `envs` with
/// each binary's path, and a read-only mount of its package at that same path in `mounts`.
pub(crate) async fn setup_agents(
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
) -> error::Result<JobAgents> {
    let mut job_agents = JobAgents::default();
    for agent in parse_annotations(code, comment_prefix).map_err(Error::ExecutionErr)? {
        let Some((spec, binary)) = agent.package() else {
            return Err(Error::ExecutionErr(format!(
                "Agent '{}' is not available on this worker's platform ({} {})",
                agent.name(),
                std::env::consts::OS,
                std::env::consts::ARCH
            )));
        };
        if let Some(bundled) = agent.bundled_package(&binary) {
            expose(&agent, &bundled, &binary, envs, mounts);
            continue;
        }
        let entry = agent.cache_entry();
        tokio::fs::create_dir_all(&*AGENTS_DIR).await?;
        let in_use = lock_in_use(&entry).await?;
        let package = entry.join(PACKAGE_DIR);
        if !package.join(&binary).is_file() {
            install(
                &agent,
                &spec,
                &entry,
                job,
                conn,
                mem_peak,
                canceled_by,
                worker_name,
                occupancy_metrics,
            )
            .await
            .map_err(|e| install_error(&agent, &spec, e))?;
            if !package.join(&binary).is_file() {
                return Err(Error::ExecutionErr(format!(
                    "The package of {}@{} has no binary where one is expected",
                    agent.name(),
                    agent.version
                )));
            }
            tokio::task::spawn_blocking(|| evict(&AGENTS_DIR, *AGENT_BINARIES_MAX_MB << 20))
                .await
                .map_err(|e| Error::internal_err(format!("removing unused agents: {e:#}")))?;
        }
        expose(&agent, &package, &binary, envs, mounts);
        job_agents.bun_caches.push(entry.join(BUN_CACHE));
        job_agents._in_use.push(in_use);
    }
    Ok(job_agents)
}

fn expose(
    agent: &Agent,
    package: &Path,
    binary: &str,
    envs: &mut HashMap<String, String>,
    mounts: &mut String,
) {
    let path = package.join(binary).to_string_lossy().into_owned();
    envs.insert(agent.path_env().to_string(), path);
    let package = nsjail_str(&package.to_string_lossy());
    mounts.push_str(&format!(
        "\nmount {{\n    src: {package}\n    dst: {package}\n    is_bind: true\n    rw: false\n}}\n"
    ));
}

fn install_error(agent: &Agent, spec: &str, e: Error) -> Error {
    // A canceled or timed out job is not a failed download.
    let Error::ExitStatus(..) = e else { return e };
    let (name, version) = (agent.name(), &agent.version);
    let package = spec.trim_start_matches("npm:");
    Error::ExecutionErr(format!(
        "Could not install the agent {name}@{version}: see the job's logs for npm's answer. \
         If this worker cannot reach the npm registry, either set a registry that has {package} \
         in the instance settings (Enterprise Edition), or unpack that npm package into {} on the worker, \
         from its image or an init script.",
        BUNDLED_DIR.join(format!("{name}-{version}")).display()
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
    .map_err(|e| Error::internal_err(format!("locking an agent: {e:#}")))?
    .map_err(Error::from)
}

struct Staging(PathBuf);

impl Drop for Staging {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

async fn install(
    agent: &Agent,
    spec: &str,
    entry: &Path,
    job: &MiniPulledJob,
    conn: &Connection,
    mem_peak: &mut i32,
    canceled_by: &mut Option<CanceledBy>,
    worker_name: &str,
    occupancy_metrics: &mut OccupancyMetrics,
) -> error::Result<()> {
    let label = format!("{}@{}", agent.name(), agent.version);
    append_logs(
        &job.id,
        &job.workspace_id,
        format!("\n--- INSTALLING {label} ---\n"),
        conn,
    )
    .await;

    let staging = Staging(AGENTS_DIR.join(format!(".staging-{}", job.id)));
    tokio::fs::create_dir_all(&staging.0).await?;
    let dir = staging.0.to_string_lossy().into_owned();
    tokio::fs::write(
        staging.0.join("package.json"),
        serde_json::json!({ "dependencies": { "agent": spec } }).to_string(),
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
            Err(e) => tracing::warn!("Could not remove agent {}: {e:#}", path.display()),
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
    fn annotations_need_a_known_agent_and_an_exact_version() {
        let parsed = parse_annotations(
            "// sandbox\n// agent: claude@0.3.358\n// agent: billing@x\n// agent: codex\n\n//agent: codex@0.180.0-alpha.1\ncode()\n// agent: claude@9.9.9",
            "//",
        )
        .unwrap();
        assert_eq!(
            parsed,
            [
                Agent { kind: AgentKind::Claude, version: "0.3.358".into() },
                Agent { kind: AgentKind::Codex, version: "0.180.0-alpha.1".into() },
            ]
        );
        // The version ends up in a path and in an npm spec.
        for bad in ["latest", "^0.3.0", "0.3.358/../x", "1.2.3 || 2", ""] {
            assert!(parse_annotations(&format!("# agent: claude@{bad}"), "#").is_err());
        }
    }

    #[test]
    fn eviction_spares_agents_in_use() {
        let dir = std::env::temp_dir().join(format!("wm-agents-{}", uuid::Uuid::new_v4()));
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
