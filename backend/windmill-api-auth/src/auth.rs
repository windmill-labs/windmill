#[cfg(feature = "enterprise")]
use crate::ee_oss::ExternalJwks;
use axum::{
    extract::{FromRequestParts, OriginalUri, Query},
    Extension, Json,
};
use chrono::TimeZone;
use http::{request::Parts, StatusCode};
use itertools::Itertools;
use quick_cache::sync::Cache;
use serde::{Deserialize, Serialize};
use sqlx::FromRow;
use tower_cookies::Cookies;
use tracing::Span;

use crate::{ApiAuthed, OptJobAuthed};
use std::{
    net::IpAddr,
    str::FromStr,
    sync::{
        atomic::{AtomicI64, AtomicU64, Ordering},
        Arc,
    },
};
#[cfg(feature = "enterprise")]
use tokio::sync::RwLock;
use windmill_common::DB;

use windmill_common::{
    auth::{
        get_folders_for_user, get_groups_for_user, hash_token, is_session_label, safe_token_prefix,
        JWTAuthClaims,
    },
    error::{Error, JsonResult},
    jwt,
    usernames::get_instance_username_or_fallback_to_email,
    users::{COOKIE_NAME, SUPERADMIN_SECRET_EMAIL},
};

lazy_static::lazy_static! {
    /// `SUPERADMIN_SECRET`, unset when empty or blank.
    pub static ref SUPERADMIN_SECRET: Option<String> = normalize_superadmin_secret(
        std::env::var("SUPERADMIN_SECRET").ok()
    );
    // Global auth cache accessible from main.rs for direct invalidation
    pub static ref AUTH_CACHE: Cache<(String, String), ExpiringAuthCache> = Cache::new(300);
    // Cache for token -> email lookups (for non-workspace-member authenticated users)
    static ref TOKEN_EMAIL_CACHE: Cache<String, (Option<String>, std::time::Instant)> = Cache::new(500);
    // Joined hashes of a request's duplicate `token` cookies -> index of the live one.
    static ref PICKED_SESSION_CACHE: Cache<String, (Option<usize>, std::time::Instant)> = Cache::new(500);
}

/// Throttles the log line for refused IP-restricted tokens: a leaked token hammered from outside
/// its networks would otherwise log once per request.
static REFUSAL_LOG: std::sync::LazyLock<RefusalLog> = std::sync::LazyLock::new(RefusalLog::default);

const REFUSAL_LOG_INTERVAL: std::time::Duration = std::time::Duration::from_secs(60);
/// Bounds the memory an attacker cycling through many tokens can pin; a reset only lets each
/// token log once more early.
const REFUSAL_LOG_MAX_TOKENS: usize = 10_000;

#[derive(Default)]
struct RefusalLog(std::sync::Mutex<std::collections::HashMap<String, (std::time::Instant, u64)>>);

impl RefusalLog {
    /// Records one refusal of `token_prefix`. Returns the number of its refusals to report when a
    /// line is due (the first one, then at most one per interval), `None` while suppressed.
    fn note(&self, token_prefix: &str, now: std::time::Instant) -> Option<u64> {
        let mut map = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((last, count)) = map.get_mut(token_prefix) {
            *count += 1;
            if now.duration_since(*last) < REFUSAL_LOG_INTERVAL {
                return None;
            }
            let refused = *count;
            *last = now;
            *count = 0;
            return Some(refused);
        }
        if map.len() >= REFUSAL_LOG_MAX_TOKENS {
            map.clear();
        }
        map.insert(token_prefix.to_string(), (now, 0));
        Some(1)
    }
}

fn log_ip_refusal(token_prefix: &str, client_ip: Option<IpAddr>) {
    if let Some(refused) = REFUSAL_LOG.note(token_prefix, std::time::Instant::now()) {
        tracing::warn!(
            token_prefix,
            client_ip = client_ip.map(|ip| ip.to_string()).unwrap_or_default(),
            refused_since_last_log = refused,
            "token refused: request is outside the token's allowed IPs"
        );
    }
}

/// Marks a request whose IP refusal was already logged: a failed resolution is not memoized,
/// so a second auth extractor on the same request resolves the token again.
#[derive(Clone)]
struct IpRefusalLogged;

/// A token keeps its identity when a superadmin moves the account to another address, so entries
/// here must expire on their own; nothing invalidates them by token hash.
const TOKEN_EMAIL_CACHE_TTL_SECS: u64 = 60;

/// Get email from a valid token, with caching.
/// Used for WM_END_USER_EMAIL when user is authenticated but not a workspace member.
async fn get_email_from_token(db: &DB, token: &str) -> Option<String> {
    let t_hash = hash_token(token);
    if let Some((cached, cached_at)) = TOKEN_EMAIL_CACHE.get(&t_hash) {
        if cached_at.elapsed().as_secs() < TOKEN_EMAIL_CACHE_TTL_SECS {
            return cached;
        }
    }

    let email = sqlx::query_scalar!(
        "SELECT email FROM token WHERE token_hash = $1 AND (expiration > NOW() OR expiration IS NULL)",
        t_hash
    )
    .fetch_optional(db)
    .await
    .ok()
    .flatten()
    .flatten(); // email column is nullable, so we get Option<Option<String>>

    TOKEN_EMAIL_CACHE.insert(t_hash, (email.clone(), std::time::Instant::now()));
    email
}

/// Get end user email from authenticated user or token.
/// Returns email if user is authenticated (workspace member) or has valid instance token.
pub async fn get_end_user_email(
    db: &DB,
    opt_authed: Option<&ApiAuthed>,
    token: Option<&str>,
) -> Option<String> {
    if let Some(authed) = opt_authed {
        return Some(authed.email.clone());
    }
    if let Some(token) = token {
        return get_email_from_token(db, token).await;
    }
    None
}
// Global function to invalidate tokens from cache by prefix
pub fn invalidate_token_from_cache(token_prefix: &str) {
    // Remove all cache entries whose raw token starts with this prefix (across all workspaces)
    AUTH_CACHE.retain(|(_workspace_id, cached_token), _cached_value| {
        !cached_token.starts_with(token_prefix)
    });
    tracing::info!(
        "Invalidated token(s) from auth cache with prefix: {}...",
        windmill_common::utils::truncate_bytes(token_prefix, 8)
    );
}

/// Drops every identity resolved under `w_id`, in this process. Call it when the id is freed:
/// an entry describes the caller in the workspace that held the id, and must not carry over to
/// the next workspace created under it. `notify_workspace_auth_reset` reaches the other servers.
pub fn invalidate_workspace_from_cache(w_id: &str) {
    AUTH_CACHE.retain(|(workspace_id, _), _| workspace_id != w_id);
    crate::API_AUTHED_CACHE.retain(|(workspace_id, _, _), _| workspace_id != w_id);
    // Keyed by job id alone, so all of it goes: no job of the freed workspace may stay live.
    JOB_LIVE_CACHE.clear();
}

/// A read the caller's identity is built from (membership, role, groups, folders) failed. The
/// request is refused with a server error rather than a 401, so clients retry instead of
/// signing out, and nothing is cached: no identity may be built from a partial read.
pub(crate) enum AuthLookupFailed {
    Read,
    /// The path names a workspace that does not exist. Checked only where no `usr` row was
    /// found: a member row or a token's claims already name an existing workspace.
    NoSuchWorkspace,
}

fn lookup_failed(
    what: &str,
    w_id: Option<&str>,
    token: &str,
    e: impl std::fmt::Display,
) -> AuthLookupFailed {
    tracing::error!(
        workspace_id = w_id.unwrap_or(""),
        token_prefix = %safe_token_prefix(token),
        "could not read the caller's {what}, refusing the request: {e:#}"
    );
    AuthLookupFailed::Read
}

#[derive(Clone)]
pub struct ExpiringAuthCache {
    pub authed: ApiAuthed,
    pub expiry: chrono::DateTime<chrono::Utc>,
    pub job_id: Option<uuid::Uuid>,
}

/// Whether `target` belongs to the flow run of the job `job_id`: the job itself, one of its
/// ancestors, or a job whose parent or root is one of them (a sibling step, a loop or branch
/// iteration, any job pushed as a child of one of them). A lookup that fails reads as no.
pub async fn job_in_same_flow_run(db: &DB, job_id: uuid::Uuid, target: uuid::Uuid) -> bool {
    if job_id == target {
        return true;
    }
    sqlx::query_scalar!(
        "SELECT EXISTS (
            SELECT 1 FROM v2_job o, v2_job t,
                LATERAL (SELECT ARRAY_REMOVE(ARRAY[o.id, o.parent_job, o.root_job,
                    o.flow_innermost_root_job], NULL) AS run) l
            WHERE o.id = $1 AND t.id = $2 AND t.workspace_id = o.workspace_id
                AND (t.id = ANY(l.run) OR t.parent_job = ANY(l.run)
                    OR t.root_job = ANY(l.run) OR t.flow_innermost_root_job = ANY(l.run))
        )",
        job_id,
        target
    )
    .fetch_one(db)
    .await
    .ok()
    .flatten()
    .unwrap_or(false)
}

fn normalize_superadmin_secret(secret: Option<String>) -> Option<String> {
    secret.filter(|s| !s.trim().is_empty())
}

/// Whether `token` is the configured superadmin secret, compared in constant time.
pub fn is_superadmin_secret(secret: Option<&str>, token: &str) -> bool {
    secret.is_some_and(|s| {
        !s.trim().is_empty() && constant_time_eq::constant_time_eq(s.as_bytes(), token.as_bytes())
    })
}

