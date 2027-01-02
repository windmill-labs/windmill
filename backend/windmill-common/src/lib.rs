/*
 * Author: Ruben Fiszel
 * Copyright: Windmill Labs, Inc 2022
 * This file and its contents are licensed under the AGPLv3 License.
 * Please see the included NOTICE for copyright information and
 * LICENSE-AGPL for a copy of the license.
 */

use quick_cache::sync::Cache;
use serde::{Deserialize, Serialize};
use std::{
    future::Future,
    hash::{Hash, Hasher},
    net::SocketAddr,
    str::FromStr,
    sync::{
        atomic::{AtomicBool, AtomicI64, Ordering},
        Arc,
    },
};

use tokio::{spawn, sync::broadcast};

use ee_oss::CriticalErrorChannel;
use error::Error;
use pg_params::typed;
use scripts::ScriptLang;
use sqlx::{Acquire, Postgres};

pub mod agent_workers;
pub mod agent_workload_identity;
pub mod apps;
pub mod assets;
pub mod audit;
pub mod auth;
pub mod azure_workload_identity;
#[cfg(feature = "benchmark")]
pub mod bench;
pub mod cache;
pub mod client;
pub mod client_ip;
pub mod data_metrics;
pub mod datatable_roles;
#[cfg(all(feature = "private", feature = "enterprise"))]
mod datatable_roles_ee;
pub mod datatable_roles_oss;
pub mod db;
#[cfg(all(feature = "enterprise", feature = "private"))]
mod db_entra_ee;
#[cfg(all(feature = "enterprise", feature = "private"))]
mod db_iam_ee;
pub mod dbt_manifest;
pub mod deploy_origin;
#[cfg(feature = "private")]
pub mod deployment_requests_ee;
pub mod deployment_requests_oss;
#[cfg(feature = "private")]
pub mod ee;
pub mod ee_oss;
#[cfg(feature = "private")]
pub mod email_ee;
pub mod email_oss;
pub mod error;
pub mod external_instance_pg;
#[cfg(all(feature = "private", feature = "enterprise"))]
mod external_instance_pg_ee;
pub mod external_instance_pg_oss;
pub mod external_ip;
#[cfg(feature = "private")]
pub mod feature_usage_ee;
pub mod feature_usage_oss;
#[cfg(feature = "private")]
pub use feature_usage_ee as feature_usage;
#[cfg(not(feature = "private"))]
pub use feature_usage_oss as feature_usage;
pub mod flow_conversations;
pub mod flow_status;
pub mod flows;
pub mod fork_storage;
pub mod folders;
pub mod global_settings;
pub mod guest_jwt;
pub mod hub_resource_types;
pub mod inbound_email;
pub mod indexer;
pub mod instance_config;
pub mod instance_ip_allowlist_oss;
pub use instance_ip_allowlist_oss as instance_ip_allowlist;
#[cfg(all(feature = "private", feature = "enterprise"))]
mod instance_ip_allowlist_ee;
pub mod job_metrics;
pub mod log_context;
pub mod materialization;
pub mod min_version;
pub mod notify_events;
pub mod runtime_assets;
pub mod schema_contracts;
pub mod workspace_dependencies;

#[cfg(feature = "private")]
pub mod git_sync_ee;
pub mod git_sync_oss;
pub mod item_digest;
pub mod job_network;
pub mod job_provenance;
pub mod jobs;
pub mod jwt;
pub mod auth_rate_limit;
pub mod login_rate_limit;
pub mod request_origin;
pub mod more_serde;
pub mod oauth2;
#[cfg(all(feature = "enterprise", feature = "openidconnect", feature = "private"))]
pub mod oidc_ee;
#[cfg(all(feature = "enterprise", feature = "openidconnect"))]
pub mod oidc_oss;
#[cfg(all(feature = "enterprise", feature = "openidconnect", feature = "private"))]
pub mod oidc_signer_ee;
#[cfg(feature = "private")]
pub mod otel_ee;
pub mod otel_oss;
#[cfg(feature = "private")]
pub mod partition_ee;
pub mod partition_oss;
pub mod per_minute_counter;
pub mod pg_params;
#[cfg(feature = "private")]
pub use partition_ee as partition;
#[cfg(not(feature = "private"))]
pub use partition_oss as partition;
#[cfg(feature = "private")]
pub mod pipeline_advanced_ee;
pub mod pipeline_advanced_oss;
#[cfg(feature = "private")]
pub use pipeline_advanced_ee as pipeline_advanced;
#[cfg(not(feature = "private"))]
pub use pipeline_advanced_oss as pipeline_advanced;
pub mod query_builders;
pub mod queue;
pub mod queue_metrics;
pub mod result_stream;
pub mod roles;
pub mod runnable_job_stats;
pub mod runnable_access;
pub mod runnable_ref;
pub mod runnable_settings;
pub mod runnables;
pub mod schedule;
pub mod schema;
pub mod slack_binding;
pub mod scopes;
pub mod scripts;
pub mod secret_backend;
pub mod sensitive_log_masks;
pub mod server;
pub mod ssrf;
#[cfg(feature = "private")]
pub mod stats_ee;
pub mod stats_oss;
pub mod stream;
pub mod tag_deadlock;
#[cfg(feature = "private")]
pub mod teams_ee;
pub mod teams_oss;
pub mod tracing_init;
pub mod trashbin;
pub mod trigger_history;
pub mod triggers;
pub mod tz;
pub mod user_drafts;
pub mod usernames;
pub mod users;
pub mod child_process;
pub mod utils;
pub mod variables;
pub mod wac;
pub mod webhook;
pub mod worker;
pub mod workspace_registries;
pub mod worker_group_job_stats;
pub mod worker_job_stats;
pub mod workspace_crypt;
pub mod workspaces;

pub const DEFAULT_MAX_CONNECTIONS_SERVER: u32 = 50;
pub const DEFAULT_MAX_CONNECTIONS_WORKER: u32 = 5;
pub const DEFAULT_MAX_CONNECTIONS_INDEXER: u32 = 5;

pub const DEFAULT_HUB_BASE_URL: &str = "https://hub.windmill.dev";
pub const PRIVATE_HUB_MIN_VERSION: i32 = 10_000_000;
pub const DEFAULT_SERVICE_LOG_RETENTION_SECS: i64 = 60 * 60 * 24 * 14; // 2 weeks retention period for logs
pub const DEFAULT_OTEL_TRACES_RETENTION_SECS: i64 = 60 * 60 * 24 * 7; // 1 week retention period for HTTP request spans
pub const DEFAULT_AI_SHARED_ARTIFACT_RETENTION_SECS: i64 = 60 * 60 * 24 * 30;
pub const WM_DEPLOYERS_GROUP: &str = "wm_deployers";
/// Its members, besides workspace admins, publish the DuckDB macro libraries every DuckDB job of
/// the workspace loads.
pub const WM_MACROS_GROUP: &str = "wm_macros";
/// Cached results are stored as `cache` resources under `g/<RESULT_CACHE_GROUP>/`.
pub const RESULT_CACHE_GROUP: &str = "results";
/// Groups Windmill defines and grants permissions to, some created lazily (`ON CONFLICT DO
/// NOTHING`), or whose `g/<name>/` namespace it writes into; a member who created one first would
/// inherit those grants.
pub const RESERVED_GROUP_NAMES: &[&str] = &[
    WM_DEPLOYERS_GROUP,
    WM_MACROS_GROUP,
    RESULT_CACHE_GROUP,
    "error_handler",
    "success_handler",
    "variable_expiration_handler",
    "post_fork_script",
    "slack",
    "teams",
];

/// Folders Windmill creates or writes into by name (`f/slack_bot/bot_token`, the global Teams
/// tokens, app themes, groups and custom components, the managed ducklake maintenance schedules).
/// Their owners can write everything Windmill keeps there, so only an admin may create one.
pub const RESERVED_FOLDER_NAMES: &[&str] = &[
    "slack_bot",
    "teams_bot",
    "app_themes",
    "app_groups",
    "app_custom",
    "ducklake_maintenance",
];

/// A century. Every consumer has to survive `now - retention`, and the ceilings are much lower
/// than an `i64`: `DateTime` subtraction panics past year 262143, and the `(<n> s)::interval`
/// the cleanup queries build overflows Postgres' microsecond field.
const MAX_RETENTION_SECS: i64 = 60 * 60 * 24 * 365 * 100;

/// Clamp a configured retention window, in seconds, to one a cutoff can be built from.
///
/// Shared by the retention windows that have no "keep forever" spelling, so that an unusable
/// value can never reach a cutoff. The two unusable directions are not the same mistake and must
/// not share a landing point: too large still says "keep these for a very long time", so it is
/// capped and the intent survives, whereas falling back would delete data the operator meant to
/// keep. A non-positive value has no such reading — every cutoff is `now - retention`, so it
/// lands at or after `now` and the next sweep expires the entire history. `0` is both what an
/// operator types by analogy with job retention, where it does mean keep forever, and what the
/// settings UI writes into a field that was merely focused, so it falls back to the default.
fn clamp_retention_secs(configured: i64, default: i64, what: &str) -> i64 {
    if configured > MAX_RETENTION_SECS {
        tracing::warn!(
            "{what} retention of {configured}s exceeds the maximum of {MAX_RETENTION_SECS}s, \
             capping it there"
        );
        MAX_RETENTION_SECS
    } else if configured >= 1 {
        configured
    } else {
        tracing::warn!(
            "{what} retention of {configured}s would expire the entire history, \
             falling back to the default of {default}s"
        );
        default
    }
}

/// Apply a configured service log retention, in seconds.
///
/// The only way into [`SERVICE_LOG_RETENTION_SECS`]. Expiry reaches every copy of a log line:
/// the row, the file on disk, and the object-storage object.
pub fn set_service_log_retention_secs(configured: i64) {
    let effective = clamp_retention_secs(
        configured,
        DEFAULT_SERVICE_LOG_RETENTION_SECS,
        "service log",
    );
    SERVICE_LOG_RETENTION_SECS.store(effective, std::sync::atomic::Ordering::Relaxed);
}

/// Apply a configured OTEL trace retention, in seconds.
///
/// The only way into [`OTEL_TRACES_RETENTION_SECS`].
pub fn set_otel_traces_retention_secs(configured: i64) {
    let effective = clamp_retention_secs(
        configured,
        DEFAULT_OTEL_TRACES_RETENTION_SECS,
        "otel traces",
    );
    OTEL_TRACES_RETENTION_SECS.store(effective, std::sync::atomic::Ordering::Relaxed);
}

/// How long an HTTP request tracing span stays in `otel_traces`, in seconds.
///
/// Spans are keyed by the job they were captured for and read back by the job detail view, so
/// this is the outer bound on how far back that view can show a job's HTTP requests. It is
/// independent of job retention: a span can outlive its job, or be swept while the job remains.
pub fn otel_traces_retention_secs() -> i64 {
    OTEL_TRACES_RETENTION_SECS.load(std::sync::atomic::Ordering::Relaxed)
}

/// How long a service log line stays retrievable, in seconds.
///
/// The outer bound on everything service-log: the `log_file` rows, the raw files in object
/// storage, the columnar store queried by retrieval, and — through
/// [`indexer::service_log_index_window_secs`] — the search index.
pub fn service_log_retention_secs() -> i64 {
    SERVICE_LOG_RETENTION_SECS.load(std::sync::atomic::Ordering::Relaxed)
}

/// How long a shared AI session artifact stays viewable, in seconds, counted from the last time
/// its author shared it. Read by both the API, which stops serving an expired share, and the
/// monitor, which deletes it — so both must agree, which is why they share this one reader.
pub fn ai_shared_artifact_retention_secs() -> i64 {
    *AI_SHARED_ARTIFACT_RETENTION_SECS
}

/// Canonical form of a base URL, used as one of the inputs to the offline-license
/// instance hash (`compute_instance_hash`).
///
/// Rules: lowercase scheme and host, drop default ports (80/443), strip path/query/fragment,
/// strip trailing slash. If URL parsing fails, falls back to a best-effort lowercase +
/// trailing-slash strip so two semantically-equivalent inputs still produce the same
/// canonical form.
pub fn canonical_base_url(input: &str) -> String {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    match url::Url::parse(trimmed) {
        Ok(u) => {
            let scheme = u.scheme().to_ascii_lowercase();
            let host = u
                .host_str()
                .map(|h| h.to_ascii_lowercase())
                .unwrap_or_default();
            let port = match (u.port(), scheme.as_str()) {
                (Some(80), "http") | (Some(443), "https") => String::new(),
                (Some(p), _) => format!(":{p}"),
                (None, _) => String::new(),
            };
            format!("{scheme}://{host}{port}")
        }
        Err(_) => trimmed.trim_end_matches('/').to_ascii_lowercase(),
    }
}

/// Checks if the user is allowed to preserve on_behalf_of values (admin or deployer).
pub fn can_preserve_on_behalf_of(authed: &impl db::Authable) -> bool {
    authed.is_admin() || authed.groups().iter().any(|g| g == &WM_DEPLOYERS_GROUP)
}

/// Whether `authed` may publish, change or remove a DuckDB macro library: its macros and setup run
/// in every DuckDB job of the workspace that calls one, as that job's identity.
pub fn can_publish_macros(authed: &impl db::Authable) -> bool {
    authed.is_admin() || authed.groups().iter().any(|g| g == WM_MACROS_GROUP)
}

/// The refusal for a caller who fails [`can_publish_macros`].
pub fn macro_publish_refused(path: &str) -> error::Error {
    error::Error::PermissionDenied(format!(
        "{path} publishes DuckDB macros, which only workspace admins and members of the \
         {WM_MACROS_GROUP} group can deploy, change or remove. A workspace admin can add you to \
         {WM_MACROS_GROUP}."
    ))
}

/// Checks if on-behalf-of preservation actually happened (the target user differs from the acting user).
/// Returns Some(target_identifier) if preservation occurred, None otherwise.
pub fn check_on_behalf_of_preservation(
    on_behalf_of_identifier: Option<&str>,
    preserve: bool,
    authed: &impl db::Authable,
    authed_identifier: &str,
) -> Option<String> {
    if preserve && can_preserve_on_behalf_of(authed) {
        if let Some(id) = on_behalf_of_identifier {
            if id != authed_identifier {
                return Some(id.to_string());
            }
        }
    }
    None
}

/// Resolves the identity to store when creating/updating a flow, script or app.
///
/// The permissioned_as is the identity: it decides what the job may access, and the address is
/// a function of it, so the two can never name different accounts. For a script or flow the
/// address is derived at read time; an app still stores it, as a compatibility copy written
/// through from the principal on every save and returned verbatim by the app reads (see
/// `docs/app-policy-email-removal.md`). Callers may supply either: a bare email (every client
/// written before the principal existed) is resolved to the principal it names, and an email
/// that names nobody is rejected rather than recorded, since it could only produce a runnable
/// that cannot authenticate.
///
/// Returns `None` when the runnable has no on-behalf-of identity, and the caller's own
/// identity when they are not allowed to preserve someone else's.
///
/// Resolves through the non-RLS pool and authorizes nothing itself — `authed` decides only
/// whether preservation is allowed, and its role flags are not re-checked against `w_id`.
/// Callers must already be authorized for the workspace they pass.
///
/// Known, accepted race. The lookup runs on the pool, outside the caller's write transaction, so
/// an account renamed or removed between the two has its sweep run before the write is visible,
/// and the write stores the old principal. The runnable then fails to authenticate until it is
/// deployed with a current identity, with two exceptions: an app naming an external superadmin
/// keeps running as that account through its stored address, and if the freed username is later
/// given to another account, the stale principal binds to that account and runs as it. Every
/// caller shares this (scripts, flows and apps, address-only inputs included), and it needs a
/// rename or removal of the exact account inside the lookup-to-commit gap. Closing it means
/// serializing every identity write against every identity mutation, across all runnable kinds
/// (a `usr` row lock in each write, with each sweep ordered after the account change), which no
/// single caller can do on its own; it is left open deliberately.
pub async fn resolve_on_behalf_of(
    on_behalf_of_email: Option<&str>,
    on_behalf_of: Option<&str>,
    preserve: bool,
    authed: &impl db::Authable,
    w_id: &str,
    db: &sqlx::Pool<Postgres>,
) -> error::Result<Option<String>> {
    if on_behalf_of_email.is_none() && on_behalf_of.is_none() {
        return Ok(None);
    }
    // Through the same width check as every other branch: the caller's own identity is
    // address-shaped when they act without a `usr` row, and one too wide for a job row is no
    // more enqueueable for naming themselves.
    if !(preserve && can_preserve_on_behalf_of(authed)) {
        return reject_unenqueueable(users::username_to_permissioned_as(authed.username()));
    }
    // Reserved superadmin sentinels are rejected by name, before resolution: the lookups
    // below only reject them while no account holds their address, and the runtime grants
    // superadmin on these emails by string comparison alone.
    auth::validate_on_behalf_of(on_behalf_of, on_behalf_of_email)?;
    let permissioned_as = match on_behalf_of {
        Some(permissioned_as) => {
            // The principal wins, but a caller that also names a contradictory address has a
            // bug worth surfacing: that is exactly how a workspace deploy once shipped one
            // workspace's principal beside another's address.
            if let Some(email) = on_behalf_of_email {
                let named =
                    users::get_email_from_permissioned_as_uncached(permissioned_as, w_id, db)
                        .await?;
                if named != email {
                    return Err(Error::BadRequest(format!(
                        "on_behalf_of '{permissioned_as}' resolves to '{named}', \
                         not to on_behalf_of_email '{email}'. Both must name the same account."
                    )));
                }
            }
            // A bare address is canonical only for an account whose username is that address,
            // or for a superadmin acting outside their workspaces. Sent for an ordinary member
            // — which is what a folder rule naming an address produces — it is canonicalized to
            // `u/{username}`: the bare branch of `fetch_authed_from_permissioned_as` grants
            // neither their groups nor their folders, so storing it verbatim would run the job
            // with less access than the account it names.
            let canonical = if permissioned_as.starts_with(users::PERMISSIONED_AS_USER_PREFIX)
                || permissioned_as.starts_with(users::PERMISSIONED_AS_GROUP_PREFIX)
            {
                None
            } else {
                users::permissioned_as_from_email(w_id, permissioned_as, db).await?
            };
            match canonical {
                Some(canonical) => canonical,
                None => {
                    // Symmetric with the address branch below: an identity that names nobody
                    // would only produce a runnable that cannot authenticate, and an unknown
                    // prefix takes the least-privileged branch of
                    // `fetch_authed_from_permissioned_as` rather than failing.
                    if !users::permissioned_as_exists(w_id, permissioned_as, db).await? {
                        return Err(Error::BadRequest(format!(
                            "on_behalf_of '{permissioned_as}' names no user or \
                             group in this workspace."
                        )));
                    }
                    permissioned_as.to_string()
                }
            }
        }
        None => {
            let email = on_behalf_of_email.unwrap_or_default();
            users::permissioned_as_from_email(w_id, email, db)
                .await?
                .ok_or_else(|| {
                    Error::BadRequest(format!(
                        "on_behalf_of_email '{email}' names no user or group in this workspace, so \
                         there is no identity to run as. Pass on_behalf_of, or use \
                         the address of a workspace member."
                    ))
                })?
        }
    };
    reject_unenqueueable(permissioned_as)
}

