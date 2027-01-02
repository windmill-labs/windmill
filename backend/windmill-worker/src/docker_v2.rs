//! Sandboxed container runtime: run a container as a sandboxed subprogram of the job.
//!
//! Unlike the legacy `# docker` (dind/daemon) path, this has no daemon and no Docker
//! API. It splits *pull* from *run*:
//!
//! 1. **pull/extract** (`crane`, no daemon/store/root): materialize the image's root
//!    filesystem into `{job_dir}/rootfs` and read its OCI config
//!    (Env/Cmd/Entrypoint/WorkingDir), via a digest-keyed rootfs cache.
//! 2. **run** (the job's own nsjail sandbox): execute the image command with the
//!    extracted rootfs bound in as the new root, so the container inherits exactly
//!    the job's confinement (filesystem mask, pid namespace, network, uid) and can't
//!    escape past what the job itself can reach.
//!
//! Selected by `# sandbox <image>` (a bare `# sandbox` keeps plain nsjail-bash;
//! `# docker` keeps the v1 daemon path). The script body runs inside the image via
//! `/bin/sh`; an empty body runs the image's ENTRYPOINT/CMD.

use std::collections::HashMap;
use std::process::Stdio;

use serde::Deserialize;
use serde_json::{json, value::RawValue};
use sqlx::types::Json;
use tokio::process::Command;

use windmill_common::{client::AuthedClient, scripts::ScriptLang};
use windmill_common::{
    error::Error,
    worker::{to_raw_value, write_file, Connection, CLOUD_HOSTED},
};

use windmill_queue::{append_logs, CanceledBy, MiniPulledJob};

use crate::{
    common::{
        build_args_map, get_reserved_variables, proto_str, raw_to_string, read_and_check_file,
        render_envars, resolve_nsjail_timeout, resolve_nsjail_tmp_mount_block, script_envars,
        start_child_process, OccupancyMetrics, DEV_CONF_NSJAIL,
    },
    get_run_proxy_envs,
    handle_child::{handle_child, run_future_with_polling_update_job_poller},
    nsjail_clone_newnet, DISABLE_NUSER, NSJAIL_AVAILABLE, NSJAIL_PATH, SANDBOX_IMAGE_CACHE_MAX_MB,
    SANDBOX_IMAGE_DEFAULT_REGISTRY, SANDBOX_IMAGE_MAX_SIZE_MB, SANDBOX_IMAGE_PULL_POLICY,
    SANDBOX_REGISTRY_AUTH,
};

const NSJAIL_CONFIG_RUN_DOCKER_CONTENT: &str = include_str!("../nsjail/run.docker.config.proto");
const NSJAIL_CONFIG_UNPACK_DOCKER_CONTENT: &str =
    include_str!("../nsjail/unpack.docker.config.proto");

/// Suffix of every cache file name. Bumped when the cached tar format changes, so entries
/// written by an older worker are fetched again instead of reused.
const CACHE_FORMAT: &str = "v2";

/// Worker env forwarded to crane: what it needs to reach a registry through the
/// instance's proxy and trust a private CA. Everything else is cleared.
const CRANE_FORWARDED_ENV: &[&str] = &[
    "HTTP_PROXY",
    "HTTPS_PROXY",
    "NO_PROXY",
    "http_proxy",
    "https_proxy",
    "no_proxy",
    "SSL_CERT_FILE",
    "SSL_CERT_DIR",
];

const DEFAULT_PATH: &str = "/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin";

lazy_static::lazy_static! {
    /// `crane` (google/go-containerregistry) — pulls + flattens an image to a rootfs
    /// without a daemon, store, root, or privileged container. We never *run* the
    /// image via crane (nsjail does the run), so a full container engine is overkill.
    pub static ref CRANE_PATH: String =
        std::env::var("CRANE_PATH").unwrap_or_else(|_| "crane".to_string());

    /// `linux/<arch>` for the worker, pinned on every crane call so multi-arch images
    /// resolve deterministically (and `crane manifest` returns a real manifest, not an
    /// index).
    static ref CRANE_PLATFORM: String = format!("linux/{}", match std::env::consts::ARCH {
        "x86_64" => "amd64",
        "aarch64" => "arm64",
        other => other,
    });

    /// Content-addressed cache of flattened rootfs tars, keyed by image digest. crane
    /// has no persistent store, so this is what gives cross-job dedup (and, since it's
    /// digest-keyed, automatic freshness when a moving tag changes).
    static ref ROOTFS_CACHE_DIR: String =
        format!("{}sandbox_rootfs", *windmill_common::worker::ROOT_CACHE_DIR);
}

/// Guards against overlapping cache-eviction passes across concurrent jobs.
static EVICTION_RUNNING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// `sandbox_image_pull_policy` instance setting. With the digest-keyed cache, `newer`
/// (default) re-resolves the digest each job (cheap manifest fetch) so moving tags
/// like `:latest` stay fresh while unchanged digests reuse the cache. `missing` skips
/// the registry when a digest is already cached for the ref; `never` only uses the
/// cache (errors if absent); `always` == `newer` here.
async fn pull_policy() -> String {
    let p = SANDBOX_IMAGE_PULL_POLICY.read().await.clone();
    match p.as_deref() {
        Some(p @ ("missing" | "newer" | "always" | "never")) => p.to_string(),
        _ => "newer".to_string(),
    }
}

/// Compressed image size limit when `sandbox_image_max_size_mb` is unset on the hosted cloud,
/// where workers are shared between tenants. Self-hosted instances have no limit unless set:
/// GPU and ML images are commonly larger.
const CLOUD_DEFAULT_IMAGE_MAX_SIZE_MB: u64 = 2048;

/// How much larger than its compressed size limit an image's exported rootfs may be.
const MAX_UNPACKED_RATIO: u64 = 5;

/// `sandbox_image_max_size_mb` instance setting: no limit when set to 0 or less, and when
/// unset, [`CLOUD_DEFAULT_IMAGE_MAX_SIZE_MB`] on the hosted cloud and no limit elsewhere.
async fn max_image_size_mb() -> u64 {
    match *SANDBOX_IMAGE_MAX_SIZE_MB.read().await {
        None if *CLOUD_HOSTED => CLOUD_DEFAULT_IMAGE_MAX_SIZE_MB,
        None => 0,
        Some(mb) => mb.max(0) as u64,
    }
}

/// Most bytes an exported rootfs tar may take on disk.
async fn max_exported_bytes() -> u64 {
    match max_image_size_mb().await {
        0 => u64::MAX,
        mb => mb
            .saturating_mul(MAX_UNPACKED_RATIO)
            .saturating_mul(1_000_000),
    }
}

/// `sandbox_image_cache_max_mb` instance setting; 0 (or unset/non-positive) = unbounded.
async fn image_cache_max_mb() -> u64 {
    SANDBOX_IMAGE_CACHE_MAX_MB.read().await.unwrap_or(0).max(0) as u64
}

/// A ref is registry-qualified if the component before the first `/` looks like a
/// host (contains `.` or `:`, or is `localhost`). Bare repos (`alpine`,
/// `alpine:latest`, `myorg/img`) are unqualified and resolve against docker.io —
/// or the configured default registry.
fn registry_qualified(image: &str) -> bool {
    match image.split_once('/') {
        None => false,
        Some((first, _)) => first.contains('.') || first.contains(':') || first == "localhost",
    }
}

/// Prepend the `sandbox_image_default_registry` instance setting to unqualified image
/// refs (fully-qualified refs are left untouched).
async fn resolve_image_ref(image: &str) -> String {
    let registry = SANDBOX_IMAGE_DEFAULT_REGISTRY.read().await.clone();
    match registry {
        Some(registry) if !registry.trim().is_empty() && !registry_qualified(image) => {
            format!("{}/{}", registry.trim().trim_end_matches('/'), image)
        }
        _ => image.to_string(),
    }
}

/// Accept only a plain `[registry/]repo[:tag][@digest]` reference: it is passed to crane as
/// an argument, so it must not start with `-` or contain anything a registry reference
/// cannot.
fn validate_image_ref(image: &str) -> Result<(), Error> {
    let valid = image.len() <= 512
        && image.starts_with(|c: char| c.is_ascii_alphanumeric())
        && image.chars().all(|c| {
            c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-' | ':' | '/' | '@' | '+')
        })
        && !image.contains("//")
        && !image.contains("..");
    if valid {
        Ok(())
    } else {
        Err(Error::ExecutionErr(format!(
            "`# sandbox {image}`: not a valid image reference"
        )))
    }
}

