/*
 * Author: Ruben Fiszel
 * Copyright: Windmill Labs, Inc 2022
 * This file and its contents are licensed under the AGPLv3 License.
 * Please see the included NOTICE for copyright information and
 * LICENSE-AGPL for a copy of the license.
 */

//! Isolated deno_core runtime for NativeTS script execution.
//!
//! This crate encapsulates all deno_core/V8 dependencies for executing
//! TypeScript scripts via the nativets runtime. By isolating this here,
//! deno_core compilation no longer blocks windmill-worker or windmill-api.

mod dedicated;
mod module_loader;
pub use dedicated::{ExecutingIsolate, PrewarmedIsolate, PrewarmedResult};

#[cfg(test)]
mod smoke_tests;

#[cfg(test)]
mod cert_tests;

use std::{
    cell::RefCell,
    rc::Rc,
    sync::{Arc, LazyLock, Mutex, OnceLock},
};

// Re-export deno_telemetry for use by windmill-worker's otel proxy
pub use deno_telemetry;

/// The real environment and filesystem, except that the OTLP protocol always
/// reads as HTTP.
///
/// The caller points `OTEL_EXPORTER_OTLP_ENDPOINT` at its own HTTP collector
/// only while [`init_telemetry`] runs, and the instance's own exporter shares
/// `OTEL_EXPORTER_OTLP_PROTOCOL`. Honouring `grpc` there would build an exporter
/// that reads the endpoint again on every export, and `console` one that never
/// reads it, so either would send job telemetry past that collector.
struct HttpOtlpSys;

impl sys_traits::BaseEnvVar for HttpOtlpSys {
    fn base_env_var_os(&self, key: &std::ffi::OsStr) -> Option<std::ffi::OsString> {
        if key == "OTEL_EXPORTER_OTLP_PROTOCOL" {
            return Some("http/protobuf".into());
        }
        sys_traits::impls::RealSys.base_env_var_os(key)
    }
}

impl sys_traits::BaseFsRead for HttpOtlpSys {
    fn base_fs_read(
        &self,
        path: &std::path::Path,
    ) -> std::io::Result<std::borrow::Cow<'static, [u8]>> {
        sys_traits::impls::RealSys.base_fs_read(path)
    }
}

/// `deno_telemetry::init` for the isolates of this process.
pub fn init_telemetry(
    rt_config: deno_telemetry::OtelRuntimeConfig,
    config: deno_telemetry::OtelConfig,
) -> anyhow::Result<()> {
    deno_telemetry::init(&HttpOtlpSys, rt_config, config)
}

use deno_core::{
    error::CoreErrorKind,
    op2, serde_v8,
    v8::{self, IsolateHandle},
    Extension, JsRuntime, OpState, PollEventLoopOptions, RuntimeOptions,
};
use deno_error::JsErrorBox;
use deno_permissions::{
    Host, NetDescriptor, Permissions, PermissionsContainer, PermissionsOptions,
    RuntimePermissionDescriptorParser,
};
use deno_tls::{rustls::pki_types::CertificateDer, rustls::RootCertStore, RootCertStoreProvider};
use deno_web::{BlobStore, InMemoryBroadcastChannel};
use itertools::Itertools;
use lazy_static::lazy_static;
use regex::Regex;
use serde_json::value::RawValue;
use sqlx::types::Json;
use tokio::sync::mpsc;
use uuid::Uuid;

use windmill_common::error::Error;
use windmill_common::result_stream::append_result_stream_db;
use windmill_common::worker::{write_file, Connection, WINDMILL_DIR};

// ── Snapshot-matched extensions ──────────────────────────────────────
//
// The snapshot (windmill-nativets-snapshot) is built from the deno_* extensions in their
// `lazy_init()` form followed by this local `fetch` ext. deno_core requires the
// runtime's extension list to start with that same list in that same order; it
// may append more, which is how the windmill `ext` carrying our own ops gets in.
//
// This declaration must exist in both its build.rs and here. The ESM is already
// in the snapshot, so `init()` at runtime only records the extension.
deno_core::extension!(
    fetch,
    esm_entry_point = "ext:fetch/src/runtime.js",
    esm = ["src/runtime.js"],
);

// ── Permissions ──────────────────────────────────────────────────────

/// Every op deno_net registers, see `create_nativets_runtime`. Read from the
/// extension itself so an upgrade that adds an op cannot leave it enabled.
static NO_NETWORK_DISABLED_OPS: LazyLock<std::collections::HashSet<&'static str>> =
    LazyLock::new(|| {
        deno_net::deno_net::lazy_init()
            .ops
            .iter()
            .map(|op| op.name)
            .collect()
    });

/// What an isolate may do: reach the network, unless `no_network`, and nothing
/// else (no filesystem, environment, subprocess or FFI). Nothing prompts.
///
/// `no_network` is what `//no_network` promises: no outbound traffic of any
/// kind, the Windmill API included (the client module reaches it through
/// `fetch`). Enforced here and by disabling the deno_net ops, never in JS: user
/// code can call `Deno.core.ops.*` directly and skip any JS-level guard.
fn isolate_permissions(no_network: bool) -> anyhow::Result<PermissionsContainer> {
    let parser = Arc::new(RuntimePermissionDescriptorParser::new(
        sys_traits::impls::RealSys,
    ));
    // An empty list means "all hosts", for a grant and for a denial alike.
    let options = PermissionsOptions {
        allow_net: (!no_network).then(Vec::new),
        deny_net: no_network.then(Vec::new),
        prompt: false,
        ..Default::default()
    };
    let mut permissions = Permissions::from_options(parser.as_ref(), &options)
        .map_err(|e| anyhow::anyhow!("invalid isolate permissions: {e}"))?;
    let refused = windmill_common::job_network::policy().map(|p| p.refused_ranges());
    if let Some(refused) = refused.filter(|r| !no_network && !r.is_empty()) {
        // Not through the options, whose parser takes no IPv6 range. Deno checks these against
        // resolved addresses too.
        let refused = refused
            .into_iter()
            .map(|net| NetDescriptor(Host::IpSubnet(net), None))
            .collect();
        permissions.net = Permissions::new_unary(Some(vec![]), Some(refused), false);
    }
    Ok(PermissionsContainer::new(parser, permissions))
}