pub struct AuthCache {
    db: DB,
    superadmin_secret: Option<String>,
    #[cfg(feature = "enterprise")]
    ext_jwks: Option<Arc<RwLock<ExternalJwks>>>,
}

impl AuthCache {
    pub fn new(
        db: DB,
        superadmin_secret: Option<String>,
        #[cfg(feature = "enterprise")] ext_jwks: Option<Arc<RwLock<ExternalJwks>>>,
    ) -> Self {
        AuthCache {
            db,
            superadmin_secret: normalize_superadmin_secret(superadmin_secret),
            #[cfg(feature = "enterprise")]
            ext_jwks,
        }
    }

    /// Drops every cached identity of `email`, whatever token it was resolved from. A change
    /// to what the user can reach must reach all of them: the AI session tools act through a
    /// JWT minted from the caller's cached identity, so the token presenting the change is
    /// not the one that will present the next request.
    pub fn invalidate_user(&self, email: &str) {
        AUTH_CACHE.retain(|_, cached| cached.authed.email != email);
    }

    /// `client_ip` is the address of the request presenting `token` (`ClientIp`), `None` outside
    /// one: a token restricted to `allowed_ips` resolves only when it is inside them.
    pub async fn get_authed(
        &self,
        w_id: Option<String>,
        token: &str,
        client_ip: Option<IpAddr>,
    ) -> Option<ApiAuthed> {
        Some(
            self.get_opt_job_authed(w_id, token, client_ip)
                .await?
                .authed,
        )
    }

    pub async fn get_opt_job_authed(
        &self,
        w_id: Option<String>,
        token: &str,
        client_ip: Option<IpAddr>,
    ) -> Option<OptJobAuthed> {
        self.get_opt_job_authed_lazy_ip(w_id, token, move || client_ip, log_ip_refusal)
            .await
            .ok()
            .flatten()
    }

    /// `client_ip` is resolved only for a token that has `allowed_ips`, so the hot path pays
    /// nothing for unrestricted tokens. `on_refused` gets the token prefix and address of a
    /// request refused for being outside them.
    async fn get_opt_job_authed_lazy_ip(
        &self,
        w_id: Option<String>,
        token: &str,
        client_ip: impl FnOnce() -> Option<IpAddr>,
        on_refused: impl FnOnce(&str, Option<IpAddr>),
    ) -> Result<Option<OptJobAuthed>, AuthLookupFailed> {
        let Some(mut opt_job_authed) = self.get_opt_job_authed_inner(w_id.clone(), token).await?
        else {
            return Ok(None);
        };
        // Checked per request, outside the cache: the cached identity carries the list, and each
        // request brings its own address.
        if let Some(allowed) = opt_job_authed.authed.allowed_ips.as_deref() {
            let client_ip = client_ip();
            if !crate::client_ip_allowed(Some(allowed), client_ip) {
                on_refused(
                    opt_job_authed.authed.token_prefix.as_deref().unwrap_or(""),
                    client_ip,
                );
                return Ok(None);
            }
        }
        // Single source of truth: mirror the resolved job_id onto the authed so
        // every consumer (require_super_admin, ...) sees that this identity came
        // from a job's WM_TOKEN, even on an AUTH_CACHE hit whose cached authed
        // predates this field.
        opt_job_authed.authed.job_id = opt_job_authed.job_id;
        // Read for each request, before any handler opens a transaction, so a check inside one
        // never needs a second connection. Never cached with the login: the role caches it reads
        // are the ones role changes clear. An unreadable role stays `None`, read again later.
        if let Some(w_id) = w_id.as_deref() {
            opt_job_authed.authed.capabilities =
                windmill_common::roles::caller_capabilities(&self.db, w_id, &opt_job_authed.authed)
                    .await
                    .ok();
        }
        // The no-account rule is enforced here, once, for every guest request — not per
        // handler, where each guest-reachable route would have to remember it. Uncached,
        // so an account provisioned after the mint ends the guest session, and every
        // token derived from one, on its next request.
        if crate::scopes::has_guest_sentinel(opt_job_authed.authed.scopes.as_deref()) {
            let Some(w_id) = w_id else { return Ok(None) };
            let email = &opt_job_authed.authed.email;
            match windmill_common::workspaces::guest_session_stands(&self.db, &w_id, email).await {
                Ok(true) => {}
                Ok(false) => return Ok(None),
                Err(e) => {
                    tracing::error!("guest session check failed for {w_id}: {e:#}");
                    return Ok(None);
                }
            }
        }
        Ok(Some(opt_job_authed))
    }