/// If the `sandbox_registry_auth` instance setting holds a docker `auth.json` blob,
/// write it to a per-job `DOCKER_CONFIG` dir (`{job_dir}/.docker/config.json`, 0600,
/// removed with the job), which crane gets as both `DOCKER_CONFIG` and `HOME`. (docker
/// `config.json` and podman `auth.json` share the `{"auths": {...}}` schema, so the same
/// blob works.) When unset, a self-hosted worker returns `None` and crane uses the worker's
/// own docker credentials; a cloud-hosted one, whose workers serve every workspace, still
/// returns an empty dir so they are never read.
async fn write_auth_dir(job_dir: &str) -> Result<Option<String>, Error> {
    let auth = SANDBOX_REGISTRY_AUTH.read().await.clone();
    let auth = auth.filter(|a| !a.trim().is_empty());
    if auth.is_none() && !*CLOUD_HOSTED {
        return Ok(None);
    }
    let dir = format!("{job_dir}/.docker");
    tokio::fs::create_dir_all(&dir).await?;
    let Some(auth) = auth else {
        return Ok(Some(dir));
    };
    let path = format!("{dir}/config.json");
    // Create 0600 from the start (registry credentials) — no world-readable window.
    #[cfg(unix)]
    {
        use tokio::io::AsyncWriteExt;
        let mut f = tokio::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(&path)
            .await?;
        f.write_all(auth.as_bytes()).await?;
    }
    #[cfg(not(unix))]
    tokio::fs::write(&path, auth).await?;
    Ok(Some(dir))
}

/// The subset of an image's OCI config we apply to the run.
#[derive(Deserialize, Default, Debug)]
struct OciConfig {
    #[serde(default, rename = "Env")]
    env: Option<Vec<String>>,
    #[serde(default, rename = "Cmd")]
    cmd: Option<Vec<String>>,
    #[serde(default, rename = "Entrypoint")]
    entrypoint: Option<Vec<String>>,
    #[serde(default, rename = "WorkingDir")]
    working_dir: Option<String>,
}

/// Why `./result.json` can't be collected, phrased for the job log.
const UNVERIFIABLE_DST: &str =
    "it cannot be proven to resolve inside the container root (a `..` component, or a \
    symlink in the image rootfs)";
const SHADOWED_DST: &str =
    "it is under /tmp, /proc, /dev or /sys, which are mounted over the result file";

/// In-jail destination for the `./result.json` bind — `{working_dir}/result.json` — or the
/// reason the image's `WorkingDir` makes it uncollectable.
///
/// nsjail resolves a mount destination against its temporary root *before* pivot_root,
/// with ordinary path resolution, and then creates it. A destination that walks out of
/// that root therefore has nsjail create — and mount over — a path on the *host*, as the
/// worker user. The profile places this mount directly after the rootfs binds and before
/// every other mount, so the extracted rootfs is the only thing that can steer the
/// resolution, and this walks the whole destination against it on the host:
///
/// - relative components (`..`) are rejected outright — they escape a fresh tmpfs too;
/// - `/tmp`, `/proc`, `/dev` and `/sys` are mounted *after* this one (or aren't writable),
///   so a destination under them would be shadowed rather than collected — rejected so
///   the job says so instead of silently dropping the result;
/// - every remaining component, **including the final `result.json`**, must exist as a
///   non-symlink or not exist at all. The first absent component ends the walk: nsjail
///   creates the rest as real directories under a parent already proven non-symlink.
///   Any other error (an unreadable mode-000 directory the jail's uid 0 could still
///   traverse) is treated as unsafe.
///
/// Nothing mutates the rootfs between this walk and the mount — extraction is finished and
/// the container has not started — so there is no window to swap a component.
async fn result_mount_dst(job_dir: &str, working_dir: &str) -> Result<String, &'static str> {
    if !working_dir.starts_with('/') {
        return Err(UNVERIFIABLE_DST);
    }
    let mut components = Vec::new();
    for c in working_dir.split('/') {
        match c {
            "" | "." => continue,
            ".." => return Err(UNVERIFIABLE_DST),
            _ => components.push(c),
        }
    }
    if matches!(
        components.first(),
        Some(&"tmp") | Some(&"proc") | Some(&"dev") | Some(&"sys")
    ) {
        return Err(SHADOWED_DST);
    }
    components.push("result.json");

    if !rootfs_path_is_plain(job_dir, &components).await {
        return Err(UNVERIFIABLE_DST);
    }
    Ok(format!("/{}", components.join("/")))
}

/// Whether the in-jail path `/{components}` resolves inside the extracted rootfs: every
/// component, the last included, exists as a non-symlink or not at all. The first absent
/// component ends the walk, since nsjail creates the rest as real directories under a parent
/// already proven non-symlink. Any other error is treated as unsafe.
///
/// Every mount whose destination lies in the image's tree goes through this (see
/// [`result_mount_dst`] for why): nothing mutates the rootfs between the walk and the mounts.
async fn rootfs_path_is_plain(job_dir: &str, components: &[&str]) -> bool {
    let mut path = std::path::PathBuf::from(format!("{job_dir}/rootfs"));
    for c in components {
        path.push(c);
        match tokio::fs::symlink_metadata(&path).await {
            Ok(m) if m.is_symlink() => return false,
            Ok(_) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => break,
            Err(_) => return false,
        }
    }
    true
}

/// The host's `/etc/resolv.conf` and `/etc/hosts`, layered over the image's `/etc` so name
/// resolution works on the job's network. A file the image makes a link, or places under a
/// linked `/etc`, is left as the image has it.
async fn render_etc_mounts(job_dir: &str) -> String {
    let mut block = String::new();
    for file in ["resolv.conf", "hosts"] {
        if rootfs_path_is_plain(job_dir, &["etc", file]).await {
            let path = proto_str(&format!("/etc/{file}"));
            block.push_str(&format!(
                "mount {{\n  src: {path}\n  dst: {path}\n  is_bind: true\n  mandatory: false\n}}\n"
            ));
        }
    }
    block
}

/// Refuses a mount (a volume, a binary) whose destination the image's tree would steer: they
/// are placed after the rootfs binds, so each is walked like [`result_mount_dst`]'s.
///
/// Reads the mounts nsjail is given, never the script's annotations again: a second reading
/// that differs from the first would leave a mount unchecked.
async fn check_mount_destinations(job_dir: &str, mounts: &str) -> Result<(), Error> {
    let destinations: Vec<&str> = mounts
        .lines()
        .filter_map(|l| l.trim().strip_prefix("dst:"))
        .map(str::trim)
        .collect();
    if destinations.len() != mounts.matches("mount {").count() {
        return Err(Error::internal_err(
            "could not read the destinations of the job's mounts".to_string(),
        ));
    }
    for quoted in destinations {
        let target = quoted.trim_matches('"');
        let components: Vec<&str> = target
            .split('/')
            .filter(|c| !c.is_empty() && *c != ".")
            .collect();
        let has_parent = components.contains(&"..");
        // `/tmp` is the jail's own and never comes from the image.
        if components.first() == Some(&"tmp") && !has_parent {
            continue;
        }
        // An escaped character would make the path walked here another one than nsjail's.
        if has_parent
            || target.contains('\\')
            || !rootfs_path_is_plain(job_dir, &components).await
        {
            return Err(Error::ExecutionErr(format!(
                "'{target}' cannot be mounted in this image: a component of it is a symlink in \
                 the image, or has a special character"
            )));
        }
    }
    Ok(())
}

/// Render the nsjail mount that exposes `{job_dir}/result.json` inside the container at
/// `dst`, i.e. the `./result.json` a bash script writes.
///
/// The host side deliberately sits *outside* `{job_dir}/rootfs`: the worker reads the
/// result from a path it created itself, never one the image could have planted as a
/// symlink to a host file. The container can't swap it either — unlinking a
/// bind-mount point fails.
fn render_result_mount(job_dir: &str, dst: &str) -> String {
    format!(
        "mount {{\n  src: {}\n  dst: {}\n  is_bind: true\n  rw: true\n  mandatory: false\n}}\n",
        proto_str(&format!("{job_dir}/result.json")),
        proto_str(dst),
    )
}

/// `crane <args>`. With a per-job auth dir, the environment is cleared down to PATH, the
/// proxy/CA variables, and that dir as `DOCKER_CONFIG` and `HOME`; without one, crane runs
/// with the worker's environment, so its docker config and credential helpers apply.
/// Callers end flags with `--` before the image reference.
fn crane_command(args: &[&str], auth_dir: Option<&str>) -> std::process::Command {
    let mut cmd = std::process::Command::new(CRANE_PATH.as_str());
    if let Some(auth_dir) = auth_dir {
        cmd.env_clear()
            .env(
                "PATH",
                std::env::var("PATH").unwrap_or_else(|_| DEFAULT_PATH.to_string()),
            )
            .env("HOME", auth_dir)
            .env("DOCKER_CONFIG", auth_dir)
            .envs(
                CRANE_FORWARDED_ENV
                    .iter()
                    .filter_map(|k| std::env::var(k).ok().map(|v| (*k, v))),
            );
    }
    cmd.args(args).stdin(Stdio::null());
    crate::common::restrict_network(&mut cmd);
    cmd
}

/// Most bytes read from the stdout or stderr of a `crane` call other than `export`: digests,
/// manifests and configs are a few KB.
const MAX_CRANE_OUTPUT_BYTES: u64 = 4 * 1024 * 1024;