/// deno_core builtins that script code can reach through `Deno.core.ops` but nothing in the
/// runtime calls: `op_panic` panics by design, `op_print` writes to the worker's own stdout,
/// and the sync imports expect state only deno_core's loader sets up. A panic in an op cannot
/// be caught: it unwinds out of an `extern "C"` callback and aborts the worker process.
const DISABLED_BUILTIN_OPS: &[&str] = &[
    "op_panic",
    "op_print",
    "op_import_sync",
    "op_import_sync_with_source",
];

pub(crate) const MEMORY_LIMIT_MSG: &str = "Memory limit reached, killing isolate";

/// Extra heap granted past the limit while a terminated isolate unwinds.
const HEAP_LIMIT_UNWIND_HEADROOM: usize = 32 * 1024 * 1024;

// ── Types ────────────────────────────────────────────────────────────

pub(crate) struct MainArgs {
    pub(crate) args: Vec<Option<Box<RawValue>>>,
}

/// Most bytes an isolate may log, result stream chunks included. `op_log` is synchronous and its
/// readers run on the isolate's own thread or later, so the sender cannot wait for them: past
/// this budget lines are dropped, after one notice.
const MAX_LOG_BYTES: usize = 64 * 1024 * 1024;

struct LogString {
    pub s: mpsc::UnboundedSender<String>,
    sent_bytes: usize,
    truncated: bool,
}

impl LogString {
    fn new(s: mpsc::UnboundedSender<String>) -> Self {
        LogString { s, sent_bytes: 0, truncated: false }
    }

    fn send(&mut self, log: &str) {
        if self.truncated {
            return;
        }
        let line = if self.sent_bytes.saturating_add(log.len()) > MAX_LOG_BYTES {
            self.truncated = true;
            format!(
                "[log output truncated: the script logged more than {} MiB]",
                MAX_LOG_BYTES / (1024 * 1024)
            )
        } else {
            self.sent_bytes += log.len();
            log.to_string()
        };
        if let Err(e) = self.s.send(line) {
            tracing::error!("failed to send log: {e}");
        }
    }
}

#[derive(Clone, Default)]
pub struct NativeAnnotation {
    pub useragent: Option<String>,
    pub proxy: Option<(String, Option<(String, String)>)>,
    /// `//fetch_response_timeout <seconds>`: per-script override of
    /// [`default_fetch_response_timeout_secs`]. `Some(0)` disables it for this
    /// script; `None` leaves the default in force.
    pub fetch_response_timeout_secs: Option<u64>,
    /// `//no_network`: the isolate may open no connection at all, see
    /// [`isolate_permissions`].
    pub no_network: bool,
}

/// How long `fetch()` waits for a response to begin, in seconds; `0` disables.
///
/// Covers everything up to the response headers and stops there, so a body may
/// then stream for any length of time. `src/runtime.js` holds the semantics.
///
/// Must exceed `TIMEOUT_WAIT_RESULT` (default 600), which holds synchronous job
/// calls open without headers. Raising that hot-reloaded instance setting may
/// also require raising `WINDMILL_FETCH_RESPONSE_TIMEOUT_SECS` in the deployment
/// and restarting workers: this environment value is cached for the process.
pub fn default_fetch_response_timeout_secs() -> u64 {
    static SECS: LazyLock<u64> = LazyLock::new(|| {
        std::env::var("WINDMILL_FETCH_RESPONSE_TIMEOUT_SECS")
            .ok()
            .and_then(|x| x.trim().parse::<u64>().ok())
            .unwrap_or(900)
    });
    *SECS
}

/// Serializes V8 isolate creation as defense-in-depth against concurrent
/// creation races on x86_64 Linux. The primary fix is using the unprotected
/// V8 platform (see `setup_deno_runtime`).
static V8_ISOLATE_CREATE_LOCK: Mutex<()> = Mutex::new(());

/// Guard that terminates a running V8 isolate when dropped (e.g. on job cancellation).
struct IsolateDropGuard(Arc<Mutex<Option<IsolateHandle>>>);

impl Drop for IsolateDropGuard {
    fn drop(&mut self) {
        if let Some(handle) = self.0.lock().unwrap().take() {
            handle.terminate_execution();
        }
    }
}

// ── Statics ──────────────────────────────────────────────────────────

type LazySources = &'static [(&'static str, &'static str)];

