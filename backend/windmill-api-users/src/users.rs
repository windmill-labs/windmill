/*
 * Author: Ruben Fiszel
 * Copyright: Windmill Labs, Inc 2022
 * This file and its contents are licensed under the AGPLv3 License.
 * Please see the included NOTICE for copyright information and
 * LICENSE-AGPL for a copy of the license.
 */

#![allow(non_snake_case)]

use sqlx::{Postgres, Transaction};

use std::sync::atomic::AtomicBool;
use std::sync::Arc;
use std::sync::LazyLock;
use std::time::Duration;
use windmill_common::client_ip::ClientIp;

use windmill_api_auth::ApiAuthed;

pub use windmill_api_auth::Tokened;

use argon2::{Argon2, PasswordHasher, PasswordVerifier};
use axum::{
    extract::{Extension, Path, Query},
    response::{IntoResponse, Response},
    routing::{delete, get, post},
    Json, Router,
};
use hyper::{header::LOCATION, StatusCode};
use windmill_api_auth::{
    forbid_elevated_job_token, forbid_job_token_account_destruction, forbid_superadmin_job_token,
    require_super_admin, require_unrestricted_credentials, OptJobAuthed,
};
use windmill_common::usernames::{
    generate_instance_wide_unique_username, get_instance_username_or_create_pending,
};
use windmill_common::utils::{COOKIE_DOMAIN, IS_SECURE};
use windmill_common::webhook::WebhookShared;
use windmill_common::DB;

use serde::{Deserialize, Serialize};
use sqlx::FromRow;
use time::OffsetDateTime;
use tower_cookies::{Cookie, Cookies};
use tracing::Instrument;
use windmill_audit::audit_oss::audit_log;
use windmill_audit::ActionKind;
use windmill_common::audit::AuditAuthor;
use windmill_common::auth::{
    hash_token, lock_mcp_oauth_grants, safe_token_prefix, TOKEN_PREFIX_LEN,
};
use windmill_common::global_settings::{
    load_value_from_global_settings, parse_max_token_expiration_days,
    AUTOMATE_USERNAME_CREATION_SETTING, MAX_TOKEN_EXPIRATION_DAYS_SETTING,
};
use windmill_common::oauth2::InstanceEvent;
use windmill_common::per_minute_counter::PerMinuteCounter;
use windmill_common::users::truncate_token;
use windmill_common::users::COOKIE_NAME;
use windmill_common::users::{
    username_to_permissioned_as, EMAIL_COLUMN_MAX_LEN, PERMISSIONED_AS_MAX_LEN,
    SUPERADMIN_NOTIFICATION_EMAIL, SUPERADMIN_SECRET_EMAIL, SUPERADMIN_SYNC_EMAIL, VALID_EMAIL,
};
use windmill_common::utils::paginate;
use windmill_common::worker::CLOUD_HOSTED;
use windmill_common::workspaces::PaidPlan;
use windmill_common::{
    auth::{get_folders_for_user, get_groups_for_user},
    db::UserDB,
    error::{self, Error, JsonResult, Result},
    utils::{
        escape_ilike_pattern, not_found_if_none, rd_string, require_admin, Pagination, StripPath,
    },
};
use windmill_common::{BASE_URL, HUB_BASE_URL};
use windmill_git_sync::handle_deployment_metadata;

pub const COOKIE_PATH: &str = "/";

const TOKEN_CREATE_LIMIT_PER_MINUTE: u32 = 10;

static TOKEN_CREATE_RATE_LIMIT: LazyLock<PerMinuteCounter<String>> =
    LazyLock::new(PerMinuteCounter::new);

fn check_token_create_rate_limit(username: &str) -> Result<()> {
    if !*CLOUD_HOSTED {
        return Ok(());
    }

    if TOKEN_CREATE_RATE_LIMIT.try_increment(username.to_string(), TOKEN_CREATE_LIMIT_PER_MINUTE) {
        return Ok(());
    }

    Err(Error::Generic(
        StatusCode::TOO_MANY_REQUESTS,
        "Too many token creation requests. Please try again later.".to_string(),
    ))
}

pub fn workspaced_service() -> Router {
    Router::new()
        .route("/list", get(list_users))
        .route("/list_addable", get(list_addable_instance_users))
        .route("/list_usage", get(list_user_usage))
        .route("/list_usernames", get(list_usernames))
        .route("/exists", post(exists_username))
        .route("/get/{user}", get(get_workspace_user))
        .route("/update/{user}", post(update_workspace_user))
        .route("/delete/{user}", delete(delete_workspace_user))
        .route("/convert_to_group/{user}", post(convert_user_to_group))
        .route("/is_owner/{*path}", get(is_owner_of_path))
        .route("/whois/{username}", get(whois))
        .route("/whoami", get(whoami))
        .route("/leave", post(leave_workspace))
        .route("/username_to_email/{username}", get(username_to_email))
        .route(
            "/impersonate_service_account",
            post(impersonate_service_account),
        )
        .route("/exit_impersonation", post(exit_impersonation))
}

pub fn global_service() -> Router {
    Router::new()
        .route("/exists/{email}", get(exists_email))
        .route("/email", get(get_email))
        .route("/whoami", get(global_whoami))
        .nest("/totp", crate::totp::service())
        .route("/list_invites", get(list_invites))
        .route("/decline_invite", post(decline_invite))
        .route("/accept_invite", post(accept_invite))
        .route("/list_as_super_admin", get(list_users_as_super_admin))
        .route("/set_login_type/{user}", post(set_login_type))
        .route("/update/{user}", post(update_user))
        .route("/delete/{user}", delete(delete_user))
        .route("/username_info/{user}", get(get_instance_username_info))
        .route("/change_email/{user}", post(change_user_email))
        .route("/tokens/create", post(create_token))
        .route("/tokens/delete/{token_prefix}", delete(delete_token))
        .route(
            "/tokens/update_scopes/{token_prefix}",
            post(update_token_scopes),
        )
        .route(
            "/tokens/update_limits/{token_prefix}",
            post(update_token_limits),
        )
        .route(
            "/tokens/update_label/{token_prefix}",
            post(update_token_label),
        )
        .route("/tokens/list", get(list_tokens))
        .route("/tokens/risk_counts", get(token_risk_counts))
        .route(
            "/tokens/risk_counts_as_super_admin",
            get(token_risk_counts_as_super_admin),
        )
        .route(
            "/tokens/list_as_super_admin",
            get(list_tokens_as_super_admin),
        )
        .route(
            "/tokens/delete_as_super_admin/{email}/{token_prefix}",
            delete(delete_token_as_super_admin),
        )
        .route("/tokens/impersonate", post(impersonate))
        .route("/login_links", post(create_login_link))
        .route(
            "/cloud_trial_offer",
            post(set_cloud_trial_offer).get(get_cloud_trial_offer),
        )
        .route("/cloud_trial_offer/go", post(go_cloud_trial_offer))
        .route(
            "/onboarding_profile",
            post(set_onboarding_profile).get(get_onboarding_profile),
        )
        .route("/usage", get(get_usage))
        .route("/all_runnables", get(get_all_runnables))
        .route("/refresh_token", get(refresh_token))
        .route(
            "/tutorial_progress",
            post(update_tutorial_progress).get(get_tutorial_progress),
        )
        .route("/leave_instance", post(leave_instance))
        .route("/account_deletion_preview", get(account_deletion_preview))
        .route("/delete_account", post(delete_account))
        .route("/export", get(export_global_users))
        .route("/overwrite", post(overwrite_global_users))
}

pub fn make_unauthed_service() -> Router {
    Router::new()
        .route("/login", post(login))
        .route("/login/totp/setup", post(login_totp_setup))
        .route("/login/totp/enable", post(login_totp_enable))
        .route("/logout", post(logout).get(logout))
        .route("/is_first_time_setup", get(is_first_time_setup))
        .route("/request_password_reset", post(request_password_reset))
        .route("/login_link/{token}", get(consume_login_link))
        .route("/is_smtp_configured", get(is_smtp_configured))
        .route(
            "/is_password_login_disabled",
            get(is_password_login_disabled),
        )
        .route("/signup_status", get(signup_status))
}

pub use windmill_api_auth::{
    create_token_internal, fetch_api_authed, get_scope_tags, maybe_refresh_folders,
    require_is_writer, require_path_read_access_for_preview, NewToken, OptAuthed,
};

#[cfg(feature = "parquet")]
pub use windmill_api_auth::fetch_api_authed_from_permissioned_as;

#[derive(FromRow, Serialize)]
pub struct User {
    pub workspace_id: String,
    pub email: String,
    pub username: String,
    pub is_admin: bool,
    pub created_at: chrono::DateTime<chrono::Utc>,
    pub operator: bool,
    pub disabled: bool,
    pub role: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub added_via: Option<serde_json::Value>,
    pub is_service_account: bool,
    /// Whether `email` has an instance account (a `password` row). A member without one cannot
    /// log in until a superadmin creates it, or until they first sign in through SSO.
    pub has_instance_account: bool,
}

#[derive(Serialize)]
pub struct UserWithUsage {
    pub email: String,
    pub executions: Option<i64>,
}

#[derive(FromRow, Serialize, Debug)]
pub struct GlobalUserInfo {
    email: String,
    login_type: Option<String>,
    super_admin: bool,
    devops: bool,
    verified: bool,
    name: Option<String>,
    company: Option<String>,
    username: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    operator_only: Option<bool>,
    /// Populated only for service-account rows (which are workspace-scoped).
    /// `None` for password users since their admin status varies per workspace
    /// and is not surfaced by this aggregation.
    #[serde(skip_serializing_if = "Option::is_none")]
    is_workspace_admin: Option<bool>,
    first_time_user: bool,
    role_source: String,
    disabled: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    workspace_id: Option<String>,
}

#[derive(Serialize, Debug)]
pub struct UserInfo {
    pub workspace_id: String,
    pub email: String,
    pub username: String,
    pub is_admin: bool,
    pub is_super_admin: bool,
    pub created_at: chrono::DateTime<chrono::Utc>,
    pub groups: Vec<String>,
    pub operator: bool,
    pub disabled: bool,
    pub role: Option<String>,
    pub folders_read: Vec<String>,
    pub folders: Vec<String>,
    pub folders_owners: Vec<String>,
    pub name: Option<String>,
    pub is_service_account: bool,
    // True when this row is a superadmin viewing a workspace they are not a
    // member of (so `is_admin`/`role` reflect the superadmin fallback, not an
    // actual membership). Always false for real member rows.
    #[serde(default)]
    pub non_member: bool,
}

#[derive(FromRow, Serialize)]
pub struct WorkspaceInvite {
    pub workspace_id: String,
    pub email: String,
    pub is_admin: bool,
    pub operator: bool,
    pub role: String,
    pub parent_workspace_id: Option<String>,
}

#[allow(dead_code)]
#[derive(Deserialize)]
pub struct NewUser {
    pub email: String,
    /// Required when `login_type` is `password` (the default), ignored otherwise.
    pub password: Option<String>,
    pub super_admin: bool,
    pub name: Option<String>,
    pub company: Option<String>,
    pub skip_email: Option<bool>,
    /// `password`, `pending_oauth`, or a configured OAuth login client key.
    pub login_type: Option<String>,
}

#[derive(Deserialize)]
pub struct AcceptInvite {
    pub workspace_id: String,
    pub username: Option<String>,
}

#[derive(Deserialize)]
pub struct DeclineInvite {
    pub workspace_id: String,
}

#[derive(Deserialize)]
pub struct EditUser {
    pub is_super_admin: Option<bool>,
    pub is_devops: Option<bool>,
    pub name: Option<String>,
    pub disabled: Option<bool>,
}

#[derive(Deserialize)]
pub struct EditWorkspaceUser {
    pub is_admin: Option<bool>,
    /// Legacy role selector: `true` is the `operator` role, `false` `developer`. `role` wins.
    pub operator: Option<bool>,
    /// The member's role, one of the workspace's roles.
    pub role: Option<String>,
    pub disabled: Option<bool>,
}

#[allow(dead_code)]
#[derive(Deserialize)]
pub struct EditPassword {
    pub password: String,
}

#[derive(Deserialize)]
pub struct EditLoginType {
    pub login_type: String,
}

#[derive(FromRow, Serialize)]
pub struct TruncatedToken {
    pub label: Option<String>,
    pub token_prefix: String,
    pub expiration: Option<chrono::DateTime<chrono::Utc>>,
    pub created_at: chrono::DateTime<chrono::Utc>,
    pub last_used_at: chrono::DateTime<chrono::Utc>,
    pub scopes: Option<Vec<String>>,
    pub workspace_id: Option<String>,
    pub read_only: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub allowed_ips: Option<Vec<String>>,
    pub admin: bool,
    pub super_admin: bool,
    pub risks: Vec<String>,
}

// NewToken is re-exported from windmill-api-auth above

#[derive(Deserialize)]
pub struct Login {
    pub email: String,
    pub password: String,
    #[serde(default)]
    pub totp_code: Option<String>,
}

lazy_static::lazy_static! {
    static ref FIRST_TIME_SETUP: Arc<AtomicBool> = Arc::new(AtomicBool::new(true));
}

pub async fn is_first_time_setup(Extension(db): Extension<DB>) -> JsonResult<bool> {
    if !FIRST_TIME_SETUP.load(std::sync::atomic::Ordering::Relaxed) {
        return Ok(Json(false));
    }
    let single_user = sqlx::query_scalar!("SELECT 1 FROM password LIMIT 2")
        .fetch_all(&db)
        .await
        .ok()
        .unwrap_or_default()
        .len()
        == 1;
    if single_user {
        let user_is_admin_and_password_changeme = sqlx::query_scalar!(
            "SELECT 1 FROM password WHERE email = 'admin@windmill.dev' AND password_hash = '$argon2id$v=19$m=4096,t=3,p=1$oLJo/lPn/gezXCuFOEyaNw$i0T2tCkw3xUFsrBIKZwr8jVNHlIfoxQe+HfDnLtd12I'"
        ).fetch_all(&db)
        .await
        .ok()
        .unwrap_or_default()
        .len() == 1;
        if user_is_admin_and_password_changeme {
            let base_url_is_not_set =
                sqlx::query_scalar!("SELECT COUNT(*) FROM global_settings WHERE name = 'base_url'")
                    .fetch_optional(&db)
                    .await
                    .ok()
                    .flatten()
                    .flatten()
                    .unwrap_or(0)
                    == 0;
            if base_url_is_not_set {
                return Ok(Json(true));
            }
        }
    }
    FIRST_TIME_SETUP.store(false, std::sync::atomic::Ordering::Relaxed);
    Ok(Json(false))
}

#[derive(Deserialize)]
struct WorkspaceUsername {
    pub username: String,
}

async fn exists_username(
    authed: ApiAuthed,
    Extension(user_db): Extension<UserDB>,
    Path(w_id): Path<String>,
    Json(WorkspaceUsername { username }): Json<WorkspaceUsername>,
) -> JsonResult<bool> {
    let mut tx = user_db.begin(&authed).await?;
    let exists = sqlx::query_scalar!(
        "SELECT EXISTS(SELECT 1 FROM usr WHERE workspace_id = $1 AND username = $2)",
        &w_id,
        &username
    )
    .fetch_one(&mut *tx)
    .await?
    .unwrap_or(false);
    tx.commit().await?;
    Ok(Json(exists))
}