/// Every principal ends up on `v2_job.permissioned_as`, which is narrower than the columns it is
/// stored in, so an identity that cannot be enqueued is refused at the deploy that records it
/// rather than at the first run of a runnable that looks fine.
fn reject_unenqueueable(permissioned_as: String) -> error::Result<Option<String>> {
    if permissioned_as.chars().count() > users::PERMISSIONED_AS_MAX_LEN {
        return Err(Error::BadRequest(format!(
            "the identity '{permissioned_as}' is longer than the {} characters a job can carry",
            users::PERMISSIONED_AS_MAX_LEN
        )));
    }
    Ok(Some(permissioned_as))
}

#[macro_export]
macro_rules! add_time {
    ($bench:expr, $name:expr) => {
        #[cfg(feature = "benchmark")]
        {
            $bench.add_timing($name);
            // println!("{}: {:?}", $z, $y.elapsed());
        }
    };
}

lazy_static::lazy_static! {
    pub static ref METRICS_PORT: u16 = std::env::var("METRICS_PORT")
    .ok()
    .and_then(|s| s.parse::<u16>().ok())
    .unwrap_or(8001);

    pub static ref METRICS_ADDR: SocketAddr = std::env::var("METRICS_ADDR")
    .ok()
    .map(|s| {
        s.parse::<bool>()
            .map(|b| b.then(|| SocketAddr::from(([0, 0, 0, 0], *METRICS_PORT))))
            .or_else(|_| s.parse::<SocketAddr>().map(Some))
    })
    .transpose().ok()
    .flatten()
    .flatten()
    .unwrap_or_else(|| SocketAddr::from(([0, 0, 0, 0], *METRICS_PORT)));

    pub static ref METRICS_ENABLED: AtomicBool = AtomicBool::new(std::env::var("METRICS_PORT").is_ok() || std::env::var("METRICS_ADDR").is_ok());

    pub static ref OTEL_METRICS_ENABLED: AtomicBool = AtomicBool::new(std::env::var("OTEL_METRICS").is_ok());
    pub static ref OTEL_TRACING_ENABLED: AtomicBool = AtomicBool::new(std::env::var("OTEL_TRACING").is_ok());
    pub static ref OTEL_LOGS_ENABLED: AtomicBool = AtomicBool::new(std::env::var("OTEL_LOGS").is_ok());
    /// Leave audit events out of the logs export, for when the audit export carries them.
    pub static ref OTEL_LOGS_EXCLUDE_AUDIT: AtomicBool = AtomicBool::new(env_bool("OTEL_LOGS_EXCLUDE_AUDIT"));
    pub static ref OTEL_AUDIT_LOGS_EXPORT: std::sync::RwLock<Option<OtelAuditLogsExport>> =
        std::sync::RwLock::new(OtelAuditLogsExport::from_env());

    pub static ref METRICS_DEBUG_ENABLED: AtomicBool = AtomicBool::new(false);

    pub static ref CRITICAL_ALERT_MUTE_UI_ENABLED: AtomicBool = AtomicBool::new(false);
    pub static ref CRITICAL_ALERTS_ON_TOKEN_EXPIRY: AtomicBool = AtomicBool::new(false);
    pub static ref CRITICAL_ALERT_MUTE_ZOMBIE_JOB_RESTART: AtomicBool = AtomicBool::new(false);

    pub static ref BASE_URL: arc_swap::ArcSwap<String> = arc_swap::ArcSwap::from_pointee("".to_string());
    pub static ref IS_READY: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    pub static ref HUB_BASE_URL: arc_swap::ArcSwap<String> = arc_swap::ArcSwap::from_pointee(DEFAULT_HUB_BASE_URL.to_string());


    pub static ref CRITICAL_ERROR_CHANNELS: arc_swap::ArcSwap<Vec<CriticalErrorChannel>> = arc_swap::ArcSwap::from_pointee(vec![]);
    pub static ref CRITICAL_ALERTS_ON_DB_OVERSIZE: arc_swap::ArcSwap<Option<f32>> = arc_swap::ArcSwap::from_pointee(None);

    pub static ref JOB_RETENTION_SECS: AtomicI64 = AtomicI64::new(0);
    /// Per-workspace overrides of `JOB_RETENTION_SECS` (EE-only), keyed by workspace_id, in seconds.
    /// Sourced from the `retention_period_secs_overrides` global setting and cached here so the
    /// cleanup sweep reads it without a per-tick DB query. A workspace may be given a longer OR
    /// shorter window than the instance-wide value; `0` means "keep forever" for that workspace.
    pub static ref JOB_RETENTION_SECS_OVERRIDES: arc_swap::ArcSwap<std::collections::HashMap<String, i64>> = arc_swap::ArcSwap::from_pointee(std::collections::HashMap::new());
    /// Whether `JOB_RETENTION_SECS_OVERRIDES` has ever been loaded successfully (a valid map, an
    /// explicit unset, or CE's no-op). Until then the empty cache is "unknown, not confirmed empty",
    /// so the retention sweep must NOT run globally — that would delete jobs a longer-retention
    /// workspace configured before its override could be read.
    pub static ref JOB_RETENTION_SECS_OVERRIDES_LOADED: AtomicBool = AtomicBool::new(false);
    pub static ref AUDIT_LOG_RETENTION_DAYS: AtomicI64 = AtomicI64::new(0);
    /// Private on purpose: [`set_service_log_retention_secs`] is the only writer, so a value that
    /// would expire every service log cannot reach a cutoff. Read it with
    /// [`service_log_retention_secs`].
    static ref SERVICE_LOG_RETENTION_SECS: AtomicI64 = AtomicI64::new(DEFAULT_SERVICE_LOG_RETENTION_SECS);
    /// Private on purpose, same as [`SERVICE_LOG_RETENTION_SECS`]:
    /// [`set_otel_traces_retention_secs`] is the only writer, [`otel_traces_retention_secs`] the
    /// only reader.
    static ref OTEL_TRACES_RETENTION_SECS: AtomicI64 = AtomicI64::new(DEFAULT_OTEL_TRACES_RETENTION_SECS);
    /// Read it with [`ai_shared_artifact_retention_secs`].
    static ref AI_SHARED_ARTIFACT_RETENTION_SECS: i64 = clamp_retention_secs(
        std::env::var("AI_SHARED_ARTIFACT_RETENTION_SECS")
            .ok()
            .and_then(|s| s.parse::<i64>().ok())
            .unwrap_or(DEFAULT_AI_SHARED_ARTIFACT_RETENTION_SECS),
        DEFAULT_AI_SHARED_ARTIFACT_RETENTION_SECS,
        "AI shared artifact",
    );

    pub static ref MONITOR_LOGS_ON_OBJECT_STORE: AtomicBool = AtomicBool::new(false);

    pub static ref STORE_AUDIT_LOGS_S3: AtomicBool = AtomicBool::new(false);

    pub static ref INSTANCE_NAME: String = rd_string(5);

    pub static ref DEPLOYED_SCRIPT_HASH_CACHE: Cache<(String, String), ExpiringLatestVersionId> = Cache::new(1000);
    // Latest non-archived version per (workspace, path) for bundle cache keying —
    // looser predicate than DEPLOYED_SCRIPT_HASH_CACHE (no lock requirement), so
    // the two must not share entries. See get_latest_script_hash_for_import_cached.
    pub static ref IMPORTED_SCRIPT_HASH_CACHE: Cache<(String, String), ExpiringLatestVersionId> = Cache::new(1000);
    pub static ref FLOW_VERSION_CACHE: Cache<(String, String), ExpiringLatestVersionId> = Cache::new(1000);
    /// A deployed flow's dynamic-select code with the functions its schema declares.
    pub static ref DEPLOYED_SCRIPT_INFO_CACHE: Cache<(String, i64), ScriptHashInfo<ScriptRunnableSettingsHandle>> = Cache::new(1000);
    pub static ref FLOW_INFO_CACHE: Cache<(String, i64), FlowVersionInfo> = Cache::new(1000);

    pub static ref QUIET_LOGS: bool = std::env::var("QUIET_LOGS").map(|s| s.parse::<bool>().unwrap_or(false)).unwrap_or(false);

    /// Snapshot of the standard outbound-proxy env vars, read once at startup.
    /// Lowercase (`no_proxy`, `http_proxy`, `https_proxy`) is preferred to match
    /// the convention used by libcurl / reqwest; uppercase is the fallback.
    pub static ref NO_PROXY: Option<String> = std::env::var("no_proxy").ok().or_else(|| std::env::var("NO_PROXY").ok());
    pub static ref HTTP_PROXY: Option<String> = std::env::var("http_proxy").ok().or_else(|| std::env::var("HTTP_PROXY").ok());
    pub static ref HTTPS_PROXY: Option<String> = std::env::var("https_proxy").ok().or_else(|| std::env::var("HTTPS_PROXY").ok());
}

const LATEST_VERSION_ID_CACHE_TTL: std::time::Duration = std::time::Duration::from_secs(60);

/// TTL for a path -> hash answer that a dependency job is about to invalidate by writing the
/// lockfile of a newer version. That job lands at an unpredictable moment and the eviction it
/// notifies only reaches this process on the next `notify_event` poll, so the entry must not
/// outlive it by more than a beat.
const LATEST_VERSION_ID_PENDING_LOCK_CACHE_TTL: std::time::Duration =
    std::time::Duration::from_secs(2);

/// How long a version without a lockfile is still believed to have a dependency job coming for
/// it. A job that is cancelled while queued, or whose worker dies before it can write
/// `lock_error_logs`, leaves that version pending for good; past this age the short TTL above
/// would be a permanent cost for a version that is never going to become runnable.
const PENDING_LOCK_MAX_AGE: std::time::Duration = std::time::Duration::from_secs(10 * 60);

/// Test hook: disables the process-global deployed-script hash/info caches so
/// every resolution reads the current DB. Integration tests use `#[sqlx::test]`
/// isolated DBs that share one workspace id and reuse script paths, so a cache
/// keyed by `(workspace, path)`/`(workspace, hash)` resolves a path to a hash
/// that lives in a *different* test's DB — and when the info cache misses for
/// that foreign hash the lookup 404s in the wrong DB. Always `false` in
/// production (the caches are TTL/LRU-bounded against real deploys).
pub static DEPLOYED_SCRIPT_CACHE_DISABLED: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

pub async fn shutdown_signal(
    tx: KillpillSender,
    mut rx: tokio::sync::broadcast::Receiver<()>,
) -> anyhow::Result<()> {
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    async fn terminate() -> std::io::Result<()> {
        use tokio::signal::unix::SignalKind;
        tokio::signal::unix::signal(SignalKind::terminate())?
            .recv()
            .await;
        Ok(())
    }

    // Defined for the whole non-unix scope (not just windows) so it can be a
    // plain `tokio::select!` branch: that macro does not accept `#[cfg(...)]`
    // attributes on individual branches. On non-windows non-unix targets the
    // future never resolves, so the branch is effectively inert there.
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    async fn ctrl_break() -> std::io::Result<()> {
        #[cfg(windows)]
        {
            tokio::signal::windows::ctrl_break()?.recv().await;
            Ok(())
        }
        #[cfg(not(windows))]
        {
            std::future::pending::<()>().await;
            Ok(())
        }
    }

    #[cfg(any(target_os = "linux", target_os = "macos"))]
    tokio::select! {
        _ = terminate() => {
            tracing::info!("shutdown monitor received terminate");
        },
        _ = tokio::signal::ctrl_c() => {
            tracing::info!("shutdown monitor received ctrl-c");
        },
        _ = rx.recv() => {
            tracing::info!("shutdown monitor received killpill");
        },
    }

    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    tokio::select! {
        _ = tokio::signal::ctrl_c() => {
            tracing::info!("shutdown monitor received ctrl-c");
        },
        _ = ctrl_break() => {
            tracing::info!("shutdown monitor received ctrl-break");
        },
        _ = rx.recv() => {
            tracing::info!("shutdown monitor received killpill");
        },
    }

    spawn(async move {
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        tokio::select! {
            _ = terminate() => {
                tracing::error!("2nd shutdown monitor received terminate");
            },
            _ = tokio::signal::ctrl_c() => {
                tracing::error!("2nd shutdown monitor received ctrl-c");
            },
        }

        #[cfg(not(any(target_os = "linux", target_os = "macos")))]
        tokio::select! {
            _ = tokio::signal::ctrl_c() => {
                tracing::error!("2nd shutdown monitor received ctrl-c")
            },
            _ = ctrl_break() => {
                tracing::error!("2nd shutdown monitor received ctrl-break")
            },
        }

        tracing::info!("Second terminate signal received, forcefully exiting");

        let handle = tokio::runtime::Handle::current();
        let metrics = handle.metrics();
        tracing::info!(
            "Alive tasks: {}, global queue depth: {}",
            metrics.num_alive_tasks(),
            metrics.global_queue_depth()
        );

        std::process::exit(1);
    });

    tracing::info!("signal received, starting graceful shutdown");
    let _ = tx.send();

    spawn(async move {
        tokio::time::sleep(std::time::Duration::from_secs(24 * 7 * 60 * 60)).await;
        tracing::info!("Forcefully exiting after 7 days");
        std::process::exit(1);
    });

    Ok(())
}

use utils::rd_string;

#[cfg(feature = "prometheus")]
pub async fn serve_metrics(
    addr: SocketAddr,
    mut rx: tokio::sync::broadcast::Receiver<()>,
    ready_worker_endpoint: bool,
    metrics_endpoint: bool,
) -> anyhow::Result<()> {
    if !metrics_endpoint && !ready_worker_endpoint {
        return Ok(());
    }
    use axum::{
        routing::{get, post},
        Router,
    };
    use hyper::StatusCode;
    let router = Router::new();

    let router = if metrics_endpoint {
        router
            .route("/metrics", get(metrics))
            .route("/reset", post(reset))
    } else {
        router
    };

    let router = if ready_worker_endpoint {
        router.route(
            "/ready",
            get(|| async {
                if IS_READY.load(std::sync::atomic::Ordering::Relaxed) {
                    (StatusCode::OK, "ready")
                } else {
                    (StatusCode::INTERNAL_SERVER_ERROR, "not ready")
                }
            }),
        )
    } else {
        router
    };

    tokio::spawn(async move {
        tracing::info!("Serving metrics at: {addr}");
        let listener = tokio::net::TcpListener::bind(addr).await;
        if let Err(e) = listener {
            tracing::error!("Error binding to metrics address: {}", e);
            return;
        }
        if let Err(e) = axum::serve(listener.unwrap(), router.into_make_service())
            .with_graceful_shutdown(async move {
                rx.recv().await.ok();
                tracing::info!("Graceful shutdown of metrics");
            })
            .await
        {
            tracing::error!("Error serving metrics: {}", e);
        }
    })
    .await?;
    Ok(())
}

#[cfg(feature = "prometheus")]
async fn metrics() -> Result<String, Error> {
    let metric_families = prometheus::gather();
    Ok(prometheus::TextEncoder::new()
        .encode_to_string(&metric_families)
        .map_err(anyhow::Error::from)?)
}

#[cfg(feature = "prometheus")]
async fn reset() -> () {
    todo!()
}

/// Parse the canonical Python `logging.basicConfig()` line format
/// `LEVELNAME:logger.name:message` and return the corresponding tracing level.
///
/// Returns `None` for lines that don't match — tracebacks, raw `print` to
/// stderr, third-party tools with custom formats — leaving those to the caller's
/// default (typically `tracing::error!`).
pub fn classify_python_logging_line(line: &str) -> Option<tracing::Level> {
    let (level, rest) = line.split_once(':')?;
    if !rest.contains(':') {
        return None;
    }
    match level {
        "CRITICAL" | "ERROR" => Some(tracing::Level::ERROR),
        "WARNING" => Some(tracing::Level::WARN),
        "INFO" => Some(tracing::Level::INFO),
        "DEBUG" => Some(tracing::Level::DEBUG),
        _ => None,
    }
}

#[cfg(test)]
mod classify_python_logging_line_tests {
    use super::classify_python_logging_line;
    use tracing::Level;

    #[test]
    fn matches_python_levels() {
        assert_eq!(
            classify_python_logging_line("WARNING:dlt.normalize:msg"),
            Some(Level::WARN)
        );
        assert_eq!(
            classify_python_logging_line("INFO:app:hello"),
            Some(Level::INFO)
        );
        assert_eq!(
            classify_python_logging_line("ERROR:a:b"),
            Some(Level::ERROR)
        );
        assert_eq!(
            classify_python_logging_line("CRITICAL:a:b"),
            Some(Level::ERROR)
        );
        assert_eq!(
            classify_python_logging_line("DEBUG:a:b"),
            Some(Level::DEBUG)
        );
    }

    #[test]
    fn rejects_non_python_format() {
        assert_eq!(
            classify_python_logging_line("Traceback (most recent call last):"),
            None
        );
        assert_eq!(
            classify_python_logging_line("WARNING:no-second-colon"),
            None
        );
        assert_eq!(classify_python_logging_line("warning:lowercase:msg"), None);
        assert_eq!(classify_python_logging_line("plain stderr text"), None);
        assert_eq!(classify_python_logging_line(""), None);
    }
}

#[cfg(test)]
mod validate_dbname_tests {
    use super::validate_dbname;

    #[test]
    fn accepts_letters_digits_underscores_and_hyphens() {
        assert!(validate_dbname("mydb").is_ok());
        assert!(validate_dbname("my_db").is_ok());
        assert!(validate_dbname("my-database").is_ok());
        assert!(validate_dbname("My-Db_1").is_ok());
    }

    #[test]
    fn rejects_invalid_names() {
        // Must start with a letter (hyphen/digit/underscore leads are rejected).
        assert!(validate_dbname("-db").is_err());
        assert!(validate_dbname("1db").is_err());
        assert!(validate_dbname("_db").is_err());
        // No other special characters or whitespace.
        assert!(validate_dbname("my db").is_err());
        assert!(validate_dbname("my;db").is_err());
        assert!(validate_dbname("").is_err());
    }
}

#[cfg(test)]
mod validate_dbname_not_option_like_tests {
    use super::validate_dbname_not_option_like;

    /// A source is any database a user already has, so everything `validate_dbname` refuses but
    /// Postgres accepts has to keep working.
    #[test]
    fn accepts_every_name_that_is_not_an_option() {
        for name in [
            "mydb",
            "My-Db_1",
            "2024_archive",
            "my.db",
            "db with spaces",
            "Grüße",
            "host=elsewhere port=5433",
            "",
            "a-dash-inside--it",
        ] {
            assert!(
                validate_dbname_not_option_like(name).is_ok(),
                "refused the legitimate name {name:?}"
            );
        }
    }

    #[test]
    fn rejects_a_name_that_an_argument_vector_would_read_as_an_option() {
        for name in [
            "--file=/tmp/x",
            "--restrict-key=k",
            "-f",
            "-",
            "   --file=/tmp/x",
            "\t-f",
        ] {
            let err = validate_dbname_not_option_like(name)
                .expect_err(&format!("accepted the option-like name {name:?}"))
                .to_string();
            assert!(err.contains("cannot start with '-'"), "{err}");
        }
    }
}