/// The shape of `windmill_nativets_snapshot::SNAPSHOT`.
pub type Snapshot = (&'static [u8], LazySources, LazySources);

/// Handed over by `setup_deno_runtime`. This crate must not depend on the snapshot's: its bytes
/// change on every build, which would recompile windmill-worker and windmill-api each time.
static RUNTIME_SNAPSHOT: OnceLock<Snapshot> = OnceLock::new();

pub(crate) const WINDMILL_CLIENT: &str = include_str!("./windmill-client.js");

lazy_static::lazy_static! {
    static ref ERROR_DIR: String = format!("{}/native_errors", *WINDMILL_DIR);
}

lazy_static! {
    static ref RE_PROXY: Regex =
        Regex::new(r"^(https?)://(([^:@\s]+):([^:@\s]+)@)?([^:@\s]+)(:(\d+))?$").unwrap();
}

lazy_static! {
    /// Root cert store for the in-process nativets fetch runtime.
    ///
    /// Unlike the Deno/Bun executors, nativets never spawns a child process, so
    /// the CA env vars those executors forward (`DENO_CERT`, `DENO_TLS_CA_STORE`,
    /// `SSL_CERT_FILE`/`NODE_EXTRA_CA_CERTS`) are never consumed by deno's CLI
    /// layer. `deno_fetch` with `root_cert_store_provider: None` falls back to
    /// the Mozilla webpki roots only, so corporate CAs fail with `UnknownIssuer`.
    /// We read those env vars here and merge the certs into the default store.
    ///
    /// Snapshotted once for the process lifetime, like the Deno executor's
    /// `DENO_CERT`/`DENO_TLS_CA_STORE` lazy statics (`deno_executor.rs`): the
    /// fetch root store is shared across all (potentially prewarmed) isolates, so
    /// per-job CA reconfiguration is out of scope. A later `WORKER_CONFIG` reload
    /// is not picked up until the process restarts.
    static ref NATIVE_ROOT_CERT_STORE_PROVIDER: Option<Arc<dyn RootCertStoreProvider>> =
        build_native_root_cert_store_provider();
}

struct NativeRootCertStoreProvider {
    store: RootCertStore,
}

impl RootCertStoreProvider for NativeRootCertStoreProvider {
    fn get_or_try_init(&self) -> Result<&RootCertStore, JsErrorBox> {
        Ok(&self.store)
    }
}

/// Resolve a CA-related env var the same way the child executors see it: the
/// worker's own process env, then the worker-group config (`env_vars_allowlist`
/// forwarded values + DB `env_vars_static` literals, resolved into
/// `WORKER_CONFIG.env_vars`). Child Deno/Bun jobs receive that config map via
/// `.envs(...)`, so nativets must consult it too or a CA set only through worker
/// config would silently not apply in-process.
fn resolve_ca_env_var(name: &str) -> Option<String> {
    if let Ok(v) = std::env::var(name) {
        if !v.is_empty() {
            return Some(v);
        }
    }
    windmill_common::worker::WORKER_CONFIG
        .load()
        .env_vars
        .get(name)
        .filter(|v| !v.is_empty())
        .cloned()
}

/// Build a root cert store seeded with the Mozilla webpki roots plus any custom
/// CAs configured via env. Returns `None` when no custom CA is configured, which
/// preserves the previous default-only behaviour.
fn build_native_root_cert_store_provider() -> Option<Arc<dyn RootCertStoreProvider>> {
    let mut store = deno_tls::create_default_root_cert_store();
    let mut added = 0usize;

    // File-path env vars, each pointing at a PEM bundle of one or more certs.
    // `DENO_CERT` mirrors the Deno CLI; `SSL_CERT_FILE` is the OpenSSL standard
    // also honoured by Bun/Node (via NODE_EXTRA_CA_CERTS). Dedupe by path because
    // the tracing proxy points several of these at the same bundle, and rustls'
    // RootCertStore::add does not dedupe — we'd otherwise trust the same root N times.
    let mut seen_paths = std::collections::HashSet::new();
    for var in ["DENO_CERT", "SSL_CERT_FILE", "NODE_EXTRA_CA_CERTS"] {
        let Some(path) = resolve_ca_env_var(var).filter(|p| !p.is_empty()) else {
            continue;
        };
        if !seen_paths.insert(path.clone()) {
            continue;
        }
        match load_pem_certs_from_path(&path) {
            Ok(certs) => {
                for cert in certs {
                    if let Err(e) = store.add(cert) {
                        tracing::warn!("nativets: failed to add cert from {var}={path}: {e}");
                    } else {
                        added += 1;
                    }
                }
            }
            Err(e) => tracing::warn!("nativets: failed to read CA file {var}={path}: {e}"),
        }
    }

    // `DENO_TLS_CA_STORE=system` (comma-separated, may also contain `mozilla`)
    // pulls in the OS trust store. Unlike the Deno CLI — where the list selects
    // and orders the stores — this is purely additive: the Mozilla defaults are
    // always seeded above, and `system` augments them. That is a strict superset
    // of the public roots, which is what the corporate-CA use case needs.
    if resolve_ca_env_var("DENO_TLS_CA_STORE")
        .map(|v| v.split(',').any(|s| s.trim() == "system"))
        .unwrap_or(false)
    {
        match deno_tls::deno_native_certs::load_native_certs() {
            Ok(certs) => {
                for cert in certs {
                    if store.add(CertificateDer::from(cert.0)).is_ok() {
                        added += 1;
                    }
                }
            }
            Err(e) => tracing::warn!("nativets: failed to load system CA store: {e}"),
        }
    }

    if added == 0 {
        return None;
    }
    tracing::info!("nativets: loaded {added} custom CA cert(s) into fetch root store");
    Some(Arc::new(NativeRootCertStoreProvider { store }))
}

fn load_pem_certs_from_path(path: &str) -> anyhow::Result<Vec<CertificateDer<'static>>> {
    let file = std::fs::File::open(path)?;
    let mut reader = std::io::BufReader::new(file);
    deno_tls::load_certs(&mut reader).map_err(|e| anyhow::anyhow!(e))
}

// ── Public interface ─────────────────────────────────────────────────

/// Set up the deno_core/V8 runtime with `windmill_nativets_snapshot::SNAPSHOT`.
/// Idempotent, and required before any isolate is created.
pub fn setup_deno_runtime(snapshot: Snapshot) -> anyhow::Result<()> {
    use std::sync::Once;
    static INIT: Once = Once::new();

    let mut init_err: Option<String> = None;
    INIT.call_once(|| {
        // deno_fetch requires a TLS provider; install the same one as the binary's main (idempotent).
        let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();

        let unrecognized_v8_flags = deno_core::v8_set_flags(vec!["--stack-size=1024".to_string()])
            .into_iter()
            .skip(1)
            .collect::<Vec<_>>();

        if !unrecognized_v8_flags.is_empty() {
            init_err = Some(format!(
                "Unrecognized V8 flags: {:?}",
                unrecognized_v8_flags
            ));
        }

        // Use an unprotected platform that doesn't enforce thread-isolated allocations
        // via Memory Protection Keys (pkeys). The default platform requires all V8-using
        // threads to be descendants of the thread that called v8::Initialize, but tokio's
        // spawn_blocking pool threads don't satisfy this. Without this, V8 crashes with
        // SIGSEGV in WasmCodePointerTable::AllocateUninitializedEntry() on x86_64 Linux.
        // See: https://github.com/denoland/deno_core/issues/952
        let platform = deno_core::v8::new_unprotected_default_platform(0, false).make_shared();
        deno_core::JsRuntime::init_platform(Some(platform));
        let _ = RUNTIME_SNAPSHOT.set(snapshot);
    });

    if let Some(msg) = init_err {
        println!("{msg}");
    }
    Ok(())
}