async fn list_users(
    authed: ApiAuthed,
    Extension(user_db): Extension<UserDB>,
    Path(w_id): Path<String>,
) -> JsonResult<Vec<User>> {
    if *CLOUD_HOSTED && w_id == "demo" {
        require_admin(authed.is_admin, &authed.username)?;
    }
    let mut tx = user_db.begin(&authed).await?;
    let rows = sqlx::query_as!(
        User,
        "
        SELECT workspace_id, username, email, is_admin, created_at, operator, disabled,
               COALESCE(workspace_role, CASE WHEN operator THEN 'operator' ELSE 'developer' END) AS role,
               added_via, is_service_account,
               EXISTS(SELECT 1 FROM password WHERE password.email = usr.email) AS \"has_instance_account!\"
          FROM usr
         WHERE workspace_id = $1
         ORDER BY email
         ",
        w_id
    )
    .fetch_all(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(Json(rows))
}

#[derive(Serialize)]
struct AddableInstanceUser {
    email: String,
    username: Option<String>,
}

#[derive(Deserialize)]
struct AddableInstanceUsersQuery {
    search: Option<String>,
    per_page: Option<i64>,
}

/// Instance accounts that can still be added to `w_id`, for the member picker. Service accounts
/// live in `usr` only, so selecting from `password` leaves them out.
async fn list_addable_instance_users(
    authed: ApiAuthed,
    Extension(db): Extension<DB>,
    Path(w_id): Path<String>,
    Query(AddableInstanceUsersQuery { search, per_page }): Query<AddableInstanceUsersQuery>,
) -> JsonResult<Vec<AddableInstanceUser>> {
    require_super_admin(&db, &authed).await?;
    let per_page = per_page.unwrap_or(10).clamp(1, 100);
    // An absent search yields '%%', which matches every row.
    let search = format!(
        "%{}%",
        escape_ilike_pattern(search.as_deref().unwrap_or_default())
    );

    // Every exclusion is part of the query so that the limit counts addable accounts only.
    let rows = sqlx::query_as!(
        AddableInstanceUser,
        "SELECT email, username FROM password
         WHERE disabled IS false
           AND (email ILIKE $2 OR username ILIKE $2)
           AND NOT EXISTS (SELECT 1 FROM usr WHERE usr.workspace_id = $1 AND usr.email = password.email)
         ORDER BY email
         LIMIT $3",
        w_id,
        search,
        per_page
    )
    .fetch_all(&db)
    .await?;

    Ok(Json(rows))
}

async fn list_user_usage(
    authed: ApiAuthed,
    Extension(user_db): Extension<UserDB>,
    Path(w_id): Path<String>,
) -> JsonResult<Vec<UserWithUsage>> {
    if *CLOUD_HOSTED && w_id == "demo" {
        require_admin(authed.is_admin, &authed.username)?;
    }
    let mut tx = user_db.begin(&authed).await?;
    let rows = tokio::time::timeout(
        Duration::from_secs(300),
        sqlx::query_as!(
            UserWithUsage,
            "
    SELECT usr.email, usage.executions
        FROM usr, LATERAL (
            SELECT COALESCE(SUM(COALESCE((c.extras->>'wac_last_segment_ms')::bigint, c.duration_ms) + 1000)/1000 , 0)::BIGINT executions
                FROM v2_job_completed c JOIN v2_job j USING (id)
                WHERE j.workspace_id = $1
                AND j.kind NOT IN ('flow', 'flowpreview', 'flownode', 'singlestepflow')
                AND j.permissioned_as_email = usr.email
                AND now() - '1 week'::interval < j.created_at
            ) usage
        WHERE workspace_id = $1
        ",
            w_id
        )
        .fetch_all(&mut *tx),
    )
    .await
    .map_err(|e| Error::internal_err(format!("Timed out while fetching user usage: {e:#}")))??;
    tx.commit().await?;
    Ok(Json(rows))
}

#[derive(Deserialize)]
struct ActiveUsersOnly {
    active_only: Option<bool>,
}

async fn list_users_as_super_admin(
    authed: ApiAuthed,
    Extension(db): Extension<DB>,
    Query(pagination): Query<Pagination>,
    Query(ActiveUsersOnly { active_only }): Query<ActiveUsersOnly>,
) -> JsonResult<Vec<GlobalUserInfo>> {
    require_super_admin(&db, &authed).await?;
    let per_page = pagination.per_page.unwrap_or(10000).max(1);
    let offset = (pagination.page.unwrap_or(1).max(1) - 1) * per_page;

    let rows = if active_only.is_some_and(|x| x) {
        sqlx::query_as!(
            GlobalUserInfo,
            r#"WITH active_users AS (SELECT distinct username as email FROM audit_partitioned WHERE timestamp > NOW() - INTERVAL '1 month' AND (operation = 'users.login' OR operation = 'oauth.login' OR operation = 'users.token.refresh')),
            authors as (SELECT distinct email FROM usr WHERE usr.operator IS false)
            SELECT email as "email!", (email NOT IN (SELECT email FROM authors)) as operator_only, NULL::bool as is_workspace_admin, login_type::text, verified as "verified!", super_admin as "super_admin!", devops as "devops!", name, company, username, first_time_user as "first_time_user!", role_source as "role_source!", disabled as "disabled!", NULL::text as workspace_id
            FROM password
            WHERE email IN (SELECT email FROM active_users)
            UNION ALL
            SELECT email as "email!", operator as operator_only, is_admin as is_workspace_admin, 'service_account'::text as login_type, true as "verified!", false as "super_admin!", false as "devops!", NULL::text as name, NULL::text as company, username, false as "first_time_user!", 'service_account'::text as "role_source!", disabled as "disabled!", workspace_id
            FROM usr
            WHERE is_service_account IS true
            ORDER BY "super_admin!" DESC, "devops!" DESC
            LIMIT $1 OFFSET $2"#,
            per_page as i32,
            offset as i32
        )
        .fetch_all(&db)
        .await?
    } else {
        sqlx::query_as!(
            GlobalUserInfo,
            r#"SELECT email as "email!", login_type::text, verified as "verified!", super_admin as "super_admin!", devops as "devops!", name, company, username, NULL::bool as operator_only, NULL::bool as is_workspace_admin, first_time_user as "first_time_user!", role_source as "role_source!", disabled as "disabled!", NULL::text as workspace_id FROM password
            UNION ALL
            SELECT email as "email!", 'service_account'::text as login_type, true as "verified!", false as "super_admin!", false as "devops!", NULL::text as name, NULL::text as company, username, operator as operator_only, is_admin as is_workspace_admin, false as "first_time_user!", 'service_account'::text as "role_source!", disabled as "disabled!", workspace_id
            FROM usr
            WHERE is_service_account IS true
            ORDER BY "super_admin!" DESC, "devops!" DESC, "email!"
            LIMIT $1 OFFSET $2"#,
            per_page as i32,
            offset as i32
        )
        .fetch_all(&db)
        .await?
    };

    Ok(Json(rows))
}

#[derive(Serialize, Deserialize)]
struct Progress {
    progress: u64,
    skipped_all: bool,
}
async fn get_tutorial_progress(
    authed: ApiAuthed,
    Extension(db): Extension<DB>,
) -> JsonResult<Progress> {
    let row = sqlx::query!(
        "SELECT progress::bigint as progress, skipped_all FROM tutorial_progress WHERE email = $1",
        authed.email
    )
    .fetch_optional(&db)
    .await?;

    if let Some(row) = row {
        Ok(Json(Progress {
            progress: row.progress.unwrap_or_default() as u64,
            skipped_all: row.skipped_all,
        }))
    } else {
        Ok(Json(Progress { progress: 0, skipped_all: false }))
    }
}

async fn update_tutorial_progress(
    authed: ApiAuthed,
    Extension(db): Extension<DB>,
    Json(progress): Json<Progress>,
) -> Result<String> {
    sqlx::query!(
        "INSERT INTO tutorial_progress (email, progress, skipped_all) VALUES ($2, $1::bigint::bit(64), $3) ON CONFLICT (email) DO UPDATE SET progress = EXCLUDED.progress, skipped_all = EXCLUDED.skipped_all",
        progress.progress as i64,
        authed.email,
        progress.skipped_all
    )
    .execute(&db)
    .await?;
    Ok("tutorial progress updated".to_string())
}

async fn list_usernames(
    authed: ApiAuthed,
    Extension(user_db): Extension<UserDB>,
    Path(w_id): Path<String>,
) -> JsonResult<Vec<String>> {
    if *CLOUD_HOSTED && w_id == "demo" {
        return Ok(Json(vec![
            authed.username,
            "other_usernames_redacted_in_demo_workspace".to_string(),
        ]));
    }
    let mut tx = user_db.begin(&authed).await?;
    let rows = sqlx::query_scalar!("SELECT username from usr WHERE workspace_id = $1", &w_id)
        .fetch_all(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(Json(rows))
}

async fn list_invites(
    authed: ApiAuthed,
    Extension(db): Extension<DB>,
) -> JsonResult<Vec<WorkspaceInvite>> {
    let mut tx = db.begin().await?;
    let rows = sqlx::query_as!(
        WorkspaceInvite,
        "SELECT
            workspace_invite.workspace_id,
            workspace_invite.email,
            workspace_invite.is_admin,
            workspace_invite.operator,
            COALESCE(workspace_invite.workspace_role, CASE WHEN workspace_invite.operator THEN 'operator' ELSE 'developer' END) AS \"role!\",
            workspace.parent_workspace_id
        FROM workspace_invite JOIN workspace ON workspace_invite.workspace_id = workspace.id WHERE email = $1",
        authed.email
    )
    .fetch_all(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(Json(rows))
}

lazy_static::lazy_static! {
    static ref INVALIDATE_ALL_SESSIONS_ON_LOGOUT: bool = std::env::var("INVALIDATE_ALL_SESSIONS_ON_LOGOUT")
        .unwrap_or("false".to_string())
        .parse::<bool>()
        .unwrap_or(false);
}

#[derive(Deserialize)]
struct LogoutQuery {
    rd: Option<String>,
}
async fn logout(
    method: http::Method,
    headers: http::HeaderMap,
    Tokened { token }: Tokened,
    cookies: Cookies,
    Extension(db): Extension<DB>,
    Query(LogoutQuery { rd }): Query<LogoutQuery>,
) -> Result<Response> {
    // A GET logout ends the session it rides on, so an image or a frame pointing at it must not:
    // only a page load (a link, a typed URL, a sign-out redirect) or a script may.
    if method == http::Method::GET {
        let is = |name: &str, values: &[&str]| {
            headers.get(name).map_or(true, |v| {
                values
                    .iter()
                    .any(|x| v.as_bytes().eq_ignore_ascii_case(x.as_bytes()))
            })
        };
        if !(is("sec-fetch-dest", &["document", "empty"])
            && is("sec-fetch-mode", &["navigate", "cors", "same-origin"]))
        {
            return Err(Error::PermissionDenied(
                "logout must be opened as a page or sent by a script, not loaded as an image or a frame".to_string(),
            ));
        }
    }
    let mut cookie = Cookie::new(COOKIE_NAME, "");
    cookie.set_path(COOKIE_PATH);
    if COOKIE_DOMAIN.is_some() {
        cookie.set_domain(COOKIE_DOMAIN.clone().unwrap());
    }
    cookies.remove(cookie);
    #[cfg(feature = "oauth2")]
    let sso_login = windmill_oauth::take_sso_login(&cookies);
    let mut tx = db.begin().await?;
    let t_hash = windmill_common::auth::hash_token(&token);
    let t_prefix = token.get(..TOKEN_PREFIX_LEN).unwrap_or(&token);

    let email = if *INVALIDATE_ALL_SESSIONS_ON_LOGOUT {
        // A guest's browser session is a session too: this is its one user-driven revocation.
        sqlx::query_scalar::<_, Option<String>>(
            "WITH email_lookup AS (
                SELECT email FROM token WHERE token_hash = $1
            )
            DELETE FROM token
            WHERE email = (SELECT email FROM email_lookup)
                AND label IN ('session', 'guest_session')
            RETURNING email",
        )
        .bind(&t_hash)
        .fetch_optional(&mut *tx)
        .await?
    } else {
        sqlx::query_scalar!(
            "DELETE FROM token WHERE token_hash = $1 RETURNING email",
            t_hash
        )
        .fetch_optional(&mut *tx)
        .await?
    };

    #[cfg(feature = "oauth2")]
    let provider_logout = sso_login
        .filter(|sso| email.as_ref().and_then(|e| e.as_deref()) == Some(sso.email.as_str()))
        .and_then(|sso| sso.logout_url(&BASE_URL.load()));
    #[cfg(not(feature = "oauth2"))]
    let provider_logout: Option<String> = None;

    if let Some(email) = email {
        let email = email.unwrap_or("noemail".to_string());
        let audit_message = if *INVALIDATE_ALL_SESSIONS_ON_LOGOUT {
            "users.logout_all"
        } else {
            "users.logout"
        };
        audit_log(
            &mut *tx,
            &AuditAuthor {
                email: email.clone(),
                username: email,
                username_override: None,
                token_prefix: Some(t_prefix.to_string()),
            },
            audit_message,
            ActionKind::Delete,
            "global",
            Some(&truncate_token(&token)),
            None,
        )
        .await?;
    }
    tx.commit().await?;
    if let Some(rd) = rd {
        if is_valid_logout_redirect(&rd).await {
            Ok((StatusCode::TEMPORARY_REDIRECT, [(LOCATION, rd)]).into_response())
        } else {
            tracing::warn!("Blocked logout redirect to non-whitelisted URL: {}", rd);
            Ok((StatusCode::OK, "logged out successfully".to_string()).into_response())
        }
    } else if let Some(url) = provider_logout {
        Ok((StatusCode::OK, url).into_response())
    } else {
        Ok((StatusCode::OK, "logged out successfully".to_string()).into_response())
    }
}

async fn is_valid_logout_redirect(rd: &str) -> bool {
    if rd.starts_with('/') {
        return same_origin_rd(Some(rd.to_string())).is_some();
    }
    if rd.chars().any(|c| c.is_ascii_control()) {
        return false;
    }
    let parsed = match url::Url::parse(rd) {
        Ok(u) => u,
        Err(_) => return false,
    };
    // Before the host check: `javascript://windmill.dev/...` has host `windmill.dev`.
    if !matches!(parsed.scheme(), "http" | "https") {
        return false;
    }
    let host: &str = match parsed.host_str() {
        Some(h) => h,
        None => return false,
    };
    if host == "windmill.dev" || host.ends_with(".windmill.dev") {
        return true;
    }
    let hub_url = (**HUB_BASE_URL.load()).clone();
    if let Ok(hub_parsed) = url::Url::parse(&hub_url) {
        if let Some(hub_host) = hub_parsed.host_str() {
            if host == hub_host {
                return true;
            }
        }
    }
    false
}

async fn whoami(
    Extension(db): Extension<DB>,
    Path(w_id): Path<String>,
    authed: ApiAuthed,
) -> JsonResult<UserInfo> {
    let is_guest = windmill_api_auth::scopes::has_guest_sentinel(authed.scopes.as_deref());
    let ApiAuthed {
        username,
        email,
        is_admin,
        is_operator,
        groups,
        folders,
        mcp_client,
        super_admin_withheld,
        ..
    } = authed;
    // A guest would otherwise fall through to the non-member branch below and be
    // handed a `superadmin` role. Answer it here, as the operator-shaped identity it is.
    if is_guest {
        return Ok(Json(UserInfo {
            workspace_id: w_id,
            email,
            username,
            name: None,
            is_admin: false,
            is_super_admin: false,
            created_at: chrono::Utc::now(),
            groups: vec![],
            operator: true,
            disabled: false,
            role: Some("guest".to_string()),
            folders_read: vec![],
            folders: vec![],
            folders_owners: vec![],
            is_service_account: false,
            non_member: true,
        }));
    }
    let user = get_user(&w_id, &username, &db).await?;
    // Only treat the row as "this user is a member" when its email matches; the
    // derived username is instance-unique so a match on a different email should
    // never happen, but guard against it so a non-member superadmin is never
    // shown another member's identity/role.
    if let Some(user) = user.filter(|u| u.email == email) {
        // The frontend gates pages on `operator`, so it reports what `caller_capabilities`
        // decides rather than the raw column: an admin (or superadmin) whose row still carries
        // `operator` holds everything. Admin and superadmin are the credential's, which a token
        // may withhold.
        let user = UserInfo {
            operator: is_operator && !is_admin,
            is_admin,
            is_super_admin: user.is_super_admin && !super_admin_withheld,
            ..user
        };
        // An external MCP token brings its own groups, which the request and the jobs it starts
        // act with, so report those rather than the stored memberships.
        if mcp_client.is_some() {
            return Ok(Json(UserInfo {
                groups,
                folders_read: folders.iter().map(|x| x.0.clone()).collect(),
                folders_owners: folders
                    .iter()
                    .filter(|x| x.2)
                    .map(|x| x.0.clone())
                    .collect(),
                folders: folders.into_iter().filter(|x| x.1).map(|x| x.0).collect(),
                ..user
            }));
        }
        Ok(Json(user))
    } else {
        Ok(Json(UserInfo {
            workspace_id: w_id,
            email,
            username,
            name: None,
            is_admin,
            is_super_admin: is_admin,
            created_at: chrono::Utc::now(),
            groups: groups,
            operator: false,
            disabled: false,
            role: Some("superadmin".to_string()),
            folders_read: folders.clone().into_iter().map(|x| x.0).collect(),
            folders: folders
                .clone()
                .into_iter()
                .filter_map(|x| if x.1 { Some(x.0) } else { None })
                .collect(),
            folders_owners: folders
                .into_iter()
                .filter_map(|x| if x.2 { Some(x.0) } else { None })
                .collect(),
            is_service_account: false,
            non_member: true,
        }))
    }
}

async fn global_whoami(
    Extension(db): Extension<DB>,
    ApiAuthed { email, super_admin_withheld, .. }: ApiAuthed,
    Tokened { token }: Tokened,
) -> JsonResult<GlobalUserInfo> {
    let user = sqlx::query_as!(
        GlobalUserInfo,
        "SELECT email, login_type::TEXT, super_admin, devops, verified, name, company, username, NULL::bool as operator_only, NULL::bool as is_workspace_admin, first_time_user, role_source, disabled, NULL::text as workspace_id FROM password WHERE \
         email = $1",
        email
    )
    .fetch_optional(&db)
    .await
    .map_err(|e| Error::internal_err(format!("fetching global identity: {e:#}")))?;

    if let Some(user) = user {
        // The credential's rights, which a token may withhold.
        Ok(Json(GlobalUserInfo {
            super_admin: user.super_admin && !super_admin_withheld,
            ..user
        }))
    } else if windmill_api_auth::is_superadmin_secret(
        windmill_api_auth::SUPERADMIN_SECRET.as_deref(),
        &token,
    ) {
        Ok(Json(GlobalUserInfo {
            email: email.clone(),
            login_type: Some("superadmin_secret".to_string()),
            super_admin: true,
            devops: false,
            verified: true,
            name: None,
            company: None,
            username: None,
            operator_only: None,
            is_workspace_admin: None,
            first_time_user: false,
            role_source: "manual".to_string(),
            disabled: false,
            workspace_id: None,
        }))
    } else {
        // Service accounts don't have a password row. The SA email is unique
        // per (workspace, username) and pinpoints a single usr row, so we can
        // surface its real role rather than pinning to operator.
        let sa_role = sqlx::query!(
            "SELECT operator, is_admin FROM usr WHERE email = $1 AND is_service_account IS true LIMIT 1",
            email
        )
        .fetch_optional(&db)
        .await
        .map_err(|e| Error::internal_err(format!("fetching service-account role: {e:#}")))?;

        Ok(Json(GlobalUserInfo {
            email: email.clone(),
            login_type: Some("service_account".to_string()),
            super_admin: false,
            devops: false,
            verified: true,
            name: None,
            company: None,
            username: None,
            operator_only: sa_role.as_ref().map(|r| r.operator).or(Some(true)),
            is_workspace_admin: sa_role.as_ref().map(|r| r.is_admin),
            first_time_user: false,
            role_source: "service_account".to_string(),
            disabled: false,
            workspace_id: None,
        }))
    }
}

async fn exists_email(Extension(db): Extension<DB>, Path(email): Path<String>) -> JsonResult<bool> {
    let exists = sqlx::query_scalar!(
        "SELECT EXISTS(SELECT 1 FROM password WHERE email = $1)",
        email
    )
    .fetch_one(&db)
    .await?
    .unwrap_or(false);
    Ok(Json(exists))
}

async fn get_email(ApiAuthed { email, .. }: ApiAuthed) -> Result<String> {
    Ok(email)
}

async fn get_usage(
    Extension(db): Extension<DB>,
    ApiAuthed { email, .. }: ApiAuthed,
) -> Result<String> {
    let usage = sqlx::query_scalar!(
        "
    SELECT usage.usage FROM usage
    WHERE is_workspace = false
    AND month_ = EXTRACT(YEAR FROM current_date) * 12 + EXTRACT(MONTH FROM current_date)
    AND id = $1",
        email
    )
    .fetch_optional(&db)
    .await?
    .unwrap_or(0);
    Ok(usage.to_string())
}

#[derive(FromRow, Serialize)]
pub struct User2 {
    pub workspace_id: String,
    pub email: String,
    pub username: String,
    pub is_admin: bool,
    pub created_at: chrono::DateTime<chrono::Utc>,
    pub operator: bool,
    pub disabled: bool,
    pub role: Option<String>,
    pub super_admin: bool,
    pub name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub added_via: Option<serde_json::Value>,
    pub is_service_account: bool,
    pub workspace_role: Option<String>,
}

async fn get_user(w_id: &str, username: &str, db: &DB) -> Result<Option<UserInfo>> {
    let user = sqlx::query_as!(
        User2,
        "SELECT usr.workspace_id, usr.email, usr.username, usr.is_admin, usr.created_at, usr.operator, usr.disabled, usr.role, usr.added_via, usr.is_service_account, usr.workspace_role, COALESCE(password.super_admin, false) as \"super_admin!\", password.name FROM usr LEFT JOIN password ON usr.email = password.email Where usr.username = $1 AND workspace_id = $2
        ",
        username,
        w_id
    )
    .fetch_optional(db)
    .await?;
    let groups = get_groups_for_user(
        &w_id,
        username,
        &user
            .as_ref()
            .map(|x| x.email.to_string())
            .unwrap_or_else(|| "".to_string()),
        db,
    )
    .await?;
    let folders = get_folders_for_user(&w_id, username, &groups, db).await?;

    Ok(user.map(|usr| UserInfo {
        groups,
        workspace_id: usr.workspace_id,
        email: usr.email,
        username: usr.username,
        name: usr.name,
        is_admin: usr.is_admin,
        is_super_admin: usr.super_admin,
        created_at: usr.created_at,
        operator: usr.operator,
        disabled: usr.disabled,
        role: Some(windmill_common::roles::resolve_role_name(
            usr.workspace_role,
            usr.operator,
        )),
        folders_read: folders.clone().into_iter().map(|x| x.0).collect(),
        folders: folders
            .clone()
            .into_iter()
            .filter_map(|x| if x.1 { Some(x.0) } else { None })
            .collect(),
        folders_owners: folders
            .into_iter()
            .filter_map(|x| if x.2 { Some(x.0) } else { None })
            .collect(),
        is_service_account: usr.is_service_account,
        non_member: false,
    }))
}

pub async fn is_owner_of_path(
    authed: ApiAuthed,
    Path((_w_id, path)): Path<(String, StripPath)>,
) -> JsonResult<bool> {
    let path = path.to_path();
    if authed.is_admin {
        Ok(Json(true))
    } else {
        Ok(Json(require_owner_of_path(&authed, path).is_ok()))
    }
}

pub use windmill_api_auth::require_owner_of_path;

// get_perm_in_extra_perms_for_authed and require_is_writer are re-exported from windmill-api-auth above
async fn whois(
    Extension(db): Extension<DB>,
    Path((w_id, username)): Path<(String, String)>,
) -> JsonResult<UserInfo> {
    let user_o = get_user(&w_id, &username, &db).await?;
    let user = not_found_if_none(user_o, "User", username)?;
    Ok(Json(user))
}

// async fn create_invite_code(
//     ApiAuthed { email, .. }: ApiAuthed,
//     Extension(db): Extension<DB>,
//     Json(nu): Json<NewInviteCode>,
// ) -> Result<(StatusCode, String)> {

//     let mut tx = db.begin().await?;
//     require_super_admin(&mut *tx, email).await?;

//     sqlx::query!(
//         "INSERT INTO invite_code
//             (code, seats_left)
//             VALUES ($1, $2)",
//         nu.code,
//         nu.seats
//     )
//     .execute(&mut *tx)
//     .await?;

//     tx.commit().await?;

//     Ok((
//         StatusCode::CREATED,
//         format!("new invite code {}", nu.code),
//     ))
// }

async fn decline_invite(
    authed: ApiAuthed,
    Extension(db): Extension<DB>,
    Json(nu): Json<DeclineInvite>,
) -> Result<(StatusCode, String)> {
    let mut tx = db.begin().await?;

    let is_admin = sqlx::query_scalar!(
        "DELETE FROM workspace_invite WHERE workspace_id = $1 AND email = $2 RETURNING is_admin",
        nu.workspace_id,
        authed.email,
    )
    .fetch_optional(&mut *tx)
    .await?;

    audit_log(
        &mut *tx,
        &authed,
        "users.decline_invite",
        ActionKind::Delete,
        &nu.workspace_id,
        Some(&authed.email),
        None,
    )
    .await?;
    tx.commit().await?;

    if is_admin.is_some() {
        Ok((
            StatusCode::OK,
            format!(
                "user {} declined invite to workspace {}",
                &authed.email, nu.workspace_id
            ),
        ))
    } else {
        Err(Error::NotFound(format!(
            "invite for {} not found",
            authed.email
        )))
    }
}

async fn accept_invite(
    authed: ApiAuthed,
    Extension(webhook): Extension<WebhookShared>,
    Extension(db): Extension<DB>,
    Json(nu): Json<AcceptInvite>,
) -> Result<(StatusCode, String)> {
    let mut tx = db.begin().await?;

    let r = sqlx::query!(
        "DELETE FROM workspace_invite WHERE workspace_id = $1 AND email = $2 RETURNING is_admin, operator, workspace_role",
        nu.workspace_id,
        authed.email,
    )
    .fetch_optional(&mut *tx)
    .await?;

    if let Some(r) = r {
        let already_in_workspace = sqlx::query_scalar!(
            "SELECT EXISTS(SELECT 1 FROM usr WHERE workspace_id = $1 AND email = $2)",
            &nu.workspace_id,
            &authed.email,
        )
        .fetch_one(&mut *tx)
        .await?
        .unwrap_or(false);

        if already_in_workspace {
            tx.commit().await?;
            return Ok((
                StatusCode::CREATED,
                format!(
                    "user {} accepted invite to workspace {}",
                    &authed.email, nu.workspace_id
                ),
            ));
        }
        let username;
        (tx, username) = join_workspace(
            &nu.workspace_id,
            &authed,
            nu.username,
            r.is_admin,
            r.operator,
            tx,
        )
        .await?;
        if let Some(role) = &r.workspace_role {
            sqlx::query!(
                "UPDATE usr SET workspace_role = $1 WHERE workspace_id = $2 AND username = $3",
                role,
                &nu.workspace_id,
                &username
            )
            .execute(&mut *tx)
            .await?;
        }

        audit_log(
            &mut *tx,
            &ApiAuthed { username: username.clone(), ..authed.clone() },
            "users.accept_invite",
            ActionKind::Create,
            &nu.workspace_id,
            Some(&authed.email),
            None,
        )
        .await?;
        tx.commit().await?;

        handle_deployment_metadata(
            &authed.email,
            &username,
            &db,
            &nu.workspace_id,
            windmill_git_sync::DeployedObject::User { email: authed.email.clone() },
            Some(format!("User '{}' accepted invite", &authed.email)),
            true,
            None,
        )
        .await?;
        webhook.send_instance_event(InstanceEvent::UserJoinedWorkspace {
            email: authed.email.clone(),
            workspace: nu.workspace_id.clone(),
            username: username,
        });
        Ok((
            StatusCode::CREATED,
            format!(
                "user {} accepted invite to workspace {}",
                &authed.email, nu.workspace_id
            ),
        ))
    } else {
        Err(Error::NotFound(format!(
            "invite for {} not found",
            authed.email
        )))
    }
}

async fn join_workspace<'c>(
    w_id: &str,
    authed: &ApiAuthed,
    username: Option<String>,
    is_admin: bool,
    operator: bool,
    mut tx: sqlx::Transaction<'c, sqlx::Postgres>,
) -> error::Result<(sqlx::Transaction<'c, sqlx::Postgres>, String)> {
    let automate_username_creation = sqlx::query_scalar!(
        "SELECT value FROM global_settings WHERE name = $1",
        AUTOMATE_USERNAME_CREATION_SETTING,
    )
    .fetch_optional(&mut *tx)
    .await?
    .map(|v| v.as_bool())
    .flatten()
    .unwrap_or(true);

    let username = if automate_username_creation {
        if username.is_some() && username.unwrap().len() > 0 {
            return Err(Error::BadRequest(
                "username is not allowed when username creation is automated".to_string(),
            ));
        }
        get_instance_username_or_create_pending(&mut tx, &authed.email).await?
    } else {
        let username = username.ok_or(Error::BadRequest("username is required".to_string()))?;
        let already_exists_username = sqlx::query_scalar!(
            "SELECT EXISTS(SELECT 1 FROM usr WHERE workspace_id = $1 AND username = $2)",
            &w_id,
            username,
        )
        .fetch_one(&mut *tx)
        .await?
        .unwrap_or(false);

        if already_exists_username {
            return Err(Error::BadRequest(format!(
                "user with username {} already exists in workspace {}",
                username, w_id
            )));
        }

        windmill_common::usernames::validate_username(&username)?;
        username.to_string()
    };

    let already_exists_email = sqlx::query_scalar!(
        "SELECT EXISTS(SELECT 1 FROM usr WHERE workspace_id = $1 AND email = $2)",
        &w_id,
        authed.email,
    )
    .fetch_one(&mut *tx)
    .await?
    .unwrap_or(false);

    if already_exists_email {
        return Err(Error::BadRequest(format!(
            "user with email {} already exists in workspace {}",
            authed.email, w_id
        )));
    }

    windmill_common::workspaces::check_new_member_sso(
        &mut *tx,
        &w_id,
        &authed.email,
        Some(&username),
    )
    .await?;

    sqlx::query!(
        "INSERT INTO usr
            (workspace_id, email, username, is_admin, operator)
            VALUES ($1, $2, $3, $4, $5)",
        &w_id,
        authed.email,
        username,
        is_admin,
        operator
    )
    .execute(&mut *tx)
    .await?;
    sqlx::query_as!(
        Group,
        "INSERT INTO usr_to_group (workspace_id, usr, group_) VALUES ($1, $2, $3) ON CONFLICT DO NOTHING",
        &w_id,
        username,
        "all",
    )
    .execute(&mut *tx)
    .await?;
    audit_log(
        &mut *tx,
        &AuditAuthor { username: username.clone(), ..authed.into() },
        "users.add_to_workspace",
        ActionKind::Create,
        &w_id,
        Some(&authed.email),
        None,
    )
    .await?;
    Ok((tx, username))
}

async fn leave_instance(Extension(db): Extension<DB>, authed: ApiAuthed) -> Result<String> {
    forbid_job_token_account_destruction(&authed)?;
    let mut tx = db.begin().await?;
    revoke_mcp_oauth_grants(&mut *tx, &authed.email, None).await?;
    sqlx::query!("DELETE FROM token WHERE email = $1", &authed.email)
        .execute(&mut *tx)
        .await?;
    sqlx::query!("DELETE FROM password WHERE email = $1", &authed.email)
        .execute(&mut *tx)
        .await?;
    windmill_common::user_drafts::delete_drafts_of_email(&mut *tx, &authed.email).await?;

    audit_log(
        &mut *tx,
        &authed,
        "workspaces.leave",
        ActionKind::Delete,
        "global",
        Some(&authed.email),
        None,
    )
    .await?;
    tx.commit().await?;

    Ok(format!("Left instance",))
}

/// The account and everything keyed on its address alone. Its memberships are
/// [`delete_workspace_user_internal`]'s. `usage` and `ai_free_token_usage` are kept: signing up
/// again with the same address must not renew the free quotas.
///
/// No authorization of its own: the caller must have established that the request comes from the
/// account's holder under unrestricted credentials, or from a superadmin.
pub async fn delete_account_rows(tx: &mut Transaction<'_, Postgres>, email: &str) -> Result<()> {
    revoke_mcp_oauth_grants(&mut **tx, email, None).await?;
    sqlx::query!("DELETE FROM token WHERE email = $1", email)
        .execute(&mut **tx)
        .await?;
    sqlx::query!("DELETE FROM password WHERE email = $1", email)
        .execute(&mut **tx)
        .await?;
    windmill_common::user_drafts::delete_drafts_of_email(&mut **tx, email).await?;
    sqlx::query!("DELETE FROM workspace_invite WHERE email = $1", email)
        .execute(&mut **tx)
        .await?;
    sqlx::query!("DELETE FROM email_to_igroup WHERE email = $1", email)
        .execute(&mut **tx)
        .await?;
    sqlx::query!("DELETE FROM magic_link WHERE email = $1", email)
        .execute(&mut **tx)
        .await?;
    sqlx::query!("DELETE FROM tutorial_progress WHERE email = $1", email)
        .execute(&mut **tx)
        .await?;
    Ok(())
}

/// A workspace the account deleting itself is an admin of.
#[derive(FromRow, Serialize)]
struct AdministeredWorkspace {
    id: String,
    name: String,
    archived: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    parent_workspace_id: Option<String>,
    /// Members and admins besides the account itself.
    other_members: i64,
    other_admins: i64,
    /// What keeps the workspace from being deleted, and the account with it when it has no other
    /// admin.
    #[sqlx(skip)]
    #[serde(skip_serializing_if = "Option::is_none")]
    paid_plan: Option<PaidPlan>,
    #[serde(skip)]
    premium: bool,
    #[serde(skip)]
    plan: Option<String>,
}

async fn administered_workspaces(
    conn: &mut sqlx::PgConnection,
    email: &str,
) -> Result<Vec<AdministeredWorkspace>> {
    let mut workspaces = sqlx::query_as::<_, AdministeredWorkspace>(
        "SELECT w.id, w.name, w.deleted AS archived, w.parent_workspace_id, w.premium, ws.plan,
                others.members AS other_members, others.admins AS other_admins
         FROM usr
         JOIN workspace w ON w.id = usr.workspace_id
         LEFT JOIN workspace_settings ws ON ws.workspace_id = w.id
         CROSS JOIN LATERAL (
             SELECT count(*) AS members,
                    -- One without an enabled account cannot log in to take over.
                    count(*) FILTER (WHERE o.is_admin AND EXISTS (
                        SELECT 1 FROM password p WHERE p.email = o.email AND NOT p.disabled
                    )) AS admins
             FROM usr o
             WHERE o.workspace_id = w.id AND o.email <> $1
               AND NOT o.disabled AND NOT o.is_service_account
         ) others
         WHERE usr.email = $1 AND usr.is_admin AND NOT usr.disabled AND w.id <> 'admins'
         ORDER BY w.name, w.id",
    )
    .bind(email)
    .fetch_all(conn)
    .await?;
    for w in &mut workspaces {
        // Forks included: one whose parent is gone can hold a subscription of its own.
        w.paid_plan = PaidPlan::of(w.premium, w.plan.as_deref());
    }
    Ok(workspaces)
}

async fn require_cloud_account_deletion(db: &DB, authed: &ApiAuthed) -> Result<()> {
    if !*CLOUD_HOSTED {
        return Err(Error::NotFound("cloud only".to_string()));
    }
    forbid_job_token_account_destruction(authed)?;
    require_unrestricted_credentials(db, authed, "Deleting an account").await
}

/// The workspaces to offer deleting along with the account, each through `workspaces/delete`.
async fn account_deletion_preview(
    Extension(db): Extension<DB>,
    authed: ApiAuthed,
) -> JsonResult<Vec<AdministeredWorkspace>> {
    require_cloud_account_deletion(&db, &authed).await?;
    let mut conn = db.acquire().await?;
    Ok(Json(
        administered_workspaces(&mut conn, &authed.email).await?,
    ))
}

/// Deletes the caller's account and memberships. Workspaces are deleted beforehand, one request
/// each: a deletion can take long, and one that fails must leave an account to retry it from.
async fn delete_account(Extension(db): Extension<DB>, authed: ApiAuthed) -> Result<String> {
    require_cloud_account_deletion(&db, &authed).await?;
    let email = &authed.email;
    let mut tx = db.begin().await?;

    // The account row before the memberships and tokens (see `lock_mcp_oauth_grants`).
    let privileged = sqlx::query_scalar::<_, bool>(
        "SELECT super_admin OR devops FROM password WHERE email = $1 FOR UPDATE",
    )
    .bind(email)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(|| Error::NotFound(format!("no account for {email}")))?;
    if privileged {
        return Err(Error::BadRequest(
            "A superadmin or devops account cannot delete itself: another superadmin has to \
             remove the role first"
                .to_string(),
        ));
    }

    // Two last admins leaving at once must not each count on the other staying: the second waits
    // here, and its count below is a later statement, so it sees the first one gone.
    sqlx::query(
        "SELECT 1 FROM workspace_settings
         WHERE workspace_id IN (SELECT workspace_id FROM usr WHERE email = $1 AND is_admin)
         ORDER BY workspace_id FOR UPDATE",
    )
    .bind(email)
    .execute(&mut *tx)
    .await?;
    // Nobody could reach the billing settings of these anymore.
    let paid = administered_workspaces(&mut *tx, email)
        .await?
        .into_iter()
        .filter(|w| w.paid_plan.is_some() && w.other_admins == 0)
        .map(|w| w.id)
        .collect::<Vec<_>>();
    if !paid.is_empty() {
        return Err(Error::BadRequest(format!(
            "You are the only admin of workspaces on a paid plan: {}. Name another admin or cancel \
             the subscription first, or contact support@windmill.dev.",
            paid.join(", ")
        )));
    }

    let memberships = sqlx::query_as::<_, (String, String)>(
        "SELECT workspace_id, username FROM usr WHERE email = $1 ORDER BY workspace_id",
    )
    .bind(email)
    .fetch_all(&mut *tx)
    .await?;
    for (w_id, username) in &memberships {
        delete_workspace_user_internal(w_id, username, email, &mut tx, Some(&authed)).await?;
    }
    delete_account_rows(&mut tx, email).await?;

    audit_log(
        &mut *tx,
        &authed,
        "users.delete_account",
        ActionKind::Delete,
        "global",
        Some(email),
        None,
    )
    .await?;
    tx.commit().await?;
    Ok(format!("Deleted account {email}"))
}

async fn get_workspace_user(
    ApiAuthed { username, is_admin, .. }: ApiAuthed,
    Extension(db): Extension<DB>,
    Path((w_id, username_to_update)): Path<(String, String)>,
) -> Result<Json<User>> {
    require_admin(is_admin, &username)?;

    let user = sqlx::query_as!(
        User,
        "SELECT workspace_id, username, email, is_admin, created_at, operator, disabled,
                COALESCE(workspace_role, CASE WHEN operator THEN 'operator' ELSE 'developer' END) AS role,
                added_via, is_service_account,
                EXISTS(SELECT 1 FROM password WHERE password.email = usr.email) AS \"has_instance_account!\"
         FROM usr WHERE username = $1 AND workspace_id = $2",
        &username_to_update,
        &w_id
    )
    .fetch_optional(&db)
    .await?;

    let user = not_found_if_none(user, "User", username_to_update)?;

    Ok(Json(user))
}

async fn update_workspace_user(
    authed: ApiAuthed,
    Extension(db): Extension<DB>,
    Path((w_id, username_to_update)): Path<(String, String)>,
    Json(eu): Json<EditWorkspaceUser>,
) -> Result<String> {
    require_admin(authed.is_admin, &authed.username)?;

    #[cfg(feature = "enterprise")]
    let seat_baseline = windmill_common::ee_oss::seat_cap_baseline(&db).await?;
    let mut tx = db.begin().await?;

    update_workspace_user_internal(
        &w_id,
        &username_to_update,
        eu.is_admin,
        eu.operator,
        eu.role,
        eu.disabled,
        &mut tx,
        Some(&authed),
    )
    .await?;

    #[cfg(feature = "enterprise")]
    if let Some(msg) =
        windmill_common::ee_oss::check_seat_cap_for_role_change(&seat_baseline, &mut tx).await?
    {
        return Err(Error::BadRequest(msg));
    }

    let user_email = sqlx::query_scalar!(
        "SELECT email FROM usr WHERE username = $1 AND workspace_id = $2",
        &username_to_update,
        &w_id
    )
    .fetch_optional(&mut *tx)
    .await?;
    let user_email = not_found_if_none(user_email, "User", &username_to_update)?;

    tx.commit().await?;

    handle_deployment_metadata(
        &authed.email,
        &authed.username,
        &db,
        &w_id,
        windmill_git_sync::DeployedObject::User { email: user_email.clone() },
        Some(format!("Updated user '{}'", &user_email)),
        true,
        None,
    )
    .await?;

    Ok(format!("user {} updated", user_email))
}

async fn convert_user_to_group(
    authed: ApiAuthed,
    Extension(db): Extension<DB>,
    Path((w_id, username_to_convert)): Path<(String, String)>,
) -> Result<String> {
    require_admin(authed.is_admin, &authed.username)?;
    let mut tx = db.begin().await?;

    // Get user email and current status
    let user_info = sqlx::query!(
        "SELECT email, is_admin, operator, added_via FROM usr WHERE username = $1 AND workspace_id = $2",
        username_to_convert,
        &w_id
    )
    .fetch_optional(&mut *tx)
    .await?;

    let user_info = not_found_if_none(user_info, "User", &username_to_convert)?;

    // Check if user is already a group user
    if let Some(added_via) = &user_info.added_via {
        if added_via.get("source").and_then(|v| v.as_str()) == Some("instance_group") {
            return Err(Error::BadRequest(
                "User is already a group user".to_string(),
            ));
        }
    }

    // Find which instance groups this user belongs to that are configured for auto-add in this workspace
    let eligible_groups = sqlx::query!(
        r#"
        SELECT
            eig.igroup as group_name,
            ws.auto_invite->'instance_groups_roles' as instance_groups_roles
        FROM email_to_igroup eig
        INNER JOIN workspace_settings ws ON ws.workspace_id = $1
        WHERE eig.email = $2
        AND ws.auto_invite->'instance_groups' ? eig.igroup
        "#,
        &w_id,
        &user_info.email
    )
    .fetch_all(&mut *tx)
    .await?;

    if eligible_groups.is_empty() {
        return Err(Error::BadRequest(
            "User is not a member of any instance groups configured for auto-add in this workspace"
                .to_string(),
        ));
    }

    let roles: std::collections::HashMap<String, String> = eligible_groups[0]
        .instance_groups_roles
        .clone()
        .and_then(|v| serde_json::from_value(v).ok())
        .unwrap_or_default();
    let group_names: Vec<String> = eligible_groups
        .iter()
        .map(|g| g.group_name.clone())
        .collect();
    let role_order: Vec<String> = windmill_common::roles::workspace_roles_on(&mut *tx, &w_id)
        .await?
        .iter()
        .map(|r| r.name.clone())
        .collect();
    let (primary_group_name, is_admin, role) =
        windmill_common::users::compute_highest_workspace_role(
            &group_names,
            &group_names,
            &roles,
            &role_order,
        );

    let instance_group_source = serde_json::json!({
        "source": "instance_group",
        "group": primary_group_name
    });

    sqlx::query!(
        "UPDATE usr SET added_via = $1, is_admin = $2 WHERE username = $3 AND workspace_id = $4",
        instance_group_source,
        is_admin,
        username_to_convert,
        &w_id
    )
    .execute(&mut *tx)
    .await?;
    set_workspace_role(&mut tx, &w_id, &username_to_convert, &role).await?;
    let role = if is_admin { "admin" } else { role.as_str() };

    audit_log(
        &mut *tx,
        &authed,
        "users.convert_to_group",
        ActionKind::Update,
        &w_id,
        Some(&username_to_convert),
        Some([("group", primary_group_name.as_str()), ("role", role)].into()),
    )
    .await?;

    tx.commit().await?;

    handle_deployment_metadata(
        &authed.email,
        &authed.username,
        &db,
        &w_id,
        windmill_git_sync::DeployedObject::User { email: user_info.email.clone() },
        Some(format!(
            "Converted user '{}' to group user (group: {}, role: {})",
            &user_info.email, primary_group_name, role
        )),
        true,
        None,
    )
    .await?;

    Ok(format!(
        "User {} converted to group user (group: {}, role: {})",
        username_to_convert, primary_group_name, role
    ))
}

async fn update_user(
    authed: ApiAuthed,
    OptJobAuthed { job_id, .. }: OptJobAuthed,
    Path(email_to_update): Path<String>,
    Extension(db): Extension<DB>,
    Json(eu): Json<EditUser>,
) -> Result<String> {
    require_super_admin(&db, &authed).await?;
    forbid_superadmin_job_token(&db, &authed.email, job_id).await?;
    let mut tx = db.begin().await?;

    // What this request changes, for the audit entry: a super-admin grant must be visible in the
    // audit log (and its stdout/OTEL copy), not just a parameterless "users.update".
    let audit_super_admin = eu.is_super_admin.map(|b| b.to_string());
    let audit_devops = eu.is_devops.map(|b| b.to_string());
    let audit_disabled = eu.disabled.map(|b| b.to_string());
    let audit_name_changed = eu.name.is_some();

    let mut new_super_admin: Option<bool> = None;
    if let Some(sa) = eu.is_super_admin {
        sqlx::query_scalar!(
            "UPDATE password SET super_admin = $1, role_source = 'manual' WHERE email = $2",
            sa,
            &email_to_update
        )
        .execute(&mut *tx)
        .await?;
        new_super_admin = Some(sa);
    }

    if let Some(dv) = eu.is_devops {
        sqlx::query_scalar!(
            "UPDATE password SET devops = $1, role_source = 'manual' WHERE email = $2",
            dv,
            &email_to_update
        )
        .execute(&mut *tx)
        .await?;
        // If super_admin wasn't explicitly set, we still need to refresh tokens
        if new_super_admin.is_none() {
            new_super_admin = sqlx::query_scalar!(
                "SELECT super_admin FROM password WHERE email = $1",
                &email_to_update
            )
            .fetch_optional(&mut *tx)
            .await?;
        }
    }

    if let Some(sa) = new_super_admin {
        // Delete session tokens to force re-login with new privileges
        sqlx::query!(
            "DELETE FROM token WHERE email = $1 AND label = 'session'",
            &email_to_update
        )
        .execute(&mut *tx)
        .await?;
        // A demotion strips superadmin from every other token; a promotion grants it to none,
        // since a token carries superadmin rights only when it was minted asking for them.
        sqlx::query!(
            "UPDATE token SET super_admin = false WHERE email = $2 AND label != 'session' AND NOT $1",
            sa,
            &email_to_update
        )
        .execute(&mut *tx)
        .await?;
    }

    // If the result is "user" (no elevation), recompute from instance groups.
    // Setting to "user" means "clear manual override, fall back to group role".
    // Manual elevated roles (devops/superadmin) are never overridden by groups.
    if eu.is_super_admin.is_some() || eu.is_devops.is_some() {
        let current = sqlx::query!(
            "SELECT super_admin, devops FROM password WHERE email = $1",
            &email_to_update
        )
        .fetch_optional(&mut *tx)
        .await?;

        if let Some(c) = current {
            if !c.super_admin && !c.devops {
                // Compute effective role from all instance groups
                let roles = sqlx::query_scalar!(
                    "SELECT ig.instance_role FROM email_to_igroup eig
                     JOIN instance_group ig ON ig.name = eig.igroup
                     WHERE eig.email = $1 AND ig.instance_role IS NOT NULL",
                    &email_to_update
                )
                .fetch_all(&mut *tx)
                .await?;

                let mut effective: Option<&str> = None;
                for role in roles.iter().flatten() {
                    match role.as_str() {
                        "superadmin" => {
                            effective = Some("superadmin");
                            break;
                        }
                        "devops" if effective.is_none() => {
                            effective = Some("devops");
                        }
                        _ => {}
                    }
                }

                if let Some(role) = effective {
                    let (sa, dv) = match role {
                        "superadmin" => (true, false),
                        _ => (false, true),
                    };
                    sqlx::query!(
                        "UPDATE password SET super_admin = $1, devops = $2, role_source = 'instance_group' WHERE email = $3",
                        sa, dv, &email_to_update
                    )
                    .execute(&mut *tx)
                    .await?;

                    // Re-invalidate tokens with the group role
                    sqlx::query!(
                        "DELETE FROM token WHERE email = $1 AND label = 'session'",
                        &email_to_update
                    )
                    .execute(&mut *tx)
                    .await?;
                    sqlx::query!(
                        "UPDATE token SET super_admin = false WHERE email = $2 AND label != 'session' AND NOT $1",
                        sa,
                        &email_to_update
                    )
                    .execute(&mut *tx)
                    .await?;
                }
            }
        }
    }

    if let Some(n) = eu.name {
        sqlx::query_scalar!(
            "UPDATE password SET name = $1 WHERE email = $2",
            n,
            &email_to_update
        )
        .execute(&mut *tx)
        .await?;
    }

    if let Some(d) = eu.disabled {
        #[cfg(feature = "enterprise")]
        if !d {
            if let Some(msg) =
                windmill_common::ee_oss::check_seat_cap_for_reactivation(&db, &email_to_update)
                    .await?
            {
                return Err(Error::BadRequest(msg));
            }
        }
        sqlx::query_scalar!(
            "UPDATE password SET disabled = $1 WHERE email = $2",
            d,
            &email_to_update
        )
        .execute(&mut *tx)
        .await?;
        if d {
            revoke_mcp_oauth_grants(&mut *tx, &email_to_update, None).await?;
            // Delete all tokens for immediate session revocation
            sqlx::query!("DELETE FROM token WHERE email = $1", &email_to_update)
                .execute(&mut *tx)
                .await?;
        }
    }

    let mut audit_params: std::collections::HashMap<&str, &str> = std::collections::HashMap::new();
    if let Some(v) = audit_super_admin.as_deref() {
        audit_params.insert("super_admin", v);
    }
    if let Some(v) = audit_devops.as_deref() {
        audit_params.insert("devops", v);
    }
    if let Some(v) = audit_disabled.as_deref() {
        audit_params.insert("disabled", v);
    }
    if audit_name_changed {
        audit_params.insert("name_changed", "true");
    }
    audit_log(
        &mut *tx,
        &authed,
        "users.update",
        ActionKind::Update,
        "global",
        Some(&email_to_update),
        (!audit_params.is_empty()).then_some(audit_params),
    )
    .await?;
    tx.commit().await?;
    Ok(format!("email {} updated", &email_to_update))
}

async fn delete_user(
    authed: ApiAuthed,
    OptJobAuthed { job_id, .. }: OptJobAuthed,
    Path(email_to_delete): Path<String>,
    Extension(db): Extension<DB>,
) -> Result<String> {
    require_super_admin(&db, &authed).await?;
    forbid_superadmin_job_token(&db, &authed.email, job_id).await?;
    let mut tx = db.begin().await?;

    if windmill_api_auth::scopes::is_provision_token(&authed) {
        // A missing row locks nothing: an account created at that address meanwhile would be
        // deleted unchecked, so only an existing, locked account goes further.
        let privileged = sqlx::query_scalar!(
            "SELECT super_admin OR devops FROM password WHERE email = $1 FOR UPDATE",
            &email_to_delete
        )
        .fetch_optional(&mut *tx)
        .await?
        .ok_or_else(|| Error::NotFound(format!("no account for {email_to_delete}")))?
        .unwrap_or(false);
        if privileged {
            return Err(Error::PermissionDenied(
                "this token cannot delete superadmin or devops accounts".to_string(),
            ));
        }
    }

    revoke_mcp_oauth_grants(&mut *tx, &email_to_delete, None).await?;
    sqlx::query!("DELETE FROM token WHERE email = $1", &email_to_delete)
        .execute(&mut *tx)
        .await?;
    sqlx::query!("DELETE FROM password WHERE email = $1", &email_to_delete)
        .execute(&mut *tx)
        .await?;
    windmill_common::user_drafts::delete_drafts_of_email(&mut *tx, &email_to_delete).await?;

    let memberships = sqlx::query!(
        "DELETE FROM usr WHERE email = $1 RETURNING username, workspace_id",
        &email_to_delete
    )
    .fetch_all(&mut *tx)
    .await?;

    for row in memberships {
        let username = row.username;
        // A tenant list names a principal of its workspace, so the name has to be freed in every
        // workspace this account belonged to: a later account taking the username would otherwise
        // inherit the data table access it had.
        windmill_common::workspaces::remove_datatable_tenant_in_workspace(
            &mut tx,
            &row.workspace_id,
            &format!("u/{username}"),
        )
        .await?;

        sqlx::query!("DELETE FROM password WHERE email = $1", &email_to_delete)
            .execute(&mut *tx)
            .await?;

        sqlx::query!(
            "DELETE FROM usr_to_group WHERE usr = $1 AND workspace_id = $2",
            &username,
            &row.workspace_id
        )
        .execute(&mut *tx)
        .await?;

        sqlx::query!(
            "DELETE FROM workspace_invite WHERE email = $1",
            &email_to_delete
        )
        .execute(&mut *tx)
        .await?;
    }

    // Remove user from all instance groups email_to_igroup
    sqlx::query!(
        "DELETE FROM email_to_igroup WHERE email = $1",
        &email_to_delete
    )
    .execute(&mut *tx)
    .await?;

    audit_log(
        &mut *tx,
        &authed,
        "users.delete",
        ActionKind::Delete,
        "global",
        Some(&email_to_delete),
        None,
    )
    .await?;
    tx.commit().await?;
    Ok(format!("email {} deleted", &email_to_delete))
}

#[derive(Deserialize)]
struct ChangeUserEmail {
    new_email: String,
}

/// `workspace.owner`, `workspace_settings.slack_email` and `usage.id` hold an email in a
/// `varchar(50)` until `widen_email_columns` has run. Postgres checks a value against the width
/// when planning the statement, so a longer address fails their updates even with no row to change.
const SHORT_EMAIL_COLUMN_MAX_LEN: usize = 50;

/// Move an account to a new email address, in place: the `password` row (and with it the
/// instance-wide username, the role and the login type) is kept and every email-keyed row is
/// repointed at the new address.
///
/// `audit` is deliberately left alone: it records who did what at the time, so rewriting it
/// would falsify history.
async fn change_user_email(
    authed: ApiAuthed,
    OptJobAuthed { job_id, .. }: OptJobAuthed,
    Path(old_email): Path<String>,
    Extension(db): Extension<DB>,
    Json(ce): Json<ChangeUserEmail>,
) -> Result<String> {
    require_super_admin(&db, &authed).await?;
    forbid_superadmin_job_token(&db, &authed.email, job_id).await?;

    // The target is matched verbatim (accounts predating email normalization can hold uppercase),
    // while the new address is normalized the same way account creation and login do.
    let old_email = old_email.trim().to_string();
    let new_email = ce.new_email.trim().to_lowercase();

    if !VALID_EMAIL.is_match(&new_email) || new_email.len() > EMAIL_COLUMN_MAX_LEN {
        return Err(Error::BadRequest(format!(
            "{new_email} is not a valid email address of at most {EMAIL_COLUMN_MAX_LEN} characters"
        )));
    }

    if new_email == old_email {
        return Err(Error::BadRequest(
            "The new email is identical to the current one".to_string(),
        ));
    }

    // Every API server caches the caller's identity behind their token and only drops it when the
    // invalidation event is polled, so moving your own account would leave you authenticating as an
    // address that no longer exists for a few seconds.
    if old_email.eq_ignore_ascii_case(&authed.email) {
        return Err(Error::BadRequest(
            "You cannot change your own email, ask another superadmin to do it".to_string(),
        ));
    }

    for reserved in [
        SUPERADMIN_SECRET_EMAIL,
        SUPERADMIN_NOTIFICATION_EMAIL,
        SUPERADMIN_SYNC_EMAIL,
    ] {
        if old_email == reserved || new_email == reserved {
            return Err(Error::BadRequest(format!(
                "{reserved} is a reserved email address"
            )));
        }
    }

    let mut tx = db.begin().await?;

    // FOR UPDATE serializes concurrent moves of *this* account. Two moves of different accounts
    // onto the same destination are stopped by the `password` primary key instead, which is why the
    // unique violation below is mapped back onto the same 400 as the conflict check.
    let username = sqlx::query_scalar!(
        "SELECT username FROM password WHERE email = $1 FOR UPDATE",
        &old_email
    )
    .fetch_optional(&mut *tx)
    .await?;
    let username = not_found_if_none(username, "user", &old_email)?;

    // Compared case-insensitively: login lowercases what it is given, so an account stored with
    // uppercase would be shadowed by a lowercase twin rather than collide with it. The moved
    // account is excluded so that normalizing its own address to lowercase stays allowed.
    let taken = sqlx::query_scalar!(
        "SELECT EXISTS(
            SELECT 1 FROM password WHERE lower(email) = $1 AND email <> $2
            UNION ALL SELECT 1 FROM usr WHERE lower(email) = $1 AND email <> $2)",
        &new_email,
        &old_email
    )
    .fetch_one(&mut *tx)
    .await?
    .unwrap_or(false);

    if taken {
        return Err(Error::BadRequest(format!(
            "{new_email} is already used by another account"
        )));
    }

    // An account named by its address carries that address into every principal column, and
    // `v2_job.permissioned_as` is narrower than all of them: the move would leave runnables that
    // look configured but cannot enqueue. Same limit the deploy path applies.
    let old_principal_probe = username_to_permissioned_as(&old_email);
    if username_to_permissioned_as(&new_email).chars().count() > PERMISSIONED_AS_MAX_LEN {
        let names_a_runnable = sqlx::query_scalar!(
            "SELECT EXISTS(
                SELECT 1 FROM script WHERE on_behalf_of = $1
                UNION ALL SELECT 1 FROM flow WHERE on_behalf_of = $1
                UNION ALL SELECT 1 FROM app WHERE policy->>'on_behalf_of' = $1
                UNION ALL SELECT 1 FROM schedule WHERE permissioned_as = $1
                UNION ALL SELECT 1 FROM http_trigger WHERE permissioned_as = $1
                UNION ALL SELECT 1 FROM websocket_trigger WHERE permissioned_as = $1
                UNION ALL SELECT 1 FROM postgres_trigger WHERE permissioned_as = $1
                UNION ALL SELECT 1 FROM mqtt_trigger WHERE permissioned_as = $1
                UNION ALL SELECT 1 FROM kafka_trigger WHERE permissioned_as = $1
                UNION ALL SELECT 1 FROM nats_trigger WHERE permissioned_as = $1
                UNION ALL SELECT 1 FROM sqs_trigger WHERE permissioned_as = $1
                UNION ALL SELECT 1 FROM gcp_trigger WHERE permissioned_as = $1
                UNION ALL SELECT 1 FROM email_trigger WHERE permissioned_as = $1
                UNION ALL SELECT 1 FROM amqp_trigger WHERE permissioned_as = $1
                UNION ALL SELECT 1 FROM azure_trigger WHERE permissioned_as = $1
                UNION ALL SELECT 1 FROM folder
                    WHERE default_permissioned_as @> jsonb_build_array(
                        jsonb_build_object('permissioned_as', $1::text)))",
            &old_principal_probe
        )
        .fetch_one(&mut *tx)
        .await?
        .unwrap_or(false);
        if names_a_runnable {
            return Err(Error::BadRequest(format!(
                "{new_email} is longer than the {PERMISSIONED_AS_MAX_LEN} characters a job can \
                 carry, and runnables or triggers run on behalf of this account by its address"
            )));
        }
    }

    if new_email.len() > SHORT_EMAIL_COLUMN_MAX_LEN
        && !windmill_common::workspaces::narrow_email_columns(&mut *tx)
            .await?
            .is_empty()
    {
        return Err(Error::BadRequest(format!(
            "{new_email} is longer than the {SHORT_EMAIL_COLUMN_MAX_LEN} characters the workspace \
             owner, Slack and usage columns can hold until they are widened"
        )));
    }
    // The queued jobs' `permissioned_as` is not rewritten to a principal too long for it (see
    // below), so none may carry the old one.
    if username_to_permissioned_as(&new_email).chars().count() > PERMISSIONED_AS_MAX_LEN {
        let queued = sqlx::query_scalar!(
            "SELECT EXISTS(SELECT 1 FROM v2_job WHERE permissioned_as = $1 AND id IN (SELECT id FROM v2_job_queue))",
            username_to_permissioned_as(&old_email)
        )
        .fetch_one(&mut *tx)
        .await?
        .unwrap_or(false);
        if queued {
            return Err(Error::BadRequest(format!(
                "{new_email} is longer than the {PERMISSIONED_AS_MAX_LEN} characters a job can \
                 carry, and a job queued on behalf of this account carries its address"
            )));
        }
    }

    // A pending_user row only reserves a username for an address that has no account yet, which
    // stops being true here. The moved account keeps its own username.
    sqlx::query!("DELETE FROM pending_user WHERE email = $1", &new_email)
        .execute(&mut *tx)
        .await?;

    // ---- account ----
    sqlx::query!(
        "UPDATE password SET email = $1 WHERE email = $2",
        &new_email,
        &old_email
    )
    .execute(&mut *tx)
    .await
    .map_err(|e| match &e {
        sqlx::Error::Database(db_err) if db_err.is_unique_violation() => {
            Error::BadRequest(format!("{new_email} is already used by another account"))
        }
        _ => e.into(),
    })?;
    windmill_common::user_drafts::rename_drafts_of_email(&mut *tx, &old_email, &new_email).await?;

    sqlx::query!(
        "UPDATE usr SET email = $1 WHERE email = $2",
        &new_email,
        &old_email
    )
    .execute(&mut *tx)
    .await?;

    sqlx::query!(
        "UPDATE workspace SET owner = $1 WHERE owner = $2",
        &new_email,
        &old_email
    )
    .execute(&mut *tx)
    .await?;

    // Slack commands run as this address when the command maps to no workspace user.
    sqlx::query!(
        "UPDATE workspace_settings SET slack_email = $1 WHERE slack_email = $2",
        &new_email,
        &old_email
    )
    .execute(&mut *tx)
    .await?;

    // Per-user monthly execution counters, keyed by the email.
    sqlx::query!(
        "DELETE FROM usage WHERE id = $1 AND NOT is_workspace",
        &new_email
    )
    .execute(&mut *tx)
    .await?;

    sqlx::query!(
        "UPDATE usage SET id = $1 WHERE id = $2 AND NOT is_workspace",
        &new_email,
        &old_email
    )
    .execute(&mut *tx)
    .await?;

    // ---- instance groups and invites ---- (both keyed on the email, so drop the rows that would
    // collide with what the new address was already granted before merging the old ones in)
    sqlx::query!(
        "DELETE FROM email_to_igroup o WHERE o.email = $1 AND EXISTS (SELECT 1 FROM email_to_igroup n WHERE n.email = $2 AND n.igroup = o.igroup)",
        &old_email,
        &new_email
    )
    .execute(&mut *tx)
    .await?;

    sqlx::query!(
        "UPDATE email_to_igroup SET email = $1 WHERE email = $2",
        &new_email,
        &old_email
    )
    .execute(&mut *tx)
    .await?;

    sqlx::query!(
        "DELETE FROM workspace_invite o WHERE o.email = $1 AND EXISTS (SELECT 1 FROM workspace_invite n WHERE n.email = $2 AND n.workspace_id = o.workspace_id)",
        &old_email,
        &new_email
    )
    .execute(&mut *tx)
    .await?;

    sqlx::query!(
        "UPDATE workspace_invite SET email = $1 WHERE email = $2",
        &new_email,
        &old_email
    )
    .execute(&mut *tx)
    .await?;

    sqlx::query!("DELETE FROM tutorial_progress WHERE email = $1", &new_email)
        .execute(&mut *tx)
        .await?;

    sqlx::query!(
        "UPDATE tutorial_progress SET email = $1 WHERE email = $2",
        &new_email,
        &old_email
    )
    .execute(&mut *tx)
    .await?;

    sqlx::query("DELETE FROM recent_run_hidden_item WHERE email = $1")
        .bind(&new_email)
        .execute(&mut *tx)
        .await?;

    sqlx::query("UPDATE recent_run_hidden_item SET email = $1 WHERE email = $2")
        .bind(&new_email)
        .bind(&old_email)
        .execute(&mut *tx)
        .await?;

    // ---- credentials ---- (a password reset link was mailed to the old address)
    sqlx::query!("DELETE FROM magic_link WHERE email = $1", &old_email)
        .execute(&mut *tx)
        .await?;

    sqlx::query!(
        "UPDATE token SET email = $1 WHERE email = $2",
        &new_email,
        &old_email
    )
    .execute(&mut *tx)
    .await?;

    // Tokens stay valid, but every API server caches the authed user behind the raw token, so ask
    // them all to drop those entries rather than serve the previous address until they expire.
    sqlx::query!(
        "INSERT INTO notify_event (channel, payload) SELECT 'notify_token_invalidation', token_prefix FROM token WHERE email = $1",
        &new_email
    )
    .execute(&mut *tx)
    .await?;

    // An external JWT still asserts the old address, so its cached mapping is stale.
    sqlx::query!(
        "DELETE FROM unique_ext_jwt_token WHERE email = $1",
        &old_email
    )
    .execute(&mut *tx)
    .await?;

    sqlx::query!(
        "UPDATE mcp_oauth_refresh_token SET user_email = $1 WHERE user_email = $2",
        &new_email,
        &old_email
    )
    .execute(&mut *tx)
    .await?;

    sqlx::query!(
        "UPDATE mcp_oauth_server_code SET user_email = $1 WHERE user_email = $2",
        &new_email,
        &old_email
    )
    .execute(&mut *tx)
    .await?;

    // ---- runnables run on behalf of the user ----
    sqlx::query!(
        "UPDATE schedule SET email = $1 WHERE email = $2",
        &new_email,
        &old_email
    )
    .execute(&mut *tx)
    .await?;

    sqlx::query!(
        "UPDATE capture_config SET email = $1 WHERE email = $2",
        &new_email,
        &old_email
    )
    .execute(&mut *tx)
    .await?;

    // Apps store an address next to their principal, and the synthetic
    // `group-{name}@windmill.dev` may be a real user's, so a group-owned app has to keep its
    // address when a colliding user moves: an app running in Anonymous or Publisher mode takes
    // its permissions from that pair rather than from the caller, and a half-rewritten pair
    // names two accounts. Drafts below carry the same pair and need the same guard.
    sqlx::query!(
        "UPDATE app SET policy = jsonb_set(policy, ARRAY['on_behalf_of_email'], to_jsonb($1::text)) WHERE policy->>'on_behalf_of_email' = $2 AND (policy->>'on_behalf_of' IS NULL OR policy->>'on_behalf_of' NOT LIKE 'g/%')",
        &new_email,
        &old_email
    )
    .execute(&mut *tx)
    .await?;

    // ---- permissioned_as naming the account by its address ----
    // `usr.username` is constrained to `[\w-]+`, so a workspace member is always named
    // `u/{username}` and their principals survive an address change untouched. The address form
    // belongs to an account acting without a `usr` row — a superadmin outside their workspaces,
    // named by `password.username` or, failing that, by the address itself. Those are the rows
    // that go stale here, and `username_to_permissioned_as` is what encodes both ends of the
    // move (an address containing a `/` is prefixed, since readers split on the first one).
    let old_principal = username_to_permissioned_as(&old_email);
    let new_principal = username_to_permissioned_as(&new_email);

    sqlx::query!(
        "UPDATE app SET policy = jsonb_set(policy, ARRAY['on_behalf_of'], to_jsonb($1::text)) WHERE policy->>'on_behalf_of' = $2",
        &new_principal,
        &old_principal
    )
    .execute(&mut *tx)
    .await?;

    sqlx::query(
        "UPDATE resource SET value = jsonb_set(value, '{on_behalf_of}', to_jsonb($1::text))
         WHERE resource_type = 'ai_agent' AND value->>'on_behalf_of' = $2",
    )
    .bind(&new_principal)
    .bind(&old_principal)
    .execute(&mut *tx)
    .await?;

    sqlx::query!(
        "UPDATE script SET on_behalf_of = $1 WHERE on_behalf_of = $2",
        &new_principal,
        &old_principal
    )
    .execute(&mut *tx)
    .await?;

    // The address these two keep beside the principal is what a worker predating
    // MIN_VERSION_SUPPORTS_ON_BEHALF_OF_PRINCIPAL reads, so it follows the account for as long
    // as one may be live. Group-owned rows are held back for the reason given above the app
    // sweep: their address is the group's, which a colliding user does not take with them.
    sqlx::query!(
        "UPDATE script SET on_behalf_of_email = $1 WHERE on_behalf_of_email = $2 AND (on_behalf_of IS NULL OR on_behalf_of NOT LIKE 'g/%')",
        &new_email,
        &old_email
    )
    .execute(&mut *tx)
    .await?;

    sqlx::query!(
        "UPDATE flow SET on_behalf_of = $1 WHERE on_behalf_of = $2",
        &new_principal,
        &old_principal
    )
    .execute(&mut *tx)
    .await?;

    sqlx::query!(
        "UPDATE flow SET on_behalf_of_email = $1 WHERE on_behalf_of_email = $2 AND (on_behalf_of IS NULL OR on_behalf_of NOT LIKE 'g/%')",
        &new_email,
        &old_email
    )
    .execute(&mut *tx)
    .await?;

    // Script/flow rows store only the principal, but drafts carry an address beside it and
    // `deployDraft` sends both — left stale it contradicts the principal, which resolves to the
    // new address, and the deploy is rejected. Group-owned drafts are held back for the reason
    // given above the app sweep.
    sqlx::query!(
        r#"UPDATE draft SET value = to_json(jsonb_set(to_jsonb(value), ARRAY['on_behalf_of_email'], to_jsonb($1::text))) WHERE typ IN ('script', 'flow') AND value->>'on_behalf_of_email' = $2 AND (value->>'on_behalf_of' IS NULL OR value->>'on_behalf_of' NOT LIKE 'g/%')"#,
        &new_email,
        &old_email
    )
    .execute(&mut *tx)
    .await?;

    sqlx::query!(
        r#"UPDATE draft SET value = to_json(jsonb_set(to_jsonb(value), ARRAY['on_behalf_of'], to_jsonb($1::text))) WHERE typ IN ('script', 'flow') AND value->>'on_behalf_of' = $2"#,
        &new_principal,
        &old_principal
    )
    .execute(&mut *tx)
    .await?;

    // An app draft carries a copy of the deployed policy, principal included.
    sqlx::query!(
        r#"UPDATE draft SET value = to_json(jsonb_set(to_jsonb(value), ARRAY['policy', 'on_behalf_of'], to_jsonb($1::text))) WHERE typ IN ('app', 'raw_app') AND value->'policy'->>'on_behalf_of' = $2"#,
        &new_principal,
        &old_principal
    )
    .execute(&mut *tx)
    .await?;

    // A raw-app draft persists the address the client read back too. The deploy sends it beside
    // the principal, where an address naming somebody else is rejected — and unlike a live read
    // it never refreshes on its own. Same group guard as the deployed policy above, plus the
    // `IS NULL` arm: without it the predicate is `NULL` for a draft with no principal, which is
    // neither true nor false, so those rows would be skipped.
    sqlx::query!(
        r#"UPDATE draft SET value = to_json(jsonb_set(to_jsonb(value), ARRAY['policy', 'on_behalf_of_email'], to_jsonb($1::text))) WHERE typ IN ('app', 'raw_app') AND value->'policy'->>'on_behalf_of_email' = $2 AND (value->'policy'->>'on_behalf_of' IS NULL OR value->'policy'->>'on_behalf_of' NOT LIKE 'g/%')"#,
        &new_email,
        &old_email
    )
    .execute(&mut *tx)
    .await?;

    // A folder's default rules are an ordered array, first match wins, so the rewrite has to
    // preserve their order. A rule left on the old address makes `ensure_permissioned_as_exists`
    // reject the creation of every runnable the rule matches.
    sqlx::query!(
        r#"UPDATE folder SET default_permissioned_as = (
            SELECT jsonb_agg(
                CASE WHEN rule->>'permissioned_as' = $2
                     THEN jsonb_set(rule, ARRAY['permissioned_as'], to_jsonb($1::text))
                     ELSE rule END
                ORDER BY ord)
            FROM jsonb_array_elements(default_permissioned_as) WITH ORDINALITY AS t(rule, ord))
        WHERE default_permissioned_as @> jsonb_build_array(jsonb_build_object('permissioned_as', $2::text))"#,
        &new_principal,
        &old_principal
    )
    .execute(&mut *tx)
    .await?;

    sqlx::query!(
        "UPDATE schedule SET permissioned_as = $1 WHERE permissioned_as = $2",
        &new_principal,
        &old_principal
    )
    .execute(&mut *tx)
    .await?;

    sqlx::query!(
        "UPDATE http_trigger SET permissioned_as = $1 WHERE permissioned_as = $2",
        &new_principal,
        &old_principal
    )
    .execute(&mut *tx)
    .await?;

    sqlx::query!(
        "UPDATE websocket_trigger SET permissioned_as = $1 WHERE permissioned_as = $2",
        &new_principal,
        &old_principal
    )
    .execute(&mut *tx)
    .await?;

    sqlx::query!(
        "UPDATE postgres_trigger SET permissioned_as = $1 WHERE permissioned_as = $2",
        &new_principal,
        &old_principal
    )
    .execute(&mut *tx)
    .await?;

    sqlx::query!(
        "UPDATE mqtt_trigger SET permissioned_as = $1 WHERE permissioned_as = $2",
        &new_principal,
        &old_principal
    )
    .execute(&mut *tx)
    .await?;

    sqlx::query!(
        "UPDATE kafka_trigger SET permissioned_as = $1 WHERE permissioned_as = $2",
        &new_principal,
        &old_principal
    )
    .execute(&mut *tx)
    .await?;

    sqlx::query!(
        "UPDATE nats_trigger SET permissioned_as = $1 WHERE permissioned_as = $2",
        &new_principal,
        &old_principal
    )
    .execute(&mut *tx)
    .await?;

    sqlx::query!(
        "UPDATE sqs_trigger SET permissioned_as = $1 WHERE permissioned_as = $2",
        &new_principal,
        &old_principal
    )
    .execute(&mut *tx)
    .await?;

    sqlx::query!(
        "UPDATE gcp_trigger SET permissioned_as = $1 WHERE permissioned_as = $2",
        &new_principal,
        &old_principal
    )
    .execute(&mut *tx)
    .await?;

    sqlx::query!(
        "UPDATE email_trigger SET permissioned_as = $1 WHERE permissioned_as = $2",
        &new_principal,
        &old_principal
    )
    .execute(&mut *tx)
    .await?;

    sqlx::query!(
        "UPDATE amqp_trigger SET permissioned_as = $1 WHERE permissioned_as = $2",
        &new_principal,
        &old_principal
    )
    .execute(&mut *tx)
    .await?;

    sqlx::query!(
        "UPDATE azure_trigger SET permissioned_as = $1 WHERE permissioned_as = $2",
        &new_principal,
        &old_principal
    )
    .execute(&mut *tx)
    .await?;

    // ---- jobs ---- Restricted to what is still queued: those rows drive the permissions of a run
    // that has not finished yet, whereas completed jobs are history and neither column is indexed
    // (rewriting every past row of a busy user would hold this transaction's locks for minutes).
    sqlx::query!(
        "UPDATE v2_job SET permissioned_as_email = $1 WHERE permissioned_as_email = $2 AND id IN (SELECT id FROM v2_job_queue)",
        &new_email,
        &old_email
    )
    .execute(&mut *tx)
    .await?;

    // Too long a principal fails this statement even with no row to update (Postgres checks the
    // width when planning), and no queued job carries the old one then: that was refused above.
    if new_principal.chars().count() <= PERMISSIONED_AS_MAX_LEN {
        sqlx::query!(
            "UPDATE v2_job SET permissioned_as = $1 WHERE permissioned_as = $2 AND id IN (SELECT id FROM v2_job_queue)",
            &new_principal,
            &old_principal
        )
        .execute(&mut *tx)
        .await?;
    }

    sqlx::query!(
        "UPDATE job_perms SET email = $1 WHERE email = $2 AND job_id IN (SELECT id FROM v2_job_queue)",
        &new_email,
        &old_email
    )
    .execute(&mut *tx)
    .await?;

    // ---- fork deployment requests ----
    sqlx::query!(
        "UPDATE workspace_fork_deployment_request SET requested_by_email = $1 WHERE requested_by_email = $2",
        &new_email,
        &old_email
    )
    .execute(&mut *tx)
    .await?;

    sqlx::query!(
        "UPDATE workspace_fork_deployment_request_assignee SET email = $1 WHERE email = $2",
        &new_email,
        &old_email
    )
    .execute(&mut *tx)
    .await?;

    sqlx::query!(
        "UPDATE workspace_fork_deployment_request_comment SET author_email = $1 WHERE author_email = $2",
        &new_email,
        &old_email
    )
    .execute(&mut *tx)
    .await?;

    audit_log(
        &mut *tx,
        &authed,
        "users.change_email",
        ActionKind::Update,
        "global",
        Some(&old_email),
        Some([("new_email", new_email.as_str())].into()),
    )
    .await?;

    // Read back inside the transaction so this process can evict its own keys immediately.
    // `notify_user_email_change` reaches every replica for the same change, but asynchronously,
    // and this one is the replica that just served the request.
    let memberships =
        sqlx::query_scalar!("SELECT workspace_id FROM usr WHERE email = $1", &new_email)
            .fetch_all(&mut *tx)
            .await?;

    tx.commit().await?;

    if let Some(username) = username.as_deref() {
        for w_id in &memberships {
            windmill_common::users::invalidate_email_cache(w_id, username);
        }
    }

    Ok(format!(
        "changed email of user {old_email} to {new_email}{}",
        username
            .map(|u| format!(", keeping the instance username {u}"))
            .unwrap_or_default()
    ))
}