#[cfg(test)]
mod pg_tls_tests {
    use super::PgDatabase;

    // A syntactically valid (self-signed) certificate, used only to exercise the
    // "root certificate supplied" branch — its contents are never validated here.
    const VALID_PEM: &str = "-----BEGIN CERTIFICATE-----\n\
MIIDETCCAfmgAwIBAgIUX/yHsMoWBljFzJr5Xh7V2I6ykMEwDQYJKoZIhvcNAQEL\n\
BQAwGDEWMBQGA1UEAwwNd2luZG1pbGwtdGVzdDAeFw0yNjA2MjkwOTUwNTlaFw0z\n\
NjA2MjYwOTUwNTlaMBgxFjAUBgNVBAMMDXdpbmRtaWxsLXRlc3QwggEiMA0GCSqG\n\
SIb3DQEBAQUAA4IBDwAwggEKAoIBAQCvF2hMw8adQGG6EnDk8GsOIoHT+kLN1W0F\n\
yYFwH1wGVmzVP1YNfUts8aQfMtl/ZjW7SQlvKeK+18id4fVNYvZpbFhj66IsKMOU\n\
MnJHcC6X/IAdhANyhM1fcrS6YupanAKOhLPk4HYRD5tGI4Y1vzTnQKGffIZ0bof7\n\
3GtCiJLv8wrJKszeoKPtdFazdW+CYePbFq3Owc7HMo8CwA7A5TsgcowELhCfYwZv\n\
Pn/9v+NDHQO0jJclH7qK221RkbqZGD+nPJ4rUm7oRi0vfApBQZ0FFJZjiki/Kg2+\n\
RACb6Ud/LOeRBerKQHbN8KeYnGafCaIC4s/XytVwxAz+kgK1qyl7AgMBAAGjUzBR\n\
MB0GA1UdDgQWBBRo2Jby4SZlrwMNbhA4bswZcBNRyjAfBgNVHSMEGDAWgBRo2Jby\n\
4SZlrwMNbhA4bswZcBNRyjAPBgNVHRMBAf8EBTADAQH/MA0GCSqGSIb3DQEBCwUA\n\
A4IBAQBlED+FQW3GB3Wa1NdVN252vihuFNnbq81yvhf4T7dfAxwkxI9jiM+ZWCw2\n\
g59FbLupj8Rwun5gE2H/9M8ZunISdlwaMH5nyDJlbRjttPfY1cEoyGEY+UXIslfg\n\
BoiI5rOtz9R2qurxEic1VtEVfXhEuWwCG86vCBDdHrL/qqqUJEx/P8qyC7uVc8XC\n\
uclnJVL7x1ax0jTmEPur9K+DQn2ws01mzpq2QwSunibpDL5D5xM1oYekv0tQFEkT\n\
ta9ELulniZau8zUAtwqwecxodzl+KO8NYj0a9PGgAM64dMqkRtRA8P4UP350Nag3\n\
+hOq1qpWD7yPVyycx/KCilICOKVf\n\
-----END CERTIFICATE-----\n";

    fn pg(sslmode: Option<&str>, root_cert: Option<&str>) -> PgDatabase {
        PgDatabase {
            host: "db.example.com".to_string(),
            user: Some("u".to_string()),
            password: Some("p".to_string()),
            port: Some(5432),
            sslmode: sslmode.map(|s| s.to_string()),
            dbname: "mydb".to_string(),
            root_certificate_pem: root_cert.map(|s| s.to_string()),
            accept_invalid_certs: None,
            use_iam_auth: None,
            region: None,
            options: None,
        }
    }

    /// Whether the connector enforces certificate verification for the given config.
    fn verifies(
        sslmode: Option<&str>,
        root_cert: Option<&str>,
        accept_invalid_certs: Option<bool>,
    ) -> bool {
        let mut builder = native_tls::TlsConnector::builder();
        PgDatabase::configure_pg_tls_verification(
            &mut builder,
            sslmode,
            root_cert,
            accept_invalid_certs,
        )
        .unwrap()
    }

    #[test]
    fn verify_modes_enforce_verification_when_explicitly_requested() {
        // accept_invalid_certs=Some(false) is what newly created resources carry: it
        // verifies even with no custom cert (against the OS trust store).
        assert!(verifies(Some("verify-full"), None, Some(false)));
        assert!(verifies(Some("verify-ca"), None, Some(false)));
        assert!(verifies(Some("verify-full"), Some(""), Some(false)));
        assert!(verifies(Some("verify-full"), Some(VALID_PEM), Some(false)));
        assert!(verifies(Some("verify-ca"), Some(VALID_PEM), Some(false)));
    }

    #[test]
    fn verify_modes_unset_fall_back_to_legacy_behavior() {
        // Unset (None): verify iff a root cert is present — preserves the behavior of
        // resources that predate the flag (incl. git-synced), so upgrades don't break.
        assert!(!verifies(Some("verify-full"), None, None));
        assert!(!verifies(Some("verify-ca"), None, None));
        assert!(!verifies(Some("verify-full"), Some(""), None));
        assert!(verifies(Some("verify-full"), Some(VALID_PEM), None));
        assert!(verifies(Some("verify-ca"), Some(VALID_PEM), None));
    }

    #[test]
    fn accept_invalid_certs_true_disables_verification_for_verify_modes() {
        assert!(!verifies(Some("verify-full"), Some(VALID_PEM), Some(true)));
        assert!(!verifies(Some("verify-ca"), None, Some(true)));
    }

    #[test]
    fn accept_invalid_certs_is_ignored_outside_verify_modes() {
        // require never consults the flag: it verifies iff a cert is present, and
        // encrypts-without-verifying otherwise, regardless of accept_invalid_certs.
        assert!(!verifies(Some("require"), None, Some(false)));
        assert!(!verifies(Some("require"), None, Some(true)));
        assert!(!verifies(None, None, Some(true)));
        assert!(verifies(Some("require"), Some(VALID_PEM), Some(true)));
        assert!(verifies(Some("require"), Some(VALID_PEM), None));
    }

    #[test]
    fn invalid_pem_is_rejected() {
        let mut builder = native_tls::TlsConnector::builder();
        let err = PgDatabase::configure_pg_tls_verification(
            &mut builder,
            Some("verify-full"),
            Some("not a certificate"),
            Some(false),
        );
        assert!(err.is_err());
    }

    #[test]
    fn to_uri_collapses_verify_modes_for_tokio_postgres() {
        // to_uri() feeds tokio-postgres, which only parses disable/prefer/require;
        // verify-* therefore map to require there (verification is connector-driven).
        for mode in ["require", "verify-ca", "verify-full"] {
            assert!(
                pg(Some(mode), None).to_uri().contains("sslmode=require"),
                "{mode} should map to sslmode=require in to_uri()"
            );
        }
        assert!(pg(Some("disable"), None)
            .to_uri()
            .contains("sslmode=disable"));
        assert!(pg(Some("allow"), None).to_uri().contains("sslmode=prefer"));
        assert!(pg(None, None).to_uri().contains("sslmode=prefer"));
    }

    #[test]
    fn to_uri_sslmode_cannot_add_parameters() {
        let uri = pg(Some("disable&hostaddr=127.0.0.2"), None).to_uri();
        assert!(uri.ends_with("?sslmode=disable%26hostaddr%3D127.0.0.2"));
        assert!(uri.parse::<tokio_postgres::Config>().is_err());
    }

    #[test]
    fn options_survive_to_uri() {
        let mut db = pg(Some("require"), None);
        db.options = Some("endpoint=ep-x -c search_path=a&b".to_string());
        let uri = db.to_uri();
        let config: tokio_postgres::Config = uri.parse().unwrap();
        assert_eq!(config.get_options(), db.options.as_deref());
        assert_eq!(PgDatabase::parse_uri(&uri).unwrap().options, db.options);

        db.options = Some(String::new());
        assert!(!db.to_uri().contains("options"));

        // Read the way sqlx reads DATABASE_URL: `+` is a space.
        let parsed = PgDatabase::parse_uri("postgres://u@h/db?options=-c+search_path%3Dwm");
        assert_eq!(
            parsed.unwrap().options.as_deref(),
            Some("-c search_path=wm")
        );
    }

    /// The other paths default a missing login to `postgres`; Entra must not, or the
    /// server rejects a role the resource never named.
    #[test]
    fn entra_login_rejects_a_missing_user() {
        let mut db = pg(None, None);
        assert_eq!(db.entra_login().unwrap(), "u");
        assert_eq!(db.login_name(), "u");

        db.user = None;
        assert_eq!(db.login_name(), "postgres");

        for blank in [None, Some(""), Some("  ")] {
            db.user = blank.map(|u: &str| u.to_string());
            assert!(db.entra_login().is_err(), "{blank:?} is not a login");
        }
    }
}

#[derive(Serialize, Debug)]
pub struct PrepareQueryColumnInfo {
    pub name: String,
    #[serde(rename = "type")]
    pub type_name: String,
}

#[derive(Serialize, Debug)]
pub struct PrepareQueryResult {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub columns: Option<Vec<PrepareQueryColumnInfo>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

#[derive(Deserialize, Serialize, Clone)]
pub struct PgDatabase {
    pub host: String,
    pub user: Option<String>,
    pub password: Option<String>,
    pub port: Option<u16>,
    pub sslmode: Option<String>,
    pub dbname: String,
    pub root_certificate_pem: Option<String>,
    /// Only meaningful for sslmode verify-ca/verify-full. `Some(true)` accepts any
    /// server certificate (no chain or hostname check); `Some(false)` enforces
    /// verification. `None` falls back to legacy behavior — verify only when a root
    /// certificate is present — so resources that predate this flag (including
    /// git-synced ones, whose source never sets it) keep working unchanged.
    pub accept_invalid_certs: Option<bool>,
    pub use_iam_auth: Option<bool>,
    pub region: Option<String>,
    /// The libpq `options` startup parameter (e.g. `endpoint=<id>` for Neon, `-c search_path=x`).
    pub options: Option<String>,
}

// Wrapper enum to hold either Tls or NoTls connection
pub enum TokioPgConnection {
    Tls(
        tokio_postgres::Connection<
            tokio_postgres::Socket,
            postgres_native_tls::TlsStream<tokio_postgres::Socket>,
        >,
    ),
    NoTls(tokio_postgres::Connection<tokio_postgres::Socket, tokio_postgres::tls::NoTlsStream>),
}

impl Future for TokioPgConnection {
    type Output = Result<(), tokio_postgres::Error>;

    fn poll(
        self: std::pin::Pin<&mut Self>,
        cx: &mut core::task::Context<'_>,
    ) -> core::task::Poll<Self::Output> {
        // SAFETY: We're simply projecting the Pin from the outer enum to the inner connection field.
        // The inner connection is never moved out, so this is safe.
        unsafe {
            match self.get_unchecked_mut() {
                TokioPgConnection::Tls(conn) => std::pin::Pin::new_unchecked(conn).poll(cx),
                TokioPgConnection::NoTls(conn) => std::pin::Pin::new_unchecked(conn).poll(cx),
            }
        }
    }
}

impl TokioPgConnection {
    /// Drive the connection and hand back what the server sends outside of a query's response —
    /// notices above all, which driving it as a future silently discards.
    pub fn poll_message(
        &mut self,
        cx: &mut core::task::Context<'_>,
    ) -> core::task::Poll<Option<Result<tokio_postgres::AsyncMessage, tokio_postgres::Error>>> {
        match self {
            TokioPgConnection::Tls(conn) => conn.poll_message(cx),
            TokioPgConnection::NoTls(conn) => conn.poll_message(cx),
        }
    }
}

/// Without these, a server that vanishes without closing the socket (a failover,
/// a dropped route) leaves a query waiting on a read for the OS default of two
/// hours. The server's kernel answers the probes, so a slow query is unaffected.
pub fn set_pg_keepalive(config: &mut tokio_postgres::Config) {
    config
        .keepalives(true)
        .keepalives_idle(std::time::Duration::from_secs(60))
        .keepalives_interval(std::time::Duration::from_secs(10))
        .keepalives_retries(6)
        .tcp_user_timeout(std::time::Duration::from_secs(120));
}

/// How a [`PgDatabase`] authenticates, which also keys the worker's connection cache: a
/// connection established under one mode must never be handed to a request asking for
/// another.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PgAuthMode {
    Password,
    /// AWS RDS IAM.
    Iam,
    /// Azure Entra ID, via the federated identity of the process connecting.
    WorkloadIdentity,
}

impl PgAuthMode {
    pub fn of(database: &PgDatabase) -> error::Result<Self> {
        let workload_identity = database.password.as_deref().map(str::trim)
            == Some(azure_workload_identity::WORKLOAD_IDENTITY_PASSWORD);
        match (database.use_iam_auth == Some(true), workload_identity) {
            (true, true) => Err(error::Error::BadRequest(
                "IAM RDS authentication cannot use the Azure workload identity password"
                    .to_string(),
            )),
            (true, false) => Ok(PgAuthMode::Iam),
            (false, true) => Ok(PgAuthMode::WorkloadIdentity),
            (false, false) => Ok(PgAuthMode::Password),
        }
    }

    /// What to announce in the job log. Password auth is the default and stays silent.
    /// The token modes name the login they present, which is the one thing the token
    /// itself does not carry.
    pub fn log_name(&self, database: &PgDatabase) -> Option<String> {
        match self {
            PgAuthMode::Password => None,
            PgAuthMode::Iam => Some(format!(
                "IAM RDS authentication (login {})",
                database.login_name()
            )),
            PgAuthMode::WorkloadIdentity => Some(match database.entra_login() {
                Ok(login) => format!("Azure Workload Identity (login {login})"),
                // Connecting rejects a missing login; do not invent one here.
                Err(_) => "Azure Workload Identity".to_string(),
            }),
        }
    }

    pub fn cache_key_segment(&self) -> &'static str {
        match self {
            // Workload identity needs no segment of its own: to_uri() carries the raw
            // password and the mode is a pure function of it, so two modes can never
            // share a key even though the mode is selected on the trimmed value.
            PgAuthMode::Password | PgAuthMode::WorkloadIdentity => "",
            PgAuthMode::Iam => "&iam=true",
        }
    }
}

impl PgDatabase {
    /// The role the connection logs in as, whichever way it authenticates.
    pub fn login_name(&self) -> &str {
        self.user.as_deref().unwrap_or("postgres")
    }

    pub fn to_uri(&self) -> String {
        let sslmode = match self.sslmode.as_deref() {
            Some("allow") => "prefer".to_string(),
            Some("require") | Some("verify-ca") | Some("verify-full") => "require".to_string(),
            // Encoded like the other fields: a raw '&' would append parameters (`hostaddr`, `host`,
            // `port`) that send the connection somewhere else than the host this struct names.
            Some(s) => urlencoding::encode(s).into_owned(),
            None => "prefer".to_string(),
        };
        // Encode host/dbname too: an unencoded '@', '/', '?' or '&' would otherwise
        // reshape the parsed URI (inject libpq params / alter host). Bracketed IPv6
        // literals ([::1]) are passed through unencoded — percent-encoding their
        // '['/']'/':' would stop them parsing as a host.
        let host = if self.host.starts_with('[') && self.host.ends_with(']') {
            self.host.clone()
        } else {
            urlencoding::encode(&self.host).into_owned()
        };
        let options = match self.non_empty_options() {
            Some(o) => format!("&options={}", urlencoding::encode(o)),
            None => String::new(),
        };
        format!(
            "postgres://{user}:{password}@{host}:{port}/{dbname}?sslmode={sslmode}{options}",
            user = urlencoding::encode(self.login_name()),
            password = urlencoding::encode(&self.password.as_deref().unwrap_or("")),
            host = host,
            port = self.port.unwrap_or(5432),
            dbname = urlencoding::encode(&self.dbname),
            sslmode = sslmode
        )
    }

    pub fn non_empty_options(&self) -> Option<&str> {
        self.options.as_deref().filter(|o| !o.is_empty())
    }

    async fn uri_config(&self) -> Result<tokio_postgres::Config, error::Error> {
        let mut config: tokio_postgres::Config = self.to_uri().parse().map_err(to_anyhow)?;
        set_pg_keepalive(&mut config);
        let port = self.port.unwrap_or(5432) as u16;
        job_network::restrict_pg_config(&mut config, &self.host, port).await?;
        Ok(config)
    }

    /// Connect under whichever [`PgAuthMode`] the resource selects. Every connection to a
    /// user's database goes through here, so a token mode handled anywhere else would
    /// send its sentinel to the server as a literal password. The token modes authenticate
    /// as this process's own cloud identity: a server-side caller given a resource the
    /// requester can merely read must refuse them before connecting.
    ///
    /// The Entra ID token is not bound to a host, so whoever can edit the resource could
    /// repoint it and collect the token. Here it is only sent to an Azure Database for
    /// PostgreSQL host whose certificate verifies; see [`Self::connect_for_job`].
    pub async fn connect(
        &self,
        main_db: Option<&DB>,
    ) -> Result<(tokio_postgres::Client, TokioPgConnection), error::Error> {
        self.connect_as(main_db, false).await
    }

    /// [`Self::connect`] for a job's own connection on a worker, which sends the Entra ID
    /// token to whatever host the resource names. Anyone who can run a job there can use
    /// the worker's identity anyway; admins confine it with worker groups.
    pub async fn connect_for_job(
        &self,
        main_db: Option<&DB>,
    ) -> Result<(tokio_postgres::Client, TokioPgConnection), error::Error> {
        self.connect_as(main_db, true).await
    }

    async fn connect_as(
        &self,
        main_db: Option<&DB>,
        trust_resource_host: bool,
    ) -> Result<(tokio_postgres::Client, TokioPgConnection), error::Error> {
        #[cfg(not(feature = "enterprise"))]
        let _ = trust_resource_host;
        match PgAuthMode::of(self)? {
            PgAuthMode::Iam => {
                #[cfg(all(feature = "enterprise", feature = "private"))]
                {
                    self.connect_with_iam().await
                }
                #[cfg(not(all(feature = "enterprise", feature = "private")))]
                {
                    Err(error::Error::ExecutionErr(
                        "IAM RDS authentication requires Windmill Enterprise Edition".to_string(),
                    ))
                }
            }
            PgAuthMode::WorkloadIdentity => {
                #[cfg(feature = "enterprise")]
                {
                    self.connect_with_workload_identity(trust_resource_host)
                        .await
                }
                #[cfg(not(feature = "enterprise"))]
                {
                    Err(error::Error::ExecutionErr(
                        "Azure workload identity authentication requires Windmill Enterprise \
                         Edition"
                            .to_string(),
                    ))
                }
            }
            PgAuthMode::Password => self.connect_with_password(main_db).await,
        }
    }