/// The script transpiled to the JavaScript the runtime runs. The transpile parses member code,
/// so it runs in a parse helper, where a source that exhausts the parser fails only this call.
pub fn transpile_ts(expr: String) -> anyhow::Result<String> {
    windmill_parse_helper::ts_transpile_blocking(&windmill_parse_helper::ParseCtx::NONE, &expr)
}

/// Transpiles bigger than this are not kept; the cache holds this many bytes of them at most.
const TRANSPILE_CACHE_BYTES: u64 = 64 * 1024 * 1024;

lazy_static! {
    /// Transpiles by the SHA-256 of their source, which alone decides the output, so the runs
    /// of one script version transpile once per worker. A refusal the source causes every time
    /// is kept too; a stop that may not recur (the pool was busy) is not.
    static ref TRANSPILED: quick_cache::sync::Cache<
        [u8; 32],
        Result<Arc<str>, Arc<str>>,
        TranspileWeight,
    > = quick_cache::sync::Cache::with_weighter(4096, TRANSPILE_CACHE_BYTES, TranspileWeight);
}

#[derive(Clone)]
struct TranspileWeight;

impl quick_cache::Weighter<[u8; 32], Result<Arc<str>, Arc<str>>> for TranspileWeight {
    fn weight(&self, _: &[u8; 32], v: &Result<Arc<str>, Arc<str>>) -> u64 {
        match v {
            Ok(s) | Err(s) => s.len() as u64 + 64,
        }
    }
}

/// [`transpile_ts`] for a job of `workspace_id`, counted against that workspace's share of the
/// parse helpers and cached by content.
pub async fn transpile_ts_for(workspace_id: &str, code: &str) -> anyhow::Result<String> {
    use sha2::Digest;
    let key: [u8; 32] = sha2::Sha256::digest(code.as_bytes()).into();
    if let Some(hit) = TRANSPILED.get(&key) {
        return hit
            .map(|js| js.to_string())
            .map_err(|e| anyhow::anyhow!("{e}"));
    }
    let ctx = windmill_parse_helper::ParseCtx::workspace(workspace_id);
    match windmill_parse_helper::ts_transpile(&ctx, code).await {
        Ok(js) => {
            TRANSPILED.insert(key, Ok(Arc::from(js.as_str())));
            Ok(js)
        }
        Err(e) => {
            let transient = e
                .downcast_ref::<windmill_parse_helper::ParseStopped>()
                .is_some_and(|s| s.is_transient());
            if !transient {
                TRANSPILED.insert(key, Err(Arc::from(format!("{e:#}").as_str())));
            }
            Err(e)
        }
    }
}

pub fn get_annotation(inner_content: &str) -> NativeAnnotation {
    let mut res = NativeAnnotation::default();

    let anns = inner_content
        .lines()
        .take_while(|x| x.starts_with("//"))
        .map(|x| x.to_string().trim_start_matches("//").trim().to_string())
        .collect_vec();

    // Read by the same parser that decides `//native`, so the two cannot
    // disagree on where the leading comment block ends.
    res.no_network =
        windmill_common::worker::TypeScriptAnnotations::parse(inner_content).no_network;

    for ann in anns.iter() {
        if ann.starts_with("useragent") {
            res.useragent = Some(ann.trim_start_matches("useragent").trim().to_string());
        } else if ann.starts_with("proxy") {
            res.proxy = capture_proxy(ann.trim_start_matches("proxy").trim());
        } else if ann.starts_with("fetch_response_timeout") {
            // A typo falls back to the default, never to "no timeout".
            res.fetch_response_timeout_secs = ann
                .trim_start_matches("fetch_response_timeout")
                .trim()
                .parse::<u64>()
                .ok();
        }
    }
    res
}

fn capture_proxy(s: &str) -> Option<(String, Option<(String, String)>)> {
    RE_PROXY.captures(s).map(|x| {
        (
            format!(
                "{}://{}{}",
                x.get(1).map(|x| x.as_str()).unwrap_or_default(),
                x.get(5).map(|x| x.as_str()).unwrap_or_default(),
                x.get(7)
                    .map(|x| format!(":{}", x.as_str()))
                    .unwrap_or_default(),
            ),
            x.get(3).map(|y| {
                (
                    y.as_str().to_string(),
                    x.get(4).map(|x| x.as_str().to_string()).unwrap_or_default(),
                )
            }),
        )
    })
}

fn write_error_expr(expr: &str, uuid: &Uuid) {
    if let Err(e) = std::fs::create_dir_all(&*ERROR_DIR) {
        tracing::error!("failed to create error dir {}: {e}", *ERROR_DIR);
        return;
    }
    let dir_entries = match std::fs::read_dir(&*ERROR_DIR) {
        Ok(entries) => entries.count(),
        Err(_) => {
            tracing::error!("failed to read error dir {}", *ERROR_DIR);
            return;
        }
    };

    if std::env::var("PRINT_NATIVE_ERRORS").is_ok() {
        tracing::info!("native error for job {uuid}: {expr}");
    }
    if dir_entries >= 100 {
        tracing::info!("Too many error files in {}, skipping write", *ERROR_DIR);
        return;
    }

    let path = format!("/{uuid}.js");
    tracing::info!(
        "nativets job {uuid} failed, writing error expr to {}/{path} for debugging: {path}",
        *ERROR_DIR
    );
    if let Err(e) = write_file(&ERROR_DIR, &path, expr) {
        tracing::error!("failed to write error expr to file {path}: {e}");
    }
}

use windmill_common::utils::unsafe_raw;