lazy_static::lazy_static! {
    pub static ref NEW_USER_WEBHOOK: Option<String> = std::env::var("NEW_USER_WEBHOOK").ok();

}

/// Internal helper for updating workspace user permissions - used by both API and system operations
///
/// `role` names one of the workspace's roles; without it, the legacy `operator` flag selects the
/// `operator` or `developer` role. Admin is a flag on top of the role, so it is set independently.
pub async fn update_workspace_user_internal(
    w_id: &str,
    username_to_update: &str,
    is_admin: Option<bool>,
    operator: Option<bool>,
    role: Option<String>,
    disabled: Option<bool>,
    tx: &mut Transaction<'_, Postgres>,
    authed: Option<&ApiAuthed>, // None for system operations
) -> Result<()> {
    if role.is_none() && is_admin == Some(true) && operator == Some(true) {
        return Err(Error::BadRequest(
            "A user cannot be both admin and operator".to_string(),
        ));
    }
    // The legacy selector made admin and operator one choice: granting operator demoted.
    let is_admin = match (&role, is_admin, operator) {
        (None, None, Some(true)) => Some(false),
        _ => is_admin,
    };
    if let Some(a) = is_admin {
        sqlx::query_scalar!(
            "UPDATE usr SET is_admin = $1 WHERE username = $2 AND workspace_id = $3",
            a,
            username_to_update,
            w_id
        )
        .execute(&mut **tx)
        .await?;
    }
    // A legacy payload granting admin also cleared `operator`; keep that, as the default role.
    let role = match (role, is_admin, operator) {
        (Some(role), _, _) => Some(role),
        (None, _, Some(true)) => Some(windmill_common::roles::OPERATOR_ROLE.to_string()),
        (None, Some(true), _) | (None, _, Some(false)) => {
            let roles = windmill_common::roles::workspace_roles_on(&mut **tx, w_id).await?;
            Some(windmill_common::roles::default_role_name(
                roles.iter().map(|r| r.name.as_str()),
            ))
        }
        _ => None,
    };
    if let Some(role) = role {
        set_workspace_role(tx, w_id, username_to_update, &role).await?;
    }
    if let Some(a) = disabled {
        sqlx::query_scalar!(
            "UPDATE usr SET disabled = $1 WHERE username = $2 AND workspace_id = $3",
            a,
            username_to_update,
            w_id
        )
        .execute(&mut **tx)
        .await?;
    }

    // Only audit if we have an authenticated user (API calls)
    if let Some(auth) = authed {
        audit_log(
            &mut **tx,
            auth,
            "users.update",
            ActionKind::Update,
            w_id,
            Some(username_to_update),
            None,
        )
        .await?;
    }

    Ok(())
}