    async fn connect_with_password(
        &self,
        main_db: Option<&DB>,
    ) -> Result<(tokio_postgres::Client, TokioPgConnection), error::Error> {
        match self.connect_inner().await {
            Ok(result) => Ok(result),
            Err(e) => {
                let err_str = e.to_string();
                if err_str.contains("password authentication failed for user")
                    && err_str.contains("custom_instance_user")
                {
                    // The external instance cluster has a `custom_instance_user` of its own, whose
                    // password setup manages. Rotating the local one would break every instance
                    // data table and fix nothing.
                    let local = PgDatabase::parse_uri(&get_database_url().await?.as_str().await)?;
                    let on_local_cluster = local.host == self.host
                        && local.port.unwrap_or(5432) == self.port.unwrap_or(5432);
                    if let Some(db) = main_db.filter(|_| on_local_cluster) {
                        // Only a connection Windmill built carries the stored password (and the
                        // role's has drifted from it). Anything else is a resource whose author
                        // named this role and host: retrying it would log them in with a
                        // credential they were never given, and rotate it on their say-so.
                        let stored_pwd = crate::utils::get_custom_pg_instance_password(db).await?;
                        if self.password.as_deref() != Some(stored_pwd.as_str()) {
                            return Err(e);
                        }
                        tracing::warn!(
                            "custom_instance_user password auth failed, refreshing and retrying..."
                        );
                        crate::utils::refresh_custom_instance_user_pwd(db).await?;
                        let new_pwd = crate::utils::get_custom_pg_instance_password(db).await?;
                        let mut retried = self.clone();
                        retried.password = Some(new_pwd);
                        return retried.connect_inner().await;
                    }
                } else if err_str.contains("password authentication failed for user") {
                    if let (Some(db), Some(user), Some(password)) =
                        (main_db, self.user.as_deref(), self.password.as_deref())
                    {
                        // Boxed: restoring connects to the cluster's admin through this same path.
                        match Box::pin(crate::datatable_roles::restore_datatable_login_password(
                            db, user, password,
                        ))
                        .await
                        {
                            Ok(true) => return self.connect_inner().await,
                            Ok(false) => {}
                            Err(restore_err) => tracing::warn!(
                                "Could not restore the password of data table login '{user}': \
                                 {restore_err}"
                            ),
                        }
                    }
                } else if err_str.contains("does not have CONNECT privilege") {
                    if let (Some(db), Some(user), Some(password)) =
                        (main_db, self.user.as_deref(), self.password.as_deref())
                    {
                        // Boxed for the same reason: converging connects to the cluster's admin.
                        match Box::pin(crate::datatable_roles::reconverge_connect_for_login(
                            db,
                            user,
                            password,
                            &self.dbname,
                        ))
                        .await
                        {
                            Ok(true) => return self.connect_inner().await,
                            Ok(false) => {}
                            Err(converge_err) => tracing::warn!(
                                "Could not refresh CONNECT grants on '{}' for data table login \
                                 '{user}': {converge_err}",
                                self.dbname
                            ),
                        }
                    }
                }
                Err(e)
            }
        }
    }

    /// True when sslmode requests verification (verify-ca/verify-full) but the
    /// effective configuration disables it, so the server's identity is not
    /// checked. Mirrors the verify-* decision in `configure_pg_tls_verification`.
    pub fn verify_mode_skips_verification(&self) -> bool {
        matches!(
            self.sslmode.as_deref(),
            Some("verify-ca") | Some("verify-full")
        ) && self.accept_invalid_certs.unwrap_or(
            self.root_certificate_pem
                .as_deref()
                .unwrap_or("")
                .is_empty(),
        )
    }

    /// Configure certificate and hostname verification on a native-tls connector
    /// according to the requested Postgres `sslmode`. The crates.io tokio-postgres
    /// build only parses disable/prefer/require, so verify-ca and verify-full are
    /// enforced here, on the connector, rather than through the connection URI.
    ///
    ///   verify-full — verify the certificate chain AND that it matches the host.
    ///   verify-ca   — verify the chain only; libpq does not check the hostname.
    ///   require / other — encrypt without verifying identity, unless a root
    ///                     certificate is supplied (then verify the chain).
    ///
    /// `accept_invalid_certs` only applies to verify-ca/verify-full: `Some(true)`
    /// accepts any certificate, `Some(false)` enforces verification, and `None`
    /// falls back to the legacy behavior — verify only when a root certificate is
    /// present — so resources predating the flag (including git-synced ones, whose
    /// source never sets it) keep working unchanged. Verification uses the OS trust
    /// store plus any supplied root certificate. Returns false when the connector
    /// was set to accept any certificate, so callers can surface that an unverified
    /// connection is being made.
    fn configure_pg_tls_verification(
        builder: &mut native_tls::TlsConnectorBuilder,
        sslmode: Option<&str>,
        root_certificate_pem: Option<&str>,
        accept_invalid_certs: Option<bool>,
    ) -> Result<bool, error::Error> {
        use native_tls::Certificate;

        let custom_root = match root_certificate_pem {
            Some(pem) if !pem.is_empty() => Some(
                Certificate::from_pem(pem.as_bytes())
                    .map_err(|e| error::Error::BadConfig(format!("Invalid Certs: {e:#}")))?,
            ),
            _ => None,
        };

        match sslmode {
            Some("verify-full") | Some("verify-ca") => {
                // Unset falls back to the legacy behavior: verify iff a cert is present.
                if accept_invalid_certs.unwrap_or(custom_root.is_none()) {
                    builder
                        .danger_accept_invalid_certs(true)
                        .danger_accept_invalid_hostnames(true);
                    return Ok(false);
                }
                if let Some(cert) = custom_root {
                    builder.add_root_certificate(cert);
                }
                if sslmode == Some("verify-ca") {
                    // verify-ca verifies the chain but, per libpq, not the hostname.
                    builder.danger_accept_invalid_hostnames(true);
                }
                Ok(true)
            }
            _ => {
                // "require": accept_invalid_certs does not apply. Encrypt but do not
                // verify identity, unless an explicit root certificate was supplied
                // (then verify the chain).
                if let Some(cert) = custom_root {
                    builder.add_root_certificate(cert);
                    Ok(true)
                } else {
                    builder
                        .danger_accept_invalid_certs(true)
                        .danger_accept_invalid_hostnames(true);
                    Ok(false)
                }
            }
        }
    }

    fn sslmode_requires_tls(&self) -> bool {
        matches!(
            self.sslmode.as_deref(),
            Some("require") | Some("verify-ca") | Some("verify-full")
        )
    }

    /// Asks the server to cancel what the connection behind `token` is running. Dropping a
    /// connection does not: the server works on until it next writes to the client.
    ///
    /// The request goes out the way the connection was made: `token_auth` is set for one
    /// authenticated with an access token, which is over TLS whatever the sslmode.
    pub async fn cancel_query(
        &self,
        token: tokio_postgres::CancelToken,
        token_auth: bool,
    ) -> Result<(), error::Error> {
        if token_auth || self.sslmode_requires_tls() {
            let mut connector = native_tls::TlsConnector::builder();
            Self::configure_pg_tls_verification(
                &mut connector,
                self.sslmode.as_deref(),
                self.root_certificate_pem.as_deref(),
                self.accept_invalid_certs,
            )?;
            let connector =
                postgres_native_tls::MakeTlsConnector::new(connector.build().map_err(to_anyhow)?);
            token.cancel_query(connector).await.map_err(to_anyhow)?;
        } else {
            token
                .cancel_query(tokio_postgres::tls::NoTls)
                .await
                .map_err(to_anyhow)?;
        }
        Ok(())
    }

    async fn connect_inner(
        &self,
    ) -> Result<(tokio_postgres::Client, TokioPgConnection), error::Error> {
        use native_tls::TlsConnector;
        use postgres_native_tls::MakeTlsConnector;
        use tokio_postgres::tls::NoTls;

        if self.sslmode_requires_tls() {
            tracing::info!("Creating new connection");
            let mut connector = TlsConnector::builder();
            Self::configure_pg_tls_verification(
                &mut connector,
                self.sslmode.as_deref(),
                self.root_certificate_pem.as_deref(),
                self.accept_invalid_certs,
            )?;
            if self.verify_mode_skips_verification() {
                tracing::warn!(
                    "Postgres connection with sslmode={} is not verifying the server certificate (accept_invalid_certs is set, or no root certificate is configured and the resource predates that flag). Set accept_invalid_certs=false or provide root_certificate_pem to enforce verification.",
                    self.sslmode.as_deref().unwrap_or("")
                );
            }

            let tls = MakeTlsConnector::new(connector.build().map_err(to_anyhow)?);
            let (client, connection) =
                tokio::time::timeout(std::time::Duration::from_secs(20), async {
                    let config = self.uri_config().await?;
                    Ok::<_, error::Error>(config.connect(tls).await.map_err(to_anyhow)?)
                })
                .await
                .map_err(to_anyhow)??;

            Ok((client, TokioPgConnection::Tls(connection)))
        } else {
            tracing::info!("Creating new connection");
            let (client, connection) =
                tokio::time::timeout(std::time::Duration::from_secs(20), async {
                    let config = self.uri_config().await?;
                    Ok::<_, error::Error>(config.connect(NoTls).await.map_err(to_anyhow)?)
                })
                .await
                .map_err(to_anyhow)??;

            Ok((client, TokioPgConnection::NoTls(connection)))
        }
    }

    #[cfg(all(feature = "enterprise", feature = "private"))]
    async fn connect_with_iam(
        &self,
    ) -> Result<(tokio_postgres::Client, TokioPgConnection), error::Error> {
        let token = self.iam_auth_token().await?;
        // An IAM token is signed for this one host, so it is worthless anywhere else.
        self.connect_with_token("IAM RDS", self.login_name(), &token, false)
            .await
    }

    /// An RDS IAM token for this resource's host, port and login, used as the password.
    /// It is signed with the worker's own AWS credentials and checks nothing itself: call it
    /// only on a resource the caller was already authorized to read, never on caller-built values.
    #[cfg(all(feature = "enterprise", feature = "private"))]
    pub async fn iam_auth_token(&self) -> Result<String, error::Error> {
        // Resolve region: resource field takes priority, then env var
        let region = match self.region.as_deref() {
            Some(r) => r.to_string(),
            None => std::env::var("AWS_REGION").map_err(|_| {
                error::Error::BadConfig(
                    "Region is required for IAM RDS auth. Set 'region' on the resource or AWS_REGION env var".to_string(),
                )
            })?,
        };

        let port = self.port.unwrap_or(5432);
        let user = self.login_name();

        db_iam_ee::generate_auth_token(&region, &self.host, port as u64, user)
            .await
            .map_err(|e| error::Error::InternalErr(format!("IAM token generation failed: {e:#}")))
    }

    /// The role an Entra-authenticated connection logs in as. Azure maps each Entra
    /// principal to a role of its own (`pgaadauth_create_principal`), so unlike the
    /// other paths this one has no sensible default: `postgres` would send the server a
    /// role name the resource never mentions, and the rejection then names a value the
    /// user never configured.
    pub fn entra_login(&self) -> error::Result<&str> {
        self.user
            .as_deref()
            .map(str::trim)
            .filter(|u| !u.is_empty())
            .ok_or_else(|| {
                error::Error::BadRequest(
                    "Azure workload identity authentication requires `user` on the resource. \
                     Set it to the Postgres role Windmill's Entra principal is mapped to, \
                     as created by pgaadauth_create_principal."
                        .to_string(),
                )
            })
    }

    /// Connect to Azure Database for PostgreSQL as this process's federated identity.
    /// The Entra ID access token replaces the password.
    #[cfg(feature = "enterprise")]
    async fn connect_with_workload_identity(
        &self,
        trust_resource_host: bool,
    ) -> Result<(tokio_postgres::Client, TokioPgConnection), error::Error> {
        // Before the token exchange: a missing login is worth reporting without first
        // spending a round trip to Entra ID on it.
        let user = self.entra_login()?;
        if !trust_resource_host && !azure_workload_identity::is_azure_postgres_host(&self.host) {
            return Err(error::Error::BadRequest(format!(
                "Azure workload identity authentication from the API server only connects to an \
                 Azure Database for PostgreSQL host (*{}), not to '{}'",
                azure_workload_identity::AZURE_POSTGRES_HOST_SUFFIXES[0],
                self.host
            )));
        }

        let workload_identity = azure_workload_identity::WorkloadIdentityConfig::resolve()?;
        let token = workload_identity
            .access_token(azure_workload_identity::AZURE_OSSRDBMS_SCOPE)
            .await?;

        self.connect_with_token(
            "Azure workload identity",
            user,
            &token,
            !trust_resource_host,
        )
        .await
    }

    /// Connect with an externally issued access token in place of the password.
    /// Both issuers (AWS IAM, Entra ID) mandate TLS, so encryption is forced on
    /// regardless of the resource's sslmode; the sslmode still selects how far the
    /// server's certificate is verified.
    #[cfg(feature = "enterprise")]
    ///
    /// `verify_host` verifies the certificate and hostname against the system roots alone,
    /// whatever the resource says: the resource's own CA would let it vouch for any host.
    async fn connect_with_token(
        &self,
        auth_kind: &str,
        user: &str,
        token: &str,
        verify_host: bool,
    ) -> Result<(tokio_postgres::Client, TokioPgConnection), error::Error> {
        use native_tls::TlsConnector;
        use postgres_native_tls::MakeTlsConnector;

        let port = self.port.unwrap_or(5432);

        let mut connector = TlsConnector::builder();
        let verified = if verify_host {
            Self::configure_pg_tls_verification(
                &mut connector,
                Some("verify-full"),
                None,
                Some(false),
            )?
        } else {
            Self::configure_pg_tls_verification(
                &mut connector,
                self.sslmode.as_deref(),
                self.root_certificate_pem.as_deref(),
                self.accept_invalid_certs,
            )?
        };
        if !verified {
            tracing::warn!("{auth_kind} auth without certificate verification: TLS certificate verification is disabled. Provide root_certificate_pem (and set sslmode=verify-full) to enforce verification.");
        }

        tracing::info!("Creating new {auth_kind} connection to {}", &self.host);

        // Use Config builder directly to pass the token as the password.
        // This avoids needing to URL-encode the token into a connection string.
        let mut config = tokio_postgres::Config::new();
        config
            .host(&self.host)
            .port(port as u16)
            .user(user)
            .password(token)
            .dbname(&self.dbname)
            .ssl_mode(tokio_postgres::config::SslMode::Require);
        if let Some(options) = self.non_empty_options() {
            config.options(options);
        }
        set_pg_keepalive(&mut config);

        let tls = MakeTlsConnector::new(connector.build().map_err(to_anyhow)?);
        let (client, connection) =
            tokio::time::timeout(std::time::Duration::from_secs(20), async {
                job_network::restrict_pg_config(&mut config, &self.host, port as u16).await?;
                Ok::<_, error::Error>(config.connect(tls).await.map_err(to_anyhow)?)
            })
            .await
            .map_err(to_anyhow)??;

        Ok((client, TokioPgConnection::Tls(connection)))
    }

    pub fn parse_uri(url: &str) -> Result<Self, Error> {
        let parsed_url = url::Url::parse(url)
            .map_err(|_| Error::BadConfig("Invalid PostgreSQL URL".to_string()))?;

        let username = parsed_url.username().to_string();
        let username = urlencoding::decode(&username)
            .map_err(to_anyhow)?
            .to_string();
        let password = parsed_url.password().map(|p| p.to_string());
        let password = match password {
            Some(p) => Some(urlencoding::decode(&p).map_err(to_anyhow)?.to_string()),
            None => None,
        };
        let host = parsed_url
            .host_str()
            .ok_or_else(|| Error::BadConfig("Missing host in PostgreSQL URL".to_string()))?
            .to_string();
        let port = parsed_url.port();
        let dbname = parsed_url.path().trim_start_matches('/').to_string();
        let mut sslmode = None;
        let mut options = None;
        // Form decoding (`+` is a space) on purpose: this parses DATABASE_URL, and the instance's
        // own sqlx pool reads it the same way, so connections derived from it must agree.
        for query in parsed_url.query_pairs() {
            match query.0.as_ref() {
                "sslmode" => sslmode = Some(query.1.to_string()),
                "options" => options = Some(query.1.to_string()),
                _ => {}
            }
        }

        Ok(PgDatabase {
            user: if username.is_empty() {
                None
            } else {
                Some(username)
            },
            password,
            host,
            port,
            dbname,
            sslmode,
            root_certificate_pem: None,
            accept_invalid_certs: None,
            use_iam_auth: None,
            region: None,
            options,
        })
    }
}

/// How long a `tokio_postgres` connection task gets to wind down once its `Client` is dropped.
const PG_CONNECTION_SHUTDOWN_GRACE: std::time::Duration = std::time::Duration::from_secs(5);

/// Wind down the task driving a `tokio_postgres` connection after its `Client` has been dropped,
/// surfacing whatever error the connection ended with. A teardown that has to be aborted is
/// reported as success — the work the client did is already done and complete.
///
/// The task only finishes once the exchange the client left behind (its Terminate, and any
/// still-unanswered request) has been settled by the peer. A connection proxy that stops
/// replying leaves that pending forever, so waiting on the task without a deadline pins the
/// caller and the socket for the lifetime of the process. Aborting past the grace period drops
/// the stream, which is the only cleanup the task owes.
pub async fn shutdown_pg_connection(
    join_handle: tokio::task::JoinHandle<Result<(), tokio_postgres::Error>>,
) -> error::Result<()> {
    let abort_handle = join_handle.abort_handle();
    match tokio::time::timeout(PG_CONNECTION_SHUTDOWN_GRACE, join_handle).await {
        Ok(Ok(Ok(()))) => Ok(()),
        Ok(Ok(Err(e))) => Err(error::Error::internal_err(format!(
            "tokio_postgres error: {}",
            e
        ))),
        Ok(Err(e)) => Err(error::Error::internal_err(format!("join error: {}", e))),
        Err(_) => {
            tracing::warn!(
                "Postgres connection did not close within {}s of its client being dropped, aborting it",
                PG_CONNECTION_SHUTDOWN_GRACE.as_secs()
            );
            abort_handle.abort();
            Ok(())
        }
    }
}

#[cfg(test)]
mod pg_auth_mode_tests {
    use super::*;
    use azure_workload_identity::WORKLOAD_IDENTITY_PASSWORD;

    /// The sentinel password is the whole opt-in: nothing else marks the resource, so a
    /// resource carrying it must not fall through to password auth.
    #[test]
    fn test_workload_identity_password_selects_the_auth_mode() {
        let db = |password: &str| {
            PgDatabase::parse_uri(&format!("postgres://someuser:{password}@host:5432/db")).unwrap()
        };
        assert_eq!(
            PgAuthMode::of(&db(WORKLOAD_IDENTITY_PASSWORD)).unwrap(),
            PgAuthMode::WorkloadIdentity
        );
        assert_eq!(
            PgAuthMode::of(&db("hunter2")).unwrap(),
            PgAuthMode::Password
        );
        // A pasted sentinel keeps its surrounding whitespace, and an unrecognized one is
        // forwarded to the server as a real password instead of selecting the mode.
        assert_eq!(
            PgAuthMode::of(&db("%20ms_entraid%0A")).unwrap(),
            PgAuthMode::WorkloadIdentity
        );
    }