async fn append_result_stream(
    conn: &Connection,
    workspace_id: &str,
    job_id: &Uuid,
    nstream: &str,
    offset: i32,
) -> windmill_common::error::Result<()> {
    match conn {
        Connection::Sql(db) => {
            append_result_stream_db(db, workspace_id, job_id, nstream, offset).await?;
        }
        Connection::Http(client) => {
            #[derive(serde::Serialize)]
            struct ResultStreamBody<'a> {
                result_stream: &'a str,
                offset: i32,
            }
            let body = ResultStreamBody { result_stream: nstream, offset };
            if let Err(e) = client
                .post::<_, String>(
                    &format!(
                        "/api/w/{}/agent_workers/push_result_stream/{}",
                        workspace_id, job_id
                    ),
                    None,
                    &body,
                )
                .await
            {
                tracing::error!(%job_id, %e, "error sending result stream for job {job_id}: {e}");
            }
        }
    }
    Ok(())
}

// ── ops ──────────────────────────────────────────────────────────────

#[op2]
#[serde]
fn op_get_static_args(op_state: Rc<RefCell<OpState>>) -> Vec<Option<String>> {
    op_state
        .borrow()
        .borrow::<MainArgs>()
        .args
        .iter()
        .map(|x| x.as_ref().map(|y| y.get().to_string()))
        .collect_vec()
}

#[op2(fast)]
fn op_log(op_state: Rc<RefCell<OpState>>, #[string] log: &str) {
    op_state.borrow_mut().borrow_mut::<LogString>().send(log);
}

// ── Shared V8 runtime creation ───────────────────────────────────────

pub(crate) struct CreatedRuntime {
    pub(crate) js_runtime: JsRuntime,
    pub(crate) log_receiver: mpsc::UnboundedReceiver<String>,
    pub(crate) memory_limit_rx: mpsc::UnboundedReceiver<()>,
}

/// Create a JsRuntime with the standard nativets extensions, heap limit
/// callback, and log channel.  Must be called on a blocking thread (not
/// on the async tokio runtime) because V8 isolate creation is
/// synchronous and potentially heavy.
pub(crate) fn create_nativets_runtime(
    ann: NativeAnnotation,
    initial_args: Vec<Option<Box<RawValue>>>,
) -> anyhow::Result<CreatedRuntime> {
    let no_network = ann.no_network;
    let ops = vec![op_get_static_args(), op_log()];
    // Under `no_network` the whole deno_net surface is disabled, not left to its
    // permission checks: some of its ops do I/O before checking, e.g.
    // `op_quic_endpoint_create` resolves the hostname (a DNS query that can carry
    // data out) and only then calls `check_net`. The middleware sees every
    // extension's ops, deno_core's builtins included, which the snapshot does not
    // constrain.
    let middleware_fn: Box<deno_core::OpMiddlewareFn> = Box::new(move |op: deno_core::OpDecl| {
        if DISABLED_BUILTIN_OPS.contains(&op.name)
            || (no_network && NO_NETWORK_DISABLED_OPS.contains(op.name))
        {
            op.disable()
        } else {
            op
        }
    });
    let middleware_fn = Some(middleware_fn);
    let ext = Extension { name: "windmill", ops: ops.into(), middleware_fn, ..Default::default() };

    // deno_web's setTimeout puts its delay through `webidl.converters.long`,
    // which wraps at 32 bits: past i32::MAX ms (~24.8 days) the delay comes out
    // negative and fires immediately, so an over-generous setting would abort
    // every fetch on the spot. Cap rather than wrap.
    let fetch_response_timeout_ms = ann
        .fetch_response_timeout_secs
        .unwrap_or_else(default_fetch_response_timeout_secs)
        .saturating_mul(1000)
        .min(i32::MAX as u64);

    let fetch_options = deno_fetch::Options {
        root_cert_store_provider: NATIVE_ROOT_CERT_STORE_PROVIDER.clone(),
        user_agent: ann.useragent.unwrap_or_else(|| "windmill/beta".to_string()),
        proxy: ann.proxy.map(|x| deno_tls::Proxy::Http {
            url: x.0,
            basic_auth: x
                .1
                .map(|(username, password)| deno_tls::BasicAuth { username, password }),
        }),
        ..Default::default()
    };

    // Same list and order as the snapshot (windmill-nativets-snapshot/build.rs); their state follows in
    // `lazy_init_extensions` below, which must match it too.
    let exts: Vec<Extension> = vec![
        deno_telemetry::deno_telemetry::lazy_init(),
        deno_webidl::deno_webidl::lazy_init(),
        deno_web::deno_web::lazy_init(),
        deno_crypto::deno_crypto::lazy_init(),
        deno_fetch::deno_fetch::lazy_init(),
        deno_net::deno_net::lazy_init(),
        fetch::init(),
        ext,
    ];

    let &(snapshot, residual_lazy_js_sources, residual_lazy_esm_sources) =
        RUNTIME_SNAPSHOT
            .get()
            .ok_or_else(|| anyhow::anyhow!("setup_deno_runtime was not called at startup"))?;

    let options = RuntimeOptions {
        is_main: true,
        extensions: exts,
        create_params: Some(
            deno_core::v8::CreateParams::default().heap_limits(0, 1024 * 1024 * 128),
        ),
        startup_snapshot: Some(snapshot),
        residual_lazy_js_sources,
        residual_lazy_esm_sources,
        module_loader: Some(Rc::new(module_loader::BuiltinModuleLoader)),
        validate_import_attributes_cb: Some(Box::new(module_loader::refuse_import_attributes)),
        extension_transpiler: None,
        ..Default::default()
    };

    let (memory_limit_tx, memory_limit_rx) = mpsc::unbounded_channel::<()>();

    let mut js_runtime = {
        let _v8_lock = V8_ISOLATE_CREATE_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        JsRuntime::new(options)
    };

    // Signalling alone does not stop a script that never yields: the receiver is polled on
    // this same thread. Terminate the isolate from the callback; the extra heap returned only
    // lets the termination unwind, since returning no more than the current limit is a fatal
    // out-of-memory that aborts the process.
    let heap_handle = js_runtime.v8_isolate().thread_safe_handle();
    let mut heap_limit_hit = false;
    js_runtime.add_near_heap_limit_callback(move |current, initial| {
        tracing::error!("heap limit reached: {current} {initial}");
        heap_handle.terminate_execution();
        if !heap_limit_hit {
            heap_limit_hit = true;
            if memory_limit_tx.send(()).is_err() {
                tracing::warn!(
                    "memory limit notification channel closed - isolate may already be terminating"
                );
            }
        }
        current + HEAP_LIMIT_UNWIND_HEADROOM
    });

    js_runtime
        .lazy_init_extensions(vec![
            deno_telemetry::deno_telemetry::args(),
            deno_webidl::deno_webidl::args(),
            deno_web::deno_web::args(
                Arc::new(BlobStore::default()),
                None,
                false,
                InMemoryBroadcastChannel::default(),
            ),
            deno_crypto::deno_crypto::args(None),
            deno_fetch::deno_fetch::args(fetch_options),
            deno_net::deno_net::args(None, None),
        ])
        .map_err(windmill_common::error::to_anyhow)?;

    let (log_sender, log_receiver) = mpsc::unbounded_channel::<String>();

    {
        let op_state = js_runtime.op_state();
        let mut op_state = op_state.borrow_mut();
        op_state.put(isolate_permissions(no_network)?);
        op_state.put(MainArgs { args: initial_args });
        op_state.put(LogString::new(log_sender));
    }

    // Per-isolate JS init that can't run in the snapshot (runtime.js executes at
    // snapshot-build time): the wall clock behind performance.timeOrigin and the
    // fetch response timeout are both per-isolate values.
    js_runtime
        .execute_script(
            "<wm_init>",
            format!(
                "globalThis.__wmInitPerIsolate({{ fetchResponseTimeoutMs: {fetch_response_timeout_ms}, noNetwork: {no_network} }})"
            ),
        )
        .map_err(windmill_common::error::to_anyhow)?;

    Ok(CreatedRuntime { js_runtime, log_receiver, memory_limit_rx })
}