/// Gives a member role `role`, which must be one of the workspace's roles. `usr.operator` is
/// kept as "this role cannot write code", the reading clients that predate roles give it.
///
/// AUTHORIZATION: changes what the member may do and checks nothing. Callers MUST have verified
/// that the caller is an admin of `w_id`, or run as trusted server-side code (instance group sync,
/// invite acceptance).
pub async fn set_workspace_role(
    tx: &mut Transaction<'_, Postgres>,
    w_id: &str,
    username: &str,
    role: &str,
) -> Result<()> {
    let caps = windmill_common::roles::workspace_roles_on(&mut **tx, w_id)
        .await?
        .iter()
        .find(|r| r.name == role)
        .map(|r| r.capabilities)
        .ok_or_else(|| {
            Error::BadRequest(format!("role `{role}` is not defined in workspace {w_id}"))
        })?;
    sqlx::query!(
        "UPDATE usr SET workspace_role = $1, operator = $2 WHERE username = $3 AND workspace_id = $4",
        role,
        !caps.code,
        username,
        w_id
    )
    .execute(&mut **tx)
    .await?;
    windmill_common::roles::invalidate_member_role_cache(w_id, username);
    Ok(())
}

/// Internal helper for deleting workspace users - used by both API and system operations
pub async fn delete_workspace_user_internal(
    w_id: &str,
    username_to_delete: &str,
    email_to_delete: &str,
    tx: &mut Transaction<'_, Postgres>,
    authed: Option<&ApiAuthed>, // None for system operations
) -> Result<()> {
    revoke_mcp_oauth_grants(&mut **tx, email_to_delete, Some(w_id)).await?;
    // Same reasoning as the `extra_perms` sweep below: a freed username must not stay named
    // anywhere that grants access, tenant lists included.
    windmill_common::workspaces::remove_datatable_tenant_in_workspace(
        tx,
        w_id,
        &format!("u/{username_to_delete}"),
    )
    .await?;

    // ---- Clean up extra_perms referencing this user ----
    let extra_perms_tables = [
        "script",
        "flow",
        "app",
        "resource",
        "eval_dataset",
        "variable",
        "schedule",
        "group_",
        "folder",
        "raw_app",
        "http_trigger",
        "websocket_trigger",
        "kafka_trigger",
        "postgres_trigger",
        "mqtt_trigger",
        "amqp_trigger",
        "nats_trigger",
        "sqs_trigger",
        "gcp_trigger",
        "azure_trigger",
        "email_trigger",
    ];
    // SAFETY: `table` comes from a hardcoded allowlist `extra_perms_tables`, not user input.
    for table in &extra_perms_tables {
        sqlx::query(&format!(
            "UPDATE {table} SET extra_perms = extra_perms - ('u/' || $1) \
             WHERE extra_perms ? ('u/' || $1) AND workspace_id = $2"
        ))
        .bind(username_to_delete)
        .bind(w_id)
        .execute(&mut **tx)
        .await?;
    }

    // ---- Clean up folder owners ----
    sqlx::query!(
        "UPDATE folder SET owners = array_remove(owners, 'u/' || $1) WHERE ('u/' || $1) = ANY(owners) AND workspace_id = $2",
        username_to_delete, w_id
    ).execute(&mut **tx).await?;

    // ---- Delete personal data ----
    sqlx::query!(
        "DELETE FROM draft WHERE starts_with(path, 'u/' || $1 || '/') AND workspace_id = $2",
        username_to_delete,
        w_id
    )
    .execute(&mut **tx)
    .await?;

    sqlx::query!(
        "DELETE FROM favorite WHERE usr = $1 AND workspace_id = $2",
        username_to_delete,
        w_id
    )
    .execute(&mut **tx)
    .await?;

    sqlx::query("DELETE FROM recent_run_hidden_item WHERE email = $1 AND workspace_id = $2")
        .bind(email_to_delete)
        .bind(w_id)
        .execute(&mut **tx)
        .await?;

    sqlx::query!(
        "DELETE FROM input WHERE created_by = $1 AND workspace_id = $2",
        username_to_delete,
        w_id
    )
    .execute(&mut **tx)
    .await?;

    sqlx::query!(
        "DELETE FROM capture WHERE created_by = $1 AND workspace_id = $2",
        username_to_delete,
        w_id
    )
    .execute(&mut **tx)
    .await?;

    // ---- Delete user records ----
    sqlx::query_scalar!(
        "DELETE FROM usr WHERE email = $1 AND workspace_id = $2",
        email_to_delete,
        w_id
    )
    .execute(&mut **tx)
    .await?;

    sqlx::query!(
        "DELETE FROM remote_deploy_token WHERE email = $1 AND workspace_id = $2",
        email_to_delete,
        w_id
    )
    .execute(&mut **tx)
    .await?;

    sqlx::query!(
        "DELETE FROM usr_to_group WHERE usr = $1 AND workspace_id = $2",
        username_to_delete,
        w_id
    )
    .execute(&mut **tx)
    .await?;

    sqlx::query!(
        "DELETE FROM token WHERE email = $1 AND workspace_id = $2",
        email_to_delete,
        w_id
    )
    .execute(&mut **tx)
    .await?;

    // Only audit if we have an authenticated user (API calls)
    if let Some(auth) = authed {
        audit_log(
            &mut **tx,
            auth,
            "users.delete",
            ActionKind::Delete,
            w_id,
            Some(username_to_delete),
            None,
        )
        .await?;
    }

    Ok(())
}