/// Runs `crane`, killed if the caller's future is dropped (job cancelled or timed out).
async fn crane(args: &[&str], auth_dir: Option<&str>) -> Result<std::process::Output, Error> {
    use tokio::io::AsyncReadExt;
    let err = |e: std::io::Error| {
        Error::ExecutionErr(format!("failed to run crane {}: {e}", args.join(" ")))
    };
    let mut child = Command::from(crane_command(args, auth_dir))
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .map_err(err)?;
    let (mut stdout, mut stderr) = (Vec::new(), Vec::new());
    let mut out = child
        .stdout
        .take()
        .expect("piped stdout")
        .take(MAX_CRANE_OUTPUT_BYTES + 1);
    let mut errs = child
        .stderr
        .take()
        .expect("piped stderr")
        .take(MAX_CRANE_OUTPUT_BYTES);
    // Both pipes are read until crane exits: one left full blocks crane on its write, and the
    // other then never reaches its end. Stderr past the cap is discarded, stdout past it stops
    // crane.
    let read_out = async {
        let read = out.read_to_end(&mut stdout).await;
        if stdout.len() as u64 > MAX_CRANE_OUTPUT_BYTES {
            let _ = child.start_kill();
        }
        read
    };
    let read_err = async {
        errs.read_to_end(&mut stderr).await?;
        tokio::io::copy(&mut errs.into_inner(), &mut tokio::io::sink())
            .await
            .map(|_| ())
    };
    let (read_out, read_err) = tokio::join!(read_out, read_err);
    read_out.map_err(err)?;
    read_err.map_err(err)?;
    if stdout.len() as u64 > MAX_CRANE_OUTPUT_BYTES {
        let _ = child.wait().await;
        return Err(Error::ExecutionErr(format!(
            "crane {} printed more than {} MiB",
            args.first().unwrap_or(&""),
            MAX_CRANE_OUTPUT_BYTES / (1024 * 1024)
        )));
    }
    let status = child.wait().await.map_err(err)?;
    Ok(std::process::Output { status, stdout, stderr })
}

/// Path of a cache file for `digest` without its extension (`.tar`, `.json`, `.size`).
fn cache_stem(digest: &str) -> String {
    format!(
        "{}/{}.{CACHE_FORMAT}",
        *ROOTFS_CACHE_DIR,
        digest_key(digest)
    )
}

/// Rewrites a cache entry stored without the format suffix (a tar `crane export` wrote
/// unfiltered) into the current format, without a registry call: the tar goes through
/// [`copy_plain_entries`], the same filter a fresh export does, and its config and size
/// sidecars are copied. Returns whether the current entry now exists. The old files are
/// left for eviction, since a worker of an earlier version may share the cache.
async fn adopt_unversioned_cache_entry(digest: &str) -> bool {
    let old = format!("{}/{}", *ROOTFS_CACHE_DIR, digest_key(digest));
    let new = cache_stem(digest);
    let (old_tar, old_cfg) = (format!("{old}.tar"), format!("{old}.json"));
    if tokio::fs::metadata(&old_tar).await.is_err() || tokio::fs::metadata(&old_cfg).await.is_err()
    {
        return false;
    }
    let token = uuid::Uuid::new_v4().simple().to_string();
    let publish = |ext: &'static str| {
        let (src, dst) = (format!("{old}.{ext}"), format!("{new}.{ext}"));
        let tmp = format!("{dst}.tmp.{token}");
        async move {
            tokio::fs::copy(&src, &tmp).await?;
            tokio::fs::rename(&tmp, &dst).await
        }
    };
    let _ = publish("size").await;
    if let Err(e) = publish("json").await {
        tracing::warn!("sandbox image cache: cannot reuse the config of {digest}: {e}");
        return false;
    }
    let tar_tmp = format!("{new}.tar.tmp.{token}");
    let (src, tmp) = (old_tar.clone(), tar_tmp.clone());
    let filtered = tokio::task::spawn_blocking(move || {
        let src = std::fs::File::open(&src)?;
        let dst = std::fs::File::create(&tmp)?;
        copy_plain_entries(std::io::BufReader::new(src), std::io::BufWriter::new(dst))
    })
    .await
    .map_err(std::io::Error::other)
    .and_then(|r| r);
    let published = match filtered {
        Ok(_) => tokio::fs::rename(&tar_tmp, format!("{new}.tar")).await,
        Err(e) => Err(e),
    };
    match published {
        Ok(()) => {
            tracing::info!("sandbox image cache: reused the entry of {digest} from {old_tar}");
            true
        }
        Err(e) => {
            tracing::warn!("sandbox image cache: cannot reuse {old_tar}: {e}");
            let _ = tokio::fs::remove_file(&tar_tmp).await;
            false
        }
    }
}

/// `crane config` output: the image config (Env/Cmd/Entrypoint/WorkingDir) is nested
/// under the top-level `config` key.
#[derive(Deserialize, Default)]
struct CraneConfig {
    #[serde(default)]
    config: OciConfig,
}

/// Filesystem-safe cache key for a digest (`sha256:ab..` -> `sha256_ab..`).
fn digest_key(digest: &str) -> String {
    digest.replace([':', '/'], "_")
}

/// Filesystem-safe, collision-resistant key for an image ref (the ref->digest file).
fn ref_key(image: &str) -> String {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    image.hash(&mut h);
    let safe: String = image
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-') {
                c
            } else {
                '_'
            }
        })
        .collect();
    let safe = &safe[safe.len().saturating_sub(80)..];
    format!("{safe}_{:016x}", h.finish())
}

/// Resolve the image ref to a content digest, honoring the pull policy + a ref->digest
/// cache. `missing`/`never` reuse a cached digest without hitting the registry (`never`
/// errors if absent); `newer`/`always` always re-resolve via `crane digest`.
async fn resolve_digest(
    image: &str,
    policy: &str,
    auth_dir: Option<&str>,
) -> Result<String, Error> {
    let refs_dir = format!("{}/refs", *ROOTFS_CACHE_DIR);
    let ref_file = format!("{refs_dir}/{}", ref_key(image));

    if matches!(policy, "missing" | "never") {
        if let Ok(d) = tokio::fs::read_to_string(&ref_file).await {
            let d = d.trim().to_string();
            if !d.is_empty()
                && (tokio::fs::metadata(format!("{}.tar", cache_stem(&d)))
                    .await
                    .is_ok()
                    || adopt_unversioned_cache_entry(&d).await)
            {
                return Ok(d);
            }
        }
        if policy == "never" {
            return Err(Error::ExecutionErr(format!(
                "image {image} is not in the sandbox cache and SANDBOX_IMAGE_PULL_POLICY=never"
            )));
        }
    }

    let out = crane(
        &["digest", "--platform", &CRANE_PLATFORM, "--", image],
        auth_dir,
    )
    .await?;
    if !out.status.success() {
        return Err(Error::ExecutionErr(format!(
            "failed to resolve image {image}: {}",
            String::from_utf8_lossy(&out.stderr)
        )));
    }
    let digest = String::from_utf8_lossy(&out.stdout).trim().to_string();
    let _ = tokio::fs::create_dir_all(&refs_dir).await;
    // tmp+rename so a concurrent `missing`/`never` reader never sees a torn ref file.
    let ref_tmp = format!("{ref_file}.tmp.{}", digest_key(&digest));
    if tokio::fs::write(&ref_tmp, &digest).await.is_ok() {
        let _ = tokio::fs::rename(&ref_tmp, &ref_file).await;
    }
    Ok(digest)
}

