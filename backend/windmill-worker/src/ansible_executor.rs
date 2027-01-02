#[cfg(unix)]
use std::{collections::HashMap, os::unix::fs::PermissionsExt, path::PathBuf, process::Stdio};

#[cfg(windows)]
use std::{collections::HashMap, path::PathBuf, process::Stdio};

use anyhow::anyhow;
use futures::future::try_join_all;
use futures::StreamExt;
use itertools::Itertools;
use serde::{Deserialize, Serialize};
use serde_json::value::RawValue;
use tokio::io::AsyncWriteExt;
use tokio::process::Command;
use uuid::Uuid;
use windmill_common::{
    error,
    git_sync_oss::{sanitize_git_url, validate_git_repo_url},
    worker::{
        is_allowed_file_location, split_python_requirements, to_raw_value,
        try_parse_locked_python_version_from_requirements, write_file,
        write_file_at_user_defined_location, Connection, PyVAlias, WORKER_CONFIG,
    },
};
use windmill_queue::MiniPulledJob;

use windmill_parser_yaml::{
    validate_vault_id, AnsibleRequirements, GitRepo, PreexistingAnsibleInventory,
    ResourceOrVariablePath,
};
use windmill_queue::{append_logs, CanceledBy};

use crate::{
    bash_executor::BIN_BASH,
    common::{
        build_command_with_isolation, check_executor_binary_exists, get_reserved_variables,
        interpolate_template, proto_str, read_and_check_result, render_nsjail_rlimit_as,
        render_nsjail_rlimit_fsize, resolve_nsjail_timeout, resolve_nsjail_tmp_mount_block,
        script_envars, start_child_process, transform_json, validate_relative_path, JobStagingDir,
        OccupancyMetrics, DEV_CONF_NSJAIL,
    },
    handle_child::{handle_child, run_future_with_polling_update_job_poller},
    is_sandboxing_enabled,
    python_executor::{create_dependencies_dir, handle_python_reqs, uv_pip_compile},
    PyV, DISABLE_NUSER, GIT_PATH, HOME_ENV, NSJAIL_ANSIBLE_RLIMIT_AS_MB, NSJAIL_PATH,
    NSJAIL_RLIMIT_FSIZE_MB, PATH_ENV, PROXY_ENVS, PY_INSTALL_DIR, TRACING_PROXY_CA_CERT_PATH,
    TZ_ENV,
};
use windmill_common::client::AuthedClient;
use yaml_rust::Yaml;

lazy_static::lazy_static! {
    static ref ANSIBLE_PLAYBOOK_PATH: String =
    std::env::var("ANSIBLE_PLAYBOOK_PATH").unwrap_or("/usr/local/bin/ansible-playbook".to_string());

    static ref ANSIBLE_GALAXY_PATH: String =
    std::env::var("ANSIBLE_GALAXY_PATH").unwrap_or("/usr/local/bin/ansible-galaxy".to_string());
}

const NSJAIL_CONFIG_RUN_ANSIBLE_CONTENT: &str = include_str!("../nsjail/run.ansible.config.proto");
const NSJAIL_CONFIG_GALAXY_ANSIBLE_CONTENT: &str =
    include_str!("../nsjail/galaxy.ansible.config.proto");
const NSJAIL_CONFIG_GIT_ANSIBLE_CONTENT: &str = include_str!("../nsjail/git.ansible.config.proto");
/// `ansible-galaxy ... list` only reads the install dirs.
const GALAXY_LIST_NSJAIL_TIMEOUT: &str = "120";
/// The transports every git the executor starts may use, galaxy's included: authenticated
/// network ones only, so a repository is never read from a local path and the plaintext
/// `git://` transport (which also enables `core.gitProxy`) is not available.
const GIT_ALLOW_PROTOCOL: &str = "http:https:ssh";
const WINDMILL_ANSIBLE_PASSWORD_FILENAME: &str = ".windmill.ansible_vault_password_file";

const DELEGATE_GIT_REPO_TARGET: &str = "delegate_git_repository";

/// Ansible's `Display` writes to `sys.stdout` and never flushes, relying on a terminal being
/// line-buffered. Windmill hands it a pipe, where python block-buffers instead, so without this
/// the job log arrives in bursts rather than as tasks run. No ansible.cfg knob covers it.
/// The nsjail path sets the same var in `nsjail/run.ansible.config.proto`.
const PYTHONUNBUFFERED_ENV: &str = "PYTHONUNBUFFERED";

/// Usable bytes in `sockaddr_un.sun_path` (108 minus the NUL). An ABI constant, not a
/// filesystem limit — which is why only the socket breaks while every regular file in the
/// same job dir is fine.
const AF_UNIX_PATH_LIMIT: usize = 107;

/// Root for the per-job dir in which ansible's persistent-connection plugins
/// (`network_cli`, `httpapi`, `netconf`) bind their unix socket, named after a digest of the
/// connection. `sockaddr_un.sun_path` caps the whole socket path at [`AF_UNIX_PATH_LIMIT`],
/// which the job dir alone already exhausts, so the socket dir must stay short and cannot
/// live under `ANSIBLE_HOME` (which Windmill pins into the job dir).
///
/// Fixed, and directly under `/tmp`, for two reasons that are easy to undo by accident:
/// `/tmp`'s sticky bit is what stops another uid renaming our root away, the one property
/// [`prepare_socket_root`] needs from a parent; and every component of a fixed path is one
/// nobody can point elsewhere, so trusting the root does not mean trusting an ancestor
/// chain. Notably NOT under `WINDMILL_DIR`: the shipped image chmods that tree to a
/// non-sticky 0777 so any UID can write it (`Dockerfile`, "Make directories
/// world-accessible for any UID"), which is exactly the parent an attacker can swap entries
/// in.
const PERSISTENT_CONTROL_PATH_ROOT: &str = "/tmp/wm-pc";

/// Ansible's env var for `[persistent_connection] control_path_dir`.
const ANSIBLE_CONTROL_PATH_DIR_ENV: &str = "ANSIBLE_PERSISTENT_CONTROL_PATH_DIR";

/// The budget this whole change exists to protect: root + `/` + a 32-char job uuid + `/` +
/// a socket name, allowing a full 40-char sha1 (ansible truncates it far shorter today, but
/// a custom control path may not).
const _: () = assert!(PERSISTENT_CONTROL_PATH_ROOT.len() + 1 + 32 + 1 + 40 <= AF_UNIX_PATH_LIMIT);

/// Cleared when the root cannot be trusted (see [`prepare_socket_root`]), which makes jobs
/// stop naming it and fall back to ansible's own `{ANSIBLE_HOME}/pc` default — inside the
/// job dir, so worker-owned. Network playbooks then fail on the path length as they did
/// before this dir existed, which beats handing an attacker the socket a device session
/// runs over. Defaults to trusted: the check runs at worker start, before any job.
static SOCKET_ROOT_TRUSTED: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(true);

/// Socket dir for `job_id`, or `None` when the root is untrusted. Per-job on purpose:
/// socket names hash host+credentials, so concurrent jobs sharing a dir would reuse each
/// other's connection daemon.
fn persistent_control_path_dir(job_id: &Uuid) -> Option<String> {
    SOCKET_ROOT_TRUSTED
        .load(std::sync::atomic::Ordering::Relaxed)
        .then(|| format!("{PERSISTENT_CONTROL_PATH_ROOT}/{}", job_id.simple()))
}

/// Whether `name` is one this module could have created, i.e. `Uuid::simple` (32 hex, no
/// hyphens). Belt to the root check's braces: nothing else should ever be in there.
#[cfg(unix)]
fn is_persistent_control_path_dir_name(name: &str) -> bool {
    name.len() == 32 && Uuid::try_parse(name).is_ok()
}

/// Removes the job's socket dir on the way out. It lives outside `job_dir`, so the
/// worker's job-dir sweep does not cover it.
struct PersistentControlPathGuard(String);

impl Drop for PersistentControlPathGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Claim the socket-dir root at worker start, then reap dirs left behind by workers that
/// died before their guard could run.
#[cfg(unix)]
pub async fn prepare_persistent_control_path_root() {
    // A play holds its socket dir for as long as it runs, touching the mtime only when
    // connections open, so anything younger than the longest permitted job may still be
    // live — including on another worker sharing this host.
    let stale_after = std::time::Duration::from_secs(
        windmill_common::worker::MAX_TIMEOUT.saturating_add(24 * 60 * 60),
    );
    prepare_socket_root(PERSISTENT_CONTROL_PATH_ROOT, stale_after).await
}

/// Reject a root that another local user could control, and mark it untrusted so jobs stop
/// naming it. Returns without sweeping in that case.
///
/// SECURITY: the root sits in a world-writable `/tmp`, so a local user who wins the race to
/// create it owns the parent of every job's socket dir —
/// enough to hand ansible a socket of their choosing (a device session, credentials and
/// all, runs over it), or to swap in a symlink and redirect the sweep's path-based
/// `remove_dir_all` onto a target of their choosing, as the worker's uid. Three things must
/// hold: the root is a real directory (`symlink_metadata` reports the link's own type
/// without following it, so `is_dir()` cannot be satisfied by a symlink), we own it and
/// nobody else can write it, and its parent cannot be used to replace it — which needs the
/// parent either not writable by others, or sticky, since the sticky bit is exactly what
/// stops a non-owner renaming an entry out of a shared dir. The root is validated after the
/// create attempt, never before: anything else races whoever creates it first.
#[cfg(unix)]
async fn prepare_socket_root(root: &str, stale_after: std::time::Duration) {
    use std::os::unix::fs::{MetadataExt, PermissionsExt};

    let untrusted = |reason: String| {
        tracing::error!(
            "Refusing to use the ansible persistent-connection socket root at {root}: {reason}. \
             Ansible network playbooks on this host will keep failing with `AF_UNIX path too \
             long` until this is resolved."
        );
        SOCKET_ROOT_TRUSTED.store(false, std::sync::atomic::Ordering::Relaxed);
    };

    if let Some(parent) = std::path::Path::new(root).parent() {
        // Resolved, not `symlink_metadata`: what matters is the mode of the directory the
        // entries actually live in, and a symlinked parent is normal (macOS `/tmp`).
        match tokio::fs::metadata(parent).await {
            Ok(meta) => {
                let mode = meta.permissions().mode();
                if mode & 0o022 != 0 && mode & 0o1000 == 0 {
                    return untrusted(format!(
                        "its parent {} is writable by other users and not sticky (mode={:o}), \
                         so they could replace the root",
                        parent.display(),
                        mode & 0o7777
                    ));
                }
            }
            Err(e) => return untrusted(format!("cannot stat its parent: {e}")),
        }
    }

    // Non-recursive on purpose: `recursive` reports success for a path that already
    // exists, which under a sticky parent (where others may still *create* the
    // not-yet-existing `pc`, only not rename ours away) would hand us whatever another uid
    // raced into place. Create-or-EEXIST, then validate whatever is actually there.
    match tokio::fs::DirBuilder::new().mode(0o700).create(root).await {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
        Err(e) => return untrusted(format!("it could not be created: {e}")),
    }

    match tokio::fs::symlink_metadata(root).await {
        Ok(meta) if meta.is_dir() => {
            let mode = meta.permissions().mode();
            // Trusted means usable as well as safe: without owner rwx ansible cannot create
            // its per-job dir, and a trusted-but-unusable root would hand every network
            // playbook a permission error instead of the working fallback.
            if meta.uid() != nix::unistd::Uid::effective().as_raw()
                || mode & 0o022 != 0
                || mode & 0o700 != 0o700
            {
                return untrusted(format!(
                    "it is not owned by this worker, is writable by others, or is not \
                     writable by us (uid={}, mode={:o})",
                    meta.uid(),
                    mode & 0o7777
                ));
            }
        }
        Ok(_) => {
            return untrusted(
                "it is not a directory (possibly a symlink planted by another local user)"
                    .to_string(),
            )
        }
        Err(e) => return untrusted(format!("it could not be stat'd: {e}")),
    }

    let Ok(mut entries) = tokio::fs::read_dir(root).await else {
        return;
    };
    while let Ok(Some(entry)) = entries.next_entry().await {
        // Only reap what we could have created. Nothing else should ever be in a root we
        // made 0700 ourselves, but this is a recursive delete running as the worker's uid:
        // cheap to bound by name, expensive to get wrong.
        if !entry
            .file_name()
            .to_str()
            .is_some_and(is_persistent_control_path_dir_name)
        {
            continue;
        }
        // `DirEntry::metadata` does not traverse symlinks, so a planted link is never
        // followed here either.
        let stale = match entry.metadata().await.and_then(|m| m.modified()) {
            Ok(modified) => modified.elapsed().is_ok_and(|e| e > stale_after),
            Err(_) => false,
        };
        if stale {
            let _ = tokio::fs::remove_dir_all(entry.path()).await;
        }
    }
}

/// Validate every user-controlled field of a `GitRepo` before it reaches `git`. The `url` goes
/// through the transport allowlist (`validate_git_repo_url`); `branch` and `commit` are passed as
/// positional/option arguments, so a leading `-` would let git parse them as options (argument
/// injection). Called at each entry point that spawns `git` with these fields.
fn validate_git_repo(repo: &GitRepo) -> error::Result<()> {
    validate_ansible_git_url(&repo.url)?;
    validate_git_repo_target(&repo.target_path)?;
    for (field, value) in [("branch", &repo.branch), ("commit", &repo.commit)] {
        if let Some(value) = value {
            if value.trim_start().starts_with('-') {
                return Err(error::Error::BadRequest(format!(
                    "Invalid git repository `{field}`: must not start with '-'"
                )));
            }
        }
    }
    Ok(())
}

/// [`validate_git_repo_url`], without the `git://` transport it accepts: every git the executor
/// starts runs under [`GIT_ALLOW_PROTOCOL`], so such a URL would only fail later, at the clone.
fn validate_ansible_git_url(url: &str) -> error::Result<()> {
    validate_git_repo_url(url)?;
    let scheme = url.trim().split_once("://").map(|(s, _)| s);
    if scheme.is_some_and(|s| s.eq_ignore_ascii_case("git")) {
        return Err(error::Error::BadRequest(format!(
            "Invalid git repository URL `{url}`: the `git://` transport is not supported for \
             Ansible repositories, use an https or ssh URL"
        )));
    }
    Ok(())
}

/// Reject a clone target that would not resolve to a fresh, plain subdirectory of the job dir.
/// A target with a `.git` component (any case) could give a cloned subtree the shape of a git
/// directory; an empty, `.`, or job-dir-equivalent target would clone onto the job dir itself.
/// Either way a later command run in the job dir could then discover a repository there. Shared
/// by the lock and run phases, and mirrored at parse time in the yaml parser.
pub fn validate_git_repo_target(target: &str) -> error::Result<()> {
    let reject = |msg: &str| {
        error::Error::BadRequest(format!("Invalid git repository `target` `{target}`: {msg}"))
    };
    let trimmed = target.trim();
    if trimmed.is_empty() {
        return Err(reject("must not be empty"));
    }
    let mut has_normal = false;
    for component in std::path::Path::new(trimmed).components() {
        match component {
            std::path::Component::Normal(c) => {
                has_normal = true;
                if c.to_string_lossy().eq_ignore_ascii_case(".git") {
                    return Err(reject("must not contain a `.git` path component"));
                }
            }
            // `.` carries no path; `..`, a root or a prefix would leave the job dir and is
            // caught again by `is_allowed_file_location` at the point of use.
            std::path::Component::CurDir => {}
            _ => {}
        }
    }
    if !has_normal {
        return Err(reject("must name a subdirectory of the job directory"));
    }
    Ok(())
}

/// A worker-owned, empty directory to run `git` from, so no repository is discovered from the
/// job dir (or a directory above it) while git resolves what repository a command operates on.
/// Lives outside the job dir and is removed on drop.
struct NeutralGitCwd {
    base: PathBuf,
    path: PathBuf,
}

impl NeutralGitCwd {
    fn new() -> std::io::Result<Self> {
        // Nested so the directory git runs from has a dedicated, worker-owned parent to use as
        // the discovery ceiling (git never excludes the working directory itself).
        let base = std::env::temp_dir().join(format!("wm-git-cwd-{}", Uuid::new_v4().simple()));
        let path = base.join("cwd");
        std::fs::create_dir_all(&path)?;
        Ok(Self { base, path })
    }
}

impl Drop for NeutralGitCwd {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.base);
    }
}

/// A `git` invocation for the ansible lock/run phases, configured with the worker's environment
/// only and run from a worker-owned empty directory. `GIT_CEILING_DIRECTORIES` stops git from
/// walking above that directory during repository discovery, so a job dir — or job content
/// shaped like a repository — is never the repository a command reads its configuration from.
fn ansible_git_command(cwd: &NeutralGitCwd, git_ssh_cmd: &str) -> Command {
    let mut cmd = Command::new(GIT_PATH.as_str());
    configure_ansible_git(&mut cmd, &cwd.path, git_ssh_cmd);
    cmd
}

/// Apply the lock/run-phase git environment to `cmd`: the worker's environment only, run from
/// `cwd`, with `GIT_CEILING_DIRECTORIES` set to `cwd`'s parent so repository discovery never
/// ascends above `cwd`. Split from [`ansible_git_command`] so the discovery behaviour can be
/// tested with an arbitrary working directory.
fn configure_ansible_git(cmd: &mut Command, cwd: &std::path::Path, git_ssh_cmd: &str) {
    // git never excludes the working directory from discovery, so the ceiling that stops the
    // upward walk must be the parent: discovery then finds nothing above `cwd`.
    let ceiling = cwd.parent().unwrap_or(cwd);
    cmd.current_dir(cwd)
        .env_clear()
        .envs(PROXY_ENVS.clone())
        .env("PATH", PATH_ENV.as_str())
        .env("TZ", TZ_ENV.as_str())
        .env("GIT_SSH_COMMAND", git_ssh_cmd)
        .env("GIT_ALLOW_PROTOCOL", GIT_ALLOW_PROTOCOL)
        .env("GIT_CEILING_DIRECTORIES", ceiling.as_os_str());
}