/// Non-admin path for `delete_workspace_user`: the creator of a fork may remove developers from
/// the fork they created, so that adding the wrong collaborator is theirs to undo rather than an
/// admin's. Never on a root workspace, and never against any other role of the fork — the counterpart
/// of the add grant, whose bounds are spelled out on `add_user` in `windmill-api-workspaces`.
///
/// `target_is_admin` must come from a row locked by the caller's deletion transaction: the grant
/// turns on the target not being an admin, so a promotion committing between the check and the
/// delete would remove an admin after all. `None` (no such member) is left to the caller's 404,
/// which is raised only after this returns so that a non-creator cannot probe who exists.
async fn authorize_fork_owner_delete_user(
    tx: &mut Transaction<'_, Postgres>,
    w_id: &str,
    authed: &ApiAuthed,
    username_to_delete: &str,
    target_is_admin: Option<bool>,
) -> Result<()> {
    if windmill_common::workspaces::fork_owned_by(&mut **tx, w_id, &authed.email)
        .await?
        .is_none()
    {
        return Err(Error::RequireAdmin(authed.username.clone()));
    }

    if target_is_admin == Some(true) {
        return Err(Error::PermissionDenied(format!(
            "as the creator of fork {w_id} you cannot remove {username_to_delete}, who is an admin \
             of it"
        )));
    }

    // Only the developers the add grant could seat: removing a member an admin of the fork
    // restricted would let the creator re-add them as a developer.
    let target_role = sqlx::query_as::<_, (Option<String>, bool)>(
        "SELECT workspace_role, operator FROM usr WHERE workspace_id = $1 AND username = $2",
    )
    .bind(w_id)
    .bind(username_to_delete)
    .fetch_optional(&mut **tx)
    .await?
    .map(|(role, operator)| windmill_common::roles::resolve_role_name(role, operator));
    if target_role
        .as_deref()
        .is_some_and(|r| r != windmill_common::roles::DEVELOPER_ROLE)
    {
        return Err(Error::PermissionDenied(format!(
            "as the creator of fork {w_id} you can only remove developers; ask an admin of {w_id} \
             to remove {username_to_delete}"
        )));
    }

    Ok(())
}

async fn delete_workspace_user(
    authed: ApiAuthed,
    Extension(db): Extension<DB>,
    Path((w_id, username_to_delete)): Path<(String, String)>,
) -> Result<String> {
    let mut tx = db.begin().await?;

    // The account row before the membership row, the order `delete_user` takes them in, since
    // the revoke in `delete_workspace_user_internal` locks it (`lock_mcp_oauth_grants`).
    if let Some(email) = sqlx::query_scalar!(
        "SELECT email FROM usr WHERE username = $1 AND workspace_id = $2",
        username_to_delete,
        &w_id,
    )
    .fetch_optional(&mut *tx)
    .await?
    {
        lock_mcp_oauth_grants(&mut *tx, &email, true).await?;
    }

    // Locked so that the authorization below and the delete it guards see the same row.
    let target = sqlx::query!(
        "SELECT email, is_admin FROM usr where username = $1 AND workspace_id = $2 FOR UPDATE",
        username_to_delete,
        &w_id,
    )
    .fetch_optional(&mut *tx)
    .await?;

    if !authed.is_admin {
        authorize_fork_owner_delete_user(
            &mut tx,
            &w_id,
            &authed,
            &username_to_delete,
            target.as_ref().map(|t| t.is_admin),
        )
        .await?;
    }

    let email_to_delete = not_found_if_none(target, "User", &username_to_delete)?.email;

    delete_workspace_user_internal(
        &w_id,
        &username_to_delete,
        &email_to_delete,
        &mut tx,
        Some(&authed),
    )
    .await?;
    tx.commit().await?;

    handle_deployment_metadata(
        &authed.email,
        &authed.username,
        &db,
        &w_id,
        windmill_git_sync::DeployedObject::User { email: email_to_delete.clone() },
        Some(format!(
            "Removed user '{}' from workspace",
            &email_to_delete
        )),
        true,
        None,
    )
    .await?;

    Ok(format!("username {} deleted", username_to_delete))
}

async fn set_login_type(
    Extension(db): Extension<DB>,
    Path(email): Path<String>,
    authed: ApiAuthed,
    OptJobAuthed { job_id, .. }: OptJobAuthed,
    Json(et): Json<EditLoginType>,
) -> Result<String> {
    require_super_admin(&db, &authed).await?;
    forbid_superadmin_job_token(&db, &authed.email, job_id).await?;
    let mut tx = db.begin().await?;

    sqlx::query!(
        "UPDATE password SET login_type = $1 WHERE email = $2",
        et.login_type,
        email
    )
    .execute(&mut *tx)
    .await?;

    if et.login_type == "password" {
        windmill_common::workspaces::check_password_login_allowed(&mut *tx, &email).await?;
    }

    audit_log(
        &mut *tx,
        &authed,
        "users.set_login_type",
        ActionKind::Update,
        "global",
        Some(&email),
        None,
    )
    .await?;

    tx.commit().await?;
    Ok(format!(
        "login type of {} updated to {}",
        email, et.login_type
    ))
}

struct PasswordAccount {
    email: String,
    super_admin: bool,
    totp_enabled: bool,
}

fn login_audit_author(email: &str) -> AuditAuthor {
    AuditAuthor {
        email: email.to_string(),
        username: email.to_string(),
        username_override: None,
        token_prefix: None,
    }
}

/// The account a password login names, once its password matched, with the transaction the
/// login continues in. A mismatch and an unknown email fail alike, and count against the login
/// rate limit, which is checked before any connection is taken.
async fn verify_password_login<'c>(
    db: &DB,
    client_ip: Option<std::net::IpAddr>,
    argon2: &Argon2<'_>,
    email: &str,
    password: &str,
) -> Result<(Transaction<'c, Postgres>, PasswordAccount)> {
    if windmill_common::global_settings::DISABLE_PASSWORD_LOGIN
        .load(std::sync::atomic::Ordering::Relaxed)
    {
        return Err(Error::BadRequest(
            "Password login is disabled on this instance".to_string(),
        ));
    }

    windmill_common::login_rate_limit::check_and_increment_login_attempt(client_ip, email)?;

    let mut tx = db.begin().await?;
    let row: Option<(String, String, bool, bool)> = sqlx::query_as(
        "SELECT email, password_hash, super_admin, totp_secret IS NOT NULL FROM password \
         WHERE email = $1 AND login_type = 'password' AND disabled = false",
    )
    .bind(email)
    .fetch_optional(&mut *tx)
    .await?;

    // An unknown email is checked against a hash of its own, so it takes as long to refuse as a
    // wrong password and does not tell which addresses have an account.
    let matched = match &row {
        Some((_, hash, _, _)) => argon2
            .verify_password(password.as_bytes(), hash.as_str())
            .is_ok(),
        None => {
            let _ = argon2.verify_password(password.as_bytes(), unknown_account_hash(argon2));
            false
        }
    };
    match row {
        Some((email, _, super_admin, totp_enabled)) if matched => {
            Ok((tx, PasswordAccount { email, super_admin, totp_enabled }))
        }
        _ => {
            audit_log(
                &mut *tx,
                &login_audit_author(email),
                "users.login_failure",
                ActionKind::Create,
                "global",
                None,
                None,
            )
            .await?;
            tx.commit().await?;
            windmill_common::login_rate_limit::record_login_failure(email);
            Err(Error::BadRequest("Invalid login".to_string()))
        }
    }
}

/// A hash no password matches, minted with the parameters new passwords are hashed with.
fn unknown_account_hash(argon2: &Argon2<'_>) -> &'static str {
    static HASH: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    HASH.get_or_init(|| {
        argon2
            .hash_password(rd_string(32).as_bytes())
            .map(|h| h.to_string())
            .unwrap_or_default()
    })
}

/// Audits a wrong two-factor code and commits: the transaction holds the wrong-code count, and
/// a guessed code must leave a trace.
async fn reject_totp_code(mut tx: Transaction<'_, Postgres>, email: &str) -> Error {
    let committed = async {
        audit_log(
            &mut *tx,
            &login_audit_author(email),
            "users.login_failure",
            ActionKind::Create,
            "global",
            None,
            Some([("reason", "invalid_totp_code")].into()),
        )
        .await?;
        tx.commit().await?;
        Ok::<_, Error>(())
    }
    .await;
    if let Err(e) = committed {
        return e;
    }
    windmill_common::login_rate_limit::record_login_failure(email);
    Error::BadRequest(crate::totp::TOTP_INVALID.to_string())
}

async fn start_password_session(
    mut tx: Transaction<'_, Postgres>,
    account: &PasswordAccount,
    cookies: Cookies,
) -> Result<String> {
    let token = create_session_token(
        &account.email,
        account.super_admin,
        None,
        false,
        &mut tx,
        cookies,
    )
    .await?;
    let audit_author = AuditAuthor {
        token_prefix: Some(safe_token_prefix(&token)),
        ..login_audit_author(&account.email)
    };
    audit_log(
        &mut *tx,
        &audit_author,
        "users.login",
        ActionKind::Create,
        "global",
        Some(&truncate_token(&token)),
        None,
    )
    .await?;
    tx.commit().await?;
    Ok(token)
}

#[allow(unreachable_code, unused_variables)]
async fn login(
    ClientIp(client_ip): ClientIp,
    cookies: Cookies,
    Extension(db): Extension<DB>,
    Extension(argon2): Extension<Arc<Argon2<'_>>>,
    Json(Login { email, password, totp_code }): Json<Login>,
) -> Result<String> {
    // In `--no-auth` mode there is no real login; the frontend never needs a
    // session cookie because every request already resolves as the admin
    // superadmin (see resolve_opt_job_authed).
    if windmill_api_auth::is_no_auth() {
        return Ok("no_auth".to_string());
    }

    let email = email.to_lowercase();
    let (mut tx, account) =
        verify_password_login(&db, client_ip, &argon2, &email, &password).await?;

    // Asked only once the password matched, so whether an account has a second factor is not
    // disclosed to someone who does not know its password.
    if account.totp_enabled {
        let Some(code) = totp_code.filter(|c| !c.trim().is_empty()) else {
            return Err(Error::BadRequest(crate::totp::TOTP_REQUIRED.to_string()));
        };
        if !crate::totp::check_login_code(&mut tx, &db, &account.email, &code).await? {
            return Err(reject_totp_code(tx, &account.email).await);
        }
    } else if crate::totp::required() {
        return Err(Error::BadRequest(
            crate::totp::TOTP_SETUP_REQUIRED.to_string(),
        ));
    }
    start_password_session(tx, &account, cookies).await
}

/// The account a login-time enrollment is for: one without a second factor, on an instance
/// that requires it. Anyone else enrolls from their settings, inside a session.
async fn verify_login_enrollment<'c>(
    db: &DB,
    client_ip: Option<std::net::IpAddr>,
    argon2: &Argon2<'_>,
    email: &str,
    password: &str,
) -> Result<(Transaction<'c, Postgres>, PasswordAccount)> {
    let (tx, account) = verify_password_login(db, client_ip, argon2, email, password).await?;
    if account.totp_enabled || !crate::totp::required() {
        return Err(Error::BadRequest(
            "Two-factor setup at login is only for accounts that must enroll".to_string(),
        ));
    }
    Ok((tx, account))
}

#[derive(Deserialize)]
struct LoginTotpSetup {
    email: String,
    password: String,
}

async fn login_totp_setup(
    ClientIp(client_ip): ClientIp,
    Extension(db): Extension<DB>,
    Extension(argon2): Extension<Arc<Argon2<'_>>>,
    Json(LoginTotpSetup { email, password }): Json<LoginTotpSetup>,
) -> JsonResult<crate::totp::TotpSetup> {
    let email = email.to_lowercase();
    let (tx, account) = verify_login_enrollment(&db, client_ip, &argon2, &email, &password).await?;
    drop(tx);
    Ok(Json(crate::totp::begin_setup(&db, &account.email).await?))
}

#[derive(Deserialize)]
struct LoginTotpEnable {
    email: String,
    password: String,
    code: String,
}

#[derive(Serialize)]
struct LoginRecoveryCodes {
    recovery_codes: Vec<String>,
}

/// Turns the second factor on and starts the session in one step, so the account is never
/// left logged in without it.
async fn login_totp_enable(
    ClientIp(client_ip): ClientIp,
    cookies: Cookies,
    Extension(db): Extension<DB>,
    Extension(argon2): Extension<Arc<Argon2<'_>>>,
    Json(LoginTotpEnable { email, password, code }): Json<LoginTotpEnable>,
) -> JsonResult<LoginRecoveryCodes> {
    let email = email.to_lowercase();
    let (mut tx, account) =
        verify_login_enrollment(&db, client_ip, &argon2, &email, &password).await?;
    let author = login_audit_author(&account.email);
    let Some(recovery_codes) =
        crate::totp::finish_setup(&mut tx, &db, &account.email, &code, &author).await?
    else {
        return Err(reject_totp_code(tx, &account.email).await);
    };
    start_password_session(tx, &account, cookies).await?;
    crate::totp::notify(&account.email, crate::totp::TotpChange::Enabled);
    Ok(Json(LoginRecoveryCodes { recovery_codes }))
}

#[derive(Deserialize)]
struct RefreshTokenQuery {
    if_expiring_in_less_than_s: Option<i32>,
}
async fn refresh_token(
    Extension(db): Extension<DB>,
    Query(query): Query<RefreshTokenQuery>,
    Tokened { token }: Tokened,
    authed: ApiAuthed,
    cookies: Cookies,
) -> Result<String> {
    // In `--no-auth` mode there is no session to renew (see `login`).
    if windmill_api_auth::is_no_auth() {
        return Ok("no_auth".to_string());
    }

    // The session token minted below is database-backed and carries no job provenance,
    // so a job token that exchanged itself for one would shed the `job_id` every
    // `$WM_TOKEN` cap keys off (GHSA-hfh4-cx4h-3fcr). Only a browser session refreshes.
    if authed.job_id.is_some() {
        return Err(Error::NotAuthorized(
            "This endpoint cannot be called with a job token ($WM_TOKEN). If a script \
             genuinely needs a token of its own, create a dedicated token from the User \
             settings drawer (the 'Tokens' section), store it as a secret, and use that \
             token explicitly instead of $WM_TOKEN."
                .to_string(),
        ));
    }
    // A session carries no IP restriction, so exchanging for one would lift it.
    if authed.allowed_ips.is_some() {
        return Err(Error::NotAuthorized(
            "A token restricted to IP addresses cannot be exchanged for a session".to_string(),
        ));
    }
    // A session carries every right of the account, so a token withholding some may not be
    // exchanged for one while the account holds them.
    if authed.admin_withheld || authed.super_admin_withheld {
        let lifts_withheld = sqlx::query_scalar!(
            "SELECT ($2 AND EXISTS(SELECT 1 FROM usr WHERE email = $1 AND is_admin))
                OR ($3 AND COALESCE((SELECT super_admin FROM password WHERE email = $1), false))",
            &authed.email,
            authed.admin_withheld,
            authed.super_admin_withheld,
        )
        .fetch_one(&db)
        .await?
        .unwrap_or(true);
        if lifts_withheld {
            return Err(Error::NotAuthorized(
                "A token without its owner's admin or superadmin rights cannot be exchanged for \
                 a session"
                    .to_string(),
            ));
        }
    }
    // Only a session renews into a session: any other token keeps the expiry it was given.
    if !authed.is_session_token {
        return Err(Error::BadRequest(
            "This token is not a session and cannot be refreshed: create a token with the \
             expiry you need instead"
                .to_string(),
        ));
    }
    let t_hash = windmill_common::auth::hash_token(&token);
    // Only a live, non-impersonation row may be exchanged for a session: an impersonation must
    // end at its 24h expiry, not become a renewable service-account session billed as active.
    // Read the row rather than trust `authed`, which the auth cache keeps serving for up to
    // 120s after the row expired or was swept. `jwt_` tokens have no row.
    if !token.starts_with("jwt_") {
        let refreshable = sqlx::query_scalar!(
            "SELECT NOT starts_with(COALESCE(label, ''), 'impersonation:') FROM token
             WHERE token_hash = $1 AND (expiration IS NULL OR expiration > now())",
            &t_hash
        )
        .fetch_optional(&db)
        .await?
        .flatten()
        .unwrap_or(false);
        if !refreshable {
            return Ok("this session cannot be refreshed".to_string());
        }
    }
    if let Some(thresh_s) = query.if_expiring_in_less_than_s {
        let not_expired = sqlx::query_scalar!("SELECT true FROM token WHERE token_hash = $1 and expiration IS NOT NULL and expiration > now() + $2::int * '1 sec'::interval", &t_hash, thresh_s)
            .fetch_optional(&db)
            .await?
            .flatten()
            .unwrap_or(false);
        if not_expired {
            return Ok("token expiry is far enough".to_string());
        }
    }

    let mut tx = db.begin().await?;

    let account = sqlx::query!(
        "SELECT super_admin, login_type = 'password' AND totp_secret IS NULL AS \"lacks_totp!\"
         FROM password WHERE email = $1 AND disabled = false",
        &authed.email
    )
    .fetch_optional(&mut *tx)
    .await?;
    // A session from before the instance required a second factor is not renewed, so it ends
    // within one session lifetime and the next login goes through the setup.
    if crate::totp::required() && account.as_ref().is_some_and(|a| a.lacks_totp) {
        return Err(Error::BadRequest(
            crate::totp::TOTP_SETUP_REQUIRED.to_string(),
        ));
    }
    let super_admin = account.is_some_and(|a| a.super_admin);

    // Renewal, not a new login: keeps the browser's SSO logout cookie.
    let new_token = new_session_token(
        &authed.email,
        super_admin,
        authed.scopes.as_deref(),
        authed.read_only,
        &mut tx,
        cookies,
    )
    .await?;

    audit_log(
        &mut *tx,
        &AuditAuthor {
            email: authed.email.to_string(),
            username: authed.email.to_string(),
            username_override: None,
            token_prefix: authed.token_prefix,
        },
        "users.token.refresh",
        ActionKind::Create,
        &"global",
        Some(&truncate_token(&new_token)),
        None,
    )
    .await?;

    tx.commit().await?;
    Ok("token refreshed".to_string())
}

lazy_static::lazy_static! {
    static ref MAX_SESSION_VALIDITY_SECONDS: i64 = std::env::var("MAX_SESSION_VALIDITY_SECONDS").ok().unwrap_or_else(|| String::new()).parse::<i64>().unwrap_or(3 * 24 * 60 * 60);
    static ref INVALIDATE_OLD_SESSIONS: bool = std::env::var("INVALIDATE_OLD_SESSIONS").ok().unwrap_or_else(|| String::new()).parse::<bool>().unwrap_or(false);
}

/// A new login: the browser's earlier SSO login no longer describes how it is signed in.
pub async fn create_session_token<'c>(
    email: &str,
    super_admin: bool,
    scopes: Option<&[String]>,
    read_only: bool,
    tx: &mut sqlx::Transaction<'c, sqlx::Postgres>,
    cookies: Cookies,
) -> Result<String> {
    forget_sso_login(&cookies);
    new_session_token(email, super_admin, scopes, read_only, tx, cookies).await
}

fn forget_sso_login(cookies: &Cookies) {
    #[cfg(feature = "oauth2")]
    windmill_oauth::clear_sso_logout_cookie(cookies);
    #[cfg(not(feature = "oauth2"))]
    let _ = cookies;
}

async fn new_session_token<'c>(
    email: &str,
    super_admin: bool,
    scopes: Option<&[String]>,
    read_only: bool,
    tx: &mut sqlx::Transaction<'c, sqlx::Postgres>,
    cookies: Cookies,
) -> Result<String> {
    use windmill_common::min_version::MIN_VERSION_SUPPORTS_TOKEN_HASH;

    let token = rd_string(32);
    let t_hash = windmill_common::auth::hash_token(&token);
    let t_prefix = token.get(..TOKEN_PREFIX_LEN).unwrap_or(&token);
    let plaintext: Option<&str> = if MIN_VERSION_SUPPORTS_TOKEN_HASH.met().await {
        None
    } else {
        Some(&token)
    };

    if *INVALIDATE_OLD_SESSIONS {
        sqlx::query!(
            "DELETE FROM token WHERE email = $1 AND label = 'session'",
            email
        )
        .execute(&mut **tx)
        .await?;

        audit_log(
            &mut **tx,
            &AuditAuthor {
                email: email.to_string(),
                username: email.to_string(),
                username_override: None,
                token_prefix: Some(t_prefix.to_string()),
            },
            "users.token.invalidate_old_sessions",
            ActionKind::Delete,
            &"global",
            None,
            None,
        )
        .instrument(tracing::info_span!("token", email))
        .await?;
    }

    sqlx::query!(
        "INSERT INTO token
            (token_hash, token_prefix, token, email, label, expiration, super_admin, scopes, read_only, admin)
            VALUES ($1, $2, $3, $4, $5, now() + ($6 || ' seconds')::interval, $7, $8, $9, true)",
        t_hash,
        t_prefix,
        plaintext as Option<&str>,
        email,
        "session",
        &MAX_SESSION_VALIDITY_SECONDS.to_string(),
        super_admin,
        scopes,
        read_only,
    )
    .execute(&mut **tx)
    .await?;

    set_session_cookie(&cookies, &token, *MAX_SESSION_VALIDITY_SECONDS);
    Ok(token)
}

fn set_session_cookie(cookies: &Cookies, token: &str, validity_seconds: i64) {
    let mut cookie = Cookie::new(COOKIE_NAME, token.to_string());
    cookie.set_secure(IS_SECURE.load(std::sync::atomic::Ordering::Relaxed));
    cookie.set_same_site(Some(tower_cookies::cookie::SameSite::Lax));
    cookie.set_http_only(true);
    cookie.set_path(COOKIE_PATH);
    if COOKIE_DOMAIN.is_some() {
        cookie.set_domain(COOKIE_DOMAIN.clone().unwrap());
    }

    let mut expire: OffsetDateTime = time::OffsetDateTime::now_utc();
    expire += time::Duration::seconds(validity_seconds);
    cookie.set_expires(expire);
    cookies.add(cookie);
}

lazy_static::lazy_static! {
    /// A guest session is the only credential held by someone with no account, so
    /// there is nothing to disable when the workspace revokes guest access or the
    /// identity provider removes them — the expiry is the revocation. Much shorter
    /// than a member session for that reason.
    static ref GUEST_SESSION_VALIDITY_SECONDS: i64 = std::env::var("GUEST_SESSION_VALIDITY_SECONDS")
        .ok()
        .and_then(|x| x.parse::<i64>().ok())
        .unwrap_or(8 * 60 * 60);
}