    async fn get_opt_job_authed_inner(
        &self,
        w_id: Option<String>,
        token: &str,
    ) -> Result<Option<OptJobAuthed>, AuthLookupFailed> {
        // In no-auth mode there are no real tokens: resolve directly as the
        // admin superadmin so direct cache callers (e.g. get_all_runnables,
        // which re-validates the request token per workspace) don't reject the
        // fabricated token.
        if is_no_auth() {
            return Ok(Some(OptJobAuthed {
                authed: no_auth_admin_authed(),
                job_id: None,
            }));
        }
        // Reject an oversized guest bearer before the cache key is built from it: the key
        // copies and hashes the whole token, so the cap should bound that work too. Log it
        // like the other guest refusals, since get_opt_job_authed turns None into a bare 401.
        if token.starts_with(windmill_common::guest_jwt::BEARER_PREFIX)
            && token.len() > windmill_common::guest_jwt::MAX_GUEST_JWT_LEN
        {
            tracing::error!(
                "guest JWT refused: bearer is longer than {} bytes",
                windmill_common::guest_jwt::MAX_GUEST_JWT_LEN
            );
            return Ok(None);
        }
        let key = (
            w_id.as_ref().unwrap_or(&"".to_string()).to_string(),
            token.to_string(),
        );
        let s = AUTH_CACHE.get(&key).map(|c| c.to_owned());
        Ok(match s {
            Some(ExpiringAuthCache { authed, expiry, job_id }) if expiry > chrono::Utc::now() => {
                Some(OptJobAuthed { authed, job_id })
            }
            #[cfg(feature = "enterprise")]
            _ if token.starts_with("jwt_ext_") => {
                let authed_and_exp = match crate::ee_oss::jwt_ext_auth(
                    w_id.as_ref(),
                    token.trim_start_matches("jwt_ext_"),
                    self.ext_jwks.clone(),
                    &self.db,
                )
                .await
                {
                    Ok(r) => Some(r),
                    Err(e) => {
                        tracing::error!("JWT_EXT auth error: {:?}", e);
                        None
                    }
                };

                if let Some((authed, exp, job_id)) = authed_and_exp.clone() {
                    AUTH_CACHE.insert(
                        key,
                        ExpiringAuthCache {
                            authed: authed.clone(),
                            expiry: chrono::Utc.timestamp_nanos(exp as i64 * 1_000_000_000),
                            job_id,
                        },
                    );

                    Some(OptJobAuthed { authed, job_id })
                } else {
                    None
                }
            }
            _ if token.starts_with(windmill_common::guest_jwt::BEARER_PREFIX) => {
                // A workspace-less route never accepts a guest JWT: the identity is
                // pinned to the workspace its claim names, like a DB guest session.
                let Some(w_id) = w_id.as_deref() else {
                    return Ok(None);
                };
                // Strip exactly one prefix: `trim_start_matches` would strip repeated prefixes,
                // so `jwt_guest_jwt_guest_<jwt>` would reduce to a valid token that verifies and
                // is then cached under the full, non-canonical bearer key.
                let jwt = token
                    .strip_prefix(windmill_common::guest_jwt::BEARER_PREFIX)
                    .unwrap_or(token);
                let claims =
                    match windmill_common::guest_jwt::verify_for_workspace(&self.db, w_id, jwt)
                        .await
                    {
                        Ok(c) => c,
                        Err(e) => {
                            tracing::error!("guest JWT auth error for {w_id}: {e:#}");
                            return Ok(None);
                        }
                    };
                // The app being in guest mode (guest_app_admits). The door re-reads the
                // no-account rule per request through the sentinel below
                // (guest_session_stands), and the on-behalf resolver re-reads the mode.
                match windmill_common::workspaces::guest_app_admits(
                    &self.db,
                    w_id,
                    &claims.app_path,
                )
                .await
                {
                    Ok(true) => {}
                    Ok(false) => return Ok(None),
                    Err(e) => {
                        tracing::error!("guest JWT admit check failed for {w_id}: {e:#}");
                        return Ok(None);
                    }
                }
                // Resolve on the lowercased email: accounts are stored lowercased, so a
                // mixed-case claim would otherwise slip past the no-account gate and
                // resolve an account holder to a guest, and split the activity rows the
                // seat count reads.
                let email = claims.email.to_lowercase();
                // A guest is someone with no account at all; an account holder is refused,
                // never downgraded (the same rule as the signed-in guest mint).
                match windmill_common::users::has_any_account(&self.db, &email).await {
                    Ok(false) => {}
                    Ok(true) => return Ok(None),
                    Err(e) => {
                        tracing::error!("guest JWT account check failed: {e:#}");
                        return Ok(None);
                    }
                }
                // The instance allowance, checked and recorded transactionally. A stranger
                // past the cap on a capped instance is refused here; a returning guest
                // always passes. Recording an account holder is avoided by the check above.
                if !admit_and_record_guest_jwt(&self.db, w_id, &email, &claims.app_path).await {
                    return Ok(None);
                }
                // guest_session_scopes already carries the sentinel, and it is the whole
                // grant; a JWT has no label, so the sentinel is what governs it. It also
                // re-checks the path holds no scope metacharacter (verify already did).
                let scopes = match crate::scopes::guest_session_scopes(&claims.app_path) {
                    Ok(s) => Some(s),
                    Err(e) => {
                        tracing::error!("guest JWT app_path cannot be scoped for {w_id}: {e:#}");
                        return Ok(None);
                    }
                };
                // The JWT's own expiry caps a token minted from this session. The auth
                // cache entry itself is capped far shorter (GUEST_JWT_CACHE_TTL) so a
                // rotated or cleared key stops the session on re-verification, within
                // minutes, rather than only at exp (up to 24h away).
                let credential_expiry =
                    chrono::Utc.timestamp_nanos(claims.exp as i64 * 1_000_000_000);
                let cache_expiry = credential_expiry.min(chrono::Utc::now() + GUEST_JWT_CACHE_TTL);
                let authed = ApiAuthed {
                    username: email.clone(),
                    email,
                    is_admin: false,
                    is_operator: true,
                    groups: vec![],
                    folders: vec![],
                    scopes,
                    username_override: None,
                    username_override_is_token_label: false,
                    is_session_token: false,
                    token_prefix: Some(safe_token_prefix(token)),
                    read_only: false,
                    job_id: None,
                    credential_expiry: Some(credential_expiry),
                    mcp_client: None,
                    capabilities: None,
                    allowed_ips: None,
                    admin_withheld: false,
                    super_admin_withheld: false,
                };
                AUTH_CACHE.insert(
                    key,
                    ExpiringAuthCache {
                        authed: authed.clone(),
                        expiry: cache_expiry,
                        job_id: None,
                    },
                );
                Some(OptJobAuthed { authed, job_id: None })
            }
            _ if token.starts_with("jwt_") => {
                let jwt_token = token.trim_start_matches("jwt_");

                let jwt_result = jwt::decode_with_internal_secret::<JWTAuthClaims>(jwt_token).await;

                match jwt_result {
                    Ok(claims) => {
                        if w_id
                            .as_deref()
                            .is_some_and(|w_id| !claims.allowed_in_workspace(w_id))
                        {
                            tracing::error!("JWT auth error: workspace_id mismatch");
                            return Ok(None);
                        }
                        let is_session_token = is_session_label(claims.label.as_deref());
                        let (username_override, username_override_is_token_label) =
                            username_override_from_label(claims.label);

                        let authed = ApiAuthed {
                            email: claims.email,
                            username: claims.username,
                            // The claim is admin of the workspaces the token names; a route with
                            // no workspace names none of them.
                            is_admin: claims.is_admin && w_id.is_some(),
                            is_operator: claims.is_operator,
                            groups: claims.groups,
                            folders: claims.folders,
                            // Honor the scopes embedded in the JWT (mirrors the EE
                            // jwt_ext_ branch). The route middleware only enforces
                            // scopes when Some, so a None-scoped JWT (e.g. the job
                            // WM_TOKEN) keeps full user privileges as before.
                            scopes: claims.scopes,
                            username_override,
                            username_override_is_token_label,
                            is_session_token,
                            token_prefix: claims.audit_span,
                            read_only: false,
                            job_id: None,
                            credential_expiry: None,
                            mcp_client: claims.mcp_client,
                            capabilities: None,
                            allowed_ips: None,
                            admin_withheld: claims.admin_withheld,
                            super_admin_withheld: claims.super_admin_withheld,
                        };
                        // Fail closed: a `job_id` claim that does not parse must reject
                        // the token rather than resolve to `None`, which would clear the
                        // job provenance and uncap the token (GHSA-hfh4-cx4h-3fcr).
                        let job_id = match claims.job_id {
                            Some(j) => match uuid::Uuid::from_str(&j) {
                                Ok(job_id) => Some(job_id),
                                Err(_) => {
                                    tracing::error!("JWT auth error: job_id claim is not a uuid");
                                    return Ok(None);
                                }
                            },
                            None => None,
                        };
                        let mut expiry =
                            chrono::Utc.timestamp_nanos(claims.exp as i64 * 1_000_000_000);
                        if let Some(job_id) = job_id {
                            if !job_token_job_live(&self.db, job_id).await {
                                return Ok(None);
                            }
                            expiry = expiry.min(chrono::Utc::now() + JOB_LIVE_TTL);
                        }
                        AUTH_CACHE.insert(
                            key,
                            ExpiringAuthCache { authed: authed.clone(), expiry, job_id },
                        );

                        Some(OptJobAuthed { authed, job_id })
                    }
                    Err(err) => {
                        tracing::error!("JWT auth error: {:?}", err);
                        None
                    }
                }
            }
            _ => {
                let t_hash = hash_token(token);
                // A service-account session is bound to its workspace but also answers global
                // routes (whoami, the workspace list) as its own email, which the UI needs. It is
                // told apart by its owner, which no caller can set, not by its label alone, which
                // `/users/tokens/create` does not reserve.
                let user_o = sqlx::query!(
                    "UPDATE token SET last_used_at = now() WHERE
                        token_hash = $1
                        AND (expiration > NOW() OR expiration IS NULL)
                        AND (workspace_id IS NULL OR workspace_id = $2
                            OR ($2::text IS NULL AND owner IS NOT NULL
                                AND starts_with(label, 'impersonation:')))
                    RETURNING owner, email, super_admin, scopes, label, read_only,
                        allowed_ips::text[] AS allowed_ips, admin",
                    t_hash,
                    w_id.as_ref(),
                )
                .map(|x| {
                    (
                        (
                            x.owner,
                            x.email,
                            x.super_admin,
                            x.scopes,
                            x.label,
                            x.read_only,
                        ),
                        x.allowed_ips,
                        x.admin,
                    )
                })
                .fetch_optional(&self.db)
                .await
                .ok()
                .flatten();

                if let Some((user, allowed_ips, token_admin)) = user_o {
                    let admin_withheld = !token_admin;
                    // A session always stands for the account as it is; any other row carries
                    // superadmin rights only if it was minted with them.
                    let super_admin_withheld = !user.2 && !is_session_label(user.4.as_deref());
                    let allowed_ips = crate::token_ip_allowlist_oss::load_allowed_ips(allowed_ips);
                    let authed_o = {
                        match user {
                            (Some(owner), Some(email), super_admin, _, label, read_only)
                                if w_id.is_some() =>
                            {
                                let is_session_token = is_session_label(label.as_deref());
                                let (username_override, username_override_is_token_label) =
                                    username_override_from_label(label);
                                if let Some((prefix, name)) = owner.split_once('/') {
                                    if prefix == "u" {
                                        let lookup = if super_admin {
                                            Some((true, false))
                                        } else {
                                            let row = sqlx::query!(
                                                "SELECT is_admin, operator, workspace_role FROM usr where username = $1 AND \
                                                 workspace_id = $2 AND email = $3 AND disabled = false",
                                                name,
                                                &w_id.as_ref().unwrap(),
                                                &email
                                            )
                                            .fetch_optional(&self.db)
                                            .await
                                            .map_err(|e| {
                                                lookup_failed("membership", w_id.as_deref(), token, e)
                                            })?;
                                            match row {
                                                Some(r) => {
                                                    let restricted =
                                                        windmill_common::roles::member_is_restricted_db(
                                                            &self.db,
                                                            w_id.as_ref().unwrap(),
                                                            r.workspace_role,
                                                            r.operator,
                                                        )
                                                        .await
                                                        .map_err(|e| {
                                                            lookup_failed("role", w_id.as_deref(), token, e)
                                                        })?;
                                                    // A withheld admin acts as a member that
                                                    // is not restricted, not as an operator.
                                                    Some((
                                                        r.is_admin && token_admin,
                                                        restricted && !r.is_admin,
                                                    ))
                                                }
                                                None => None,
                                            }
                                        };

                                        if let Some((is_admin, is_operator)) = lookup {
                                            let w_id = &w_id.unwrap();
                                            let groups =
                                                get_groups_for_user(w_id, &name, &email, &self.db)
                                                    .await
                                                    .map_err(|e| {
                                                        lookup_failed(
                                                            "groups",
                                                            Some(w_id.as_str()),
                                                            token,
                                                            e,
                                                        )
                                                    })?;

                                            let folders = get_folders_for_user(
                                                w_id, &name, &groups, &self.db,
                                            )
                                            .await
                                            .map_err(|e| {
                                                lookup_failed(
                                                    "folders",
                                                    Some(w_id.as_str()),
                                                    token,
                                                    e,
                                                )
                                            })?;

                                            Some(ApiAuthed {
                                                email: email,
                                                username: name.to_string(),
                                                is_admin,
                                                is_operator,
                                                groups,
                                                folders,
                                                scopes: None,
                                                username_override,
                                                username_override_is_token_label,
                                                is_session_token,
                                                token_prefix: Some(safe_token_prefix(token)),
                                                read_only,
                                                job_id: None,
                                                credential_expiry: None,
                                                mcp_client: None,
                                                capabilities: None,
                                                allowed_ips: None,
                                                admin_withheld: false,
                                                super_admin_withheld: false,
                                            })
                                        } else {
                                            tracing::warn!(
                                                "Token owner u/{} is not a member of workspace {}; rejecting auth",
                                                name,
                                                w_id.as_deref().unwrap_or("")
                                            );
                                            None
                                        }
                                    } else if prefix == "g" {
                                        let group_exists = if super_admin {
                                            true
                                        } else {
                                            sqlx::query_scalar!(
                                                "SELECT EXISTS(SELECT 1 FROM group_ WHERE workspace_id = $1 AND name = $2)",
                                                &w_id.as_ref().unwrap(),
                                                name,
                                            )
                                            .fetch_one(&self.db)
                                            .await
                                            .map_err(|e| {
                                                lookup_failed("group", w_id.as_deref(), token, e)
                                            })?
                                            .unwrap_or(false)
                                        };

                                        if group_exists {
                                            let groups = vec![name.to_string()];
                                            let folders = get_folders_for_user(
                                                w_id.as_deref().unwrap(),
                                                "",
                                                &groups,
                                                &self.db,
                                            )
                                            .await
                                            .map_err(|e| {
                                                lookup_failed("folders", w_id.as_deref(), token, e)
                                            })?;
                                            Some(ApiAuthed {
                                                email: email,
                                                username: format!(
                                                    "{}{name}",
                                                    windmill_common::users::USERNAME_GROUP_PREFIX
                                                ),
                                                is_admin: false,
                                                groups,
                                                is_operator: false,
                                                folders,
                                                scopes: None,
                                                username_override,
                                                username_override_is_token_label,
                                                is_session_token,
                                                token_prefix: Some(safe_token_prefix(token)),
                                                read_only,
                                                job_id: None,
                                                credential_expiry: None,
                                                mcp_client: None,
                                                capabilities: None,
                                                allowed_ips: None,
                                                admin_withheld: false,
                                                super_admin_withheld: false,
                                            })
                                        } else {
                                            tracing::warn!(
                                                "Token owner g/{} is not a group in workspace {}; rejecting auth",
                                                name,
                                                w_id.as_deref().unwrap_or("")
                                            );
                                            None
                                        }
                                    } else {
                                        tracing::warn!(
                                            "Token owner '{}' has unrecognised prefix '{}'; rejecting auth",
                                            owner,
                                            prefix
                                        );
                                        None
                                    }
                                } else {
                                    tracing::warn!(
                                        "Token owner '{}' is missing a prefix (expected u/ or g/); rejecting auth",
                                        owner
                                    );
                                    None
                                }
                            }
                            (_, Some(email), super_admin, scopes, label, read_only) => {
                                let is_session_token = is_session_label(label.as_deref());
                                let is_guest_session =
                                    windmill_common::auth::is_guest_session_label(label.as_deref());
                                let (username_override, username_override_is_token_label) =
                                    username_override_from_label(label);
                                if w_id.is_some() {
                                    let row_o = sqlx::query!(
                                        "SELECT username, is_admin, operator, workspace_role FROM usr WHERE
                                            email = $1 AND workspace_id = $2 AND disabled = false",
                                        &email,
                                        w_id.as_ref().unwrap()
                                    )
                                    .map(|x| (x.username, x.is_admin, x.operator, x.workspace_role))
                                    .fetch_optional(&self.db)
                                    .await
                                    .map_err(|e| {
                                        lookup_failed("membership", w_id.as_deref(), token, e)
                                    })?;
                                    let row_o = match row_o {
                                        Some((username, is_admin, operator, workspace_role)) => {
                                            let restricted =
                                                windmill_common::roles::member_is_restricted_db(
                                                    &self.db,
                                                    w_id.as_ref().unwrap(),
                                                    workspace_role,
                                                    operator,
                                                )
                                                .await
                                                .map_err(|e| {
                                                    lookup_failed("role", w_id.as_deref(), token, e)
                                                })?;
                                            Some((
                                                username,
                                                is_admin,
                                                restricted && !is_admin && !super_admin,
                                            ))
                                        }
                                        None => None,
                                    };

                                    // No membership: the workspace may not exist at all, which
                                    // is answered as such rather than as a refused caller.
                                    if row_o.is_none() {
                                        let exists = sqlx::query_scalar!(
                                            "SELECT EXISTS(SELECT 1 FROM workspace WHERE id = $1)",
                                            w_id.as_ref().unwrap()
                                        )
                                        .fetch_one(&self.db)
                                        .await
                                        .map_err(|e| {
                                            lookup_failed("workspace", w_id.as_deref(), token, e)
                                        })?;
                                        if exists != Some(true) {
                                            return Err(AuthLookupFailed::NoSuchWorkspace);
                                        }
                                    }

                                    match row_o {
                                        Some((username, is_admin, is_operator)) => {
                                            let groups = get_groups_for_user(
                                                &w_id.as_ref().unwrap(),
                                                &username,
                                                &email,
                                                &self.db,
                                            )
                                            .await
                                            .map_err(|e| {
                                                lookup_failed("groups", w_id.as_deref(), token, e)
                                            })?;

                                            let folders = get_folders_for_user(
                                                w_id.as_deref().unwrap(),
                                                &username,
                                                &groups,
                                                &self.db,
                                            )
                                            .await
                                            .map_err(|e| {
                                                lookup_failed("folders", w_id.as_deref(), token, e)
                                            })?;
                                            Some(ApiAuthed {
                                                email,
                                                username,
                                                is_admin: (is_admin && token_admin) || super_admin,
                                                is_operator,
                                                groups,
                                                folders,
                                                scopes,
                                                username_override,
                                                username_override_is_token_label,
                                                is_session_token,
                                                token_prefix: Some(safe_token_prefix(token)),
                                                read_only,
                                                job_id: None,
                                                credential_expiry: None,
                                                mcp_client: None,
                                                capabilities: None,
                                                allowed_ips: None,
                                                admin_withheld: false,
                                                super_admin_withheld: false,
                                            })
                                        }
                                        None if super_admin => {
                                            // Fail closed on a DB error rather than
                                            // letting the email leak in as the username.
                                            match get_instance_username_or_fallback_to_email(
                                                &self.db, &email,
                                            )
                                            .await
                                            {
                                                Ok(username) => Some(ApiAuthed {
                                                    email,
                                                    username,
                                                    is_admin: super_admin,
                                                    is_operator: false,
                                                    groups: vec![],
                                                    folders: vec![],
                                                    scopes,
                                                    username_override,
                                                    username_override_is_token_label,
                                                    is_session_token,
                                                    token_prefix: Some(safe_token_prefix(token)),
                                                    read_only,
                                                    job_id: None,
                                                    credential_expiry: None,
                                                    mcp_client: None,
                                                    capabilities: None,
                                                    allowed_ips: None,
                                                    admin_withheld: false,
                                                    super_admin_withheld: false,
                                                }),
                                                Err(e) => {
                                                    tracing::error!(
                                                        "Failed to resolve instance username for superadmin {email}: {e:#}"
                                                    );
                                                    None
                                                }
                                            }
                                        }
                                        // A guest session: IdP-authenticated, member of
                                        // nothing. No `usr` lookup, groups or folders, so
                                        // every ACL denies it and the token's scopes are
                                        // its whole grant. After the superadmin arm, so
                                        // that token is never demoted into this one.
                                        None if is_guest_session => {
                                            // The server-minted label is the grant, never
                                            // the `guest` scope (a user-minted token's
                                            // scopes are whatever the caller typed); the
                                            // sentinel is pinned on here so every guest
                                            // control downstream sees a guest regardless.
                                            let scopes = Some(crate::scopes::with_guest_sentinel(
                                                scopes.unwrap_or_default(),
                                            ));
                                            Some(ApiAuthed {
                                                username: email.clone(),
                                                email,
                                                is_admin: false,
                                                is_operator: true,
                                                groups: vec![],
                                                folders: vec![],
                                                scopes,
                                                username_override,
                                                username_override_is_token_label,
                                                is_session_token,
                                                token_prefix: Some(safe_token_prefix(token)),
                                                read_only,
                                                job_id: None,
                                                credential_expiry: None,
                                                mcp_client: None,
                                                capabilities: None,
                                                allowed_ips: None,
                                                admin_withheld: false,
                                                super_admin_withheld: false,
                                            })
                                        }
                                        None => None,
                                    }
                                } else {
                                    Some(ApiAuthed {
                                        email: email.to_string(),
                                        username: email,
                                        is_admin: super_admin,
                                        is_operator: true,
                                        groups: Vec::new(),
                                        folders: Vec::new(),
                                        scopes,
                                        username_override,
                                        username_override_is_token_label,
                                        is_session_token,
                                        token_prefix: Some(safe_token_prefix(token)),
                                        read_only,
                                        job_id: None,
                                        credential_expiry: None,
                                        mcp_client: None,
                                        capabilities: None,
                                        allowed_ips: None,
                                        admin_withheld: false,
                                        super_admin_withheld: false,
                                    })
                                }
                            }
                            _ => None,
                        }
                    };
                    let authed_o = authed_o.map(|authed| ApiAuthed {
                        allowed_ips,
                        admin_withheld,
                        super_admin_withheld,
                        ..authed
                    });
                    if let Some(authed) = authed_o.as_ref() {
                        AUTH_CACHE.insert(
                            key,
                            ExpiringAuthCache {
                                authed: authed.clone(),
                                expiry: chrono::Utc::now()
                                    + chrono::Duration::try_seconds(120).unwrap(),
                                job_id: None,
                            },
                        );
                    }
                    authed_o.map(|authed| OptJobAuthed { authed, job_id: None })
                } else if is_superadmin_secret(self.superadmin_secret.as_deref(), token) {
                    let authed = ApiAuthed {
                        email: SUPERADMIN_SECRET_EMAIL.to_string(),
                        username: windmill_common::usernames::SUPERADMIN_SECRET_USERNAME
                            .to_string(),
                        is_admin: true,
                        is_operator: false,
                        groups: Vec::new(),
                        folders: Vec::new(),
                        scopes: None,
                        username_override: None,
                        username_override_is_token_label: false,
                        is_session_token: false,
                        token_prefix: Some(safe_token_prefix(token)),
                        read_only: false,
                        job_id: None,
                        credential_expiry: None,
                        mcp_client: None,
                        capabilities: None,
                        allowed_ips: None,
                        admin_withheld: false,
                        super_admin_withheld: false,
                    };
                    Some(OptJobAuthed { authed, job_id: None })
                } else {
                    None
                }
            }
        })
    }
}