// ── Shared module-loading helpers ────────────────────────────────────

pub(crate) async fn load_client_module(
    js_runtime: &mut JsRuntime,
    env_code: &str,
) -> anyhow::Result<()> {
    js_runtime
        .load_side_es_module_from_code(
            &deno_core::resolve_url(module_loader::CLIENT_MODULE)
                .map_err(windmill_common::error::to_anyhow)?,
            format!("{env_code}\n{WINDMILL_CLIENT}"),
        )
        .await
        .map_err(windmill_common::error::to_anyhow)?;
    Ok(())
}

pub(crate) async fn load_user_module(
    js_runtime: &mut JsRuntime,
    source: String,
) -> anyhow::Result<()> {
    use anyhow::Context;
    js_runtime
        .load_side_es_module_from_code(
            &deno_core::resolve_url(module_loader::USER_MODULE)
                .map_err(windmill_common::error::to_anyhow)?,
            source,
        )
        .await
        .context("failed to load module")?;
    Ok(())
}

/// Extract a string result from a resolved V8 global and convert to `Box<RawValue>`.
pub(crate) fn extract_global_string(
    js_runtime: &mut JsRuntime,
    global: v8::Global<v8::Value>,
) -> Result<Box<RawValue>, String> {
    deno_core::scope!(scope, js_runtime);
    let local = v8::Local::new(scope, global);
    match serde_v8::from_v8::<Option<String>>(scope, local) {
        Ok(s) => Ok(unsafe_raw(s.unwrap_or_else(|| "null".to_string()))),
        Err(e) => Err(format!("failed to deserialize result: {e}")),
    }
}

// ── eval_fetch_timeout ───────────────────────────────────────────────