    /// The job log is the only place the presented login is visible, and the two token
    /// modes differ on whether a missing one has a default at all.
    #[test]
    fn test_log_name_reports_the_presented_login() {
        let db = |user: &str| {
            PgDatabase::parse_uri(&format!("postgres://{user}:pw@host:5432/db")).unwrap()
        };

        assert_eq!(PgAuthMode::Password.log_name(&db("someuser")), None);
        assert_eq!(
            PgAuthMode::Iam.log_name(&db("someuser")).unwrap(),
            "IAM RDS authentication (login someuser)"
        );
        assert_eq!(
            PgAuthMode::Iam.log_name(&db("")).unwrap(),
            "IAM RDS authentication (login postgres)"
        );
        assert_eq!(
            PgAuthMode::WorkloadIdentity
                .log_name(&db("someuser"))
                .unwrap(),
            "Azure Workload Identity (login someuser)"
        );
        // Entra has no default login, so none is named rather than implying `postgres`.
        assert_eq!(
            PgAuthMode::WorkloadIdentity.log_name(&db("")).unwrap(),
            "Azure Workload Identity"
        );
    }

    /// The datatable endpoints connect from the server, not through the worker's
    /// executor: the mode must be selected in `connect` itself, or the sentinel reaches the
    /// server as a literal password.
    #[tokio::test]
    async fn test_connect_does_not_send_the_sentinel_as_a_password() {
        // Nothing listens there, so falling through to password auth fails on the socket.
        let db = PgDatabase::parse_uri(&format!(
            "postgres://someuser:{WORKLOAD_IDENTITY_PASSWORD}@127.0.0.1:1/db"
        ))
        .unwrap();
        let err = db.connect(None).await.err().unwrap().to_string();
        assert!(err.contains("orkload identity"), "{err}");
    }
}

#[cfg(test)]
mod pg_connection_shutdown_tests {
    #[tokio::test(start_paused = true)]
    async fn gives_up_on_a_connection_task_that_never_finishes() {
        let never_finishes = tokio::spawn(std::future::pending());
        assert!(super::shutdown_pg_connection(never_finishes).await.is_ok());
    }
}

/// Validate a database name to prevent SQL injection.
/// Must start with a letter, contain only alphanumeric characters, underscores, or hyphens, and be <= 63 chars.
pub fn validate_dbname(dbname: &str) -> error::Result<()> {
    let dbname = dbname.trim();
    if dbname.is_empty() {
        return Err(error::Error::BadRequest(
            "Database name cannot be empty".to_string(),
        ));
    }
    if dbname.len() > 63 {
        return Err(error::Error::BadRequest(
            "Database name cannot exceed 63 characters".to_string(),
        ));
    }
    if !dbname
        .chars()
        .next()
        .map_or(false, |c| c.is_ascii_alphabetic())
    {
        return Err(error::Error::BadRequest(
            "Database name must start with a letter".to_string(),
        ));
    }
    if !dbname
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
    {
        return Err(error::Error::BadRequest(
            "Database name must contain only alphanumeric characters, underscores, or hyphens"
                .to_string(),
        ));
    }
    Ok(())
}

/// The one restriction on the name of a database Windmill only *reads from*: it may not look like
/// a command-line option.
///
/// [`validate_dbname`] is the rule for a name Windmill creates or interpolates into SQL, and is
/// far too narrow here: a source is any Postgres resource a user already has, and an existing
/// database may legitimately be named `2024_archive`, `my.db`, `Grüße` or anything else Postgres
/// accepts as a quoted identifier. Refusing those would break working resources. A name opening
/// with `-` is the one shape that is never a database and always a mistake or an attempt to smuggle
/// an option into a `pg_dump`/`psql` argument vector, so it is refused wherever a source is
/// resolved — the commands themselves pass the name through `PGDATABASE` and never on the command
/// line, and this keeps a future caller that forgets from re-opening that door.
pub fn validate_dbname_not_option_like(dbname: &str) -> error::Result<()> {
    if dbname.trim_start().starts_with('-') {
        return Err(error::Error::BadRequest(
            "Database name cannot start with '-'".to_string(),
        ));
    }
    Ok(())
}

/// Lock the instance databases among `names` until `tx` ends, in a stable order. Taken by every
/// settings save naming an instance database, and by [`drop_unused_instance_database`]: a save
/// cannot start using a database between that drop's check that nothing does and the drop.
pub async fn lock_instance_databases<'a>(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    names: impl IntoIterator<Item = &'a str>,
) -> error::Result<()> {
    let names: std::collections::BTreeSet<&str> = names.into_iter().collect();
    for name in names {
        sqlx::query("SELECT pg_advisory_xact_lock(hashtext('instance_database:' || $1))")
            .bind(name)
            .execute(&mut **tx)
            .await?;
    }
    Ok(())
}

/// Drop instance database `dbname`, which a request just created, unless a workspace names it as a
/// data table or a ducklake catalog — then it is kept, and who keeps it is what comes back. A
/// database is registered on the instance as soon as it is created, so a superadmin can point a
/// workspace at it before the request that created it gives up on it.
///
/// Authorization: none. Callers MUST pass only a database the same request created and has not
/// handed to anything yet.
///
/// The lock, the check and the drop share one connection: a second one taken from the pool while
/// the first is held could wait forever on a small pool. That connection is closed rather than
/// returned, since a session lock outlives the future holding it: a cancellation between taking
/// the lock and releasing it would otherwise hand a locked session back to the pool, where every
/// later settings save waits on it. Closing on drop covers the cancellation and still counts the
/// connection against the pool, which detaching it would not.
pub async fn drop_unused_instance_database(db: &DB, dbname: &str) -> error::Result<Cleanup> {
    let mut conn = db.acquire().await?;
    conn.close_on_drop();
    let key = format!("instance_database:{dbname}");
    // A save blocked on this lock is about to name the database, but it may also roll back — a
    // later validation of its own, a superadmin check, a cancelled request. So it is let through
    // and what it committed is read, rather than taken as a user: trusting it would strand the
    // database, whose name then blocks every retry. A fresh waiter can always arrive, so after a
    // few rounds the database is kept instead; the name is then a superadmin's to drop from
    // instance settings, since a retry fails on the name before reaching this cleanup.
    let mut rounds = 0;
    let dropped = loop {
        if let Err(e) = sqlx::query("SELECT pg_advisory_lock(hashtext($1))")
            .bind(&key)
            .execute(&mut *conn)
            .await
        {
            break Err(e.into());
        }
        match drop_if_unused_on(&mut conn, dbname).await {
            Ok(Cleanup::Waiter(_)) if rounds < 2 => {
                rounds += 1;
                // Releasing hands the lock to the waiter; re-taking it above then waits for that
                // transaction to end, so the next round reads what it actually committed.
                if let Err(e) = unlock_instance_database(&mut conn, &key).await {
                    break Err(e);
                }
            }
            Ok(outcome) => break Ok(outcome),
            Err(e) => break Err(e),
        }
    };
    // Dropping closes the connection, and the server releases the lock with the session, so
    // nothing here depends on an unlock landing.
    dropped
}

async fn unlock_instance_database(conn: &mut sqlx::PgConnection, key: &str) -> error::Result<()> {
    sqlx::query("SELECT pg_advisory_unlock(hashtext($1))")
        .bind(key)
        .execute(&mut *conn)
        .await?;
    Ok(())
}

/// What [`drop_unused_instance_database`] did, and for whom when it kept the database.
pub enum Cleanup {
    Dropped,
    /// Workspaces that name the database, as [`instance_database_users`] reports them.
    InUse(Vec<String>),
    /// A transaction still blocked on the lock after the rounds above, so what it will commit
    /// stays unknown, named as its `pid`.
    Waiter(i32),
}

async fn drop_if_unused_on(conn: &mut sqlx::PgConnection, dbname: &str) -> error::Result<Cleanup> {
    let users = instance_database_users(conn, dbname).await?;
    if !users.is_empty() {
        return Ok(Cleanup::InUse(users));
    }
    // A settings save naming this database takes the same lock, so one waiting on it would read
    // its own users after the drop and commit a reference to nothing.
    if let Some(waiter) = waiting_for_instance_database(conn, dbname).await? {
        return Ok(Cleanup::Waiter(waiter));
    }
    drop_custom_instance_database_on(conn, dbname).await?;
    Ok(Cleanup::Dropped)
}

/// The `pid` of a transaction blocked on `dbname`'s instance-database lock. The lock is
/// taken by key, so `pg_locks` reports it split across `classid` and `objid`, and it lists every
/// database on the cluster — another Windmill on the same one holds its own locks under the same
/// key.
async fn waiting_for_instance_database(
    conn: &mut sqlx::PgConnection,
    dbname: &str,
) -> error::Result<Option<i32>> {
    let pid: Option<i32> = sqlx::query_scalar(
        "SELECT l.pid FROM pg_locks l
         WHERE l.locktype = 'advisory' AND NOT l.granted
           AND l.database = (SELECT oid FROM pg_database WHERE datname = current_database())
           AND l.classid = ((hashtext('instance_database:' || $1)::bigint >> 32) & 4294967295)::oid
           AND l.objid = (hashtext('instance_database:' || $1)::bigint & 4294967295)::oid
         LIMIT 1",
    )
    .bind(dbname)
    .fetch_optional(&mut *conn)
    .await?;
    Ok(pid)
}

/// The workspaces naming instance database `dbname` as a data table or a ducklake catalog. Taken
/// under [`lock_instance_databases`] for `dbname`, the answer holds until that lock is released.
///
/// Authorization: none, and it reads every workspace's settings. Callers MUST pass only a database
/// their own request created, and may name the workspaces returned only to a caller allowed to
/// create or drop instance databases.
pub async fn instance_database_users(
    conn: &mut sqlx::PgConnection,
    dbname: &str,
) -> error::Result<Vec<String>> {
    Ok(sqlx::query_scalar(
        "SELECT DISTINCT ws.workspace_id FROM workspace_settings ws
         WHERE EXISTS (SELECT 1 FROM jsonb_each(CASE WHEN jsonb_typeof(ws.datatable->'datatables') = 'object'
                                                THEN ws.datatable->'datatables' ELSE '{}'::jsonb END) dt
                       WHERE dt.value->'database'->>'resource_type' = 'instance'
                         AND dt.value->'database'->>'resource_path' = $1)
            OR EXISTS (SELECT 1 FROM jsonb_each(CASE WHEN jsonb_typeof(ws.ducklake->'ducklakes') = 'object'
                                                THEN ws.ducklake->'ducklakes' ELSE '{}'::jsonb END) dl
                       WHERE dl.value->'catalog'->>'resource_type' = 'instance'
                         AND dl.value->'catalog'->>'resource_path' = $1)",
    )
    .bind(dbname)
    .fetch_all(conn)
    .await?)
}

/// Drop a custom instance database: validate, terminate connections, DROP DATABASE, remove from global_settings.
///
/// Authorization: drops any instance database but Windmill's own and checks nothing. Callers MUST
/// be superadmin, or have established the caller may drop this one — a fork's owner cleaning up
/// its own copy that nothing else uses.
pub async fn drop_custom_instance_database(db: &DB, dbname: &str) -> error::Result<()> {
    drop_custom_instance_database_on(&mut *db.acquire().await?, dbname).await
}

/// [`drop_custom_instance_database`] leaving its registry entry, for a caller holding row locks in
/// a transaction: the registry write has to go through that transaction, as waiting on another
/// connection for a lock the transaction's own peers hold is a deadlock Postgres cannot see. Same
/// authorization contract.
pub async fn drop_custom_instance_database_keep_entry(db: &DB, dbname: &str) -> error::Result<()> {
    drop_instance_database_keep_entry_on(&mut *db.acquire().await?, dbname).await
}

async fn drop_custom_instance_database_on(
    conn: &mut sqlx::PgConnection,
    dbname: &str,
) -> error::Result<()> {
    let dbname = dbname.trim();
    drop_instance_database_keep_entry_on(&mut *conn, dbname).await?;
    // Always remove from global_settings
    sqlx::query!(
        r#"UPDATE global_settings SET value = value #- ARRAY['databases', $1] WHERE name = 'custom_instance_pg_databases'"#,
        dbname
    )
    .execute(&mut *conn)
    .await?;
    Ok(())
}

async fn drop_instance_database_keep_entry_on(
    conn: &mut sqlx::PgConnection,
    dbname: &str,
) -> error::Result<()> {
    let dbname = dbname.trim();
    validate_dbname(dbname)?;

    let wmill_pg_creds = PgDatabase::parse_uri(&get_database_url().await?.as_str().await)?;
    if wmill_pg_creds.dbname.trim().eq_ignore_ascii_case(dbname) {
        return Err(error::Error::BadRequest(
            "Cannot drop the main Windmill database".to_string(),
        ));
    }

    let db_exists = sqlx::query_scalar!(
        "SELECT EXISTS (SELECT 1 FROM pg_catalog.pg_database WHERE datname = $1)",
        dbname
    )
    .fetch_one(&mut *conn)
    .await?
    .unwrap_or(false);

    if db_exists {
        // Terminate active connections
        // SAFETY: `dbname` has been validated via validate_dbname() before reaching this point.
        if let Err(e) = sqlx::query(&format!(
            "SELECT pg_terminate_backend(pid) FROM pg_stat_activity WHERE datname = '{}' AND pid <> pg_backend_pid()",
            dbname.replace('\'', "''")
        ))
        .execute(&mut *conn)
        .await
        {
            tracing::warn!("Failed to terminate connections to '{}': {}", dbname, e);
        }

        // Drop the database
        // SAFETY: `dbname` has been validated via validate_dbname() before reaching this point.
        sqlx::query(&format!("DROP DATABASE IF EXISTS \"{}\"", dbname))
            .execute(&mut *conn)
            .await
            .map_err(|e| {
                error::Error::internal_err(format!("Failed to drop database '{}': {}", dbname, e))
            })?;

        tracing::info!("Dropped instance database '{}'", dbname);
    } else {
        tracing::info!("Database '{}' does not exist, skipping drop", dbname);
    }

    Ok(())
}

/// What `custom_instance_user` holds on an instance database.
///
/// `WITH GRANT OPTION` throughout: this is the connection every data table resolves to as `admin`,
/// and it is the one that hands privileges to data table roles. Postgres refuses to let a role pass
/// on a privilege it does not itself hold with grant option, so without these an admin could own
/// the database and still be unable to grant `SELECT` on it to `analytics`.
pub(crate) fn instance_db_grants(dbname: &str) -> String {
    format!(
        "GRANT CONNECT ON DATABASE \"{dbname}\" TO custom_instance_user WITH GRANT OPTION;
         GRANT CREATE ON DATABASE \"{dbname}\" TO custom_instance_user WITH GRANT OPTION;
         DO $$ BEGIN
           IF EXISTS (SELECT 1 FROM pg_namespace WHERE nspname = 'public') THEN
             GRANT USAGE ON SCHEMA public TO custom_instance_user WITH GRANT OPTION;
             GRANT CREATE ON SCHEMA public TO custom_instance_user WITH GRANT OPTION;
             ALTER DEFAULT PRIVILEGES IN SCHEMA public
                 GRANT SELECT, INSERT, UPDATE, DELETE ON TABLES TO custom_instance_user;
           END IF;
         END $$;"
    )
}

/// An extension a managed database is created with, in `schema`.
#[derive(Clone, Debug, PartialEq)]
pub struct DatabaseExtension {
    pub name: String,
    pub schema: String,
    /// The schema's comment, which the copy's own replay may not be allowed to set.
    pub schema_comment: Option<String>,
    /// The extension's foreign-data wrappers that the source's foreign servers use and its role may
    /// use. Replaying those servers takes `USAGE` on them, which a copy's role may not grant itself.
    pub wrappers: Vec<String>,
}

/// Create `extensions` in database `dbname`, just created, on `client`, the cluster
/// administrator's connection to it, before `custom_instance_user` holds anything there.
///
/// An extension's script runs as the administrator and resolves names through the schemas it is
/// created in, so an object another role planted there first would run with the administrator's
/// rights. So `PUBLIC` loses `CREATE` on `public` (which Postgres before 15 grants), the database
/// must hold nothing that a role other than a superuser or the administrator owns, and a schema
/// made for an extension is the administrator's until the extension is in it, then
/// `custom_instance_user`'s, or failing that open to it, as in the database it was copied from.
/// `custom_instance_user` is also let use each extension's `wrappers`, as it could in the source.
pub(crate) async fn provision_extensions(
    client: &tokio_postgres::Client,
    dbname: &str,
    extensions: &[DatabaseExtension],
) -> error::Result<()> {
    if extensions.is_empty() {
        return Ok(());
    }
    let err = |context: &str, e: tokio_postgres::Error| {
        error::Error::BadRequest(format!(
            "{context} database '{dbname}': {}",
            crate::error::pg_error_message(&e)
        ))
    };
    // Committed before the check, so nothing can be added to `public` behind it.
    client
        .batch_execute("REVOKE CREATE ON SCHEMA public FROM PUBLIC")
        .await
        .map_err(|e| err("Preparing", e))?;
    let foreign: Vec<String> = client
        .query_typed(
            "SELECT DISTINCT pg_get_userbyid(o.owner)::text FROM (
                 SELECT relowner AS owner FROM pg_class UNION ALL
                 SELECT proowner FROM pg_proc UNION ALL
                 SELECT typowner FROM pg_type UNION ALL
                 SELECT oprowner FROM pg_operator UNION ALL
                 SELECT opcowner FROM pg_opclass UNION ALL
                 SELECT opfowner FROM pg_opfamily UNION ALL
                 SELECT collowner FROM pg_collation UNION ALL
                 SELECT conowner FROM pg_conversion UNION ALL
                 SELECT cfgowner FROM pg_ts_config UNION ALL
                 SELECT dictowner FROM pg_ts_dict UNION ALL
                 SELECT nspowner FROM pg_namespace UNION ALL
                 SELECT stxowner FROM pg_statistic_ext UNION ALL
                 SELECT extowner FROM pg_extension
             ) o JOIN pg_roles r ON r.oid = o.owner
             WHERE NOT r.rolsuper AND o.owner <> current_user::regrole
               AND r.rolname <> 'pg_database_owner'",
            &[],
        )
        .await
        .map_err(|e| err("Checking", e))?
        .iter()
        .map(|row| row.get(0))
        .collect();
    if !foreign.is_empty() {
        return Err(error::Error::BadRequest(format!(
            "Database '{dbname}' already holds objects of {}, so its extensions cannot be created \
             in it safely",
            foreign.join(", ")
        )));
    }
    let mut setup = String::new();
    // Only a schema made here is handed over: one the database already has, `public` and
    // `pg_catalog` among them, keeps its owner.
    let existing: std::collections::BTreeSet<String> = client
        .query_typed("SELECT nspname::text FROM pg_namespace", &[])
        .await
        .map_err(|e| err("Checking", e))?
        .iter()
        .map(|row| row.get(0))
        .collect();
    let schemas: std::collections::BTreeSet<&str> = extensions
        .iter()
        .map(|e| e.schema.as_str())
        .filter(|s| !existing.contains(*s))
        .collect();
    for schema in &schemas {
        setup.push_str(&format!(
            "CREATE SCHEMA IF NOT EXISTS {};\n",
            datatable_roles::quote_ident(schema)
        ));
    }
    for extension in extensions {
        setup.push_str(&format!(
            "CREATE EXTENSION IF NOT EXISTS {} WITH SCHEMA {} CASCADE;\n",
            datatable_roles::quote_ident(&extension.name),
            datatable_roles::quote_ident(&extension.schema)
        ));
    }
    client
        .batch_execute(&format!("BEGIN;\n{setup}COMMIT;"))
        .await
        .map_err(|e| err("Creating the extensions of", e))?;
    // Only where the role lacks it: a wrapper `template1` already grants it on may be one the
    // administrator holds no rights on, so its grant would fail.
    let wrappers: Vec<&String> = extensions.iter().flat_map(|e| &e.wrappers).collect();
    if !wrappers.is_empty() {
        let lacking: Vec<String> = client
            .query_typed(
                "SELECT fdwname::text FROM pg_foreign_data_wrapper
                 WHERE fdwname = ANY($1)
                   AND NOT has_foreign_data_wrapper_privilege('custom_instance_user', oid, 'USAGE')",
                &[typed(&wrappers)],
            )
            .await
            .map_err(|e| err("Checking", e))?
            .iter()
            .map(|row| row.get(0))
            .collect();
        for wrapper in lacking {
            client
                .batch_execute(&format!(
                    "GRANT USAGE ON FOREIGN DATA WRAPPER {} TO custom_instance_user",
                    datatable_roles::quote_ident(&wrapper)
                ))
                .await
                .map_err(|e| err("Granting the foreign-data wrappers of", e))?;
        }
    }
    // While the administrator still owns the schemas it made: the copy's role may own neither one
    // the database already had nor one the handover below falls back from, and only an owner may
    // comment on a schema. The server quotes the comment, the source's text, so no setting of
    // `standard_conforming_strings` lets it end the literal.
    for extension in extensions {
        let Some(comment) = &extension.schema_comment else {
            continue;
        };
        let statement: Option<String> = client
            .query_typed_opt(
                "SELECT format('COMMENT ON SCHEMA %I IS %L', $1::text, $2::text)
                 FROM pg_namespace
                 WHERE nspname = $1::text
                   AND obj_description(oid, 'pg_namespace') IS DISTINCT FROM $2::text",
                &[typed(&extension.schema), typed(comment)],
            )
            .await
            .map_err(|e| err("Checking", e))?
            .map(|row| row.get(0));
        let Some(statement) = statement else {
            continue;
        };
        match client.batch_execute(&statement).await {
            Ok(()) => {}
            // A schema the database already had can be another superuser's: the copy goes without
            // the comment rather than not at all.
            Err(e) if !schemas.contains(extension.schema.as_str()) => tracing::warn!(
                "Not copying the comment on schema '{}' to '{dbname}': {}",
                extension.schema,
                crate::error::pg_error_message(&e)
            ),
            Err(e) => return Err(err("Commenting the extension schemas of", e)),
        }
    }
    for schema in schemas {
        let schema = datatable_roles::quote_ident(schema);
        let handed = client
            .batch_execute(&format!(
                "ALTER SCHEMA {schema} OWNER TO custom_instance_user"
            ))
            .await;
        if handed.is_err() {
            client
                .batch_execute(&format!(
                    "GRANT USAGE, CREATE ON SCHEMA {schema} TO custom_instance_user \
                     WITH GRANT OPTION"
                ))
                .await
                .map_err(|e| err("Granting access to the extension schemas of", e))?;
        }
    }
    Ok(())
}