/// How long a job token outlives its job at most: the auth cache entry and the liveness answer
/// are each held this long.
const JOB_LIVE_TTL: chrono::Duration = chrono::Duration::seconds(30);

lazy_static::lazy_static! {
    static ref JOB_LIVE_CACHE: Cache<uuid::Uuid, (bool, chrono::DateTime<chrono::Utc>)> =
        Cache::new(10_000);
}

/// A job token is valid while its job, or any job up its `parent_job` chain, is queued or running.
/// The ancestors are needed: the worker keeps a finished step's token to fetch earlier results for
/// the next steps' inputs, up through every enclosing flow. The root alone is not enough: an error
/// or success handler flow is a child of the job that already finished.
async fn job_token_job_live(db: &DB, job_id: uuid::Uuid) -> bool {
    if let Some((live, at)) = JOB_LIVE_CACHE.get(&job_id) {
        if chrono::Utc::now() < at + JOB_LIVE_TTL {
            return live;
        }
    }
    match sqlx::query_scalar!(
        "WITH RECURSIVE up AS (
            SELECT $1::uuid AS id, (SELECT parent_job FROM v2_job WHERE id = $1) AS parent_job
            UNION
            SELECT j.id, j.parent_job FROM v2_job j JOIN up ON j.id = up.parent_job
        )
        SELECT EXISTS(SELECT 1 FROM v2_job_queue q JOIN up ON q.id = up.id)",
        job_id
    )
    .fetch_one(db)
    .await
    {
        Ok(live) => {
            let live = live.unwrap_or(false);
            JOB_LIVE_CACHE.insert(job_id, (live, chrono::Utc::now()));
            live
        }
        Err(e) => {
            tracing::error!("Could not check whether job {job_id} is still queued: {e:#}");
            false
        }
    }
}