/// Execute a NativeTS script using deno_core/V8.
///
/// Returns `(result, has_stream)` where `has_stream` indicates if the result
/// came from an async iterable stream.
///
/// `otel_initialized` should be `DENO_OTEL_INITIALIZED.load(SeqCst)`.
///
/// The caller (windmill-worker) is responsible for wrapping this in
/// `run_future_with_polling_update_job_poller` for job cancellation/polling.
#[allow(clippy::too_many_arguments)]
pub async fn eval_fetch_timeout(
    env_code: String,
    ts_expr: String,
    js_expr: String,
    args: Option<&Json<std::collections::HashMap<String, Box<RawValue>>>>,
    script_entrypoint_override: Option<String>,
    job_id: Uuid,
    conn: &Connection,
    w_id: &str,
    load_client: bool,
    otel_initialized: bool,
    stream_notifier_update: Option<Arc<dyn Fn() + Send + Sync + 'static>>,
) -> windmill_common::error::Result<(Box<RawValue>, bool)> {
    let isolate_handle: Arc<Mutex<Option<IsolateHandle>>> = Arc::new(Mutex::new(None));
    let _isolate_guard = IsolateDropGuard(isolate_handle.clone());
    let (append_logs_sender, mut append_logs_receiver) = mpsc::unbounded_channel::<String>();
    let (result_stream_sender, mut result_stream_receiver) = mpsc::unbounded_channel::<String>();

    let conn_ = conn.clone();
    let w_id_ = w_id.to_string();
    tokio::spawn(async move {
        while let Some(log) = append_logs_receiver.recv().await {
            windmill_queue::append_logs(&job_id, &w_id_, log, &conn_).await
        }
    });

    let append_result_stream_fn = append_result_stream;
    let conn_ = conn.clone();
    let w_id_ = w_id.to_string();
    tokio::spawn(async move {
        let mut offset = -1;
        while let Some(stream) = result_stream_receiver.recv().await {
            offset += 1;
            if let Err(e) = append_result_stream_fn(&conn_, &w_id_, &job_id, &stream, offset).await
            {
                tracing::error!("failed to append result stream: {e}");
            }
        }
    });

    let parsed_args = windmill_parse_helper::ts_signature_blocking(
        &windmill_parse_helper::ParseCtx::workspace(w_id),
        &ts_expr,
        true,
        false,
        script_entrypoint_override.clone(),
    )?
    .args;
    let spread = parsed_args
        .into_iter()
        .map(|x| {
            args.as_ref()
                .and_then(|args| args.0.get(&x.name).map(|x| x.clone()))
        })
        .collect::<Vec<_>>();

    let ann = get_annotation(&ts_expr);

    #[cfg(not(feature = "enterprise"))]
    if ann.proxy.is_some() {
        return Err(Error::ExecutionErr("Proxy is an EE feature".to_string()).into());
    }

    let mut extra_logs = String::new();
    if ann.no_network {
        extra_logs.push_str("no_network: all network access is denied\n");
    }
    if ann.useragent.is_some() {
        extra_logs.push_str(&format!("useragent: {}\n", ann.useragent.as_ref().unwrap()));
    }
    if ann.proxy.is_some() {
        let (proxy, auth) = ann.proxy.as_ref().unwrap();
        extra_logs.push_str(&format!(
            "proxy: {proxy} (basic auth: {})\n",
            auth.is_some()
        ));
    }

    let w_id_for_tracing = w_id.to_string();
    let result_f = tokio::task::spawn_blocking(move || {
        let CreatedRuntime { mut js_runtime, mut log_receiver, mut memory_limit_rx } =
            create_nativets_runtime(ann, spread)?;

        if otel_initialized {
            if let Err(e) =
                js_runtime.execute_script("<otel_bootstrap>", "globalThis.__bootstrapOtel()")
            {
                tracing::warn!("Failed to bootstrap OTEL telemetry: {}", e);
            }
        }

        *isolate_handle.lock().unwrap_or_else(|e| e.into_inner()) =
            Some(js_runtime.v8_isolate().thread_safe_handle());

        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?;

        let future = async {
            if !extra_logs.is_empty() {
                if let Err(e) = append_logs_sender.send(extra_logs) {
                    tracing::error!("failed to send extra logs: {e}");
                }
            }
            let w_id_for_tracing = w_id_for_tracing;
            // nativets delivers logs in-process, so they never reach the masking in
            // `handle_child::write_lines` and a `console.log` of `$WM_TOKEN` would be
            // persisted verbatim. Mask here rather than in the detached task draining into
            // `append_logs`: this loop normally runs while the job is still registered.
            let mut masker = windmill_common::sensitive_log_masks::JobMasker::new(job_id);
            let handle = tokio::spawn(async move {
                let mut result_stream = String::new();
                let mut is_stream = false;
                while let Some(log) = log_receiver.recv().await {
                    use windmill_common::result_stream::extract_stream_from_logs;
                    use windmill_common::tracing_init::{OTEL_JOB_LOGS, OTEL_PREFIX};

                    let stream = extract_stream_from_logs(&log.trim_end_matches("\n"));

                    // A stream chunk is result data, not a log line — it never reaches
                    // `job_logs`, and `merge_result_stream` can make it the job's result —
                    // so it stays raw wherever it goes, here and in the mirror below.
                    // Deliberately unlike `handle_child`, which streams the masked text.
                    // Routed before masking because the notice is one-shot: spent on a chunk
                    // no sink persists, a later redaction in `job_logs` would go unexplained.
                    let logged = stream.is_none().then(|| masker.mask(&log).into_owned());

                    // Mirror `process_streaming_log_lines` (EE) + the OTEL_JOB_LOGS
                    // hook from handle_child.rs, neither of which runs for nativets
                    // since nativets delivers logs in-process via the log channel.
                    for line in logged.as_deref().unwrap_or(&log).lines() {
                        tracing::info!(
                            target: "windmill:job_log",
                            job_id = %job_id,
                            workspace_id = %w_id_for_tracing,
                            "{line}"
                        );
                        if *OTEL_JOB_LOGS {
                            if let Some(otel_suffix) = line.strip_prefix(OTEL_PREFIX) {
                                tracing::event!(tracing::Level::INFO, otel_suffix);
                            }
                        }
                    }

                    if let Some(stream) = stream {
                        if !is_stream {
                            is_stream = true;
                            if let Some(ref f) = stream_notifier_update {
                                f();
                            }
                        }

                        result_stream.push_str(&stream);
                        if let Err(e) = result_stream_sender.send(stream) {
                            tracing::error!("failed to send result stream: {e}");
                        }
                    } else if let Some(logged) = logged {
                        if let Err(e) = append_logs_sender.send(logged) {
                            tracing::error!("failed to send log: {e}");
                        }
                    }
                }
                if !result_stream.is_empty() {
                    Some(result_stream)
                } else {
                    None
                }
            });

            let r = tokio::select! {
                r = eval_fetch(&mut js_runtime, &js_expr, Some(env_code), script_entrypoint_override, load_client, &job_id, otel_initialized) => Ok(r),
                _ = memory_limit_rx.recv() => Err(Error::ExecutionErr(MEMORY_LIMIT_MSG.to_string()))
            };
            // The heap callback terminates the isolate, so the script usually ends with a
            // termination error before the signal is polled.
            let r = match r {
                Ok(Err(_)) if memory_limit_rx.try_recv().is_ok() => {
                    Err(Error::ExecutionErr(MEMORY_LIMIT_MSG.to_string()))
                }
                r => r,
            };
            *isolate_handle.lock().unwrap_or_else(|e| e.into_inner()) = None;
            drop(js_runtime);
            if let Ok(r) = r {
                match handle.await {
                    Ok(Some(logs)) => {
                        // merge_result_stream: if main result is null but stream exists, use stream
                        match r {
                            Ok(raw) if raw.get() == "null" => Ok((unsafe_raw(logs), true)),
                            Ok(raw) => Ok((raw, true)),
                            Err(e) => Err(e),
                        }
                    }
                    Ok(None) => Ok(r.map(|r| (r, false))?),
                    Err(e) => Err(Error::ExecutionErr(e.to_string())),
                }
            } else {
                r.map(|r| r.map(|r| (r, false)))?
            }
        };
        let r = runtime.block_on(future)?;

        Ok(r) as windmill_common::error::Result<(Box<RawValue>, bool)>
    });

    result_f.await.map_err(windmill_common::error::to_anyhow)?
}