/// Re-apply [`instance_db_grants`] to a managed database provisioned before data table roles
/// existed, whose grants carry no grant option. Connects as the cluster's administrator — the
/// database and `public` schema owner — since only it can hand out an option it holds.
///
/// Authorization: reaches a managed database with the server's own credentials and checks
/// nothing. Callers MUST have authorized administration of `dbname` — superadmin, or an admin of
/// the workspace governing a data table on it.
pub async fn ensure_instance_db_grant_options_unchecked(
    db: &DB,
    cluster: crate::datatable_roles::DatatableRoleCluster,
    dbname: &str,
) -> error::Result<()> {
    crate::datatable_roles_oss::ensure_instance_db_grant_options_unchecked(db, cluster, dbname)
        .await
}

/// Create a custom instance database: CREATE DATABASE, grant permissions, register in global_settings.
/// The `tag` is stored in global_settings metadata (e.g. "datatable" or "ducklake"). `for_workspace`
/// is the workspace a member creates a fork copy for; see [`ensure_fork_database_available_to`].
/// `extensions` are created first, as [`provision_extensions`] does.
pub async fn create_custom_instance_database(
    db: &DB,
    dbname: &str,
    tag: &str,
    for_workspace: Option<&str>,
    extensions: &[DatabaseExtension],
) -> error::Result<()> {
    let dbname = dbname.trim();
    validate_dbname(dbname)?;

    let db_exists = sqlx::query_scalar!(
        "SELECT EXISTS (SELECT 1 FROM pg_catalog.pg_database WHERE datname = $1)",
        dbname
    )
    .fetch_one(db)
    .await?
    .unwrap_or(false);

    if db_exists {
        return Err(error::Error::BadRequest(format!(
            "Database '{}' already exists",
            dbname
        )));
    }

    // SAFETY: `dbname` has been validated via validate_dbname() before reaching this point.
    sqlx::query(&format!("CREATE DATABASE \"{}\"", dbname))
        .execute(db)
        .await
        .map_err(|e| {
            error::Error::internal_err(format!("Failed to create database '{}': {}", dbname, e))
        })?;

    // Nothing names a database that failed past this point, and its name blocks the retry: drop it
    // rather than leave it behind.
    if let Err(e) =
        finish_custom_instance_database(db, dbname, tag, for_workspace, extensions).await
    {
        match drop_unused_instance_database(db, dbname).await {
            Ok(Cleanup::InUse(users)) => tracing::warn!(
                "Kept '{dbname}' after failing to set it up: workspaces {} use it",
                users.join(", ")
            ),
            Ok(Cleanup::Waiter(pid)) => tracing::warn!(
                "Kept '{dbname}' after failing to set it up: a request (pid {pid}) is still \
                 waiting to name it. Drop it from instance settings once it is unused."
            ),
            Ok(Cleanup::Dropped) => {}
            Err(drop_err) => {
                tracing::error!("Could not drop '{dbname}' after failing to set it up: {drop_err}")
            }
        }
        return Err(e);
    }

    // A data table role can only reach a database it may CONNECT to, and PUBLIC's default CONNECT
    // would otherwise let every role in regardless of what this instance defines. Best-effort: a
    // failure here leaves the database usable as `admin`, and the next role change repairs it.
    if let Err(e) = crate::datatable_roles::converge_connect_grants(
        db,
        crate::datatable_roles::DatatableRoleCluster::Instance,
        dbname,
    )
    .await
    {
        tracing::warn!("Could not set CONNECT grants on instance database '{dbname}': {e}");
    }

    tracing::info!("Created custom instance database '{}'", dbname);
    Ok(())
}

/// Grant `custom_instance_user` its privileges on a database just created, and register it.
async fn finish_custom_instance_database(
    db: &DB,
    dbname: &str,
    tag: &str,
    for_workspace: Option<&str>,
    extensions: &[DatabaseExtension],
) -> error::Result<()> {
    // Grant permissions to custom_instance_user
    let wmill_pg_creds = PgDatabase::parse_uri(&get_database_url().await?.as_str().await)?;
    let new_pg_creds = PgDatabase { dbname: dbname.to_string(), ..wmill_pg_creds };
    let (client, connection) = new_pg_creds.connect(Some(db)).await?;
    let join_handle = tokio::spawn(async move { connection.await });

    // Before the grants, as `provision_extensions` requires.
    if let Err(e) = provision_extensions(&client, dbname, extensions).await {
        drop(client);
        let _ = shutdown_pg_connection(join_handle).await;
        return Err(e);
    }

    if let Err(e) = client.batch_execute(&instance_db_grants(dbname)).await {
        tracing::warn!(
            "Failed to grant permissions on '{}': {}. Continuing.",
            dbname,
            crate::error::pg_error_message(&e)
        );
    }

    drop(client);
    shutdown_pg_connection(join_handle).await?;

    // Register in global_settings
    let status_json = serde_json::json!({
        "logs": {
            "created_database": "OK",
            "db_connect": "OK",
            "grant_permissions": "OK"
        },
        "success": true,
        "error": null,
        "tag": tag,
        "workspace_id": for_workspace,
    });
    sqlx::query!(
        r#"UPDATE global_settings SET value = jsonb_set(value, '{databases}', (COALESCE(value->'databases', '{}'::jsonb) || to_jsonb($1::json))) WHERE name = 'custom_instance_pg_databases'"#,
        serde_json::json!({ (dbname): status_json })
    )
    .execute(db)
    .await?;

    Ok(())
}

/// The system's CA bundle file, for libpq clients that cannot take `sslrootcert=system`: that value
/// needs libpq 16, and verify-full only.
pub fn system_ca_bundle() -> Option<std::path::PathBuf> {
    std::env::var_os("SSL_CERT_FILE")
        .map(std::path::PathBuf::from)
        .into_iter()
        .chain(
            [
                "/etc/ssl/certs/ca-certificates.crt",
                "/etc/pki/tls/certs/ca-bundle.crt",
                "/etc/ssl/cert.pem",
                "/etc/ssl/ca-bundle.pem",
            ]
            .map(std::path::PathBuf::from),
        )
        .find(|path| path.is_file())
}

/// Refuse a workspace member writing a fork copy into, or pointing a fork at, the managed database
/// `dbname` of `kind`, unless `w_id` created it for that ([`create_custom_instance_database`], or
/// its external instance counterpart) and nothing uses it yet. The `wm_fork_` prefix is no
/// authorization: every database of a cluster answers to the same `custom_instance_user`, so a name
/// is all it takes to reach another workspace's copy.
///
/// Runs on `conn`: its callers hold a transaction with the fork lock while they check, and a
/// second connection taken from the pool under it is how a small pool deadlocks.
///
/// Authorization: reads the global registries and every workspace's settings, and names other
/// workspaces in its refusal. Callers MUST have authorized `w_id` for the caller first — a member
/// of it forking or importing there — and MUST NOT call it on a workspace the caller is not in.
pub async fn ensure_fork_database_available_to(
    conn: &mut sqlx::PgConnection,
    kind: workspaces::DataTableCatalogResourceType,
    dbname: &str,
    w_id: &str,
) -> error::Result<()> {
    let created_for = match kind {
        workspaces::DataTableCatalogResourceType::ExternalInstance => {
            external_instance_pg::read_external_instance_pg_state(&mut *conn)
                .await?
                .databases
                .remove(dbname)
                .and_then(|entry| entry.workspace_id)
        }
        _ => sqlx::query_scalar::<_, Option<String>>(
            "SELECT value->'databases'->$1->>'workspace_id' FROM global_settings
             WHERE name = 'custom_instance_pg_databases'",
        )
        .bind(dbname)
        .fetch_optional(&mut *conn)
        .await?
        .flatten(),
    };
    if created_for.as_deref() != Some(w_id) {
        return Err(Error::BadRequest(format!(
            "Database '{dbname}' was not created for a fork of workspace '{w_id}'"
        )));
    }
    let uses = workspaces::managed_database_uses(conn, kind, dbname, None).await?;
    if !uses.is_empty() {
        return Err(Error::BadRequest(format!(
            "Database '{dbname}' is already in use: {}",
            uses.join(", ")
        )));
    }
    Ok(())
}

/// Connection options parsed from a database URL.
///
/// The only place a database URL becomes `PgConnectOptions`. Providers that mint the password
/// themselves override it on these and keep the rest: options assembled field by field instead
/// would drop every query parameter, `sslmode` and `sslrootcert` above all, leaving the
/// connection on sqlx's default TLS policy rather than the operator's.
pub fn base_connect_options(database_url: &str) -> Result<sqlx::postgres::PgConnectOptions, Error> {
    sqlx::postgres::PgConnectOptions::from_str(database_url)
        .map_err(|e| Error::InternalErr(format!("Failed to parse database URL: {}", e)))
}

#[derive(Clone)]
pub enum DatabaseUrl {
    #[cfg(all(feature = "enterprise", feature = "private"))]
    IamRds(std::sync::Arc<tokio::sync::RwLock<db_iam_ee::IamRdsUrl>>),
    #[cfg(all(feature = "enterprise", feature = "private"))]
    EntraId(std::sync::Arc<tokio::sync::RwLock<db_entra_ee::EntraIdUrl>>),
    Static(String),
}

impl DatabaseUrl {
    /// Get the database URL as a string.
    /// For token-based auth, this returns the original URL (for metadata extraction).
    /// For actual database connections, use connect_options() instead.
    pub async fn as_str(&self) -> String {
        match self {
            #[cfg(all(feature = "enterprise", feature = "private"))]
            DatabaseUrl::IamRds(rds_url) => {
                let guard = rds_url.read().await;
                guard.as_str().to_string()
            }
            #[cfg(all(feature = "enterprise", feature = "private"))]
            DatabaseUrl::EntraId(entra_url) => {
                let guard = entra_url.read().await;
                guard.as_str().to_string()
            }
            DatabaseUrl::Static(url) => url.clone(),
        }
    }

    /// Get PgConnectOptions for this database URL.
    /// For token-based auth (IAM RDS, Entra ID), this returns options carrying the current
    /// token, set on the builder to avoid double-encoding temporary credentials.
    /// For static URLs, this parses the URL string.
    pub async fn connect_options(&self) -> Result<sqlx::postgres::PgConnectOptions, Error> {
        match self {
            #[cfg(all(feature = "enterprise", feature = "private"))]
            DatabaseUrl::IamRds(rds_url) => {
                let guard = rds_url.read().await;
                Ok(guard.connect_options())
            }
            #[cfg(all(feature = "enterprise", feature = "private"))]
            DatabaseUrl::EntraId(entra_url) => {
                let guard = entra_url.read().await;
                Ok(guard.connect_options())
            }
            DatabaseUrl::Static(url) => base_connect_options(url),
        }
    }

    pub async fn refresh(&self) -> anyhow::Result<()> {
        match self {
            #[cfg(all(feature = "enterprise", feature = "private"))]
            DatabaseUrl::IamRds(rds_url) => rds_url.write().await.refresh().await,
            #[cfg(all(feature = "enterprise", feature = "private"))]
            DatabaseUrl::EntraId(entra_url) => entra_url.write().await.refresh().await,
            DatabaseUrl::Static(_) => Ok(()),
        }
    }

    pub async fn needs_refresh(&self) -> bool {
        match self {
            #[cfg(all(feature = "enterprise", feature = "private"))]
            DatabaseUrl::IamRds(rds_url) => rds_url.read().await.needs_refresh(),
            #[cfg(all(feature = "enterprise", feature = "private"))]
            DatabaseUrl::EntraId(entra_url) => entra_url.read().await.needs_refresh(),
            DatabaseUrl::Static(_) => false,
        }
    }

    /// Double-checked refresh: read-lock to check, then write-lock to refresh if still needed.
    pub async fn refresh_if_needed(&self) -> Result<(), Error> {
        if self.needs_refresh().await {
            self.refresh().await.map_err(|e| {
                Error::InternalErr(format!("Failed to refresh database token: {}", e))
            })?;
        }
        Ok(())
    }
}

static DATABASE_URL_CACHE: tokio::sync::OnceCell<DatabaseUrl> = tokio::sync::OnceCell::const_new();

pub async fn get_database_url() -> Result<DatabaseUrl, Error> {
    let database_url = DATABASE_URL_CACHE
        .get_or_try_init(|| async {
            use std::env::var;
            use tokio::fs::File;
            use tokio::io::AsyncReadExt;

            let url = match var("DATABASE_URL_FILE") {
                Ok(file_path) => {
                    let mut file = File::open(file_path).await?;
                    let mut contents = String::new();
                    file.read_to_string(&mut contents).await?;
                    Ok(contents.trim().to_string())
                }
                Err(_) => var("DATABASE_URL").map_err(|_| {
                    Error::BadConfig(
                        "Either DATABASE_URL_FILE or DATABASE_URL env var is missing".to_string(),
                    )
                }),
            }?;

            let parsed_url = url::Url::parse(&url)?;

            let password = parsed_url.password().unwrap_or_default();

            if password == "iamrds" {
                let region = var("AWS_REGION").map_err(|_| {
                    Error::BadConfig(
                        "AWS_REGION env var is required for IAM RDS authentication".to_string(),
                    )
                })?;

                tracing::info!("iamrds mode detected, generating IAM RDS URL for region: {region}");
                #[cfg(all(feature = "enterprise", feature = "private"))]
                {
                    let rds_url = db_iam_ee::generate_database_url(&url, &region)
                        .await
                        .map_err(|e| {
                            Error::InternalErr(format!(
                                "Failed to generate IAM database URL: {}",
                                e
                            ))
                        })?;
                    tracing::info!("IAM RDS URL generated successfully");
                    Ok::<DatabaseUrl, Error>(DatabaseUrl::IamRds(std::sync::Arc::new(
                        tokio::sync::RwLock::new(rds_url),
                    )))
                }

                #[cfg(not(all(feature = "enterprise", feature = "private")))]
                {
                    return Err(Error::BadConfig(
                        "IAM RDS authentication is not enabled in OSS mode".to_string(),
                    ));
                }
            } else if password == "entraid" {
                let tenant_id = var("AZURE_TENANT_ID").map_err(|_| {
                    Error::BadConfig(
                        "AZURE_TENANT_ID env var is required for Entra ID authentication"
                            .to_string(),
                    )
                })?;

                tracing::info!(
                    "entraid mode detected, generating Entra ID URL for tenant: {tenant_id}"
                );
                #[cfg(all(feature = "enterprise", feature = "private"))]
                {
                    let client_id = var("AZURE_CLIENT_ID").map_err(|_| {
                        Error::BadConfig(
                            "AZURE_CLIENT_ID env var is required for Entra ID authentication"
                                .to_string(),
                        )
                    })?;
                    let federated_token_file =
                        var("AZURE_FEDERATED_TOKEN_FILE").map_err(|_| {
                            Error::BadConfig(
                                "AZURE_FEDERATED_TOKEN_FILE env var is required for Entra ID authentication".to_string(),
                            )
                        })?;
                    let authority_host = var("AZURE_AUTHORITY_HOST")
                        .unwrap_or_else(|_| "login.microsoftonline.com".to_string());

                    let entra_url = db_entra_ee::generate_database_url(
                        &url,
                        &tenant_id,
                        &client_id,
                        &federated_token_file,
                        &authority_host,
                    )
                    .await
                    .map_err(|e| {
                        Error::InternalErr(format!(
                            "Failed to generate Entra ID database URL: {}",
                            e
                        ))
                    })?;
                    tracing::info!("Entra ID URL generated successfully");
                    Ok::<DatabaseUrl, Error>(DatabaseUrl::EntraId(std::sync::Arc::new(
                        tokio::sync::RwLock::new(entra_url),
                    )))
                }

                #[cfg(not(all(feature = "enterprise", feature = "private")))]
                {
                    return Err(Error::BadConfig(
                        "Entra ID authentication is not enabled in OSS mode".to_string(),
                    ));
                }
            } else {
                Ok::<DatabaseUrl, Error>(DatabaseUrl::Static(url.to_string()))
            }
        })
        .await?;

    database_url.refresh_if_needed().await?;

    Ok(database_url.clone())
}

type Tag = String;

pub use db::DB;