/// Mint a browser session for someone the identity provider authenticated who is a
/// member of no workspace, so they can open one guest-mode app. Writes no `password`
/// and no `usr` row: that absence is what keeps a guest off every seat counter, so
/// nothing here may be "helpfully" upgraded into provisioning.
///
/// Pinned to `w_id` (`AuthCache` matches on `token.workspace_id`): without the pin an
/// `apps:run:<path>` scope would unlock a same-path app elsewhere. So a guest cannot
/// authenticate on any workspace-less route (`/api/users/*`, `/api/settings/*`); a
/// page that needs one for a guest must become workspace-scoped, not loosen the pin.
///
/// Refuses unless every gate says yes (`guest_app_admits`, then the allowance in
/// `guest_admission`), so no caller can mint where a guest is not wanted, whatever it
/// believed when it decided to call. All that is left to the caller is the
/// authentication of `email`.
pub async fn create_guest_session_token<'c>(
    email: &str,
    w_id: &str,
    app_path: &str,
    tx: &mut sqlx::Transaction<'c, sqlx::Postgres>,
    cookies: Cookies,
) -> Result<String> {
    use windmill_common::min_version::MIN_VERSION_SUPPORTS_TOKEN_HASH;

    let token = rd_string(32);
    let t_hash = windmill_common::auth::hash_token(&token);
    let t_prefix = token.get(..TOKEN_PREFIX_LEN).unwrap_or(&token);
    let plaintext: Option<&str> = if MIN_VERSION_SUPPORTS_TOKEN_HASH.met().await {
        None
    } else {
        Some(&token)
    };
    let scopes = windmill_api_auth::scopes::guest_session_scopes(app_path)?;

    // No account at all (see `has_any_account`): an account holder is refused a guest
    // session, never handed a second, cheaper identity. The same helper the JWT arm uses.
    if windmill_common::users::has_any_account(&mut **tx, email).await? {
        return Err(Error::NotAuthorized(
            "an existing account cannot hold a guest session".to_string(),
        ));
    }
    if !windmill_common::workspaces::guest_app_admits(&mut **tx, w_id, app_path).await? {
        return Err(Error::NotAuthorized(format!(
            "app {app_path} is not open to guests"
        )));
    }
    windmill_common::workspaces::guest_admission(&mut **tx, email).await?;

    sqlx::query!(
        "INSERT INTO token
            (token_hash, token_prefix, token, email, label, expiration, super_admin, scopes, workspace_id, admin)
            VALUES ($1, $2, $3, $4, $5, now() + ($6 || ' seconds')::interval, false, $7, $8, false)",
        t_hash,
        t_prefix,
        plaintext as Option<&str>,
        email,
        windmill_common::auth::GUEST_SESSION_LABEL,
        &GUEST_SESSION_VALIDITY_SECONDS.to_string(),
        &scopes,
        w_id,
    )
    .execute(&mut **tx)
    .await?;

    // The only durable record that a guest was here, and the set the allowance is
    // counted on; not the audit log, see the migration. Idempotent per email,
    // workspace and day.
    sqlx::query!(
        "INSERT INTO guest_activity (email, workspace_id, day)
         VALUES ($1, $2, CURRENT_DATE)
         ON CONFLICT (email, workspace_id, day)
         DO UPDATE SET last_seen_at = now()",
        email,
        w_id,
    )
    .execute(&mut **tx)
    .await?;

    audit_log(
        &mut **tx,
        &AuditAuthor {
            email: email.to_string(),
            username: email.to_string(),
            username_override: None,
            token_prefix: Some(t_prefix.to_string()),
        },
        "users.login_guest",
        ActionKind::Create,
        w_id,
        Some(app_path),
        Some([("entry", "idp")].into()),
    )
    .await?;

    forget_sso_login(&cookies);
    set_session_cookie(&cookies, &token, *GUEST_SESSION_VALIDITY_SECONDS);
    Ok(token)
}

// create_token_internal is re-exported from windmill-api-auth above

/// Applies the instance-wide ceiling on how long a token a caller picks the lifetime of may
/// live (`create_token`, and `impersonate` for superadmins), returning the expiration to store:
/// the requested one while it fits, the ceiling otherwise, and the ceiling as well when none was
/// requested. Only the stored expiration is capped: tokens already stored when the setting is
/// turned on or lowered keep theirs, since the auth lookup never reads the setting.
///
/// It shortens rather than refuses because most callers do not comply on their own. The CLI
/// authorization page, `wmill user create-token` and the editor's language-server token each
/// pick a lifetime, often none at all, without reading the setting (and CLIs already installed
/// never will), so refusing would break logging in and the editor instead of the long-lived
/// tokens the setting is aimed at.
///
/// Read from `global_settings` on each call rather than cached: token creation is rare
/// enough that the round trip costs nothing, and the ceiling is then never served stale.
///
/// A token owned by a service account is exempt: in the workspace the token names, or in any
/// workspace for a workspace-less token, which has none to match. Service accounts are the
/// identity automation that needs a long-lived credential runs as. The cost is that any
/// workspace admin can create and impersonate one to hold an uncapped token, so the ceiling
/// bounds personal tokens rather than what an admin can obtain.
async fn cap_token_expiration(
    db: &DB,
    owner_email: &str,
    workspace_id: Option<&str>,
    requested: Option<chrono::DateTime<chrono::Utc>>,
) -> Result<Option<chrono::DateTime<chrono::Utc>>> {
    let value = load_value_from_global_settings(db, MAX_TOKEN_EXPIRATION_DAYS_SETTING).await?;
    let max_days = match parse_max_token_expiration_days(value.as_ref()) {
        Ok(Some(max_days)) => max_days,
        Ok(None) => return Ok(requested),
        // Both write paths reject this, so only a row written around them gets here.
        Err(e) => {
            tracing::warn!("ignoring {MAX_TOKEN_EXPIRATION_DAYS_SETTING}: {e}");
            return Ok(requested);
        }
    };
    let max = chrono::Utc::now() + chrono::Duration::days(max_days);

    let is_service_account = sqlx::query_scalar!(
        "SELECT EXISTS(SELECT 1 FROM usr WHERE email = $1 AND is_service_account IS true
            AND ($2::varchar IS NULL OR workspace_id = $2))",
        owner_email,
        workspace_id,
    )
    .fetch_one(db)
    .await?
    .unwrap_or(false);
    if is_service_account {
        return Ok(requested);
    }

    Ok(Some(match requested {
        Some(expiration) if expiration < max => expiration,
        _ => max,
    }))
}

async fn create_token(
    Extension(db): Extension<DB>,
    authed: ApiAuthed,
    OptJobAuthed { job_id, .. }: OptJobAuthed,
    Tokened { token }: Tokened,
    Json(mut token_config): Json<NewToken>,
) -> Result<(StatusCode, http::HeaderMap, String)> {
    forbid_elevated_job_token(&db, &authed.email, job_id).await?;
    check_token_create_rate_limit(&authed.username)?;

    // `username_override_from_label` trusts a server-minted label to name the entity acting,
    // so a forged one would put an arbitrary name in `created_by` and the audit trail.
    // Deliberately narrower than the `is_user_token` guard on relabelling: the editor and the
    // debugger mint their own tokens through this handler. Server-side mints bypass it by
    // calling `create_token_internal` / `create_token_for_owner` directly.
    if token_config
        .label
        .as_deref()
        .is_some_and(windmill_common::auth::is_server_minted_label)
    {
        return Err(Error::BadRequest(
            "label collides with a reserved system-token namespace".to_string(),
        ));
    }
    // Only a session may let a token mint tokens outliving it: it is a power a session holds,
    // and a token granting it to another would let one leaked token renew itself forever.
    if token_config.unbounded_mint_expiry == Some(true) && !authed.is_session_token {
        return Err(Error::BadRequest(
            "only a browser session can create a token with unbounded_mint_expiry".to_string(),
        ));
    }

    // A token asked for here carries its owner's admin and superadmin rights only when the
    // request says so; server-side mints call `create_token_internal`, where `None` inherits.
    token_config.super_admin = Some(token_config.super_admin.unwrap_or(false));
    token_config.admin = Some(token_config.admin.unwrap_or(false));

    windmill_api_auth::ensure_scopes_within_caller(&authed, token_config.scopes.as_deref())?;
    windmill_api_auth::ensure_mcp_scopes_unmixed(token_config.scopes.as_deref())?;
    // Mirrors the MCP OAuth approve: a scoped token cannot mint superadmin access it may lack.
    if token_config.super_admin == Some(true)
        && authed
            .scopes
            .as_deref()
            .is_some_and(|s| s.iter().any(|x| !x.starts_with("if_jobs:filter_tags:")))
    {
        return Err(Error::NotAuthorized(
            "Only an unscoped token can grant superadmin access".to_string(),
        ));
    }

    // A session, or a token a session created with `unbounded_mint_expiry`, may create tokens
    // outliving it; any other credential's tokens expire no later than it does. For a token a
    // person holds, an expiration the request names past that point is refused rather than
    // shortened: the caller asked for a lifetime it would not get, and a token that quietly dies
    // weeks early fails far from its cause. A job or impersonation token is still shortened (see
    // `MintedTokenExpiryLimit::refuse_beyond`), and so is an expiration left unset.
    let limit = windmill_api_auth::minted_token_expiry_limit(&db, &authed, &token).await?;
    let ceiling = limit.ceiling;
    if let (true, Some(requested), Some(ceiling)) =
        (limit.refuse_beyond, token_config.expiration, ceiling)
    {
        if requested > ceiling {
            return Err(Error::BadRequest(format!(
                "the token making this request expires at {}, so it cannot create one expiring \
                 later ({}): ask for an expiration no later than that, or create the token from \
                 a browser session",
                ceiling.to_rfc3339_opts(chrono::SecondsFormat::Secs, true),
                requested.to_rfc3339_opts(chrono::SecondsFormat::Secs, true),
            )));
        }
    }
    token_config.expiration = windmill_api_auth::expiry_within(
        cap_token_expiration(
            &db,
            &authed.email,
            token_config.workspace_id.as_deref(),
            token_config.expiration,
        )
        .await?,
        ceiling,
    );
    let granted = token_config.expiration;

    let mut tx = db.begin().await?;

    let token = create_token_internal(&mut *tx, &db, &authed, token_config).await?;

    tx.commit().await?;
    Ok((
        StatusCode::CREATED,
        granted_expiration_header(granted),
        token,
    ))
}

/// The expiration a new token was given, for callers to check against the one they asked for:
/// the instance-wide ceiling still shortens it without an error (see `cap_token_expiration`).
/// Microsecond precision, as Postgres stores it. Absent when the token does not expire.
fn granted_expiration_header(granted: Option<chrono::DateTime<chrono::Utc>>) -> http::HeaderMap {
    let mut headers = http::HeaderMap::new();
    if let Some(granted) = granted {
        if let Ok(value) = http::HeaderValue::from_str(
            &granted.to_rfc3339_opts(chrono::SecondsFormat::Micros, true),
        ) {
            headers.insert(GRANTED_TOKEN_EXPIRATION_HEADER, value);
        }
    }
    headers
}

/// Response header of `POST /users/tokens/create` naming the expiration the token was given.
const GRANTED_TOKEN_EXPIRATION_HEADER: &str = "x-windmill-token-expiration";

async fn impersonate(
    Extension(db): Extension<DB>,
    authed: ApiAuthed,
    OptJobAuthed { job_id, .. }: OptJobAuthed,
    Json(new_token): Json<NewToken>,
) -> Result<(StatusCode, String)> {
    use windmill_common::min_version::MIN_VERSION_SUPPORTS_TOKEN_HASH;

    let token = rd_string(32);
    let t_hash = windmill_common::auth::hash_token(&token);
    let t_prefix = token.get(..TOKEN_PREFIX_LEN).unwrap_or(&token);
    let plaintext: Option<&str> = if MIN_VERSION_SUPPORTS_TOKEN_HASH.met().await {
        None
    } else {
        Some(&token)
    };
    require_super_admin(&db, &authed).await?;
    forbid_superadmin_job_token(&db, &authed.email, job_id).await?;

    if new_token.impersonate_email.is_none() {
        return Err(Error::BadRequest(
            "impersonate_username is required".to_string(),
        ));
    }
    // This route writes its own row rather than going through the `create_token`
    // handler, so it repeats that handler's guard: impersonation names its
    // subject in `impersonate_email`, and a server-minted label — which
    // `username_override_from_label` trusts to name the entity acting — would
    // attribute this token's jobs to a third identity.
    if new_token
        .label
        .as_deref()
        .is_some_and(windmill_common::auth::is_server_minted_label)
    {
        return Err(Error::BadRequest(
            "label collides with a reserved system-token namespace".to_string(),
        ));
    }

    let allowed_ips = windmill_api_auth::token_ip_allowlist(
        authed.allowed_ips.as_deref(),
        new_token.allowed_ips.as_deref(),
    )?;
    let impersonated = new_token.impersonate_email.unwrap();

    let is_super_admin = sqlx::query_scalar!(
        "SELECT super_admin FROM password WHERE email = $1",
        impersonated
    )
    .fetch_optional(&db)
    .await?
    .unwrap_or(false);
    // As on `tokens/create`: the impersonated account's rights are carried only when asked.
    let is_super_admin = is_super_admin && new_token.super_admin == Some(true);
    let expiration = cap_token_expiration(
        &db,
        &impersonated,
        new_token.workspace_id.as_deref(),
        new_token.expiration,
    )
    .await?;
    let mut tx = db.begin().await?;

    let rows = sqlx::query!(
        "INSERT INTO token
            (token_hash, token_prefix, token, email, label, expiration, super_admin, allowed_ips,
             workspace_id, admin)
            SELECT $1, $2, $3, $4, $5, $6, $7, $8::text[]::cidr[], $9, $10
            WHERE $9::varchar IS NULL OR NOT EXISTS(
                SELECT 1 FROM workspace WHERE id = $9 AND deleted = true
            )",
        t_hash,
        t_prefix,
        plaintext as Option<&str>,
        impersonated,
        new_token.label,
        expiration,
        is_super_admin,
        allowed_ips.as_deref(),
        new_token.workspace_id,
        new_token.admin == Some(true),
    )
    .execute(&mut *tx)
    .await?;
    if rows.rows_affected() == 0 {
        return Err(Error::BadRequest(
            "Cannot create a token for an archived workspace".to_string(),
        ));
    }

    windmill_api_auth::register_token_expiry_notification(
        &mut *tx,
        &t_hash,
        new_token.label.as_deref(),
        expiration,
    )
    .await;

    let mut params = windmill_api_auth::TokenAuditGrant {
        label: new_token.label.as_deref(),
        expiration,
        scopes: None,
        workspace_id: new_token.workspace_id.as_deref(),
        read_only: false,
        allowed_ips: allowed_ips.as_deref(),
        admin: new_token.admin == Some(true),
        super_admin: is_super_admin,
    }
    .params();
    params.push(("impersonated", impersonated.clone()));
    audit_log(
        &mut *tx,
        &authed,
        "users.impersonate",
        ActionKind::Delete,
        &"global",
        Some(t_prefix),
        Some(windmill_api_auth::audit_params(&params)),
    )
    .instrument(tracing::info_span!("token", email = &impersonated))
    .await?;
    tx.commit().await?;
    Ok((StatusCode::CREATED, token))
}

const LOGIN_LINK_DEFAULT_TTL_S: u32 = 600;
const LOGIN_LINK_MAX_TTL_S: u32 = 900;
const LOGIN_LINK_DEFAULT_RD: &str = "/user/workspaces";
const LOGIN_LINK_EXPIRED_PAGE: &str = "/user/login_link_expired";

#[derive(Deserialize)]
pub struct NewLoginLink {
    pub email: String,
    pub expires_in_s: Option<u32>,
    pub rd: Option<String>,
    /// Refuse to mint unless the account still has this login type: a caller re-entering an
    /// account it created can require `pending_oauth`, so the link stops working once the
    /// owner has set a password or signed in with a provider.
    pub require_login_type: Option<String>,
}

#[derive(Serialize)]
pub struct LoginLink {
    pub url: String,
    pub expires_at: chrono::DateTime<chrono::Utc>,
}

/// A post-login destination is only ever a same-origin path: anything else would hand the
/// fresh session's first navigation to another host. Control characters are refused because
/// browsers strip tab/newline from a `Location` before parsing it, so `/\t/host` reads as
/// the protocol-relative `//host`.
fn same_origin_rd(rd: Option<String>) -> Option<String> {
    rd.filter(|r| {
        r.starts_with('/')
            && !r.starts_with("//")
            && !r.contains('\\')
            && !r.chars().any(|c| c.is_ascii_control())
    })
}

#[cfg(test)]
mod same_origin_rd_tests {
    use super::same_origin_rd;

    fn accepts(rd: &str) -> bool {
        same_origin_rd(Some(rd.to_string())).is_some()
    }

    #[test]
    fn only_plain_same_origin_paths_pass() {
        assert!(accepts("/"));
        assert!(accepts("/user/workspaces?rd=%2Fx"));
        assert!(!accepts("https://evil.example/"));
        assert!(!accepts("//evil.example/"));
        assert!(!accepts("/\\evil.example/"));
        assert!(!accepts("/\t/evil.example/"));
        assert!(!accepts("/x\r\nSet-Cookie: a=b"));
        assert!(!accepts("user/workspaces"));
    }

    #[tokio::test]
    async fn logout_redirect_takes_same_origin_paths_and_web_urls_only() {
        use super::is_valid_logout_redirect as ok;
        assert!(ok("/user/login").await);
        assert!(ok("https://app.windmill.dev/user/login").await);
        assert!(!ok("/\\evil.example/").await);
        assert!(!ok("/\t/evil.example/").await);
        assert!(!ok("//evil.example/").await);
        assert!(!ok("https://evil.example/").await);
        assert!(!ok("javascript://windmill.dev/%0aalert(1)").await);
        assert!(!ok("JAVASCRIPT://app.windmill.dev/%0aalert(1)").await);
        assert!(!ok("data://windmill.dev/x").await);
        assert!(!ok("https://app.windmill.dev/\r\nSet-Cookie: a=b").await);
    }
}

/// Both provisioning writes reference `password(email)`; a typo'd address from the
/// provisioning script should read as "no such account", not as a foreign-key error.
async fn require_account(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    email: &str,
) -> Result<()> {
    let exists = sqlx::query_scalar!(
        "SELECT EXISTS(SELECT 1 FROM password WHERE email = $1)",
        email
    )
    .fetch_one(&mut **tx)
    .await?
    .unwrap_or(false);
    if !exists {
        return Err(Error::NotFound(format!("no account for {email}")));
    }
    Ok(())
}

fn login_link_redirect(location: String) -> Response {
    (
        StatusCode::FOUND,
        [
            ("location", location),
            ("referrer-policy", "no-referrer".to_string()),
        ],
    )
        .into_response()
}

/// Mint a single-use link that signs `email` in when opened. The row is not a `token`:
/// it can only ever become a session, and burning it needs no cache invalidation.
async fn create_login_link(
    Extension(db): Extension<DB>,
    authed: ApiAuthed,
    OptJobAuthed { job_id, .. }: OptJobAuthed,
    Json(nl): Json<NewLoginLink>,
) -> Result<(StatusCode, Json<LoginLink>)> {
    require_super_admin(&db, &authed).await?;
    forbid_superadmin_job_token(&db, &authed.email, job_id).await?;
    // The link opens into a session that carries no IP restriction.
    if authed.allowed_ips.is_some() {
        return Err(Error::NotAuthorized(
            "A token restricted to IP addresses cannot create login links".to_string(),
        ));
    }

    let email = nl.email.to_lowercase();
    let rd = match nl.rd {
        Some(rd) => Some(same_origin_rd(Some(rd)).ok_or_else(|| {
            Error::BadRequest("rd must be a same-origin path starting with /".to_string())
        })?),
        None => None,
    };
    let ttl = nl
        .expires_in_s
        .unwrap_or(LOGIN_LINK_DEFAULT_TTL_S)
        .clamp(1, LOGIN_LINK_MAX_TTL_S);

    let mut tx = db.begin().await?;
    let target = sqlx::query!(
        "SELECT super_admin, devops, login_type FROM password WHERE email = $1 AND disabled = false",
        &email
    )
    .fetch_optional(&mut *tx)
    .await?;
    let Some(target) = target else {
        return Err(Error::NotFound(format!("no active account for {email}")));
    };
    // A link is a full session for its account; whoever holds the minting credential
    // must not be able to turn it into an instance-wide role.
    if target.super_admin || target.devops {
        return Err(Error::BadRequest(
            "login links cannot target superadmin or devops accounts".to_string(),
        ));
    }
    if let Some(required) = nl.require_login_type.as_deref() {
        if target.login_type != required {
            return Err(Error::Generic(
                StatusCode::CONFLICT,
                format!(
                    "login_type_mismatch: {email} signs in with {}, not {required}",
                    target.login_type
                ),
            ));
        }
    }

    let token = rd_string(32);
    let expires_at = chrono::Utc::now() + chrono::Duration::seconds(ttl as i64);
    sqlx::query!(
        "INSERT INTO login_link (token_hash, email, rd, expiration, created_by)
         VALUES ($1, $2, $3, $4, $5)",
        hash_token(&token),
        &email,
        rd,
        expires_at,
        &authed.email,
    )
    .execute(&mut *tx)
    .await?;

    audit_log(
        &mut *tx,
        &authed,
        "users.login_link.create",
        ActionKind::Create,
        "global",
        Some(&email),
        Some([("expires_in_s", &ttl.to_string()[..])].into()),
    )
    .await?;
    tx.commit().await?;

    let url = format!(
        "{}/api/auth/login_link/{}",
        (**BASE_URL.load()).clone(),
        token
    );
    Ok((StatusCode::CREATED, Json(LoginLink { url, expires_at })))
}

#[derive(Deserialize)]
pub struct CloudTrialOfferUpdate {
    pub email: String,
    #[serde(default)]
    pub consumed: bool,
}

#[derive(Deserialize)]
pub struct OnboardingProfileUpdate {
    pub email: String,
    pub profile: serde_json::Value,
}

#[derive(Serialize)]
pub struct OnboardingProfile {
    pub profile: Option<serde_json::Value>,
}

/// Context the invite carried about this account's owner, written at provisioning.
/// Onboarding tailors itself from it (today: `touch_point` answers the source question
/// so it is never asked); everything degrades to the plain flow when absent.
async fn set_onboarding_profile(
    Extension(db): Extension<DB>,
    authed: ApiAuthed,
    OptJobAuthed { job_id, .. }: OptJobAuthed,
    Json(body): Json<OnboardingProfileUpdate>,
) -> Result<String> {
    if !*CLOUD_HOSTED {
        return Err(Error::NotFound("cloud only".to_string()));
    }
    require_super_admin(&db, &authed).await?;
    forbid_superadmin_job_token(&db, &authed.email, job_id).await?;
    if !body.profile.is_object() {
        return Err(Error::BadRequest(
            "profile must be a JSON object".to_string(),
        ));
    }
    let email = body.email.to_lowercase();
    let mut tx = db.begin().await?;
    require_account(&mut tx, &email).await?;
    sqlx::query!(
        "INSERT INTO cloud_onboarding_profile (email, profile, created_by) VALUES ($1, $2, $3)
         ON CONFLICT (email) DO UPDATE SET profile = EXCLUDED.profile",
        &email,
        body.profile,
        &authed.email
    )
    .execute(&mut *tx)
    .await?;
    audit_log(
        &mut *tx,
        &authed,
        "users.onboarding_profile.set",
        ActionKind::Update,
        "global",
        Some(&email),
        None,
    )
    .await?;
    tx.commit().await?;
    Ok(format!("onboarding profile for {email} recorded"))
}

async fn get_onboarding_profile(
    Extension(db): Extension<DB>,
    authed: ApiAuthed,
) -> JsonResult<OnboardingProfile> {
    if !*CLOUD_HOSTED {
        return Ok(Json(OnboardingProfile { profile: None }));
    }
    let profile = sqlx::query_scalar!(
        "SELECT profile FROM cloud_onboarding_profile WHERE email = $1",
        &authed.email
    )
    .fetch_optional(&db)
    .await?;
    Ok(Json(OnboardingProfile { profile }))
}

#[derive(Serialize)]
pub struct CloudTrialOffer {
    pub offered: bool,
}

/// What the customer portal answers when asked to sign a cloud account in and start its
/// pre-approved trial.
pub enum PortalTrialLogin {
    /// Send the browser here: a short-lived portal login that starts the trial on landing.
    LoginUrl(String),
    /// The portal will not start one (a subscription exists, or it knows no offer); the
    /// offer is spent and the browser goes to the portal home instead.
    Unavailable { reason: String, portal_url: String },
}

async fn set_cloud_trial_offer(
    Extension(db): Extension<DB>,
    authed: ApiAuthed,
    OptJobAuthed { job_id, .. }: OptJobAuthed,
    Json(body): Json<CloudTrialOfferUpdate>,
) -> Result<String> {
    if !*CLOUD_HOSTED {
        return Err(Error::NotFound("cloud only".to_string()));
    }
    require_super_admin(&db, &authed).await?;
    forbid_superadmin_job_token(&db, &authed.email, job_id).await?;
    let email = body.email.to_lowercase();
    let mut tx = db.begin().await?;
    require_account(&mut tx, &email).await?;
    if body.consumed {
        sqlx::query!(
            "UPDATE cloud_trial_offer SET consumed_at = now() WHERE email = $1 AND consumed_at IS NULL",
            &email
        )
        .execute(&mut *tx)
        .await?;
    } else {
        // A consumed offer stays consumed: a trial or subscription already exists for it.
        sqlx::query!(
            "INSERT INTO cloud_trial_offer (email, created_by) VALUES ($1, $2)
             ON CONFLICT (email) DO NOTHING",
            &email,
            &authed.email
        )
        .execute(&mut *tx)
        .await?;
    }
    audit_log(
        &mut *tx,
        &authed,
        "users.cloud_trial_offer.set",
        ActionKind::Update,
        "global",
        Some(&email),
        Some([("consumed", if body.consumed { "true" } else { "false" })].into()),
    )
    .await?;
    tx.commit().await?;
    Ok(format!(
        "cloud trial offer for {email} {}",
        if body.consumed {
            "consumed"
        } else {
            "recorded"
        }
    ))
}