/// One `git` invocation for the lock phase. When sandboxing applies the command runs inside the
/// ansible dependency jail (a fresh network and mount namespace that sees only the worker-owned
/// working directory and, when given, `writable` — the clone target), so git and anything it
/// starts never share the worker's namespaces. Otherwise it is a plain git run from the same
/// worker-owned empty directory. The caller appends the git arguments and, when jailed, keeps
/// the returned staging dir alive until the command exits. `program` is what to report to
/// `start_child_process`/`handle_child`.
async fn lock_phase_git_command(
    cwd: &NeutralGitCwd,
    job_dir: &str,
    git_ssh_cmd: &str,
    writable: Option<&std::path::Path>,
    config_isolation: bool,
    nsjail_timeout: &str,
) -> error::Result<(Command, Option<JobStagingDir>, &'static str)> {
    if !is_sandboxing_enabled() {
        let mut cmd = ansible_git_command(cwd, git_ssh_cmd);
        if config_isolation {
            cmd.env("GIT_CONFIG_GLOBAL", "/dev/null");
        }
        return Ok((cmd, None, GIT_PATH.as_str()));
    }

    let staging = JobStagingDir::new(job_dir, "git").await?;
    let writable_mounts = writable
        .map(|p| {
            let p = proto_str(&p.to_string_lossy());
            format!("mount {{\n    src: {p}\n    dst: {p}\n    is_bind: true\n    rw: true\n}}\n")
        })
        .unwrap_or_default();
    let identities = git_ssh_identity_files(job_dir)
        .await
        .iter()
        .map(|p| {
            let p = proto_str(p);
            format!("mount {{\n    src: {p}\n    dst: {p}\n    is_bind: true\n    mandatory: false\n}}\n")
        })
        .join("");
    write_file(
        &staging.path,
        "git.config.proto",
        &NSJAIL_CONFIG_GIT_ANSIBLE_CONTENT
            .replace("{TIMEOUT}", nsjail_timeout)
            .replace("{CLONE_NEWUSER}", &(!*DISABLE_NUSER).to_string())
            .replace("{TRACING_PROXY_CA_CERT_PATH}", &*TRACING_PROXY_CA_CERT_PATH)
            .replace("#{DEV}", DEV_CONF_NSJAIL)
            .replace(
                "{TMP_MOUNT_BLOCK}",
                &resolve_nsjail_tmp_mount_block(job_dir).await,
            )
            .replace("{NEUTRAL_BASE}", &proto_str(&cwd.base.to_string_lossy()))
            .replace("{NEUTRAL_DIR}", &proto_str(&cwd.path.to_string_lossy()))
            .replace("{WRITABLE_MOUNTS}", &writable_mounts)
            .replace("{EXTRA_MOUNTS}", &identities),
    )?;
    let mut cmd = Command::new(NSJAIL_PATH.as_str());
    cmd.current_dir(&staging.path)
        .args(["--config", &staging.entry("git.config.proto"), "--"])
        .arg(GIT_PATH.as_str())
        .env_clear()
        .envs(PROXY_ENVS.clone())
        .env("PATH", PATH_ENV.as_str())
        .env("TZ", TZ_ENV.as_str())
        .env("GIT_SSH_COMMAND", git_ssh_cmd)
        .env("GIT_ALLOW_PROTOCOL", GIT_ALLOW_PROTOCOL)
        .env("GIT_CEILING_DIRECTORIES", cwd.base.as_os_str());
    if config_isolation {
        cmd.env("GIT_CONFIG_GLOBAL", "/dev/null");
    }
    Ok((cmd, Some(staging), NSJAIL_PATH.as_str()))
}

async fn clone_repo(
    repo: &GitRepo,
    job_dir: &str,
    job_id: &Uuid,
    worker_name: &str,
    conn: &Connection,
    mem_peak: &mut i32,
    canceled_by: &mut Option<CanceledBy>,
    w_id: &str,
    occupancy_metrics: &mut OccupancyMetrics,
    git_ssh_cmd: &str,
) -> error::Result<String> {
    validate_git_repo(repo)?;
    let target_path = is_allowed_file_location(job_dir, &repo.target_path)?;
    let cwd = NeutralGitCwd::new()?;
    // Create the (empty) target up front: git clones into it, and the jail binds it by path.
    create_empty_dir(&target_path)?;
    let nsjail_timeout = resolve_nsjail_timeout(conn, w_id, *job_id, None).await;

    let (mut clone_cmd, _staging, program) = lock_phase_git_command(
        &cwd,
        job_dir,
        git_ssh_cmd,
        Some(&target_path),
        false,
        &nsjail_timeout,
    )
    .await?;
    clone_cmd
        .args(["clone", "--quiet"])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if let Some(branch) = &repo.branch {
        clone_cmd.args(["--branch", branch]);
    }
    clone_cmd.arg(&repo.url);
    clone_cmd.arg(&target_path);

    let clone_cmd_child = start_child_process(clone_cmd, program, false).await?;
    handle_child(
        job_id,
        conn,
        mem_peak,
        canceled_by,
        clone_cmd_child,
        is_sandboxing_enabled(),
        worker_name,
        w_id,
        "git clone",
        None,
        false,
        &mut Some(occupancy_metrics),
        None,
        None,
    )
    .await?;

    // Checkout specific commit if provided
    if let Some(commit) = &repo.commit {
        let (mut checkout_cmd, _staging, program) = lock_phase_git_command(
            &cwd,
            job_dir,
            git_ssh_cmd,
            Some(&target_path),
            false,
            &nsjail_timeout,
        )
        .await?;
        checkout_cmd
            .arg("-C")
            .arg(&target_path)
            .args(["checkout", "--quiet", commit])
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());

        let checkout_cmd_child = start_child_process(checkout_cmd, program, false).await?;
        handle_child(
            job_id,
            conn,
            mem_peak,
            canceled_by,
            checkout_cmd_child,
            is_sandboxing_enabled(),
            worker_name,
            w_id,
            "git checkout",
            None,
            false,
            &mut Some(occupancy_metrics),
            None,
            None,
        )
        .await?;
    }

    let (mut rev_parse_cmd, _staging, _program) = lock_phase_git_command(
        &cwd,
        job_dir,
        git_ssh_cmd,
        Some(&target_path),
        false,
        &nsjail_timeout,
    )
    .await?;

    let commit_hash_output = rev_parse_cmd
        .arg("-C")
        .arg(&target_path)
        .args(["rev-parse", "HEAD"])
        .stderr(Stdio::piped())
        .output()
        .await?;

    if !commit_hash_output.status.success() {
        let stderr = String::from_utf8(commit_hash_output.stderr)?;
        return Err(anyhow!("Error getting git repo commit hash: {stderr}").into());
    }

    let commit_hash = String::from_utf8(commit_hash_output.stdout)?
        .trim()
        .to_string();

    Ok(commit_hash)
}

pub fn create_empty_dir(path: &PathBuf) -> std::io::Result<()> {
    if path.exists() {
        if path.is_dir() {
            let mut entries = std::fs::read_dir(&path)?;
            if entries.next().is_some() {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::AlreadyExists,
                    format!(
                        "Directory '{}' already exists and is not empty",
                        path.display()
                    ),
                ));
            }
            Ok(())
        } else {
            Err(std::io::Error::new(
                std::io::ErrorKind::AlreadyExists,
                format!("Path '{}' exists and is not a directory", path.display()),
            ))
        }
    } else {
        std::fs::create_dir_all(path)
    }
}

/// Lay down the tree of an app-backed repository, which git can't clone
/// because its URL carries no credential.
///
/// The server holds the GitHub App installation token and answers with a
/// tarball of one commit, so the worker never handles a GitHub credential.
/// Going over HTTP rather than the database is also what lets agent workers
/// use app-backed repos at all.
async fn fetch_repo_archive(
    client: &AuthedClient,
    resource_path: &str,
    git_ref: Option<&str>,
    job: &MiniPulledJob,
    job_dir: &str,
    target_path: &str,
    worker_name: &str,
    conn: &Connection,
    mem_peak: &mut i32,
    canceled_by: &mut Option<CanceledBy>,
    occupancy_metrics: &mut OccupancyMetrics,
) -> error::Result<()> {
    let target_path = is_allowed_file_location(job_dir, target_path)?;
    create_empty_dir(&target_path)?;

    // Not in the job directory under a fixed name: `create_file_resources` has
    // already written the run's own files there, from paths the playbook
    // chooses, so a predictable name here could truncate one of them.
    let archive_path = std::env::temp_dir().join(format!("wmill-repo-archive-{}.tar.gz", job.id));

    let url = format!(
        "{}/api/w/{}/github_app/repo_archive/{}",
        client.base_internal_url, client.workspace, resource_path
    );
    let query = git_ref
        .map(|r| vec![("ref", r.to_string())])
        .unwrap_or_default();

    let download_target = target_path.clone();
    let download_archive = archive_path.clone();
    let resource = resource_path.to_string();
    let fetch = async move {
        let response = client.get_streaming(&url, query).await?;
        if !response.status().is_success() {
            let status = response.status();
            let body = response.text().await.unwrap_or_default();
            return Err(error::Error::BadRequest(format!(
                "Failed to download `{}` ({}): {}",
                resource, status, body
            )));
        }

        let commit = response
            .headers()
            .get("x-commit-sha")
            .and_then(|v| v.to_str().ok())
            .unwrap_or("unknown")
            .to_string();

        // Written out chunk by chunk: a repository is arbitrarily large, and
        // holding one in the worker's memory would take every job on it down.
        let mut file = tokio::fs::File::create(&download_archive).await?;
        let mut stream = response.bytes_stream();
        while let Some(chunk) = stream.next().await {
            let chunk = chunk.map_err(|e| anyhow!("Failed to read repository archive: {e}"))?;
            file.write_all(&chunk).await?;
        }
        file.flush().await?;
        drop(file);

        // Dropping the join handle detaches the blocking task rather than
        // stopping it, so the flag is what a cancelled job uses to reach the
        // extraction loop. The guard sets it when this future is dropped.
        let aborted = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let _abort_on_drop = crate::common::AbortOnDrop(aborted.clone());
        let unpack_archive = download_archive.clone();
        tokio::task::spawn_blocking(move || {
            unpack_repo_archive(&unpack_archive, &download_target, &aborted)
        })
        .await
        .map_err(|e| anyhow!("Failed to extract repository archive: {e}"))??;

        Ok(commit)
    };

    // Through the job poller, like the git clone paths: the download has no
    // wall-clock bound of its own, so this is what makes a cancelled or
    // timed-out run stop occupying the worker.
    let commit = run_future_with_polling_update_job_poller(
        job.id,
        job.timeout,
        conn,
        mem_peak,
        canceled_by,
        fetch,
        worker_name,
        &job.workspace_id,
        &mut Some(occupancy_metrics),
        Box::pin(futures::stream::once(async { 0 })),
    )
    .await;

    let _ = tokio::fs::remove_file(&archive_path).await;
    let commit = commit?;

    append_logs(
        &job.id,
        &job.workspace_id,
        format!("Fetched {} at {}\n", resource_path, commit),
        conn,
    )
    .await;

    Ok(())
}

/// Unpack a GitHub archive, whose entries all sit under one
/// `{owner}-{repo}-{sha}` directory that gets dropped.
///
/// Entry paths must be plain relative ones, and no entry may be written at or
/// underneath a symlink the archive created. Symlink *targets* are preserved
/// verbatim, as a git checkout preserves them, so `docs/x -> ../README.md`
/// survives; what would let one escape is a later entry descending through it,
/// and that is what the refusal covers. Hard links are refused outright, since
/// they resolve at unpack time and no git tree contains one.
///
/// `aborted` is polled per entry: a `spawn_blocking` task keeps running after
/// its join handle is dropped, so cancelling the job has to reach the loop
/// itself.
fn unpack_repo_archive(
    archive_path: &PathBuf,
    target: &PathBuf,
    aborted: &std::sync::atomic::AtomicBool,
) -> error::Result<()> {
    use std::collections::HashSet;
    use std::path::Component;

    let file = std::fs::File::open(archive_path)?;
    let mut archive = tar::Archive::new(flate2::read::GzDecoder::new(file));
    let mut links: HashSet<PathBuf> = HashSet::new();

    for entry in archive.entries()? {
        if aborted.load(std::sync::atomic::Ordering::Relaxed) {
            return Err(error::Error::ExecutionErr(
                "Repository extraction cancelled".to_string(),
            ));
        }

        let mut entry = entry?;
        let path = entry.path()?.into_owned();

        let mut components = path.components();
        components.next();
        let relative: PathBuf = components.collect();
        if relative.as_os_str().is_empty() {
            continue;
        }
        if relative
            .components()
            .any(|c| !matches!(c, Component::Normal(_)))
        {
            return Err(error::Error::BadRequest(format!(
                "Repository archive contains an unsafe path: {}",
                path.display()
            )));
        }
        // `ancestors` yields the path itself first, so this also refuses an
        // entry that would overwrite a link and be followed through it.
        if relative.ancestors().any(|a| links.contains(a)) {
            return Err(error::Error::BadRequest(format!(
                "Repository archive writes through a link: {}",
                path.display()
            )));
        }
        match entry.header().entry_type() {
            // Unpacking a hard link creates it immediately, against a target
            // resolved outside this loop's reach, so an escaping one needs no
            // second entry to be useful. A git tree has no way to express one,
            // so an archive carrying one did not come from a repository.
            tar::EntryType::Link => {
                return Err(error::Error::BadRequest(format!(
                    "Repository archive contains a hard link: {}",
                    path.display()
                )))
            }
            tar::EntryType::Symlink => {
                links.insert(relative.clone());
            }
            _ => {}
        }

        // A tar is not required to carry an entry for each directory, so the
        // parent may not exist yet when its file arrives.
        let dest = target.join(relative);
        if let Some(parent) = dest.parent() {
            std::fs::create_dir_all(parent)?;
        }
        entry.unpack(dest)?;
    }

    Ok(())
}

async fn clone_repo_without_history(
    repo: &GitRepo,
    full_commit: &str,
    job_dir: &str,
    job_id: &Uuid,
    worker_name: &str,
    conn: &Connection,
    mem_peak: &mut i32,
    canceled_by: &mut Option<CanceledBy>,
    w_id: &str,
    occupancy_metrics: &mut OccupancyMetrics,
    git_ssh_cmd: &str,
) -> error::Result<()> {
    validate_git_repo(repo)?;
    let target_path = is_allowed_file_location(job_dir, &repo.target_path)?;

    create_empty_dir(&target_path)?;
    let cwd = NeutralGitCwd::new()?;

    let mut init_cmd = ansible_git_command(&cwd, git_ssh_cmd);
    init_cmd
        .arg("-C")
        .arg(&target_path)
        .args(["init", "--quiet"])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if let Some(branch) = &repo.branch {
        init_cmd.args(["--initial-branch", branch]);
    }

    let init_cmd_child = start_child_process(init_cmd, GIT_PATH.as_str(), false).await?;
    handle_child(
        job_id,
        conn,
        mem_peak,
        canceled_by,
        init_cmd_child,
        false,
        worker_name,
        w_id,
        "git init",
        None,
        false,
        &mut Some(occupancy_metrics),
        None,
        None,
    )
    .await?;

    let mut add_remote_cmd = ansible_git_command(&cwd, git_ssh_cmd);
    add_remote_cmd
        .arg("-C")
        .arg(&target_path)
        .args(vec!["remote", "add", "origin", &repo.url])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    let add_remote_cmd_child =
        start_child_process(add_remote_cmd, GIT_PATH.as_str(), false).await?;
    handle_child(
        job_id,
        conn,
        mem_peak,
        canceled_by,
        add_remote_cmd_child,
        false,
        worker_name,
        w_id,
        "git add remote",
        None,
        false,
        &mut Some(occupancy_metrics),
        None,
        None,
    )
    .await?;

    let mut fetch_cmd = ansible_git_command(&cwd, git_ssh_cmd);
    fetch_cmd
        .arg("-C")
        .arg(&target_path)
        .args(vec!["fetch", "--depth=1", "--quiet", "origin", full_commit])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    let fetch_cmd_child = start_child_process(fetch_cmd, GIT_PATH.as_str(), false).await?;
    handle_child(
        job_id,
        conn,
        mem_peak,
        canceled_by,
        fetch_cmd_child,
        false,
        worker_name,
        w_id,
        "git fetch",
        None,
        false,
        &mut Some(occupancy_metrics),
        None,
        None,
    )
    .await?;

    let mut checkout_cmd = ansible_git_command(&cwd, git_ssh_cmd);
    checkout_cmd
        .arg("-C")
        .arg(&target_path)
        .args(["checkout", "--quiet", "FETCH_HEAD"])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    let checkout_cmd_child = start_child_process(checkout_cmd, GIT_PATH.as_str(), false).await?;
    handle_child(
        job_id,
        conn,
        mem_peak,
        canceled_by,
        checkout_cmd_child,
        false,
        worker_name,
        w_id,
        "git checkout",
        None,
        false,
        &mut Some(occupancy_metrics),
        None,
        None,
    )
    .await?;

    Ok(())
}

/// The Python `ansible-playbook` runs on. The script's Python dependencies are put on its
/// `PYTHONPATH`, so they must be resolved and installed for this version: a wheel with a
/// compiled extension built for any other one fails on import. `None` when it cannot be read,
/// e.g. on a worker without ansible.
pub async fn ansible_python_version() -> Option<PyV> {
    static VERSION: tokio::sync::OnceCell<Option<PyV>> = tokio::sync::OnceCell::const_new();
    VERSION
        .get_or_init(|| async {
            let version = read_ansible_python_version(ANSIBLE_PLAYBOOK_PATH.as_str()).await;
            match &version {
                Ok(v) => tracing::info!("ansible-playbook runs on python {}", **v),
                Err(e) => tracing::warn!(
                    "Could not determine the python version of {}, ansible python dependencies \
                     use the default python version: {e}",
                    *ANSIBLE_PLAYBOOK_PATH
                ),
            }
            version.ok()
        })
        .await
        .clone()
}

async fn read_ansible_python_version(playbook_path: &str) -> anyhow::Result<PyV> {
    let script = tokio::fs::read(playbook_path).await?;
    let interpreter = parse_shebang_interpreter(&script)
        .ok_or_else(|| anyhow!("{playbook_path} has no python shebang"))?;
    let mut cmd = Command::new(&interpreter[0]);
    cmd.args(&interpreter[1..])
        .args(["-c", "import sys; print('%d.%d' % sys.version_info[:2])"]);
    let output = windmill_common::child_process::output_with_timeout(
        cmd,
        std::time::Duration::from_secs(20),
    )
    .await?
    .ok_or_else(|| anyhow!("{} timed out", interpreter.join(" ")))?;
    if !output.status.success() {
        return Err(anyhow!(
            "{} exited with {}: {}",
            interpreter.join(" "),
            output.status,
            String::from_utf8_lossy(&output.stderr)
        ));
    }
    let version = String::from_utf8_lossy(&output.stdout).trim().to_string();
    Ok(PyV(version.parse::<pep440_rs::Version>().map_err(|e| {
        anyhow!("unexpected python version {version:?}: {e}")
    })?))
}

/// The python command a pip/uv entry-point script runs on, from its `#!` line with `env` (and
/// its flags) resolved away. A venv path too long for a shebang gets a `#!/bin/sh` trampoline
/// that names the interpreter on the next line instead.
fn parse_shebang_interpreter(script: &[u8]) -> Option<Vec<String>> {
    let mut lines = script.split(|b| *b == b'\n').map(std::str::from_utf8);
    let line = lines.next()?.ok()?.strip_prefix("#!")?.trim();
    if line == "/bin/sh" {
        let path = lines
            .next()?
            .ok()?
            .strip_prefix("'''exec' '")?
            .split('\'')
            .next()?;
        return Some(vec![path.to_string()]);
    }
    let mut parts = line.split_whitespace().map(str::to_string).collect_vec();
    if parts
        .first()
        .is_some_and(|p| p.rsplit('/').next() == Some("env"))
    {
        parts.remove(0);
        while parts.first().is_some_and(|p| p.starts_with('-')) {
            parts.remove(0);
        }
    }
    parts
        .first()
        .is_some_and(|p| {
            p.rsplit('/')
                .next()
                .is_some_and(|n| n.starts_with("python"))
        })
        .then_some(parts)
}