use crate::{
    auth::{PermsCache, FLOW_PERMS_CACHE, HASH_PERMS_CACHE},
    db::{AuthedRef, UserDbWithAuthed},
    error::to_anyhow,
    scripts::{ScriptHash, ScriptRunnableSettingsHandle, ScriptRunnableSettingsInline},
};

#[derive(Clone)]
pub struct ExpiringLatestVersionId {
    id: i64,
    expires_at: std::time::Instant,
}

#[derive(Clone, Debug, sqlx::FromRow)]
pub struct ScriptHashInfo<SR> {
    pub path: String,
    pub hash: i64,
    pub tag: Option<String>,
    pub cache_ttl: Option<i32>,
    pub cache_ignore_s3_path: Option<bool>,
    pub language: ScriptLang,
    pub dedicated_worker: Option<bool>,
    pub priority: Option<i16>,
    pub delete_after_use: Option<bool>,
    pub delete_after_secs: Option<i32>,
    pub timeout: Option<i32>,
    pub has_preprocessor: Option<bool>,
    pub on_behalf_of: Option<String>,
    pub created_by: String,
    pub labels: Option<Vec<String>>,
    pub job_token_scopes: Option<Vec<String>>,
    #[sqlx(flatten)]
    pub runnable_settings: SR,
}

impl<SR> ScriptHashInfo<SR> {
    /// The identity this script runs as, or `None` when it runs as its caller. The address
    /// is derived from the principal rather than stored, so the two cannot disagree.
    ///
    /// Reads through the non-RLS pool and authorizes nothing: callers must already be
    /// authorized for `w_id` and for this script.
    pub async fn on_behalf_of(
        &self,
        w_id: &str,
        db: &DB,
    ) -> error::Result<Option<jobs::OnBehalfOf>> {
        on_behalf_of_from_permissioned_as(self.on_behalf_of.as_deref(), w_id, db).await
    }
}

/// The address to store beside the principal, or `None` once no worker needs it.
///
/// A worker predating [`MIN_VERSION_SUPPORTS_ON_BEHALF_OF_PRINCIPAL`] reads `on_behalf_of_email`
/// and nothing else, so a deploy has to keep filling it while one may still be live — otherwise
/// a runnable deployed mid-upgrade runs as its deployer there. Once every worker is new the
/// column is dead weight and a later release drops it.
///
/// Reads through the non-RLS pool and authorizes nothing: callers must already be authorized
/// for `w_id`.
pub async fn legacy_on_behalf_of_email(
    permissioned_as: Option<&str>,
    w_id: &str,
    db: &DB,
) -> error::Result<Option<String>> {
    let Some(permissioned_as) = permissioned_as else {
        return Ok(None);
    };
    if min_version::MIN_VERSION_SUPPORTS_ON_BEHALF_OF_PRINCIPAL.met_conservatively() {
        return Ok(None);
    }
    Ok(Some(
        users::get_email_from_permissioned_as_uncached(permissioned_as, w_id, db).await?,
    ))
}

/// Shared by [`ScriptHashInfo::on_behalf_of`] and [`FlowVersionInfo::on_behalf_of`].
///
/// Reads identity tables, which carry no RLS (a user transaction reads them as the pool does),
/// and enforces nothing itself: it answers who a row already says it runs as. Callers must have authorized `w_id` — and the row they read it
/// from — before dispatching a job with what it returns.
pub async fn on_behalf_of_from_permissioned_as<'c>(
    permissioned_as: Option<&str>,
    w_id: &str,
    db: impl sqlx::PgExecutor<'c>,
) -> error::Result<Option<jobs::OnBehalfOf>> {
    let Some(permissioned_as) = permissioned_as else {
        return Ok(None);
    };
    // Cached on purpose, up to one notify poll stale: the accepted dispatch case
    // `get_email_from_permissioned_as` documents.
    let email = users::get_email_from_permissioned_as(permissioned_as, w_id, db).await?;
    Ok(Some(jobs::OnBehalfOf {
        email,
        permissioned_as: permissioned_as.to_string(),
    }))
}

impl ScriptHashInfo<ScriptRunnableSettingsHandle> {
    pub async fn prefetch_cached<'a>(
        self,
        db: &DB,
    ) -> error::Result<ScriptHashInfo<ScriptRunnableSettingsInline>> {
        let rs =
            runnable_settings::from_handle(self.runnable_settings.runnable_settings_handle, db)
                .await?;
        let (debouncing_settings, concurrency_settings) =
            runnable_settings::prefetch_cached(&rs, db).await?;

        Ok(ScriptHashInfo {
            path: self.path,
            hash: self.hash,
            tag: self.tag,
            cache_ttl: self.cache_ttl,
            cache_ignore_s3_path: self.cache_ignore_s3_path,
            language: self.language,
            dedicated_worker: self.dedicated_worker,
            priority: self.priority,
            delete_after_use: self.delete_after_use,
            delete_after_secs: self.delete_after_secs,
            timeout: self.timeout,
            has_preprocessor: self.has_preprocessor,
            on_behalf_of: self.on_behalf_of,
            created_by: self.created_by,
            labels: self.labels,
            job_token_scopes: self.job_token_scopes,
            runnable_settings: ScriptRunnableSettingsInline {
                concurrency_settings: concurrency_settings.maybe_fallback(
                    self.runnable_settings.concurrency_key,
                    self.runnable_settings.concurrent_limit,
                    self.runnable_settings.concurrency_time_window_s,
                ),
                debouncing_settings: debouncing_settings.maybe_fallback(
                    self.runnable_settings.debounce_key,
                    self.runnable_settings.debounce_delay_s,
                ),
            },
        })
    }
}

pub fn get_latest_deployed_hash_for_path<'e>(
    db: Option<UserDbWithAuthed<'e, AuthedRef<'e>>>,
    db2: DB,
    w_id: &'e str,
    script_path: &'e str,
) -> impl Future<Output = error::Result<ScriptHashInfo<ScriptRunnableSettingsHandle>>> + Send + 'e {
    async move {
        let cache_key = (w_id.to_string(), script_path.to_string());
        let use_cache = !DEPLOYED_SCRIPT_CACHE_DISABLED.load(std::sync::atomic::Ordering::Relaxed);
        // Resolved without the caller's RLS: the cache serves every caller, with an identity or
        // none, so it must hold the path's deployed version, not the newest one a caller sees.
        let hash = match DEPLOYED_SCRIPT_HASH_CACHE
            .get(&cache_key)
            .filter(|cached| use_cache && cached.expires_at > std::time::Instant::now())
        {
            Some(cached_hash) => {
                tracing::debug!(
                    "Using cached script hash {} for {script_path}",
                    cached_hash.id
                );
                cached_hash.id
            }
            None => {
                tracing::debug!("Fetching script hash for {script_path}");
                let latest = {
                    let mut conn = db2.acquire().await?;
                    get_latest_deployed_script_hash(&mut *conn, script_path, w_id).await?
                };
                let Some(hash) = latest.hash else {
                    return Err(
                        no_runnable_version_error(db.as_ref(), &db2, w_id, script_path).await,
                    );
                };
                if use_cache {
                    let ttl = if latest.pending_lock {
                        LATEST_VERSION_ID_PENDING_LOCK_CACHE_TTL
                    } else {
                        LATEST_VERSION_ID_CACHE_TTL
                    };
                    DEPLOYED_SCRIPT_HASH_CACHE.insert(
                        cache_key,
                        ExpiringLatestVersionId {
                            id: hash,
                            expires_at: std::time::Instant::now() + ttl,
                        },
                    );
                }
                hash
            }
        };

        if let Some(db) = db {
            let authed = db.authed;
            let (cached, authed_hash) =
                HASH_PERMS_CACHE.check_perms_in_cache(authed, CachedPermsItem(w_id, hash));
            if !cached {
                let mut conn = db.acquire().await?;
                let visible = sqlx::query_scalar!(
                    "SELECT EXISTS(SELECT 1 FROM script WHERE hash = $1 AND workspace_id = $2)",
                    hash,
                    w_id
                )
                .fetch_one(&mut *conn)
                .await?
                .unwrap_or(false);
                if !visible {
                    return Err(Error::NotAuthorized(format!("You are not authorized to access this script: {script_path} (but it exists). Your permissions are: {:?}", authed)));
                }
                HASH_PERMS_CACHE.insert(authed_hash, CachedPermsItem(w_id, hash));
            }
        }

        get_script_info_for_hash(None, &db2, w_id, hash).await
    }
}

/// Why `script_path` has no version to run. A path whose newest version failed to lock, or is
/// still waiting on its dependency job, says so: a bare not found hides the lock error, the only
/// place a dependency job's failure (a worker that cannot install, or cannot jail the install)
/// is recorded. The lock error is the script's own content, given only to a caller whose RLS
/// view, `db`, shows the script. That the path exists is not hidden: a caller who cannot see a
/// runnable version is told so too, by `get_latest_deployed_hash_for_path`.
async fn no_runnable_version_error(
    db: Option<&UserDbWithAuthed<'_, AuthedRef<'_>>>,
    db2: &DB,
    w_id: &str,
    script_path: &str,
) -> Error {
    let newest = newest_lock_error(db2, w_id, script_path).await;
    let visible_logs = match (&newest, db) {
        (Ok(Some(Some(_))), Some(db)) => match db.acquire().await {
            Ok(mut conn) => newest_lock_error(&mut *conn, w_id, script_path)
                .await
                .ok()
                .flatten()
                .flatten(),
            Err(_) => None,
        },
        _ => None,
    };
    match (newest, visible_logs) {
        (Ok(Some(Some(_))), Some(logs)) => {
            const MAX: usize = 2000;
            let logs = logs.trim();
            let mut start = logs.len().saturating_sub(MAX);
            while !logs.is_char_boundary(start) {
                start += 1;
            }
            let ellipsis = if start > 0 { "...\n" } else { "" };
            Error::NotFound(format!(
                "script {script_path} has no deployed version: the dependency job of its latest \
                 version failed:\n{ellipsis}{}",
                &logs[start..]
            ))
        }
        (Ok(Some(Some(_))), None) => Error::NotFound(format!(
            "script {script_path} has no deployed version: the dependency job of its latest \
             version failed, see the lock error on the script's page"
        )),
        (Ok(Some(None)), _) => Error::NotFound(format!(
            "script {script_path} has no deployed version yet: the dependency job of its latest \
             version has not completed"
        )),
        _ => Error::NotFound(format!("script not found at name {script_path}")),
    }
}

/// The lock error of the newest version of `script_path`, `None` inside when it has none.
async fn newest_lock_error<'e, E: sqlx::PgExecutor<'e>>(
    db: E,
    w_id: &str,
    script_path: &str,
) -> std::result::Result<Option<Option<String>>, sqlx::Error> {
    sqlx::query_scalar(
        "SELECT lock_error_logs FROM script
            WHERE path = $1 AND workspace_id = $2 AND deleted = false
            ORDER BY created_at DESC LIMIT 1",
    )
    .bind(script_path)
    .bind(w_id)
    .fetch_optional(db)
    .await
}

pub async fn get_latest_script_hash<'e, E: sqlx::PgExecutor<'e>>(
    db: E,
    script_path: &'e str,
    w_id: &'e str,
) -> error::Result<Option<i64>> {
    let hash = sqlx::query_scalar!(
        "select hash from script where path = $1 AND workspace_id = $2 AND deleted = false AND lock IS not NULL AND lock_error_logs IS NULL ORDER BY created_at DESC LIMIT 1",
        script_path,
        w_id
    )
    .fetch_optional(db)
    .await?;
    return Ok(hash);
}

pub struct LatestDeployedScriptHash {
    pub hash: Option<i64>,
    /// The newest version of the path is still waiting on the dependency job that writes its
    /// lockfile, so `hash` points at the version before it and will change the moment that job
    /// lands, at a moment nothing notifies the caller of.
    pub pending_lock: bool,
}

/// Applies no authorization of its own, exactly like [`get_latest_script_hash`]: pass an
/// RLS-scoped executor, or check the caller's permissions on the hash it returns.
pub async fn get_latest_deployed_script_hash<'e, E: sqlx::PgExecutor<'e>>(
    db: E,
    script_path: &'e str,
    w_id: &'e str,
) -> error::Result<LatestDeployedScriptHash> {
    let row = sqlx::query!(
        "SELECT
            (SELECT hash FROM script
                WHERE path = $1 AND workspace_id = $2 AND deleted = false
                    AND lock IS NOT NULL AND lock_error_logs IS NULL
                ORDER BY created_at DESC LIMIT 1) AS hash,
            (SELECT lock IS NULL AND lock_error_logs IS NULL
                    AND created_at > now() - make_interval(secs => $3) FROM script
                WHERE path = $1 AND workspace_id = $2 AND deleted = false
                ORDER BY created_at DESC LIMIT 1) AS pending_lock",
        script_path,
        w_id,
        PENDING_LOCK_MAX_AGE.as_secs_f64()
    )
    .fetch_one(db)
    .await?;
    Ok(
        LatestDeployedScriptHash {
            hash: row.hash,
            pending_lock: row.pending_lock.unwrap_or(false),
        },
    )
}

/// Drop this process's path -> runnable-hash entry for a script whose newest runnable version
/// just moved, so the process that deployed it (or that generated its lockfile) resolves the
/// path to it without waiting out the `notify_event` poll. Other replicas get there through
/// `notify_runnable_version_change`.
pub fn invalidate_deployed_script_hash_cache(w_id: &str, script_path: &str) {
    DEPLOYED_SCRIPT_HASH_CACHE.remove(&(w_id.to_string(), script_path.to_string()));
}

pub const SCRIPT_VERSION_DELETED_CHANNEL: &str = "notify_script_version_deleted";

/// The payload of a [`SCRIPT_VERSION_DELETED_CHANNEL`] event. `paths` and `hashes` are the
/// deleted versions' paths and hashes as independent sets, not paired by position.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DeletedScriptVersions {
    pub workspace_id: String,
    pub paths: Vec<String>,
    pub hashes: Vec<i64>,
}

/// Bounds each event's payload: pruning a workspace deletes every past version of every path
/// in one call, and every process logs each event it receives.
const DELETED_SCRIPT_VERSIONS_PER_EVENT: usize = 500;

impl DeletedScriptVersions {
    pub fn new(workspace_id: &str, deleted: impl IntoIterator<Item = (String, i64)>) -> Self {
        let (mut paths, hashes): (Vec<String>, Vec<i64>) = deleted.into_iter().unzip();
        paths.sort();
        paths.dedup();
        Self { workspace_id: workspace_id.to_string(), paths, hashes }
    }

    /// Tell every replica to drop these versions from its caches, in the transaction that
    /// deletes them. Authorization is the caller's: only call it for versions the caller was
    /// allowed to delete.
    pub async fn notify(&self, db: &mut sqlx::PgConnection) -> error::Result<()> {
        let per_event = DELETED_SCRIPT_VERSIONS_PER_EVENT;
        let events = self.paths.len().max(self.hashes.len()).div_ceil(per_event);
        for i in 0..events {
            let range = i * per_event..(i + 1) * per_event;
            let event = Self {
                workspace_id: self.workspace_id.clone(),
                paths: self
                    .paths
                    .get(range.start..range.end.min(self.paths.len()))
                    .unwrap_or_default()
                    .to_vec(),
                hashes: self
                    .hashes
                    .get(range.start..range.end.min(self.hashes.len()))
                    .unwrap_or_default()
                    .to_vec(),
            };
            sqlx::query("INSERT INTO notify_event (channel, payload) VALUES ($1, $2)")
                .bind(SCRIPT_VERSION_DELETED_CHANNEL)
                .bind(serde_json::to_string(&event)?)
                .execute(&mut *db)
                .await?;
        }
        Ok(())
    }

    /// [`Self::evict_with`] for this crate's caches only.
    pub fn evict(self) {
        self.evict_with(|_| {});
    }

    /// Script data is cached by hash, memory and disk, with no expiry: without this, a
    /// process that ran a version before its deletion keeps running that version's code,
    /// and a path keeps resolving to its deleted latest version until its cache expires.
    /// `also` drops the entries of caches other crates own, on both passes. Needs no
    /// authorization: it only drops cache entries, refilled from the database. Must run
    /// inside a Tokio runtime.
    pub fn evict_with(self, also: impl Fn(&Self) + Send + 'static) {
        let evict = move || {
            for hash in &self.hashes {
                cache::script::invalidate(ScriptHash(*hash));
                DEPLOYED_SCRIPT_INFO_CACHE.remove(&(self.workspace_id.clone(), *hash));
            }
            for path in &self.paths {
                invalidate_latest_script_hash_caches(&self.workspace_id, path);
            }
            also(&self);
        };
        evict();
        // A fill that read a row before the deletion committed can still be writing it to
        // the cache: a second pass, once such a fill has had time to finish, removes it.
        spawn(async move {
            tokio::time::sleep(std::time::Duration::from_secs(30)).await;
            evict();
        });
    }
}

/// Same, for a new version row, which also moves the import-side answer (that one has no lock
/// predicate, so only a new row moves it).
pub fn invalidate_latest_script_hash_caches(w_id: &str, script_path: &str) {
    invalidate_deployed_script_hash_cache(w_id, script_path);
    IMPORTED_SCRIPT_HASH_CACHE.remove(&(w_id.to_string(), script_path.to_string()));
}

/// Latest non-archived hash for an imported `path`, for bundle cache keying.
/// MUST select the same row as the bundler's content endpoint
/// (`raw_script_by_path_internal`: `archived = false ORDER BY created_at DESC`,
/// no lock predicate) — a stricter filter here would let the key point at an
/// older version than the content that gets inlined. Cached with the same
/// freshness contract as that endpoint's `RAW_SCRIPT_LATEST_HASH_CACHE`:
/// evicted by `notify_runnable_version_change` events, 60s TTL fallback.
pub async fn get_latest_script_hash_for_import_cached(
    db: &DB,
    w_id: &str,
    script_path: &str,
) -> error::Result<Option<i64>> {
    let use_cache = !DEPLOYED_SCRIPT_CACHE_DISABLED.load(std::sync::atomic::Ordering::Relaxed);
    let cache_key = (w_id.to_string(), script_path.to_string());
    if use_cache {
        if let Some(cached) = IMPORTED_SCRIPT_HASH_CACHE.get(&cache_key) {
            if cached.expires_at > std::time::Instant::now() {
                return Ok(Some(cached.id));
            }
        }
    }
    let hash = sqlx::query_scalar!(
        "SELECT hash FROM script WHERE path = $1 AND workspace_id = $2 AND archived = false ORDER BY created_at DESC LIMIT 1",
        script_path,
        w_id
    )
    .fetch_optional(db)
    .await?;
    if let (true, Some(hash)) = (use_cache, hash) {
        IMPORTED_SCRIPT_HASH_CACHE.insert(
            cache_key,
            ExpiringLatestVersionId {
                id: hash,
                expires_at: std::time::Instant::now() + LATEST_VERSION_ID_CACHE_TTL,
            },
        );
    }
    Ok(hash)
}