async fn offered(db: &DB, email: &str) -> Result<bool> {
    Ok(sqlx::query_scalar!(
        "SELECT EXISTS(SELECT 1 FROM cloud_trial_offer WHERE email = $1 AND consumed_at IS NULL)",
        email
    )
    .fetch_one(db)
    .await?
    .unwrap_or(false))
}

async fn get_cloud_trial_offer(
    Extension(db): Extension<DB>,
    authed: ApiAuthed,
) -> JsonResult<CloudTrialOffer> {
    if !*CLOUD_HOSTED {
        return Ok(Json(CloudTrialOffer { offered: false }));
    }
    Ok(Json(CloudTrialOffer {
        offered: offered(&db, &authed.email).await?,
    }))
}

/// Where the browser goes to start the pre-approved trial: a signed-in portal login, or
/// the portal's front page with the reason it could not start one.
#[derive(Serialize)]
pub struct CloudTrialOfferGo {
    pub location: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

/// The one click that turns a cloud account's pre-approved offer into a trial: the portal
/// is asked for a login that starts it, and the browser is handed over. The portal is the
/// authority on whether the offer still stands; its refusal spends the offer here so the
/// sidebar stops advertising it.
async fn go_cloud_trial_offer(
    Extension(db): Extension<DB>,
    authed: ApiAuthed,
) -> JsonResult<CloudTrialOfferGo> {
    // The answer carries a signed-in portal login for this account: a credential for
    // another system, and asking for it starts the trial. A script running as the offered
    // user holds their identity through `$WM_TOKEN`, so a job token must not be able to
    // fetch it and hand it to whoever wrote the script. It is a POST answered as JSON, not
    // a redirecting GET, so a cross-site top-level navigation cannot start the trial with
    // the SameSite=Lax session cookie either; the frontend navigates to `location` itself.
    if authed.job_id.is_some() {
        return Err(Error::NotAuthorized(
            "This endpoint cannot be called with a job token ($WM_TOKEN).".to_string(),
        ));
    }
    if !*CLOUD_HOSTED || !offered(&db, &authed.email).await? {
        return Err(Error::NotFound(
            "no pre-approved trial offer for this account".to_string(),
        ));
    }
    let outcome = crate::users_oss::portal_cloud_trial_login(&authed.email).await?;
    let (location, reason) = match outcome {
        PortalTrialLogin::LoginUrl(url) => (url, None),
        PortalTrialLogin::Unavailable { reason, portal_url } => (portal_url, Some(reason)),
    };
    let mut tx = db.begin().await?;
    if reason.is_some() {
        sqlx::query!(
            "UPDATE cloud_trial_offer SET consumed_at = now() WHERE email = $1 AND consumed_at IS NULL",
            &authed.email
        )
        .execute(&mut *tx)
        .await?;
    }
    audit_log(
        &mut *tx,
        &authed,
        "users.cloud_trial_offer.go",
        ActionKind::Execute,
        "global",
        Some(&authed.email),
        Some([("outcome", reason.as_deref().unwrap_or("login"))].into()),
    )
    .await?;
    tx.commit().await?;
    Ok(Json(CloudTrialOfferGo { location, reason }))
}

#[derive(Deserialize)]
struct LoginLinkQuery {
    rd: Option<String>,
}

async fn consume_login_link(
    ClientIp(client_ip): ClientIp,
    cookies: Cookies,
    Extension(db): Extension<DB>,
    Path(token): Path<String>,
    Query(query): Query<LoginLinkQuery>,
) -> Result<Response> {
    let bounce = |reason: &str| {
        Ok(login_link_redirect(format!(
            "{LOGIN_LINK_EXPIRED_PAGE}?reason={reason}"
        )))
    };
    if token.len() != 32 {
        return bounce("invalid");
    }
    let t_hash = hash_token(&token);
    // The account is unknown until the row is read, so only the global and per-IP tiers
    // apply here; a 32-char random token leaves nothing for the per-account tier to guard.
    windmill_common::login_rate_limit::check_and_increment_login_attempt(
        client_ip,
        &t_hash[..TOKEN_PREFIX_LEN],
    )?;

    let mut tx = db.begin().await?;
    let link = sqlx::query!(
        "UPDATE login_link SET consumed_at = now()
         WHERE token_hash = $1 AND consumed_at IS NULL AND expiration > now()
         RETURNING email, rd, created_by",
        &t_hash
    )
    .fetch_optional(&mut *tx)
    .await?;
    let Some(link) = link else {
        let used = sqlx::query_scalar!(
            "SELECT consumed_at IS NOT NULL AS \"used!\" FROM login_link WHERE token_hash = $1",
            &t_hash
        )
        .fetch_optional(&mut *tx)
        .await?;
        return bounce(match used {
            Some(true) => "used",
            Some(false) => "expired",
            None => "invalid",
        });
    };

    // Re-checked at open time and locked through session creation: a promotion inside
    // the link's window must not turn a link minted for an ordinary account into a
    // privileged session. The bounce drops the transaction, so the link is not spent.
    let target = sqlx::query!(
        "SELECT super_admin, devops FROM password WHERE email = $1 AND disabled = false FOR UPDATE",
        &link.email
    )
    .fetch_optional(&mut *tx)
    .await?;
    let Some(target) = target else {
        return bounce("invalid");
    };
    if target.super_admin || target.devops {
        return bounce("invalid");
    }

    let session = create_session_token(&link.email, false, None, false, &mut tx, cookies).await?;
    audit_log(
        &mut *tx,
        &AuditAuthor {
            email: link.email.clone(),
            username: link.email.clone(),
            username_override: None,
            token_prefix: Some(safe_token_prefix(&session)),
        },
        "users.login",
        ActionKind::Create,
        "global",
        Some(&truncate_token(&session)),
        Some(
            [
                ("method", "login_link"),
                ("minted_by", link.created_by.as_str()),
            ]
            .into(),
        ),
    )
    .await?;
    tx.commit().await?;

    let rd = link
        .rd
        .or_else(|| same_origin_rd(query.rd))
        .unwrap_or_else(|| LOGIN_LINK_DEFAULT_RD.to_string());
    Ok(login_link_redirect(rd))
}

#[derive(Deserialize)]
pub struct ImpersonateServiceAccountRequest {
    pub username: String,
}

async fn impersonate_service_account(
    Extension(db): Extension<DB>,
    authed: ApiAuthed,
    cookies: Cookies,
    Tokened { token: current_token }: Tokened,
    Path(w_id): Path<String>,
    Json(req): Json<ImpersonateServiceAccountRequest>,
) -> Result<(StatusCode, String)> {
    crate::users_oss::impersonate_service_account(db, authed, cookies, current_token, w_id, req)
        .await
}

#[derive(Deserialize)]
struct ExitImpersonationRequest {
    token: String,
}

async fn exit_impersonation(
    cookies: Cookies,
    Json(req): Json<ExitImpersonationRequest>,
) -> Result<String> {
    let mut cookie = tower_cookies::Cookie::new(COOKIE_NAME, req.token);
    cookie.set_secure(IS_SECURE.load(std::sync::atomic::Ordering::Relaxed));
    cookie.set_same_site(Some(tower_cookies::cookie::SameSite::Lax));
    cookie.set_http_only(true);
    cookie.set_path(COOKIE_PATH);
    if COOKIE_DOMAIN.is_some() {
        cookie.set_domain(COOKIE_DOMAIN.clone().unwrap());
    }
    cookies.add(cookie);
    Ok("exited impersonation".to_string())
}

#[derive(Deserialize)]
struct ListTokenQuery {
    exclude_ephemeral: Option<bool>,
}

/// `admin` and `super_admin` report the rights a token carries: its opt-in flag (a session
/// always opts in to superadmin) and what its owner holds, so a member's token is never
/// listed as admin because of the column's default.
async fn list_tokens(
    Extension(db): Extension<DB>,
    ApiAuthed { email, .. }: ApiAuthed,
    Query(query): Query<ListTokenQuery>,
    Query(pagination): Query<Pagination>,
) -> JsonResult<Vec<TruncatedToken>> {
    let (per_page, offset) = paginate(pagination);
    let rows = if query.exclude_ephemeral.unwrap_or(false) {
        sqlx::query_as!(
            TruncatedToken,
            r#"SELECT label, token_prefix AS "token_prefix!", expiration,
             created_at AS "created_at!", last_used_at AS "last_used_at!", scopes, workspace_id,
             read_only AS "read_only!", allowed_ips::text[] AS allowed_ips,
             admin AS "admin!", super_admin AS "super_admin!", risks AS "risks!"
             FROM token_risk WHERE email = $1 AND (label != 'ephemeral-script' OR label IS NULL)
             ORDER BY created_at DESC LIMIT $2 OFFSET $3"#,
            email,
            per_page as i64,
            offset as i64,
        )
        .fetch_all(&db)
        .await?
    } else {
        sqlx::query_as!(
            TruncatedToken,
            r#"SELECT label, token_prefix AS "token_prefix!", expiration,
            created_at AS "created_at!", last_used_at AS "last_used_at!", scopes, workspace_id,
            read_only AS "read_only!", allowed_ips::text[] AS allowed_ips,
             admin AS "admin!", super_admin AS "super_admin!", risks AS "risks!"
            FROM token_risk WHERE email = $1
            ORDER BY created_at DESC LIMIT $2 OFFSET $3"#,
            email,
            per_page as i64,
            offset as i64,
        )
        .fetch_all(&db)
        .await?
    };
    Ok(Json(rows))
}

/// How many tokens carry each risk of the `token_risk` view.
#[derive(Serialize, Default)]
pub struct TokenRiskCounts {
    pub superadmin: i64,
    pub admin: i64,
    pub all_workspaces: i64,
    pub never_expires: i64,
    pub unused: i64,
    pub unbounded_mint_expiry: i64,
}

impl TokenRiskCounts {
    fn from_rows(rows: Vec<(Option<String>, Option<i64>)>) -> Self {
        let mut c = Self::default();
        for (risk, n) in rows {
            let n = n.unwrap_or(0);
            match risk.as_deref() {
                Some("superadmin") => c.superadmin = n,
                Some("admin") => c.admin = n,
                Some("all_workspaces") => c.all_workspaces = n,
                Some("never_expires") => c.never_expires = n,
                Some("unused") => c.unused = n,
                Some("unbounded_mint_expiry") => c.unbounded_mint_expiry = n,
                _ => {}
            }
        }
        c
    }
}

/// The caller's own counts, over all their tokens rather than one page of `tokens/list`.
async fn token_risk_counts(
    Extension(db): Extension<DB>,
    ApiAuthed { email, .. }: ApiAuthed,
) -> JsonResult<TokenRiskCounts> {
    let rows = sqlx::query!(
        "SELECT r AS risk, count(*) AS n FROM token_risk, unnest(risks) r WHERE email = $1 GROUP BY r",
        email,
    )
    .fetch_all(&db)
    .await?;
    Ok(Json(TokenRiskCounts::from_rows(
        rows.into_iter().map(|r| (r.risk, r.n)).collect(),
    )))
}

/// Instance-wide counts, for the token review's summary.
async fn token_risk_counts_as_super_admin(
    Extension(db): Extension<DB>,
    authed: ApiAuthed,
) -> JsonResult<TokenRiskCounts> {
    require_super_admin(&db, &authed).await?;
    let rows =
        sqlx::query!("SELECT r AS risk, count(*) AS n FROM token_risk, unnest(risks) r GROUP BY r")
            .fetch_all(&db)
            .await?;
    Ok(Json(TokenRiskCounts::from_rows(
        rows.into_iter().map(|r| (r.risk, r.n)).collect(),
    )))
}

#[derive(FromRow, Serialize)]
pub struct TokenForReview {
    pub email: Option<String>,
    pub label: Option<String>,
    pub token_prefix: String,
    pub expiration: Option<chrono::DateTime<chrono::Utc>>,
    pub created_at: chrono::DateTime<chrono::Utc>,
    pub last_used_at: chrono::DateTime<chrono::Utc>,
    pub scopes: Option<Vec<String>>,
    pub workspace_id: Option<String>,
    pub read_only: bool,
    pub risks: Vec<String>,
}

#[derive(Deserialize)]
pub struct TokenReviewQuery {
    /// A risk to narrow to, `all` for every token, or none for any risk.
    pub flag: Option<String>,
    pub search: Option<String>,
    pub per_page: Option<usize>,
    /// The last row of the previous page. A cursor rather than an offset, since the order
    /// moves as tokens are used: an offset would skip rows that move behind it.
    pub after_last_used_at: Option<chrono::DateTime<chrono::Utc>>,
    pub after_token_prefix: Option<String>,
}

pub(crate) fn token_review_requires_ee() -> Error {
    Error::BadRequest(
        "Listing and deleting every user's tokens requires a valid Windmill Enterprise Edition license"
            .to_string(),
    )
}

async fn list_tokens_as_super_admin(
    Extension(db): Extension<DB>,
    authed: ApiAuthed,
    Query(query): Query<TokenReviewQuery>,
) -> JsonResult<Vec<TokenForReview>> {
    require_super_admin(&db, &authed).await?;
    Ok(Json(
        crate::users_oss::list_tokens_as_super_admin(&db, query).await?,
    ))
}

async fn delete_token_as_super_admin(
    Extension(db): Extension<DB>,
    authed: ApiAuthed,
    Path((email, token_prefix)): Path<(String, String)>,
) -> Result<String> {
    require_super_admin(&db, &authed).await?;
    crate::users_oss::delete_token_as_super_admin(&db, &authed, &email, &token_prefix).await
}

/// Ends a user's MCP OAuth connections (only those bound to `workspace_id` when given),
/// including idle ones whose access token is already gone and codes not yet exchanged.
/// Lock the user's `password` row before writing their tokens (see `lock_mcp_oauth_grants`).
pub async fn revoke_mcp_oauth_grants(
    conn: &mut sqlx::PgConnection,
    email: &str,
    workspace_id: Option<&str>,
) -> Result<()> {
    lock_mcp_oauth_grants(&mut *conn, email, true).await?;
    // Separate statements, tokens first: a token delete's trigger locks its token row, then its
    // grant, and the sibling CTEs of a single statement run in no fixed order.
    sqlx::query!(
        "DELETE FROM token WHERE email = $1 AND label LIKE 'mcp-oauth-%'
             AND ($2::varchar IS NULL OR workspace_id = $2)",
        email,
        workspace_id,
    )
    .execute(&mut *conn)
    .await?;
    sqlx::query!(
        "DELETE FROM mcp_oauth_refresh_token WHERE user_email = $1
             AND ($2::varchar IS NULL OR workspace_id = $2)",
        email,
        workspace_id,
    )
    .execute(&mut *conn)
    .await?;
    sqlx::query!(
        "DELETE FROM mcp_oauth_server_code WHERE user_email = $1
             AND ($2::varchar IS NULL OR workspace_id = $2)",
        email,
        workspace_id,
    )
    .execute(&mut *conn)
    .await?;
    Ok(())
}

async fn delete_token(
    Extension(db): Extension<DB>,
    authed: ApiAuthed,
    Path(token_prefix): Path<String>,
) -> Result<String> {
    forbid_job_token_account_destruction(&authed)?;
    let mut tx = db.begin().await?;

    let tokens_deleted: Vec<String> = sqlx::query_scalar(
        "DELETE FROM token
               WHERE email = $1
                 AND token_prefix = $2
           RETURNING concat(token_prefix, '*****')",
    )
    .bind(&authed.email)
    .bind(&token_prefix)
    .fetch_all(&mut *tx)
    .await?;

    audit_log(
        &mut *tx,
        &authed,
        "users.token.delete",
        ActionKind::Delete,
        &"global",
        Some(&token_prefix),
        None,
    )
    .await?;
    tx.commit().await?;
    if !tokens_deleted.is_empty() {
        windmill_api_auth::invalidate_token_from_cache(&token_prefix);
    }

    Ok(format!(
        "deleted {} tokens {:?} with prefix {}",
        tokens_deleted.len(),
        tokens_deleted,
        token_prefix
    ))
}

#[derive(Deserialize)]
struct UpdateTokenScopesRequest {
    scopes: Option<Vec<String>>,
}

async fn update_token_scopes(
    Extension(db): Extension<DB>,
    authed: ApiAuthed,
    Path(token_prefix): Path<String>,
    Json(req): Json<UpdateTokenScopesRequest>,
) -> Result<String> {
    // A job token is unscoped, so the caller checks below would let it widen any token
    // sharing its email (GHSA-hfh4-cx4h-3fcr), and narrowing one breaks whatever holds it.
    forbid_job_token_account_destruction(&authed)?;
    windmill_api_auth::ensure_scopes_within_caller(&authed, req.scopes.as_deref())?;

    let mut tx = db.begin().await?;

    let token = lock_owned_token(&mut tx, &authed.email, &token_prefix).await?;
    // A guest-labelled token is never rescoped: its scopes are its whole confinement,
    // and after promotion the same email owns an account that could otherwise strip
    // them from the still-valid guest credential.
    if windmill_common::auth::is_guest_session_label(token.label.as_deref()) {
        return Err(Error::NotFound(format!(
            "token {token_prefix} not found, not owned by user, or not rescopable"
        )));
    }
    // A token that mixes them already stays editable.
    if !windmill_api_auth::mixes_mcp_scopes(token.scopes.as_deref()) {
        windmill_api_auth::ensure_mcp_scopes_unmixed(req.scopes.as_deref())?;
    }
    let widens =
        windmill_api_auth::ensure_scopes_within(token.scopes.as_deref(), req.scopes.as_deref())
            .is_err();
    if widens {
        // A system token is minted narrow for one purpose and handed wherever that purpose
        // needs it (an app's viewers, the editor, a deploy), so widening it in place makes a
        // general credential of a secret its owner never held. A sign-in the owner approved
        // for an MCP client is theirs to widen.
        let label = token.label.as_deref();
        if !windmill_common::auth::is_user_token(label)
            && !label.is_some_and(|l| l.starts_with("mcp-oauth-"))
        {
            return Err(Error::BadRequest(
                "the scopes of a token the server minted can only be narrowed".to_string(),
            ));
        }
        let allowed_ips =
            windmill_api_auth::token_ip_allowlist_oss::load_allowed_ips(token.allowed_ips.clone());
        windmill_api_auth::ensure_grant_within_caller(
            &authed,
            &windmill_api_auth::TokenGrant {
                scopes: req.scopes.as_deref(),
                super_admin: token.super_admin,
                admin: token.admin,
                allowed_ips: allowed_ips.as_deref(),
            },
        )?;
    }

    sqlx::query!(
        "UPDATE token SET scopes = $1 WHERE token_hash = $2",
        req.scopes.as_deref(),
        &token.token_hash,
    )
    .execute(&mut *tx)
    .await?;
    // A refresh re-issues the grant's scopes. A grant is never left unrestricted, which an empty
    // list is too: it keeps its own scopes then.
    let restricted = req
        .scopes
        .as_deref()
        .filter(|s| !windmill_api_auth::is_effectively_unscoped(Some(s)));
    if let Some(scopes) = restricted {
        sqlx::query!(
            "UPDATE mcp_oauth_refresh_token SET scopes = $1 WHERE access_token_hash = $2",
            scopes,
            &token.token_hash,
        )
        .execute(&mut *tx)
        .await?;
    }
    let prefix = token_prefix;

    let scopes_json = serde_json::to_string(&req.scopes).unwrap_or_default();
    let previous_json = serde_json::to_string(&token.scopes).unwrap_or_default();
    audit_log(
        &mut *tx,
        &authed,
        "users.token.update_scopes",
        ActionKind::Update,
        &"global",
        Some(&prefix),
        Some(
            [
                ("scopes", scopes_json.as_str()),
                ("previous_scopes", previous_json.as_str()),
            ]
            .into(),
        ),
    )
    .await?;

    tx.commit().await?;

    windmill_api_auth::invalidate_token_from_cache(&prefix);

    Ok(format!("updated scopes for token {prefix}"))
}

/// The grant of a token row a token edit compares the requested change against.
struct OwnedToken {
    token_hash: String,
    label: Option<String>,
    scopes: Option<Vec<String>>,
    super_admin: bool,
    admin: bool,
    allowed_ips: Option<Vec<String>>,
    expiration: Option<chrono::DateTime<chrono::Utc>>,
    workspace_id: Option<String>,
}

async fn lock_owned_token(
    tx: &mut Transaction<'_, Postgres>,
    email: &str,
    token_prefix: &str,
) -> Result<OwnedToken> {
    sqlx::query_as!(
        OwnedToken,
        r#"SELECT token_hash, label, scopes, super_admin, admin,
                  allowed_ips::text[] AS allowed_ips, expiration, workspace_id
             FROM token
            WHERE email = $1 AND token_prefix = $2
              AND (expiration IS NULL OR expiration > now())
            FOR UPDATE"#,
        email,
        token_prefix,
    )
    .fetch_optional(&mut **tx)
    .await?
    .ok_or_else(|| {
        Error::NotFound(format!(
            "token {token_prefix} not found or not owned by user"
        ))
    })
}

/// Deserializes a field that is present into `Some`, so `Option<Option<T>>` tells an absent
/// field (`None`, leave as is) from an explicit `null` (`Some(None)`, clear it).
fn present<'de, D, T>(d: D) -> std::result::Result<Option<T>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Deserialize<'de>,
{
    T::deserialize(d).map(Some)
}

#[derive(Deserialize)]
struct UpdateTokenLimitsRequest {
    #[serde(default, deserialize_with = "present")]
    expiration: Option<Option<chrono::DateTime<chrono::Utc>>>,
    #[serde(default, deserialize_with = "present")]
    allowed_ips: Option<Option<Vec<String>>>,
}

/// Change when a token expires and which networks it may be used from. Tightening either is
/// always allowed; widening only to what the caller could mint through `tokens/create` now.
async fn update_token_limits(
    Extension(db): Extension<DB>,
    authed: ApiAuthed,
    Tokened { token: caller_token }: Tokened,
    Path(token_prefix): Path<String>,
    Json(req): Json<UpdateTokenLimitsRequest>,
) -> Result<String> {
    forbid_job_token_account_destruction(&authed)?;
    if req.expiration.is_none() && req.allowed_ips.is_none() {
        return Err(Error::BadRequest(
            "nothing to update: pass expiration or allowed_ips".to_string(),
        ));
    }
    if let Some(Some(expiration)) = req.expiration {
        if expiration <= chrono::Utc::now() {
            return Err(Error::BadRequest(
                "expiration must be in the future; delete the token to revoke it".to_string(),
            ));
        }
    }
    // Validated and normalized as on create, the caller's own networks applied below.
    let requested_ips = match &req.allowed_ips {
        None => None,
        Some(None) => Some(None),
        Some(Some(list)) => Some(windmill_api_auth::token_ip_allowlist(None, Some(list))?),
    };

    let mut tx = db.begin().await?;
    let token = lock_owned_token(&mut tx, &authed.email, &token_prefix).await?;
    // System tokens' lifetimes and reach are the server's to manage (sessions are refreshed,
    // app and SDK tokens live as long as the open app, OAuth grants follow their refresh).
    if !windmill_common::auth::is_user_token(token.label.as_deref()) {
        return Err(Error::BadRequest(
            "only the expiration and allowed IPs of a token you created can be changed".to_string(),
        ));
    }

    use windmill_api_auth::token_ip_allowlist_oss::load_allowed_ips;
    let stored_ips = load_allowed_ips(token.allowed_ips.clone());
    let new_ips_text = match &requested_ips {
        None => token.allowed_ips.clone(),
        Some(ips) => ips.clone(),
    };
    let new_ips = load_allowed_ips(new_ips_text.clone());
    let widens_ips = requested_ips.is_some()
        && stored_ips
            .as_deref()
            .is_some_and(|old| !windmill_api_auth::ip_nets_within(old, new_ips.as_deref()));

    let (expiration, widens_expiration) = match req.expiration {
        None => (token.expiration, false),
        Some(requested) => {
            let widens = match (token.expiration, requested) {
                (None, _) => false,
                (Some(_), None) => true,
                (Some(old), Some(new)) => new > old,
            };
            let expiration = if widens {
                let capped = cap_token_expiration(
                    &db,
                    &authed.email,
                    token.workspace_id.as_deref(),
                    requested,
                )
                .await?;
                // As on create, only a session (or a token with `unbounded_mint_expiry`) gives a
                // token a life longer than its own. Refused rather than shortened: the caller's expiry may be earlier than
                // the stored one.
                let caller_expiry =
                    windmill_api_auth::minted_token_expiry_ceiling(&db, &authed, &caller_token)
                        .await?;
                if windmill_api_auth::expiry_within(capped, caller_expiry) != capped {
                    return Err(Error::BadRequest(
                        "a token cannot extend a token's expiration beyond its own".to_string(),
                    ));
                }
                capped
            } else {
                requested
            };
            (expiration, widens)
        }
    };

    if widens_ips || widens_expiration {
        windmill_api_auth::ensure_grant_within_caller(
            &authed,
            &windmill_api_auth::TokenGrant {
                scopes: token.scopes.as_deref(),
                super_admin: token.super_admin,
                admin: token.admin,
                allowed_ips: new_ips.as_deref(),
            },
        )?;
    }

    sqlx::query!(
        "UPDATE token SET expiration = $1, allowed_ips = $2::text[]::cidr[]
           WHERE token_hash = $3",
        expiration,
        new_ips_text.as_deref(),
        &token.token_hash,
    )
    .execute(&mut *tx)
    .await?;
    // Other API servers drop their cached identity, which carries the old list, on this
    // event; `invalidate_token_from_cache` below only reaches this process.
    sqlx::query!(
        "INSERT INTO notify_event (channel, payload) VALUES ('notify_token_invalidation', $1)",
        &token_prefix,
    )
    .execute(&mut *tx)
    .await?;
    if expiration != token.expiration {
        windmill_api_auth::reset_token_expiry_notification(
            &mut *tx,
            &token.token_hash,
            token.label.as_deref(),
            expiration,
        )
        .await?;
    }

    let j = |v: serde_json::Value| v.to_string();
    let changed: Vec<&str> = [
        req.expiration.is_some().then_some("expiration"),
        req.allowed_ips.is_some().then_some("allowed_ips"),
    ]
    .into_iter()
    .flatten()
    .collect();
    let mut params = vec![
        ("changed", j(serde_json::json!(changed))),
        ("expiration", j(serde_json::json!(expiration))),
        (
            "previous_expiration",
            j(serde_json::json!(token.expiration)),
        ),
        ("allowed_ips", j(serde_json::json!(new_ips_text))),
        (
            "previous_allowed_ips",
            j(serde_json::json!(token.allowed_ips)),
        ),
    ];
    // Shortened by `max_token_expiration_days`.
    if let Some(requested) = req.expiration.filter(|r| *r != expiration) {
        params.push(("requested_expiration", j(serde_json::json!(requested))));
    }
    audit_log(
        &mut *tx,
        &authed,
        "users.token.update_limits",
        ActionKind::Update,
        &"global",
        Some(&token_prefix),
        Some(windmill_api_auth::audit_params(&params)),
    )
    .await?;
    tx.commit().await?;

    windmill_api_auth::invalidate_token_from_cache(&token_prefix);

    Ok(format!("updated limits for token {token_prefix}"))
}

#[derive(Deserialize)]
struct UpdateTokenLabelRequest {
    label: Option<String>,
}

async fn update_token_label(
    Extension(db): Extension<DB>,
    authed: ApiAuthed,
    Path(token_prefix): Path<String>,
    Json(req): Json<UpdateTokenLabelRequest>,
) -> Result<String> {
    // The new label must not collide with a system-token namespace (see
    // `windmill_common::auth::is_user_token`): those labels are
    // load-bearing, and a user-set collision would orphan the token — hidden
    // from the UI (`isUserToken`) and rejected by the editability guard below —
    // while it still authenticates. (`is_user_token(None)` is true, so clearing
    // the label is allowed.)
    if !windmill_common::auth::is_user_token(req.label.as_deref()) {
        return Err(Error::BadRequest(
            "label collides with a reserved system-token namespace".to_string(),
        ));
    }

    // Matches the `token.label VARCHAR(1000)` column — reject overlong labels with
    // a 400 rather than letting Postgres raise a 500.
    const MAX_TOKEN_LABEL_LEN: usize = 1000;
    if req
        .label
        .as_deref()
        .is_some_and(|l| l.chars().count() > MAX_TOKEN_LABEL_LEN)
    {
        return Err(Error::BadRequest(format!(
            "label must be at most {MAX_TOKEN_LABEL_LEN} characters"
        )));
    }

    let mut tx = db.begin().await?;

    // Only user-created tokens may be relabeled — system tokens carry the
    // load-bearing labels described above. This SQL mirrors the canonical
    // `windmill_common::auth::is_user_token`; keep the two in sync (note the
    // case-insensitive `ephemeral` match).
    // `old` is the row as it stood before this statement, for the audit entry.
    let updated = sqlx::query!(
        "UPDATE token t SET label = $1
           FROM token old
          WHERE old.token_hash = t.token_hash
            AND t.email = $2 AND t.token_prefix = $3
            AND (t.label IS NULL OR (
                 t.label <> 'session'
                 AND t.label <> 'guest_session'
                 AND lower(t.label) NOT LIKE 'ephemeral%'
                 AND t.label <> 'debugger-token'
                 AND t.label NOT LIKE 'mcp-oauth-%'
                 AND NOT starts_with(t.label, 'embed_app:')
                 AND NOT starts_with(t.label, 'sdk_app:')
                 AND NOT starts_with(t.label, 'impersonation:')
                 AND NOT starts_with(t.label, 'cli-login:')
                 AND NOT starts_with(t.label, 'remote-deploy:')
             ))
          RETURNING t.token_prefix, old.label AS previous_label",
        req.label.as_deref(),
        &authed.email,
        &token_prefix,
    )
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(|| {
        Error::NotFound(format!(
            "token {token_prefix} not found, not owned by user, or not editable"
        ))
    })?;
    let prefix = updated.token_prefix;
    let previous_label = updated.previous_label.unwrap_or_default();

    audit_log(
        &mut *tx,
        &authed,
        "users.token.update_label",
        ActionKind::Update,
        &"global",
        Some(&prefix),
        Some(
            [
                ("label", req.label.as_deref().unwrap_or("")),
                ("previous_label", previous_label.as_str()),
            ]
            .into(),
        ),
    )
    .await?;

    tx.commit().await?;

    windmill_api_auth::invalidate_token_from_cache(&prefix);

    Ok(format!("updated label for token {prefix}"))
}

async fn leave_workspace(
    Extension(db): Extension<DB>,
    Path(w_id): Path<String>,
    authed: ApiAuthed,
) -> Result<String> {
    forbid_job_token_account_destruction(&authed)?;
    let mut tx = db.begin().await?;
    windmill_common::workspaces::remove_datatable_tenant_in_workspace(
        &mut tx,
        &w_id,
        &format!("u/{}", authed.username),
    )
    .await?;
    let left = sqlx::query!(
        "DELETE FROM usr WHERE workspace_id = $1 AND username = $2",
        &w_id,
        authed.username
    )
    .execute(&mut *tx)
    .await?
    .rows_affected();
    // A superadmin deploys from workspaces it is no member of; leaving none is no reason to drop
    // its connection.
    if left > 0 {
        sqlx::query!(
            "DELETE FROM remote_deploy_token WHERE email = $1 AND workspace_id = $2",
            &authed.email,
            &w_id
        )
        .execute(&mut *tx)
        .await?;
    }

    audit_log(
        &mut *tx,
        &authed,
        "users.leave_workspace",
        ActionKind::Delete,
        &w_id,
        None,
        None,
    )
    .await?;
    tx.commit().await?;

    Ok(format!("left workspace {w_id}"))
}

#[derive(Serialize)]
struct Runnable {
    workspace: String,
    endpoint_async: String,
    endpoint_sync: String,
    summary: String,
    description: String,
    schema: Option<serde_json::Value>,
    kind: String,
    path: String,
}

async fn get_all_runnables(
    Extension(db): Extension<UserDB>,
    authed: ApiAuthed,
    Tokened { token }: Tokened,
    ClientIp(client_ip): ClientIp,
    Extension(cache): Extension<Arc<windmill_api_auth::AuthCache>>,
) -> JsonResult<Vec<Runnable>> {
    let mut tx = db.clone().begin(&authed).await?;
    let mut runnables = Vec::new();
    let workspaces = sqlx::query_scalar!(
        "SELECT workspace.id as id FROM workspace, usr WHERE usr.workspace_id = workspace.id AND \
         usr.email = $1 AND deleted = false",
        authed.email
    )
    .fetch_all(&mut *tx)
    .await?;
    tx.commit().await?;

    for workspace in workspaces {
        let nauthed = cache
            .get_authed(Some(workspace.clone()), &token, client_ip)
            .await
            .ok_or_else(|| {
                Error::BadRequest(format!("not authorized to access workspace: {workspace}"))
            })?;
        let mut tx = db.clone().begin(&nauthed).await?;
        let flows = sqlx::query!(
            "SELECT flow.workspace_id as workspace, flow.path, summary, description, flow_version.schema
            FROM flow
            LEFT JOIN flow_version ON flow_version.id = flow.versions[array_upper(flow.versions, 1)]
            WHERE flow.workspace_id = $1",
            workspace
        )
        .fetch_all(&mut *tx)
        .await?;
        runnables.extend(
            flows
                .into_iter()
                .map(|f| Runnable {
                    workspace: f.workspace.clone(),
                    endpoint_async: format!("/w/{}/jobs/run/f/{}", &f.workspace, &f.path),
                    endpoint_sync: format!(
                        "/w/{}/jobs/run_wait_result/f/{}",
                        &f.workspace, &f.path
                    ),
                    summary: f.summary,
                    description: f.description,
                    schema: f.schema,
                    kind: "flow".to_string(),
                    path: f.path,
                })
                .collect::<Vec<_>>(),
        );
        let scripts = sqlx::query!(
        "SELECT workspace_id as workspace, path, summary, description, schema FROM script as o
         WHERE created_at = (select max(created_at) from script where o.path = path and workspace_id = $1 AND archived = false)
         AND workspace_id = $1 and archived = false", workspace
    )
    .fetch_all(&mut *tx)
    .await?;
        runnables.extend(
            scripts
                .into_iter()
                .map(|s| Runnable {
                    workspace: s.workspace.clone(),
                    endpoint_async: format!("/w/{}/jobs/run/p/{}", &s.workspace, &s.path),
                    endpoint_sync: format!(
                        "/w/{}/jobs/run_wait_result/p/{}",
                        &s.workspace, &s.path
                    ),
                    summary: s.summary,
                    description: s.description,
                    schema: s.schema,
                    kind: "script".to_string(),
                    path: s.path,
                })
                .collect::<Vec<_>>(),
        );
        tx.commit().await?;
    }
    Ok(Json(runnables))
}

//used by oauth
#[allow(dead_code)]
#[derive(Deserialize, Debug, Clone)]
pub struct LoginUserInfo {
    pub email: Option<String>,
    /// OIDC `email_verified` claim where the provider sends one.
    #[serde(default, deserialize_with = "deserialize_lenient_bool")]
    pub email_verified: Option<bool>,
    pub name: Option<String>,
    pub company: Option<String>,
    pub preferred_username: Option<String>,
    pub displayName: Option<String>,
}

/// Some providers (Cognito among them) send `email_verified` as the strings "true"/"false";
/// a strict bool would reject their whole userinfo document and break login.
fn deserialize_lenient_bool<'de, D: serde::Deserializer<'de>>(
    d: D,
) -> std::result::Result<Option<bool>, D::Error> {
    Ok(match Option::<serde_json::Value>::deserialize(d)? {
        Some(serde_json::Value::Bool(b)) => Some(b),
        Some(serde_json::Value::String(s)) => match s.trim().to_ascii_lowercase().as_str() {
            "true" => Some(true),
            "false" => Some(false),
            _ => None,
        },
        _ => None,
    })
}

#[cfg(test)]
mod login_user_info_tests {
    use super::LoginUserInfo;