/// How long a guest JWT resolves from the auth cache before the arm re-runs (and
/// re-reads the key). A guest JWT is not revocable except by taking its app out of
/// guest mode or by rotating the key, so the entry must be short enough that a rotated key bites
/// soon, unlike a normal token whose row can be deleted. Also what makes the
/// day-keyed activity dedupe below reachable across a midnight.
const GUEST_JWT_CACHE_TTL: chrono::Duration = chrono::Duration::minutes(5);

/// A refused JWT (a stranger past the allowance) is remembered this long so a replayed
/// bearer does not take the instance-wide allowance advisory lock on every request.
/// Short, so a stranger admitted once the window frees is re-checked soon.
const GUEST_JWT_REFUSED_TTL: std::time::Duration = std::time::Duration::from_secs(30);

lazy_static::lazy_static! {
    // One `guest_activity` upsert and one `users.login_guest` audit per email,
    // workspace and day: the arm re-runs every GUEST_JWT_CACHE_TTL, and neither the
    // seat scan nor the audit trail wants a write each time. LRU-bounded; the day is in
    // the key, so a new day writes again.
    static ref GUEST_JWT_ACTIVITY_CACHE: Cache<String, ()> = Cache::new(2000);
    static ref GUEST_JWT_REFUSED_CACHE: Cache<String, std::time::Instant> = Cache::new(2000);
}

/// Admit a JWT guest against the instance allowance and record today's activity, in one
/// transaction so the advisory lock in `guest_admission` spans the count check and the
/// row that changes it. Returns false when the allowance refuses the email or on a DB
/// error, both of which deny the guest. Cached per email, workspace and day: a bearer
/// replayed every request runs this at most once a day, and a refused one is remembered
/// briefly so it does not re-take the allowance lock. `email` is already lowercased.
async fn admit_and_record_guest_jwt(db: &DB, w_id: &str, email: &str, app_path: &str) -> bool {
    let cache_key = format!("{email}|{w_id}|{}", chrono::Utc::now().date_naive());
    if GUEST_JWT_ACTIVITY_CACHE.get(&cache_key).is_some() {
        return true;
    }
    if GUEST_JWT_REFUSED_CACHE
        .get(&cache_key)
        .is_some_and(|at| at.elapsed() < GUEST_JWT_REFUSED_TTL)
    {
        return false;
    }
    let mut tx = match db.begin().await {
        Ok(tx) => tx,
        Err(e) => {
            tracing::error!("guest JWT tx begin failed for {w_id}: {e:#}");
            return false;
        }
    };
    // The allowance and the row that changes it, in one transaction: guest_admission
    // takes a transaction-scoped advisory lock, so the count check and the insert cannot
    // race two strangers past the cap. Only a real allowance refusal is negative-cached;
    // a transient DB error denies this request but must not lock the email out for 30s.
    match windmill_common::workspaces::guest_admission(&mut *tx, email).await {
        Ok(()) => {}
        Err(e @ windmill_common::error::Error::PermissionDenied(_)) => {
            // The guest hits a bare 401 (the reason must not leak to an unauthenticated caller);
            // warn so an admin sees the cap in logs, since it is the actionable signal here.
            tracing::warn!("guest JWT refused (guest allowance) for {w_id}: {e:#}");
            GUEST_JWT_REFUSED_CACHE.insert(cache_key, std::time::Instant::now());
            return false;
        }
        Err(e) => {
            tracing::error!("guest JWT allowance check failed for {w_id}: {e:#}");
            return false;
        }
    }
    // The conditional `WHERE NOT jwt_entry` flips the flag only on its false-to-true
    // transition, so the upsert returns a row exactly once per email per day: on the
    // fresh insert, or on the first JWT after an identity-provider sign-in created
    // today's row with `jwt_entry = false`. The audit is gated on that, decided
    // atomically by the conflicting tuple, so concurrent first requests (a metered
    // instance takes no advisory lock) audit at most once.
    let first_jwt = sqlx::query_scalar!(
        r#"INSERT INTO guest_activity (email, workspace_id, day, jwt_entry)
         VALUES ($1, $2, CURRENT_DATE, true)
         ON CONFLICT (email, workspace_id, day)
         DO UPDATE SET jwt_entry = true, last_seen_at = now()
         WHERE NOT guest_activity.jwt_entry
         RETURNING 1 AS "audited!""#,
        email,
        w_id,
    )
    .fetch_optional(&mut *tx)
    .await;
    let first_jwt = match first_jwt {
        Ok(v) => v.is_some(),
        Err(e) => {
            tracing::error!("recording guest JWT activity for {w_id}: {e:#}");
            return false;
        }
    };
    if let Err(e) = tx.commit().await {
        tracing::error!("guest JWT tx commit failed for {w_id}: {e:#}");
        return false;
    }
    GUEST_JWT_ACTIVITY_CACHE.insert(cache_key, ());
    // Audit last, best-effort, on its own connection: a failed `audit_partitioned`
    // insert aborts the transaction it runs in, so auditing before the commit would
    // let an audit failure drop the activity row that counts this guest.
    if first_jwt {
        let author = windmill_common::audit::AuditAuthor {
            email: email.to_string(),
            username: email.to_string(),
            username_override: None,
            token_prefix: None,
        };
        if let Err(e) = windmill_audit::audit_oss::audit_log(
            db,
            &author,
            "users.login_guest",
            windmill_audit::ActionKind::Create,
            w_id,
            Some(app_path),
            Some([("entry", "jwt")].into()),
        )
        .await
        {
            tracing::error!("auditing guest JWT login for {w_id}: {e:#}");
        }
    }
    true
}

/// Browsers send one or two; checking more would let one request try many guessed tokens
/// while `BRUTE_FORCE_COUNTER` counts a single failure.
const MAX_SESSION_COOKIES: usize = 4;

/// The first `token` cookie values, parsed the way `Cookies` parses them, in the order sent.
fn session_cookie_values(parts: &Parts) -> Vec<String> {
    parts
        .headers
        .get_all(http::header::COOKIE)
        .iter()
        .filter_map(|h| h.to_str().ok())
        .flat_map(|h| h.split(';'))
        .filter_map(|c| tower_cookies::Cookie::parse_encoded(c).ok())
        .filter(|c| c.name() == COOKIE_NAME)
        .map(|c| c.value_trimmed().to_owned())
        .take(MAX_SESSION_COOKIES)
        .collect()
}

/// A browser can hold two `token` cookies for one host: this instance's, and one a parent-domain
/// instance set with `Domain=` (app.windmill.dev on `.windmill.dev`), which JS cannot clear since
/// it is HttpOnly. Browsers disagree on their order (Safari sends the host's first, Chrome last),
/// so neither position can be trusted: keep the first one that is a live session here.
async fn pick_live_session_token<S: Send + Sync>(
    parts: &mut Parts,
    state: &S,
    candidates: Vec<String>,
) -> Option<String> {
    // `Cookies::get` keeps the last duplicate: the pick when nothing can be checked.
    let fallback = candidates.last().cloned();
    let Ok(Extension(cache)) = Extension::<Arc<AuthCache>>::from_request_parts(parts, state).await
    else {
        return fallback;
    };
    let hashes: Vec<String> = candidates.iter().map(|t| hash_token(t)).collect();
    // A browser keeps sending the same pair on every request, so the pick is cached. A token
    // revoked within the TTL can still be picked, and then fails authentication as revoked.
    let key = hashes.join(",");
    if let Some((picked, at)) = PICKED_SESSION_CACHE.get(&key) {
        if at.elapsed().as_secs() < TOKEN_EMAIL_CACHE_TTL_SECS {
            return picked.map(|i| candidates[i].clone()).or(fallback);
        }
    }
    let live: Vec<String> = match sqlx::query_scalar(
        "SELECT h FROM unnest($1::text[]) AS h \
         WHERE EXISTS (SELECT 1 FROM token WHERE token_hash = h \
                       AND (expiration > NOW() OR expiration IS NULL))",
    )
    .bind(&hashes)
    .fetch_all(&cache.db)
    .await
    {
        Ok(live) => live,
        Err(e) => {
            tracing::error!("checking duplicate session cookies: {e:#}");
            return fallback;
        }
    };
    let picked = hashes.iter().position(|h| live.contains(h));
    PICKED_SESSION_CACHE.insert(key, (picked, std::time::Instant::now()));
    picked.map(|i| candidates[i].clone()).or(fallback)
}