async fn handle_ansible_python_deps(
    job_dir: &str,
    requirements_o: Option<&String>,
    ansible_reqs: Option<&AnsibleRequirements>,
    w_id: &str,
    job_id: &Uuid,
    conn: &Connection,
    worker_name: &str,
    worker_dir: &str,
    mem_peak: &mut i32,
    canceled_by: &mut Option<CanceledBy>,
    occupancy_metrics: &mut OccupancyMetrics,
) -> error::Result<Vec<String>> {
    create_dependencies_dir(job_dir).await;
    let ansible_py = ansible_python_version().await;

    let mut additional_python_paths: Vec<String> = WORKER_CONFIG
        .load()
        .additional_python_paths
        .clone()
        .unwrap_or_else(|| vec![]);

    let mut requirements;
    let requirements = match requirements_o {
        Some(r) => {
            let locked =
                try_parse_locked_python_version_from_requirements(&r.lines().collect_vec())
                    .map(PyV::from)
                    .unwrap_or_default();
            if let Some(ansible_py) = ansible_py.as_ref() {
                // A script without python dependencies still has a lock: the `# py:` line.
                let pins_something = r.lines().any(|l| {
                    let l = l.trim();
                    !l.is_empty() && !l.starts_with('#') && !l.starts_with("--")
                });
                if pins_something && locked.release().get(..2) != ansible_py.release().get(..2) {
                    append_logs(
                        job_id,
                        w_id,
                        format!(
                            "WARN: the python dependencies are locked for python {}, but \
                             ansible-playbook runs on python {}, so their locked versions are \
                             installed for it. Redeploy the script to lock them for it.\n",
                            *locked, **ansible_py
                        ),
                        conn,
                    )
                    .await;
                }
            }
            r
        }
        None => {
            requirements = ansible_reqs
                .map(|x| x.python_reqs.join("\n"))
                .unwrap_or("".to_string());
            if !requirements.is_empty() {
                requirements = uv_pip_compile(
                    job_id,
                    &requirements,
                    mem_peak,
                    canceled_by,
                    job_dir,
                    conn,
                    worker_name,
                    w_id,
                    &mut Some(occupancy_metrics),
                    ansible_py.clone().unwrap_or(PyVAlias::Py311.into()),
                    false,
                )
                .await
                .map_err(|e| {
                    error::Error::ExecutionErr(format!("pip compile failed: {}", e.to_string()))
                })?;
            }
            &requirements
        }
    };

    if requirements.len() > 0 {
        let mut venv_path = handle_python_reqs(
            split_python_requirements(requirements),
            job_id,
            w_id,
            mem_peak,
            canceled_by,
            conn,
            worker_name,
            job_dir,
            worker_dir,
            &mut Some(occupancy_metrics),
            ansible_py.unwrap_or_default(),
            None,
        )
        .await?;
        additional_python_paths.append(&mut venv_path);
    }
    Ok(additional_python_paths)
}

pub async fn install_galaxy_collections(
    collections_yml: &str,
    job_dir: &str,
    job_id: &Uuid,
    worker_name: &str,
    w_id: &str,
    mem_peak: &mut i32,
    canceled_by: &mut Option<CanceledBy>,
    conn: &Connection,
    occupancy_metrics: &mut OccupancyMetrics,
    git_ssh_cmd: &str,
) -> anyhow::Result<()> {
    append_logs(
        job_id,
        w_id,
        "\n\n--- ANSIBLE GALAXY INSTALL ---\n".to_string(),
        conn,
    )
    .await;

    run_galaxy_install(
        collections_yml,
        job_dir,
        job_id,
        worker_name,
        w_id,
        mem_peak,
        canceled_by,
        conn,
        occupancy_metrics,
        git_ssh_cmd,
    )
    .await
}

/// Where galaxy installs roles, and the directory holding the `ansible_collections` it
/// installs collections into. Both are passed absolute, as galaxy may not run in the job dir.
fn galaxy_install_dirs(job_dir: &str) -> (String, String) {
    (
        format!("{job_dir}/roles"),
        format!("{job_dir}/ansible_collections"),
    )
}

/// Creates `path` as a directory, or accepts one that is already a directory itself (not a link).
fn ensure_plain_dir(path: &str) -> error::Result<()> {
    match std::fs::symlink_metadata(path) {
        Ok(m) if m.is_dir() => Ok(()),
        Ok(_) => Err(error::Error::BadRequest(format!(
            "`{}` must be a directory",
            std::path::Path::new(path)
                .file_name()
                .map(|n| n.to_string_lossy())
                .unwrap_or_default()
        ))),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(std::fs::create_dir(path)?),
        Err(e) => Err(e.into()),
    }
}

/// Refuses an install dir holding a link that resolves outside that dir. Collections link
/// between their own files, which is kept. The dir is walked without following links, and a
/// link whose target is missing is resolved lexically from where it sits.
fn check_install_dir_links(dir: &str) -> error::Result<()> {
    use std::path::{Component, Path};
    let name = Path::new(dir)
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    match std::fs::symlink_metadata(dir) {
        Ok(m) if m.is_dir() => {}
        Ok(_) => {
            return Err(error::Error::ExecutionErr(format!(
                "`{name}` must be a directory"
            )))
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e.into()),
    }
    let root = std::fs::canonicalize(dir)?;
    let mut dirs = vec![root.clone()];
    while let Some(current) = dirs.pop() {
        for entry in std::fs::read_dir(&current)? {
            let path = entry?.path();
            let file_type = std::fs::symlink_metadata(&path)?.file_type();
            if file_type.is_dir() {
                dirs.push(path);
            } else if file_type.is_symlink() {
                let target = match std::fs::canonicalize(&path) {
                    Ok(target) => target,
                    Err(_) => {
                        let mut target = PathBuf::new();
                        for c in current.join(std::fs::read_link(&path)?).components() {
                            match c {
                                Component::ParentDir => {
                                    target.pop();
                                }
                                Component::CurDir => {}
                                c => target.push(c),
                            }
                        }
                        target
                    }
                };
                if !target.starts_with(&root) {
                    let shown = path.strip_prefix(&root).unwrap_or(&path).to_string_lossy();
                    return Err(error::Error::ExecutionErr(format!(
                        "`{name}/{shown}` links outside `{name}`; an installed role or collection may only link to its own files"
                    )));
                }
            }
        }
    }
    Ok(())
}

/// The ssh identities `get_git_ssh_cmd` wrote, which `GIT_SSH_COMMAND` names.
async fn git_ssh_identity_files(job_dir: &str) -> Vec<String> {
    let mut files = vec![];
    let Ok(mut entries) = tokio::fs::read_dir(job_dir).await else {
        return files;
    };
    while let Ok(Some(entry)) = entries.next_entry().await {
        let is_identity = entry
            .file_name()
            .to_str()
            .is_some_and(|n| n.starts_with(".ssh_id_priv_"));
        if is_identity && entry.file_type().await.is_ok_and(|t| t.is_file()) {
            files.push(entry.path().to_string_lossy().into_owned());
        }
    }
    files
}

/// The `[galaxy]` and `[galaxy_server.<name>]` sections of an `ansible.cfg`: which Galaxy
/// servers to use and their tokens, and none of the paths `[defaults]` sets. Any line opening
/// with `[` ends a kept section, as configparser reads `[defaults] ; c` or `[DEFAULT]x` as
/// headers too; a kept header is written back bare, so it cannot continue the line before it.
fn galaxy_server_sections(cfg: &str) -> String {
    let mut keep = false;
    let mut out = String::new();
    for line in cfg.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with('[') {
            keep = false;
            if line.starts_with('[') {
                if let Some((section, rest)) = trimmed[1..].split_once(']') {
                    let rest = rest.trim_start();
                    let section = section.trim();
                    if (rest.is_empty() || rest.starts_with([';', '#']))
                        && (section == "galaxy"
                            || section
                                .strip_prefix("galaxy_server.")
                                .is_some_and(|name| !name.is_empty() && !name.contains('[')))
                    {
                        keep = true;
                        out.push_str(&format!("[{section}]\n"));
                    }
                }
            }
            continue;
        }
        if keep {
            out.push_str(line);
            out.push('\n');
        }
    }
    out
}

/// `ansible-galaxy <args>` with the worker's settings only: a config the worker writes in a
/// staging dir of its own (ansible requires the file to exist and end in `.cfg`, so
/// `/dev/null` does not do) and, when given, the requirements as `-r`. With sandboxing on it
/// runs in nsjail, which sees the staging dir and the two install dirs and none of the rest of
/// the job dir. Keep the staging dir until the command exits.
async fn galaxy_command(
    job_dir: &str,
    args: &[&str],
    requirements: Option<&str>,
    git_ssh_cmd: Option<&str>,
    nsjail_timeout: &str,
) -> error::Result<(Command, JobStagingDir)> {
    let staging = JobStagingDir::new(job_dir, "galaxy").await?;
    let (roles_dir, collections_dir) = galaxy_install_dirs(job_dir);
    ensure_plain_dir(&roles_dir)?;
    ensure_plain_dir(&collections_dir)?;
    let job_cfg = format!("{job_dir}/ansible.cfg");
    let job_galaxy_servers = if is_sandboxing_enabled() {
        crate::common::read_regular_file(&job_cfg)
            .await
            .map(|cfg| galaxy_server_sections(&cfg))
            .unwrap_or_default()
    } else {
        String::new()
    };
    write_file(
        &staging.path,
        "ansible.cfg",
        &format!(
            "[defaults]\ncollections_path = {job_dir}\nroles_path = {roles_dir}\n\
             home = {0}/home\nlocal_tmp = {0}/home/tmp\n{job_galaxy_servers}",
            staging.path
        ),
    )?;
    let mut args: Vec<String> = args.iter().map(|a| a.to_string()).collect();
    if let Some(requirements) = requirements {
        write_file(&staging.path, "requirements.yml", requirements)?;
        args.extend(["-r".to_string(), staging.entry("requirements.yml")]);
    }

    let mut cmd = if is_sandboxing_enabled() {
        let identities = git_ssh_identity_files(job_dir)
            .await
            .iter()
            .map(|p| {
                let p = proto_str(p);
                format!("mount {{\n    src: {p}\n    dst: {p}\n    is_bind: true\n    mandatory: false\n}}\n")
            })
            .join("");
        write_file(
            &staging.path,
            "galaxy.config.proto",
            &NSJAIL_CONFIG_GALAXY_ANSIBLE_CONTENT
                .replace("{TIMEOUT}", nsjail_timeout)
                .replace("{CLONE_NEWUSER}", &(!*DISABLE_NUSER).to_string())
                .replace("{PY_INSTALL_DIR}", &*PY_INSTALL_DIR)
                .replace("{TRACING_PROXY_CA_CERT_PATH}", &*TRACING_PROXY_CA_CERT_PATH)
                .replace("#{DEV}", DEV_CONF_NSJAIL)
                .replace(
                    "{TMP_MOUNT_BLOCK}",
                    &resolve_nsjail_tmp_mount_block(job_dir).await,
                )
                .replace("{EXTRA_MOUNTS}", &identities)
                .replace("{STAGING_DIR}", &proto_str(&staging.path))
                .replace("{ROLES_DIR}", &proto_str(&roles_dir))
                .replace("{COLLECTIONS_DIR}", &proto_str(&collections_dir)),
        )?;
        let mut cmd = Command::new(NSJAIL_PATH.as_str());
        cmd.current_dir(&staging.path)
            .args(["--config", &staging.entry("galaxy.config.proto"), "--"])
            .arg(ANSIBLE_GALAXY_PATH.as_str());
        cmd
    } else {
        let mut cmd = Command::new(ANSIBLE_GALAXY_PATH.as_str());
        cmd.current_dir(job_dir);
        cmd
    };
    // Without the sandbox, an `ansible.cfg` the job placed in its dir (its Galaxy servers and
    // tokens, through `files:`) is the one galaxy reads, as ansible does in its working dir.
    // In nsjail, only its Galaxy server sections are carried into the worker's config above.
    let config = if !sandbox_checks_apply() && std::path::Path::new(&job_cfg).is_file() {
        job_cfg
    } else {
        staging.entry("ansible.cfg")
    };
    cmd.args(args)
        .env_clear()
        .env(PYTHONUNBUFFERED_ENV, "1")
        .envs(PROXY_ENVS.clone())
        .env("PATH", PATH_ENV.as_str())
        .env("TZ", TZ_ENV.as_str())
        .env("ANSIBLE_CONFIG", config)
        .env("GIT_ALLOW_PROTOCOL", GIT_ALLOW_PROTOCOL);
    if let Some(git_ssh_cmd) = git_ssh_cmd {
        cmd.env("GIT_SSH_COMMAND", git_ssh_cmd);
    }
    Ok((cmd, staging))
}

/// Validate `requirements` then run `ansible-galaxy role install` and
/// `ansible-galaxy collection install` on them.
async fn run_galaxy_install(
    requirements: &str,
    job_dir: &str,
    job_id: &Uuid,
    worker_name: &str,
    w_id: &str,
    mem_peak: &mut i32,
    canceled_by: &mut Option<CanceledBy>,
    conn: &Connection,
    occupancy_metrics: &mut OccupancyMetrics,
    git_ssh_cmd: &str,
) -> anyhow::Result<()> {
    let checked = sandbox_checks_apply();
    if checked {
        validate_galaxy_requirements(requirements)?;
    }
    let (roles_dir, collections_dir) = galaxy_install_dirs(job_dir);
    let nsjail_timeout = resolve_nsjail_timeout(conn, w_id, *job_id, None).await;
    for (kind, install_path) in [("role", roles_dir.as_str()), ("collection", job_dir)] {
        let (mut cmd, _staging) = galaxy_command(
            job_dir,
            &[kind, "install", "-p", install_path],
            Some(requirements),
            Some(git_ssh_cmd),
            &nsjail_timeout,
        )
        .await?;
        cmd.stdout(Stdio::piped()).stderr(Stdio::piped());
        let program = if is_sandboxing_enabled() {
            NSJAIL_PATH.as_str()
        } else {
            ANSIBLE_GALAXY_PATH.as_str()
        };
        let child = start_child_process(cmd, program, false).await?;
        handle_child(
            job_id,
            conn,
            mem_peak,
            canceled_by,
            child,
            is_sandboxing_enabled(),
            worker_name,
            w_id,
            &format!("ansible-galaxy {kind} install"),
            None,
            false,
            &mut Some(occupancy_metrics),
            None,
            None,
        )
        .await?;
    }
    if checked {
        tokio::task::spawn_blocking(move || {
            check_install_dir_links(&roles_dir)?;
            check_install_dir_links(&collections_dir)
        })
        .await??;
    }
    Ok(())
}

/// Whether galaxy requirements, install dir links and file targets are held to what the
/// sandboxed install and run steps need. A worker without sandboxing runs galaxy and the
/// playbook with its own rights over the job dir, where local sources, `include`, other scm
/// and files under `roles/` are the user's to use.
fn sandbox_checks_apply() -> bool {
    is_sandboxing_enabled() || *windmill_common::worker::CLOUD_HOSTED
}

fn galaxy_requirement_error(msg: String) -> error::Error {
    error::Error::BadRequest(format!("Invalid galaxy requirement: {msg}"))
}

fn check_not_option(value: &str, field: &str) -> error::Result<()> {
    if value.trim_start().starts_with('-') {
        return Err(galaxy_requirement_error(format!(
            "`{field}` must not start with '-'"
        )));
    }
    Ok(())
}

/// A role or collection name as galaxy knows it: letters, digits, `_`, `-` and `.`, not
/// starting with `-` or `.`. Galaxy also uses a role's name as its directory.
fn check_galaxy_name(value: &str, field: &str) -> error::Result<()> {
    let ok = !value.is_empty()
        && !value.starts_with(['-', '.'])
        && value
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'));
    if !ok {
        return Err(galaxy_requirement_error(format!(
            "`{field}` `{value}` must be a plain name (letters, digits, `_`, `-`, `.`)"
        )));
    }
    Ok(())
}

fn check_http_url(value: &str, field: &str) -> error::Result<()> {
    let scheme = value.split_once("://").map(|(s, _)| s.to_ascii_lowercase());
    if !matches!(scheme.as_deref(), Some("https" | "http")) {
        return Err(galaxy_requirement_error(format!(
            "`{field}` must be an http(s) URL"
        )));
    }
    Ok(())
}

/// A role `src`: a Galaxy role name, an http(s) archive URL, or a git repository through the
/// same checks as `git_repos`. Local files are not sources.
fn check_role_src(src: &str, scm: Option<&str>) -> error::Result<()> {
    check_not_option(src, "src")?;
    // galaxy reads `<scm>+<url>` as the scm and the URL.
    let (scm, url) = match src.split_once('+') {
        Some((prefix, url))
            if !prefix.is_empty() && prefix.chars().all(|c| c.is_ascii_alphanumeric()) =>
        {
            (Some(prefix), url)
        }
        _ => (scm, src),
    };
    match scm {
        Some("git") => Ok(validate_ansible_git_url(url)?),
        Some(other) => Err(galaxy_requirement_error(format!(
            "scm `{other}` is not supported, use `git`"
        ))),
        None if url.contains("://") => check_http_url(url, "src"),
        None => check_galaxy_name(url, "src").map_err(|_| {
            galaxy_requirement_error(format!(
                "`src` `{url}` must be a Galaxy role name, an http(s) URL, or a git \
                 repository with `scm: git`"
            ))
        }),
    }
}

fn yaml_str<'a>(entry: &'a yaml_rust::yaml::Hash, key: &str) -> error::Result<Option<&'a str>> {
    match entry.get(&Yaml::String(key.to_string())) {
        None | Some(Yaml::Null) => Ok(None),
        Some(Yaml::String(s)) => Ok(Some(s.as_str())),
        Some(Yaml::Integer(_) | Yaml::Real(_)) if key == "version" => Ok(None),
        Some(_) => Err(galaxy_requirement_error(format!(
            "`{key}` must be a string"
        ))),
    }
}

/// A role `src` in galaxy's `src[,version[,name]]` form, which it reads both as a plain entry
/// and as the `src` of a map.
fn check_role_spec(spec: &str, scm: Option<&str>) -> error::Result<()> {
    let mut parts = spec.split(',').map(str::trim);
    check_role_src(parts.next().unwrap_or_default(), scm)?;
    if let Some(version) = parts.next() {
        check_not_option(version, "version")?;
    }
    if let Some(name) = parts.next() {
        check_galaxy_name(name, "name")?;
    }
    Ok(())
}

fn check_galaxy_role(entry: &Yaml) -> error::Result<()> {
    match entry {
        Yaml::String(spec) => check_role_spec(spec, None),
        Yaml::Hash(h) => {
            if h.contains_key(&Yaml::String("include".to_string())) {
                return Err(galaxy_requirement_error(
                    "`include` is not supported, list the roles directly".to_string(),
                ));
            }
            let scm = yaml_str(h, "scm")?;
            if let Some(src) = yaml_str(h, "src")? {
                check_role_spec(src, scm)?;
            } else if let Some(scm) = scm.filter(|s| *s != "git") {
                return Err(galaxy_requirement_error(format!(
                    "scm `{scm}` is not supported, use `git`"
                )));
            }
            if let Some(name) = yaml_str(h, "name")? {
                check_galaxy_name(name, "name")?;
            }
            if let Some(version) = yaml_str(h, "version")? {
                check_not_option(version, "version")?;
            }
            Ok(())
        }
        _ => Err(galaxy_requirement_error(
            "a role must be a string or a map".to_string(),
        )),
    }
}

/// A collection `name` of the given `type` (inferred from the name when absent, as galaxy
/// does): a Galaxy collection name, an http(s) archive URL, or a git repository. Local paths
/// (`file`, `dir`, `subdirs`) are not sources.
fn check_collection_name(name: &str, typ: Option<&str>) -> error::Result<()> {
    check_not_option(name, "name")?;
    let git_url = name.strip_prefix("git+");
    match typ {
        Some("git") => validate_git_url_with_version(git_url.unwrap_or(name)),
        Some("url") => check_http_url(name, "name"),
        Some("galaxy") => check_galaxy_name(name, "name"),
        Some(other) => Err(galaxy_requirement_error(format!(
            "collection type `{other}` is not supported, use `galaxy`, `git` or `url`"
        ))),
        None => match git_url {
            Some(url) => validate_git_url_with_version(url),
            None if name.contains("://") => check_http_url(name, "name"),
            None => check_galaxy_name(name.split(':').next().unwrap_or_default(), "name"),
        },
    }
}