/// Pull (if not cached) and unpack `image` into `{job_dir}/rootfs`, returning its OCI
/// config. Uses `crane export`/`config` (no daemon/store/root) with a content-addressed
/// rootfs+config cache keyed by digest for cross-job dedup.
async fn extract_image(image: &str, job_dir: &str) -> Result<OciConfig, Error> {
    let rootfs = format!("{job_dir}/rootfs");
    tokio::fs::create_dir_all(&rootfs).await?;
    tokio::fs::create_dir_all(&*ROOTFS_CACHE_DIR).await?;

    let auth_dir = write_auth_dir(job_dir).await?;
    let auth = auth_dir.as_deref();
    let digest = resolve_digest(image, &pull_policy().await, auth).await?;
    // Pin every subsequent fetch to the resolved digest, not the (mutable) tag, so the
    // content can't diverge from the digest we cache under if the tag moves mid-fetch.
    let pinned = format!("{}@{digest}", image.split('@').next().unwrap_or(image));
    validate_image_ref(&pinned)?;
    let stem = cache_stem(&digest);
    let tar = format!("{stem}.tar");
    let cfg = format!("{stem}.json");
    let size_file = format!("{stem}.size");
    let token = std::path::Path::new(job_dir)
        .file_name()
        .map(|x| x.to_string_lossy().into_owned())
        .unwrap_or_default();

    // Enforce the size cap on EVERY job (not just cache misses), using a cached size so
    // a cache reuse needs no registry call — lowering the limit rejects cached images too.
    enforce_image_size_limit(&pinned, &size_file, auth).await?;

    // Materialize the flattened rootfs. The cache tar can be evicted concurrently, so up
    // to two attempts: hardlink the cache tar into the job dir (pins the inode against
    // eviction) before extracting; if it vanished first, re-fetch.
    let job_tar = format!("{job_dir}/rootfs.tar");
    for attempt in 0..2 {
        if tokio::fs::metadata(&tar).await.is_err() {
            fetch_into_cache(&pinned, &tar, &cfg, &token, auth).await?;
        }
        let config = read_oci_config(&cfg).await;
        let _ = tokio::fs::remove_file(&job_tar).await;
        // Stage the cache tar into the job dir so concurrent eviction can't unlink it out
        // from under `tar -xf`. Prefer a hardlink (free), but the cache volume and the job
        // dir are usually on *different* filesystems in the shipped deployments (the cache
        // is its own volume/PVC) — there `hard_link` returns EXDEV, so fall back to a copy.
        // `copy` reads through the source inode, so an eviction mid-copy still completes.
        let staged = match tokio::fs::hard_link(&tar, &job_tar).await {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Err(e), // vanished — re-fetch
            Err(_) => tokio::fs::copy(&tar, &job_tar).await.map(|_| ()),
        };
        match staged {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound && attempt == 0 => {
                continue; // evicted between the check and the staging — re-fetch
            }
            Err(e) => return Err(Error::ExecutionErr(format!("failed to stage rootfs: {e}"))),
        }
        let untar = unpack_in_jail(job_dir, &job_tar, &rootfs).await;
        let _ = tokio::fs::remove_file(&job_tar).await;
        untar.map_err(|e| Error::ExecutionErr(format!("failed to unpack image {image}: {e}")))?;
        let root = std::path::PathBuf::from(&rootfs);
        tokio::task::spawn_blocking(move || keep_only_plain_files(&root))
            .await
            .map_err(|e| Error::ExecutionErr(format!("failed to check rootfs: {e}")))?
            .map_err(|e| Error::ExecutionErr(format!("failed to check rootfs: {e}")))?;
        return Ok(config);
    }
    Err(Error::ExecutionErr(format!(
        "failed to materialize rootfs for {image} (cache evicted twice)"
    )))
}

/// Fetch + flatten `pinned` (a `name@digest` ref) into the cache: export the rootfs tar
/// and write the OCI config sidecar, both via tmp+rename so concurrent readers never see
/// a torn file. The tar is published last (a present tar implies a present config).
async fn fetch_into_cache(
    pinned: &str,
    tar: &str,
    cfg: &str,
    token: &str,
    auth: Option<&str>,
) -> Result<(), Error> {
    let tar_tmp = format!("{tar}.tmp.{token}");
    let cfg_tmp = format!("{cfg}.tmp.{token}");
    let max_bytes = max_exported_bytes().await;
    let exported = {
        let (pinned, auth, tar_tmp) = (
            pinned.to_string(),
            auth.map(str::to_string),
            tar_tmp.clone(),
        );
        let running = ExportChild::default();
        let _kill = KillExportOnDrop(running.clone());
        tokio::task::spawn_blocking(move || {
            export_rootfs_tar(&pinned, auth.as_deref(), &tar_tmp, max_bytes, &running)
        })
        .await
        .map_err(|e| Error::ExecutionErr(format!("failed to export image: {e}")))
        .and_then(|r| r)
    };
    if let Err(e) = exported {
        let _ = tokio::fs::remove_file(&tar_tmp).await;
        return Err(e);
    }
    let config = crane(
        &["config", "--platform", &CRANE_PLATFORM, "--", pinned],
        auth,
    )
    .await?;
    if !config.status.success() {
        let _ = tokio::fs::remove_file(&tar_tmp).await;
        return Err(Error::ExecutionErr(format!(
            "failed to read image {pinned} config: {}",
            String::from_utf8_lossy(&config.stderr)
        )));
    }
    let _ = tokio::fs::write(&cfg_tmp, &config.stdout).await;
    let _ = tokio::fs::rename(&cfg_tmp, cfg).await;
    tokio::fs::rename(&tar_tmp, tar).await?;
    Ok(())
}

/// Pid of a running `crane export`, cleared before the child is reaped.
#[derive(Clone, Default)]
struct ExportChild(std::sync::Arc<std::sync::Mutex<Option<u32>>>);

/// Kills the export still running when the job's future is dropped: it runs on a blocking
/// thread, which the job's cancellation and timeout do not reach.
struct KillExportOnDrop(ExportChild);

impl Drop for KillExportOnDrop {
    fn drop(&mut self) {
        let pid = self.0 .0.lock().unwrap_or_else(|e| e.into_inner()).take();
        #[cfg(not(unix))]
        let _ = pid;
        #[cfg(unix)]
        if let Some(pid) = pid {
            let _ = nix::sys::signal::kill(
                nix::unistd::Pid::from_raw(pid as i32),
                nix::sys::signal::Signal::SIGKILL,
            );
        }
    }
}

/// Writer that fails once more than `remaining` bytes went through it.
struct CappedWriter<W> {
    inner: W,
    remaining: u64,
    limit: u64,
}

impl<W: std::io::Write> std::io::Write for CappedWriter<W> {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        if buf.len() as u64 > self.remaining {
            return Err(std::io::Error::other(format!(
                "the image unpacks to more than {} MB, {MAX_UNPACKED_RATIO} times the \
                 SANDBOX_IMAGE_MAX_SIZE_MB limit; raise that instance setting, or set it to 0 \
                 for no limit",
                self.limit / 1_000_000
            )));
        }
        let n = self.inner.write(buf)?;
        self.remaining -= n as u64;
        Ok(n)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.inner.flush()
    }
}

/// Stream `crane export` of `pinned` through [`copy_plain_entries`] into `dst`, writing no
/// more than `max_bytes`. On failure `dst` is removed.
fn export_rootfs_tar(
    pinned: &str,
    auth: Option<&str>,
    dst: &str,
    max_bytes: u64,
    running: &ExportChild,
) -> Result<(), Error> {
    let r = export_rootfs_tar_inner(pinned, auth, dst, max_bytes, running);
    if r.is_err() {
        let _ = std::fs::remove_file(dst);
    }
    r
}

fn export_rootfs_tar_inner(
    pinned: &str,
    auth: Option<&str>,
    dst: &str,
    max_bytes: u64,
    running: &ExportChild,
) -> Result<(), Error> {
    use std::io::Read;
    let err =
        |e: std::io::Error| Error::ExecutionErr(format!("failed to export image {pinned}: {e}"));
    let mut child = crane_command(
        &["export", "--platform", &CRANE_PLATFORM, "--", pinned, "-"],
        auth,
    )
    .stdout(Stdio::piped())
    .stderr(Stdio::piped())
    .spawn()
    .map_err(err)?;
    *running.0.lock().unwrap_or_else(|e| e.into_inner()) = Some(child.id());
    let stderr = child.stderr.take().expect("piped stderr");
    let stderr_reader = std::thread::spawn(move || {
        let mut buf = Vec::new();
        let mut stderr = stderr.take(MAX_CRANE_OUTPUT_BYTES);
        let _ = stderr.read_to_end(&mut buf);
        let _ = std::io::copy(&mut stderr.into_inner(), &mut std::io::sink());
        buf
    });
    let stdout = child.stdout.take().expect("piped stdout");
    let copied = std::fs::File::create(dst).and_then(|f| {
        copy_plain_entries(
            stdout,
            CappedWriter {
                inner: std::io::BufWriter::new(f),
                remaining: max_bytes,
                limit: max_bytes,
            },
        )
    });
    // Cleared before the child is reaped, so a late kill cannot reach a reused pid.
    let still_running = running.0.lock().unwrap_or_else(|e| e.into_inner()).take();
    if copied.is_err() || still_running.is_none() {
        let _ = child.kill();
    }
    let status = child.wait().map_err(err)?;
    let stderr = stderr_reader.join().unwrap_or_default();
    if still_running.is_none() {
        return Err(Error::ExecutionErr(format!(
            "export of image {pinned} was stopped"
        )));
    }
    if !status.success() {
        let copy_err = copied
            .as_ref()
            .err()
            .map(|e| format!(" ({e})"))
            .unwrap_or_default();
        return Err(Error::ExecutionErr(format!(
            "failed to export image {pinned}: {}{copy_err}",
            String::from_utf8_lossy(&stderr)
        )));
    }
    let skipped = copied.map_err(err)?;
    if skipped > 0 {
        tracing::info!("sandbox image {pinned}: left out {skipped} special or out-of-tree entries");
    }
    Ok(())
}