    fn email_verified(json: &str) -> Option<bool> {
        serde_json::from_str::<LoginUserInfo>(json)
            .unwrap()
            .email_verified
    }

    #[test]
    fn email_verified_accepts_bool_and_stringified_bool() {
        assert_eq!(
            email_verified(r#"{"email":"a@b","email_verified":true}"#),
            Some(true)
        );
        assert_eq!(
            email_verified(r#"{"email":"a@b","email_verified":"true"}"#),
            Some(true)
        );
        assert_eq!(
            email_verified(r#"{"email":"a@b","email_verified":"false"}"#),
            Some(false)
        );
        assert_eq!(
            email_verified(r#"{"email":"a@b","email_verified":"maybe"}"#),
            None
        );
        assert_eq!(email_verified(r#"{"email":"a@b"}"#), None);
    }
}

#[derive(Serialize)]
struct InstanceUsernameInfo {
    username: String,
    workspace_usernames: Vec<WorkspaceUsernameInfo>,
}

#[derive(Serialize)]
struct WorkspaceUsernameInfo {
    workspace_id: String,
    username: String,
}
async fn get_instance_username_info(
    authed: ApiAuthed,
    Path(user_email): Path<String>,
    Extension(db): Extension<DB>,
) -> JsonResult<InstanceUsernameInfo> {
    require_super_admin(&db, &authed).await?;
    let mut tx = db.begin().await?;
    let username = sqlx::query_scalar!(
        "SELECT username FROM password WHERE email = $1",
        &user_email
    )
    .fetch_optional(&mut *tx)
    .await?;
    let instance_username = match not_found_if_none(username, "User", &user_email)? {
        Some(username) => username,
        None => generate_instance_wide_unique_username(&mut tx, &user_email).await?,
    };

    let workspace_usernames = sqlx::query_as!(
        WorkspaceUsernameInfo,
        "SELECT workspace_id, username FROM usr WHERE email = $1",
        &user_email
    )
    .fetch_all(&mut *tx)
    .await?;

    Ok(Json(InstanceUsernameInfo {
        username: instance_username,
        workspace_usernames: workspace_usernames,
    }))
}

async fn username_to_email(
    Path((w_id, username)): Path<(String, String)>,
    Extension(db): Extension<DB>,
) -> Result<String> {
    // Members only: this workspace-scoped endpoint has no superadmin/target gate,
    // so it must NOT use the `password` superadmin fallback — otherwise any
    // workspace-authenticated caller could turn a guessed derived username into a
    // non-member superadmin's email. Internal callers that legitimately need the
    // fallback (schedule/trigger/draft resolution) use `resolve_username_to_email`
    // directly and never return the email to an arbitrary caller.
    let email = sqlx::query_scalar!(
        "SELECT email FROM usr WHERE username = $1 AND workspace_id = $2",
        &username,
        &w_id
    )
    .fetch_optional(&db)
    .await?;

    let email = not_found_if_none(email, "user", username)?;

    Ok(email)
}

#[cfg(feature = "enterprise")]
#[derive(Serialize, Deserialize)]
struct ExportedGlobalUser {
    email: String,
    password_hash: Option<String>,
    login_type: String,
    super_admin: bool,
    verified: bool,
    name: Option<String>,
    company: Option<String>,
    first_time_user: bool,
    username: Option<String>,
}

#[cfg(feature = "enterprise")]
async fn export_global_users(
    Extension(db): Extension<DB>,
    authed: ApiAuthed,
    OptJobAuthed { job_id, .. }: OptJobAuthed,
) -> JsonResult<Vec<ExportedGlobalUser>> {
    require_super_admin(&db, &authed).await?;
    forbid_superadmin_job_token(&db, &authed.email, job_id).await?;
    let mut tx = db.begin().await?;
    let users = sqlx::query_as!(
        ExportedGlobalUser,
        "SELECT email, password_hash, login_type, super_admin, verified, name, company, first_time_user, username FROM password"
    )
    .fetch_all(&mut *tx)
    .await?;

    audit_log(
        &mut *tx,
        &authed,
        "users.export_export",
        ActionKind::Execute,
        "global",
        None,
        None,
    )
    .await?;

    tx.commit().await?;

    Ok(Json(users))
}

#[cfg(not(feature = "enterprise"))]
async fn export_global_users() -> JsonResult<String> {
    Err(Error::BadRequest(
        "This feature is only available in the enterprise version".to_string(),
    ))
}

#[cfg(feature = "enterprise")]
async fn overwrite_global_users(
    Extension(db): Extension<DB>,
    authed: ApiAuthed,
    OptJobAuthed { job_id, .. }: OptJobAuthed,
    Json(users): Json<Vec<ExportedGlobalUser>>,
) -> Result<String> {
    require_super_admin(&db, &authed).await?;
    forbid_superadmin_job_token(&db, &authed.email, job_id).await?;
    let mut tx = db.begin().await?;
    // Replaces the account table, so — unlike the paths that remove one account — it deliberately
    // does not call `delete_drafts_of_email`: the addresses are about to be reinstated, and
    // dropping every draft on the instance to restore accounts would be pure collateral.
    // The export leaves TOTP secrets out, since its files end up in git. A second factor is
    // kept for every account the overwrite reinstates, rather than silently switched off.
    // Read by the DELETE itself: a separate snapshot would miss an enrollment committing
    // between the two and then delete it. The secrets are under the `admins` key: its row lock
    // keeps a rotation from re-encrypting while the restored rows are not visible to it.
    sqlx::query!(
        "SELECT 1 AS \"one!\" FROM workspace_key
         WHERE workspace_id = 'admins' AND kind = 'cloud' FOR UPDATE"
    )
    .fetch_optional(&mut *tx)
    .await?;
    let totp = sqlx::query!(
        "DELETE FROM password RETURNING email, totp_secret, totp_last_step, totp_recovery_codes"
    )
    .fetch_all(&mut *tx)
    .await?;
    for user in users {
        sqlx::query!(
            "INSERT INTO password(email, password_hash, login_type, super_admin, verified, name, company, first_time_user, username)
            VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)",
            user.email,
            user.password_hash,
            user.login_type,
            user.super_admin,
            user.verified,
            user.name,
            user.company,
            user.first_time_user,
            user.username
        )
        .execute(&mut *tx)
        .await?;
    }
    for t in totp.into_iter().filter(|t| t.totp_secret.is_some()) {
        sqlx::query!(
            "UPDATE password SET totp_secret = $2, totp_last_step = $3, totp_recovery_codes = $4
             WHERE email = $1",
            t.email,
            t.totp_secret,
            t.totp_last_step,
            t.totp_recovery_codes.as_deref()
        )
        .execute(&mut *tx)
        .await?;
    }
    audit_log(
        &mut *tx,
        &authed,
        "users.import_global",
        ActionKind::Create,
        "global",
        None,
        None,
    )
    .await?;
    tx.commit().await?;
    Ok("loaded global users".to_string())
}

#[cfg(not(feature = "enterprise"))]
async fn overwrite_global_users() -> JsonResult<String> {
    Err(Error::BadRequest(
        "This feature is only available in the enterprise version".to_string(),
    ))
}

// NOTE: rename_user, update_username_in_workpsace, and RenameUser
// are in windmill-api (depend on EE secret_backend_ext)

#[derive(Deserialize)]
pub struct RequestPasswordReset {
    pub email: String,
}

#[derive(Deserialize)]
pub struct ResetPassword {
    pub token: String,
    pub new_password: String,
}

#[derive(Serialize)]
pub struct PasswordResetResponse {
    pub message: String,
}

// Password Reset Functions

/// Check if SMTP is configured
async fn is_smtp_configured(Extension(db): Extension<DB>) -> JsonResult<bool> {
    let smtp = windmill_common::server::load_smtp_config(&db).await?;
    Ok(Json(smtp.is_some()))
}

/// Check if password login is disabled (instance-wide)
async fn is_password_login_disabled() -> JsonResult<bool> {
    Ok(Json(
        windmill_common::global_settings::DISABLE_PASSWORD_LOGIN
            .load(std::sync::atomic::Ordering::Relaxed),
    ))
}

#[derive(Serialize)]
struct SignupStatus {
    disabled: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    message: Option<String>,
}

async fn signup_status(Extension(db): Extension<DB>) -> JsonResult<SignupStatus> {
    let message = windmill_common::global_settings::signups_disabled_message(&db).await?;
    Ok(Json(SignupStatus { disabled: message.is_some(), message }))
}

/// Seconds during which an account that was just sent a reset link is sent no other, so a
/// stranger can neither flood its inbox nor keep voiding the link it just received.
static PASSWORD_RESET_EMAIL_COOLDOWN_SECS: LazyLock<i64> = LazyLock::new(|| {
    std::env::var("PASSWORD_RESET_EMAIL_COOLDOWN_SECS")
        .ok()
        .and_then(|v| v.trim().parse().ok())
        .unwrap_or(300)
});

/// Request a password reset email
async fn request_password_reset(
    ClientIp(client_ip): ClientIp,
    Extension(db): Extension<DB>,
    Json(req): Json<RequestPasswordReset>,
) -> Result<Json<PasswordResetResponse>> {
    if windmill_common::global_settings::DISABLE_PASSWORD_LOGIN
        .load(std::sync::atomic::Ordering::Relaxed)
    {
        return Err(Error::BadRequest(
            "Password login is disabled on this instance".to_string(),
        ));
    }

    windmill_common::auth_rate_limit::check(
        windmill_common::auth_rate_limit::AuthLimit::PasswordResetRequest,
        client_ip,
    )?;

    let email = req.email.to_lowercase();

    let smtp = windmill_common::server::load_smtp_config(&db).await?;
    let smtp = smtp.ok_or_else(|| {
        Error::BadRequest("SMTP is not configured. Password reset is not available.".to_string())
    })?;

    // Nothing the reply carries or how long it takes may depend on the account: everything
    // that looks at it runs after the reply.
    tokio::spawn(async move {
        if let Err(e) = send_password_reset(&db, &email, smtp).await {
            tracing::error!("Failed to process password reset request for {email}: {e:#}");
        }
    });

    Ok(Json(PasswordResetResponse {
        message: "If an account with that email exists, a password reset link has been sent."
            .to_string(),
    }))
}

/// Issues a reset link to a password account and mails it, unless one was issued within the
/// cooldown. The account's `password` row is locked while deciding, so concurrent requests on
/// any server issue one link.
async fn send_password_reset(
    db: &DB,
    email: &str,
    smtp: windmill_common::server::Smtp,
) -> Result<()> {
    let mut tx = db.begin().await?;
    let is_password_account = sqlx::query_scalar!(
        "SELECT 1 FROM password WHERE email = $1 AND login_type = 'password' FOR NO KEY UPDATE",
        email
    )
    .fetch_optional(&mut *tx)
    .await?
    .is_some();
    if !is_password_account {
        return Ok(());
    }

    // A link expires an hour after it is issued, so a link issued within the cooldown expires
    // more than an hour minus the cooldown from now.
    let recently_sent = sqlx::query_scalar!(
        "SELECT EXISTS(SELECT 1 FROM magic_link WHERE email = $1 \
         AND expiration > NOW() + INTERVAL '1 hour' - make_interval(secs => $2))",
        email,
        *PASSWORD_RESET_EMAIL_COOLDOWN_SECS as f64
    )
    .fetch_one(&mut *tx)
    .await?
    .unwrap_or(false);
    if recently_sent {
        tracing::info!("Password reset for {email} not sent: one was sent within the cooldown");
        return Ok(());
    }

    let token = rd_string(32);
    sqlx::query!("DELETE FROM magic_link WHERE email = $1", email)
        .execute(&mut *tx)
        .await?;
    sqlx::query!(
        "INSERT INTO magic_link (email, token, expiration) VALUES ($1, $2, NOW() + INTERVAL '1 hour')",
        email,
        &token
    )
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;

    let base_url = (**BASE_URL.load()).clone();
    let base_url = if base_url.is_empty() {
        std::env::var("BASE_URL").unwrap_or_else(|_| "http://localhost".to_string())
    } else {
        base_url
    };
    let reset_link = format!("{}/user/reset-password?token={}", base_url, token);
    let subject = "Windmill Password Reset";
    let content = format!(
        "You have requested a password reset for your Windmill account.\n\n\
        Click the link below to reset your password:\n\
        {}\n\n\
        This link will expire in 1 hour.\n\n\
        If you did not request this password reset, you can safely ignore this email.",
        reset_link
    );
    let sent = windmill_common::email_oss::send_email_plain_text(
        subject,
        &content,
        vec![email.to_string()],
        smtp,
        Some(Duration::from_secs(10)),
    )
    .await;
    if sent.is_err() {
        // A link that never arrived must not hold the cooldown against a retry.
        sqlx::query!(
            "DELETE FROM magic_link WHERE email = $1 AND token = $2",
            email,
            &token
        )
        .execute(db)
        .await?;
    }
    sent
}

// NOTE: reset_password is in windmill-api (depends on users_oss::hash_password EE dispatch)

#[cfg(test)]
mod tests {
    use super::*;

    /// Stored hashes outlive the hashing crate: every instance still holds hashes minted by
    /// older argon2 releases, and an upgrade that stopped reading them locks their users out.
    #[test]
    fn verifies_a_hash_minted_by_an_older_argon2() {
        // The seeded admin hash from migration 20220508150023, m=4096,t=3,p=1.
        let seeded = "$argon2id$v=19$m=4096,t=3,p=1$oLJo/lPn/gezXCuFOEyaNw$i0T2tCkw3xUFsrBIKZwr8jVNHlIfoxQe+HfDnLtd12I";

        assert!(Argon2::default()
            .verify_password(b"changeme", seeded)
            .is_ok());
        assert!(Argon2::default()
            .verify_password(b"not-the-password", seeded)
            .is_err());
    }
}