/// A collection git source, `<url>[,<version>]`.
fn validate_git_url_with_version(spec: &str) -> error::Result<()> {
    let (url, version) = match spec.rsplit_once(',') {
        Some((url, version)) => (url, Some(version)),
        None => (spec, None),
    };
    validate_ansible_git_url(url)?;
    if let Some(version) = version {
        check_not_option(version, "version")?;
    }
    Ok(())
}

fn check_galaxy_collection(entry: &Yaml) -> error::Result<()> {
    match entry {
        Yaml::String(name) => check_collection_name(name, None),
        Yaml::Hash(h) => {
            let name = yaml_str(h, "name")?.ok_or_else(|| {
                galaxy_requirement_error("a collection needs a `name`".to_string())
            })?;
            check_collection_name(name, yaml_str(h, "type")?)?;
            if let Some(version) = yaml_str(h, "version")? {
                check_not_option(version, "version")?;
            }
            if let Some(source) = yaml_str(h, "source")? {
                if source.contains("://") {
                    check_http_url(source, "source")?;
                } else {
                    check_galaxy_name(source, "source")?;
                }
            }
            match h.get(&Yaml::String("signatures".to_string())) {
                None | Some(Yaml::Null) => {}
                Some(Yaml::Array(sigs)) => {
                    for sig in sigs {
                        check_http_url(sig.as_str().unwrap_or_default(), "signatures")?;
                    }
                }
                Some(_) => {
                    return Err(galaxy_requirement_error(
                        "`signatures` must be a list of URLs".to_string(),
                    ))
                }
            }
            Ok(())
        }
        _ => Err(galaxy_requirement_error(
            "a collection must be a string or a map".to_string(),
        )),
    }
}

/// Requirements are installed from the network only: roles and collections come from a
/// Galaxy server, an http(s) archive or a git repository, and are named so that galaxy
/// installs them inside the install dirs.
fn validate_galaxy_requirements(requirements: &str) -> error::Result<()> {
    let docs = windmill_parse_helper::yaml_documents_blocking(
        &windmill_parse_helper::ParseCtx::NONE,
        requirements,
    )
    .map_err(|e| galaxy_requirement_error(format!("not valid YAML: {e}")))?;
    let each = |v: &Yaml, check: fn(&Yaml) -> error::Result<()>| match v {
        Yaml::Null => Ok(()),
        Yaml::Array(entries) => entries.iter().try_for_each(check),
        _ => Err(galaxy_requirement_error(
            "`roles` and `collections` must be lists".to_string(),
        )),
    };
    for doc in &docs {
        match doc {
            Yaml::Null => {}
            Yaml::Array(_) => each(doc, check_galaxy_role)?,
            Yaml::Hash(h) => {
                for (key, value) in h {
                    match key.as_str() {
                        Some("roles") => each(value, check_galaxy_role)?,
                        Some("collections") => each(value, check_galaxy_collection)?,
                        _ => {}
                    }
                }
            }
            _ => {
                return Err(galaxy_requirement_error(
                    "expected a map with `roles` and `collections`".to_string(),
                ))
            }
        }
    }
    Ok(())
}

/// Look for `requirements.yml`, `collections/requirements.yml`, and `roles/requirements.yml`
/// inside a cloned repo (relative to `job_dir`) and run ansible-galaxy install on each one found.
async fn install_requirements_from_cloned_repo(
    repo_target: &str,
    job_dir: &str,
    job_id: &Uuid,
    worker_name: &str,
    w_id: &str,
    mem_peak: &mut i32,
    canceled_by: &mut Option<CanceledBy>,
    conn: &Connection,
    occupancy_metrics: &mut OccupancyMetrics,
    git_ssh_cmd: &str,
) -> anyhow::Result<()> {
    let candidates = [
        "requirements.yml",
        "requirements.yaml",
        "collections/requirements.yml",
        "collections/requirements.yaml",
        "roles/requirements.yml",
        "roles/requirements.yaml",
    ];
    let mut found: Vec<(String, String)> = vec![];
    for candidate in candidates {
        let rel = format!("{}/{}", repo_target, candidate);
        // Read as files of the repo itself: a link would make the worker read whatever it
        // points to.
        let abs = is_allowed_file_location(job_dir, &rel)?;
        if tokio::fs::symlink_metadata(&abs)
            .await
            .is_ok_and(|m| m.is_file())
        {
            found.push((rel, tokio::fs::read_to_string(&abs).await?));
        }
    }

    if found.is_empty() {
        append_logs(
            job_id,
            w_id,
            format!(
                "\nNo requirements.yml found in `{}`, skipping repo dependency install.\n",
                repo_target
            ),
            conn,
        )
        .await;
        return Ok(());
    }

    append_logs(
        job_id,
        w_id,
        format!(
            "\n\n--- INSTALLING REPO REQUIREMENTS ({}) ---\n",
            found.iter().map(|(rel, _)| rel.as_str()).join(", ")
        ),
        conn,
    )
    .await;

    for (_, requirements) in &found {
        run_galaxy_install(
            requirements,
            job_dir,
            job_id,
            worker_name,
            w_id,
            mem_peak,
            canceled_by,
            conn,
            occupancy_metrics,
            git_ssh_cmd,
        )
        .await?;
    }

    Ok(())
}

#[derive(Serialize, Deserialize)]
pub struct AnsibleDependencyLocks {
    pub python_lockfile: String,
    pub git_repos: HashMap<String, String>, // URL to full commit hash
    pub collections_and_roles: String,
    pub collections_and_roles_logs: String,
    // pub collection_versions: HashMap<String, String>, //
    // pub role_versions: HashMap<String, String>,
}

pub async fn get_collection_locks(
    job_dir: &str,
) -> anyhow::Result<(HashMap<String, String>, String)> {
    let (mut ansible_cmd, _galaxy_cfg) = galaxy_command(
        job_dir,
        &["collection", "list", "--format", "json", "-p", job_dir],
        None,
        None,
        GALAXY_LIST_NSJAIL_TIMEOUT,
    )
    .await?;

    let output = capped_command_output(&mut ansible_cmd).await?;

    let mut ret = HashMap::new();
    let mut logs = String::new();

    if !output.status.success() {
        let stderr = String::from_utf8(output.stderr)?;
        return Err(anyhow!(
            "Error getting ansible collection versions: {stderr}"
        ));
    }

    let stdout = String::from_utf8(output.stdout)?;

    let val: serde_json::Value = serde_json::from_str(&stdout)?;

    let Some(own_collections) = val.get(format!("{}/ansible_collections", job_dir)) else {
        return Ok((ret, logs));
    };

    let collections = own_collections.as_object().ok_or(anyhow!(
        "Expected an object (map) for the `ansible-galaxy collection list` command output and got {}",
        own_collections
    ))?;

    for (c_name, c) in collections.iter() {
        if let Some(v) = c.get("version").and_then(|v| v.as_str()) {
            // TODO: Check if version is not something like `(undefined)`
            ret.insert(c_name.clone(), v.to_string());
        } else {
            logs.push_str(&format!("Failed to get version for collection `{}`. Expected an object with a string in the `version` field but received {}\n", c_name, c));
        }
    }

    Ok((ret, logs))
}

pub async fn get_role_locks(job_dir: &str) -> anyhow::Result<(HashMap<String, String>, String)> {
    let (roles_dir, _) = galaxy_install_dirs(job_dir);
    let (mut ansible_cmd, _galaxy_cfg) = galaxy_command(
        job_dir,
        &["role", "list", "-p", &roles_dir],
        None,
        None,
        GALAXY_LIST_NSJAIL_TIMEOUT,
    )
    .await?;

    let output = capped_command_output(&mut ansible_cmd).await?;
    let mut ret = HashMap::new();
    let mut logs = String::new();

    if !output.status.success() {
        let stderr = String::from_utf8(output.stderr)?;
        logs.push_str(&format!("Error getting ansible role versions: {stderr}"));
        return Ok((ret, logs));
    }

    let stdout = String::from_utf8(output.stdout)?;

    // One `# <dir>` header per roles dir, the job's own listed once per way it is configured.
    let own_header = format!("# {roles_dir}");
    let mut in_own_dir = false;
    for line in stdout.lines() {
        if line.starts_with('#') {
            in_own_dir = line == own_header;
            continue;
        }
        let Some(line) = line.strip_prefix("-").filter(|_| in_own_dir) else {
            continue;
        };
        let mut cols = line.split(",");

        if let Some(name) = cols.next().map(|n| n.trim()) {
            match cols.next().map(|v| v.trim()) {
                // `(unknown version)`: a git role installed without a `version`. Left unlocked,
                // it is installed from the repository's default branch again.
                Some(version) if !version.starts_with('(') => {
                    ret.insert(name.to_string(), version.to_string());
                }
                Some(_) => {}
                None => logs.push_str(&format!("Failed to get version for role `{}`.", name)),
            }
        }
    }

    Ok((ret, logs))
}

pub async fn get_git_repo_full_head_commit_hash(
    repo: &GitRepo,
    job_dir: &str,
    git_ssh_cmd: &str,
    nsjail_timeout: &str,
) -> anyhow::Result<String> {
    validate_git_repo(repo)?;
    let cwd = NeutralGitCwd::new()?;

    // `ls-remote` only queries the remote, so it needs no local or global configuration: run it
    // from the empty working directory with the global configuration pinned away. The system
    // configuration is the operator's (a CA bundle, a proxy, an `insteadOf`) and must reach it
    // as it reaches the clone, or a remote the clone reaches fails here.
    let (mut git_cmd, _staging, _program) =
        lock_phase_git_command(&cwd, job_dir, git_ssh_cmd, None, true, nsjail_timeout).await?;
    git_cmd.args(["ls-remote", &repo.url, "HEAD"]);

    let output = capped_command_output(git_cmd.stderr(Stdio::piped())).await?;

    if !output.status.success() {
        let stderr = String::from_utf8(output.stderr)?;
        return Err(anyhow!("Error getting git repo commit hash: {stderr}"));
    }

    let stdout = String::from_utf8(output.stdout)?;

    let lines: Vec<&str> = stdout.lines().collect();

    if lines.len() != 1 {
        return Err(anyhow!("Unexpected output format for git ls-remote",));
    }

    Ok(lines
        .first()
        .ok_or(anyhow!(
            "The HEAD commit hash was not found for repo `{}`",
            sanitize_git_url(&repo.url)
        ))?
        .split_whitespace()
        .next()
        .map(|s| s.to_string())
        .ok_or(anyhow!("Unexpected output format for git ls-remote"))?)
}

pub async fn get_git_repos_lock(
    repos: &Vec<GitRepo>,
    job_dir: &str,
    job_id: &Uuid,
    worker_name: &str,
    conn: &Connection,
    mem_peak: &mut i32,
    canceled_by: &mut Option<CanceledBy>,
    w_id: &str,
    occupancy_metrics: &mut OccupancyMetrics,
    git_ssh_cmd: &str,
) -> anyhow::Result<HashMap<String, String>> {
    let mut ret = HashMap::new();
    let nsjail_timeout = resolve_nsjail_timeout(conn, w_id, *job_id, None).await;

    for repo in repos {
        if repo.commit.is_some() {
            ret.insert(
                repo.url.to_string(),
                clone_repo(
                    repo,
                    job_dir,
                    job_id,
                    worker_name,
                    conn,
                    mem_peak,
                    canceled_by,
                    w_id,
                    occupancy_metrics,
                    git_ssh_cmd,
                )
                .await?,
            );
        } else {
            ret.insert(
                repo.url.to_string(),
                get_git_repo_full_head_commit_hash(repo, job_dir, git_ssh_cmd, &nsjail_timeout)
                    .await?,
            );
        }
    }

    Ok(ret)
}

pub fn create_ansible_cfg(
    reqs: Option<&AnsibleRequirements>,
    job_dir: &str,
    vault_password_file_exists: bool,
    job_id: &Uuid,
) -> error::Result<()> {
    let mut passwords_cfg = String::new();
    if vault_password_file_exists {
        passwords_cfg.push_str(&format!(
            "vault_password_file = {WINDMILL_ANSIBLE_PASSWORD_FILENAME}\n"
        ));
    }
    if let Some(vault_ids) = reqs.as_ref().map(|r| &r.vault_id) {
        if !vault_ids.is_empty() {
            // Defense in depth: entries are validated at parse time, but re-check here
            // since they are interpolated raw into ansible.cfg (config-directive injection).
            for vault_id in vault_ids {
                validate_vault_id(vault_id)?;
            }
            let password_files = vault_ids.join(",");

            passwords_cfg.push_str(&format!("vault_identity_list = {password_files}\n"));
        }
    }
    let persistent_cfg = persistent_control_path_dir(job_id)
        .map(|dir| format!("[persistent_connection]\ncontrol_path_dir = {dir}\n"))
        .unwrap_or_default();
    let ansible_cfg_content = format!(
        r#"
[defaults]
collections_path = ./
roles_path = ./roles
home={job_dir}/.ansible
local_tmp={job_dir}/.ansible/tmp
remote_tmp={job_dir}/.ansible/tmp
{passwords_cfg}
{persistent_cfg}"#
    );

    write_file(job_dir, "ansible.cfg", &ansible_cfg_content)?;

    Ok(())
}

/// The section a header line opens, if it is one. Mirrors configparser's `SECTCRE`
/// (`\[(?P<header>.+)\]`, matched not fullmatched, `.+` greedy): the name runs to the
/// *last* `]`, and anything after it — an inline comment, say — is ignored.
fn parse_ansible_cfg_section_header(trimmed: &str) -> Option<&str> {
    let rest = trimmed.strip_prefix('[')?;
    let end = rest.rfind(']')?;
    Some(rest[..end].trim())
}

/// Read a colon-separated path list (e.g. `roles_path`, `collections_path`) from
/// the `[defaults]` section of an ansible.cfg. Returns the raw entries as written,
/// unresolved. Deliberately minimal: no inline-comment or continuation handling,
/// which ansible's configparser also does not apply to these values. `key` and `=`
/// or `:` as the delimiter are both matched (Python configparser accepts either),
/// with the value itself split on `:` (`os.pathsep`).
fn parse_ansible_cfg_path_list(content: &str, key: &str) -> Option<Vec<String>> {
    let mut in_defaults = false;
    for line in content.lines() {
        let trimmed = line.trim();
        if let Some(section) = parse_ansible_cfg_section_header(trimmed) {
            in_defaults = section.eq_ignore_ascii_case("defaults");
            continue;
        }
        if !in_defaults || trimmed.starts_with('#') || trimmed.starts_with(';') {
            continue;
        }
        // configparser delimits key/value on the first `=` or `:`, whichever
        // comes first; the remaining `:` in the value are path separators.
        let sep = trimmed.find('=').into_iter().chain(trimmed.find(':')).min();
        if let Some(sep) = sep {
            let (k, rest) = trimmed.split_at(sep);
            let v = &rest[1..];
            if k.trim().eq_ignore_ascii_case(key) {
                let entries: Vec<String> = v
                    .split(':')
                    .map(|s| s.trim())
                    .filter(|s| !s.is_empty())
                    .map(|s| s.to_string())
                    .collect();
                return (!entries.is_empty()).then_some(entries);
            }
        }
    }
    None
}

/// Whether `section` declares `key` in an ansible.cfg. Same deliberately minimal
/// parsing as [`parse_ansible_cfg_path_list`], for a scalar key in a named section.
fn ansible_cfg_declares(content: &str, section: &str, key: &str) -> bool {
    let mut in_section = false;
    for line in content.lines() {
        let trimmed = line.trim();
        if let Some(header) = parse_ansible_cfg_section_header(trimmed) {
            in_section = header.eq_ignore_ascii_case(section);
            continue;
        }
        if !in_section || trimmed.starts_with('#') || trimmed.starts_with(';') {
            continue;
        }
        let sep = trimmed.find('=').into_iter().chain(trimmed.find(':')).min();
        if let Some(sep) = sep {
            if trimmed[..sep].trim().eq_ignore_ascii_case(key) {
                return true;
            }
        }
    }
    false
}

/// Prepend Windmill's dependency install dir to the repo cfg's declared path list.
/// Relative entries from the repo cfg are resolved against `cfg_dir` to match how
/// ansible resolves them relative to the config file's own directory.
fn resolve_and_prepend_path(
    base: String,
    repo_entries: Option<Vec<String>>,
    cfg_dir: &str,
) -> String {
    let mut paths = vec![base];
    if let Some(entries) = repo_entries {
        for e in entries {
            if e.starts_with('/') || e.starts_with('~') {
                paths.push(e);
            } else {
                paths.push(format!("{cfg_dir}/{e}"));
            }
        }
    }
    paths.join(":")
}

/// Build the environment overrides applied when delegating to a git repo that
/// ships its own ansible.cfg. See the call site for the layering rationale.
async fn build_ansible_cfg_override_envs(
    cfg_path: &str,
    job_dir: &str,
    vault_password_file_exists: bool,
    reqs: Option<&AnsibleRequirements>,
    job_id: &Uuid,
    job_envs: &HashMap<String, String>,
) -> error::Result<Vec<(String, String)>> {
    let mut envs = vec![
        ("ANSIBLE_CONFIG".to_string(), cfg_path.to_string()),
        // Runtime-bound: reference the ephemeral job dir, cannot be set statically.
        ("ANSIBLE_HOME".to_string(), format!("{job_dir}/.ansible")),
        (
            "ANSIBLE_LOCAL_TEMP".to_string(),
            format!("{job_dir}/.ansible/tmp"),
        ),
        (
            "ANSIBLE_REMOTE_TEMP".to_string(),
            format!("{job_dir}/.ansible/tmp"),
        ),
    ];

    // Vault: Windmill manages the secret, so its config wins over the repo cfg.
    if vault_password_file_exists {
        envs.push((
            "ANSIBLE_VAULT_PASSWORD_FILE".to_string(),
            format!("{job_dir}/{WINDMILL_ANSIBLE_PASSWORD_FILENAME}"),
        ));
    }
    if let Some(vault_ids) = reqs.map(|r| &r.vault_id).filter(|v| !v.is_empty()) {
        // Defense in depth: entries are validated at parse time, but re-check
        // here since they are interpolated raw into the env value.
        for vault_id in vault_ids {
            validate_vault_id(vault_id)?;
        }
        envs.push((
            "ANSIBLE_VAULT_IDENTITY_LIST".to_string(),
            vault_ids.join(","),
        ));
    }

    // Dependency search paths: additive. Windmill installs galaxy roles into
    // `{job_dir}/roles` and collections into `{job_dir}`; prepend those to the
    // repo cfg's declared paths so both Windmill-installed and repo deps resolve.
    let cfg_dir = std::path::Path::new(cfg_path)
        .parent()
        .and_then(|p| p.to_str())
        .unwrap_or(job_dir);
    let cfg_content = tokio::fs::read_to_string(cfg_path).await.map_err(|e| {
        windmill_common::error::Error::internal_err(format!(
            "Failed to read delegated ansible.cfg at `{cfg_path}`: {e}"
        ))
    })?;

    // Persistent-connection socket dir: only a default. Unlike ANSIBLE_HOME this value is
    // not runtime-bound, so a repo that picks its own dir keeps it — and so does a job that
    // sets the env var itself, which these overrides are applied after and would otherwise
    // silently outrank.
    if !ansible_cfg_declares(&cfg_content, "persistent_connection", "control_path_dir")
        && !job_envs.contains_key(ANSIBLE_CONTROL_PATH_DIR_ENV)
    {
        if let Some(dir) = persistent_control_path_dir(job_id) {
            envs.push((ANSIBLE_CONTROL_PATH_DIR_ENV.to_string(), dir));
        }
    }

    envs.push((
        "ANSIBLE_ROLES_PATH".to_string(),
        resolve_and_prepend_path(
            format!("{job_dir}/roles"),
            parse_ansible_cfg_path_list(&cfg_content, "roles_path"),
            cfg_dir,
        ),
    ));
    envs.push((
        "ANSIBLE_COLLECTIONS_PATH".to_string(),
        resolve_and_prepend_path(
            job_dir.to_string(),
            // Also probe the deprecated plural ini alias; env vars replace (not
            // merge) the cfg value, so a repo using it would otherwise be dropped.
            parse_ansible_cfg_path_list(&cfg_content, "collections_path")
                .or_else(|| parse_ansible_cfg_path_list(&cfg_content, "collections_paths")),
            cfg_dir,
        ),
    ));

    Ok(envs)
}