/// Copy a flattened rootfs tar keeping only regular files, directories, symlinks and hard
/// links, each with a tree-relative path, owner 0:0 and no setuid/setgid bit. Device
/// nodes, fifos, extended attributes and members whose path or hard-link target climbs
/// out with `..` are left out. Returns how many entries were left out.
fn copy_plain_entries<R: std::io::Read, W: std::io::Write>(
    src: R,
    dst: W,
) -> std::io::Result<usize> {
    use tar::EntryType;
    let mut archive = tar::Archive::new(src);
    let mut out = tar::Builder::new(dst);
    let mut skipped = 0;
    for entry in archive.entries()? {
        let mut entry = entry?;
        let kind = entry.header().entry_type();
        let Some(path) = tree_relative(&entry.path()?) else {
            skipped += 1;
            continue;
        };
        let mut header = tar::Header::new_gnu();
        header.set_uid(0);
        header.set_gid(0);
        header.set_mtime(entry.header().mtime().unwrap_or(0));
        header.set_mode(entry.header().mode().unwrap_or(0o644) & 0o1777);
        header.set_size(0);
        match kind {
            EntryType::Regular | EntryType::Continuous | EntryType::GNUSparse => {
                header.set_entry_type(EntryType::Regular);
                header.set_size(entry.size());
                out.append_data(&mut header, &path, &mut entry)?;
            }
            EntryType::Directory => {
                header.set_entry_type(EntryType::Directory);
                out.append_data(&mut header, &path, std::io::empty())?;
            }
            EntryType::Symlink => match entry.link_name()? {
                // Resolved only inside the job's jail, against the image's own tree.
                Some(target) if !target.as_os_str().is_empty() => {
                    header.set_entry_type(EntryType::Symlink);
                    out.append_link(&mut header, &path, &target)?;
                }
                _ => skipped += 1,
            },
            EntryType::Link => match entry.link_name()?.and_then(|t| tree_relative(&t)) {
                Some(target) => {
                    header.set_entry_type(EntryType::Link);
                    out.append_link(&mut header, &path, &target)?;
                }
                None => skipped += 1,
            },
            _ => skipped += 1,
        }
    }
    out.into_inner()?.flush()?;
    Ok(skipped)
}

/// `p` relative to the archive root (leading `/` and `.` dropped), or `None` if it has a
/// `..` component or names the root itself.
fn tree_relative(p: &std::path::Path) -> Option<std::path::PathBuf> {
    use std::path::Component;
    let mut out = std::path::PathBuf::new();
    for c in p.components() {
        match c {
            Component::Normal(s) => out.push(s),
            Component::RootDir | Component::CurDir => {}
            Component::ParentDir | Component::Prefix(_) => return None,
        }
    }
    (!out.as_os_str().is_empty()).then_some(out)
}

/// Extract `image_tar` into `rootfs` with tar running in its own nsjail: no network, no
/// capabilities, and `rootfs` as the only writable path.
async fn unpack_in_jail(job_dir: &str, image_tar: &str, rootfs: &str) -> Result<(), String> {
    write_file(
        job_dir,
        "unpack.docker.config.proto",
        &NSJAIL_CONFIG_UNPACK_DOCKER_CONTENT
            .replace("{CLONE_NEWUSER}", &(!*DISABLE_NUSER).to_string())
            .replace("{IMAGE_TAR}", &proto_str(image_tar))
            .replace("{ROOTFS}", &proto_str(rootfs))
            .replace("#{DEV}", DEV_CONF_NSJAIL),
    )
    .map_err(|e| e.to_string())?;
    let out = Command::new(NSJAIL_PATH.as_str())
        .current_dir(job_dir)
        .env_clear()
        .args([
            "--config",
            "unpack.docker.config.proto",
            "--",
            "/bin/tar",
            "-xf",
            "/image.tar",
            "-C",
            "/rootfs",
            "--no-same-owner",
            "--no-same-permissions",
        ])
        .stdin(Stdio::null())
        .output()
        .await
        .map_err(|e| format!("failed to run nsjail: {e}"))?;
    if out.status.success() {
        Ok(())
    } else {
        Err(String::from_utf8_lossy(&out.stderr).into_owned())
    }
}

/// Walk the extracted rootfs without following symlinks: remove every entry that is not
/// a regular file, directory or symlink, and clear setuid/setgid bits.
fn keep_only_plain_files(root: &std::path::Path) -> std::io::Result<()> {
    #[cfg(unix)]
    fn clear_setid(p: &std::path::Path, meta: &std::fs::Metadata) -> std::io::Result<()> {
        use std::os::unix::fs::PermissionsExt;
        let mode = meta.permissions().mode();
        if mode & 0o6000 != 0 {
            std::fs::set_permissions(p, std::fs::Permissions::from_mode(mode & !0o6000))?;
        }
        Ok(())
    }
    #[cfg(not(unix))]
    fn clear_setid(_p: &std::path::Path, _meta: &std::fs::Metadata) -> std::io::Result<()> {
        Ok(())
    }
    #[cfg(unix)]
    fn grant_owner_access(dir: &std::path::Path) -> std::io::Result<()> {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::symlink_metadata(dir)?.permissions().mode();
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(mode | 0o700))
    }
    #[cfg(not(unix))]
    fn grant_owner_access(_dir: &std::path::Path) -> std::io::Result<()> {
        Ok(())
    }
    let mut dirs = vec![root.to_path_buf()];
    while let Some(dir) = dirs.pop() {
        let entries = match std::fs::read_dir(&dir) {
            Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => {
                // A directory the image ships without owner read/search permission.
                grant_owner_access(&dir)?;
                std::fs::read_dir(&dir)?
            }
            r => r?,
        };
        for entry in entries {
            let path = entry?.path();
            let meta = std::fs::symlink_metadata(&path)?;
            let ft = meta.file_type();
            if ft.is_symlink() {
                continue;
            } else if ft.is_dir() {
                clear_setid(&path, &meta)?;
                dirs.push(path);
            } else if ft.is_file() {
                clear_setid(&path, &meta)?;
            } else {
                std::fs::remove_file(&path)?;
            }
        }
    }
    Ok(())
}

/// Read the cached OCI config (Env/Cmd/Entrypoint/WorkingDir); tolerate a missing or torn
/// sidecar by falling back to defaults (the run still works off the body + image FS).
async fn read_oci_config(cfg: &str) -> OciConfig {
    match tokio::fs::read(cfg).await {
        Ok(bytes) => serde_json::from_slice::<CraneConfig>(&bytes)
            .map(|c| c.config)
            .unwrap_or_default(),
        Err(_) => OciConfig::default(),
    }
}

/// Manifest descriptor (`crane manifest`), for the pre-download size guard.
#[derive(Deserialize, Default)]
struct CraneDescriptor {
    #[serde(default)]
    size: u64,
}
#[derive(Deserialize, Default)]
struct CraneManifest {
    #[serde(default)]
    layers: Vec<CraneDescriptor>,
    #[serde(default)]
    config: CraneDescriptor,
}

/// Reject the image if its compressed download size exceeds `SANDBOX_IMAGE_MAX_SIZE_MB`.
/// Runs on EVERY job (so lowering the limit rejects already-cached images too); the size
/// is read from a `{digest}.size` sidecar when present (no registry call on cache reuse)
/// and otherwise fetched once via `crane manifest` (before any layer download) and cached.
/// An image whose size cannot be read is rejected. No-op when the limit is set to 0.
async fn enforce_image_size_limit(
    pinned: &str,
    size_file: &str,
    auth_dir: Option<&str>,
) -> Result<(), Error> {
    let max = max_image_size_mb().await;
    if max == 0 {
        return Ok(());
    }
    let bytes = match tokio::fs::read_to_string(size_file)
        .await
        .ok()
        .and_then(|s| s.trim().parse::<u64>().ok())
    {
        Some(b) => b,
        None => {
            let out = crane(
                &["manifest", "--platform", &CRANE_PLATFORM, "--", pinned],
                auth_dir,
            )
            .await?;
            if !out.status.success() {
                return Err(Error::ExecutionErr(format!(
                    "cannot check the size of image {pinned} against the \
                     SANDBOX_IMAGE_MAX_SIZE_MB limit (set it to 0 to skip the check): {}",
                    String::from_utf8_lossy(&out.stderr)
                )));
            }
            let manifest: CraneManifest = serde_json::from_slice(&out.stdout).map_err(|e| {
                Error::ExecutionErr(format!(
                    "cannot check the size of image {pinned} against the \
                     SANDBOX_IMAGE_MAX_SIZE_MB limit (set it to 0 to skip the check): \
                     unreadable manifest: {e}"
                ))
            })?;
            let b = manifest
                .layers
                .iter()
                .fold(manifest.config.size, |acc, l| acc.saturating_add(l.size));
            let _ = tokio::fs::write(size_file, b.to_string()).await;
            b
        }
    };
    let mb = bytes / 1_000_000;
    if mb > max {
        return Err(Error::ExecutionErr(format!(
            "image {pinned} is {mb} MB (compressed), over the SANDBOX_IMAGE_MAX_SIZE_MB limit of \
             {max} MB; raise that instance setting, or set it to 0 for no limit"
        )));
    }
    Ok(())
}