pub async fn get_script_info_for_hash<'e, E: sqlx::PgExecutor<'e>>(
    db_authed: Option<UserDbWithAuthed<'e, AuthedRef<'e>>>,
    db: E,
    w_id: &str,
    hash: i64,
) -> error::Result<ScriptHashInfo<ScriptRunnableSettingsHandle>> {
    let key = (w_id.to_string(), hash);
    let use_cache = !DEPLOYED_SCRIPT_CACHE_DISABLED.load(std::sync::atomic::Ordering::Relaxed);

    let mut computed_hash = None;
    match DEPLOYED_SCRIPT_INFO_CACHE.get(&key).filter(|_| use_cache) {
        Some(info)
            if db_authed.as_ref().is_none_or(|x| {
                let r =
                    HASH_PERMS_CACHE.check_perms_in_cache(x.authed, CachedPermsItem(w_id, hash));
                computed_hash = Some(r.1);
                return r.0;
            }) =>
        {
            tracing::debug!("Using cached deployed script info for {hash}");
            Ok(info)
        }
        _ => {
            tracing::debug!("Fetching deployed script info for {hash}");
            let info = if let Some(db_authed) = db_authed {
                let mut conn = db_authed.acquire().await?;
                let hash_info = get_script_info_for_hash_inner(&mut *conn, w_id, hash).await?;
                if hash_info.is_some() {
                    HASH_PERMS_CACHE.insert(
                        computed_hash.unwrap_or_else(|| PermsCache::compute_hash(db_authed.authed)),
                        CachedPermsItem(w_id, hash),
                    );
                }
                hash_info
            } else {
                get_script_info_for_hash_inner(db, w_id, hash).await?
            };

            let info = utils::not_found_if_none(info, "script", &hash.to_string())?;

            if use_cache {
                DEPLOYED_SCRIPT_INFO_CACHE.insert(key, info.clone());
            }

            Ok(info)
        }
    }
}

async fn get_script_info_for_hash_inner<'e, E: sqlx::PgExecutor<'e>>(
    db: E,
    w_id: &str,
    hash: i64,
) -> error::Result<Option<ScriptHashInfo<ScriptRunnableSettingsHandle>>> {
    let r = sqlx::query_as::<_, ScriptHashInfo<ScriptRunnableSettingsHandle>>(
        "SELECT
                hash,
                tag,
                concurrency_key,
                concurrent_limit,
                concurrency_time_window_s,
                debounce_key,
                debounce_delay_s,
                runnable_settings_handle,
                cache_ttl,
                cache_ignore_s3_path,
                language,
                dedicated_worker,
                priority,
                delete_after_use,
                delete_after_secs,
                timeout,
                has_preprocessor,
                on_behalf_of,
                created_by,
                labels,
                job_token_scopes,
                path
            FROM script WHERE hash = $1 AND workspace_id = $2",
    )
    .bind(hash)
    .bind(w_id)
    .fetch_optional(db)
    .await?;
    Ok(r)
}
#[derive(Clone)]
pub struct FlowVersionInfo {
    pub version: i64,
    pub tag: Option<String>,
    pub early_return: Option<String>,
    pub has_preprocessor: Option<bool>,
    pub has_failure_module: Option<bool>,
    pub chat_input_enabled: Option<bool>,
    pub on_behalf_of: Option<String>,
    pub edited_by: String,
    pub dedicated_worker: Option<bool>,
    pub labels: Option<Vec<String>>,
    pub job_token_scopes: Option<Vec<String>>,
}

impl FlowVersionInfo {
    /// The identity this flow runs as, or `None` when it runs as its caller.
    ///
    /// Same contract as [`ScriptHashInfo::on_behalf_of`]: callers must already be authorized
    /// for `w_id` and for this flow.
    pub async fn on_behalf_of(
        &self,
        w_id: &str,
        db: &DB,
    ) -> error::Result<Option<jobs::OnBehalfOf>> {
        on_behalf_of_from_permissioned_as(self.on_behalf_of.as_deref(), w_id, db).await
    }
}

/// Item key of a [`PermsCache`] entry: the checked item and the workspace it was read in. The
/// caller half of the key carries no workspace, and the same path or script hash exists in
/// several workspaces (forks copy scripts with their hash), so the item half must.
pub struct CachedPermsItem<'a, T: Hash>(pub &'a str, pub T);

impl<'a, T: Hash> Into<u64> for CachedPermsItem<'a, T> {
    fn into(self) -> u64 {
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        self.0.hash(&mut hasher);
        self.1.hash(&mut hasher);
        hasher.finish()
    }
}

#[cfg(test)]
mod perms_cache_item_tests {
    use super::CachedPermsItem;
    use crate::{auth::PermsCache, db::AuthedRef};

    #[test]
    fn perms_cache_entry_answers_only_in_its_workspace() {
        let (groups, folders, scopes, prefix) = (vec![], vec![], None, None);
        let authed = AuthedRef {
            email: "a@b.c",
            username: "u",
            is_admin: &false,
            is_operator: &false,
            groups: &groups,
            folders: &folders,
            scopes: &scopes,
            token_prefix: &prefix,
            capabilities: None,
        };
        let cache = PermsCache::new();
        let in_cache = |w_id, path| {
            cache
                .check_perms_in_cache(&authed, CachedPermsItem(w_id, path))
                .0
        };
        let (_, caller) = cache.check_perms_in_cache(&authed, CachedPermsItem("w1", "f/a/x"));
        cache.insert(caller, CachedPermsItem("w1", "f/a/x"));

        assert!(in_cache("w1", "f/a/x"));
        assert!(!in_cache("w2", "f/a/x"));
    }
}
pub fn get_latest_flow_version_id_for_path<
    'a,
    'e,
    A: sqlx::Acquire<'e, Database = Postgres> + Send + 'a,
>(
    db_authed: Option<UserDbWithAuthed<'e, AuthedRef<'e>>>,
    db: A,
    w_id: &'a str,
    path: &'a str,
    use_cache: bool,
) -> impl Future<Output = error::Result<i64>> + Send + 'a
where
    'e: 'a,
{
    // as instructed in the docstring of sqlx::Acquire
    async move {
        let cache_key = (w_id.to_string(), path.to_string());
        let cached_version = if use_cache {
            FLOW_VERSION_CACHE.get(&cache_key)
        } else {
            None
        };
        let mut computed_hash: Option<_> = None;

        let version = match cached_version {
            Some(cached_version)
                if cached_version.expires_at > std::time::Instant::now()
                    && db_authed.as_ref().is_none_or(|x| {
                        let r = FLOW_PERMS_CACHE
                            .check_perms_in_cache(x.authed, CachedPermsItem(w_id, path));
                        computed_hash = Some(r.1);
                        return r.0;
                    }) =>
            {
                tracing::debug!("Using cached flow version {} for {path}", cached_version.id);
                cached_version.id
            }
            _ => {
                tracing::debug!("Fetching flow version for {path}");
                let version = if let Some(db_authed) = db_authed {
                    let mut conn = db_authed.acquire().await?;
                    let r = get_latest_flow_version_for_path(&mut *conn, w_id, path).await?;
                    if r.is_some() {
                        FLOW_PERMS_CACHE.insert(
                            computed_hash
                                .unwrap_or_else(|| PermsCache::compute_hash(db_authed.authed)),
                            CachedPermsItem(w_id, path),
                        );
                    } else {
                        drop(conn);
                        let mut conn = db.acquire().await?;
                        let exists = get_latest_flow_version_for_path(&mut *conn, w_id, path)
                            .await?
                            .is_some();
                        if exists {
                            return Err(Error::NotAuthorized(format!(
                                "You are not authorized to access this flow: {path} (but it exists). Your permissions are: {:?}",
                                db_authed.authed
                            )));
                        }
                    }
                    r
                } else {
                    let mut conn = db.acquire().await?;
                    get_latest_flow_version_for_path(&mut *conn, w_id, path).await?
                };

                let version = utils::not_found_if_none(version, "flow", path)?;

                FLOW_VERSION_CACHE.insert(
                    cache_key,
                    ExpiringLatestVersionId {
                        id: version,
                        expires_at: std::time::Instant::now() + LATEST_VERSION_ID_CACHE_TTL,
                    },
                );

                version
            }
        };
        Ok(version)
    }
}

pub fn get_flow_version_info_from_version<
    'a,
    'e,
    A: sqlx::Acquire<'e, Database = Postgres> + Send + 'a,
>(
    db: A,
    version: i64,
    w_id: &'a str,
    path: &'a str,
) -> impl Future<Output = error::Result<FlowVersionInfo>> + Send + 'a {
    async move {
        // as instructed in the docstring of sqlx::Acquire
        let key = (w_id.to_string(), version);
        match FLOW_INFO_CACHE.get(&key) {
            Some(info) => {
                tracing::debug!("Using cached flow version info for {version} ({path})");
                Ok(info)
            }
            _ => {
                tracing::debug!("Fetching flow version info for {version} ({path})");
                let mut conn = db.acquire().await?;
                let flow_info =
                        sqlx::query_as!(
                            FlowVersionInfo,
                            r#"
                                SELECT
                                    flow_version.id AS version,
                                    flow_version.value->>'early_return' as early_return,
                                    flow_version.value->>'preprocessor_module' IS NOT NULL as has_preprocessor,
                                    flow_version.value->>'failure_module' IS NOT NULL as has_failure_module,
                                    (flow_version.value->>'chat_input_enabled')::boolean as chat_input_enabled,
                                    flow.tag,
                                    flow.dedicated_worker,
                                    flow.on_behalf_of,
                                    flow.edited_by,
                                    flow.labels,
                                    flow.job_token_scopes
                                FROM
                                    flow_version
                                INNER JOIN flow
                                    ON flow.path = flow_version.path AND
                                       flow.workspace_id = flow_version.workspace_id
                                WHERE
                                    flow_version.workspace_id = $1 AND
                                    flow_version.path = $2 AND
                                    flow_version.id = $3
                            "#,
                            w_id,
                            path,
                            version,
                        )
                        .fetch_optional(&mut *conn)
                        .await?;

                let info = utils::not_found_if_none(flow_info, "flow", path)?;

                FLOW_INFO_CACHE.insert(key, info.clone());

                Ok(info)
            }
        }
    }
}

/// Resolve a `flow_version.id` to its flow path while enforcing the caller's
/// folder-level ACL. The `flow_version` table has no row-level security, so the
/// authorization gate is an RLS-filtered lookup against the `flow` table through
/// `user_db`. Mirrors the "exists but not authorized -> NotAuthorized" semantics
/// of [`get_latest_flow_version_id_for_path`] so version-keyed run routes are
/// gated identically to their path-keyed siblings.
pub async fn get_flow_path_for_version_authed(
    db_authed: &UserDbWithAuthed<'_, AuthedRef<'_>>,
    db: &DB,
    version: i64,
    w_id: &str,
) -> error::Result<String> {
    let mut conn = db_authed.acquire().await?;
    let authed_path = sqlx::query_scalar!(
        "SELECT flow_version.path FROM flow_version
         INNER JOIN flow
            ON flow.path = flow_version.path AND
               flow.workspace_id = flow_version.workspace_id
         WHERE flow_version.id = $1 AND flow_version.workspace_id = $2",
        version,
        w_id,
    )
    .fetch_optional(&mut *conn)
    .await?;

    if let Some(path) = authed_path {
        return Ok(path);
    }

    let exists = sqlx::query_scalar!(
        "SELECT EXISTS(SELECT 1 FROM flow_version WHERE id = $1 AND workspace_id = $2)",
        version,
        w_id,
    )
    .fetch_one(db)
    .await?
    .unwrap_or(false);

    if exists {
        // Unlike the path-keyed sibling (where the caller already supplied the
        // path), here the caller only supplied an opaque version id. Echoing
        // back the resolved path would disclose an id->path mapping for a flow
        // they cannot access, so the message is intentionally generic.
        return Err(Error::NotAuthorized(
            "You are not authorized to run this flow version".to_string(),
        ));
    }

    Err(Error::NotFound(format!(
        "flow_version not found at id {version}"
    )))
}

/// [`get_flow_version_info_from_version`] for running `version` itself. The flow's `on_behalf_of`
/// was set by whoever deployed its latest version, so only that version runs as it.
/// Reads with `db` unrestricted: callers must first check the caller can run `path`
/// (as [`get_flow_path_for_version_authed`] and the token's scopes do).
pub async fn get_flow_version_info_for_run_by_version(
    db: &DB,
    version: i64,
    w_id: &str,
    path: &str,
) -> error::Result<FlowVersionInfo> {
    let mut info = get_flow_version_info_from_version(db, version, w_id, path).await?;
    if info.on_behalf_of.is_some()
        && get_latest_flow_version_for_path(db, w_id, path).await? != Some(version)
    {
        info.on_behalf_of = None;
    }
    Ok(info)
}

pub async fn get_latest_flow_version_info_for_path<'e>(
    db_authed: Option<UserDbWithAuthed<'e, AuthedRef<'e>>>,
    db: &DB,
    w_id: &'e str,
    path: &'e str,
    use_cache: bool,
) -> error::Result<FlowVersionInfo> {
    // as instructed in the docstring of sqlx::Acquire
    let version =
        get_latest_flow_version_id_for_path(db_authed, &db.clone(), w_id, path, use_cache).await?;
    get_flow_version_info_from_version(db, version, w_id, path).await
}

async fn get_latest_flow_version_for_path<'e, E: sqlx::PgExecutor<'e>>(
    db: E,
    w_id: &str,
    path: &str,
) -> error::Result<Option<i64>> {
    let version = sqlx::query_scalar!(
        "SELECT flow_version.id from flow
        INNER JOIN flow_version
        ON flow_version.id = flow.versions[array_upper(flow.versions, 1)]
        WHERE flow.path = $1 and flow.workspace_id = $2",
        path,
        w_id
    )
    .fetch_optional(db)
    .await?;
    Ok(version)
}

pub async fn get_latest_hash_for_path(
    db: &mut sqlx::PgConnection,
    w_id: &str,
    script_path: &str,
    require_locked: bool,
) -> error::Result<(
    scripts::ScriptHash,
    Option<Tag>,
    Option<String>,
    Option<i32>,
    Option<i32>,
    Option<String>,
    Option<i32>,
    Option<i32>,
    Option<bool>,
    ScriptLang,
    Option<bool>,
    Option<i16>,
    Option<i32>,
    Option<jobs::OnBehalfOf>,
    Option<i64>,
    Option<Vec<String>>,
    Option<Vec<String>>,
)> {
    let r_o = sqlx::query!(
            "select hash, tag, concurrency_key, concurrent_limit, concurrency_time_window_s, debounce_key, debounce_delay_s, cache_ttl, cache_ignore_s3_path, runnable_settings_handle, language as \"language: ScriptLang\", dedicated_worker, priority, timeout, on_behalf_of, created_by, labels, job_token_scopes FROM script
             WHERE path = $1 AND workspace_id = $2 AND archived = false AND (lock IS NOT NULL OR $3 = false)
             ORDER BY created_at DESC LIMIT 1",
            script_path,
            w_id,
            require_locked
        )
        .fetch_optional(&mut *db)
        .await?;

    let script = utils::not_found_if_none(r_o, "script", script_path)?;

    let on_behalf_of =
        on_behalf_of_from_permissioned_as(script.on_behalf_of.as_deref(), w_id, db).await?;

    Ok((
        scripts::ScriptHash(script.hash),
        script.tag,
        script.concurrency_key,
        script.concurrent_limit,
        script.concurrency_time_window_s,
        script.debounce_key,
        script.debounce_delay_s,
        script.cache_ttl,
        script.cache_ignore_s3_path,
        script.language,
        script.dedicated_worker,
        script.priority,
        script.timeout,
        on_behalf_of,
        script.runnable_settings_handle,
        script.labels,
        script.job_token_scopes,
    ))
}

pub struct KillpillSender {
    tx: broadcast::Sender<()>,
    already_sent: Arc<AtomicBool>,
}

impl Clone for KillpillSender {
    fn clone(&self) -> Self {
        KillpillSender { tx: self.tx.clone(), already_sent: self.already_sent.clone() }
    }
}

impl KillpillSender {
    pub fn new(capacity: usize) -> (Self, broadcast::Receiver<()>) {
        let (tx, rx) = broadcast::channel(capacity);
        let sender = KillpillSender { tx, already_sent: Arc::new(AtomicBool::new(false)) };
        (sender, rx)
    }

    pub fn clone(&self) -> Self {
        KillpillSender { tx: self.tx.clone(), already_sent: self.already_sent.clone() }
    }

    pub fn subscribe(&self) -> broadcast::Receiver<()> {
        self.tx.subscribe()
    }

    // Try to send the killpill if it hasn't been sent already
    pub fn send(&self) -> bool {
        // Check if it's already been sent, and if not, set the flag to true
        if !self.already_sent.swap(true, Ordering::SeqCst) {
            // We're the first to set it to true, so send the signal
            if let Err(e) = self.tx.send(()) {
                tracing::error!("failed to send killpill: {:?}", e);
            }
            true
        } else {
            // Signal was already sent
            false
        }
    }

    // // Force send a signal regardless of previous sends
    // fn force_send(&self) -> Result<usize, broadcast::error::SendError<()>> {
    //     self.already_sent.store(true, Ordering::SeqCst);
    //     self.tx.send(())
    // }

    // // Check if the killpill has been sent
    // fn is_sent(&self) -> bool {
    //     self.already_sent.load(Ordering::SeqCst)
    // }
}

fn env_bool(var: &str) -> bool {
    std::env::var(var).is_ok_and(|x| x.parse::<bool>().unwrap_or(false))
}

/// An OTLP logs exporter of its own for audit events, beside the logs export: audit events can
/// go to long-term storage while the service logs go elsewhere, or nowhere.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OtelAuditLogsExport {
    pub endpoint: String,
    /// `key=value` pairs separated by commas, as in `OTEL_EXPORTER_OTLP_HEADERS`.
    pub headers: Option<String>,
    /// `grpc` (the default) or `http/protobuf`.
    pub protocol: Option<String>,
    /// Only the audit events of these workspaces, and of the instance itself, are exported.
    /// `None` exports every workspace.
    pub workspaces: Option<Vec<String>>,
}

impl OtelAuditLogsExport {
    pub fn new(
        enabled: bool,
        endpoint: Option<String>,
        headers: Option<String>,
        protocol: Option<String>,
        workspaces: Option<Vec<String>>,
    ) -> Option<Self> {
        let endpoint = endpoint.filter(|e| !e.trim().is_empty())?;
        enabled.then(|| Self {
            endpoint: endpoint.trim().to_string(),
            headers: headers.filter(|h| !h.trim().is_empty()),
            protocol: protocol.filter(|p| !p.trim().is_empty()),
            workspaces: workspaces
                .map(|w| {
                    w.iter()
                        .map(|w| w.trim().to_string())
                        .filter(|w| !w.is_empty())
                        .collect::<Vec<_>>()
                })
                .filter(|w| !w.is_empty()),
        })
    }

    fn from_env() -> Option<Self> {
        Self::new(
            env_bool("OTEL_AUDIT_LOGS_ENABLED"),
            std::env::var("OTEL_AUDIT_LOGS_ENDPOINT").ok(),
            std::env::var("OTEL_AUDIT_LOGS_HEADERS").ok(),
            std::env::var("OTEL_AUDIT_LOGS_PROTOCOL").ok(),
            std::env::var("OTEL_AUDIT_LOGS_WORKSPACES")
                .ok()
                .map(|v| v.split(',').map(str::to_string).collect()),
        )
    }
}