async fn eval_fetch(
    js_runtime: &mut JsRuntime,
    expr: &str,
    env_code: Option<String>,
    script_entrypoint_override: Option<String>,
    load_client: bool,
    job_id: &Uuid,
    otel_initialized: bool,
) -> windmill_common::error::Result<Box<RawValue>> {
    if load_client {
        if let Some(env_code) = env_code.as_ref() {
            load_client_module(js_runtime, env_code).await?;
        }
    }
    let source = format!("{}\n{expr}", env_code.unwrap_or_default());
    if let Err(e) = load_user_module(js_runtime, source.clone()).await {
        write_error_expr(expr, job_id);
        return Err(e.into());
    }

    let result = execute_main(
        js_runtime,
        script_entrypoint_override.as_deref(),
        otel_initialized,
        Some(job_id),
    )
    .await;

    match result {
        Ok(raw) => Ok(raw),
        Err(ExecuteError::Script(msg)) => {
            write_error_expr(expr, job_id);
            Err(Error::ExecutionErr(msg))
        }
        Err(ExecuteError::Js { message, stack, name, source: eval_source }) => {
            write_error_expr(expr, job_id);
            use windmill_common::worker::to_raw_value;
            let stack_head = eval_source.and_then(|(file, line_no)| {
                if file == "file:///eval.ts" {
                    source
                        .lines()
                        .nth(line_no.saturating_sub(1))
                        .map(|l| format!("{l}\n"))
                } else {
                    None
                }
            });
            let stack_s = format!(
                "{}{}",
                stack_head.unwrap_or_default(),
                stack.as_deref().unwrap_or_default()
            );
            let stack = if stack_s.is_empty() {
                None
            } else {
                Some(stack_s)
            };
            Err(Error::ExecutionRawError(to_raw_value(&serde_json::json!({
                "message": message,
                "stack": stack,
                "name": name,
            }))))
        }
    }
}

// ── Shared execution engine ──────────────────────────────────────────

pub(crate) enum ExecuteError {
    /// Non-JS error (V8 internal, init failure, deserialization)
    Script(String),
    /// JS exception with structured error info
    Js {
        message: Option<String>,
        stack: Option<String>,
        name: Option<String>,
        /// (file_name, line_number) from the first stack frame, if in user code
        source: Option<(String, usize)>,
    },
}

/// Execute the `main` function from the already-loaded `eval.ts` module.
///
/// Args must already be set in `MainArgs` in the runtime's OpState.
/// Modules (`windmill.ts` and `eval.ts`) must already be loaded.
pub(crate) async fn execute_main(
    js_runtime: &mut JsRuntime,
    entrypoint: Option<&str>,
    _otel_initialized: bool,
    _job_id: Option<&Uuid>,
) -> Result<Box<RawValue>, ExecuteError> {
    let main_fn = entrypoint.unwrap_or("main");

    #[cfg(all(feature = "private", feature = "enterprise"))]
    let otel_context_inject = if _otel_initialized {
        let trace_id = _job_id
            .map(|id| id.as_simple().to_string())
            .unwrap_or_default();
        format!(
            r#"globalThis.__enterSpan?.({{
    isRecording: () => true,
    spanContext: () => ({{ traceId: "{trace_id}", spanId: "ffffffffffffffff", traceFlags: 1 }})
}});"#
        )
    } else {
        String::new()
    };

    #[cfg(not(all(feature = "private", feature = "enterprise")))]
    let otel_context_inject = "";

    let script = js_runtime
        .execute_script(
            "<anon>",
            format!(
                r#"
function isAsyncIterable(obj) {{
    return obj != null && typeof obj[Symbol.asyncIterator] === 'function';
}}

function processStreamIterative(res) {{
    const iterator = res[Symbol.asyncIterator]();

    function processLoop() {{
        return new Promise(function(resolve) {{
            function step() {{
                iterator.next().then(function(result) {{
                    if (!result.done) {{
                        const chunk = result.value;
                        console.log("WM_STREAM: " + chunk.replace(/\n/g, '\\n'));
                        step();
                    }} else {{
                        resolve("null");
                    }}
                }}).catch(function(error) {{
                    resolve("null");
                }});
            }}
            step();
        }});
    }}

    return processLoop();
}}

{otel_context_inject}

// A slot is `null` only when the arg was not provided: pass `undefined` so the
// parameter default applies (JS defaults ignore `null`), matching the bun runner.
// A provided JSON `null` arrives as the string "null" and stays `null`.
let args = Deno.core.ops.op_get_static_args().map((arg) => arg === null ? undefined : JSON.parse(arg))
import("file:///eval.ts").then((module) => module.{main_fn}(...args))
    .then(res => {{
        if (isAsyncIterable(res)) {{
            return processStreamIterative(res)
        }} else {{
            return JSON.stringify(res ?? null);
        }}
    }})
"#
            ),
        )
        .map_err(|e| ExecuteError::Script(format!("native script initialization: {e}")))?;

    let fut = js_runtime.resolve(script);
    let global = js_runtime
        .with_event_loop_promise(fut, PollEventLoopOptions::default())
        .await;

    match global {
        Ok(global) => {
            extract_global_string(js_runtime, global).map_err(|e| ExecuteError::Script(e))
        }
        Err(e) if matches!(e.as_kind(), CoreErrorKind::Js(_)) => {
            let CoreErrorKind::Js(e) = e.into_kind() else {
                unreachable!("matched as a JS error above")
            };
            let source = e.frames.first().and_then(|f| {
                f.file_name
                    .as_ref()
                    .map(|name| (name.clone(), f.line_number.unwrap_or(1) as usize))
            });
            Err(ExecuteError::Js { message: e.message, stack: e.stack, name: e.name, source })
        }
        Err(e) => Err(ExecuteError::Script(e.print_with_cause())),
    }
}