/// Best-effort eviction: while the cached rootfs tars exceed `SANDBOX_IMAGE_CACHE_MAX_MB`,
/// remove the oldest by mtime (creation order — tars are write-once, cache hits don't
/// touch mtime). No-op when the limit is 0 (unset). Skipped if another pass is already
/// running. The per-job extracted rootfs lives in the job dir (cleaned with the job), so
/// only the content-addressed tar+config+size cache is pruned. Also sweeps orphaned
/// `*.tmp.*` files left by a crashed mid-export.
async fn enforce_image_cache_limit() {
    use std::sync::atomic::Ordering;
    let max_mb = image_cache_max_mb().await;
    if max_mb == 0 {
        return;
    }
    if EVICTION_RUNNING
        .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
        .is_err()
    {
        return;
    }
    // Reset the guard on every exit path (incl. an early `break` or a panic), so a
    // stuck flag can never permanently disable eviction until a worker restart.
    struct ResetOnDrop;
    impl Drop for ResetOnDrop {
        fn drop(&mut self) {
            EVICTION_RUNNING.store(false, std::sync::atomic::Ordering::SeqCst);
        }
    }
    let _reset = ResetOnDrop;
    let max_bytes = max_mb.saturating_mul(1_000_000);

    // (path, size, mtime) for every cached rootfs tar; also sweep orphaned tmp files.
    async fn list_tars() -> Vec<(std::path::PathBuf, u64, std::time::SystemTime)> {
        let mut out = Vec::new();
        let Ok(mut rd) = tokio::fs::read_dir(&*ROOTFS_CACHE_DIR).await else {
            return out;
        };
        while let Ok(Some(e)) = rd.next_entry().await {
            let p = e.path();
            let name = e.file_name();
            let name = name.to_string_lossy();
            // Reclaim leftover `*.tmp.<token>` files from a crashed mid-export.
            if name.contains(".tmp.") {
                let _ = tokio::fs::remove_file(&p).await;
                continue;
            }
            if p.extension().and_then(|x| x.to_str()) != Some("tar") {
                continue;
            }
            if let Ok(m) = e.metadata().await {
                let mtime = m.modified().unwrap_or(std::time::UNIX_EPOCH);
                out.push((p, m.len(), mtime));
            }
        }
        out
    }

    loop {
        let mut tars = list_tars().await;
        let total: u64 = tars.iter().map(|(_, s, _)| *s).sum();
        if total <= max_bytes || tars.is_empty() {
            break;
        }
        tars.sort_by_key(|(_, _, mtime)| *mtime);
        let victim = tars[0].0.clone();
        if tokio::fs::remove_file(&victim).await.is_err() {
            break; // can't reclaim — stop rather than spin on the same victim
        }
        // Drop the sibling config + size sidecars too.
        let _ = tokio::fs::remove_file(victim.with_extension("json")).await;
        let _ = tokio::fs::remove_file(victim.with_extension("size")).await;
        tracing::info!("sandbox image cache eviction: removed {}", victim.display());
    }
    // `_reset` drops here and clears EVICTION_RUNNING.
}

/// Build the nsjail mount block that binds each top-level entry of the rootfs in
/// place. Binding the whole rootfs at `/` trips nsjail's read-only remount of its
/// base root in a rootless userns; per-entry binds avoid it. `proc`, `dev`, `tmp`
/// and `sys` are skipped — the profile provides them.
async fn generate_rootfs_mounts(rootfs: &str) -> Result<String, Error> {
    let mut block = String::new();
    let mut entries = tokio::fs::read_dir(rootfs).await?;
    while let Some(entry) = entries.next_entry().await? {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if matches!(name.as_ref(), "proc" | "dev" | "tmp" | "sys") {
            continue;
        }
        let src = proto_str(&format!("{rootfs}/{name}"));
        let dst = proto_str(&format!("/{name}"));
        let file_type = entry.file_type().await?;
        if file_type.is_symlink() {
            // Recreate top-level symlinks (e.g. usr-merged /bin -> usr/bin) as
            // symlinks in the jail. The target is image-controlled but only ever
            // *resolved inside the jail* (against the bound rootfs dirs / jail
            // pseudo-fs) — there is no host `/` in the jail for it to point at — and
            // it is escaped via proto_str, so it can neither escape nor inject config.
            let target = tokio::fs::read_link(entry.path())
                .await
                .map(|p| p.to_string_lossy().into_owned())
                .unwrap_or_default();
            block.push_str(&format!(
                "mount {{\n  src: {}\n  dst: {dst}\n  is_symlink: true\n  mandatory: false\n}}\n",
                proto_str(&target),
            ));
        } else {
            block.push_str(&format!(
                "mount {{\n  src: {src}\n  dst: {dst}\n  is_bind: true\n  rw: true\n  nodev: true\n  nosuid: true\n  mandatory: false\n}}\n",
            ));
        }
    }
    Ok(block)
}