/// Set on a request whose session cookie [`refuse_foreign_cookie`] set aside, so that the
/// rejection names the reason rather than reading as a plain logged-out 401.
#[derive(Clone)]
struct ForeignCookieRefused(String);

/// Whether to set aside the session cookie of a state-changing request sent by a page of
/// another origin (see [`crate::request_site`]). The request then authenticates as if it had no
/// cookie: on its `token` query parameter if it has one, else not at all, so routes that take
/// an optional caller (public apps, approval links, HTTP routes, login callbacks) still serve
/// it anonymously. Safe methods are left to the routes that act on a GET, which check for
/// themselves (`CrossSiteGetGuard`).
fn refuse_foreign_cookie(parts: &mut Parts) -> bool {
    if parts.method.is_safe() {
        return false;
    }
    if parts.extensions.get::<ForeignCookieRefused>().is_some() {
        return true;
    }
    let Some(foreign) = crate::request_site::foreign_request(&parts.headers, &parts.uri) else {
        return false;
    };
    foreign.log("ignoring the session cookie");
    let message = foreign.cookie_refusal_message(&parts.headers);
    parts.extensions.insert(ForeignCookieRefused(message));
    true
}

pub(crate) async fn extract_token<S: Send + Sync>(parts: &mut Parts, state: &S) -> Option<String> {
    let auth_header = parts
        .headers
        .get(http::header::AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .and_then(|s| s.strip_prefix("Bearer "));

    let from_cookie = match auth_header {
        Some(x) => Some(x.to_owned()),
        None => {
            let candidates = session_cookie_values(parts);
            let cookie = if candidates.len() > 1 {
                pick_live_session_token(parts, state, candidates).await
            } else {
                Extension::<Cookies>::from_request_parts(parts, state)
                    .await
                    .ok()
                    .and_then(|cookies| {
                        cookies
                            .get(COOKIE_NAME)
                            .map(|c| c.value_trimmed().to_owned())
                    })
            };
            // A nested router sees its own suffix in `parts.uri`; the rule reads the full path.
            let uri = parts
                .extensions
                .get::<OriginalUri>()
                .map_or_else(|| parts.uri.clone(), |o| o.0.clone());
            cookie.filter(|_| {
                !refuse_foreign_cookie(parts)
                    && !crate::request_site::query_token_outranks_cookie(
                        &parts.method,
                        &parts.headers,
                        &uri,
                    )
            })
        }
    };

    #[derive(Deserialize)]
    struct Token {
        token: Option<String>,
    }
    match from_cookie {
        Some(token) => Some(token),
        None => {
            let token = Query::<Token>::from_request_parts(parts, state)
                .await
                .ok()
                .and_then(|Query(t)| t.token)?;
            // The superadmin secret is accepted only in the Authorization header: a query
            // string ends up in access logs and browser history.
            let secret = Extension::<Arc<AuthCache>>::from_request_parts(parts, state)
                .await
                .ok()
                .and_then(|Extension(cache)| cache.superadmin_secret.clone());
            (!is_superadmin_secret(secret.as_deref(), &token)).then_some(token)
        }
    }
}

#[derive(Clone, Debug)]
pub struct Tokened {
    pub token: String,
}

#[derive(Clone, Debug)]
pub struct OptTokened {
    #[allow(dead_code)]
    pub token: Option<String>,
}

struct BruteForceCounter {
    counter: AtomicU64,
    last_reset: AtomicI64,
}

lazy_static::lazy_static! {
    static ref BRUTE_FORCE_COUNTER: BruteForceCounter =
        BruteForceCounter { last_reset: AtomicI64::new(0), counter: AtomicU64::new(0) };
}

impl BruteForceCounter {
    async fn increment(&self) {
        let now = time::OffsetDateTime::now_utc().unix_timestamp();
        if self.counter.fetch_add(1, Ordering::Relaxed) > 10000 {
            tracing::error!(
                "Brute force attack to find valid token detected, sleeping unauthorized response for 2 seconds"
            );
            tokio::time::sleep(std::time::Duration::from_secs(2)).await;
        }
        if now - self.last_reset.load(Ordering::Relaxed) > 60 {
            self.counter.store(0, Ordering::Relaxed);
            self.last_reset.store(now, Ordering::Relaxed);
        }
    }
}

impl<S> FromRequestParts<S> for Tokened
where
    S: Send + Sync,
{
    type Rejection = (StatusCode, String);

    async fn from_request_parts(
        parts: &mut Parts,
        state: &S,
    ) -> std::result::Result<Self, Self::Rejection> {
        if parts.method == http::Method::OPTIONS {
            return Ok(Tokened { token: "".to_string() });
        };
        let already_tokened = parts.extensions.get::<Tokened>();
        if let Some(tokened) = already_tokened {
            Ok(tokened.clone())
        } else {
            let token_o = extract_token(parts, state).await;
            if let Some(token) = token_o {
                let tokened = Self { token };
                parts.extensions.insert(tokened.clone());
                Ok(tokened)
            } else if is_no_auth() {
                // In `--no-auth` mode requests carry no token, but handlers that
                // also require Tokened (e.g. global_whoami) must still resolve.
                let tokened = Self { token: "no_auth".to_string() };
                parts.extensions.insert(tokened.clone());
                Ok(tokened)
            } else if let Some(ForeignCookieRefused(message)) = parts.extensions.get() {
                Err((StatusCode::FORBIDDEN, message.clone()))
            } else {
                BRUTE_FORCE_COUNTER.increment().await;
                Err((StatusCode::UNAUTHORIZED, "Unauthorized".to_owned()))
            }
        }
    }
}

impl<S> FromRequestParts<S> for OptTokened
where
    S: Send + Sync,
{
    type Rejection = (StatusCode, String);

    async fn from_request_parts(
        parts: &mut Parts,
        state: &S,
    ) -> std::result::Result<Self, Self::Rejection> {
        if parts.method == http::Method::OPTIONS {
            return Ok(OptTokened { token: None });
        };
        let already_tokened = parts.extensions.get::<Tokened>();
        if let Some(tokened) = already_tokened {
            Ok(OptTokened { token: Some(tokened.token.clone()) })
        } else {
            let token_o = extract_token(parts, state).await;
            Ok(OptTokened { token: token_o })
        }
    }
}

/// Adds the suffixed form of each tag of an `if_jobs:filter_tags:` scope: in a dev workspace a
/// job allowed on `gpu` is queued on `gpu-dev`, and the token must still reach the jobs it starts.
fn expand_filter_tags_with_dev_suffix(scopes: &mut [String], suffix: &str) {
    for scope in scopes.iter_mut() {
        if let Some(tags) = scope.strip_prefix("if_jobs:filter_tags:") {
            let expanded = tags
                .split(',')
                .flat_map(|t| {
                    let suffixed = windmill_common::worker::with_dev_workspace_suffix(t, suffix);
                    [t.to_string(), suffixed]
                })
                .unique()
                .join(",");
            *scope = format!("if_jobs:filter_tags:{expanded}");
        }
    }
}

/// Only while isolation is on and for a workspace whose jobs get the suffix then: otherwise the
/// suffixed tags are other tags the token was not given.
async fn expand_filter_tags_for_dev_workspace(
    db: &DB,
    workspace_id: &str,
    scopes: Option<&mut Vec<String>>,
) {
    let Some(scopes) = scopes else { return };
    if !windmill_common::worker::DEV_WORKSPACE_ISOLATION.load(std::sync::atomic::Ordering::Relaxed)
        || !scopes.iter().any(|s| s.starts_with("if_jobs:filter_tags:"))
    {
        return;
    }
    let (is_dev, in_dev_lineage) = windmill_common::workspaces::dev_lineage(db, workspace_id)
        .await
        .unwrap_or((
            workspace_id.starts_with(windmill_common::workspaces::WM_FORK_PREFIX),
            true,
        ));
    if windmill_common::worker::is_isolated_workspace(is_dev, in_dev_lineage) {
        let suffix = windmill_common::worker::DEV_WORKSPACE_TAG_SUFFIX.load();
        expand_filter_tags_with_dev_suffix(scopes, &suffix);
    }
}

pub fn transform_old_scope_to_new_scope(scopes: Option<&mut Vec<String>>) {
    if let Some(scopes) = scopes {
        for scope in scopes.iter_mut() {
            if scope.starts_with("run:") {
                let (_, part_scope) = scope.split_once(":").unwrap();

                if let Some((kind, path)) = part_scope.split_once("/") {
                    //appending a 's' as runnable kind is singular while new scope format expect it to be plural
                    *scope = format!("jobs:run:{}s:{}", kind, path);
                }
            } else if scope.starts_with("jobs:") {
                // Map old jobs scopes to new format
                let new_scope = match scope.as_str() {
                    "jobs:listjobs" => "jobs:read",
                    "jobs:runscript" => "jobs:run:scripts",
                    "jobs:runflow" => "jobs:run:flows",
                    "jobs:resumeflow" => "jobs:run:flows",
                    "jobs:deletejob" => "jobs:write",
                    _ => continue,
                };

                *scope = new_scope.to_string();
            }
        }
    }
}

pub fn maybe_get_workspace_id_from_path(path_vec: &[&str]) -> Option<String> {
    let workspace_id = if path_vec.len() >= 4 && path_vec[0] == "" && path_vec[2] == "w" {
        Some(path_vec[3].to_owned())
    } else if path_vec.len() >= 5
        && path_vec[0] == ""
        && path_vec[1] == "api"
        && path_vec[2] == "mcp"
        && path_vec[3] == "w"
    {
        Some(path_vec[4].to_owned())
    } else {
        if path_vec.len() >= 5 && path_vec[0] == "" && path_vec[2] == "srch" && path_vec[3] == "w" {
            Some(path_vec[4].to_owned())
        } else {
            None
        }
    };

    workspace_id
}

/// The workspace to resolve `token` in for a request to `path`: the one the path names, or on a
/// version route the one the token row is bound to. Those routes only ask whether the caller is
/// authenticated, and a bound row resolves nowhere else; every other route without a workspace
/// must keep refusing it.
pub async fn token_resolution_workspace(
    db: &DB,
    token: &str,
    path: &str,
    path_workspace: Option<String>,
) -> Option<String> {
    if path_workspace.is_some()
        || !crate::scopes::is_version_route(path)
        || token.starts_with("jwt_")
    {
        return path_workspace;
    }
    sqlx::query_scalar!(
        "SELECT workspace_id FROM token WHERE token_hash = $1 AND workspace_id IS NOT NULL AND (expiration > NOW() OR expiration IS NULL)",
        hash_token(token)
    )
    .fetch_optional(db)
    .await
    .ok()
    .flatten()
    .flatten()
}

/// `--no-auth` mode: compiled-in `oss` builds, or the `NO_AUTH` runtime flag on
/// any build (the runtime flag is force-disabled on CLOUD_HOSTED). When on,
/// every request resolves as the admin superadmin so a fronting gateway can
/// handle authentication instead.
pub fn is_no_auth() -> bool {
    cfg!(feature = "no_auth") || *windmill_common::worker::NO_AUTH
}

/// The synthetic superadmin identity returned for every request in no-auth mode.
fn no_auth_admin_authed() -> ApiAuthed {
    ApiAuthed {
        email: "admin@windmill.dev".to_string(),
        username: "admin".to_string(),
        is_admin: true,
        is_operator: false,
        groups: Vec::new(),
        folders: Vec::new(),
        scopes: None,
        username_override: None,
        username_override_is_token_label: false,
        is_session_token: false,
        token_prefix: None,
        read_only: false,
        job_id: None,
        credential_expiry: None,
        mcp_client: None,
        capabilities: None,
        allowed_ips: None,
        admin_withheld: false,
        super_admin_withheld: false,
    }
}

/// Resolves OptJobAuthed from request parts.
/// Takes ownership of Parts and returns them back, memoized into the extensions so a
/// second extraction in the same request is free.
#[allow(unreachable_code, unused_mut)]
pub async fn resolve_opt_job_authed(
    mut parts: Parts,
) -> std::result::Result<(OptJobAuthed, Parts), (Error, Parts)> {
    if parts.method == http::Method::OPTIONS {
        return Ok((OptJobAuthed::default(), parts));
    };

    if is_no_auth() {
        let authed = no_auth_admin_authed();
        // Handlers taking `Extension<ApiAuthed>` read this insert, as on the token path.
        parts.extensions.insert(authed.clone());
        return Ok((OptJobAuthed { authed, job_id: None }, parts));
    }

    // Safe only while what the route checks below read is fixed before the first
    // extraction: path and method always are, `workspace_id` only while every
    // `GatewayWorkspaceId` writer stays layered outside auth extraction.
    if let Some(opt_job_authed) = parts.extensions.get::<OptJobAuthed>().cloned() {
        return Ok((opt_job_authed, parts));
    }

    let already_tokened = parts.extensions.get::<Tokened>().cloned();
    let token_o = if let Some(token) = already_tokened {
        Some(token.token.clone())
    } else {
        extract_token(&mut parts, &()).await
    };
    if let Some(token) = token_o {
        if let Ok(Extension(cache)) =
            Extension::<Arc<AuthCache>>::from_request_parts(&mut parts, &()).await
        {
            let original_uri = OriginalUri::from_request_parts(&mut parts, &())
                .await
                .ok()
                .map(|x| x.0)
                .unwrap_or_default();
            let path_vec: Vec<&str> = original_uri.path().split("/").collect();
            let workspace_id = maybe_get_workspace_id_from_path(&path_vec).or_else(|| {
                parts
                    .extensions
                    .get::<windmill_common::db::GatewayWorkspaceId>()
                    .map(|g| g.0.clone())
            });

            let resolution_workspace = token_resolution_workspace(
                &cache.db,
                &token,
                original_uri.path(),
                workspace_id.clone(),
            )
            .await;
            let mut ip_refused = None;
            let resolved = cache
                .get_opt_job_authed_lazy_ip(
                    resolution_workspace,
                    &token,
                    || windmill_common::client_ip::client_ip_of_parts(&parts),
                    |prefix, ip| ip_refused = Some((prefix.to_string(), ip)),
                )
                .await;
            let resolved = match resolved {
                Ok(resolved) => resolved,
                Err(AuthLookupFailed::NoSuchWorkspace) => {
                    return Err((
                        Error::NotFound(format!(
                            "workspace {} not found",
                            workspace_id.as_deref().unwrap_or_default()
                        )),
                        parts,
                    ));
                }
                Err(AuthLookupFailed::Read) => {
                    return Err((
                        Error::InternalErr("Could not resolve the caller, retry later".to_string()),
                        parts,
                    ));
                }
            };
            if let Some((prefix, ip)) = ip_refused {
                if parts.extensions.get::<IpRefusalLogged>().is_none() {
                    log_ip_refusal(&prefix, ip);
                    parts.extensions.insert(IpRefusalLogged);
                }
            }
            if let Some(mut opt_job_authed) = resolved {
                let path = original_uri.path();
                let method = parts.method.as_str();
                if let Err(err) = check_route_layer(
                    &cache.db,
                    &token,
                    &mut opt_job_authed,
                    workspace_id.as_deref(),
                    path,
                    method,
                )
                .await
                {
                    return Err((err, parts));
                }
                let authed = &opt_job_authed.authed;
                parts.extensions.insert(authed.clone());

                Span::current().record("username", &authed.username.as_str());
                Span::current().record("email", &authed.email);

                // Mirror into the per-request LogContext so exported OTEL
                // LogRecords carry the same identifiers (the log bridge
                // doesn't walk span fields — see windmill_common::log_context).
                let username_copy = authed.username.clone();
                let email_copy = authed.email.clone();
                let workspace_copy = workspace_id.clone();
                windmill_common::log_context::update_log_context(move |c| {
                    windmill_common::log_context::LogContext {
                        username: Some(username_copy),
                        email: Some(email_copy),
                        workspace_id: workspace_copy.or_else(|| c.workspace_id.clone()),
                        ..c.clone()
                    }
                });

                if let Some(workspace_id) = workspace_id {
                    Span::current().record("workspace_id", &workspace_id);
                }
                // Separate from the ApiAuthed insert above, which handlers taking
                // `Extension<ApiAuthed>` read.
                parts.extensions.insert(opt_job_authed.clone());
                return Ok((opt_job_authed, parts));
            }
        }
    }
    if let Some(ForeignCookieRefused(message)) = parts.extensions.get() {
        let message = message.clone();
        return Err((Error::PermissionDenied(message), parts));
    }
    BRUTE_FORCE_COUNTER.increment().await;
    Err((Error::NotAuthorized("Unauthorized".to_string()), parts))
}

/// The workspaces a `jwt_` or `jwt_ext_` token's claims bind it to, or `None` for any other
/// token and for one naming no workspace. Prefixes are stripped as the auth arms strip them, and
/// the payload is read without verifying it, so this is asked only of a token its arm accepted;
/// one whose payload cannot be read here is held bound, to no workspace.
pub(crate) fn jwt_workspace_binding(token: &str) -> Option<Vec<String>> {
    #[derive(Deserialize)]
    struct Binding {
        workspace_id: Option<String>,
        workspace_ids: Option<Vec<String>>,
    }
    let jwt = if token.starts_with("jwt_ext_") {
        token.trim_start_matches("jwt_ext_")
    } else if token.starts_with("jwt_")
        && !token.starts_with(windmill_common::guest_jwt::BEARER_PREFIX)
    {
        token.trim_start_matches("jwt_")
    } else {
        return None;
    };
    match jwt::decode_without_verify::<Binding>(jwt) {
        Ok(Binding { workspace_id: None, workspace_ids: None }) => None,
        Ok(b) => Some(
            b.workspace_id
                .into_iter()
                .chain(b.workspace_ids.into_iter().flatten())
                .collect(),
        ),
        Err(_) => Some(vec![]),
    }
}

/// The route checks every request passes before its handler runs: job-token confinement,
/// scopes and `read_only`. `workspace_id` is the request's workspace, `None` on a global route.
/// Normalizes `opt_job_authed`'s scopes in place, as handlers then read them. Token
/// introspection calls this to report a verdict, so a check added to the route layer belongs
/// here rather than beside the call in `resolve_opt_job_authed`.
pub async fn check_route_layer(
    db: &DB,
    token: &str,
    opt_job_authed: &mut OptJobAuthed,
    workspace_id: Option<&str>,
    path: &str,
    method: &str,
) -> windmill_common::error::Result<()> {
    if workspace_id.is_none() {
        if opt_job_authed.job_id.is_some() {
            crate::scopes::check_job_token_for_global_route(path, method)?;
        } else if let Some(bound_to) = jwt_workspace_binding(token) {
            crate::scopes::check_workspace_bound_token_for_global_route(path, method, &bound_to)?;
        }
    }
    let own_job_runtime_route = match opt_job_authed.job_id {
        Some(job_id) if opt_job_authed.authed.scopes.is_some() => {
            crate::scopes::is_own_job_runtime_route(path, method, job_id)
                || match crate::scopes::flow_run_read_route_job(path, method) {
                    Some(target) => job_in_same_flow_run(db, job_id, target).await,
                    None => false,
                }
        }
        _ => false,
    };
    let authed = &mut opt_job_authed.authed;
    if authed.scopes.is_some() && !own_job_runtime_route {
        transform_old_scope_to_new_scope(authed.scopes.as_mut());
        if let Some(w_id) = workspace_id {
            expand_filter_tags_for_dev_workspace(db, w_id, authed.scopes.as_mut()).await;
        }
        crate::scopes::check_scopes_for_route(authed.scopes.as_deref(), path, method)?;
    }
    if authed.read_only {
        // MCP transport runs over POST (streamable HTTP / SSE handshake),
        // so the middleware can't safely reject mutating methods on it —
        // the MCP runner itself filters out write tools and rejects
        // mutating tool calls for read-only tokens. Narrow to the actual
        // transport endpoints: anything else under `/api/mcp/*` (OAuth
        // approve, token exchange, client registration) must still go
        // through the read-only check, otherwise a read-only token
        // could approve an OAuth flow that mints a new non-read-only
        // token.
        let is_mcp_transport = path == "/api/mcp/gateway"
            || path == "/api/mcp"
            || path.strip_prefix("/api/mcp/w/").is_some_and(|rest| {
                rest.split_once('/').is_some_and(|(_, tail)| {
                    tail == "mcp"
                        || tail.starts_with("mcp/")
                        || tail == "sse"
                        || tail == "list_tools"
                })
            });
        if !is_mcp_transport {
            crate::scopes::check_read_only_for_route(path, method)?;
        }
    }
    Ok(())
}

/// Returns the override and whether it names the token's *label* rather than the entity that
/// fired the request. Callers must not re-derive the second element from the first: the
/// `ephemeral-script-end-user-` arm forwards a `created_by` verbatim, and `created_by` is
/// unconstrained, so it may itself look like any of these shapes.
///
/// Only namespaces `create_token` rejects (`is_server_minted_label`) are trusted to name the
/// entity acting, so the label can only have come from a server-side mint. Tokens minted
/// before that guard existed are the remaining hole; closing it needs the token row to record
/// who minted it rather than inferring it from the label.
///
/// Note that a trigger whose identity is set server-side — the SMTP one builds an `email-*`
/// override directly — does not rely on this at all, so its prefix must not be trusted here.
pub(crate) fn username_override_from_label(label: Option<String>) -> (Option<String>, bool) {
    match label {
        Some(label) if label.starts_with("ephemeral-webhook-") => (Some(label), false),
        Some(label) if label.starts_with("ephemeral-script-end-user-") => (
            Some(
                label
                    .trim_start_matches("ephemeral-script-end-user-")
                    .to_string(),
            ),
            false,
        ),
        // User-mintable, so they name nobody in particular — the trigger panels merely
        // pre-fill `webhook-`/`http-`, and the editor mints the lsp one. The override keeps
        // its value because `require_job_read_access` matches it against the `created_by` of
        // jobs launched under it, which these shapes produced while they were trusted.
        Some(label) if label == "Ephemeral lsp token" => (Some("lsp".to_string()), true),
        Some(label)
            if label.starts_with("webhook-")
                || label.starts_with("http-")
                || label.starts_with("email-")
                || label.starts_with("ws-") =>
        {
            (Some(label), true)
        }
        Some(label)
            if label != "ephemeral-script"
                && label != "session"
                && label != windmill_common::auth::GUEST_SESSION_LABEL
                && !label.is_empty() =>
        {
            (
                Some(format!("{}{label}", crate::GENERIC_TOKEN_LABEL_PREFIX)),
                true,
            )
        }
        _ => (None, false),
    }
}

#[derive(FromRow, Serialize)]
pub struct TruncatedTokenWithEmail {
    pub label: Option<String>,
    pub token_prefix: String,
    pub expiration: Option<chrono::DateTime<chrono::Utc>>,
    pub created_at: chrono::DateTime<chrono::Utc>,
    pub last_used_at: chrono::DateTime<chrono::Utc>,
    pub scopes: Option<Vec<String>>,
    pub email: Option<String>,
}

pub async fn list_tokens_internal(
    db: &DB,
    w_id: &str,
    path: &str,
    is_flow: bool,
) -> JsonResult<Vec<TruncatedTokenWithEmail>> {
    let tokens = if is_flow {
        sqlx::query_as!(
            TruncatedTokenWithEmail,
            r#"
        SELECT label,
               token_prefix,
               expiration,
               created_at,
               last_used_at,
               scopes,
               email
        FROM token
        WHERE workspace_id = $1
          AND (
               scopes @> ARRAY['jobs:run:flows:' || $2]::text[]
               OR scopes @> ARRAY['run:flow/' || $2]::text[]
              )
        "#,
            w_id,
            path
        )
        .fetch_all(db)
        .await?
    } else {
        sqlx::query_as!(
            TruncatedTokenWithEmail,
            r#"
        SELECT label,
               token_prefix,
               expiration,
               created_at,
               last_used_at,
               scopes,
               email
        FROM token
        WHERE workspace_id = $1
          AND (
               scopes @> ARRAY['jobs:run:scripts:' || $2]::text[]
               OR scopes @> ARRAY['run:script/' || $2]::text[]
              )
        "#,
            w_id,
            path
        )
        .fetch_all(db)
        .await?
    };

    Ok(Json(tokens))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refusal_log_reports_once_per_interval_with_the_count() {
        let log = RefusalLog::default();
        let t0 = std::time::Instant::now();
        assert_eq!(log.note("tok_a", t0), Some(1));
        for _ in 0..4 {
            assert_eq!(
                log.note("tok_a", t0 + std::time::Duration::from_secs(1)),
                None
            );
        }
        // A token of its own is not held back by another's suppression.
        assert_eq!(log.note("tok_b", t0), Some(1));
        // The four suppressed refusals plus this one.
        assert_eq!(log.note("tok_a", t0 + REFUSAL_LOG_INTERVAL), Some(5));
        assert_eq!(log.note("tok_a", t0 + REFUSAL_LOG_INTERVAL), None);
    }

    #[test]
    fn filter_tags_reach_their_dev_workspace_form() {
        let mut scopes = vec![
            "jobs:read".to_string(),
            "if_jobs:filter_tags:gpu,bash-dev".to_string(),
        ];
        expand_filter_tags_with_dev_suffix(&mut scopes, "-dev");
        assert_eq!(
            scopes,
            vec!["jobs:read", "if_jobs:filter_tags:gpu,gpu-dev,bash-dev"]
        );
    }

    /// Dropping the `AUTH_CACHE` entry between the two resolutions is what makes a memo
    /// hit observable: only a working memo can answer the second one.
    #[tokio::test]
    async fn resolve_opt_job_authed_is_memoized() {
        // Never connected: an AUTH_CACHE hit resolves without a query, and AuthCache
        // only needs the handle to exist. Without the timeout a regression — which
        // falls through to a real lookup — spends sqlx's 30s default failing.
        let db = sqlx::postgres::PgPoolOptions::new()
            .acquire_timeout(std::time::Duration::from_millis(50))
            .connect_lazy("postgres://memo@127.0.0.1:1/memo")
            .expect("lazy pool");

        let token = "memo_guard_token";
        // Workspace-scoped: a job token on a workspace-less route is refused by
        // check_job_token_for_global_route before the memo is ever taken.
        let key = ("memo_workspace".to_string(), token.to_string());
        let job_id = uuid::Uuid::from_u128(0x6d656d6f);
        AUTH_CACHE.insert(
            key.clone(),
            ExpiringAuthCache {
                authed: ApiAuthed {
                    email: "memo@windmill.dev".to_string(),
                    username: "memo".to_string(),
                    ..Default::default()
                },
                expiry: chrono::Utc::now() + chrono::Duration::hours(1),
                job_id: Some(job_id),
            },
        );

        #[cfg(feature = "enterprise")]
        let cache = AuthCache::new(db, None, None);
        #[cfg(not(feature = "enterprise"))]
        let cache = AuthCache::new(db, None);

        let mut parts = http::Request::builder()
            .uri("/api/w/memo_workspace/jobs/list")
            .header(http::header::AUTHORIZATION, format!("Bearer {token}"))
            .body(())
            .unwrap()
            .into_parts()
            .0;
        parts.extensions.insert(Arc::new(cache));

        let (_, parts) = resolve_opt_job_authed(parts)
            .await
            .map_err(|(e, _)| e)
            .expect("first resolution");

        AUTH_CACHE.remove(&key);

        let (second, _) = resolve_opt_job_authed(parts)
            .await
            .map_err(|(e, _)| e)
            .expect("second resolution must hit the memo, not re-resolve");
        assert_eq!(second.authed.username, "memo");
        // The wrapper must survive whole: memoizing only the inner ApiAuthed and
        // rebuilding around it drops the provenance forbid_elevated_job_token gates on.
        assert_eq!(second.job_id, Some(job_id));
    }
}