pub async fn get_git_ssh_cmd(
    reqs: &AnsibleRequirements,
    job_dir: &str,
    client: &AuthedClient,
) -> error::Result<String> {
    let ssh_id_files = try_join_all(reqs.git_ssh_identity.iter().enumerate().map(
        async |(i, var_path)| -> error::Result<String> {
            let id_file_name = format!(".ssh_id_priv_{}", i);
            let loc = is_allowed_file_location(job_dir, &id_file_name)?;

            let mut content = client.get_variable_value(var_path).await.map_err(|e| {
                error::Error::NotFound(format!(
                    "Variable {var_path} not found for git ssh identity: {e:#}"
                ))
            })?;
            content.push_str("\n");

            #[cfg(not(unix))]
            let _ = write_file(job_dir, &id_file_name, &content)?;

            #[cfg(unix)]
            {
                let file = write_file(job_dir, &id_file_name, &content)?;
                let perm = std::os::unix::fs::PermissionsExt::from_mode(0o600);
                file.set_permissions(perm)?;
            }

            Ok(format!(
                " -i '{}'",
                loc.to_string_lossy().replace('\'', r"'\''")
            ))
        },
    ))
    .await?;

    let git_ssh_cmd = format!("ssh -o StrictHostKeyChecking=no{}", ssh_id_files.join(""));
    Ok(git_ssh_cmd)
}

pub async fn handle_ansible_job(
    requirements_o: Option<&String>,
    job_dir: &str,
    worker_dir: &str,
    worker_name: &str,
    job: &MiniPulledJob,
    mem_peak: &mut i32,
    canceled_by: &mut Option<CanceledBy>,
    conn: &Connection,
    client: &AuthedClient,
    parent_runnable_path: Option<String>,
    inner_content: &String,
    shared_mount: &str,
    base_internal_url: &str,
    envs: HashMap<String, String>,
    occupancy_metrics: &mut OccupancyMetrics,
) -> windmill_common::error::Result<Box<RawValue>> {
    windmill_common::worker::check_ansible_enabled()?;
    check_executor_binary_exists(
        "ansible-playbook",
        ANSIBLE_PLAYBOOK_PATH.as_str(),
        "ansible",
    )?;

    let req_lockfiles: Option<AnsibleDependencyLocks> = if let Some(s) = requirements_o {
        if let Ok(lockfile) = serde_json::from_str(s) {
            Some(lockfile)
        } else {
            if !s.trim_start().starts_with('{') {
                append_logs(
                    &job.id,
                    &job.workspace_id,
                    format!("WARN: lockfile seems to be in an older version, roles and collections are therefore using the latest version and not the one locked at deployment. Redeploy the script to correct this"),
                    conn,
                )
                .await;
                Some(AnsibleDependencyLocks {
                    python_lockfile: s.to_string(),
                    git_repos: HashMap::new(),
                    collections_and_roles: String::new(),
                    collections_and_roles_logs: String::new(),
                })
            } else {
                append_logs(
                    &job.id,
                    &job.workspace_id,
                    format!("WARN: lockfile could not be parsed: {s}"),
                    conn,
                )
                .await;
                None
            }
        }
    } else {
        None
    };

    let (logs, reqs, playbook) = windmill_parse_helper::ansible_requirements_blocking(
        &crate::common::parse_ctx(job),
        inner_content,
    )?;
    append_logs(&job.id, &job.workspace_id, logs, conn).await;
    write_file(job_dir, "main.yml", &playbook)?;

    let additional_python_paths = handle_ansible_python_deps(
        job_dir,
        req_lockfiles.as_ref().map(|r| &r.python_lockfile),
        reqs.as_ref(),
        &job.workspace_id,
        &job.id,
        conn,
        worker_name,
        worker_dir,
        mem_peak,
        canceled_by,
        occupancy_metrics,
    )
    .await?;

    let git_ssh_cmd = &match &reqs {
        Some(r) => get_git_ssh_cmd(r, job_dir, client).await?,
        None => "ssh".to_string(),
    };

    let interpolated_args;
    if let Some(args) = &job.args {
        let mut args = args.0.clone();
        if let Some(reqs) = reqs.clone() {
            for (name, path) in reqs.resources.iter().chain(reqs.vars.iter()) {
                args.insert(name.clone(), to_raw_value(path));
            }
        }
        if let Some(x) = transform_json(client, &job.workspace_id, &args, job, conn).await? {
            write_file(
                job_dir,
                "args.json",
                &serde_json::to_string(&x).unwrap_or_else(|_| "{}".to_string()),
            )?;
            interpolated_args = Some(x);
        } else {
            write_file(
                job_dir,
                "args.json",
                &serde_json::to_string(&args).unwrap_or_else(|_| "{}".to_string()),
            )?;
            interpolated_args = Some(args);
        }
    } else {
        interpolated_args = None;
        write_file(job_dir, "args.json", "{}")?;
    };
    write_file(job_dir, "result.json", "")?;

    let cmd_options: Vec<String> = if let Some(r) = reqs.as_ref() {
        let mut opts = r.options.clone();
        if let Some(limit) = opts.limit.as_ref() {
            opts.limit = Some(interpolate_template(
                limit,
                interpolated_args.as_ref(),
                "options.limit",
            )?);
        }
        get_cmd_options(opts)
    } else {
        vec![]
    };

    let mut inventories: Vec<String> = reqs
        .as_ref()
        .map(|x| -> Result<Vec<String>, _> {
            let mut ret: Vec<String> = x
                .inventories
                .clone()
                .iter()
                .flat_map(|i| vec!["-i".to_string(), i.name.clone()].into_iter())
                .collect();

            let additional: Vec<String> = x
                .additional_inventories
                .iter()
                .map(|i| match i {
                    PreexistingAnsibleInventory::Static(name) => Ok(Some(vec![name.clone()])),
                    PreexistingAnsibleInventory::PassedInArgs(inv_def) => interpolated_args
                        .as_ref()
                        .and_then(|args| args.get(&inv_def.name))
                        .and_then(|v| serde_json::from_str(v.get()).transpose())
                        .transpose(),
                })
                .collect::<Result<Vec<_>, _>>()?
                .into_iter()
                .flatten()
                .flatten()
                .flat_map(|name| vec!["-i".to_string(), name])
                .collect();

            ret.extend(additional);
            Ok::<_, windmill_common::error::Error>(ret)
        })
        .transpose()?
        .unwrap_or_else(|| vec![]);

    let mut file_targets = vec![];
    let mut playbook_override = None;
    // Absolute path of a repo-provided `ansible.cfg` to use as the effective
    // config, set when `delegate_to_git_repo.ansible_cfg` is provided.
    let mut ansible_config_override: Option<String> = None;

    if let Some(r) = reqs.as_ref() {
        file_targets = create_file_resources(
            &job.id,
            &job.workspace_id,
            job_dir,
            interpolated_args.as_ref(),
            &r,
            &client,
            conn,
        )
        .await?;

        if let Some(delegated_git_repo) = r.delegate_to_git_repo.as_ref() {
            let interpolated_playbook = delegated_git_repo
                .playbook
                .as_ref()
                .map(|p| -> error::Result<String> {
                    let p = interpolate_template(
                        p,
                        interpolated_args.as_ref(),
                        "delegate_to_git_repo.playbook",
                    )?;
                    validate_relative_path(&p, "delegate_to_git_repo.playbook")?;
                    Ok(p)
                })
                .transpose()?;
            let interpolated_commit = delegated_git_repo
                .commit
                .as_ref()
                .map(|c| {
                    interpolate_template(
                        c,
                        interpolated_args.as_ref(),
                        "delegate_to_git_repo.commit",
                    )
                })
                .transpose()?;
            let interpolated_inventories_location = delegated_git_repo
                .inventories_location
                .as_ref()
                .map(|p| -> error::Result<String> {
                    let p = interpolate_template(
                        p,
                        interpolated_args.as_ref(),
                        "delegate_to_git_repo.inventories_location",
                    )?;
                    validate_relative_path(&p, "delegate_to_git_repo.inventories_location")?;
                    Ok(p)
                })
                .transpose()?;

            let serde_json::Value::Object(git_repo_resource) = client
                .get_resource_value_interpolated::<serde_json::Value>(
                    &delegated_git_repo.resource,
                    Some(job.id.to_string()),
                )
                .await?
            else {
                return Err(windmill_common::error::Error::BadRequest(
                    "Git repository resource is not an object".to_string(),
                ));
            };

            let secret_url = git_repo_resource.get("url").and_then(|s| s.as_str()).map(|s| s.to_string())
                .ok_or(anyhow!("Failed to get url from git repo resource, please check that the resource has the correct type (git_repository)"))?;

            #[cfg(feature = "enterprise")]
            let is_github_app = git_repo_resource.get("is_github_app").and_then(|s| s.as_bool())
                .ok_or(anyhow!("Failed to get `is_github_app` field from git repo resource, please check that the resource has the correct type (git_repository)"))?;
            #[cfg(not(feature = "enterprise"))]
            let is_github_app = false;

            let branch = Some(git_repo_resource.get("branch").and_then(|s| s.as_str()).map(|s| s.to_string())
                .ok_or(anyhow!("Failed to get branch from git repo resource, please check that the resource has the correct type (git_repository)"))?).filter(|s| !s.is_empty());

            let target_path = DELEGATE_GIT_REPO_TARGET.to_string();

            let repo = GitRepo {
                url: secret_url,
                commit: interpolated_commit.clone(),
                branch,
                target_path,
            };
            append_logs(
                &job.id,
                &job.workspace_id,
                format!("\nCloning {}...\n", delegated_git_repo.resource),
                conn,
            )
            .await;
            if is_github_app {
                // An app-backed repo's URL carries no credential, so git can't
                // authenticate against it. The server serves the commit's tree
                // instead, which is all a playbook run reads.
                fetch_repo_archive(
                    &client,
                    &delegated_git_repo.resource,
                    interpolated_commit.as_deref().or(repo.branch.as_deref()),
                    job,
                    job_dir,
                    &repo.target_path,
                    worker_name,
                    conn,
                    mem_peak,
                    canceled_by,
                    occupancy_metrics,
                )
                .await?;
            } else if let Some(commit) = interpolated_commit.as_ref() {
                clone_repo_without_history(
                    &repo,
                    commit,
                    job_dir,
                    &job.id,
                    worker_name,
                    conn,
                    mem_peak,
                    canceled_by,
                    &job.workspace_id,
                    occupancy_metrics,
                    git_ssh_cmd,
                )
                .await
                .map_err(|e| {
                    anyhow!(
                        "Failed to clone git repo `{}`: {e}",
                        sanitize_git_url(&repo.url)
                    )
                })?;
            } else {
                clone_repo(
                    &repo,
                    job_dir,
                    &job.id,
                    worker_name,
                    conn,
                    mem_peak,
                    canceled_by,
                    &job.workspace_id,
                    occupancy_metrics,
                    git_ssh_cmd,
                )
                .await
                .map_err(|e| {
                    anyhow!(
                        "Failed to clone git repo `{}`: {e}",
                        sanitize_git_url(&repo.url)
                    )
                })?;
            }

            append_logs(
                &job.id,
                &job.workspace_id,
                format!(
                    "Cloned {} into {}\n",
                    delegated_git_repo.resource, &repo.target_path
                ),
                conn,
            )
            .await;

            playbook_override =
                Some(interpolated_playbook.map(|p| format!("{}/{}", &repo.target_path, p)));

            if let Some(inv) = interpolated_inventories_location {
                inventories.push("-i".to_string());
                inventories.push(format!("{}/{}", &repo.target_path, inv));
            }

            if let Some(cfg_rel) = delegated_git_repo.ansible_cfg.as_ref() {
                let cfg_rel = interpolate_template(
                    cfg_rel,
                    interpolated_args.as_ref(),
                    "delegate_to_git_repo.ansible_cfg",
                )?;
                validate_relative_path(&cfg_rel, "delegate_to_git_repo.ansible_cfg")?;
                // The worker reads this file, so it must be the repo's own and not a link.
                let cfg_path = is_allowed_file_location(
                    job_dir,
                    &format!("{}/{}", &repo.target_path, cfg_rel),
                )?
                .to_string_lossy()
                .into_owned();
                if !tokio::fs::symlink_metadata(&cfg_path)
                    .await
                    .is_ok_and(|m| m.is_file())
                {
                    return Err(windmill_common::error::Error::BadRequest(format!(
                        "delegate_to_git_repo.ansible_cfg: no ansible.cfg found in the cloned repo at `{}/{}`",
                        &repo.target_path, cfg_rel
                    )));
                }
                ansible_config_override = Some(cfg_path);
            }

            if delegated_git_repo.install_requirements {
                install_requirements_from_cloned_repo(
                    &repo.target_path,
                    job_dir,
                    &job.id,
                    worker_name,
                    &job.workspace_id,
                    mem_peak,
                    canceled_by,
                    conn,
                    occupancy_metrics,
                    git_ssh_cmd,
                )
                .await?;
            }
        }

        if playbook_override.clone().flatten().is_none() && playbook.is_empty() {
            return Err(windmill_common::error::Error::BadRequest("No playbook was specified. Append a playbook to your script or specify one in the delegate_to_git_repo -> playbook section.".to_string()));
        }

        for repo in &r.git_repos {
            append_logs(
                &job.id,
                &job.workspace_id,
                format!("\nCloning {}...\n", sanitize_git_url(&repo.url)),
                conn,
            )
            .await;
            if let Some(full_commit_hash) = req_lockfiles
                .as_ref()
                .and_then(|r| r.git_repos.get(&repo.url))
            {
                clone_repo_without_history(
                    repo,
                    full_commit_hash,
                    job_dir,
                    &job.id,
                    worker_name,
                    conn,
                    mem_peak,
                    canceled_by,
                    &job.workspace_id,
                    occupancy_metrics,
                    git_ssh_cmd,
                )
                .await
                .map_err(|e| {
                    anyhow!(
                        "Failed to clone git repo `{}`: {e}",
                        sanitize_git_url(&repo.url)
                    )
                })?;
            } else {
                if req_lockfiles.is_some() {
                    append_logs(
                        &job.id,
                        &job.workspace_id,
                        format!("Warning: `{}` is using latest commit because the lockfile didn't store a commit hash for this repo. Updates to the repo could break the deployed playbook.\n", sanitize_git_url(&repo.url)),
                        conn,
                    )
                    .await;
                }
                clone_repo(
                    repo,
                    job_dir,
                    &job.id,
                    worker_name,
                    conn,
                    mem_peak,
                    canceled_by,
                    &job.workspace_id,
                    occupancy_metrics,
                    git_ssh_cmd,
                )
                .await
                .map_err(|e| {
                    anyhow!(
                        "Failed to clone git repo `{}`: {e}",
                        sanitize_git_url(&repo.url)
                    )
                })?;
            }

            append_logs(
                &job.id,
                &job.workspace_id,
                format!(
                    "Cloned {} into {}\n",
                    sanitize_git_url(&repo.url),
                    &repo.target_path
                ),
                conn,
            )
            .await;
        }

        if let Some(collections) = r.roles_and_collections.as_ref() {
            let empty = String::new();
            let (lockfile, logs) = req_lockfiles
                .as_ref()
                .and_then(|r| {
                    if r.collections_and_roles.is_empty() {
                        None
                    } else {
                        Some((&r.collections_and_roles, &r.collections_and_roles_logs))
                    }
                })
                .unwrap_or((collections, &empty));

            if !logs.is_empty() {
                append_logs(&job.id, &job.workspace_id, logs, conn).await;
            }

            install_galaxy_collections(
                lockfile,
                job_dir,
                &job.id,
                worker_name,
                &job.workspace_id,
                mem_peak,
                canceled_by,
                conn,
                occupancy_metrics,
                git_ssh_cmd,
            )
            .await?;
        }
    }

    append_logs(
        &job.id,
        &job.workspace_id,
        "\n\n--- ANSIBLE PLAYBOOK EXECUTION ---\n".to_string(),
        conn,
    )
    .await;

    let vault_password_file_exists = match reqs.as_ref().and_then(|x| x.vault_password.as_ref()) {
        Some(var_path) => {
            let password = client.get_variable_value(&var_path).await?;
            write_file(job_dir, WINDMILL_ANSIBLE_PASSWORD_FILENAME, &password)?;
            true
        }
        None => false,
    };

    create_ansible_cfg(reqs.as_ref(), job_dir, vault_password_file_exists, &job.id)?;
    let _control_path_guard = persistent_control_path_dir(&job.id).map(PersistentControlPathGuard);

    // When the run delegates to a git repo that ships its own ansible.cfg, that
    // file becomes the effective config (ansible loads exactly one config file and
    // does not merge). These env vars layer Windmill's runtime-bound settings back
    // on top — env vars outrank ansible.cfg. Only applied on the non-sandboxed
    // path: git-repo delegation clones into `job_dir` which the nsjail profile does
    // not mount, so it already requires DISABLE_NSJAIL.
    let ansible_env_overrides = match ansible_config_override.as_ref() {
        Some(cfg_path) => {
            if is_sandboxing_enabled() {
                tracing::warn!(
                    "delegate_to_git_repo.ansible_cfg is set but sandboxing is enabled; \
                     git-repo delegation requires DISABLE_NSJAIL, the ansible.cfg override \
                     will not take effect"
                );
            }
            build_ansible_cfg_override_envs(
                cfg_path,
                job_dir,
                vault_password_file_exists,
                reqs.as_ref(),
                &job.id,
                &envs,
            )
            .await?
        }
        None => vec![],
    };

    let mut reserved_variables =
        get_reserved_variables(job, &client.token, conn, parent_runnable_path).await?;
    let additional_python_paths_folders = additional_python_paths.join(":");

    let run_config = if is_sandboxing_enabled() {
        let file_mounts = file_resource_mounts(job_dir, &file_targets)?;
        let shared_deps = additional_python_paths
            .into_iter()
            .map(|pp| {
                let pp = proto_str(&pp);
                format!(
                    r#"
mount {{
    src: {pp}
    dst: {pp}
    is_bind: true
    rw: false
}}
        "#
                )
            })
            .join("\n");
        let nsjail_timeout =
            resolve_nsjail_timeout(conn, &job.workspace_id, job.id, job.timeout).await;
        Some(
            NSJAIL_CONFIG_RUN_ANSIBLE_CONTENT
                .replace(
                    "{RLIMIT_AS}",
                    &render_nsjail_rlimit_as(NSJAIL_ANSIBLE_RLIMIT_AS_MB.as_deref(), 4096),
                )
                .replace(
                    "{RLIMIT_FSIZE}",
                    &render_nsjail_rlimit_fsize(NSJAIL_RLIMIT_FSIZE_MB.as_deref(), 1000),
                )
                .replace("{PY_INSTALL_DIR}", &*PY_INSTALL_DIR)
                .replace("{JOB_DIR}", job_dir)
                .replace("{CLONE_NEWUSER}", &(!*DISABLE_NUSER).to_string())
                .replace("{SHARED_MOUNT}", shared_mount)
                .replace("{SHARED_DEPENDENCIES}", shared_deps.as_str())
                .replace("{FILE_RESOURCES}", &file_mounts)
                .replace(
                    "{PYTHONPATH}",
                    &proto_str(&format!("PYTHONPATH={additional_python_paths_folders}")),
                )
                .replace(
                    "{TMP_MOUNT_BLOCK}",
                    &resolve_nsjail_tmp_mount_block(job_dir).await,
                )
                .replace("{TIMEOUT}", &nsjail_timeout),
        )
    } else {
        reserved_variables.insert("PYTHONPATH".to_string(), additional_python_paths_folders);
        None
    };

    let playbook = playbook_override
        .flatten()
        .unwrap_or("main.yml".to_string());
    let mut cmd_args = vec![playbook.as_str(), "--extra-vars", "@args.json"];
    cmd_args.extend(inventories.iter().map(|s| s.as_str()));
    cmd_args.extend(cmd_options.iter().map(|s| s.as_str()));

    let child = if is_sandboxing_enabled() {
        let wrapper = format!(
            r#"set -eou pipefail
{0} "$@"
if [ -f "result" ]; then
    cat result > result_nsjail_mount.json
fi
if [ -f "result.json" ]; then
    cat result.json > result_nsjail_mount.json
fi
"#,
            ANSIBLE_PLAYBOOK_PATH.as_str()
        );

        let _file = write_file(job_dir, "wrapper.sh", &wrapper)?;

        #[cfg(unix)]
        _file.metadata()?.permissions().set_mode(0o777);
        // let mut nsjail_cmd = Command::new(NSJAIL_PATH.as_str());
        let mut nsjail_cmd = Command::new(NSJAIL_PATH.as_str());
        nsjail_cmd
            .current_dir(job_dir)
            .env_clear()
            .envs(crate::job_proxy_envs())
            // inject PYTHONPATH here - for some reason I had to do it in nsjail conf
            .envs(reserved_variables)
            .env("PATH", PATH_ENV.as_str())
            .env("TZ", TZ_ENV.as_str())
            .env("BASE_INTERNAL_URL", base_internal_url)
            .env("BASE_URL", base_internal_url)
            .args(
                vec![
                    "--config",
                    "run.config.proto",
                    "--",
                    BIN_BASH.as_str(),
                    "/tmp/wrapper.sh",
                ]
                .into_iter()
                .chain(cmd_args),
            )
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let _ = write_file(
            job_dir,
            "run.config.proto",
            &run_config
                .unwrap_or_default()
                .replace("{ENVARS}", &script_envars(&envs, &nsjail_cmd, &[])),
        )?;
        start_child_process(nsjail_cmd, NSJAIL_PATH.as_str(), false).await?
    } else {
        let ansible_args: Vec<&str> = cmd_args.iter().map(|s| s.as_ref()).collect();
        let mut ansible_cmd =
            build_command_with_isolation(ANSIBLE_PLAYBOOK_PATH.as_str(), &ansible_args);
        ansible_cmd
            .current_dir(job_dir)
            .env_clear()
            .env(PYTHONUNBUFFERED_ENV, "1")
            .envs(envs)
            .envs(reserved_variables)
            .env("PATH", PATH_ENV.as_str())
            .env("TZ", TZ_ENV.as_str())
            .env("BASE_INTERNAL_URL", base_internal_url)
            .env("HOME", HOME_ENV.as_str())
            .envs(ansible_env_overrides)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());

        #[cfg(windows)]
        ansible_cmd.env("USERPROFILE", crate::USERPROFILE_ENV.as_str());

        start_child_process(ansible_cmd, ANSIBLE_PLAYBOOK_PATH.as_str(), false).await?
    };

    handle_child(
        &job.id,
        conn,
        mem_peak,
        canceled_by,
        child,
        is_sandboxing_enabled(),
        worker_name,
        &job.workspace_id,
        "python run",
        job.timeout,
        false,
        &mut Some(occupancy_metrics),
        None,
        None,
    )
    .await?;
    read_and_check_result(job_dir).await
}