#[tracing::instrument(level = "trace", skip_all)]
pub async fn handle_docker_v2_job(
    image: &str,
    no_network: bool,
    mem_peak: &mut i32,
    canceled_by: &mut Option<CanceledBy>,
    job: &MiniPulledJob,
    conn: &Connection,
    client: &AuthedClient,
    parent_runnable_path: Option<String>,
    content: &str,
    job_dir: &str,
    shared_mount: &str,
    base_internal_url: &str,
    worker_name: &str,
    envs: &HashMap<String, String>,
    occupancy_metrics: &mut OccupancyMetrics,
) -> Result<Box<RawValue>, Error> {
    // The sandboxed container runtime *is* nsjail, so it requires nsjail. (`# docker`
    // keeps the v1 dind path for non-sandboxed workers.)
    if NSJAIL_AVAILABLE.is_none() {
        return Err(Error::ExecutionErr(format!(
            "`# sandbox {image}` runs the image inside nsjail, which is not available on \
            this worker. Install nsjail, or use a bare `# docker` (dind) instead."
        )));
    }

    // Apply the default-registry instance setting to unqualified refs.
    let resolved_image = resolve_image_ref(image).await;
    let image = resolved_image.as_str();
    validate_image_ref(image)?;

    append_logs(
        &job.id,
        &job.workspace_id,
        format!(
            "\n\n--- SANDBOXED CONTAINER (nsjail) ---\n{}extracting image {image}...\n",
            if no_network { "no network\n" } else { "" }
        ),
        conn,
    )
    .await;

    // Under the job poller: the pull talks to a registry the script names, so it must end
    // with the job's timeout or cancellation (dropping it kills the crane children).
    let config = run_future_with_polling_update_job_poller(
        job.id,
        job.timeout,
        conn,
        mem_peak,
        canceled_by,
        extract_image(image, job_dir),
        worker_name,
        &job.workspace_id,
        &mut Some(&mut *occupancy_metrics),
        Box::pin(futures::stream::once(async { 0 })),
    )
    .await?;
    let rootfs = format!("{job_dir}/rootfs");

    // Best-effort: keep the cached rootfs tars under their size cap (overlaps the run).
    tokio::spawn(enforce_image_cache_limit());

    // Resolve the script args from the bash signature, like the bash executor.
    let args = build_args_map(job, client, conn).await?.map(Json);
    let job_args = if args.is_some() {
        args.as_ref()
    } else {
        job.args.as_ref()
    };
    let args_owned = windmill_parser_bash::parse_bash_sig(content)?
        .args
        .iter()
        .map(|arg| {
            job_args
                .and_then(|x| x.get(&arg.name).map(|x| raw_to_string(x.get())))
                .unwrap_or_else(String::new)
        })
        .collect::<Vec<String>>();

    // The body is everything that isn't a leading `#` annotation/comment line. With
    // a body we run it via the image's `/bin/sh`; without one we run the image's
    // ENTRYPOINT + CMD.
    let has_body = content
        .lines()
        .any(|l| !l.trim().is_empty() && !l.trim_start().starts_with('#'));

    let cmd_args: Vec<String> = if has_body {
        // Pass the body straight to `sh -c` rather than writing a script file into
        // the image-controlled rootfs: a malicious image could plant that path as a
        // symlink to a host file and capture the worker's write before nsjail starts
        // (sandbox-boundary bypass). `sh -c <body> sh <args...>` binds args as $1.. .
        let mut v = vec![
            "/bin/sh".to_string(),
            "-c".to_string(),
            format!("set -e\n{content}"),
            "sh".to_string(),
        ];
        v.extend(args_owned.iter().cloned());
        v
    } else {
        let mut v = config.entrypoint.clone().unwrap_or_default();
        v.extend(config.cmd.clone().unwrap_or_default());
        if v.is_empty() {
            return Err(Error::ExecutionErr(format!(
                "image {image} has no ENTRYPOINT/CMD and the script body is empty — \
                nothing to run"
            )));
        }
        v.extend(args_owned.iter().cloned());
        v
    };

    let working_dir = config
        .working_dir
        .as_deref()
        .filter(|w| !w.is_empty())
        .unwrap_or("/");

    // The image's OCI Env is attacker-controlled (BOTH keys and values), so it must
    // NOT enter the nsjail launcher's own process env: a hostile image could set
    // LD_PRELOAD / LD_LIBRARY_PATH / LD_AUDIT and have the dynamic loader run code in
    // the nsjail binary as the worker — outside the jail — before it sandboxes.
    // Deliver it to the *child only* via proto-escaped `envar:` directives.
    let mut container_env: Vec<(String, String)> = Vec::new();
    for kv in config.env.unwrap_or_default() {
        if let Some((k, v)) = kv.split_once('=') {
            container_env.push((k.to_string(), v.to_string()));
        }
    }
    if !container_env.iter().any(|(k, _)| k == "PATH") {
        container_env.push(("PATH".to_string(), DEFAULT_PATH.to_string()));
    }
    if !container_env.iter().any(|(k, _)| k == "HOME") {
        container_env.push(("HOME".to_string(), "/root".to_string()));
    }
    let envars = render_envars(container_env.iter().map(|(k, v)| (k.as_str(), v.as_str())));

    // Render the nsjail profile: dynamic per-entry rootfs binds + image WorkingDir.
    let nsjail_timeout = resolve_nsjail_timeout(conn, &job.workspace_id, job.id, job.timeout).await;
    let rootfs_mounts = generate_rootfs_mounts(&rootfs).await?;
    check_mount_destinations(job_dir, shared_mount).await?;
    // Bind source for `./result.json` inside the container; empty means "no result".
    write_file(job_dir, "result.json", "")?;
    let result_dst = result_mount_dst(job_dir, working_dir).await;
    if let Err(reason) = result_dst {
        append_logs(
            &job.id,
            &job.workspace_id,
            format!(
                "WARNING: `./result.json` will not be collected for this job: the image's \
                WorkingDir ({working_dir}) is unusable because {reason}\n"
            ),
            conn,
        )
        .await;
    }
    // nsjail's OWN process env: only windmill-trusted keys (reserved vars so
    // `wmill`/API calls work, + proxy). `keep_env: true` forwards these to the
    // child. The image env is NOT here — see container_env above.
    let mut reserved_variables =
        get_reserved_variables(job, &client.token, conn, parent_runnable_path).await?;
    reserved_variables.insert("RUST_LOG".to_string(), "info".to_string());
    reserved_variables.insert(
        "BASE_INTERNAL_URL".to_string(),
        base_internal_url.to_string(),
    );
    crate::strip_no_network_token(&mut reserved_variables, no_network);

    let proxy_envs = get_run_proxy_envs(
        &ScriptLang::Bash,
        job.kind,
        &job.id,
        &job.workspace_id,
        conn,
        no_network,
    )
    .await?;

    let mut nsjail_run_args = vec!["--config", "run.docker.config.proto", "--"];
    nsjail_run_args.extend(cmd_args.iter().map(|s| s.as_str()));

    let mut nsjail_cmd = Command::new(NSJAIL_PATH.as_str());
    nsjail_cmd
        .current_dir(job_dir)
        .env_clear()
        .envs(reserved_variables)
        .envs(proxy_envs)
        .args(nsjail_run_args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    write_file(
        job_dir,
        "run.docker.config.proto",
        &NSJAIL_CONFIG_RUN_DOCKER_CONTENT
            .replace("{TIMEOUT}", &nsjail_timeout)
            .replace("{CLONE_NEWUSER}", &(!*DISABLE_NUSER).to_string())
            .replace("{CLONE_NEWNET}", nsjail_clone_newnet(no_network))
            // proto_str-quoted: WorkingDir comes from the image and must stay inside
            // the `cwd:` string.
            .replace("{WORKDIR}", &proto_str(working_dir))
            .replace("{ROOTFS_MOUNTS}", &rootfs_mounts)
            .replace(
                "{TMP_MOUNT_BLOCK}",
                &resolve_nsjail_tmp_mount_block(job_dir).await,
            )
            .replace("{ETC_MOUNTS}", &render_etc_mounts(job_dir).await)
            // `# volume` mounts + same-worker shared folder (empty if none).
            .replace("{SHARED_MOUNT}", shared_mount)
            .replace(
                "{RESULT_MOUNT}",
                &result_dst
                    .as_deref()
                    .map(|dst| render_result_mount(job_dir, dst))
                    .unwrap_or_default(),
            )
            // Script env, less the keys the image sets, then the image env, as `envar:`
            // directives (child-only), so neither touches nsjail's process env.
            .replace(
                "{ENVARS}",
                &[
                    script_envars(
                        &envs
                            .iter()
                            .filter(|(k, _)| !container_env.iter().any(|(ck, _)| ck == *k))
                            .map(|(k, v)| (k.clone(), v.clone()))
                            .collect(),
                        &nsjail_cmd,
                        &[],
                    ),
                    envars,
                ]
                .join("\n"),
            )
            .replace("#{DEV}", DEV_CONF_NSJAIL),
    )?;
    let child = start_child_process(nsjail_cmd, NSJAIL_PATH.as_str(), false).await?;

    let child_result = handle_child(
        &job.id,
        conn,
        mem_peak,
        canceled_by,
        child,
        true,
        worker_name,
        &job.workspace_id,
        "sandboxed container run",
        job.timeout,
        true,
        &mut Some(occupancy_metrics),
        None,
        None,
    )
    .await?;

    // Same result conventions as a plain bash script: a non-empty `./result.json`
    // wins, otherwise the last line of stdout, otherwise a completion message.
    let result_json_path = format!("{job_dir}/result.json");
    if tokio::fs::metadata(&result_json_path)
        .await
        .is_ok_and(|m| m.len() > 0)
    {
        // Checked, not `read_file`: the container is untrusted, and handing malformed
        // JSON to `unsafe_raw` is undefined behavior.
        return read_and_check_file(&result_json_path).await.map_err(|e| {
            Error::ExecutionErr(format!(
                "the `./result.json` written by the sandboxed container is not a valid \
                JSON result: {e}"
            ))
        });
    }

    if let Some(last_line) = child_result.last_line {
        return Ok(to_raw_value(&json!(last_line.trim())));
    }

    Ok(to_raw_value(&json!(format!(
        "sandboxed container ({image}) completed successfully"
    ))))
}

#[cfg(test)]
mod tests {
    use super::{
        copy_plain_entries, digest_key, ref_key, registry_qualified, render_result_mount,
        result_mount_dst, validate_image_ref, SHADOWED_DST, UNVERIFIABLE_DST,
    };
    use crate::common::{proto_str, render_envars};

    #[tokio::test]
    async fn result_mount_dst_targets_working_dir() {
        let job = tempfile::tempdir().unwrap();
        let job_dir = job.path().to_str().unwrap();
        std::fs::create_dir_all(format!("{job_dir}/rootfs/app/sub")).unwrap();

        // `./result.json` relative to the image's WorkingDir, with no doubled slash
        // when WorkingDir is the root and no trailing-slash artifact.
        for (wd, expected) in [
            ("/app/sub", "/app/sub/result.json"),
            ("/", "/result.json"),
            ("/app/", "/app/result.json"),
            // Absent from the rootfs — nsjail creates it as real directories under a
            // parent already proven non-symlink.
            ("/app/new/deep", "/app/new/deep/result.json"),
        ] {
            assert_eq!(
                result_mount_dst(job_dir, wd).await.as_deref(),
                Ok(expected),
                "{wd}"
            );
        }
    }

    // The rootfs symlinks this plants have no Windows equivalent; the runtime is
    // Linux-only (nsjail) anyway.
    #[cfg(unix)]
    #[tokio::test]
    async fn mount_destinations_through_an_image_symlink_are_refused() {
        let job = tempfile::tempdir().unwrap();
        let job_dir = job.path().to_str().unwrap();
        std::fs::create_dir_all(format!("{job_dir}/rootfs/opt")).unwrap();
        std::os::unix::fs::symlink("/etc", format!("{job_dir}/rootfs/opt/link")).unwrap();
        let check = |dst: &str| {
            // After a mount that passes, so that every one has to be looked at.
            let mounts = ["/tmp/shared", dst]
                .map(|d| format!("\nmount {{\n    src: \"/x\"\n    dst: {}\n}}\n", proto_str(d)));
            async move { super::check_mount_destinations(job_dir, &mounts.concat()).await }
        };

        for ok in ["/opt/data", "/tmp/link/x", "/data/new"] {
            assert!(check(ok).await.is_ok(), "{ok}");
        }
        for refused in ["/opt/link/x", "/opt/link", "/tmp/../opt/link", "/opt/{x}"] {
            assert!(check(refused).await.is_err(), "{refused}");
        }
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn result_mount_dst_rejects_escapes() {
        let job = tempfile::tempdir().unwrap();
        let job_dir = job.path().to_str().unwrap();
        std::fs::create_dir_all(format!("{job_dir}/rootfs/app")).unwrap();
        std::fs::create_dir_all(format!("{job_dir}/rootfs/wd")).unwrap();
        // Image rootfs entries pointing out of the rootfs: as a directory component at
        // both depths, and as the final `result.json` element itself (top level, and
        // inside the WorkingDir).
        std::os::unix::fs::symlink("/etc", format!("{job_dir}/rootfs/evil")).unwrap();
        std::os::unix::fs::symlink("/etc", format!("{job_dir}/rootfs/app/evil")).unwrap();
        std::os::unix::fs::symlink("/etc/passwd", format!("{job_dir}/rootfs/result.json")).unwrap();
        std::os::unix::fs::symlink("/etc/passwd", format!("{job_dir}/rootfs/wd/result.json"))
            .unwrap();

        // nsjail resolves the mount dst against its temp root *before* pivot_root, so
        // each of these would otherwise have it create a file on the host.
        for wd in [
            "/../../../etc",
            "/app/../../etc",
            "/evil",
            "/evil/deeper",
            "/app/evil",
            "relative/path",
            "/",   // the rootfs ships `result.json` as a symlink
            "/wd", // ...and so does this WorkingDir
        ] {
            assert_eq!(
                result_mount_dst(job_dir, wd).await,
                Err(UNVERIFIABLE_DST),
                "{wd} should be rejected as unverifiable"
            );
        }

        // Mounted over the result file rather than escaping it — the job log must not
        // blame a symlink that isn't there.
        for wd in ["/tmp/work", "/proc/x", "/dev/x", "/sys/x"] {
            assert_eq!(
                result_mount_dst(job_dir, wd).await,
                Err(SHADOWED_DST),
                "{wd} should be rejected as shadowed"
            );
        }
    }

    #[test]
    fn result_mount_renders_escaped() {
        // The host side is the worker-created file, never a path inside the rootfs.
        let m = render_result_mount("/j", "/app/result.json");
        assert!(m.contains("src: \"/j/result.json\""));
        assert!(m.contains("dst: \"/app/result.json\""));
    }

    #[test]
    fn digest_key_is_filesystem_safe() {
        assert_eq!(digest_key("sha256:4d889c14e7d5"), "sha256_4d889c14e7d5");
        // No `:` or `/` survives (both would break the cache filename).
        let k = digest_key("sha256:ab/cd:ef");
        assert!(!k.contains(':') && !k.contains('/'));
    }

    #[test]
    fn ref_key_is_safe_and_stable() {
        // Deterministic for a given ref...
        assert_eq!(ref_key("ghcr.io/o/i:tag"), ref_key("ghcr.io/o/i:tag"));
        // ...distinguishes different refs...
        assert_ne!(ref_key("alpine:latest"), ref_key("alpine:edge"));
        // ...and is filesystem-safe (no `/` or `:`), incl. for multibyte refs (no panic
        // on the trailing-80 byte slice since every char maps to single-byte ASCII).
        for r in [
            "alpine",
            "ghcr.io/o/i:tag",
            "localhost:5000/r@sha256:ab",
            "rég/imagé:tag",
        ] {
            let k = ref_key(r);
            assert!(!k.contains('/') && !k.contains(':'));
        }
    }

    #[test]
    fn render_envars_emits_proto_directives() {
        // Image-controlled env (incl. loader vars) is rendered as `envar:` directives
        // — i.e. delivered to the child via the config, NOT nsjail's process env, so
        // it can never set LD_PRELOAD/etc. on the nsjail binary itself.
        let env = vec![
            ("PATH".to_string(), "/usr/bin".to_string()),
            ("LD_PRELOAD".to_string(), "rootfs/evil.so".to_string()),
        ];
        let out = render_envars(env.iter().map(|(k, v)| (k.as_str(), v.as_str())));
        assert_eq!(
            out,
            "envar: \"PATH=/usr/bin\"\nenvar: \"LD_PRELOAD=rootfs/evil.so\""
        );
        // A value trying to inject extra directives is escaped, not interpreted.
        let evil = vec![("X".to_string(), "v\"\nclone_newuser: false".to_string())];
        let line = render_envars(evil.iter().map(|(k, v)| (k.as_str(), v.as_str())));
        assert!(line.starts_with("envar: \""));
        assert!(!line.contains("\nclone_newuser"));
        assert!(line.contains("\\n"));
    }

    #[test]
    fn proto_str_escapes_injection() {
        // Normal paths are just wrapped in quotes.
        assert_eq!(proto_str("/app"), "\"/app\"");
        // A `"` is escaped so it cannot close the surrounding string and inject
        // subsequent nsjail directives — this is what the WorkingDir / mount-src
        // sandboxing fixes depend on.
        let malicious = "/x\"\nmount { src: \"/\" dst: \"/host\" is_bind: true }\n#";
        let escaped = proto_str(malicious);
        assert!(escaped.starts_with('"') && escaped.ends_with('"'));
        // No raw quote or newline survives inside the rendered literal.
        let inner = &escaped[1..escaped.len() - 1];
        assert!(!inner.contains('\n'));
        assert!(!inner.contains("\"") || inner.contains("\\\""));
        assert!(escaped.contains("\\\"")); // the inner quote is backslash-escaped
        assert!(escaped.contains("\\n")); // the newline is escaped
                                          // Control and non-ASCII bytes render as valid 3-digit octal escapes (never
                                          // a raw byte or an invalid `\u{..}` that nsjail's parser would reject).
        assert_eq!(proto_str("a\u{1b}b"), "\"a\\033b\""); // ESC (0x1b)
        assert_eq!(proto_str("é"), "\"\\303\\251\""); // UTF-8 bytes 0xc3 0xa9
                                                      // Braces are escaped so a value can never survive as a `{PLACEHOLDER}` token for
                                                      // a later substitution pass to expand (`{ENVARS}` expands to unquoted directives).
        assert_eq!(proto_str("/{ENVARS}"), "\"/\\173ENVARS\\175\"");
    }

    #[test]
    fn registry_qualified_classifies_refs() {
        // Unqualified: bare repos (with/without tag) and docker.io org/repo.
        for img in ["alpine", "alpine:latest", "myorg/img", "myorg/img:1.2"] {
            assert!(!registry_qualified(img), "{img} should be unqualified");
        }
        // Qualified: the first path component is a host (has `.`/`:`) or localhost.
        for img in [
            "ghcr.io/org/img",
            "registry.example.com/img:tag",
            "localhost:5000/img",
            "localhost/img",
            "host:5000/a/b",
        ] {
            assert!(registry_qualified(img), "{img} should be qualified");
        }
    }

    #[test]
    fn image_ref_accepts_only_plain_references() {
        for img in [
            "alpine",
            "python:3-slim",
            "ghcr.io/org/img:v1.2_3",
            "localhost:5000/a/b@sha256:4d889c14e7d5",
        ] {
            assert!(validate_image_ref(img).is_ok(), "{img} should be accepted");
        }
        for img in [
            "-v",
            "--insecure",
            "alpine;id",
            "a b",
            "a//b",
            "a/../b",
            "/abs",
            "",
        ] {
            assert!(validate_image_ref(img).is_err(), "{img} should be rejected");
        }
    }

    #[test]
    fn rootfs_tar_keeps_only_plain_entries() {
        use tar::{EntryType, Header};
        let mut b = tar::Builder::new(Vec::new());
        let mut add =
            |path: &str, kind: EntryType, mode: u32, uid: u64, link: &str, data: &[u8]| {
                let mut h = Header::new_gnu();
                h.set_entry_type(kind);
                h.set_mode(mode);
                h.set_uid(uid);
                h.set_gid(uid);
                h.set_size(data.len() as u64);
                // Raw name bytes: `set_path`/`set_link_name` refuse `..`.
                h.as_old_mut().name[..path.len()].copy_from_slice(path.as_bytes());
                h.as_old_mut().linkname[..link.len()].copy_from_slice(link.as_bytes());
                h.set_cksum();
                b.append(&h, data).unwrap();
            };
        add("opt/", EntryType::Directory, 0o755, 0, "", b"");
        add("opt/blk", EntryType::Block, 0o666, 0, "", b"");
        add("opt/chr", EntryType::Char, 0o666, 0, "", b"");
        add("opt/fifo", EntryType::Fifo, 0o666, 0, "", b"");
        add("opt/suid", EntryType::Regular, 0o4755, 0, "", b"x");
        add("opt/owned", EntryType::Regular, 0o644, 1234, "", b"y");
        add("opt/lnk", EntryType::Symlink, 0o777, 0, "/etc/passwd", b"");
        add("opt/hl", EntryType::Link, 0o644, 0, "/opt/owned", b"");
        add("opt/up", EntryType::Link, 0o644, 0, "../../etc/passwd", b"");
        add("../out", EntryType::Regular, 0o644, 0, "", b"z");
        add("/abs", EntryType::Regular, 0o644, 0, "", b"z");
        let src = b.into_inner().unwrap();

        let mut out = Vec::new();
        let skipped = copy_plain_entries(src.as_slice(), &mut out).unwrap();
        let mut got = Vec::new();
        for e in tar::Archive::new(out.as_slice()).entries().unwrap() {
            let e = e.unwrap();
            let h = e.header();
            assert_eq!((h.uid().unwrap(), h.gid().unwrap()), (0, 0));
            assert_eq!(h.mode().unwrap() & 0o6000, 0);
            got.push((
                e.path().unwrap().to_string_lossy().into_owned(),
                e.link_name()
                    .unwrap()
                    .map(|l| l.to_string_lossy().into_owned()),
            ));
        }
        let s = |x: &str| x.to_string();
        assert_eq!(
            got,
            vec![
                (s("opt"), None),
                (s("opt/suid"), None),
                (s("opt/owned"), None),
                (s("opt/lnk"), Some(s("/etc/passwd"))),
                (s("opt/hl"), Some(s("opt/owned"))),
                (s("abs"), None),
            ]
        );
        assert_eq!(skipped, 5);
    }
}