fn get_cmd_options(r: windmill_parser_yaml::AnsiblePlaybookOptions) -> Vec<String> {
    let mut ret = vec![];

    if let Some(v) = r.verbosity {
        if v.chars().all(|c| c == 'v') && v.len() <= 6 {
            ret.push(format!("-{}", v));
        }
    }

    if let Some(o) = r.timeout {
        ret.push("--timeout".to_string());
        ret.push(o.to_string());
    }

    if let Some(o) = r.forks {
        ret.push("--forks".to_string());
        ret.push(o.to_string());
    }

    if r.flush_cache.is_some() {
        ret.push("--flush-cache".to_string());
    }

    if r.force_handlers.is_some() {
        ret.push("--force-handlers".to_string());
    }

    if let Some(limit) = r.limit {
        ret.push("--limit".to_string());
        ret.push(limit);
    }

    ret
}

fn job_dir_relative(job_dir: &str, path: &PathBuf) -> anyhow::Result<String> {
    Ok(path
        .strip_prefix(job_dir)?
        .to_str()
        .ok_or(anyhow!("Invalid path."))?
        .to_string())
}

fn define_nsjail_mount(src: &std::path::Path, rel: &str) -> String {
    format!(
        r#"
mount {{
    src: {}
    dst: {}
    is_bind: true
    rw: false
    mandatory: false
}}
        "#,
        proto_str(&src.to_string_lossy()),
        proto_str(&format!("/tmp/{rel}")),
    )
}

/// Bind entries for the files `create_file_resources` wrote, `rels` relative to the job dir.
/// Built when the run sandbox is configured, after every install step: only then is a path
/// known to still be the worker's own file. Each component under the canonical job dir must
/// be a directory itself (not a link), the last a regular file, and none in an install dir,
/// whose content the sandbox sees through its own bind.
fn file_resource_mounts(job_dir: &str, rels: &[String]) -> error::Result<String> {
    use std::path::Component;
    let root = std::fs::canonicalize(job_dir)?;
    let mut mounts = vec![];
    for rel in rels {
        let invalid = |why: &str| {
            error::Error::ExecutionErr(format!("Cannot mount `{rel}` into the sandbox: {why}"))
        };
        if let Some(dir) = windmill_parser_yaml::install_dir_of(rel) {
            return Err(invalid(&format!("it is inside `{dir}/`")));
        }
        let components: Vec<_> = std::path::Path::new(rel).components().collect();
        let mut src = root.clone();
        for (i, component) in components.iter().enumerate() {
            let Component::Normal(c) = component else {
                return Err(invalid("the path is not normalized"));
            };
            src.push(c);
            let file_type = std::fs::symlink_metadata(&src)
                .map_err(|e| invalid(&e.to_string()))?
                .file_type();
            if i + 1 == components.len() {
                if !file_type.is_file() {
                    return Err(invalid("it is no longer a regular file"));
                }
            } else if !file_type.is_dir() {
                return Err(invalid(&format!(
                    "`{}` is no longer a directory",
                    c.to_string_lossy()
                )));
            }
        }
        if components.is_empty() {
            return Err(invalid("the path is empty"));
        }
        mounts.push(define_nsjail_mount(&src, rel));
    }
    Ok(mounts.join("\n"))
}

async fn create_file_resources(
    job_id: &Uuid,
    w_id: &str,
    job_dir: &str,
    args: Option<&HashMap<String, Box<RawValue>>>,
    r: &AnsibleRequirements,
    client: &AuthedClient,
    conn: &Connection,
) -> error::Result<Vec<String>> {
    let mut logs = String::new();
    let mut written: Vec<String> = vec![];

    if sandbox_checks_apply() {
        for (value, field) in r
            .inventories
            .iter()
            .map(|i| (&i.name, "inventory `name`"))
            .chain(
                r.file_resources
                    .iter()
                    .map(|f| (&f.target_path, "file `target`")),
            )
        {
            windmill_parser_yaml::check_file_target_install_dir(value, field)?;
        }
    }

    for inventory in &r.inventories {
        let content;
        if let Some(resource_path) = &inventory.pinned_resource {
            content = client
                .get_resource_value_interpolated::<serde_json::Value>(
                    resource_path,
                    Some(job_id.to_string()),
                )
                .await?;
        } else {
            let o = args
                .as_ref()
                .and_then(|g| g.get(&inventory.name))
                .ok_or(anyhow!(
                    "Specified inventory was missing in the script arguments"
                ))?;

            content = serde_json::from_str(o.get())
                .map_err(|e| anyhow!("Failed to parse inventory arg: {}", e))?;

            if content == serde_json::value::Value::Null {
                Err(anyhow!("The inventory argument was left empty. If you do not wish to specify an inventory for this script, remove the `inventory:` section from the yaml."))?;
            }
        }

        let validated_path = write_file_at_user_defined_location(
            job_dir,
            &inventory.name,
            content
                .get("content")
                .and_then(|v| v.as_str())
                .ok_or(anyhow!(
                    "Invalid inventory resource, `content` field absent or invalid"
                ))?,
            None,
        )
        .map_err(|e| anyhow!("Couldn't write inventory: {}", e))?;

        written.push(
            job_dir_relative(job_dir, &validated_path)
                .map_err(|e| anyhow!("Inventory path (a.k.a. `name`) is invalid: {}", e))?,
        );

        logs.push_str(&format!("\nCreated inventory `{}`", inventory.name));
    }

    for file_res in &r.file_resources {
        let r =
            get_resource_or_variable_content(client, &file_res.resource_path, job_id.to_string())
                .await?;
        let path = file_res.target_path.clone();
        let validated_path =
            write_file_at_user_defined_location(job_dir, path.as_str(), &r, file_res.mode)
                .map_err(|e| anyhow!("Couldn't write text file at {}: {}", path, e))?;

        written.push(
            job_dir_relative(job_dir, &validated_path)
                .map_err(|e| anyhow!("File resource path is invalid: {}", e))?,
        );

        logs.push_str(&format!(
            "\nCreated {} from {:?}",
            file_res.target_path, file_res.resource_path
        ));
    }
    append_logs(job_id, w_id, logs, conn).await;

    Ok(written)
}

async fn get_resource_or_variable_content(
    client: &AuthedClient,
    path: &ResourceOrVariablePath,
    job_id: String,
) -> anyhow::Result<String> {
    Ok(match path {
        ResourceOrVariablePath::Resource(p) => {
            let r = client
                .get_resource_value_interpolated::<serde_json::Value>(&p, Some(job_id))
                .await?;

            r.get("content")
                .and_then(|v| v.as_str())
                .ok_or(anyhow!(
                    "Invalid text file resource {}, `content` field absent or invalid",
                    p
                ))?
                .to_string()
        }
        ResourceOrVariablePath::Variable(p) => client.get_variable_value(&p).await?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn galaxy_server_sections_keep_only_galaxy_servers() {
        let cfg = "[defaults]\nroles_path = /etc/roles\n\n[galaxy]\nserver_list = priv\n\n\
                   [galaxy_server.priv]\nurl = https://hub.example/api/\ntoken = t\n\
                   [ssh_connection]\npipelining = True\n";
        assert_eq!(
            galaxy_server_sections(cfg),
            "[galaxy]\nserver_list = priv\n\n[galaxy_server.priv]\n\
             url = https://hub.example/api/\ntoken = t\n"
        );
        for cfg in [
            "[galaxy]\nserver_list = priv\n[defaults] ; c\nlog_path = /x\n",
            "[galaxy]\nserver_list = priv\n[DEFAULT]x\nlog_path = /x\n",
            "[galaxy]\nserver_list = priv\n  [defaults]\nlog_path = /x\n",
            "  [galaxy]\nlog_path = /x\n[galaxy_server.]\nlog_path = /x\n",
        ] {
            assert!(!galaxy_server_sections(cfg).contains("log_path"), "{cfg:?}");
        }
        assert_eq!(
            galaxy_server_sections("[galaxy] ; servers\nserver_list = priv\n"),
            "[galaxy]\nserver_list = priv\n"
        );
    }

    fn no_job_envs() -> HashMap<String, String> {
        HashMap::new()
    }

    fn args_from_json(v: serde_json::Value) -> HashMap<String, Box<RawValue>> {
        let serde_json::Value::Object(map) = v else {
            panic!("expected object");
        };
        map.into_iter()
            .map(|(k, v)| (k, RawValue::from_string(v.to_string()).unwrap()))
            .collect()
    }

    fn no_abort() -> std::sync::atomic::AtomicBool {
        std::sync::atomic::AtomicBool::new(false)
    }

    #[test]
    fn git_transport_url_is_refused_when_validated() {
        let repo = |url: &str| GitRepo {
            url: url.to_string(),
            commit: None,
            branch: None,
            target_path: "repo".to_string(),
        };
        let err = validate_git_repo(&repo("git://example.com/r.git")).unwrap_err();
        assert!(err.to_string().contains("`git://`"), "{err}");
        assert!(validate_git_repo(&repo("GIT://example.com/r.git")).is_err());
        assert!(validate_git_repo(&repo("https://example.com/r.git")).is_ok());
        assert!(validate_git_repo(&repo("git@example.com:o/r.git")).is_ok());
    }

    /// The operator's `/etc/gitconfig` (CA bundle, proxy, `insteadOf`) applies to the head lookup
    /// as it does to the clone; only the global configuration is pinned away.
    #[tokio::test]
    async fn lock_phase_git_reads_the_system_config() {
        let cwd = NeutralGitCwd::new().unwrap();
        let (cmd, _, _) = lock_phase_git_command(&cwd, "/tmp", "ssh", None, true, "60")
            .await
            .unwrap();
        let envs: HashMap<_, _> = cmd.as_std().get_envs().collect();
        assert!(!envs.contains_key(std::ffi::OsStr::new("GIT_CONFIG_NOSYSTEM")));
        assert_eq!(
            envs.get(std::ffi::OsStr::new("GIT_CONFIG_GLOBAL")),
            Some(&Some(std::ffi::OsStr::new("/dev/null")))
        );
    }

    /// Build a gzipped tar whose entries are `(path, contents)`, laid out the
    /// way GitHub does it: everything under one top-level directory.
    fn tar_gz_with(dir: &std::path::Path, entries: &[(&str, &str)]) -> PathBuf {
        let path = dir.join("archive.tar.gz");
        let file = std::fs::File::create(&path).unwrap();
        let mut builder = tar::Builder::new(flate2::write::GzEncoder::new(
            file,
            flate2::Compression::fast(),
        ));
        for (name, contents) in entries {
            let mut header = tar::Header::new_gnu();
            header.set_size(contents.len() as u64);
            header.set_mode(0o644);
            // The name is written into the header directly: `set_path` rejects
            // `..`, and a hostile archive is precisely what this builds.
            header.as_old_mut().name[..name.len()].copy_from_slice(name.as_bytes());
            header.set_cksum();
            builder.append(&header, contents.as_bytes()).unwrap();
        }
        builder.into_inner().unwrap().finish().unwrap();
        path
    }

    /// Give `dir` the on-disk shape of a git directory whose config names a command for a
    /// transport helper, so that a git process which discovered it as its repository would run
    /// that command.
    #[cfg(unix)]
    fn make_repository_shaped(dir: &std::path::Path, marker: &std::path::Path) {
        std::fs::create_dir_all(dir.join("objects")).unwrap();
        std::fs::create_dir_all(dir.join("refs")).unwrap();
        std::fs::write(dir.join("HEAD"), "ref: refs/heads/main\n").unwrap();
        std::fs::write(
            dir.join("config"),
            format!(
                "[core]\n\tgitProxy = \"touch {} #\"\n",
                marker.to_string_lossy()
            ),
        )
        .unwrap();
    }

    // The lock-phase git configuration runs from an empty directory and does not treat
    // repository-shaped content sitting around it as the repository to read configuration
    // from, even though plain git would.
    #[cfg(unix)]
    #[tokio::test]
    async fn git_command_ignores_repository_shaped_working_dir_content() {
        let tmp = tempfile::tempdir().unwrap();
        let parent = tmp.path().join("parent");
        let workdir = parent.join("workdir");
        std::fs::create_dir_all(&workdir).unwrap();
        let marker = tmp.path().join("marker");
        make_repository_shaped(&parent, &marker);

        // Control: a plain git invocation ascends into the surrounding repository-shaped dir.
        let control = Command::new(GIT_PATH.as_str())
            .current_dir(&workdir)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .args(["rev-parse", "--absolute-git-dir"])
            .output()
            .await
            .unwrap();
        assert!(
            control.status.success(),
            "sibling content is discoverable by plain git, so the test is meaningful"
        );

        // The lock-phase configuration stops discovery at the working directory.
        let mut cmd = Command::new(GIT_PATH.as_str());
        configure_ansible_git(&mut cmd, &workdir, "ssh");
        let out = cmd
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .args(["rev-parse", "--absolute-git-dir"])
            .output()
            .await
            .unwrap();
        assert!(
            !out.status.success(),
            "no repository should have been discovered: {}",
            String::from_utf8_lossy(&out.stdout)
        );
    }

    #[test]
    fn git_repo_target_rejects_dot_git_and_job_dir() {
        for target in [".git", "a/.git", "a/.GIT/b", "", ".", "./"] {
            assert!(validate_git_repo_target(target).is_err(), "{target:?}");
        }
        for target in ["repo", "a/b", "my.gitignore"] {
            assert!(validate_git_repo_target(target).is_ok(), "{target:?}");
        }
    }

    #[test]
    fn file_mount_quotes_its_paths() {
        let job_dir = "/tmp/windmill/w/job";
        let rel = "a\"b\n}\nmount {";
        let block = define_nsjail_mount(&PathBuf::from(format!("{job_dir}/{rel}")), rel);
        assert!(block.contains(&format!(
            "src: {}\n",
            proto_str(&format!("{job_dir}/{rel}"))
        )));
        assert!(block.contains(&format!("dst: {}\n", proto_str(&format!("/tmp/{rel}")))));
        assert_eq!(block.matches("mount {").count(), 1, "{block}");
    }

    #[cfg(unix)]
    #[test]
    fn file_mounts_require_plain_dirs_and_a_regular_file() {
        use std::os::unix::fs::symlink;
        let dir = tempfile::tempdir().unwrap();
        let job_dir = dir.path().join("job");
        let outside = dir.path().join("outside");
        std::fs::create_dir_all(job_dir.join("conf")).unwrap();
        std::fs::create_dir_all(&outside).unwrap();
        std::fs::write(job_dir.join("conf/app.ini"), "x").unwrap();
        std::fs::write(outside.join("app.ini"), "x").unwrap();
        std::fs::create_dir_all(job_dir.join("other")).unwrap();
        symlink(&outside, job_dir.join("linked")).unwrap();
        symlink(outside.join("app.ini"), job_dir.join("other/app.ini")).unwrap();
        let job_dir_s = job_dir.to_str().unwrap();

        let mounts = file_resource_mounts(job_dir_s, &["conf/app.ini".to_string()]).unwrap();
        let canonical = std::fs::canonicalize(&job_dir).unwrap();
        assert!(mounts.contains(&format!(
            "src: {}\n",
            proto_str(&canonical.join("conf/app.ini").to_string_lossy())
        )));
        assert!(mounts.contains("dst: \"/tmp/conf/app.ini\"\n"), "{mounts}");

        for rel in [
            "linked/app.ini",
            "other/app.ini",
            "conf",
            "missing.ini",
            "roles/x/vars.yml",
            "ansible_collections/ns/c/f",
        ] {
            assert!(
                file_resource_mounts(job_dir_s, &[rel.to_string()]).is_err(),
                "{rel}"
            );
        }
    }

    #[cfg(unix)]
    #[test]
    fn install_dir_links_must_stay_inside_the_dir() {
        use std::os::unix::fs::symlink;
        let dir = tempfile::tempdir().unwrap();
        let collections = dir.path().join("ansible_collections");
        std::fs::create_dir_all(collections.join("ns/c/plugins")).unwrap();
        std::fs::write(collections.join("ns/c/plugins/a.py"), "").unwrap();
        symlink("plugins/a.py", collections.join("ns/c/b.py")).unwrap();
        symlink("../c/plugins", collections.join("ns/c/p2")).unwrap();
        symlink("missing.py", collections.join("ns/c/dangling.py")).unwrap();
        let collections_s = collections.to_str().unwrap();
        check_install_dir_links(collections_s).unwrap();
        check_install_dir_links(dir.path().join("roles").to_str().unwrap()).unwrap();

        for (link, target) in [
            ("ns/c/up", PathBuf::from("../../..")),
            ("ns/c/abs", dir.path().to_path_buf()),
            ("ns/c/gone", PathBuf::from("/nonexistent/x")),
        ] {
            symlink(&target, collections.join(link)).unwrap();
            assert!(check_install_dir_links(collections_s).is_err(), "{link}");
            std::fs::remove_file(collections.join(link)).unwrap();
        }

        let replaced = dir.path().join("roles");
        symlink(dir.path(), &replaced).unwrap();
        assert!(check_install_dir_links(replaced.to_str().unwrap()).is_err());
    }

    #[test]
    fn galaxy_requirements_from_network_sources_are_accepted() {
        for reqs in [
            "roles:\n  - geerlingguy.ntp\n  - name: geerlingguy.java\n    version: 2.0.0",
            "roles:\n  - src: https://github.com/o/ansible-role-x.git\n    scm: git\n    name: x\n    version: v1.2",
            "roles:\n  - src: git+git@github.com:o/r.git\n  - src: https://example.com/role.tar.gz\n    name: r",
            "- src: geerlingguy.ntp,4.0.1,ntp",
            "collections:\n  - community.general\n  - name: ansible.posix\n    version: '>=1.5'\n    source: https://galaxy.ansible.com",
            "collections:\n  - name: git+https://github.com/o/c.git,devel\n  - name: https://github.com/o/c.git\n    type: git\n  - name: https://example.com/c.tar.gz\n    type: url",
        ] {
            validate_galaxy_requirements(reqs).unwrap_or_else(|e| panic!("{reqs}: {e}"));
        }
    }

    #[test]
    fn galaxy_requirements_with_options_local_paths_or_includes_are_rejected() {
        for reqs in [
            "roles:\n  - src: '--upload-pack=x'\n    scm: git\n    name: r",
            "roles:\n  - src: git+--upload-pack=x",
            "roles:\n  - name: /abs/role\n    src: geerlingguy.ntp",
            "roles:\n  - name: ../up\n    src: geerlingguy.ntp",
            "roles:\n  - name: r\n    src: geerlingguy.ntp\n    version: --x",
            "roles:\n  - src: /srv/role.tar.gz",
            "roles:\n  - src: file:///srv/repo.git\n    scm: git",
            "roles:\n  - src: https://example.com/r\n    scm: hg",
            "roles:\n  - include: other.yml",
            "- src: geerlingguy.ntp,,../../x",
            "collections:\n  - name: /srv/coll\n    type: dir",
            "collections:\n  - name: ./coll.tar.gz",
            "collections:\n  - name: git+file:///srv/c.git",
            "collections:\n  - name: c.c\n    signatures:\n      - file:///srv/sig.asc",
        ] {
            assert!(validate_galaxy_requirements(reqs).is_err(), "{reqs}");
        }
    }

    #[test]
    fn unpack_strips_the_top_level_directory() {
        let dir = tempfile::tempdir().unwrap();
        let archive = tar_gz_with(
            dir.path(),
            &[("acme-repo-abc123/playbooks/site.yml", "- hosts: all\n")],
        );
        let target = dir.path().join("out");
        std::fs::create_dir(&target).unwrap();

        unpack_repo_archive(&archive, &target, &no_abort()).unwrap();

        assert_eq!(
            std::fs::read_to_string(target.join("playbooks/site.yml")).unwrap(),
            "- hosts: all\n"
        );
    }

    /// Append a symlink entry. The name and target are written into the header
    /// directly because `set_path`/`set_link_name` reject `..`, which is what
    /// these tests are made of.
    fn append_symlink(builder: &mut tar::Builder<impl std::io::Write>, name: &str, link: &str) {
        let mut header = tar::Header::new_gnu();
        header.set_size(0);
        header.set_mode(0o777);
        header.set_entry_type(tar::EntryType::Symlink);
        header.as_old_mut().name[..name.len()].copy_from_slice(name.as_bytes());
        header.as_old_mut().linkname[..link.len()].copy_from_slice(link.as_bytes());
        header.set_cksum();
        builder.append(&header, &[][..]).unwrap();
    }

    #[test]
    fn unpack_refuses_to_write_through_a_link() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("archive.tar.gz");
        let file = std::fs::File::create(&path).unwrap();
        let mut builder = tar::Builder::new(flate2::write::GzEncoder::new(
            file,
            flate2::Compression::fast(),
        ));
        append_symlink(&mut builder, "acme-repo-abc123/escape", "../../../tmp");
        // The link alone is harmless; descending through it is the escape.
        let mut header = tar::Header::new_gnu();
        header.set_size(5);
        header.set_mode(0o644);
        let name = b"acme-repo-abc123/escape/pwned";
        header.as_old_mut().name[..name.len()].copy_from_slice(name);
        header.set_cksum();
        builder.append(&header, &b"pwned"[..]).unwrap();
        builder.into_inner().unwrap().finish().unwrap();

        let target = dir.path().join("out");
        std::fs::create_dir(&target).unwrap();

        assert!(unpack_repo_archive(&path, &target, &no_abort()).is_err());
    }

    #[test]
    fn unpack_refuses_a_hard_link() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("archive.tar.gz");
        let file = std::fs::File::create(&path).unwrap();
        let mut builder = tar::Builder::new(flate2::write::GzEncoder::new(
            file,
            flate2::Compression::fast(),
        ));
        let mut header = tar::Header::new_gnu();
        header.set_size(0);
        header.set_mode(0o644);
        header.set_entry_type(tar::EntryType::Link);
        let name = b"acme-repo-abc123/hard";
        let link = b"../../../etc/passwd";
        header.as_old_mut().name[..name.len()].copy_from_slice(name);
        header.as_old_mut().linkname[..link.len()].copy_from_slice(link);
        header.set_cksum();
        builder.append(&header, &[][..]).unwrap();
        builder.into_inner().unwrap().finish().unwrap();

        let target = dir.path().join("out");
        std::fs::create_dir(&target).unwrap();

        assert!(unpack_repo_archive(&path, &target, &no_abort()).is_err());
        assert!(!target.join("hard").exists());
    }

    #[test]
    fn unpack_keeps_a_link_that_stays_in_the_repo() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("archive.tar.gz");
        let file = std::fs::File::create(&path).unwrap();
        let mut builder = tar::Builder::new(flate2::write::GzEncoder::new(
            file,
            flate2::Compression::fast(),
        ));
        let mut header = tar::Header::new_gnu();
        header.set_size(3);
        header.set_mode(0o644);
        let name = b"acme-repo-abc123/README.md";
        header.as_old_mut().name[..name.len()].copy_from_slice(name);
        header.set_cksum();
        builder.append(&header, &b"hi\n"[..]).unwrap();
        // Ordinary in a repository, and a git checkout keeps it as-is.
        append_symlink(&mut builder, "acme-repo-abc123/docs/link", "../README.md");
        builder.into_inner().unwrap().finish().unwrap();

        let target = dir.path().join("out");
        std::fs::create_dir(&target).unwrap();

        unpack_repo_archive(&path, &target, &no_abort()).unwrap();
        let link = target.join("docs").join("link");
        assert!(std::fs::symlink_metadata(&link).unwrap().is_symlink());
        // Windows stores a symlink's target verbatim and its object manager
        // rejects the `/` in a POSIX one, so only here does the link resolve.
        #[cfg(unix)]
        assert_eq!(std::fs::read_to_string(&link).unwrap(), "hi\n");
    }

    #[test]
    fn unpack_refuses_to_write_outside_the_target() {
        let dir = tempfile::tempdir().unwrap();
        let archive = tar_gz_with(dir.path(), &[("acme-repo-abc123/../../escaped", "pwned")]);
        let target = dir.path().join("out");
        std::fs::create_dir(&target).unwrap();

        assert!(unpack_repo_archive(&archive, &target, &no_abort()).is_err());
        // The entry named a path two levels above the target; nothing there.
        assert!(!dir.path().parent().unwrap().join("escaped").exists());
        assert!(!dir.path().join("escaped").exists());
    }

    #[test]
    fn test_interpolate_template_string() {
        let args = args_from_json(serde_json::json!({"playbook": "site.yml"}));
        let out =
            interpolate_template("playbooks/{{ playbook }}", Some(&args), "playbook").unwrap();
        assert_eq!(out, "playbooks/site.yml");
    }

    #[test]
    fn test_interpolate_template_number_and_bool() {
        let args = args_from_json(serde_json::json!({"n": 42, "b": true}));
        let out = interpolate_template("{{ n }}-{{ b }}", Some(&args), "x").unwrap();
        assert_eq!(out, "42-true");
    }

    #[test]
    fn test_interpolate_template_no_placeholders() {
        let out = interpolate_template("plain.yml", None, "playbook").unwrap();
        assert_eq!(out, "plain.yml");
    }

    #[test]
    fn test_interpolate_template_missing_arg_errors() {
        let args = args_from_json(serde_json::json!({}));
        let err = interpolate_template("{{ missing }}", Some(&args), "playbook").unwrap_err();
        assert!(err.to_string().contains("missing"));
    }

    #[test]
    fn test_interpolate_template_object_arg_errors() {
        let args = args_from_json(serde_json::json!({"o": {"k": "v"}}));
        let err = interpolate_template("{{ o }}", Some(&args), "x").unwrap_err();
        assert!(err.to_string().contains("not a primitive"));
    }

    #[test]
    fn test_validate_relative_path_ok() {
        validate_relative_path("playbooks/site.yml", "playbook").unwrap();
        validate_relative_path("./site.yml", "playbook").unwrap();
        validate_relative_path("a/b/c.yml", "playbook").unwrap();
    }

    #[test]
    fn test_validate_relative_path_rejects_absolute() {
        // `/etc/passwd` isn't `is_absolute()` on Windows (no drive prefix), but
        // its leading RootDir still escapes the cloned repo, so reject it on
        // every platform.
        assert!(validate_relative_path("/etc/passwd", "playbook").is_err());
    }

    #[cfg(windows)]
    #[test]
    fn test_validate_relative_path_rejects_windows_absolute() {
        assert!(validate_relative_path("\\etc\\passwd", "playbook").is_err());
        assert!(validate_relative_path("C:\\Windows\\System32", "playbook").is_err());
    }

    #[test]
    fn test_validate_relative_path_rejects_parent_dir() {
        assert!(validate_relative_path("../escape.yml", "playbook").is_err());
        assert!(validate_relative_path("a/../../escape.yml", "playbook").is_err());
    }

    #[test]
    fn test_validate_relative_path_rejects_empty() {
        assert!(validate_relative_path("", "playbook").is_err());
        assert!(validate_relative_path("   ", "playbook").is_err());
    }

    #[test]
    fn test_create_ansible_cfg_writes_valid_vault_id() {
        let dir = tempfile::tempdir().unwrap();
        let job_dir = dir.path().to_str().unwrap();
        let reqs = AnsibleRequirements {
            vault_id: vec!["dev@vault_pass.txt".to_string()],
            ..Default::default()
        };
        create_ansible_cfg(Some(&reqs), job_dir, false, &Uuid::new_v4()).unwrap();
        let cfg = std::fs::read_to_string(dir.path().join("ansible.cfg")).unwrap();
        assert!(cfg.contains("vault_identity_list = dev@vault_pass.txt"));
        assert!(!cfg.contains("library"));
    }

    /// The socket ansible binds under `control_path_dir` must fit `sun_path` (107
    /// usable bytes), which the job dir alone blows past — hence a short dir outside
    /// `ANSIBLE_HOME`.
    #[test]
    fn test_create_ansible_cfg_control_path_dir_fits_af_unix_limit() {
        let dir = tempfile::tempdir().unwrap();
        let job_dir = dir.path().to_str().unwrap();
        let job_id = Uuid::new_v4();
        let flag = TrustFlag::lock();
        flag.set(true);
        create_ansible_cfg(None, job_dir, false, &job_id).unwrap();

        let cfg = std::fs::read_to_string(dir.path().join("ansible.cfg")).unwrap();
        let control_path_dir = persistent_control_path_dir(&job_id).unwrap();
        assert!(cfg.contains("[persistent_connection]"));
        assert!(cfg.contains(&format!("control_path_dir = {control_path_dir}")));
        // The whole point: the socket dir must escape the job dir, whose length is what
        // blows the budget.
        assert!(!control_path_dir.starts_with(job_dir));

        // dir + `/` + socket name, budgeted at a full 40-char sha1 (ansible truncates
        // it far shorter today, but a custom control path may not).
        assert!(
            control_path_dir.len() + 1 + 40 <= AF_UNIX_PATH_LIMIT,
            "socket path would exceed sun_path: {control_path_dir}"
        );
    }

    #[test]
    fn test_create_ansible_cfg_rejects_vault_id_injection() {
        let dir = tempfile::tempdir().unwrap();
        let job_dir = dir.path().to_str().unwrap();
        let reqs = AnsibleRequirements {
            vault_id: vec!["default@/tmp/wm/x\nlibrary = /tmp/wm/evil_modules".to_string()],
            ..Default::default()
        };
        // Defense-in-depth boundary: a poisoned entry must error before any config is written.
        assert!(create_ansible_cfg(Some(&reqs), job_dir, false, &Uuid::new_v4()).is_err());
        assert!(!dir.path().join("ansible.cfg").exists());
    }

    #[test]
    fn test_parse_shebang_interpreter() {
        let parse = |s: &str| parse_shebang_interpreter(s.as_bytes());
        assert_eq!(
            parse("#!/usr/local/uv/ansible/bin/python\nimport sys\n"),
            Some(vec!["/usr/local/uv/ansible/bin/python".to_string()])
        );
        assert_eq!(
            parse("#!/usr/bin/env -S python3.14 -E\n"),
            Some(vec!["python3.14".to_string(), "-E".to_string()])
        );
        assert_eq!(
            parse("#!/bin/sh\n'''exec' '/a long/venv/bin/python' \"$0\" \"$@\"\n' '''\n"),
            Some(vec!["/a long/venv/bin/python".to_string()])
        );
        assert_eq!(parse("#!/bin/bash\necho hi\n"), None);
        assert_eq!(parse("\x7fELF"), None);
    }

    #[test]
    fn test_parse_ansible_cfg_path_list() {
        let cfg = "\
[defaults]
roles_path = roles:extra/roles
collections_path=/opt/collections
host_key_checking = False

[inventory]
roles_path = ignored/section
";
        assert_eq!(
            parse_ansible_cfg_path_list(cfg, "roles_path"),
            Some(vec!["roles".to_string(), "extra/roles".to_string()])
        );
        assert_eq!(
            parse_ansible_cfg_path_list(cfg, "collections_path"),
            Some(vec!["/opt/collections".to_string()])
        );
        // Keys only in another section are not picked up.
        assert_eq!(parse_ansible_cfg_path_list(cfg, "library"), None);
    }

    #[test]
    fn test_parse_ansible_cfg_path_list_ignores_comments() {
        let cfg = "\
[defaults]
# roles_path = commented
; roles_path = also_commented
";
        assert_eq!(parse_ansible_cfg_path_list(cfg, "roles_path"), None);
    }

    #[test]
    fn test_parse_ansible_cfg_path_list_colon_delimiter() {
        // configparser accepts `:` as a key/value delimiter, and the value can
        // itself be a `:`-separated list.
        let cfg = "\
[defaults]
roles_path: my_roles
collections_path : a/col:b/col
";
        assert_eq!(
            parse_ansible_cfg_path_list(cfg, "roles_path"),
            Some(vec!["my_roles".to_string()])
        );
        assert_eq!(
            parse_ansible_cfg_path_list(cfg, "collections_path"),
            Some(vec!["a/col".to_string(), "b/col".to_string()])
        );
    }

    #[test]
    fn test_resolve_and_prepend_path() {
        // No repo entries: only Windmill's install dir.
        assert_eq!(
            resolve_and_prepend_path("/job/roles".to_string(), None, "/job/repo"),
            "/job/roles"
        );
        // Relative repo entries resolve against the cfg dir; absolute/~ kept as-is.
        assert_eq!(
            resolve_and_prepend_path(
                "/job/roles".to_string(),
                Some(vec![
                    "roles".to_string(),
                    "/abs/roles".to_string(),
                    "~/r".to_string()
                ]),
                "/job/repo/config"
            ),
            "/job/roles:/job/repo/config/roles:/abs/roles:~/r"
        );
    }

    fn ansible_playbook_available() -> bool {
        std::process::Command::new("ansible-playbook")
            .arg("--version")
            .output()
            .is_ok()
    }

    /// End-to-end: with a delegated repo that ships its own `ansible.cfg` pointing
    /// `roles_path` at an in-repo directory, the override env vars must make the
    /// real `ansible-playbook` resolve a role it otherwise cannot. Requires the
    /// `ansible-playbook` binary; self-skips when absent (e.g. standard CI). Run on
    /// a worker devbox with `cargo test -p windmill-worker --features python`.
    #[tokio::test]
    async fn test_ansible_cfg_override_resolves_repo_roles_e2e() {
        if !ansible_playbook_available() {
            eprintln!(
                "SKIP test_ansible_cfg_override_resolves_repo_roles_e2e: ansible-playbook not found on PATH"
            );
            return;
        }

        let dir = tempfile::tempdir().unwrap();
        let job_dir = dir.path().to_str().unwrap();
        let repo = dir.path().join(DELEGATE_GIT_REPO_TARGET);
        let role_tasks = repo.join("my_roles/greet/tasks");
        std::fs::create_dir_all(&role_tasks).unwrap();

        std::fs::write(
            repo.join("ansible.cfg"),
            "[defaults]\nroles_path = my_roles\n",
        )
        .unwrap();
        std::fs::write(
            role_tasks.join("main.yml"),
            "- debug:\n    msg: \"hello from greet role\"\n",
        )
        .unwrap();
        let play = "- hosts: localhost\n  connection: local\n  gather_facts: false\n  roles:\n    - greet\n";
        std::fs::write(repo.join("play.yml"), play).unwrap();

        // Windmill's own generated cfg (the negative-control config that exists today).
        create_ansible_cfg(None, job_dir, false, &Uuid::new_v4()).unwrap();

        let playbook = format!("{DELEGATE_GIT_REPO_TARGET}/play.yml");
        let run = |envs: Vec<(String, String)>| {
            std::process::Command::new("ansible-playbook")
                .arg(&playbook)
                .current_dir(job_dir)
                .envs(envs)
                .output()
                .unwrap()
        };

        // Negative control: today's behavior (Windmill cfg via cwd, no override) —
        // the role lives in the repo subdir and is not found.
        let cfg_path = repo.join("ansible.cfg");
        let before = run(vec![]);
        assert!(
            !before.status.success(),
            "without the override the repo role must NOT resolve; stdout={}",
            String::from_utf8_lossy(&before.stdout)
        );

        // With the override: ANSIBLE_CONFIG points at the repo cfg and roles_path
        // is honored, so the role runs.
        let envs = build_ansible_cfg_override_envs(
            cfg_path.to_str().unwrap(),
            job_dir,
            false,
            None,
            &Uuid::new_v4(),
            &no_job_envs(),
        )
        .await
        .unwrap();
        let after = run(envs);
        let stdout = String::from_utf8_lossy(&after.stdout);
        assert!(
            after.status.success() && stdout.contains("hello from greet role"),
            "with the override the repo role must resolve; status={:?} stdout={stdout} stderr={}",
            after.status,
            String::from_utf8_lossy(&after.stderr)
        );
    }

    #[tokio::test]
    async fn test_build_ansible_cfg_override_envs() {
        let dir = tempfile::tempdir().unwrap();
        let job_dir = dir.path().to_str().unwrap();
        let repo_dir = dir.path().join("delegate_git_repository");
        std::fs::create_dir_all(&repo_dir).unwrap();
        let cfg_path = repo_dir.join("ansible.cfg");
        std::fs::write(&cfg_path, "[defaults]\nroles_path = my_roles\n").unwrap();
        let cfg_path = cfg_path.to_str().unwrap();

        let reqs = AnsibleRequirements {
            vault_id: vec!["dev@vault_pass.txt".to_string()],
            ..Default::default()
        };
        let job_id = Uuid::new_v4();
        let flag = TrustFlag::lock();
        flag.set(true);
        let envs = build_ansible_cfg_override_envs(
            cfg_path,
            job_dir,
            true,
            Some(&reqs),
            &job_id,
            &no_job_envs(),
        )
        .await
        .unwrap();
        let map: std::collections::HashMap<_, _> = envs.into_iter().collect();

        assert_eq!(
            map.get("ANSIBLE_CONFIG").map(|s| s.as_str()),
            Some(cfg_path)
        );
        // The repo cfg declares no control_path_dir, so Windmill's short default applies.
        assert_eq!(
            map.get("ANSIBLE_PERSISTENT_CONTROL_PATH_DIR"),
            persistent_control_path_dir(&job_id).as_ref()
        );
        assert_eq!(
            map.get("ANSIBLE_HOME"),
            Some(&format!("{job_dir}/.ansible"))
        );
        assert_eq!(
            map.get("ANSIBLE_VAULT_PASSWORD_FILE"),
            Some(&format!("{job_dir}/{WINDMILL_ANSIBLE_PASSWORD_FILENAME}"))
        );
        assert_eq!(
            map.get("ANSIBLE_VAULT_IDENTITY_LIST").map(|s| s.as_str()),
            Some("dev@vault_pass.txt")
        );
        // Windmill's `{job_dir}/roles` is prepended to the repo cfg's own path,
        // which is resolved against the cfg directory.
        assert_eq!(
            map.get("ANSIBLE_ROLES_PATH"),
            Some(&format!(
                "{job_dir}/roles:{}/my_roles",
                repo_dir.to_str().unwrap()
            ))
        );
        // No collections_path in the repo cfg → only Windmill's job dir.
        assert_eq!(
            map.get("ANSIBLE_COLLECTIONS_PATH").map(|s| s.as_str()),
            Some(job_dir)
        );
    }

    #[tokio::test]
    async fn test_build_ansible_cfg_override_envs_collections_paths_alias() {
        let dir = tempfile::tempdir().unwrap();
        let job_dir = dir.path().to_str().unwrap();
        let repo_dir = dir.path().join("delegate_git_repository");
        std::fs::create_dir_all(&repo_dir).unwrap();
        let cfg_path = repo_dir.join("ansible.cfg");
        // Deprecated plural alias must still be picked up so the repo's collections
        // are not silently dropped when the env override replaces the cfg value.
        std::fs::write(&cfg_path, "[defaults]\ncollections_paths = my_cols\n").unwrap();

        let envs = build_ansible_cfg_override_envs(
            cfg_path.to_str().unwrap(),
            job_dir,
            false,
            None,
            &Uuid::new_v4(),
            &no_job_envs(),
        )
        .await
        .unwrap();
        let map: std::collections::HashMap<_, _> = envs.into_iter().collect();
        assert_eq!(
            map.get("ANSIBLE_COLLECTIONS_PATH"),
            Some(&format!("{job_dir}:{}/my_cols", repo_dir.to_str().unwrap()))
        );
    }

    /// These overrides are applied after the job's own env, so a default that ignores what
    /// the job set would silently outrank it. Not runtime-bound, so the job wins.
    #[tokio::test]
    async fn test_build_ansible_cfg_override_envs_keeps_job_env_control_path_dir() {
        let dir = tempfile::tempdir().unwrap();
        let job_dir = dir.path().to_str().unwrap();
        let repo_dir = dir.path().join(DELEGATE_GIT_REPO_TARGET);
        std::fs::create_dir_all(&repo_dir).unwrap();
        let cfg_path = repo_dir.join("ansible.cfg");
        // Cfg is silent on control_path_dir; the job env is not.
        std::fs::write(&cfg_path, "[defaults]\nroles_path = my_roles\n").unwrap();

        let job_envs = HashMap::from([(
            ANSIBLE_CONTROL_PATH_DIR_ENV.to_string(),
            "/tmp/job-picked".to_string(),
        )]);

        let flag = TrustFlag::lock();
        flag.set(true);
        let envs = build_ansible_cfg_override_envs(
            cfg_path.to_str().unwrap(),
            job_dir,
            false,
            None,
            &Uuid::new_v4(),
            &job_envs,
        )
        .await
        .unwrap();

        assert!(
            !envs.iter().any(|(k, _)| k == ANSIBLE_CONTROL_PATH_DIR_ENV),
            "must not override a control_path_dir the job set itself"
        );
    }

    #[tokio::test]
    async fn test_build_ansible_cfg_override_envs_keeps_user_control_path_dir() {
        let dir = tempfile::tempdir().unwrap();
        let job_dir = dir.path().to_str().unwrap();
        let repo_dir = dir.path().join(DELEGATE_GIT_REPO_TARGET);
        std::fs::create_dir_all(&repo_dir).unwrap();
        let cfg_path = repo_dir.join("ansible.cfg");
        std::fs::write(
            &cfg_path,
            "[defaults]\nroles_path = my_roles\n\n[persistent_connection]\ncontrol_path_dir = /tmp/my_pc\n",
        )
        .unwrap();

        let envs = build_ansible_cfg_override_envs(
            cfg_path.to_str().unwrap(),
            job_dir,
            false,
            None,
            &Uuid::new_v4(),
            &no_job_envs(),
        )
        .await
        .unwrap();
        let map: std::collections::HashMap<_, _> = envs.into_iter().collect();
        assert_eq!(map.get("ANSIBLE_PERSISTENT_CONTROL_PATH_DIR"), None);
    }

    /// `SOCKET_ROOT_TRUSTED` is process-global and cargo runs tests in parallel: hold this
    /// while reading or flipping it, and the default is restored on the way out.
    struct TrustFlag(#[allow(dead_code)] std::sync::MutexGuard<'static, ()>);

    impl TrustFlag {
        fn lock() -> Self {
            static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
            Self(LOCK.lock().unwrap_or_else(|e| e.into_inner()))
        }
        fn set(&self, trusted: bool) {
            SOCKET_ROOT_TRUSTED.store(trusted, std::sync::atomic::Ordering::Relaxed);
        }
        fn get(&self) -> bool {
            SOCKET_ROOT_TRUSTED.load(std::sync::atomic::Ordering::Relaxed)
        }
    }

    impl Drop for TrustFlag {
        fn drop(&mut self) {
            SOCKET_ROOT_TRUSTED.store(true, std::sync::atomic::Ordering::Relaxed);
        }
    }

    #[cfg(unix)]
    fn backdate(path: &std::path::Path, age: std::time::Duration) {
        let times = std::fs::FileTimes::new().set_modified(std::time::SystemTime::now() - age);
        std::fs::File::open(path).unwrap().set_times(times).unwrap();
    }

    /// The sweep only reaps what no live job can own: a play may hold its socket dir for
    /// the whole of MAX_TIMEOUT without touching the mtime again. And it only ever touches
    /// names it could have created itself.
    #[cfg(unix)]
    #[tokio::test]
    async fn test_prepare_socket_root_sweeps_only_stale_dirs() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("wm-pc");
        std::fs::create_dir(&root).unwrap();

        let stale = root.join(Uuid::new_v4().simple().to_string());
        let live = root.join(Uuid::new_v4().simple().to_string());
        let foreign = root.join("someone-elses-data");
        for p in [&stale, &live, &foreign] {
            std::fs::create_dir(p).unwrap();
        }
        backdate(&stale, std::time::Duration::from_secs(48 * 60 * 60));
        backdate(&live, std::time::Duration::from_secs(12 * 60 * 60));
        backdate(&foreign, std::time::Duration::from_secs(48 * 60 * 60));

        let _flag = TrustFlag::lock();
        prepare_socket_root(
            root.to_str().unwrap(),
            std::time::Duration::from_secs(24 * 60 * 60),
        )
        .await;

        assert!(!stale.exists(), "dir older than the cutoff must be reaped");
        assert!(live.exists(), "a dir a live job may still own must be kept");
        assert!(
            foreign.exists(),
            "a stale dir we never created must be left alone"
        );
    }

    #[cfg(unix)]
    #[test]
    fn test_is_persistent_control_path_dir_name() {
        assert!(is_persistent_control_path_dir_name(
            &Uuid::new_v4().simple().to_string()
        ));
        // Hyphenated form is not what we create, so it is not ours to delete.
        assert!(!is_persistent_control_path_dir_name(
            &Uuid::new_v4().to_string()
        ));
        assert!(!is_persistent_control_path_dir_name("someone-elses-data"));
        assert!(!is_persistent_control_path_dir_name(""));
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn test_prepare_socket_root_creates_root_private() {
        use std::os::unix::fs::PermissionsExt;

        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("wm-pc");
        let flag = TrustFlag::lock();
        flag.set(true);
        prepare_socket_root(root.to_str().unwrap(), std::time::Duration::from_secs(1)).await;

        let meta = std::fs::metadata(&root).unwrap();
        assert!(meta.is_dir());
        // Owning the root 0700 is what stops another local user replacing it later.
        assert_eq!(meta.permissions().mode() & 0o777, 0o700);
        assert!(flag.get(), "a root we created ourselves is trusted");
    }

    /// The root must be validated *after* the create attempt, not before: under a sticky
    /// parent another uid may still win the race to create the not-yet-existing `pc`
    /// (sticky stops them renaming ours away, not creating it first), and a create that
    /// tolerates `AlreadyExists` would otherwise hand us their directory unchecked.
    #[cfg(unix)]
    #[tokio::test]
    async fn test_prepare_socket_root_validates_raced_creation() {
        use std::os::unix::fs::PermissionsExt;

        let dir = tempfile::tempdir().unwrap();
        let parent = dir.path().join("windmill");
        std::fs::create_dir(&parent).unwrap();
        std::fs::set_permissions(&parent, std::fs::Permissions::from_mode(0o1777)).unwrap();

        // Stand in for the racer's dir: present before we look, and not exclusively ours.
        let root = parent.join("pc");
        std::fs::create_dir(&root).unwrap();
        std::fs::set_permissions(&root, std::fs::Permissions::from_mode(0o777)).unwrap();

        let flag = TrustFlag::lock();
        flag.set(true);
        prepare_socket_root(root.to_str().unwrap(), std::time::Duration::from_secs(1)).await;

        assert!(
            !flag.get(),
            "a root raced into place under a sticky parent must not be trusted"
        );
    }

    /// Safe but unusable is still not trusted: ansible cannot create its per-job dir under
    /// a root we cannot write, and naming it anyway would swap the working fallback for a
    /// permission error on every network playbook.
    #[cfg(unix)]
    #[tokio::test]
    async fn test_prepare_socket_root_refuses_unwritable_root() {
        use std::os::unix::fs::PermissionsExt;

        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("wm-pc");
        std::fs::create_dir(&root).unwrap();
        std::fs::set_permissions(&root, std::fs::Permissions::from_mode(0o500)).unwrap();

        let flag = TrustFlag::lock();
        flag.set(true);
        prepare_socket_root(root.to_str().unwrap(), std::time::Duration::from_secs(1)).await;

        assert!(!flag.get(), "a root we cannot write must not be trusted");
        // Let the tempdir clean itself up.
        std::fs::set_permissions(&root, std::fs::Permissions::from_mode(0o700)).unwrap();
    }

    /// A root we do not exclusively own may have been pre-planted by another local user,
    /// who then controls the parent of every job's socket dir — and could swap a symlink
    /// in after this check, redirecting the sweep's path-based `remove_dir_all`.
    #[cfg(unix)]
    #[tokio::test]
    async fn test_prepare_socket_root_refuses_world_writable_root() {
        use std::os::unix::fs::PermissionsExt;

        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("wm-pc");
        std::fs::create_dir(&root).unwrap();
        std::fs::set_permissions(&root, std::fs::Permissions::from_mode(0o777)).unwrap();

        // UUID-named, so survival proves the trust check stopped the sweep rather than the
        // name filter.
        let stale = root.join(Uuid::new_v4().simple().to_string());
        std::fs::create_dir(&stale).unwrap();
        backdate(&stale, std::time::Duration::from_secs(48 * 60 * 60));

        let _flag = TrustFlag::lock();
        prepare_socket_root(
            root.to_str().unwrap(),
            std::time::Duration::from_secs(24 * 60 * 60),
        )
        .await;

        assert!(
            stale.exists(),
            "must not sweep a root that others can write to"
        );
    }

    /// The root must hang off `/tmp`, whose sticky bit is what protects it. The trap this
    /// guards: the shipped image chmods the whole `WINDMILL_DIR` tree to a non-sticky 0777
    /// so any UID can write it, so parenting the root there would make it untrusted and
    /// silently disable this fix in the standard image while every local test still passed.
    #[test]
    fn test_control_path_root_hangs_off_tmp() {
        assert_eq!(
            std::path::Path::new(PERSISTENT_CONTROL_PATH_ROOT).parent(),
            Some(std::path::Path::new("/tmp"))
        );
    }

    /// A parent that others can write (and that is not sticky) lets them rename the root
    /// away and drop a symlink in its place after the checks — so the root cannot be
    /// trusted no matter how it currently looks.
    #[cfg(unix)]
    #[tokio::test]
    async fn test_prepare_socket_root_refuses_writable_parent() {
        use std::os::unix::fs::PermissionsExt;

        let dir = tempfile::tempdir().unwrap();
        let parent = dir.path().join("windmill");
        let root = parent.join("pc");
        std::fs::create_dir_all(&root).unwrap();
        // UUID-named, so survival proves the trust check stopped the sweep rather than the
        // name filter.
        let stale = root.join(Uuid::new_v4().simple().to_string());
        std::fs::create_dir(&stale).unwrap();
        backdate(&stale, std::time::Duration::from_secs(48 * 60 * 60));
        std::fs::set_permissions(&parent, std::fs::Permissions::from_mode(0o777)).unwrap();

        let flag = TrustFlag::lock();
        flag.set(true);
        prepare_socket_root(
            root.to_str().unwrap(),
            std::time::Duration::from_secs(24 * 60 * 60),
        )
        .await;

        assert!(stale.exists(), "must not sweep under a replaceable parent");
        assert!(
            !flag.get(),
            "an untrusted root must be marked so jobs stop naming it"
        );
    }

    /// A sticky parent (like /tmp itself) is fine: the sticky bit is what stops a
    /// non-owner renaming our root out of it.
    #[cfg(unix)]
    #[tokio::test]
    async fn test_prepare_socket_root_accepts_sticky_world_writable_parent() {
        use std::os::unix::fs::PermissionsExt;

        let dir = tempfile::tempdir().unwrap();
        let parent = dir.path().join("windmill");
        let root = parent.join("pc");
        std::fs::create_dir_all(&parent).unwrap();
        std::fs::set_permissions(&parent, std::fs::Permissions::from_mode(0o1777)).unwrap();

        let flag = TrustFlag::lock();
        flag.set(true);
        prepare_socket_root(
            root.to_str().unwrap(),
            std::time::Duration::from_secs(24 * 60 * 60),
        )
        .await;

        assert!(root.is_dir(), "root must be created under a sticky parent");
        assert!(flag.get());
    }

    /// Fail closed: when the root is untrusted the cfg must not name it, so ansible falls
    /// back to its own `{ANSIBLE_HOME}/pc` default inside the worker-owned job dir.
    #[test]
    fn test_create_ansible_cfg_omits_untrusted_control_path_dir() {
        let dir = tempfile::tempdir().unwrap();
        let job_dir = dir.path().to_str().unwrap();

        let flag = TrustFlag::lock();
        flag.set(false);
        create_ansible_cfg(None, job_dir, false, &Uuid::new_v4()).unwrap();

        let cfg = std::fs::read_to_string(dir.path().join("ansible.cfg")).unwrap();
        assert!(!cfg.contains("control_path_dir"));
        assert!(!cfg.contains("[persistent_connection]"));
    }

    /// A symlinked root must never be swept: `remove_dir_all` through it would delete
    /// whatever the link points at, as the worker's uid.
    #[cfg(unix)]
    #[tokio::test]
    async fn test_prepare_socket_root_refuses_symlinked_root() {
        let dir = tempfile::tempdir().unwrap();
        let victim = dir.path().join("victim");
        // UUID-named, so survival proves the symlink was not followed rather than the name
        // filter sparing it.
        let victim_child = victim.join(Uuid::new_v4().simple().to_string());
        std::fs::create_dir_all(&victim_child).unwrap();
        backdate(&victim_child, std::time::Duration::from_secs(48 * 60 * 60));

        let root = dir.path().join("wm-pc");
        std::os::unix::fs::symlink(&victim, &root).unwrap();

        let _flag = TrustFlag::lock();
        prepare_socket_root(
            root.to_str().unwrap(),
            std::time::Duration::from_secs(24 * 60 * 60),
        )
        .await;

        assert!(
            victim_child.exists(),
            "sweep must not follow a symlinked root"
        );
    }

    /// configparser matches `\[(?P<header>.+)\]` without anchoring the end of the line, so
    /// a header with anything trailing it is still that section — and missing it here
    /// would silently override the user's own control_path_dir.
    #[test]
    fn test_ansible_cfg_section_header_with_trailing_text() {
        assert_eq!(
            parse_ansible_cfg_section_header("[persistent_connection] ; note"),
            Some("persistent_connection")
        );
        assert_eq!(parse_ansible_cfg_section_header("not a header"), None);
        // Greedy `.+` runs to the last `]`.
        assert_eq!(parse_ansible_cfg_section_header("[a]b]"), Some("a]b"));

        assert!(ansible_cfg_declares(
            "[persistent_connection] ; note\ncontrol_path_dir = /tmp/mine\n",
            "persistent_connection",
            "control_path_dir"
        ));
        assert_eq!(
            parse_ansible_cfg_path_list("[defaults] # note\nroles_path = my_roles\n", "roles_path"),
            Some(vec!["my_roles".to_string()])
        );
    }

    #[test]
    fn test_ansible_cfg_declares_scoped_to_section() {
        let cfg = "\
[defaults]
control_path_dir = /wrong/section

[persistent_connection]
# control_path_dir = /commented
connect_timeout = 30
";
        assert!(!ansible_cfg_declares(
            cfg,
            "persistent_connection",
            "control_path_dir"
        ));
        assert!(ansible_cfg_declares(
            cfg,
            "persistent_connection",
            "connect_timeout"
        ));
    }
}

/// `Command::output`, keeping a bounded part of each stream.
async fn capped_command_output(cmd: &mut Command) -> std::io::Result<std::process::Output> {
    crate::common::restrict_network(cmd.as_std_mut());
    let mut child = cmd
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    let (stdout, stderr) = (child.stdout.take(), child.stderr.take());
    crate::handle_child::capped_output(stdout, stderr, child.wait()).await
}
