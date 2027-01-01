use std::{
    borrow::Cow,
    collections::{BTreeMap, BTreeSet, HashMap},
    sync::Arc,
};

/*
 * Author: Ruben Fiszel
 * Copyright: Windmill Labs, Inc 2022
 * This file and its contents are licensed under the AGPLv3 License.
 * Please see the included NOTICE for copyright information and
 * LICENSE-AGPL for a copy of the license.
 */
#[cfg(all(feature = "parquet", not(feature = "enterprise")))]
use crate::job_helpers_oss::{
    bump_storage_usage, ce_upload_budget, reject_reserved_volume_key,
    spawn_storage_usage_recount_floored,
};
use crate::{
    app_icon::{
        check_stored_image, get_app_icon, icon_columns, AppIcon, IconImage, WHOLE_ICON_SQL,
    },
    apps_raw_bundle,
    auth::{get_end_user_email, AuthCache, OptTokened},
    db::{ApiAuthed, DB},
    jobs::RunJobQuery,
    users::{require_owner_of_path, require_path_read_access_for_preview, OptAuthed},
    utils::{build_scope_path_predicate, check_scopes},
    webhook_util::{WebhookMessage, WebhookShared},
    HTTP_CLIENT,
};
#[cfg(feature = "parquet")]
use crate::{
    job_helpers_oss::{
        download_s3_file_internal, get_large_file_storage, get_random_file_name, get_s3_resource,
        get_workspace_s3_resource_and_check_paths, upload_file_from_req, DownloadFileQuery,
        LoadCountQuery, LoadFileMetadataQuery, LoadFilePreviewQuery, LoadPreviewQuery,
    },
    users::fetch_api_authed_from_permissioned_as,
};
use axum::response::Response;
use axum::{
    body::Body,
    extract::{Extension, Json, Multipart, Path, Query},
    response::IntoResponse,
    routing::{delete, get, post},
    Router,
};
use hyper::StatusCode;
#[cfg(feature = "parquet")]
use itertools::Itertools;
use lazy_static::lazy_static;
use magic_crypt::MagicCryptTrait;
#[cfg(feature = "parquet")]
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{json, value::RawValue};
use sha2::{Digest, Sha256};
use sql_builder::{bind::Bind, SqlBuilder};
use sqlx::{types::Uuid, FromRow};
use std::str;
use windmill_audit::audit_oss::{audit_log, AuditAuthorable};
use windmill_audit::ActionKind;
#[cfg(feature = "parquet")]
use windmill_common::db::DbWithOptAuthed;
use windmill_common::roles::{caller_capabilities, AuthorLevel};
use windmill_common::{
    apps::{
        app_value_has_inline_script, app_value_runnable_paths, AppRunnableKind, AppScriptId,
        ListAppQuery, APP_WORKSPACED_ROUTE,
    },
    auth::{APP_EMBED_TOKEN_LABEL_PREFIX, RAW_APP_SDK_TOKEN_LABEL_PREFIX, TOKEN_PREFIX_LEN},
    cache,
    db::{UserDB, UserDbWithAuthed},
    error::{to_anyhow, Error, JsonResult, Result},
    jobs::{
        normalize_nul_in_args, resolve_delete_after_secs, runnable_ref_to_payload_with_rls,
        sanitize_untrusted_args, schedule_job_deletion, JobPayload, JobTriggerKind, RawCode,
        RunOrigin,
    },
    runnable_ref::RunnableRef,
    scripts::{ScriptHash, ScriptLang},
    triggers::TriggerMetadata,
    user_drafts::{overlay_or_draft_only, DraftUserRef, UserDraftItemKind, WithDraftOverlay},
    users::username_to_permissioned_as,
    utils::{
        check_proper_path, http_get_from_hub, not_found_if_none, paginate, paginate_optional,
        query_elems_from_hub, require_admin, strip_json_nul, Pagination, RunnableKind, StripPath,
    },
    variables::{
        build_crypt, build_crypt_with_key_suffix, encrypt, omit_untrusted_interpolation,
        try_build_crypt,
    },
    worker::{to_raw_value, CLOUD_HOSTED},
    workspaces::{
        check_deploy_rules, check_operator_can_build, check_role_can_run, check_user_against_rule,
        operator_builder_rights, BuilderKind, ProtectionRuleKind, RuleCheckResult,
    },
    HUB_BASE_URL,
};
#[cfg(feature = "parquet")]
use windmill_object_store::object_store_reexports::{Attribute, Attributes};

use windmill_api_auth::{
    create_token_internal, ensure_scopes_within_caller, forbid_elevated_job_token, NewToken,
    OptJobAuthed,
};
use windmill_git_sync::{handle_deployment_metadata, DeployedObject};
use windmill_queue::{push, PushArgs, PushArgsOwned, PushIsolationLevel};

#[cfg(feature = "parquet")]
use hmac::Mac;
#[cfg(feature = "parquet")]
use windmill_common::{jwt, oauth2::HmacSha256, variables::get_workspace_key};
#[cfg(feature = "parquet")]
use windmill_types::s3::{S3Object, S3Permission};

pub fn workspaced_service(raw_app_body_limit: usize) -> Router {
    Router::new()
        .route("/list", get(list_apps))
        .route("/list_search", get(list_search_apps))
        .route("/get/p/{*path}", get(get_app))
        .route("/embed_token/p/{*path}", get(get_app_embed_token_for_path))
        .route("/editor_trust/p/{*path}", get(get_app_editor_trust))
        .route(
            "/run_approval/p/{*path}",
            get(get_app_run_approval).post(approve_app_run),
        )
        .route("/preview_sdk_token", post(mint_preview_sdk_token))
        .route("/get/lite/{*path}", get(get_app_lite))
        .route("/icon/{*path}", get(get_app_icon))
        .route("/secret_of/{*path}", get(get_secret_id))
        .route(
            "/secret_of_latest_version/{*path}",
            get(get_latest_version_secret_id),
        )
        .route("/get/v/{*id}", get(get_app_by_id))
        .route("/get_data/v/{*id}", get(get_raw_app_data))
        .route("/exists/{*path}", get(exists_app))
        .route("/update/{*path}", post(update_app))
        .route(
            "/update_raw/{*path}",
            post(update_app_raw).layer(axum::extract::DefaultBodyLimit::max(raw_app_body_limit)),
        )
        .route(
            "/create_raw_source",
            post(create_app_raw_source)
                .layer(axum::extract::DefaultBodyLimit::max(raw_app_body_limit)),
        )
        .route(
            "/update_raw_source/{*path}",
            post(update_app_raw_source)
                .layer(axum::extract::DefaultBodyLimit::max(raw_app_body_limit)),
        )
        .route("/delete/{*path}", delete(delete_app))
        .route("/create", post(create_app))
        .route(
            "/create_raw",
            post(create_app_raw).layer(axum::extract::DefaultBodyLimit::max(raw_app_body_limit)),
        )
        .route("/history/p/{*path}", get(get_app_history))
        .route("/get_latest_version/{*path}", get(get_latest_version))
        .route(
            "/history_update/a/{id}/v/{version}",
            post(update_app_history),
        )
        .route(
            "/list_paths_from_workspace_runnable/{runnable_kind}/{*path}",
            get(list_paths_from_workspace_runnable),
        )
        .route(
            "/custom_path_exists/{*custom_path}",
            get(custom_path_exists),
        )
        .route("/sign_s3_objects", post(sign_s3_objects))
}

pub fn unauthed_service() -> Router {
    Router::new()
        .route("/execute_component/{*path}", post(execute_component))
        .route("/upload_s3_file/{*path}", post(upload_s3_file_from_app))
        .route("/delete_s3_file", delete(delete_s3_file_from_app))
        .route("/download_s3_file/{*path}", get(download_s3_file_from_app))
        .route(
            "/download_s3_parquet_file_as_csv/{*path}",
            get(app_download_s3_parquet_file_as_csv),
        )
        .route("/load_file_metadata/{*path}", get(app_load_file_metadata))
        .route("/load_file_preview/{*path}", get(app_load_file_preview))
        .route("/load_table_count/{*path}", get(app_load_table_count))
        .route(
            "/load_parquet_preview/{*path}",
            get(app_load_parquet_preview),
        )
        .route("/load_csv_preview/{*path}", get(app_load_csv_preview))
        .route("/public_app/{secret}", get(get_public_app_by_secret))
        .route("/guest_entry/{secret}", get(get_guest_entry))
        .route("/embed_token/{secret}", get(get_app_embed_token))
        .route("/public_resource/{*path}", get(get_public_resource))
        .route("/get_data/v/{*id}", get(get_raw_app_data))
}
pub fn global_service() -> Router {
    Router::new()
        .route("/hub/list", get(list_hub_apps))
        .route("/hub/get/{id}", get(get_hub_app_by_id))
        .route("/hub/get_raw/{id}", get(get_hub_raw_app_by_id))
}

#[derive(FromRow, Deserialize, Serialize)]
pub struct ListableApp {
    pub id: i64,
    pub workspace_id: String,
    pub path: String,
    pub summary: String,
    pub version: i64,
    pub extra_perms: serde_json::Value,
    pub execution_mode: String,
    pub starred: bool,
    pub edited_at: Option<chrono::DateTime<chrono::Utc>>,
    /// `Some(true)` only on rows synthesised from the `draft` table; `None` for
    /// deployed rows. See ListableScript in windmill-types/src/scripts.rs.
    #[sqlx(default)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub draft_only: Option<bool>,
    #[sqlx(default)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub deployment_msg: Option<String>,
    #[serde(skip_serializing_if = "is_false")]
    pub raw_app: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub labels: Option<Vec<String>>,
    /// An image icon comes as its hash only; the image is at `/apps/icon/{path}`.
    #[sqlx(default)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub icon: Option<serde_json::Value>,
    /// True when the authed user has a draft for this app (draft-only or layered
    /// over the deployed row). See ListableScript in windmill-types/src/scripts.rs.
    #[serde(default, skip_serializing_if = "is_false")]
    pub is_draft: bool,
    /// User-typed staged path from the draft JSON's `draft_path`; `None` = unchanged.
    /// See ListableScript in windmill-types/src/scripts.rs.
    #[sqlx(default)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub draft_path: Option<String>,
    /// Per-path draft owners driving the home-page avatar circles.
    /// See ListableScript in windmill-types/src/scripts.rs.
    #[sqlx(default)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub draft_users: Option<sqlx::types::Json<Vec<windmill_types::user_drafts::DraftUserRef>>>,
    /// Labels inherited from the parent folder, computed at read time.
    #[sqlx(default)]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inherited_labels: Option<Vec<String>>,
}

fn is_false(b: &bool) -> bool {
    !b
}

// #[derive(FromRow, Serialize, Deserialize)]
// pub struct AppVersion {
//     pub id: i64,
//     pub app_id: Uuid,
//     pub value: sqlx::types::Json<Box<RawValue>>,
//     pub created_by: String,
//     pub created_at: chrono::DateTime<chrono::Utc>,
// }

#[derive(Debug, Serialize, Deserialize, FromRow)]
pub struct AppWithLastVersion {
    pub id: i64,
    pub path: String,
    pub summary: String,
    pub policy: sqlx::types::Json<Box<RawValue>>,
    pub versions: Vec<i64>,
    pub value: sqlx::types::Json<Box<RawValue>>,
    pub created_by: String,
    pub created_at: chrono::DateTime<chrono::Utc>,
    pub extra_perms: Option<serde_json::Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub custom_path: Option<String>,
    pub raw_app: bool,
    #[sqlx(skip)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bundle_secret: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub labels: Option<Vec<String>>,
    /// Whole, image included, where the query reads it so; the lite read and the app list carry
    /// an image's hash only.
    #[sqlx(default)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub icon: Option<serde_json::Value>,
    /// The app was not isolated when new apps started running isolated, so its deployer may
    /// turn isolation on and off.
    /// Read by `get_app` and `get_app_lite` only; elsewhere it reads as `false`.
    #[sqlx(default)]
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub sandbox_optional: bool,
}

#[derive(Serialize, FromRow)]
pub struct AppWithLastVersionAndStarred {
    #[sqlx(flatten)]
    #[serde(flatten)]
    pub app: AppWithLastVersion,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub starred: Option<bool>,
}

#[derive(Serialize)]
pub struct AppHistory {
    pub app_id: i64,
    pub version: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub deployment_msg: Option<String>,
    /// Who deployed this version, and when — the diff's version picker names them so
    /// a reader can tell their own deploys from a teammate's.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub created_by: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub created_at: Option<chrono::DateTime<chrono::Utc>>,
}

#[derive(Deserialize)]
pub struct AppHistoryUpdate {
    pub deployment_msg: Option<String>,
}

pub type StaticFields = HashMap<String, Box<RawValue>>;
pub type OneOfFields = HashMap<String, Vec<Box<RawValue>>>;
pub type AllowUserResources = Vec<String>;

#[derive(Serialize, Deserialize, Debug, PartialEq, Copy, Clone, Default)]
#[serde(rename_all = "lowercase")]
pub enum ExecutionMode {
    Anonymous,
    /// Login required, workspace membership not: anyone the instance's identity
    /// provider authenticates may open the app, and the runnables execute as the
    /// publisher exactly as in [`ExecutionMode::Publisher`]. Such a viewer holds a
    /// guest session: an identity with no account at all (no `password` row, no `usr`
    /// row anywhere), which is what keeps it off every row-based seat counter; what a
    /// guest costs instead is the allowance in `windmill_common::workspaces`. Widening
    /// an app into it is gated by `RestrictGuestAppDeployment`.
    Guest,
    /// Default for a policy that omits `execution_mode`. It MUST stay a mode
    /// that requires an authenticated viewer: an omitted field must never be
    /// able to publish an app anonymously (publicly executable).
    #[default]
    Publisher,
    Viewer,
}

impl ExecutionMode {
    /// The serialized form, matching this enum's `rename_all = "lowercase"`.
    pub fn as_str(&self) -> &'static str {
        match self {
            ExecutionMode::Anonymous => "anonymous",
            ExecutionMode::Guest => "guest",
            ExecutionMode::Publisher => "publisher",
            ExecutionMode::Viewer => "viewer",
        }
    }
}

/// The protection rule gating a *transition into* `mode`, if any. Anonymous and
/// guest each widen who may open an app past the workspace's own members, so each
/// carries its own rule; the two member-only modes are ungated.
fn deployment_rule_for_mode(mode: ExecutionMode) -> Option<ProtectionRuleKind> {
    match mode {
        ExecutionMode::Anonymous => Some(ProtectionRuleKind::RestrictAnonymousAppDeployment),
        ExecutionMode::Guest => Some(ProtectionRuleKind::RestrictGuestAppDeployment),
        ExecutionMode::Publisher | ExecutionMode::Viewer => None,
    }
}

/// A guest session is scoped to its app by path, so an app whose path the scope
/// grammar cannot hold as one literal (`is_scope_literal_path`) can never admit a
/// guest; refuse the mode at deploy time rather than advertise an app nobody enters.
/// `path` is where the app ends up: on a rename, the destination.
fn refuse_unscopable_guest_app(path: &str, mode: ExecutionMode) -> Result<()> {
    if matches!(mode, ExecutionMode::Guest) && !windmill_common::auth::is_scope_literal_path(path) {
        return Err(Error::BadRequest(format!(
            "app {path} cannot be set to Guests: a path with `:`, `,` or `*`, or a leading `/`, \
             cannot be scoped"
        )));
    }
    Ok(())
}

/// Refuse *widening* an app into guests where the deployment has none
/// (`instance_supports_guests`). Only the transition is refused, like the protection
/// rule below it: an app already stored in the mode — deployed before the instance
/// became a cloud one, or pushed by git-sync — keeps deploying, and keeps being inert,
/// since every guest gate refuses it anyway. `deployed_mode` is what the app is stored
/// as, `None` when it is being created.
fn refuse_guest_mode_where_unavailable(
    path: &str,
    mode: ExecutionMode,
    deployed_mode: Option<ExecutionMode>,
) -> Result<()> {
    if !matches!(mode, ExecutionMode::Guest)
        || deployed_mode == Some(ExecutionMode::Guest)
        || windmill_common::workspaces::instance_supports_guests()
    {
        return Ok(());
    }
    Err(Error::BadRequest(format!(
        "app {path} cannot be set to Guests: {}",
        windmill_common::workspaces::GUESTS_UNAVAILABLE_MESSAGE
    )))
}

/// Whether this workspace may deploy apps that stay public (`Anonymous`). On the
/// cloud that takes a paid plan, resolved through the fork/dev root; no workspace
/// admin can lift it, unlike `RestrictAnonymousAppDeployment`. Every deploy that
/// leaves an app public is refused, not only the transition into it, so a free
/// workspace's existing public apps stay frozen until it upgrades.
async fn public_apps_allowed(db: &DB, w_id: &str) -> Result<bool> {
    windmill_common::workspaces::paid_features_allowed(db, w_id).await
}

fn public_app_requires_plan(path: &str) -> Error {
    Error::BadRequest(format!(
        "app {path} is public (accessible without login), which requires a paid plan on \
         Windmill Cloud. Upgrade this workspace in Workspace Settings > Premium plans to publish \
         or update public apps, or change who can open the app."
    ))
}

/// Gate a viewer on the app's `execution_mode`, as far as can be decided without an
/// ACL probe. `Ok(true)` means already authorized — anonymous admits anyone, guest
/// admits anyone signed in; `Ok(false)` means the caller is a member and still owes
/// the read-access check its caller performs.
///
/// A guest is authorized by its token's scope and never by an ACL probe: it holds no
/// `usr` row, so RLS finds nothing for it and every guest would read as having no
/// access. That scope is also what keeps a guest session to the one app it was minted
/// for, even though the mode itself admits anyone signed in. The no-account rule is not
/// checked here: `AuthCache` enforces it for every guest request.
pub fn authorize_non_member_viewer(
    mode: ExecutionMode,
    app_path: &str,
    opt_authed: &Option<ApiAuthed>,
) -> Result<bool> {
    if matches!(mode, ExecutionMode::Anonymous) {
        return Ok(true);
    }
    let Some(authed) = opt_authed.as_ref() else {
        return Err(Error::NotAuthorized(
            "App visibility does not allow public access and you are not logged in".to_string(),
        ));
    };
    let is_guest = windmill_api_auth::scopes::has_guest_sentinel(authed.scopes.as_deref());
    if matches!(mode, ExecutionMode::Guest) {
        if is_guest {
            check_scopes(authed, || format!("apps:read:{}", app_path))?;
        }
        return Ok(true);
    }
    if is_guest {
        return Err(Error::PermissionDenied(format!(
            "app {app_path} is not open to guests"
        )));
    }
    Ok(false)
}

/// Confines a guest to its app once the app's mode is known; a no-op for every other
/// caller. An anonymous app is open to anyone, so the guest stays the caller there,
/// as itself: the run and the reads that follow it (job results, S3 provenance) must
/// carry one identity. Anywhere else a mismatch is refused.
fn guest_caller_for_mode(
    opt_authed: Option<ApiAuthed>,
    mode: ExecutionMode,
    app_path: &str,
) -> Result<Option<ApiAuthed>> {
    let Some(authed) = opt_authed.as_ref() else {
        // Members run and read their anonymous apps from the workspace's own pages; a caller
        // with no identity is the app's public page.
        crate::public_app_layer::refuse_anonymous_app_off_public_domain(matches!(
            mode,
            ExecutionMode::Anonymous
        ))?;
        return Ok(None);
    };
    if !windmill_api_auth::scopes::has_guest_sentinel(authed.scopes.as_deref())
        || matches!(mode, ExecutionMode::Anonymous)
    {
        return Ok(opt_authed);
    }
    check_scopes(authed, || format!("apps:run:{app_path}"))
        .or_else(|_| check_scopes(authed, || format!("apps:read:{app_path}")))?;
    Ok(opt_authed)
}

/// [`authorize_non_member_viewer`] plus the member read-access probe, for the
/// entry points that address an app by id.
async fn authorize_app_viewer(
    mode: ExecutionMode,
    app_path: &str,
    app_id: i64,
    w_id: &str,
    user_db: &UserDB,
    opt_authed: &Option<ApiAuthed>,
) -> Result<()> {
    if authorize_non_member_viewer(mode, app_path, opt_authed)? {
        return Ok(());
    }
    let authed = opt_authed
        .as_ref()
        .ok_or_else(|| Error::internal_err("authorize_app_viewer: unauthenticated".to_string()))?;
    let mut tx = user_db.clone().begin(authed).await?;
    let is_visible = sqlx::query_scalar!(
        "SELECT EXISTS(SELECT 1 FROM app WHERE id = $1 AND workspace_id = $2)",
        app_id,
        w_id
    )
    .fetch_one(&mut *tx)
    .await?;
    tx.commit().await?;
    if !is_visible.unwrap_or(false) {
        return Err(Error::NotAuthorized(
            "App visibility does not allow public access and you are logged in but you have no read-access to that app".to_string(),
        ));
    }
    Ok(())
}

#[derive(Serialize, Deserialize, Debug, Clone, Default)]
pub struct PolicyTriggerableInputs {
    static_inputs: StaticFields,
    one_of_inputs: OneOfFields,
    #[serde(default)]
    allow_user_resources: AllowUserResources,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    delete_after_secs: Option<i32>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    sensitive_inputs: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    tag: Option<String>,
    /// The runnable reads data as the app's viewer rather than as the app's identity: data table
    /// connections that name no role, and object storage advanced permission rules. Honored for
    /// inline runnables only: their code is deployed with the app, so it is the publisher who
    /// chose to read with the viewer's rights.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    viewer_data_access: bool,
    /// The script version a `script/<path>` runnable runs, as a flow step's `hash` pins it.
    /// A run refuses a hash that is not a version of that path.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    hash: Option<ScriptHash>,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct S3Input {
    allowed_resources: Vec<String>,
    allow_user_resources: bool,
    allow_workspace_resource: bool,
    file_key_regex: String,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct S3Key {
    s3_path: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    storage: Option<String>,
}

#[derive(Serialize, Deserialize, Debug, Clone, Default)]
pub struct Policy {
    pub on_behalf_of: Option<String>,
    /// The address `on_behalf_of` resolves to. Every write stores what the principal resolves
    /// to, so it is not taken from the request except when a client names only the address —
    /// which is how a cross-workspace deploy carries an identity — and it is rejected when the
    /// two disagree. Optional: a policy without it executes by deriving from the principal, so
    /// removing it is a change of default rather than of behavior — see
    /// `docs/app-policy-email-removal.md`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub on_behalf_of_email: Option<String>,
    //paths:
    // - script/<path>
    // - flow/<path>
    // - rawscript/<sha256>
    #[serde(skip_serializing_if = "Option::is_none")]
    pub triggerables: Option<HashMap<String, StaticFields>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub triggerables_v2: Option<HashMap<String, PolicyTriggerableInputs>>,
    /// `None` when the policy states no mode, which the OpenAPI schema (and so
    /// the MCP tools generated from it) allows. Create resolves that to
    /// [`ExecutionMode::default`]; update keeps the deployed app's mode, so a
    /// partial policy cannot silently re-permission an app. Read the effective
    /// mode with [`Policy::execution_mode`], never this field.
    #[serde(default, rename = "execution_mode")]
    stated_execution_mode: Option<ExecutionMode>,
    pub s3_inputs: Option<Vec<S3Input>>,
    pub allowed_s3_keys: Option<Vec<S3Key>>,
    // Sandbox isolation. When true or absent the app is isolated from each viewer's
    // Windmill session: low-code renders in an opaque-origin iframe with a scoped embed
    // token, raw renders its bundle in an opaque iframe. Only `false` runs the app
    // same-origin with the viewer's full session, and only an app with
    // `app.sandbox_optional` may store it (`require_isolation_unless_optional`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sandbox: Option<bool>,
    /// Raw apps: scopes a viewer may mint a token for, so the bundle's
    /// `windmill-client` calls run as them. Subset of
    /// `FRONTEND_SDK_ALLOWED_SCOPES`; absent means no credential (the default).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub frontend_sdk_scopes: Option<Vec<String>>,
}

impl Policy {
    /// The mode this policy runs under. A policy that states none resolves to
    /// [`ExecutionMode::default`], never to `anonymous`, so an app can only be
    /// publicly executable because someone said so.
    pub fn execution_mode(&self) -> ExecutionMode {
        self.stated_execution_mode.unwrap_or_default()
    }

    /// What the policy states, or `None` for "not stated". Only the write paths
    /// need this: everything else wants [`Policy::execution_mode`].
    fn stated_execution_mode(&self) -> Option<ExecutionMode> {
        self.stated_execution_mode
    }

    pub fn set_execution_mode(&mut self, execution_mode: ExecutionMode) {
        self.stated_execution_mode = Some(execution_mode);
    }
}

#[derive(Deserialize)]
pub struct CreateApp {
    pub path: String,
    pub summary: String,
    pub value: sqlx::types::Json<Box<RawValue>>,
    pub policy: Policy,
    pub deployment_message: Option<String>,
    pub custom_path: Option<String>,
    pub preserve_on_behalf_of: Option<bool>,
    #[serde(default)]
    pub labels: Option<Vec<String>>,
    #[serde(default)]
    pub icon: Option<AppIcon>,
    /// Caller-intent flag (set by the CLI / git sync): when true, deploying
    /// this app must NOT delete an existing user draft at the same path.
    /// Transient — never persisted.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub skip_draft_deletion: Option<bool>,
}

/// What a deploy of an existing app answers with. `version` is the one this call wrote,
/// which is what an editor pins as the fork base of the draft it starts next: reading the
/// head back afterwards cannot tell it from a deploy that landed beside it. A
/// metadata-only update writes none and reports the head it kept.
#[derive(Serialize)]
pub struct AppDeployed {
    /// Where the app now lives, which differs from the request path on a rename.
    pub path: String,
    pub version: i64,
}

#[derive(Serialize, Deserialize)]
pub struct EditApp {
    pub path: Option<String>,
    pub summary: Option<String>,
    pub value: Option<sqlx::types::Json<Box<RawValue>>>,
    pub policy: Option<Policy>,
    /// Changes only who may open the app: applied to the deployed policy under the row lock a
    /// deploy takes, so it neither reverts a concurrent deploy's policy nor is reverted by it.
    /// Exclusive with `policy`, which states its own mode.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub execution_mode: Option<ExecutionMode>,
    pub deployment_message: Option<String>,
    pub custom_path: Option<String>,
    pub preserve_on_behalf_of: Option<bool>,
    #[serde(default)]
    pub labels: Option<Vec<String>>,
    /// Absent keeps the icon, `null` removes it.
    #[serde(
        default,
        deserialize_with = "windmill_common::more_serde::double_option",
        skip_serializing_if = "Option::is_none"
    )]
    pub icon: Option<Option<AppIcon>>,
    /// Caller-intent flag (set by the CLI / git sync): when true, deploying
    /// this app must NOT delete an existing user draft at the same path.
    /// Transient — never persisted.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub skip_draft_deletion: Option<bool>,
    /// Caller-intent flag: when true this deploy may switch the app between
    /// low-code and raw (see `update_app_internal`). Transient — never
    /// persisted.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub allow_kind_change: Option<bool>,
}

#[derive(Serialize, FromRow)]
pub struct SearchApp {
    path: String,
    value: sqlx::types::Json<Box<RawValue>>,
}
async fn list_search_apps(
    authed: ApiAuthed,
    Path(w_id): Path<String>,
    Extension(user_db): Extension<UserDB>,
) -> JsonResult<Vec<SearchApp>> {
    // Require domain-level read: this returns every visible app's full value (code).
    // The route layer treats `apps:run` as satisfying read, so without this handler
    // check a scoped embed token (apps:run + apps:read:<one path>) could read all
    // apps' definitions. `check_scopes` uses ScopeDefinition::includes, where run
    // does NOT include read, so it correctly denies such tokens.
    check_scopes(&authed, || "apps:read".to_string())?;
    let n = 1000;
    let mut tx = user_db.begin(&authed).await?;

    let allowed = build_scope_path_predicate(&authed, "apps", "read");

    let rows = sqlx::query_as::<_, SearchApp>(
        "SELECT path, app_version.value from app LEFT JOIN app_version ON app_version.id = versions[array_upper(versions, 1)]  WHERE workspace_id = $1 LIMIT $2",
    )
    .bind(&w_id)
    .bind(n)
    .fetch_all(&mut *tx)
    .await?
    .into_iter()
    .filter(|r| allowed(&r.path))
    .collect::<Vec<_>>();
    tx.commit().await?;
    Ok(Json(rows))
}

async fn list_apps(
    authed: ApiAuthed,
    Extension(user_db): Extension<UserDB>,
    Extension(db): Extension<DB>,
    Path(w_id): Path<String>,
    Query(pagination): Query<Pagination>,
    Query(lq): Query<ListAppQuery>,
) -> JsonResult<Vec<ListableApp>> {
    // Domain-level read (see list_search_apps): keeps a scoped embed token, whose
    // `apps:run` only satisfies read at the route layer, from listing all apps.
    check_scopes(&authed, || "apps:read".to_string())?;
    let (per_page, offset) = paginate(pagination);

    let mut sqlb = SqlBuilder::select_from("app")
        .fields(&[
            "app.id",
            "app.workspace_id",
            "app.path",
            "app.summary",
            "app.versions[array_upper(app.versions, 1)] as version",
            "app.policy->>'execution_mode' as execution_mode",
            "app_version.created_at as edited_at",
            "app.extra_perms",
            "favorite.path IS NOT NULL as starred",
            "app_version.raw_app",
            "app.labels",
            "app.icon",
            "draft.path IS NOT NULL as is_draft",
            // Per-path draft owners as a JSON array; see scripts.rs for the rationale
            // (non-member superadmin identity fallback via `password`, legacy NULL-email row).
            // `app`/`raw_app` are separate draft kinds over one `app` table — match
            // either (like the `is_draft` join below), else a deployed raw app's draft
            // owners are dropped and the row shows "Draft" with no user badge.
            "(SELECT json_agg(json_build_object('username', COALESCE(u.username, p.username, CASE WHEN p.email IS NOT NULL THEN d.email END)) ORDER BY COALESCE(u.username, p.username, CASE WHEN p.email IS NOT NULL THEN d.email END) NULLS LAST) \
              FROM draft d \
              LEFT JOIN usr u ON u.workspace_id = d.workspace_id AND u.email = d.email \
              LEFT JOIN password p ON p.email = d.email AND p.super_admin = true \
              WHERE d.workspace_id = app.workspace_id AND d.path = app.path AND d.typ IN ('app', 'raw_app') \
                AND (d.email IS NULL OR u.username IS NOT NULL OR p.email IS NOT NULL)) as draft_users",
            "folder_labels(app.workspace_id, app.path) as inherited_labels",
        ])
        .left()
        .join("favorite")
        .on(
            "favorite.favorite_kind = 'app' AND favorite.workspace_id = app.workspace_id AND favorite.path = app.path AND favorite.usr = ?"
                .bind(&authed.username),
        )
        .left()
        // `app`/`raw_app` are separate draft kinds over one `app` table — match either
        // for `is_draft`. DISTINCT in the subquery: a path with both kinds for the same
        // user would otherwise fan the deployed row into two identical entries.
        .join(
            "(SELECT DISTINCT path, workspace_id FROM draft WHERE typ IN ('app', 'raw_app') AND email = ?) draft"
                .bind(&authed.email),
        )
        .on("draft.path = app.path AND draft.workspace_id = app.workspace_id")
        .left()
        .join("app_version")
        .on(
            "app_version.id = versions[array_upper(versions, 1)]"
        )
        .order_desc("favorite.path IS NOT NULL")
        .order_by("app_version.created_at", true)
        .and_where("app.workspace_id = ?".bind(&w_id))
        .offset(offset)
        .limit(per_page)
        .clone();

    if lq.starred_only.unwrap_or(false) {
        sqlb.and_where_is_not_null("favorite.path");
    }

    if let Some(path_start) = &lq.path_start {
        sqlb.and_where_like_left("app.path", path_start);
    }

    if let Some(path_exact) = &lq.path_exact {
        sqlb.and_where_eq("app.path", "?".bind(path_exact));
    }

    if let Some(label) = &lq.label {
        for l in label.split(',') {
            // `binds` fills every `?` in one pass; chained `bind`s would re-scan a `?` in the bound value
            sqlb.and_where(
                "(app.labels @> ARRAY[?] OR folder_labels(app.workspace_id, app.path) @> ARRAY[?])"
                    .binds(&[&l.trim()]),
            );
        }
    }

    if lq.with_deployment_msg.unwrap_or(false) {
        sqlb.join("deployment_metadata dm")
            .left()
            .on("dm.app_version = app.versions[array_upper(app.versions, 1)] AND dm.workspace_id = app.workspace_id")
            .fields(&["dm.deployment_msg"]);
    }

    let sql = sqlb.sql().map_err(|e| Error::internal_err(e.to_string()))?;
    let mut tx = user_db.begin(&authed).await?;
    let mut rows = sqlx::query_as::<_, ListableApp>(&sql)
        .fetch_all(&mut *tx)
        .await?;

    tx.commit().await?;

    // Append the authed user's `app`/`raw_app` drafts at paths with no deployed app;
    // see scripts.rs.
    if lq.include_draft_only.unwrap_or(false)
        && operator_builder_rights(&db, &w_id, &authed).await?.apps
        && offset == 0
        && lq.path_start.is_none()
        && lq.path_exact.is_none()
        && lq.label.is_none()
        && !lq.starred_only.unwrap_or(false)
    {
        // DISTINCT ON (path), newest first: collapse a path holding both `app` and
        // `raw_app` drafts to one row (the home list keyed by `type/path` would crash
        // on duplicates). `(email IS NULL)` last keeps the owned row over the legacy one.
        let draft_only_rows = sqlx::query!(
            r#"SELECT DISTINCT ON (path)
                      path,
                      value as "value!: sqlx::types::Json<Box<serde_json::value::RawValue>>",
                      created_at,
                      email IS NULL as "legacy!",
                      typ::text as "typ!"
               FROM draft
               WHERE workspace_id = $1
                 AND typ IN ('app', 'raw_app')
                 AND (email = $2 OR email IS NULL)
                 AND NOT EXISTS (
                     SELECT 1 FROM app a
                     WHERE a.workspace_id = draft.workspace_id
                       AND a.path = draft.path
                 )
               ORDER BY path, (email IS NULL), created_at DESC"#,
            &w_id,
            &authed.email,
        )
        .fetch_all(&db)
        .await?;

        for row in draft_only_rows {
            let v: serde_json::Value =
                serde_json::from_str(row.value.0.get()).unwrap_or(serde_json::Value::Null);
            // App/raw-app drafts are the bare editor value with no `path`, so the editor
            // writes a separate `draft_path` only when it differs from deployed; see flows.rs.
            let draft_path = v
                .get("draft_path")
                .and_then(|s| s.as_str())
                .filter(|s| !s.is_empty() && *s != row.path.as_str())
                .map(|s| s.to_string());
            rows.push(ListableApp {
                id: 0,
                workspace_id: w_id.clone(),
                path: row.path,
                summary: v
                    .get("summary")
                    .and_then(|s| s.as_str())
                    .unwrap_or("")
                    .to_string(),
                version: 0,
                extra_perms: serde_json::Value::Object(serde_json::Map::new()),
                execution_mode: String::new(),
                starred: false,
                edited_at: Some(row.created_at),
                draft_only: Some(true),
                deployment_msg: None,
                raw_app: row.typ == "raw_app",
                labels: None,
                icon: None,
                // No deployed row to inherit folder labels from.
                inherited_labels: None,
                is_draft: true,
                draft_path,
                // Owned by nobody when legacy; see scripts.rs.
                draft_users: Some(sqlx::types::Json(vec![DraftUserRef {
                    username: (!row.legacy).then(|| authed.username.clone()),
                }])),
            });
        }
    }

    let allowed = build_scope_path_predicate(&authed, "apps", "read");
    rows.retain(|r| allowed(&r.path));

    Ok(Json(rows))
}

async fn get_raw_app_data(
    OptAuthed(opt_authed): OptAuthed,
    Extension(user_db): Extension<UserDB>,
    Path((w_id, secret_with_ext)): Path<(String, String)>,
    Query(query): Query<std::collections::HashMap<String, String>>,
    Extension(db): Extension<DB>,
) -> Result<Response> {
    #[cfg(all(feature = "enterprise", feature = "parquet"))]
    let object_store = windmill_object_store::get_object_store().await;

    // tracing::info!("secret_with_ext: {}", secret_with_ext);
    let mut splitted = secret_with_ext.split('.');
    let secret_id = splitted.next().unwrap_or("");

    if secret_id.is_empty() {
        return Err(Error::BadRequest("Invalid secret".to_string()));
    }

    let id = get_id_from_secret(
        &db,
        &w_id,
        secret_id.to_string(),
        Some(BUNDLE_SECRET_PREFIX),
    )
    .await?;

    // The wrapper below renders the bundle when opened on its own, so off the public app domain an
    // anonymous app's bundle goes only to whoever may read the app: its members' own pages, whose
    // frame navigation carries their session (the cookieless .js/.css then come through the
    // embedder).
    if crate::public_app_layer::anonymous_apps_confined_away() {
        let app = sqlx::query!(
            "SELECT app.id, app.policy->>'execution_mode' AS mode
             FROM app_version JOIN app ON app.id = app_version.app_id
             WHERE app_version.id = $1 AND app.workspace_id = $2",
            id,
            &w_id
        )
        .fetch_optional(&db)
        .await?;
        // Deleting an app leaves its bundle behind, with no app left to say whose it was.
        let Some(app) = app else {
            return Err(Error::NotFound("App not found".to_string()));
        };
        if app.mode.as_deref() == Some(ExecutionMode::Anonymous.as_str()) {
            let readable = match opt_authed.as_ref() {
                Some(authed) => {
                    let mut tx = user_db.begin(authed).await?;
                    let visible = sqlx::query_scalar!(
                        "SELECT EXISTS(SELECT 1 FROM app WHERE id = $1 AND workspace_id = $2)",
                        app.id,
                        &w_id
                    )
                    .fetch_one(&mut *tx)
                    .await?;
                    tx.commit().await?;
                    visible.unwrap_or(false)
                }
                None => false,
            };
            if !readable {
                return Err(Error::NotFound("App not found".to_string()));
            }
        }
    }

    let file_type = splitted.next().unwrap_or("");

    // Sandboxed wrapper document that hosts the bundle. Served from a real URL
    // (not blob:/srcdoc) so we can attach `CSP: sandbox` as a response header,
    // which forces an opaque origin even on direct navigation — a raw-app
    // bundle can then never reach the authenticated Windmill origin (WIN-2006).
    // The `.js`/`.css` are loaded as same-path subresources by this document.
    if file_type == "html" {
        // ALWAYS served with `CSP: sandbox`, which forces an opaque origin even on
        // direct top-level navigation — so this real-origin URL can never be used
        // to run a raw-app bundle with the viewer's session (WIN-2006). The
        // unsandboxed (default) render is NOT applied here: it is handled entirely
        // on the viewer side, which builds its own same-origin wrapper. Relaxing
        // this header from a policy flag would let anyone with the share secret
        // hand a logged-in victim a same-origin URL that runs the bundle with
        // their session — so the standalone document stays sandboxed no matter how
        // it is reached.
        let html = raw_app_wrapper_html(secret_id);
        let mut builder = Response::builder()
            .header(http::header::CONTENT_TYPE, "text/html; charset=utf-8")
            .header("X-Content-Type-Options", "nosniff")
            .header("Cross-Origin-Resource-Policy", "cross-origin")
            // This URL carries the frontend-SDK handshake nonce, so it must not
            // travel to whatever the bundle navigates to or links out to.
            .header("Referrer-Policy", "no-referrer")
            .header(
                http::header::CONTENT_SECURITY_POLICY,
                "sandbox allow-scripts allow-forms allow-popups \
                 allow-popups-to-escape-sandbox allow-downloads allow-modals \
                 allow-top-navigation-by-user-activation",
            );
        // When the public app page is embedded in a cross-origin-isolated page
        // (`wm_coep` opt-in, COEP `require-corp`), this nested wrapper document
        // must itself assert COEP to be allowed to load. Opt-in only — COEP
        // restricts the bundle's own subresources to CORP'd/same-origin ones
        // (e.g. external images would break), so it must not be always-on. The
        // viewer propagates the flag from the page URL (see RawAppPreview).
        if query.contains_key("wm_coep") {
            builder = builder.header("Cross-Origin-Embedder-Policy", "require-corp");
        }
        return Ok(builder.body(Body::from(html)).unwrap());
    }

    let file_type = if file_type == "css" {
        "css"
    } else if file_type == "js" {
        "js"
    } else {
        return Err(Error::BadRequest(
            "Invalid file type, only .css, .js and .html are supported".to_string(),
        ));
    };
    // tracing::info!("file_type: {}", file_type);

    #[allow(unused_assignments)]
    let mut body: Option<Body> = None;
    #[cfg(all(feature = "enterprise", feature = "parquet"))]
    if let Some(os) = object_store {
        let path = app_bundle_object_path(&w_id, id, file_type);
        match os
            .get(&windmill_object_store::object_store_reexports::Path::from(
                path,
            ))
            .await
        {
            Ok(result) => {
                let stream = result
                    .bytes()
                    .await
                    .map_err(windmill_object_store::object_store_error_to_error)?;
                tracing::info!("stream: {}", stream.len());
                body = Some(Body::from(stream));
            }
            Err(windmill_object_store::object_store_reexports::ObjectStoreError::NotFound {
                ..
            }) => {
                // S3 key not found, fall through to DB lookup below
            }
            Err(e) => {
                return Err(windmill_object_store::object_store_error_to_error(e));
            }
        }
    }

    if body.is_none() {
        let get_raw_app_file = sqlx::query_scalar!(
            "SELECT data FROM app_bundles WHERE app_version_id = $1 AND file_type = $2 AND w_id = $3",
            id,
            file_type,
            &w_id,
        )
        .fetch_optional(&db)
        .await?;
        if let Some(file) = get_raw_app_file {
            body = Some(Body::from(file));
        }
    }

    // A bundle with no styles has no `css` row at all: the write side stores that
    // blob only when the client sends the field. Absent means empty, not broken —
    // 404ing here makes such an app permanently un-deployable, because a
    // cross-workspace deploy re-fetches both parts and treats the 404 as fatal.
    // A missing `js` is a genuinely broken bundle and must still 404.
    //
    // Logged at debug, not warn: for a style-less app this is the normal path and
    // fires on every page load. It is the only trace distinguishing that case from
    // a css blob lost by an object-store migration, which lands here identically.
    if body.is_none() && file_type == "css" {
        tracing::debug!(w_id = %w_id, app_version_id = %id, "no css bundle stored, serving empty stylesheet");
        body = Some(Body::empty());
    }

    if let Some(body) = body {
        // let stream = tokio_util::io::ReaderStream::new(file);
        let res = Response::builder()
            .header(
                http::header::CONTENT_TYPE,
                if file_type == "css" {
                    "text/css"
                } else {
                    "text/javascript"
                },
            )
            // nosniff + CORP so the bundle loads correctly as a subresource of
            // the opaque, sandboxed wrapper (incl. under a cross-origin-isolated
            // / COEP `require-corp` embedder).
            .header("X-Content-Type-Options", "nosniff")
            .header("Cross-Origin-Resource-Policy", "cross-origin")
            // The secret names one app version, whose bundle is written once at deploy,
            // so the URL's content never changes. `private`: the URL is a capability, so
            // shared caches must not keep serving it after the app is deleted.
            .header(
                http::header::CACHE_CONTROL,
                "private, max-age=31536000, immutable",
            );
        Ok(res.body(body).unwrap())
    } else {
        return Err(Error::NotFound("File not found".to_string()));
    }
}

/// HTML wrapper that hosts a raw-app bundle inside a sandboxed, opaque-origin
/// iframe. Served by [`get_raw_app_data`] for the `.html` "file type". It loads
/// the bundle `.js`/`.css` as same-path subresources (from the embedder when those
/// requests are refused), shims web storage (which
/// an opaque origin disallows), and waits for the embedder's handshake before
/// evaluating the bundle, so `window.ctx` — and `window.process.env` when the
/// viewer approved SDK scopes — is set synchronously when it runs. That token is
/// the bundle's only credential, gated on both handshake proofs below.
fn raw_app_wrapper_html(secret: &str) -> String {
    const TEMPLATE: &str = r##"<!DOCTYPE html>
<html>
<head>
<meta charset="UTF-8" />
<link id="__wm_css" rel="stylesheet" href="./__SECRET__.css" onerror="this.wmFailed = true" />
<script>
(function () {
  // Storage shim: an opaque-origin (sandboxed) document has no localStorage and
  // accessing it throws. Provide an in-memory implementation so apps that use
  // web storage keep working within the session.
  try {
    window.localStorage.getItem('__wm_probe__');
  } catch (e) {
    function makeShim(onOp) {
      var mem = {};
      return {
        getItem: function (k) { k = String(k); return Object.prototype.hasOwnProperty.call(mem, k) ? mem[k] : null; },
        setItem: function (k, v) { mem[String(k)] = String(v); if (onOp) onOp({ op: 'set', key: String(k), value: String(v) }); },
        removeItem: function (k) { delete mem[String(k)]; if (onOp) onOp({ op: 'remove', key: String(k) }); },
        clear: function () { for (var k in mem) { delete mem[k]; } if (onOp) onOp({ op: 'clear' }); },
        key: function (i) { var ks = Object.keys(mem); return i < ks.length ? ks[i] : null; },
        get length() { return Object.keys(mem).length; },
        __hydrate: function (obj) { if (obj) { for (var k in obj) { mem[k] = String(obj[k]); } } }
      };
    }
    // localStorage relays each mutation up to the parent (RawAppPreview), which
    // backs a single store shared across all apps; sessionStorage stays session-only.
    function relayOp(o) { try { window.parent.postMessage({ type: 'wm_ls_op', op: o.op, key: o.key, value: o.value }, '*'); } catch (_) {} }
    var ls = makeShim(relayOp);
    var ss = makeShim(null);
    try { Object.defineProperty(window, 'localStorage', { value: ls, configurable: true }); } catch (_) {}
    try { Object.defineProperty(window, 'sessionStorage', { value: ss, configurable: true }); } catch (_) {}
    window.__wmStorageShim = { local: ls, session: ss };
    // document.cookie also throws in an opaque origin; back it with an in-memory
    // jar so reads don't crash apps. This is NOT the real session cookie (which
    // is unreachable here) — just an isolated client-side store.
    try {
      var jar = {};
      Object.defineProperty(Document.prototype, 'cookie', {
        configurable: true,
        get: function () { return Object.keys(jar).map(function (k) { return k + '=' + jar[k]; }).join('; '); },
        set: function (v) { var p = String(v).split(';')[0]; var i = p.indexOf('='); if (i > -1) { jar[p.slice(0, i).trim()] = p.slice(i + 1).trim(); } }
      });
    } catch (_) {}
  }

  // A blob: worker restarts behind a prelude: location.origin reads as ours (MapLibre <6 drops
  // messages from a "null" one) and relative importScripts resolve against our base. Chromium
  // refuses a blob: module worker and a data: URL over 2MB, so only module workers go through
  // data:. Mirrored in app-preview.html (windmill-code-ui-builder).
  if (window.origin === 'null') (function () {
    var Orig = window.Worker;
    if (typeof Orig !== 'function') return;
    var codeUrls = new WeakMap();
    var loaded = 'wm-worker-loaded-' + Math.random().toString(36).slice(2);
    var fixOrigin = 'try{Object.defineProperty(Object.getPrototypeOf(self.location),"origin",' +
      '{configurable:true,get:function(){return ' + JSON.stringify(location.origin) + ';}});}catch(_){}\n';
    function readBlob(url) {
      var s;
      try { s = url instanceof URL ? url.href : String(url); } catch (_) { return; }
      if (s.slice(0, 5) !== 'blob:') return;
      try {
        var x = new XMLHttpRequest();
        x.open('GET', s, false);
        x.send();
        return x.responseText;
      } catch (_) {}
    }
    var Shim = class extends Orig {
      constructor(url, opts) {
        var code = readBlob(url);
        if (code === undefined) { super(url, opts); return; }
        if (opts && typeof opts === 'object' && opts.type === 'module') {
          // A module is strict whatever comes first; only a hashbang must stay first.
          super('data:text/javascript;charset=utf-8,' +
            encodeURIComponent(fixOrigin + code.replace(/^#!/, '//')), opts);
          return;
        }
        // The code runs untouched in a script of its own, so its directive prologue holds.
        var codeUrl = URL.createObjectURL(new Blob([code], { type: 'text/javascript' }));
        var preludeUrl = URL.createObjectURL(new Blob([fixOrigin +
          '(function(b,c,l){var i=self.importScripts,p=self.postMessage;self.importScripts=function(){' +
          'return i.apply(self,Array.prototype.map.call(arguments,function(u){return new URL(u,b).href;}));};' +
          'try{i.call(self,c);}finally{p.call(self,l);}})(' + JSON.stringify(document.baseURI) + ',' +
          JSON.stringify(codeUrl) + ',' + JSON.stringify(loaded) + ');'], { type: 'text/javascript' }));
        super(preludeUrl, opts);
        URL.revokeObjectURL(preludeUrl);
        // Only the page can revoke the code's blob (Chromium and WebKit ignore a worker's revoke).
        // Added before any listener of the app's, so the app never sees the signal.
        codeUrls.set(this, codeUrl);
        var w = this;
        this.addEventListener('message', function onLoaded(e) {
          if (e.data !== loaded) return;
          e.stopImmediatePropagation();
          w.removeEventListener('message', onLoaded);
          URL.revokeObjectURL(codeUrl);
          codeUrls.delete(w);
        });
      }
      terminate() {
        var c = codeUrls.get(this);
        if (c) URL.revokeObjectURL(c);
        return super.terminate();
      }
    };
    try { Object.defineProperty(Shim, 'name', { value: 'Worker' }); } catch (_) {}
    window.Worker = Shim;
  })();

  // The File System Access pickers, notifications, camera and microphone are refused in this
  // frame, so the parent calls them and keeps the resulting objects, which cannot be posted to another
  // origin; the ones the app gets relay each call (rawAppPageApi.ts). A browser without an
  // API stays without, so that apps feature-detecting it use their fallback.
  if (window.origin === 'null') (function () {
    var port, seq = 0, calls = new Map(), ids = new WeakMap(), notifications = new Map(), media = new Map();
    function connect() {
      var ch = new MessageChannel();
      ch.port1.onmessage = function (e) {
        if (e.data.media) {
          var end = media.get(e.data.media);
          if (end) end(e.data.mid);
          return;
        }
        if (e.data.event) {
          var n = notifications.get(e.data.notification);
          if (e.data.event === 'close') notifications.delete(e.data.notification);
          n.dispatchEvent(new Event(e.data.event));
          return;
        }
        var c = calls.get(e.data.id), err = e.data.error;
        calls.delete(e.data.id);
        if (!err) c.resolve(wrap(e.data.result));
        else c.reject(err.name === 'TypeError' ? new TypeError(err.message) : new DOMException(err.message, err.name));
      };
      window.parent.postMessage({ type: 'windmill:pageApi', nonce: hs }, '*', [ch.port2]);
      return ch.port1;
    }
    // Every method reads its id off the handle, so a handle in use is never released.
    var released = new FinalizationRegistry(function (id) { port.postMessage({ release: id }); });
    function call(target, method, args) {
      return new Promise(function (resolve, reject) {
        port = port || connect();
        var id = ++seq;
        port.postMessage({ id: id, target: target, method: method, args: args.map(ref) });
        calls.set(id, { resolve: resolve, reject: reject });
      });
    }
    function ref(v) { return ids.has(v) ? { wmHandle: ids.get(v) } : v; }
    function wrap(v) {
      if (Array.isArray(v)) return v.map(wrap);
      if (v && v.wmHandle !== undefined) return makeHandle(v);
      if (v && v.wmStream !== undefined) return makeStream(v.wmStream);
      return v;
    }
    function makeHandle(d) {
      var dir = d.kind === 'directory';
      // The native prototype keeps `instanceof` working.
      var h = Object.create((dir ? FileSystemDirectoryHandle : FileSystemFileHandle).prototype);
      function def(k, v) { Object.defineProperty(h, k, { value: v, configurable: true }); }
      ids.set(h, d.wmHandle);
      released.register(h, d.wmHandle);
      def('kind', d.kind);
      def('name', d.name);
      ['queryPermission', 'requestPermission', 'isSameEntry', 'remove'].concat(
        dir ? ['getFileHandle', 'getDirectoryHandle', 'removeEntry', 'resolve'] : ['getFile', 'createWritable']
      ).forEach(function (m) {
        def(m, function () { return call(ids.get(h), m, Array.from(arguments)); });
      });
      if (dir) {
        var lister = function (pick) {
          return async function* () {
            for (var c of await call(ids.get(h), 'values', [])) yield pick(c);
          };
        };
        var entries = lister(function (c) { return [c.name, c]; });
        def('entries', entries);
        def(Symbol.asyncIterator, entries);
        def('keys', lister(function (c) { return c.name; }));
        def('values', lister(function (c) { return c; }));
      }
      return h;
    }
    function makeStream(target) {
      var s = new WritableStream({
        write: function (chunk) { return call(target, 'write', [chunk]); },
        close: function () { return call(target, 'close', []); },
        abort: function () { return call(target, 'abort', []); }
      });
      s.write = function (chunk) {
        try {
          var w = s.getWriter();
          var done = w.write(chunk);
          w.releaseLock();
          return done;
        } catch (e) { return Promise.reject(e); }
      };
      s.seek = function (position) { return s.write({ type: 'seek', position: position }); };
      s.truncate = function (size) { return s.write({ type: 'truncate', size: size }); };
      return s;
    }
    ['showOpenFilePicker', 'showSaveFilePicker', 'showDirectoryPicker'].forEach(function (m) {
      if (typeof window[m] !== 'function') return;
      window[m] = function (options) {
        var o = Object.assign({}, options);
        if (o.startIn !== undefined) o.startIn = ref(o.startIn);
        return call(undefined, m, [o]);
      };
    });

    // Camera and microphone. The parent captures and sends the tracks over a peer connection
    // (rawAppMedia.ts); each one the app gets answers for the captured track, which stops
    // once every clone of it has.
    var devices = navigator.mediaDevices;
    if (devices && typeof window.RTCPeerConnection === 'function') {
      devices.enumerateDevices = function () { return call(undefined, 'enumerateDevices', []); };
      devices.getUserMedia = function (constraints) {
        return call(undefined, 'getUserMedia', [constraints]).then(receive);
      };
      // The native one clones tracks without going through their own `clone`, which counts them.
      MediaStream.prototype.clone = function () {
        return new MediaStream(this.getTracks().map(function (t) { return t.clone(); }));
      };
    }
    function receive(d) {
      var pc = new RTCPeerConnection(), sources = {}, live = 0, sink = new Audio();
      function until(event, done) {
        return new Promise(function (resolve, reject) {
          function check() { var r = done(); if (r === true) resolve(); else if (r === false) reject(new Error('refused')); }
          pc.addEventListener(event, check);
          check();
          setTimeout(function () { if (event === 'icegatheringstatechange') resolve(); else reject(new Error('timed out')); }, event === 'icegatheringstatechange' ? 3000 : 10000);
        });
      }
      function wrapTrack(track, info) {
        var source = sources[info.mid] = sources[info.mid] || { mid: info.mid, info: info, tracks: new Set() };
        source.tracks.add(track);
        live++;
        var stopNative = MediaStreamTrack.prototype.stop, cloneNative = MediaStreamTrack.prototype.clone;
        function def(k, v) { Object.defineProperty(track, k, { value: v, configurable: true }); }
        def('label', info.label);
        def('getSettings', function () { return Object.assign({}, source.info.settings); });
        def('getCapabilities', function () { return Object.assign({}, source.info.capabilities); });
        def('getConstraints', function () { return Object.assign({}, source.info.constraints); });
        def('applyConstraints', function (c) {
          return call(d.wmMedia, 'applyConstraints', [info.mid, c || {}]).then(function (r) { Object.assign(source.info, r); });
        });
        def('clone', function () {
          var c = cloneNative.call(track);
          if (source.tracks.has(track)) wrapTrack(c, info);
          return c;
        });
        def('stop', function () {
          stopNative.call(track);
          if (!source.tracks.delete(track)) return;
          if (!source.tracks.size) call(d.wmMedia, 'stopTrack', [info.mid]).catch(function () {});
          if (!--live) { pc.close(); sink.srcObject = null; media.delete(d.wmMedia); call(d.wmMedia, 'close', []).catch(function () {}); }
        });
        return track;
      }
      // The capture itself ended: unplugged, or the viewer withdrew the permission.
      media.set(d.wmMedia, function (mid) {
        Array.from(sources[mid] ? sources[mid].tracks : []).forEach(function (t) { t.stop(); t.dispatchEvent(new Event('ended')); });
      });
      return pc.setRemoteDescription(d.offer).then(function () { return pc.setLocalDescription(); }).then(function () {
        return until('icegatheringstatechange', function () { return pc.iceGatheringState === 'complete' || undefined; });
      }).then(function () {
        return call(d.wmMedia, 'connect', [pc.localDescription.toJSON()]);
      }).then(function () {
        return until('connectionstatechange', function () {
          return pc.connectionState === 'connected' ? true : pc.connectionState === 'failed' ? false : undefined;
        });
      }).then(function () {
        var stream = new MediaStream(pc.getTransceivers().map(function (t) {
          return wrapTrack(t.receiver.track, d.tracks.find(function (i) { return i.mid === t.mid; }));
        }));
        // Chromium feeds a received audio track to Web Audio and MediaRecorder only while a
        // media element plays it: here a copy of its own, which the app cannot stop.
        if (stream.getAudioTracks().length) {
          sink.muted = true;
          sink.srcObject = new MediaStream(stream.getAudioTracks().map(function (t) { return MediaStreamTrack.prototype.clone.call(t); }));
        }
        return stream;
      }).catch(function (e) {
        pc.close();
        media.delete(d.wmMedia);
        call(d.wmMedia, 'close', []).catch(function () {});
        throw new DOMException('Windmill could not pass the camera or microphone to this sandboxed app: the local WebRTC connection ' + e.message, 'NotReadableError');
      });
    }

    if (typeof window.Notification !== 'function') return;
    // `permission` is read synchronously, so the handshake below brings its first value.
    var Notif = class Notification extends EventTarget {
      static permission = 'default';
      static requestPermission(callback) {
        return call(undefined, 'requestNotificationPermission', []).then(function (p) {
          Notif.permission = p;
          if (callback) callback(p);
          return p;
        });
      }
      #target;
      constructor(title, options) {
        super();
        var o = options || {}, self = this, key = ++seq;
        this.title = String(title);
        this.body = o.body === undefined ? '' : String(o.body);
        this.tag = o.tag === undefined ? '' : String(o.tag);
        this.data = o.data === undefined ? null : o.data;
        ['show', 'click', 'close', 'error'].forEach(function (type) {
          self['on' + type] = null;
          self.addEventListener(type, function (e) { if (typeof self['on' + type] === 'function') self['on' + type](e); });
        });
        notifications.set(key, this);
        this.#target = call(undefined, 'notify', [key, this.title, {
          body: this.body, tag: this.tag, lang: o.lang, dir: o.dir, silent: o.silent, requireInteraction: o.requireInteraction
        }]);
        this.#target.catch(function () { self.dispatchEvent(new Event('error')); });
      }
      close() { this.#target.then(function (t) { return call(t, 'close', []); }).catch(function () {}); }
    };
    window.Notification = Notif;
    window.__wmNotificationPermission = function (p) { Notif.permission = p; };
  })();

  // Keep the iframe hash in sync with the parent so app URLs stay shareable.
  function notifyParent() {
    try { if (window.parent !== window) { window.parent.postMessage({ type: 'windmill:hashchange', hash: window.location.hash }, '*'); } } catch (_) {}
  }
  window.addEventListener('hashchange', notifyParent);
  var _ps = history.pushState, _rs = history.replaceState;
  history.pushState = function () { _ps.apply(this, arguments); notifyParent(); };
  history.replaceState = function () { _rs.apply(this, arguments); notifyParent(); };

  // The parent shows the app's document.title in its tab. This document has no
  // <title> of its own: document.title reads the first one, so a placeholder would
  // shadow the one a framework (React 19, react-helmet) appends.
  var lastTitle = '';
  new MutationObserver(function () {
    var t = document.title;
    if (t === lastTitle) return;
    lastTitle = t;
    try { window.parent.postMessage({ type: 'windmill:title', title: t }, '*'); } catch (_) {}
  }).observe(document.head, { childList: true, subtree: true, characterData: true });

  // This origin is cross-origin to the API and sends no cookie. For a /api request
  // that brings no credential of its own, the identity routes, which have no CORS, are
  // answered from window.ctx. Any other one still goes out, since public routes
  // (jobs_u, apps_u) work as is, and only a refusal is turned into an error that says why.
  var apiOrigin = new URL(window.location.href).origin;
  var origFetch = window.fetch;
  function noAccess(p) {
    return new TypeError('Windmill: this app runs sandboxed and has no API access, so ' + p +
      ' cannot be called. Call it from a backend runnable instead, or declare ' +
      'policy.frontend_sdk_scopes and call it through windmill-client.');
  }
  window.fetch = function (input, init) {
    var req;
    try { req = new Request(input, init); } catch (_) { return origFetch.apply(window, arguments); }
    var url = new URL(req.url);
    if (url.origin !== apiOrigin || url.pathname.indexOf('/api/') !== 0 ||
        req.headers.has('Authorization') || url.searchParams.has('token')) {
      return origFetch.call(window, req);
    }
    var p = url.pathname;
    if (p === '/api/users/email' || p === '/api/users/whoami' || /^\/api\/w\/[^/]+\/users\/whoami$/.test(p)) {
      var user = window.ctx && window.ctx.ctx;
      if (!user) return Promise.resolve(new Response('Not logged in', { status: 401 }));
      if (p === '/api/users/email') return Promise.resolve(new Response(user.email, { headers: { 'Content-Type': 'text/plain' } }));
      // The global whoami names the superadmin flag `super_admin`.
      var body = p === '/api/users/whoami' ? Object.assign({ super_admin: !!user.is_super_admin }, user) : user;
      return Promise.resolve(new Response(JSON.stringify(body), { headers: { 'Content-Type': 'application/json' } }));
    }
    return origFetch.call(window, req).then(function (r) {
      if (r.status === 401) throw noAccess(p);
      return r;
    }, function () { throw noAccess(p); });
  };

  // ctx handshake: the embedding parent hands us the user context (and any
  // persisted storage) before we evaluate the bundle, so `window.ctx` is set
  // synchronously when the bundle runs. The bundle <script> is injected only
  // after this, never inline, so it always observes a ready context.
  var loaded = false;
  var hs;
  try { hs = new URLSearchParams(window.location.search).get('wm_hs') || undefined; } catch (_) {}

  // Requests from an opaque origin are cross-site, so a cookie-authenticated proxy
  // can refuse the .js/.css below. The embedder's own requests carry the cookie, so
  // it is asked for what failed. Never the first choice: a bundle run from a blob:
  // URL cannot resolve URLs against document.currentScript.src.
  function askEmbedder(ext) {
    return new Promise(function (resolve) {
      if (!hs) return resolve();
      var ch = new MessageChannel();
      ch.port1.onmessage = function (e) { resolve(e.data); };
      window.parent.postMessage({ type: 'windmill:asset', ext: ext, nonce: hs }, '*', [ch.port2]);
    });
  }
  var cssRecovery;
  function recoverCss() {
    cssRecovery = askEmbedder('css').then(function (css) {
      if (typeof css !== 'string') return;
      var st = document.createElement('style');
      st.textContent = css;
      link.replaceWith(st);
    });
  }
  var link = document.getElementById('__wm_css');
  // The stylesheet can fail before this script runs.
  if (link.wmFailed) recoverCss(); else link.onerror = recoverCss;

  function runScript(src) {
    var s = document.createElement('script');
    s.src = src;
    document.body.appendChild(s);
    return s;
  }
  function loadByUrl() { return runScript('./__SECRET__.js'); }
  function recoverBundle(otherwise) {
    Promise.all([askEmbedder('js'), cssRecovery]).then(function (r) {
      if (typeof r[0] !== 'string') return otherwise && otherwise();
      var url = URL.createObjectURL(new Blob([r[0]], { type: 'text/javascript' }));
      runScript(url).onload = function () { URL.revokeObjectURL(url); };
    });
  }
  function loadBundle() {
    if (loaded) return; loaded = true;
    // A refused stylesheet means the script is refused too, and WebKit fires `load`,
    // not `error`, on a script answered with a login page lacking `nosniff`.
    if (cssRecovery) recoverBundle(loadByUrl);
    else loadByUrl().onerror = function () { recoverBundle(); };
  }
  function applyCtx(d) {
    if (!d || d.type !== 'windmill:ctx') return;
    window.ctx = d.ctx;
    if (window.__wmNotificationPermission && d.notificationPermission) window.__wmNotificationPermission(d.notificationPermission);
    if (window.__wmStorageShim && d.storage) {
      window.__wmStorageShim.local.__hydrate(d.storage.local);
      window.__wmStorageShim.session.__hydrate(d.storage.session);
    }
    // A bundled `windmill-client` reads window.process.env at module load, so the
    // env must exist before the bundle script is injected below. BASE_URL comes
    // from the embedder — location.origin is "null" on this opaque origin.
    if (d.sdk && d.sdk.token) {
      window.process = { env: { WM_RAW_APP: 'true', WM_TOKEN: d.sdk.token, BASE_URL: d.sdk.baseUrl, WM_WORKSPACE: d.sdk.workspace } };
    }
    if (d.initialHash && d.initialHash !== '#' && !window.location.hash) {
      try { history.replaceState(null, '', d.initialHash); } catch (_) {}
    }
    loadBundle();
  }
  // The embedder parts with the viewer's SDK token only if both hold: the nonce
  // from our URL says which document is asking (one navigated in later cannot
  // read it), and our own port says the answer reaches only this document
  // (replacing the document discards the port).
  try {
    var ch = new MessageChannel();
    ch.port1.onmessage = function (e) { applyCtx(e.data); };
    window.parent.postMessage({ type: 'windmill:ready', nonce: hs }, '*', [ch.port2]);
  } catch (_) {}
  // Fallback for contexts that never send ctx (e.g. ctx-less rendering).
  setTimeout(loadBundle, 1500);
})();
</script>
</head>
<body>
<div id="root"></div>
</body>
</html>
"##;
    TEMPLATE.replace("__SECRET__", secret)
}

// async fn get_app_version(
//     authed: ApiAuthed,
//     Extension(user_db): Extension<UserDB>,
//     Path((w_id, path)): Path<(String, StripPath)>,
// ) -> JsonResult<i64> {
//     let path = path.to_path();
//     let mut tx = user_db.begin(&authed).await?;

//     let version_o = sqlx::query_scalar!(
//         "SELECT app.versions[array_upper(app.versions, 1)] as version FROM app
//             WHERE app.path = $1 AND app.workspace_id = $2",
//         path,
//         &w_id,
//     )
//     .fetch_optional(&mut *tx)
//     .await?
//     .flatten();
//     tx.commit().await?;

//     let version = not_found_if_none(version_o, "App", path)?;
//     Ok(Json(version))
// }

// Fields inlined rather than flattened (axum query bool quirk); see GetScriptByPathQuery in scripts.rs.
#[derive(Deserialize)]
struct GetAppQuery {
    with_starred_info: Option<bool>,
    #[serde(default)]
    get_draft: bool,
    /// Picks the draft kind for a draft-only lookup (`/apps_raw/...` → true).
    /// Ignored when a deployed row exists — its own `raw_app` column wins.
    #[serde(default)]
    raw_app: Option<bool>,
}

async fn get_app(
    authed: ApiAuthed,
    Extension(user_db): Extension<UserDB>,
    Extension(db): Extension<DB>,
    Path((w_id, path)): Path<(String, StripPath)>,
    Query(query): Query<GetAppQuery>,
) -> JsonResult<WithDraftOverlay> {
    let path = path.to_path();
    check_scopes(&authed, || format!("apps:read:{}", path))?;
    let mut tx = user_db.begin(&authed).await?;

    let app_o = if query.with_starred_info.unwrap_or(false) {
        sqlx::query_as::<_, AppWithLastVersionAndStarred>(
            const_format::concatcp!(
            "SELECT app.id, app.path, app.summary, app.versions, app.policy, app.custom_path,
            app.extra_perms, app_version.value,
            app_version.created_at, app_version.created_by, favorite.path IS NOT NULL as starred, app_version.raw_app, app.labels, app.sandbox_optional,
            ", WHOLE_ICON_SQL, " AS icon
            FROM app
            JOIN app_version
            ON app_version.id = app.versions[array_upper(app.versions, 1)]
            LEFT JOIN favorite
            ON favorite.favorite_kind = 'app'
                AND favorite.workspace_id = app.workspace_id
                AND favorite.path = app.path
                AND favorite.usr = $3
            WHERE app.path = $1 AND app.workspace_id = $2"
        ),
        )
        .bind(path.to_owned())
        .bind(&w_id)
        .bind(&authed.username)
        .fetch_optional(&mut *tx)
        .await?
    } else {
        sqlx::query_as::<_, AppWithLastVersionAndStarred>(
            const_format::concatcp!(
            "SELECT app.id, app.path, app.summary, app.versions, app.policy, app.custom_path,
            app.extra_perms, app_version.value,
            app_version.created_at, app_version.created_by, NULL as starred, app_version.raw_app, app.labels, app.sandbox_optional,
            ", WHOLE_ICON_SQL, " AS icon
            FROM app, app_version
            WHERE app.path = $1 AND app.workspace_id = $2 AND app_version.id = app.versions[array_upper(app.versions, 1)]"
        ),
        )
        .bind(path.to_owned())
        .bind(&w_id)
        .fetch_optional(&mut *tx)
        .await?
    };
    tx.commit().await?;

    // No deployed row + `get_draft`: fall back to the draft table; see scripts.rs.
    // Draft kind comes from the deployed row's `raw_app` flag, or for a draft-only
    // path from the caller's `raw_app` query param.
    let kind = match &app_o {
        Some(app) if app.app.raw_app => UserDraftItemKind::RawApp,
        Some(_) => UserDraftItemKind::App,
        None if query.raw_app.unwrap_or(false) => UserDraftItemKind::RawApp,
        None => UserDraftItemKind::App,
    };
    let overlay = overlay_or_draft_only(
        &db,
        &w_id,
        &authed.email,
        kind,
        path,
        query.get_draft,
        app_o,
        || windmill_common::error::Error::NotFound(format!("App not found at path {path}")),
    )
    .await?;
    Ok(Json(overlay))
}

async fn get_app_lite(
    authed: ApiAuthed,
    Extension(user_db): Extension<UserDB>,
    Extension(db): Extension<DB>,
    Path((w_id, path)): Path<(String, StripPath)>,
) -> JsonResult<AppWithLastVersion> {
    let path = path.to_path();
    check_scopes(&authed, || format!("apps:read:{}", path))?;
    let mut tx = user_db.begin(&authed).await?;

    let app_o = sqlx::query_as::<_, AppWithLastVersion>(
        "SELECT app.id, app.path, app.summary, app.versions, app.policy, app.custom_path,
        app.extra_perms, coalesce(app_version_lite.value::json, app_version.value) as value,
        app_version.created_at, app_version.created_by, NULL as starred, app_version.raw_app, app.labels, app.icon,
        app.sandbox_optional
        FROM app, app_version
        LEFT JOIN app_version_lite ON app_version_lite.id = app_version.id
        WHERE app.path = $1 AND app.workspace_id = $2 AND app_version.id = app.versions[array_upper(app.versions, 1)]",
    )
    .bind(path.to_owned())
    .bind(&w_id)
    .fetch_optional(&mut *tx)
    .await?;

    tx.commit().await?;

    let mut app = not_found_if_none(app_o, "App", path)?;
    // The bundle of the version read here: fetched apart, it could be a later deploy's.
    if app.raw_app {
        app.bundle_secret = Some(compute_bundle_secret(&db, &w_id, &app.versions).await?);
    }
    Ok(Json(app))
}

async fn get_app_history(
    authed: ApiAuthed,
    Extension(user_db): Extension<UserDB>,
    Path((w_id, path)): Path<(String, StripPath)>,
    Query(pagination): Query<Pagination>,
) -> JsonResult<Vec<AppHistory>> {
    let path = path.to_path();
    check_scopes(&authed, || format!("apps:read:{}", &path))?;
    // Unasked-for, this listing stays whole: the deployment-history panel reads it
    // without paging. The diff picker asks for a page.
    let (per_page, offset) = paginate_optional(pagination);
    let mut tx = user_db.begin(&authed).await?;
    // Newest first in deployed order, which is a version's position in `app.versions` and
    // not its `created_at`: the latter is the deploying transaction's start time, so two
    // that overlap can carry it in the opposite order from the one they landed in. A row
    // outside the array never sat in that sequence, so it sorts after the ones that did.
    // Paging happens before the metadata joins, so a page costs its own rows.
    let query_result = sqlx::query!(
        "SELECT a.id as app_id, av.id as version_id, dm.deployment_msg as deployment_msg,
                av.created_by as created_by, av.created_at as created_at
        FROM app a
        JOIN LATERAL (
            SELECT av2.id, COALESCE(v.ord, 0) AS ord
            FROM app_version av2
            LEFT JOIN unnest(a.versions) WITH ORDINALITY AS v(id, ord) ON v.id = av2.id
            WHERE av2.app_id = a.id
            ORDER BY ord DESC, av2.id DESC
            LIMIT $3 OFFSET $4
        ) page ON TRUE
        JOIN app_version av ON av.id = page.id
        LEFT JOIN deployment_metadata dm ON av.id = dm.app_version AND dm.workspace_id = a.workspace_id
        WHERE a.workspace_id = $1 AND a.path = $2
        ORDER BY page.ord DESC",
        w_id,
        path,
        per_page,
        offset,
    )
    .fetch_all(&mut *tx)
    .await?;
    tx.commit().await?;

    let result: Vec<AppHistory> = query_result
        .into_iter()
        .map(|row| AppHistory {
            app_id: row.app_id,
            version: row.version_id,
            deployment_msg: row.deployment_msg,
            created_by: Some(row.created_by),
            created_at: Some(row.created_at),
        })
        .collect();
    return Ok(Json(result));
}

async fn get_latest_version(
    authed: ApiAuthed,
    Extension(user_db): Extension<UserDB>,
    Path((w_id, path)): Path<(String, StripPath)>,
) -> JsonResult<Option<AppHistory>> {
    let path = path.to_path();
    check_scopes(&authed, || format!("apps:read:{}", path))?;
    let mut tx = user_db.begin(&authed).await?;
    // The head is the tail of `app.versions` — the version the runtime serves. Deploys
    // append to it under the app row's lock, whereas `app_version.created_at` is the
    // deploying transaction's start time, so two that overlap can carry it in either
    // order and the newest timestamp is then not the one that landed last.
    let row = sqlx::query!(
        "SELECT a.id as app_id, av.id as version_id, dm.deployment_msg as deployment_msg,
                av.created_by as created_by, av.created_at as created_at
        FROM app a JOIN app_version av
             ON av.id = a.versions[array_upper(a.versions, 1)] AND av.app_id = a.id
        LEFT JOIN deployment_metadata dm ON av.id = dm.app_version AND dm.workspace_id = a.workspace_id
        WHERE a.workspace_id = $1 AND a.path = $2",
        w_id,
        path,
    )
    .fetch_optional(&mut *tx)
    .await?;
    tx.commit().await?;

    if let Some(row) = row {
        let result = AppHistory {
            app_id: row.app_id,
            version: row.version_id,
            deployment_msg: row.deployment_msg,
            created_by: Some(row.created_by),
            created_at: Some(row.created_at),
        };

        return Ok(Json(Some(result)));
    } else {
        return Ok(Json(None));
    }
}

async fn update_app_history(
    authed: ApiAuthed,
    Extension(user_db): Extension<UserDB>,
    Path((w_id, app_id, app_version)): Path<(String, i64, i64)>,
    Json(app_history_update): Json<AppHistoryUpdate>,
) -> Result<()> {
    let mut tx = user_db.begin(&authed).await?;
    // `FOR UPDATE` makes row-level security apply the app's update policies, so only a
    // caller who can edit the app can change its history.
    let app_path = sqlx::query_scalar!(
        "SELECT a.path FROM app a
         WHERE a.id = $1 AND a.workspace_id = $2
           AND EXISTS (SELECT 1 FROM app_version av WHERE av.id = $3 AND av.app_id = a.id)
         FOR UPDATE OF a",
        app_id,
        &w_id,
        app_version,
    )
    .fetch_optional(&mut *tx)
    .await?;

    let Some(app_path) = app_path else {
        tx.commit().await?;
        return Err(Error::NotFound(format!(
            "App with ID {app_id} and version {app_version} not found"
        )));
    };

    check_scopes(&authed, || format!("apps:write:{}", &app_path))?;

    sqlx::query!(
        "INSERT INTO deployment_metadata (workspace_id, path, app_version, deployment_msg) VALUES ($1, $2, $3, $4) ON CONFLICT (workspace_id, path, app_version) WHERE app_version IS NOT NULL DO UPDATE SET deployment_msg = EXCLUDED.deployment_msg",
        w_id,
        app_path,
        app_version,
        app_history_update.deployment_msg,
    )
    .fetch_optional(&mut *tx)
    .await?;
    tx.commit().await?;
    return Ok(());
}

async fn custom_path_exists(
    Extension(db): Extension<DB>,
    Path((w_id, custom_path)): Path<(String, String)>,
) -> JsonResult<bool> {
    let as_workspaced_route = APP_WORKSPACED_ROUTE.load(std::sync::atomic::Ordering::Relaxed);

    let exists =
        sqlx::query_scalar!(
            "SELECT EXISTS(SELECT 1 FROM app WHERE custom_path = $1 AND ($2::TEXT IS NULL OR workspace_id = $2))",
            custom_path,
            if *CLOUD_HOSTED || as_workspaced_route { Some(&w_id) } else { None }
        )
        .fetch_one(&db)
        .await?.unwrap_or(false);
    Ok(Json(exists))
}

async fn get_app_by_id(
    authed: ApiAuthed,
    Extension(user_db): Extension<UserDB>,
    Path((w_id, id)): Path<(String, i64)>,
) -> JsonResult<AppWithLastVersion> {
    let mut tx = user_db.begin(&authed).await?;

    let app_o = sqlx::query_as::<_, AppWithLastVersion>(const_format::concatcp!(
        "SELECT app.id, app.path, app.summary, app.versions, app.policy, app.custom_path,
        app.extra_perms, app_version.value,
        app_version.created_at, app_version.created_by, app_version.raw_app, app.labels,
            ",
        WHOLE_ICON_SQL,
        " AS icon
        FROM app, app_version
        WHERE app_version.id = $1 AND app.id = app_version.app_id AND app.workspace_id = $2"
    ))
    .bind(&id)
    .bind(&w_id)
    .fetch_optional(&mut *tx)
    .await?;
    tx.commit().await?;

    let app = not_found_if_none(app_o, "App", id.to_string())?;

    check_scopes(&authed, || format!("apps:read:{}", &app.path))?;

    Ok(Json(app))
}

async fn get_public_app_by_secret(
    OptAuthed(opt_authed): OptAuthed,
    Extension(user_db): Extension<UserDB>,
    Extension(db): Extension<DB>,
    Path((w_id, secret)): Path<(String, String)>,
) -> JsonResult<AppWithLastVersion> {
    let id = get_id_from_secret(&db, &w_id, secret, None).await?;

    let app_o = sqlx::query_as::<_, AppWithLastVersion>(
        "SELECT app.id, app.path, app.summary, app.versions, app.policy, app.custom_path,
        null as extra_perms, coalesce(app_version_lite.value::json, app_version.value::json) as value,
        app_version.created_at, app_version.created_by, app_version.raw_app, app.labels
        FROM app, app_version
        LEFT JOIN app_version_lite ON app_version_lite.id = app_version.id
        WHERE app.id = $1 AND app.workspace_id = $2 AND app_version.id = app.versions[array_upper(app.versions, 1)]")
        .bind(&id)
        .bind(&w_id)
    .fetch_optional(&db)
    .await?;

    let mut app = not_found_if_none(app_o, "App", id.to_string())?;

    // Confine the app embed token (the only credential handed to untrusted app JS,
    // carrying the viewer's identity + `apps:read:<own path>`) to the app the secret
    // resolves to: without this, app JS could reuse the viewer's identity to read any
    // app it can see by secret via the RLS check below. Scoped to embed tokens only —
    // other callers (anonymous, cookie, plain external JWT) keep their existing access.
    if let Some(authed) = opt_authed.as_ref() {
        if windmill_api_auth::scopes::has_app_embed_sentinel(authed.scopes.as_deref()) {
            check_scopes(authed, || format!("apps:read:{}", app.path))?;
        }
    }

    let policy = serde_json::from_str::<Policy>(app.policy.0.get()).map_err(to_anyhow)?;
    crate::public_app_layer::refuse_anonymous_app_off_public_domain(matches!(
        policy.execution_mode(),
        ExecutionMode::Anonymous
    ))?;

    authorize_app_viewer(
        policy.execution_mode(),
        &app.path,
        id,
        &w_id,
        &user_db,
        &opt_authed,
    )
    .await?;

    // Compute bundle_secret for raw apps
    if app.raw_app {
        app.bundle_secret = Some(compute_bundle_secret(&db, &w_id, &app.versions).await?);
    }

    Ok(Json(app))
}

/// Scopes granted to a short-lived "app embed token". This is the token the
/// app-embedder page hands the (opaque-origin) app iframe at startup so the app
/// never receives the viewer's session cookie. Instead of restricting which
/// routes a *domain* may hit, we restrict which routes the *token* may hit, so
/// that even a malicious or compromised app document can only reach the
/// endpoints an app legitimately needs. The `app_embed` sentinel turns each of
/// these into a strict route allowlist (`app_embed_route_denied`):
/// - `jobs:read`     → by-id job poll/cancel only; enumeration, counts, exports,
///                      and `job_signature`/`resume_urls` are denied, and by-id
///                      reads are confined to the app's own runs.
/// - `app_embed`     → sentinel tagging this as an app embed token (grants nothing).
/// - `resources:run` → resource metadata only (pickers, type schemas), never values.
/// - `users:read`    → `users/whoami` only.
/// - `folders:read`  → `folders/listnames` only.
/// Plus two path-scoped scopes minted per app (see `mint_app_embed_token`):
/// - `apps:read:<path>` → the app's own definition (`apps/get/p/<path>` and
///                      `apps/get/lite/<path>`); no `apps:write`, so management
///                      routes are unreachable.
/// - `apps:run:<path>`  → run THIS app's components (`execute_component`, which
///                      re-checks the path); `apps_u/*` public-serving routes.
pub const APP_EMBED_SCOPES: [&str; 5] = [
    "jobs:read",
    windmill_api_auth::scopes::APP_EMBED_SENTINEL,
    "resources:run",
    "users:read",
    "folders:read",
];

/// How long an app embed token stays valid. The embedder re-mints on demand
/// (e.g. after a `401` from the iframe) so this can stay short.
const APP_EMBED_TOKEN_VALIDITY_HOURS: i64 = 12;

/// Scopes an app author may declare in `Policy::frontend_sdk_scopes`. No `apps:*`
/// scope, so the token cannot reach the mint endpoints and renew itself; the
/// `raw_app_sdk` sentinel narrows the rest (see `scopes.rs`).
pub const FRONTEND_SDK_ALLOWED_SCOPES: [&str; 7] = [
    "jobs:run",
    "jobs:read",
    "users:read",
    "resources:read",
    "variables:read",
    "flow_conversations:read",
    "flow_conversations:write",
];

/// Reject a policy declaring frontend SDK scopes outside the curated list.
/// Enforced on every policy write AND re-checked at mint time, so a policy
/// written by an older/foreign client can't broaden what gets minted.
fn validate_frontend_sdk_scopes_list(scopes: &[String]) -> Result<()> {
    let mut seen = std::collections::HashSet::new();
    for s in scopes {
        if !FRONTEND_SDK_ALLOWED_SCOPES.contains(&s.as_str()) {
            return Err(Error::BadRequest(format!(
                "Invalid frontend SDK scope '{}'. Allowed scopes: {}",
                s,
                FRONTEND_SDK_ALLOWED_SCOPES.join(", ")
            )));
        }
        // The viewer's permission prompt renders these as a keyed list, which a
        // repeat would break. The editor can't produce one; the API/CLI can.
        if !seen.insert(s.as_str()) {
            return Err(Error::BadRequest(format!(
                "Duplicate frontend SDK scope '{}'",
                s
            )));
        }
    }
    Ok(())
}

/// Refuses, at deploy, an inline runnable's tag its workspace may not use, with the message a
/// run gets. Runs check it again: the custom tags can change after the deploy.
async fn check_policy_tags(db: &DB, w_id: &str, policy: &Policy, authed: &ApiAuthed) -> Result<()> {
    if !windmill_common::jobs::tags_restricted_per_workspace() {
        return Ok(());
    }
    let tags = policy
        .triggerables_v2
        .iter()
        .flat_map(|t| t.values())
        .filter_map(|t| t.tag.as_deref())
        .filter(|t| !t.is_empty())
        .collect::<std::collections::BTreeSet<_>>();
    if tags.is_empty() {
        return Ok(());
    }
    let is_super_admin = windmill_api_auth::is_super_admin_authed(db, authed).await?;
    for tag in tags {
        windmill_common::jobs::check_tag_reserved_for_workspace_internal(
            db,
            w_id,
            tag,
            None,
            std::future::ready(w_id.to_string()),
            is_super_admin,
        )
        .await?;
    }
    Ok(())
}

fn validate_frontend_sdk_scopes(policy: &Policy) -> Result<()> {
    if let Some(scopes) = &policy.frontend_sdk_scopes {
        validate_frontend_sdk_scopes_list(scopes)?;
    }
    Ok(())
}

/// Mint the viewer-identity token a raw app's bundle uses for `windmill-client`.
///
/// The CALLER MUST establish that `authed` may hold this app's credential: the
/// viewer endpoints verify read access, `mint_preview_sdk_token` requires
/// `apps:write:<path>`.
async fn mint_raw_app_sdk_token(
    db: &DB,
    w_id: &str,
    app_path: &str,
    authed: &ApiAuthed,
    viewer_token: Option<&str>,
    scopes: &[String],
    job_id: Option<uuid::Uuid>,
) -> Result<(String, chrono::DateTime<chrono::Utc>)> {
    // This credential outlives the request, so an ephemeral job token must not be
    // able to launder itself into one — the reason `users/tokens/create` refuses.
    // The minted scopes do not contain it: they only bound what the token reaches,
    // not the identity it carries without the job's provenance.
    forbid_elevated_job_token(db, &authed.email, job_id).await?;
    // A token without the job's id escapes the "In forks" rule, which applies to job tokens.
    if (job_id.is_some() || authed.job_id.is_some())
        && windmill_common::git_fork_access_oss::is_model_fork(db, w_id).await?
    {
        return Err(Error::NotAuthorized(
            "A job in a fork cannot mint an app SDK token".to_string(),
        ));
    }
    // An embed token represents untrusted app JS; it must not bootstrap a
    // broader SDK credential (same guard as `mint_app_embed_token`).
    if windmill_api_auth::scopes::has_app_embed_sentinel(authed.scopes.as_deref()) {
        return Err(Error::NotAuthorized(
            "App embed tokens cannot mint SDK tokens".to_string(),
        ));
    }
    validate_frontend_sdk_scopes_list(scopes)?;
    // A scope-restricted caller token must not bootstrap a broader-scoped SDK
    // token. No-op for unscoped browser sessions. Checked on the declared scopes
    // only — the sentinel grants nothing and exists to *narrow* the token.
    ensure_scopes_within_caller(authed, Some(scopes))?;
    let mut scopes = scopes.to_vec();
    scopes.push(windmill_api_auth::scopes::RAW_APP_SDK_SENTINEL.to_string());
    let requested_exp =
        chrono::Utc::now() + chrono::Duration::hours(APP_EMBED_TOKEN_VALIDITY_HOURS);
    let (label, expiration) =
        match guest_derived_token_constraints(db, authed, requested_exp).await? {
            Some((label, exp)) => {
                scopes.push(windmill_api_auth::scopes::GUEST_SENTINEL.to_string());
                (label, exp)
            }
            None => (
                format!("{RAW_APP_SDK_TOKEN_LABEL_PREFIX}{app_path}"),
                requested_exp,
            ),
        };
    let token_config = NewToken::new(
        Some(label),
        Some(expiration),
        None,
        Some(scopes),
        Some(w_id.to_string()),
        // Never let an SDK token gain write capability the caller's own
        // session lacks.
        Some(authed.read_only),
    );
    mint_viewer_derived_token(db, w_id, authed, viewer_token, token_config, job_id).await
}

/// Mints an app's embed or SDK token from the viewer's credential. A row in `token`
/// resolves its owner through `usr`, which an external-JWT viewer usually lacks, so
/// such a viewer gets a JWT the instance signs over its own claims instead: same
/// scopes, workspace and label, expiring no later than the viewer's JWT. A guest keeps
/// the row, which its label resolves without `usr`.
async fn mint_viewer_derived_token(
    db: &DB,
    w_id: &str,
    authed: &ApiAuthed,
    viewer_token: Option<&str>,
    mut token_config: NewToken,
    job_id: Option<uuid::Uuid>,
) -> Result<(String, chrono::DateTime<chrono::Utc>)> {
    if let Some(viewer_token) = viewer_token {
        token_config.expiration = windmill_api_auth::expiry_within(
            token_config.expiration,
            windmill_api_auth::caller_credential_expiry(db, authed, viewer_token).await?,
        );
    }
    let requested_exp = token_config
        .expiration
        .ok_or_else(|| Error::internal_err("viewer-derived token without expiry".to_string()))?;
    if !is_ext_jwt_bearer(viewer_token)
        || windmill_api_auth::scopes::has_guest_sentinel(authed.scopes.as_deref())
    {
        let mut tx = db.begin().await?;
        let token = create_token_internal(&mut *tx, db, authed, token_config).await?;
        tx.commit().await?;
        return Ok((token, requested_exp));
    }
    // A JWT cannot carry these; an external-JWT viewer never holds them either.
    if token_config.read_only == Some(true) || authed.allowed_ips.is_some() {
        return Err(Error::internal_err(
            "an external-JWT viewer cannot be held read-only or to networks".to_string(),
        ));
    }
    let viewer_exp = authed.credential_expiry.ok_or_else(|| {
        Error::NotAuthorized("the external JWT carries no expiry to cap on".to_string())
    })?;
    let archived: bool =
        sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM workspace WHERE id = $1 AND deleted)")
            .bind(w_id)
            .fetch_one(db)
            .await?;
    if archived {
        return Err(Error::BadRequest(
            "Cannot create a token for an archived workspace".to_string(),
        ));
    }
    let expiration = requested_exp.min(viewer_exp);
    let expires_in = (expiration - chrono::Utc::now()).num_seconds();
    if expires_in <= 0 {
        return Err(Error::NotAuthorized(
            "the external JWT has expired".to_string(),
        ));
    }
    let token = windmill_common::auth::create_jwt_token_withholding(
        windmill_common::db::Authed::from(authed.clone()),
        w_id,
        expires_in as u64,
        job_id,
        token_config.label.clone(),
        None,
        token_config.scopes.clone(),
        (authed.admin_withheld, authed.super_admin_withheld),
    )
    .await?;
    let grant = windmill_api_auth::TokenAuditGrant {
        label: token_config.label.as_deref(),
        expiration: Some(expiration),
        scopes: token_config.scopes.as_deref(),
        workspace_id: Some(w_id),
        read_only: false,
        allowed_ips: None,
        admin: authed.is_admin && !authed.admin_withheld,
        super_admin: false,
    }
    .params();
    let mut tx = db.begin().await?;
    audit_log(
        &mut *tx,
        authed,
        "users.token.create",
        ActionKind::Create,
        &"global",
        token_config.label.as_deref(),
        Some(windmill_api_auth::audit_params(&grant)),
    )
    .await?;
    tx.commit().await?;
    Ok((token, expiration))
}

fn is_ext_jwt_bearer(viewer_token: Option<&str>) -> bool {
    viewer_token.is_some_and(|t| t.starts_with("jwt_ext_"))
}

/// Label and expiry a token minted *by* a guest session must carry, or `None` for a
/// non-guest minter. The label is what lets it resolve; the caller pushes the `guest`
/// sentinel so every guest control still applies; the expiry is capped at the parent's,
/// since that expiry is a guest's only revocation short of logging out.
async fn guest_derived_token_constraints(
    db: &DB,
    authed: &ApiAuthed,
    requested: chrono::DateTime<chrono::Utc>,
) -> Result<Option<(String, chrono::DateTime<chrono::Utc>)>> {
    if !windmill_api_auth::scopes::has_guest_sentinel(authed.scopes.as_deref()) {
        return Ok(None);
    }
    // A guest JWT carries its own expiry and has no token row to look up; a signed-in
    // guest session is a row found by prefix (MIN is the conservative side of a
    // theoretical prefix collision). Either way the derived token caps on it, never on
    // a fresh interval.
    let parent_exp = if let Some(exp) = authed.credential_expiry {
        exp
    } else {
        let parent: Option<Option<chrono::DateTime<chrono::Utc>>> = sqlx::query_scalar(
            "SELECT MIN(expiration) FROM token WHERE token_prefix = $1 AND email = $2 AND label = $3",
        )
        .bind(authed.token_prefix.as_deref().unwrap_or(""))
        .bind(&authed.email)
        .bind(windmill_common::auth::GUEST_SESSION_LABEL)
        .fetch_optional(db)
        .await?;
        parent.flatten().ok_or_else(|| {
            Error::NotAuthorized("guest session not found or has no expiry".to_string())
        })?
    };
    Ok(Some((
        windmill_common::auth::GUEST_SESSION_LABEL.to_string(),
        requested.min(parent_exp),
    )))
}

async fn can_read_app(db: &DB, authed: &ApiAuthed, w_id: &str, path: &str) -> Result<bool> {
    let mut tx = UserDB::new(db.clone()).begin(authed).await?;
    let readable: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM app WHERE workspace_id = $1 AND path = $2)",
    )
    .bind(w_id)
    .bind(path)
    .fetch_one(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(readable)
}

/// Shared tail of the three embed-token endpoints: which credential the viewer
/// gets. Sandboxed low-code gets the embed token; a sandboxed raw app declaring
/// `frontend_sdk_scopes` gets the SDK token once `sdk_consent` is set — the
/// viewer's answer, not a boundary; the boundary is the scope set.
///
/// The CALLER MUST verify that `opt_authed` may view `app_path`.
pub async fn build_embed_token_response(
    db: &DB,
    w_id: &str,
    app_path: &str,
    raw_app: bool,
    policy: &EmbedPolicyView,
    opt_authed: Option<&ApiAuthed>,
    viewer_token: Option<&str>,
    query: &EmbedTokenQuery,
    job_id: Option<uuid::Uuid>,
) -> Result<EmbedTokenResponse> {
    let sandbox = policy.sandbox
        || query.isolate
        || !viewer_gets_unsandboxed_render(db, w_id, opt_authed, viewer_token).await?;
    // An external JWT's issuer embeds the app it chose, so its viewers are not asked.
    let VersionTrust { version: trust_version, prompt: trust_prompt } = match opt_authed {
        Some(authed) if !sandbox && !is_ext_jwt_bearer(viewer_token) => {
            version_trust(db, w_id, app_path, authed, None, true).await?
        }
        _ => VersionTrust::default(),
    };
    // Only advertise scopes where a token could actually be minted, so the viewer
    // is never shown a permission prompt that can grant nothing: an anonymous
    // visitor has no identity to mint against.
    // Frontend SDK access is sandbox-only: an unsandboxed bundle already runs with
    // the viewer's session, so a prompt there would suggest a boundary that isn't
    // one. A policy still carrying scopes with isolation off is simply inert.
    let sdk_scopes = if raw_app
        && policy.sandbox
        && opt_authed.is_some()
        && !policy.frontend_sdk_scopes.is_empty()
    {
        // An SDK token runs as the viewer, and a guest's session is the ceiling on what
        // it may delegate — the mint enforces that. Advertise only what a guest can
        // actually be granted, so the consent prompt never promises a scope the mint
        // would then refuse.
        let declared = policy.frontend_sdk_scopes.clone();
        let offered = match opt_authed {
            Some(a) if windmill_api_auth::scopes::has_guest_sentinel(a.scopes.as_deref()) => {
                let held = a.scopes.as_deref().unwrap_or_default();
                declared
                    .into_iter()
                    .filter(|sc| held.iter().any(|h| h == sc))
                    .collect::<Vec<_>>()
            }
            _ => declared,
        };
        (!offered.is_empty()).then_some(offered)
    } else {
        None
    };
    let (run_approval, reviewed_version) = match opt_authed {
        // Approving means reviewing the app's code, so only a viewer who can read it is asked.
        // The public routes hand an anonymous app to signed-in members who cannot: their SDK
        // token waits for the scope consent alone.
        Some(authed)
            if (policy.viewer_execution || sdk_scopes.is_some())
                && can_read_app(db, authed, w_id, app_path).await? =>
        {
            match live_app_version(db, w_id, app_path).await? {
                Some((policy_text, Some(d))) => {
                    let full_policy: Policy = serde_json::from_str(&policy_text)?;
                    let review = review_app(db, w_id, app_path, authed, &full_policy, &d).await?;
                    let version = d.id;
                    let prompt = (!review.approved).then(|| RunApprovalPrompt {
                        version,
                        settings_digest: review.review_digest.to_string(),
                        deployed_by: d.deployed_by,
                    });
                    (prompt, Some(version))
                }
                _ => (None, None),
            }
        }
        _ => (None, None),
    };
    let (token, expiration) = if raw_app {
        match (&sdk_scopes, opt_authed) {
            // The SDK token acts as the viewer, so it waits for the same approval as the runs.
            (Some(scopes), Some(authed)) if query.sdk_consent && run_approval.is_none() => {
                let (t, e) = mint_raw_app_sdk_token(
                    db,
                    w_id,
                    app_path,
                    authed,
                    viewer_token,
                    scopes,
                    job_id,
                )
                .await?;
                (Some(t), Some(e))
            }
            _ => (None, None),
        }
    } else if sandbox {
        let resp =
            mint_app_embed_token(db, w_id, app_path, opt_authed, viewer_token, job_id).await?;
        (resp.token, resp.expiration)
    } else {
        (None, None)
    };
    let viewer_email = (sdk_scopes.is_some() || trust_prompt.is_some() || run_approval.is_some())
        .then(|| opt_authed.map(|a| a.email.clone()))
        .flatten();
    // Whoever may view the app sees its icon, image included: a public page's tab draws it, and
    // a visitor with no workspace access cannot fetch it from the workspace's icon route.
    let icon: Option<serde_json::Value> = sqlx::query_scalar(const_format::concatcp!(
        "SELECT ",
        WHOLE_ICON_SQL,
        " FROM app WHERE path = $1 AND workspace_id = $2"
    ))
    .bind(app_path)
    .bind(w_id)
    .fetch_optional(db)
    .await?
    .flatten();
    // The SDK token acts as the viewer for the version reviewed here: the page renders that one
    // only, and asks again for any other it loads.
    let trust_version = trust_version.or(reviewed_version.filter(|_| token.is_some() && raw_app));
    Ok(EmbedTokenResponse {
        token,
        expiration,
        raw_app,
        sandbox,
        app_path: Some(app_path.to_string()),
        workspace_id: Some(w_id.to_string()),
        sdk_scopes,
        viewer_email,
        trust_prompt,
        trust_version,
        icon,
        moved_to: None,
        run_approval,
    })
}

/// Whether an author's `sandbox: false` holds for this viewer. It does only for members of the
/// app's workspace, who are asked to trust its live version first (`trust_prompt`). A non-member
/// (anonymous, a guest, a superadmin of another workspace) has no session there to consent with,
/// and an unsandboxed bundle could wait for one, so the app renders isolated for them whatever
/// its policy says.
///
/// An external JWT (`jwt_ext_`) is a member without a `usr` row: the issuer vouches
/// for it in this workspace, and its auth already refused it for any other.
async fn viewer_gets_unsandboxed_render(
    db: &DB,
    w_id: &str,
    opt_authed: Option<&ApiAuthed>,
    viewer_token: Option<&str>,
) -> Result<bool> {
    let Some(authed) = opt_authed else {
        return Ok(false);
    };
    if windmill_api_auth::scopes::has_guest_sentinel(authed.scopes.as_deref()) {
        return Ok(false);
    }
    if is_ext_jwt_bearer(viewer_token) {
        return Ok(true);
    }
    let trusted: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM usr WHERE workspace_id = $1 AND email = $2 AND NOT disabled)",
    )
    .bind(w_id)
    .bind(&authed.email)
    .fetch_one(db)
    .await?;
    Ok(trusted)
}

#[derive(Default)]
struct VersionTrust {
    /// The version the answer is about: what the caller may render on it, and nothing else.
    version: Option<i64>,
    prompt: Option<TrustPrompt>,
}

/// Whether `authed` is asked before `version` of `app_path` (its live version when `None`) runs
/// with their session: not when they deployed it, nor when no such version exists.
///
/// On the cloud a version of an `unsandboxed` app attributed to them is asked about too: their
/// name on it does not show they deployed it themselves (a job or token can run as them), and
/// their session reaches every workspace of theirs. Without a `deployer_key` the answer holds for
/// that version only.
///
/// `created_by` is a workspace username, which a later member can be given once its holder is
/// removed. So the deployer is the enabled member who held that username when the version was
/// deployed (their row predates it; a rename keeps the row), matched to the viewer by email.
async fn version_trust(
    db: &DB,
    w_id: &str,
    app_path: &str,
    authed: &ApiAuthed,
    version: Option<i64>,
    unsandboxed: bool,
) -> Result<VersionTrust> {
    // The deployer is the account that held `created_by` when the version was deployed: a
    // name reused since then, or a disabled account, never counts.
    let row: Option<(i64, String, Option<String>, Option<String>, String)> = sqlx::query_as(
        "SELECT av.id, av.created_by, u.email,
                u.username || ':' || (extract(epoch FROM u.created_at) * 1000000)::bigint,
                av.value::text
            FROM app a
            JOIN app_version av ON av.app_id = a.id
                AND av.id = COALESCE($3, a.versions[array_upper(a.versions, 1)])
            LEFT JOIN usr u ON u.workspace_id = a.workspace_id AND u.username = av.created_by
                AND NOT u.disabled AND u.created_at <= av.created_at
            WHERE a.workspace_id = $1 AND a.path = $2",
    )
    .bind(w_id)
    .bind(app_path)
    .bind(version)
    .fetch_optional(db)
    .await?;
    Ok(match row {
        None => VersionTrust::default(),
        Some((version, deployed_by, deployer_email, deployer_key, value)) => VersionTrust {
            version: Some(version),
            prompt: {
                let own = deployer_email.as_deref() == Some(authed.email.as_str())
                    && !deployed_by.contains(JOB_DEPLOY_AUTHOR_SEP);
                (!own || (*CLOUD_HOSTED && unsandboxed)).then(|| TrustPrompt {
                    version,
                    deployed_by,
                    deployer_key: if own { None } else { deployer_key },
                    deployed_by_viewer: own,
                    works_isolated: !may_need_main_origin(&value),
                })
            },
        },
    })
}

#[derive(Serialize)]
struct AppEditorTrust {
    /// Set when the caller did not deploy the app's live version: the editors ask, with
    /// the viewer's prompt, before running its code in the page. One answer per version
    /// covers both.
    #[serde(skip_serializing_if = "Option::is_none")]
    trust_prompt: Option<TrustPrompt>,
    /// The version this answer is about: the one asked for, or the live one.
    #[serde(skip_serializing_if = "Option::is_none")]
    version: Option<i64>,
    /// Whether the viewer renders the app isolated for the caller (`build_embed_token_response`),
    /// for the pages that render it outside an editor.
    viewer_isolates: bool,
    viewer_email: String,
}

#[derive(Deserialize)]
struct AppEditorTrustQuery {
    /// The version the editor loaded, when it is not to be asked about the live one.
    version: Option<i64>,
}

/// What the editors need to ask before mounting `path`, whose expressions, frontend scripts
/// and bundle run in the page with the caller's session whatever the app's `sandbox`.
async fn get_app_editor_trust(
    authed: ApiAuthed,
    Extension(db): Extension<DB>,
    Extension(user_db): Extension<UserDB>,
    Path((w_id, path)): Path<(String, StripPath)>,
    Query(query): Query<AppEditorTrustQuery>,
) -> JsonResult<AppEditorTrust> {
    let path = path.to_path();
    check_scopes(&authed, || format!("apps:read:{}", path))?;
    // The answer below is read past the caller's row-level access, so it is only for an app they
    // can read. Any other path, a new app's included, has nothing deployed to ask about.
    let mut tx = user_db.begin(&authed).await?;
    let row: Option<(String, bool)> = sqlx::query_as(
        "SELECT a.policy::text, COALESCE(av.raw_app, false)
            FROM app a
            LEFT JOIN app_version av ON av.app_id = a.id
                AND av.id = COALESCE($3, a.versions[array_upper(a.versions, 1)])
            WHERE a.workspace_id = $1 AND a.path = $2",
    )
    .bind(&w_id)
    .bind(path)
    .bind(query.version)
    .fetch_optional(&mut *tx)
    .await?;
    tx.commit().await?;
    let Some((policy, raw_app)) = row else {
        return Ok(Json(AppEditorTrust {
            trust_prompt: None,
            version: None,
            viewer_isolates: true,
            viewer_email: authed.email.clone(),
        }));
    };
    let policy = parse_embed_policy(&policy)?;
    let viewer_isolates =
        policy.sandbox || !viewer_gets_unsandboxed_render(&db, &w_id, Some(&authed), None).await?;
    // The low-code editor renders the app in this page whatever its `sandbox`; only the raw-app
    // editor isolates a sandboxed app.
    let unsandboxed = !raw_app || !policy.sandbox;
    let trust = version_trust(&db, &w_id, path, &authed, query.version, unsandboxed).await?;
    Ok(Json(AppEditorTrust {
        trust_prompt: trust.prompt,
        version: trust.version,
        viewer_isolates,
        viewer_email: authed.email.clone(),
    }))
}

/// A runnable an app's version starts on the backend: an inline script it carries, or a deployed
/// script or flow its policy names. Frontend scripts run in the page and are not listed.
#[derive(Serialize, PartialEq, Eq, PartialOrd, Ord, Clone)]
struct AppRunnableView {
    /// `inline`, or the `runType` of a runnable named by path (`script`, `flow`, `hubscript`, …).
    kind: String,
    name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    language: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    content: Option<String>,
    /// The version a script runnable is locked to.
    #[serde(skip_serializing_if = "Option::is_none")]
    hash: Option<String>,
    /// Who deployed the version of a runnable named by path that would run.
    #[serde(skip_serializing_if = "Option::is_none")]
    deployed_by: Option<String>,
}

impl AppRunnableView {
    fn label(&self) -> String {
        match &self.path {
            Some(path) => format!("{} {path}", self.kind),
            None => self.name.clone(),
        }
    }
}

/// The inline scripts of an app value. Those named by path come from the policy, which is what
/// decides which ones a run may name (`declared_runnables`).
fn app_inline_runnables(value: &serde_json::Value) -> Vec<AppRunnableView> {
    fn walk(v: &serde_json::Value, out: &mut Vec<AppRunnableView>) {
        match v {
            serde_json::Value::Object(m) => {
                let text = |o: &serde_json::Map<String, serde_json::Value>, k: &str| {
                    o.get(k).and_then(|x| x.as_str()).map(str::to_string)
                };
                if let Some(serde_json::Value::Object(script)) = m.get("inlineScript") {
                    let language = text(script, "language");
                    if let Some(content) = text(script, "content") {
                        if language.as_deref() != Some("frontend") {
                            out.push(AppRunnableView {
                                kind: "inline".to_string(),
                                name: text(m, "name")
                                    .unwrap_or_else(|| "Inline script".to_string()),
                                path: None,
                                language,
                                content: Some(content),
                                hash: None,
                                deployed_by: None,
                            });
                        }
                    }
                }
                m.values().for_each(|v| walk(v, out));
            }
            serde_json::Value::Array(a) => a.iter().for_each(|v| walk(v, out)),
            _ => {}
        }
    }
    let mut out = Vec::new();
    walk(value, &mut out);
    out.sort();
    out.dedup();
    out
}

#[derive(Serialize)]
struct RunnableChanges {
    /// The version the caller approved last.
    since_version: i64,
    added: Vec<String>,
    removed: Vec<String>,
    changed: Vec<String>,
    /// The app's settings (its policy: execution mode, static inputs) changed.
    settings_changed: bool,
}

fn runnable_changes(
    since_version: i64,
    before: &[AppRunnableView],
    after: &[AppRunnableView],
    settings_changed: bool,
) -> RunnableChanges {
    let index = |l: &[AppRunnableView]| -> HashMap<String, Vec<AppRunnableView>> {
        let mut m: HashMap<String, Vec<AppRunnableView>> = HashMap::new();
        for r in l {
            m.entry(r.label()).or_default().push(r.clone());
        }
        m
    };
    let (b, a) = (index(before), index(after));
    let mut added: Vec<String> = a.keys().filter(|k| !b.contains_key(*k)).cloned().collect();
    let mut removed: Vec<String> = b.keys().filter(|k| !a.contains_key(*k)).cloned().collect();
    let mut changed: Vec<String> = a
        .iter()
        .filter(|(k, v)| b.get(*k).is_some_and(|old| old != *v))
        .map(|(k, _)| k.clone())
        .collect();
    added.sort();
    removed.sort();
    changed.sort();
    RunnableChanges { since_version, added, removed, changed, settings_changed }
}

#[derive(Serialize)]
struct AppRunApproval {
    /// Whether the app's runnables run as the caller: it is in Viewer mode, or a raw app whose
    /// bundle gets an SDK token.
    runs_as_viewer: bool,
    /// Nothing to approve: the runnables do not run as the caller, the caller or a current admin
    /// of the workspace deployed this version, or the caller approved it with these settings.
    approved: bool,
    version: i64,
    /// A string: it does not fit in a JavaScript number.
    settings_digest: String,
    deployed_by: String,
    deployed_at: chrono::DateTime<chrono::Utc>,
    /// Who changed its settings since it was deployed, without deploying a version.
    #[serde(skip_serializing_if = "Option::is_none")]
    settings_edited_by: Option<String>,
    runnables: Vec<AppRunnableView>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    sdk_scopes: Vec<String>,
    /// What changed since the version the caller approved last, if any.
    #[serde(skip_serializing_if = "Option::is_none")]
    changes: Option<RunnableChanges>,
}

struct ReadableAppVersion {
    app_id: i64,
    runs_as_viewer: bool,
    sdk_scopes: Vec<String>,
    policy: Policy,
    deployed: DeployedVersion,
    value: String,
}

/// The app's live version, read as the caller: only an app they can read has anything to approve.
async fn readable_app_version(
    authed: &ApiAuthed,
    user_db: &UserDB,
    w_id: &str,
    path: &str,
) -> Result<ReadableAppVersion> {
    let mut tx = user_db.clone().begin(authed).await?;
    let row: Option<(
        i64,
        String,
        i64,
        String,
        chrono::DateTime<chrono::Utc>,
        String,
        bool,
        Option<String>,
        Option<chrono::DateTime<chrono::Utc>>,
    )> = sqlx::query_as(
        "SELECT a.id, a.policy::text, av.id, av.created_by, av.created_at, av.value::text,
                av.raw_app, a.policy_edited_by, a.policy_edited_at
            FROM app a
            JOIN app_version av ON av.id = a.versions[array_upper(a.versions, 1)]
            WHERE a.workspace_id = $1 AND a.path = $2",
    )
    .bind(w_id)
    .bind(path)
    .fetch_optional(&mut *tx)
    .await?;
    tx.commit().await?;
    let (app_id, policy_text, id, deployed_by, deployed_at, value, raw_app, edited_by, edited_at) =
        not_found_if_none(row, "App", path)?;
    let view = parse_embed_policy(&policy_text)?;
    let sdk_scopes = if raw_app && view.sandbox {
        view.frontend_sdk_scopes
    } else {
        vec![]
    };
    Ok(ReadableAppVersion {
        app_id,
        runs_as_viewer: view.viewer_execution || !sdk_scopes.is_empty(),
        sdk_scopes,
        policy: serde_json::from_str(&policy_text)?,
        deployed: DeployedVersion {
            id,
            deployed_by,
            deployed_at,
            settings_digest: settings_digest(&policy_text),
            policy_edited: edited_by.zip(edited_at),
        },
        value,
    })
}

fn runnable_label(key: &str) -> String {
    match key.strip_prefix("script/").and_then(split_pinned_script) {
        // The hash's last characters, as the UI's badge shows them.
        Some((path, hash)) => format!("script {path} (locked to {})", &hash.to_string()[10..]),
        None => key.replacen('/', " ", 1),
    }
}

/// What a viewer reads before approving an app's version to run as them (`run_approval`).
async fn get_app_run_approval(
    authed: ApiAuthed,
    Extension(db): Extension<DB>,
    Extension(user_db): Extension<UserDB>,
    Path((w_id, path)): Path<(String, StripPath)>,
) -> JsonResult<AppRunApproval> {
    let path = path.to_path();
    check_scopes(&authed, || format!("apps:read:{}", path))?;
    let app = readable_app_version(&authed, &user_db, &w_id, path).await?;
    let review = review_app(&db, &w_id, path, &authed, &app.policy, &app.deployed).await?;
    let approved = !app.runs_as_viewer || review.approved;
    let value: serde_json::Value = serde_json::from_str(&app.value)?;
    let inline = app_inline_runnables(&value);
    let mut runnables = inline.clone();
    runnables.extend(review.pins.iter().map(|(key, pin)| {
        let (kind, runnable_path) = key.split_once('/').unwrap_or(("script", key));
        let (runnable_path, hash) = match split_pinned_script(runnable_path) {
            Some((path, hash)) if kind == "script" => (path, Some(hash.to_string())),
            _ => (runnable_path, None),
        };
        AppRunnableView {
            kind: kind.to_string(),
            name: runnable_path.to_string(),
            path: Some(runnable_path.to_string()),
            language: None,
            content: None,
            hash,
            deployed_by: pin.deployer.as_ref().map(|(by, _)| by.clone()),
        }
    }));
    let changes = match review.previous.as_ref().filter(|_| !approved) {
        Some(previous) => {
            let mut changes = if previous.version != app.deployed.id {
                let before: Option<String> = sqlx::query_scalar(
                    "SELECT value::text FROM app_version WHERE id = $1 AND app_id = $2",
                )
                .bind(previous.version)
                .bind(app.app_id)
                .fetch_optional(&db)
                .await?;
                // The version approved may be gone (history pruned): nothing to compare with.
                match before {
                    Some(before) => runnable_changes(
                        previous.version,
                        &app_inline_runnables(&serde_json::from_str(&before)?),
                        &inline,
                        false,
                    ),
                    None => runnable_changes(previous.version, &inline, &inline, false),
                }
            } else {
                runnable_changes(previous.version, &inline, &inline, false)
            };
            changes.settings_changed =
                previous.settings_digest != Some(app.deployed.settings_digest);
            for (key, pin) in &review.pins {
                match previous.runnable_versions.get(key) {
                    None => changes.added.push(runnable_label(key)),
                    Some(v) if *v != pin.version => changes.changed.push(match &pin.deployer {
                        Some((by, _)) => {
                            format!("{} (deployed again by {by})", runnable_label(key))
                        }
                        None => format!("{} (edited)", runnable_label(key)),
                    }),
                    _ => {}
                }
            }
            for key in previous.runnable_versions.keys() {
                if !review.pins.contains_key(key) {
                    changes.removed.push(runnable_label(key));
                }
            }
            Some(changes)
        }
        None => None,
    };
    Ok(Json(AppRunApproval {
        runs_as_viewer: app.runs_as_viewer,
        approved,
        version: app.deployed.id,
        settings_digest: review.review_digest.to_string(),
        deployed_by: app.deployed.deployed_by,
        deployed_at: app.deployed.deployed_at,
        settings_edited_by: app
            .deployed
            .policy_edited
            .as_ref()
            .map(|(by, _)| by.clone()),
        runnables,
        sdk_scopes: app.sdk_scopes,
        changes,
    }))
}

#[derive(Deserialize)]
struct ApproveAppRun {
    /// The version and the `settings_digest` the caller read, which also covers the app's
    /// settings and the versions of the runnables it names: refused once any of those changed.
    version: i64,
    settings_digest: String,
}

async fn approve_app_run(
    authed: ApiAuthed,
    OptTokened { token }: OptTokened,
    Extension(db): Extension<DB>,
    Extension(user_db): Extension<UserDB>,
    Path((w_id, path)): Path<(String, StripPath)>,
    Json(req): Json<ApproveAppRun>,
) -> Result<StatusCode> {
    let path = path.to_path();
    check_scopes(&authed, || format!("apps:read:{}", path))?;
    crate::run_approval::require_interactive(&authed, token.as_deref())?;
    let app = readable_app_version(&authed, &user_db, &w_id, path).await?;
    let review = review_app(&db, &w_id, path, &authed, &app.policy, &app.deployed).await?;
    if req.version != app.deployed.id
        || req.settings_digest.parse::<i64>().ok() != Some(review.review_digest)
    {
        return Err(Error::Generic(
            StatusCode::CONFLICT,
            format!(
                "App {path}, or a script or flow it runs, was deployed again since you read it: \
                 review it again"
            ),
        ));
    }
    let runnable_versions: BTreeMap<String, i64> = review
        .pins
        .iter()
        .map(|(k, pin)| (k.clone(), pin.version))
        .collect();
    let mut tx = db.begin().await?;
    crate::run_approval::record(
        &mut tx,
        &w_id,
        &authed.email,
        crate::run_approval::APP_KIND,
        path,
        app.deployed.id,
        Some(app.deployed.settings_digest),
        Some(&runnable_versions),
    )
    .await?;
    audit_log(
        &mut *tx,
        &authed,
        "apps.run_approve",
        ActionKind::Create,
        &w_id,
        Some(&format!("{path} version {}", app.deployed.id)),
        None,
    )
    .await?;
    tx.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
pub struct PreviewSdkTokenRequest {
    /// The app being edited. May not exist yet (a draft), so this is only used for
    /// the write-scope check and the token label.
    pub path: String,
    /// Scopes from the policy currently being edited, so the preview behaves like
    /// the deployed app instead of the last-deployed policy.
    pub scopes: Vec<String>,
}

/// Mint an SDK token for the raw-app editor's own preview. The author grants it
/// to themselves — minted from their session and capped the same way, so it
/// conveys nothing `users/tokens/create` wouldn't. Scopes come from the request
/// so the preview matches an app whose scopes aren't deployed yet, as
/// `execute_component` already does for editor previews.
/// Gate for an app write only full app authoring allows: low-code apps, whose inline scripts are
/// code, and anything built on a worker.
async fn require_full_apps(db: &DB, w_id: &str, authed: &ApiAuthed, action: &str) -> Result<()> {
    if caller_capabilities(db, w_id, authed).await?.apps != AuthorLevel::Full {
        return Err(Error::PermissionDenied(format!(
            "Your role cannot {action} in this workspace"
        )));
    }
    Ok(())
}

async fn mint_preview_sdk_token(
    authed: ApiAuthed,
    OptJobAuthed { job_id, .. }: OptJobAuthed,
    OptTokened { token: viewer_token }: OptTokened,
    Extension(db): Extension<DB>,
    Path(w_id): Path<String>,
    Json(req): Json<PreviewSdkTokenRequest>,
) -> Result<String> {
    check_operator_can_build(&db, &w_id, &authed, BuilderKind::Apps, "preview raw apps").await?;
    check_scopes(&authed, || format!("apps:write:{}", req.path))?;
    let (token, _expiration) = mint_raw_app_sdk_token(
        &db,
        &w_id,
        &req.path,
        &authed,
        viewer_token.as_deref(),
        &req.scopes,
        job_id,
    )
    .await?;
    Ok(token)
}

/// Query for the embed-token endpoints.
#[derive(Deserialize)]
pub struct EmbedTokenQuery {
    /// Raw apps: the viewer confirmed the SDK-permissions consent banner, so the
    /// viewer-scoped SDK token may actually be minted. Defaults to false — the
    /// first fetch only advertises the declared scopes.
    #[serde(default)]
    pub sdk_consent: bool,
    /// The viewer declined the trust prompt: render isolated even where the app's
    /// policy would run it with the viewer's session.
    #[serde(default)]
    pub isolate: bool,
}

#[derive(Serialize, Default)]
pub struct EmbedTokenResponse {
    /// Narrowly-scoped token for the iframe. `None` for fully anonymous access
    /// (the iframe then calls the public endpoints anonymously).
    pub token: Option<String>,
    pub expiration: Option<chrono::DateTime<chrono::Utc>>,
    /// WIN-2006: raw apps render single-iframe (the bundle is already isolated in
    /// its own opaque iframe), so the viewer skips the opaque-viewer indirection
    /// and the embed token entirely — it loads the app with the page credential.
    #[serde(default)]
    pub raw_app: bool,
    /// Whether the viewer must render the app isolated: the publisher opted in, or
    /// the viewer is not a member of the app's workspace. When false the viewer runs
    /// the app same-origin with its full session.
    #[serde(default)]
    pub sandbox: bool,
    /// WIN-2006: the resolved app path. The embedder uses it (together with
    /// `workspace_id`) to scope the app's backing `localStorage` per app (so
    /// sandboxed apps don't share one store). Not a new disclosure — the viewer
    /// already receives `path` when it loads the app (e.g. `get_public_app_by_secret`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub app_path: Option<String>,
    /// WIN-2006: the resolved workspace. Pairs with `app_path` for the per-app
    /// `localStorage` key so two apps at the same path in different workspaces don't
    /// share a store. For custom-path apps the viewer can't derive this itself.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace_id: Option<String>,
    /// Raw apps: scopes the app policy declares for the frontend SDK token. The
    /// viewer renders these in the permission prompt; `token` stays `None` until
    /// the endpoint is re-called with `sdk_consent=true`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sdk_scopes: Option<Vec<String>>,
    /// The caller's own email, so the viewer can key its stored "do not ask
    /// again" per person — that localStorage is shared across everyone using the
    /// browser. Set alongside `sdk_scopes` and `trust_prompt`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub viewer_email: Option<String>,
    /// Set when the app runs with this viewer's session and the viewer did not deploy
    /// its live version: the viewer is asked to trust it before its code runs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trust_prompt: Option<TrustPrompt>,
    /// The version `trust_prompt` (or its absence) was decided on, when the app renders with the
    /// viewer's session: the viewer renders that version only, and asks again for any other.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trust_version: Option<i64>,
    /// The app's icon, an image with its data URL.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<serde_json::Value>,
    /// The domain this anonymous app moved to, when asked for off it: the response then carries
    /// nothing else.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub moved_to: Option<String>,
    /// Set when the app's runnables would run as this viewer (Viewer mode, or a raw app's SDK
    /// token) and the viewer has yet to approve its live version: the app is not rendered until
    /// they do, through `apps/run_approval`, and its runs are refused meanwhile.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_approval: Option<RunApprovalPrompt>,
}

#[derive(Serialize)]
pub struct RunApprovalPrompt {
    pub version: i64,
    /// A string: it does not fit in a JavaScript number.
    pub settings_digest: String,
    pub deployed_by: String,
}

#[derive(Serialize)]
pub struct TrustPrompt {
    pub version: i64,
    pub deployed_by: String,
    /// The deploying member's account: their username and when that account joined the
    /// workspace, which a username given to someone else later never repeats. A viewer's
    /// answer is remembered under it, so it covers what that member deploys next. Absent when
    /// the account that deployed the version is gone or disabled: the answer is then kept for
    /// this version only.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub deployer_key: Option<String>,
    /// The version is attributed to the viewer: asked about on the cloud only, for this version.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub deployed_by_viewer: bool,
    /// The app's code shows no use of what only the page's origin gives (its cookies,
    /// storage, address or API): the viewer then opens it isolated without asking.
    pub works_isolated: bool,
}

/// Whether an app's code, as deployed, may use what an isolated render takes away. A
/// conservative scan of its value: a match only means it is asked about rather than isolated.
fn may_need_main_origin(value: &str) -> bool {
    lazy_static::lazy_static! {
        static ref MAIN_ORIGIN: regex::Regex = regex::Regex::new(
            r"(?i)document\.cookie|localstorage|sessionstorage|indexeddb|\b(top|parent|opener)\s*\.\s*(location|document|window|postmessage)|window\s*\.\s*(top|parent|opener)\b|/api/|customcomponent"
        ).unwrap();
    }
    MAIN_ORIGIN.is_match(value)
}

/// Mint a short-lived, narrowly-scoped embed token for `app_path` when a caller
/// is authenticated. When `opt_authed` is `None` (anonymous access to an
/// anonymous app) no token is minted and the iframe relies on the public
/// endpoints.
///
/// The CALLER MUST verify the viewer's access to `app_path` before calling: this
/// mints a token on behalf of `opt_authed` unconditionally (DB access remains
/// gated by the viewer's own RLS, but the token's existence is not access-checked
/// here). All current call sites (`get_app_embed_token`,
/// `get_app_embed_token_for_path`, and the EE custom-path variant) do this.
///
/// Scope confinement IS enforced here: the minted scopes must be within the
/// caller's own (`ensure_scopes_within_caller`), so a scope-restricted bearer
/// token cannot bootstrap a broader-scoped embed token. For the normal caller —
/// an unscoped browser session — this is a no-op and the mint is purely
/// narrowing.
pub async fn mint_app_embed_token(
    db: &DB,
    w_id: &str,
    app_path: &str,
    opt_authed: Option<&ApiAuthed>,
    viewer_token: Option<&str>,
    job_id: Option<uuid::Uuid>,
) -> Result<EmbedTokenResponse> {
    let token_and_exp = if let Some(authed) = opt_authed {
        // This credential outlives the request and carries the job's identity without
        // the job's provenance, so an elevated job token must not mint one, whatever
        // its scopes (GHSA-hfh4-cx4h-3fcr).
        forbid_elevated_job_token(db, &authed.email, job_id).await?;
        // An app embed token represents untrusted app JS in the sandboxed iframe; it
        // must never reach this mint path to renew itself. The 12h expiry is the
        // blast-radius cap on a leaked embed token, and `ensure_scopes_within_caller`
        // below would pass a same-scoped renewal (the requested scopes equal the
        // caller's own), making the credential indefinitely self-renewable. Refresh
        // minting is the trusted embedder session/JWT's job.
        if windmill_api_auth::scopes::has_app_embed_sentinel(authed.scopes.as_deref()) {
            return Err(Error::NotAuthorized(
                "App embed tokens cannot mint or renew embed tokens".to_string(),
            ));
        }
        let requested_exp =
            chrono::Utc::now() + chrono::Duration::hours(APP_EMBED_TOKEN_VALIDITY_HOURS);
        let mut scopes: Vec<String> = APP_EMBED_SCOPES
            .iter()
            .filter(|s| **s != windmill_api_auth::scopes::APP_EMBED_SENTINEL)
            .map(|s| s.to_string())
            .collect();
        // Path-scoped read so the app can fetch its OWN definition (apps/get/p,
        // which the in-workspace sandboxed viewer uses) — but no other app's. The
        // public viewer fetches via apps_u/public_app and doesn't rely on this.
        scopes.push(format!("apps:read:{app_path}"));
        // Path-scoped run (NOT unqualified `apps:run`) so the token can only execute
        // THIS app's components: `execute_component` re-checks `apps:run:<path>` for
        // the requested app, so the token can't drive another app's runnables.
        scopes.push(format!("apps:run:{app_path}"));
        // A scope-restricted caller token must not bootstrap a broader-scoped
        // embed token (`create_token_internal` deliberately does not check this
        // itself). Checked on the real scopes only: a sentinel is a one-part string
        // that `ScopeDefinition::from_scope_string` rejects, so leaving it in the
        // requested set makes this fail outright for any scoped caller — which a
        // guest session is. `mint_raw_app_sdk_token` has the same shape.
        ensure_scopes_within_caller(authed, Some(&scopes))?;
        scopes.push(windmill_api_auth::scopes::APP_EMBED_SENTINEL.to_string());
        let (label, expiration) =
            match guest_derived_token_constraints(db, authed, requested_exp).await? {
                Some((label, exp)) => {
                    scopes.push(windmill_api_auth::scopes::GUEST_SENTINEL.to_string());
                    (label, exp)
                }
                None => (
                    format!("{APP_EMBED_TOKEN_LABEL_PREFIX}{app_path}"),
                    requested_exp,
                ),
            };
        let token_config = NewToken::new(
            Some(label),
            Some(expiration),
            None,
            Some(scopes),
            Some(w_id.to_string()),
            // Never let an embed token gain write capability the caller's own
            // session lacks.
            Some(authed.read_only),
        );
        Some(mint_viewer_derived_token(db, w_id, authed, viewer_token, token_config, job_id).await?)
    } else {
        None
    };

    Ok(EmbedTokenResponse {
        token: token_and_exp.as_ref().map(|(t, _)| t.clone()),
        expiration: token_and_exp.map(|(_, e)| e),
        raw_app: false,
        sandbox: false,
        app_path: Some(app_path.to_string()),
        workspace_id: Some(w_id.to_string()),
        sdk_scopes: None,
        viewer_email: None,
        trust_prompt: None,
        trust_version: None,
        icon: None,
        moved_to: None,
        run_approval: None,
    })
}

#[derive(Serialize)]
pub struct GuestEntry {
    /// The workspace and app path to name when starting a guest sign-in. The
    /// workspace is redundant on the secret route and load-bearing on the custom-path
    /// one, which may not carry it in its URL.
    pub workspace_id: String,
    pub app_path: String,
}

/// Whether the app behind this share secret admits guests, and under what path.
///
/// Unauthenticated on purpose: it is what a signed-out visitor reads to learn that
/// signing in would get them in. It discloses only the app's path, to a caller who
/// already holds the share secret — the secret is the capability here. A 404 when the
/// app is not open to guests, so it says nothing about apps that are not.
async fn get_guest_entry(
    Extension(db): Extension<DB>,
    Path((w_id, secret)): Path<(String, String)>,
) -> JsonResult<GuestEntry> {
    let id = get_id_from_secret(&db, &w_id, secret, None).await?;
    let app = sqlx::query!(
        "SELECT path FROM app WHERE id = $1 AND workspace_id = $2",
        id,
        &w_id
    )
    .fetch_optional(&db)
    .await?;
    let app = not_found_if_none(app, "App", id.to_string())?;
    if !windmill_common::workspaces::guest_app_admits(&db, &w_id, &app.path).await? {
        return Err(Error::NotFound("App is not open to guests".to_string()));
    }
    Ok(Json(GuestEntry { workspace_id: w_id, app_path: app.path }))
}

/// Issue an embed token for a public app addressed by its (secret) share id.
/// Mirrors the access check in [`get_public_app_by_secret`]: anonymous apps are
/// reachable without auth, otherwise the caller must be logged in and have read
/// access to the app.
async fn get_app_embed_token(
    OptAuthed(opt_authed): OptAuthed,
    // Resolved from the token when there is one: this endpoint serves anonymous
    // viewers too, so it cannot take an extractor that requires auth.
    OptTokened { token }: OptTokened,
    windmill_common::client_ip::ClientIp(client_ip): windmill_common::client_ip::ClientIp,
    Extension(cache): Extension<Arc<AuthCache>>,
    Extension(user_db): Extension<UserDB>,
    Extension(db): Extension<DB>,
    Path((w_id, secret)): Path<(String, String)>,
    Query(sdk_query): Query<EmbedTokenQuery>,
) -> JsonResult<EmbedTokenResponse> {
    let job_id = match token.as_deref() {
        Some(t) => cache
            .get_opt_job_authed(Some(w_id.clone()), t, client_ip)
            .await
            .and_then(|x| x.job_id),
        None => None,
    };
    let id = get_id_from_secret(&db, &w_id, secret, None).await?;

    let app = sqlx::query!(
        "SELECT a.path, a.policy::text as policy, a.versions[array_upper(a.versions, 1)] as version, av.raw_app as raw_app
         FROM app a JOIN app_version av ON av.id = a.versions[array_upper(a.versions, 1)]
         WHERE a.id = $1 AND a.workspace_id = $2",
        id,
        &w_id
    )
    .fetch_optional(&db)
    .await?;
    let app = not_found_if_none(app, "App", id.to_string())?;
    let raw_app = app.raw_app;
    let policy_str = app
        .policy
        .ok_or_else(|| Error::internal_err("App policy missing".to_string()))?;
    // Lenient field-level read instead of a strict `Policy` parse: a legacy app
    // whose stored policy predates newer required fields must still resolve to
    // its (unsandboxed) render here rather than erroring out of the viewer.
    let policy = parse_embed_policy(&policy_str)?;
    if let Some(resp) =
        crate::public_app_layer::anonymous_app_moved(policy.anonymous_execution, id)?
    {
        return Ok(Json(resp));
    }

    let authed_for_token = if policy.anonymous_execution {
        // Anonymous app: still mint a scoped token if the viewer happens to be
        // logged in (so the app sees their identity), otherwise stay anonymous. A
        // guest's session names another app and cannot contain this one's scopes,
        // so it renders anonymously here rather than being refused.
        opt_authed.filter(|a| !windmill_api_auth::scopes::has_guest_sentinel(a.scopes.as_deref()))
    } else {
        let mode = if policy.guest_execution {
            ExecutionMode::Guest
        } else {
            ExecutionMode::Publisher
        };
        authorize_app_viewer(mode, &app.path, id, &w_id, &user_db, &opt_authed).await?;
        opt_authed
    };

    let resp = build_embed_token_response(
        &db,
        &w_id,
        &app.path,
        raw_app,
        &policy,
        authed_for_token.as_ref(),
        token.as_deref(),
        &sdk_query,
        job_id,
    )
    .await?;
    Ok(Json(resp))
}

/// Minimal, lenient view of an app policy for the embed-token endpoints
/// (WIN-2006). Reads only the fields the sandbox decision needs, via
/// `serde_json::Value`, so a legacy policy that no longer satisfies the strict
/// [`Policy`] struct (e.g. `triggerables_v2` entries predating now-required
/// fields) still renders instead of failing the viewer with "Not found".
/// A missing/unknown `execution_mode` is treated as NOT anonymous — the
/// strictest access interpretation.
pub struct EmbedPolicyView {
    pub anonymous_execution: bool,
    /// Open to anyone the identity provider authenticates. Like
    /// `anonymous_execution`, an unknown mode reads as `false` — the strict side.
    pub guest_execution: bool,
    pub sandbox: bool,
    /// Raw apps: author-declared scopes for the frontend SDK token; empty when
    /// the app doesn't use the frontend SDK (non-string entries are ignored).
    pub frontend_sdk_scopes: Vec<String>,
    /// The runnables run as the viewer.
    pub viewer_execution: bool,
}

pub fn parse_embed_policy(policy_str: &str) -> Result<EmbedPolicyView> {
    let v: serde_json::Value = serde_json::from_str(policy_str).map_err(to_anyhow)?;
    Ok(EmbedPolicyView {
        anonymous_execution: v.get("execution_mode").and_then(|m| m.as_str()) == Some("anonymous"),
        guest_execution: v.get("execution_mode").and_then(|m| m.as_str()) == Some("guest"),
        viewer_execution: v.get("execution_mode").and_then(|m| m.as_str()) == Some("viewer"),
        // Only an explicit `false` renders unsandboxed: the migration that introduced
        // `app.sandbox_optional` wrote it on every app that was not sandboxed then.
        sandbox: v.get("sandbox").and_then(|b| b.as_bool()) != Some(false),
        frontend_sdk_scopes: v
            .get("frontend_sdk_scopes")
            .and_then(|s| s.as_array())
            .map(|a| {
                a.iter()
                    .filter_map(|x| x.as_str().map(|s| s.to_string()))
                    .collect()
            })
            .unwrap_or_default(),
    })
}

/// Authenticated, path-based embed token for the in-workspace app viewer
/// (WIN-2006). Mirrors [`get_app_embed_token`] but keyed by app path and gated by
/// the caller's read access (RLS), so the logged-in `/apps/get` viewer can render
/// the app sandboxed — isolated from the member's full session — using the same
/// scoped token. Raw apps get no token (single-iframe with the page credential).
async fn get_app_embed_token_for_path(
    authed: ApiAuthed,
    OptJobAuthed { job_id, .. }: OptJobAuthed,
    OptTokened { token }: OptTokened,
    Extension(user_db): Extension<UserDB>,
    Extension(db): Extension<DB>,
    Path((w_id, path)): Path<(String, StripPath)>,
    Query(sdk_query): Query<EmbedTokenQuery>,
) -> JsonResult<EmbedTokenResponse> {
    let path = path.to_path();
    check_scopes(&authed, || format!("apps:read:{}", path))?;
    // RLS: the caller must have read access to this app, otherwise it's not found.
    let mut tx = user_db.begin(&authed).await?;
    let app = sqlx::query!(
        "SELECT a.policy::text as policy, a.versions[array_upper(a.versions, 1)] as version, av.raw_app as raw_app
         FROM app a JOIN app_version av ON av.id = a.versions[array_upper(a.versions, 1)]
         WHERE a.path = $1 AND a.workspace_id = $2",
        path,
        &w_id
    )
    .fetch_optional(&mut *tx)
    .await?;
    tx.commit().await?;
    let app = not_found_if_none(app, "App", path)?;
    let raw_app = app.raw_app;
    let policy_str = app
        .policy
        .ok_or_else(|| Error::internal_err("App policy missing".to_string()))?;
    // Lenient parse — see [`get_app_embed_token`] for the rationale (identical here).
    let policy = parse_embed_policy(&policy_str)?;

    let mut resp = build_embed_token_response(
        &db,
        &w_id,
        path,
        raw_app,
        &policy,
        Some(&authed),
        token.as_deref(),
        &sdk_query,
        job_id,
    )
    .await?;
    // The app's own page in the workspace reads the icon with the app, and keeps the image out
    // of a response it asks for again on every token refresh.
    resp.icon = None;
    Ok(Json(resp))
}

async fn get_id_from_secret(
    db: &DB,
    w_id: &str,
    secret: String,
    prefix: Option<&str>,
) -> Result<i64> {
    let invalid = || Error::BadRequest("Invalid secret".to_string());
    // A workspace with no key does not exist. Answer it as any other invalid secret, so these
    // unauthenticated routes do not tell which workspaces exist.
    let Some(mc) = try_build_crypt(db, w_id).await? else {
        return Err(invalid());
    };
    id_from_secret(&mc, &secret, prefix).ok_or_else(invalid)
}

/// The secret comes from the URL of unauthenticated routes, so every way it can be invalid
/// must produce the same response: a caller must never learn why a secret was rejected.
fn id_from_secret(
    mc: &magic_crypt::MagicCrypt256,
    secret: &str,
    prefix: Option<&str>,
) -> Option<i64> {
    let decrypted = mc.decrypt_bytes_to_bytes(&hex::decode(secret).ok()?).ok()?;
    let plaintext = String::from_utf8(decrypted).ok()?;
    match prefix {
        Some(prefix) => plaintext.strip_prefix(prefix)?.parse().ok(),
        None => plaintext.parse().ok(),
    }
}

async fn get_public_resource(
    Extension(db): Extension<DB>,
    Path((w_id, path)): Path<(String, StripPath)>,
) -> JsonResult<Option<serde_json::Value>> {
    let path = path.to_path();

    // This endpoint is unauthenticated (anonymous public apps must fetch their
    // theme and form schemas). Both branches MUST stay tightly constrained to
    // the non-sensitive resource types they serve, otherwise an unauthenticated
    // caller could read the raw value of any resource at the given path.
    let res = if path.starts_with("f/app_themes/") {
        sqlx::query_scalar!(
            "SELECT value from resource WHERE path = $1 AND workspace_id = $2 AND resource_type = 'app_theme'",
            path.to_owned(),
            &w_id
        )
        .fetch_optional(&db)
        .await?
    } else {
        sqlx::query_scalar!(
            "SELECT value from resource WHERE path = $1 AND workspace_id = $2 AND resource_type = 'json_schema'",
            path.to_owned(),
            &w_id
        )
        .fetch_optional(&db)
        .await?
    };

    Ok(Json(res.flatten()))
}

async fn get_secret_id(
    authed: ApiAuthed,
    Extension(user_db): Extension<UserDB>,
    Extension(db): Extension<DB>,
    Path((w_id, path)): Path<(String, StripPath)>,
) -> Result<String> {
    let path = path.to_path();
    check_scopes(&authed, || format!("apps:read:{}", path))?;
    let mut tx = user_db.begin(&authed).await?;

    let id_o = sqlx::query_scalar!(
        "SELECT app.id FROM app
        WHERE app.path = $1 AND app.workspace_id = $2",
        path,
        &w_id
    )
    .fetch_optional(&mut *tx)
    .await?;
    tx.commit().await?;

    let id = not_found_if_none(id_o, "App", path.to_string())?;

    let mc = build_crypt(&db, &w_id).await?;

    let hx = hex::encode(mc.encrypt_str_to_bytes(id.to_string()));

    Ok(hx)
}

const BUNDLE_SECRET_PREFIX: &str = "bundle_";

pub async fn compute_bundle_secret(db: &DB, w_id: &str, versions: &[i64]) -> Result<String> {
    let version_id = versions
        .last()
        .ok_or_else(|| Error::internal_err("App has no versions".to_string()))?;
    let mc = build_crypt(db, w_id).await?;
    let hx =
        hex::encode(mc.encrypt_str_to_bytes(format!("{}{}", BUNDLE_SECRET_PREFIX, version_id)));
    Ok(hx)
}

async fn get_latest_version_secret_id(
    authed: ApiAuthed,
    Extension(user_db): Extension<UserDB>,
    Extension(db): Extension<DB>,
    Path((w_id, path)): Path<(String, StripPath)>,
) -> Result<String> {
    let path = path.to_path();
    check_scopes(&authed, || format!("apps:read:{}", path))?;
    let mut tx = user_db.begin(&authed).await?;

    let id_o = sqlx::query_scalar!(
        "SELECT app.versions[array_upper(app.versions, 1)] FROM app
        WHERE app.path = $1 AND app.workspace_id = $2",
        path,
        &w_id
    )
    .fetch_optional(&mut *tx)
    .await?
    .flatten();

    tx.commit().await?;

    let id = not_found_if_none(id_o, "App", path.to_string())?;

    let mc = build_crypt(&db, &w_id).await?;

    let hx = hex::encode(mc.encrypt_str_to_bytes(format!("{}{}", BUNDLE_SECRET_PREFIX, id)));

    Ok(hx)
}

#[cfg(all(feature = "enterprise", feature = "parquet"))]
pub(crate) fn app_bundle_object_path(w_id: &str, version: i64, file_type: &str) -> String {
    format!("/app_bundles/{w_id}/{version}.{file_type}")
}

async fn store_raw_app_file<'a>(
    w_id: &str,
    id: &i64,
    file_type: &str,
    data: bytes::Bytes,
    tx: &mut sqlx::Transaction<'a, sqlx::Postgres>,
) -> Result<()> {
    #[cfg(all(feature = "enterprise", feature = "parquet"))]
    {
        let object_store = windmill_object_store::get_object_store().await;

        let path = app_bundle_object_path(w_id, *id, file_type);

        if let Some(os) = object_store {
            if let Err(e) = os
                .put(
                    &windmill_object_store::object_store_reexports::Path::from(path.clone()),
                    data.into(),
                )
                .await
            {
                tracing::error!("Failed to put snapshot to s3 at {path}: {:?}", e);
                return Err(windmill_common::error::Error::ExecutionErr(format!(
                    "Failed to put {path} to s3"
                )));
            }
            tracing::info!("Successfully put snapshot to s3 at {path}");
            return Ok(());
        }
    }

    sqlx::query!(
        "INSERT INTO app_bundles (app_version_id, w_id, file_type, data) VALUES ($1, $2, $3, $4)",
        id,
        w_id,
        file_type,
        data.to_vec()
    )
    .execute(&mut **tx)
    .await?;

    Ok(())
}
/// A builder app write is held to one set of rules whether it deploys or saves a draft: the
/// editor previews a draft as whoever opens it, and an admin may deploy it as it stands. A deploy
/// fills in what a draft must state, since it stores the policy it checked.
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum BuilderAppWrite {
    Deploy,
    Draft,
}

/// Holds an app to sandbox isolation unless it is marked `app.sandbox_optional`: set by the
/// migration on every app that was not sandboxed then, kept by fork, restore and rename, and
/// dropped when an update converts the app to a kind it never had.
/// `sandbox_optional` is read from the stored row, never from the request.
fn require_isolation_unless_optional(
    path: &str,
    policy: &mut Policy,
    sandbox_optional: bool,
) -> Result<()> {
    if sandbox_optional {
        return Ok(());
    }
    if policy.sandbox == Some(false) {
        return Err(Error::BadRequest(new_apps_run_isolated_message(path)));
    }
    policy.sandbox = Some(true);
    Ok(())
}

pub(crate) fn new_apps_run_isolated_message(path: &str) -> String {
    format!(
        "App {path} runs isolated and cannot turn it off, so `sandbox: false` is not accepted. \
         Remove it from the policy. A full-code app reaches Windmill through the frontend SDK \
         token and the scopes it declares; a low-code app through its components."
    )
}

/// The half of the builder-app check that needs no DB (see `docs/operator-builder-rights.md`).
/// Returns every runnable the app can invoke, as `(kind, path)`, from both the policy's
/// triggerables and the value's path runnables: they are not the same list.
fn check_operator_composed_app(
    write: BuilderAppWrite,
    raw_app: bool,
    value: Option<&RawValue>,
    policy: Option<&mut Policy>,
) -> Result<Vec<(AppRunnableKind, String)>> {
    let verb = if write == BuilderAppWrite::Deploy {
        "deploy"
    } else {
        "save"
    };
    if !raw_app {
        return Err(Error::PermissionDenied(
            "Operators with builder rights can only author full-code apps".to_string(),
        ));
    }
    let mut referenced: Vec<(AppRunnableKind, String)> = Vec::new();
    if let Some(value) = value {
        // The text stored, NULs stripped: a stripped NUL can rename a key into one this reads.
        let value: serde_json::Value =
            serde_json::from_str(&strip_json_nul(value.get())).map_err(to_anyhow)?;
        if app_value_has_inline_script(&value) {
            return Err(Error::PermissionDenied(format!(
                "Operators with builder rights cannot {verb} an app carrying inline scripts"
            )));
        }
        referenced.extend(app_value_runnable_paths(&value)?);
    }
    let Some(policy) = policy else {
        return Err(match write {
            BuilderAppWrite::Deploy => Error::BadRequest(
                "Operators with builder rights must deploy an app with its policy".to_string(),
            ),
            BuilderAppWrite::Draft => Error::PermissionDenied(
                "Operators with builder rights can only save sandboxed apps".to_string(),
            ),
        });
    };
    // Every deploy of a draft rebuilds `triggerables_v2` from the runnables, so a draft's copy,
    // stale since the last deploy, must not block autosave. A deploy path that skips the rebuild
    // must stop exempting it here.
    if write == BuilderAppWrite::Draft {
        policy.triggerables_v2 = None;
    }
    referenced.extend(checked_policy_runnable_paths(policy)?);
    match (policy.sandbox, write) {
        (Some(true), _) => {}
        (None, BuilderAppWrite::Deploy) => policy.sandbox = Some(true),
        _ => {
            return Err(Error::PermissionDenied(format!(
                "Operators with builder rights can only {verb} sandboxed apps"
            )))
        }
    }

    // Viewer mode would make the triggerables collected above non-exhaustive (see the docs), and
    // the deploy panel shows it as members-only, so an admin deploying a draft would not see it.
    // An omitted mode is resolved by the deploy: create's default, or on update the deployed mode,
    // which `update_app_internal` turns into `Publisher` for a builder when it is `Viewer`.
    if policy.stated_execution_mode() == Some(ExecutionMode::Viewer) {
        return Err(Error::PermissionDenied(format!(
            "Operators with builder rights cannot {verb} an app that runs as its viewer"
        )));
    }

    referenced.sort();
    referenced.dedup();
    Ok(referenced)
}

/// The runnables a builder app's policy authorizes, as `(kind, path)`; refuses a policy that
/// pins inline code.
fn checked_policy_runnable_paths(policy: &Policy) -> Result<Vec<(AppRunnableKind, String)>> {
    // A `rawscript/<sha>` triggerable is the deployed app's authorization to run caller-supplied
    // `raw_code` hashing to it: pinning one hands a builder arbitrary code execution through an
    // app whose value passed the inline-script check. A composition-only app has none.
    fn pins_raw_script<T>(map: &Option<HashMap<String, T>>) -> bool {
        map.iter()
            .flat_map(|m| m.keys())
            .any(|k| k.starts_with("rawscript/") || k.contains(":rawscript/"))
    }
    if pins_raw_script(&policy.triggerables) || pins_raw_script(&policy.triggerables_v2) {
        return Err(Error::PermissionDenied(
            "Operators with builder rights cannot save or deploy an app whose policy pins inline code"
                .to_string(),
        ));
    }
    // `execute_component` looks up `{component}:{path}` with an unrestricted component, so every
    // colon is a possible split (`a:b:script/x` resolves for `component = "a:b"`): check every
    // suffix that parses as a runnable. That copies a key once per colon, so bound the key first:
    // a 255-char path plus a component name is far below the cap.
    const MAX_KEY_LEN: usize = 512;
    let keys = || {
        policy
            .triggerables
            .iter()
            .flat_map(|t| t.keys())
            .chain(policy.triggerables_v2.iter().flat_map(|t| t.keys()))
    };
    if keys().any(|k| k.len() > MAX_KEY_LEN) {
        return Err(Error::BadRequest(format!(
            "App policy triggerable keys must be at most {MAX_KEY_LEN} bytes"
        )));
    }
    Ok(keys()
        .flat_map(|key| {
            std::iter::once(key.as_str())
                .chain(key.match_indices(':').map(|(i, _)| &key[i + 1..]))
                .filter_map(|candidate| {
                    [
                        ("script/", AppRunnableKind::Script),
                        ("flow/", AppRunnableKind::Flow),
                        ("agent/", AppRunnableKind::Agent),
                    ]
                    .into_iter()
                    .find_map(|(prefix, kind)| {
                        candidate
                            .strip_prefix(prefix)
                            .map(|p| (kind, p.to_string()))
                    })
                })
                .collect::<Vec<_>>()
        })
        .collect())
}

/// Runs on every app write by an operator with builder rights, from inside the create/update
/// internals so both raw-app endpoints are covered by one check.
///
/// `execute_component` resolves the runnable it picks with the root DB handle, so a path the
/// builder cannot read would still run, and in a `Viewer` app it would run as whoever opened it.
/// RLS on this transaction is the check; refusing `Viewer` above is what makes it exhaustive.
pub(crate) async fn validate_operator_composed_app(
    authed: &ApiAuthed,
    db: &DB,
    user_db: &UserDB,
    w_id: &str,
    write: BuilderAppWrite,
    raw_app: bool,
    value: Option<&RawValue>,
    policy: Option<&mut Policy>,
) -> Result<()> {
    // A deploy resets the run identity to its builder (unless they are in `wm_deployers`, see
    // docs/operator-builder-rights.md); a draft keeps whatever it names, which an admin's
    // one-click draft deploy preserves without showing it.
    if let (BuilderAppWrite::Draft, Some(policy)) = (write, policy.as_deref()) {
        if policy_runs_as_another(policy, authed) {
            return Err(Error::PermissionDenied(
                "Operators with builder rights cannot save an app that runs as someone else"
                    .to_string(),
            ));
        }
    }
    // Each version carries its own grants. A deployed app runs the policy's pins and the editor's
    // preview the value's. A draft's policy is stale and rebuilt on deploy, so only its value counts.
    let mut pinned: Vec<ScriptHash> = policy
        .as_deref()
        .filter(|_| write != BuilderAppWrite::Draft)
        .and_then(|p| p.triggerables_v2.as_ref())
        .into_iter()
        .flat_map(|t| t.values().filter_map(|t| t.hash))
        .collect();
    if let Some(value) = value {
        pinned.extend(app_value_pinned_scripts(value)?.into_iter().map(|(_, h)| h));
    }
    let referenced = check_operator_composed_app(write, raw_app, value, policy)?;
    // A Hub path has no workspace row to be readable in: it is held to the rule for naming one.
    let mut in_workspace = Vec::with_capacity(referenced.len());
    let mut hub_runnables = vec![];
    for (kind, path) in referenced {
        if kind != AppRunnableKind::Agent {
            let runnable = RunnableRef::from_path(&path, kind == AppRunnableKind::Flow)?;
            if runnable.path().starts_with("hub/") {
                hub_runnables.push(runnable);
                continue;
            }
        }
        in_workspace.push((kind, path));
    }
    windmill_api_auth::composed::check_builder_can_name_hub(&hub_runnables, authed, db, w_id)
        .await?;
    require_runnables_readable(authed, db, user_db, w_id, in_workspace).await?;
    require_pinned_versions_readable(authed, user_db, w_id, pinned).await
}

/// The triggerable key and locked version of each script runnable of a raw app's value.
fn app_value_pinned_scripts(value: &RawValue) -> Result<Vec<(String, ScriptHash)>> {
    let value: serde_json::Value =
        serde_json::from_str(&strip_json_nul(value.get())).map_err(to_anyhow)?;
    value
        .get("runnables")
        .and_then(|r| r.as_object())
        .into_iter()
        .flatten()
        .filter(|(_, r)| r.get("runType").and_then(|t| t.as_str()) == Some("script"))
        .filter_map(|(id, r)| {
            let path = r.get("path").and_then(|p| p.as_str()).unwrap_or_default();
            Some((format!("{id}:script/{path}"), r.get("hash")?.as_str()?))
        })
        .map(|(key, h)| {
            windmill_common::scripts::to_i64(h)
                .map(|h| (key, ScriptHash(h)))
                .map_err(|e| Error::BadRequest(format!("Invalid script version {h}: {e}")))
        })
        .collect()
}

/// A client that predates version locks (an older CLI, a tab open across an upgrade) keeps a
/// runnable's `hash` in the value but derives a policy without it, and a run reads the policy:
/// unfilled, the app would run the latest version while its editor shows it locked.
fn fill_policy_pins(value: &RawValue, policy: &mut Policy) -> Result<()> {
    let Some(triggerables) = policy.triggerables_v2.as_mut() else {
        return Ok(());
    };
    for (key, hash) in app_value_pinned_scripts(value)? {
        if let Some(inputs) = triggerables.get_mut(&key) {
            inputs.hash.get_or_insert(hash);
        }
    }
    Ok(())
}

async fn require_pinned_versions_readable(
    authed: &ApiAuthed,
    user_db: &UserDB,
    w_id: &str,
    mut pinned: Vec<ScriptHash>,
) -> Result<()> {
    if pinned.is_empty() {
        return Ok(());
    }
    pinned.sort_by_key(|h| h.0);
    pinned.dedup();
    let mut tx = user_db.clone().begin(authed).await?;
    for hash in pinned {
        let readable = sqlx::query_scalar!(
            "SELECT EXISTS(SELECT 1 FROM script WHERE workspace_id = $1 AND hash = $2)",
            w_id,
            hash.0,
        )
        .fetch_one(&mut *tx)
        .await?
        .unwrap_or(false);
        if !readable {
            return Err(Error::PermissionDenied(format!(
                "Script version {hash} does not exist or is not readable by you"
            )));
        }
    }
    tx.commit().await?;
    Ok(())
}

fn policy_runs_as_another(policy: &Policy, authed: &ApiAuthed) -> bool {
    policy
        .on_behalf_of
        .as_deref()
        .is_some_and(|p| p != username_to_permissioned_as(&authed.username))
        || policy
            .on_behalf_of_email
            .as_deref()
            .is_some_and(|e| e != authed.email)
}

/// A value deployed without a policy keeps whoever the app runs as, and the value is not inert
/// under that identity: the policy pins an inline script by the hash of its own code, while the
/// modules and lock it runs with, and a source deploy's pins, come from the value. So only
/// someone who may keep another's identity deploys a value alone; anyone else sends the policy,
/// which rebinds the app to them. An unreadable policy counts as another's.
fn refuse_value_without_policy(
    path: &str,
    deployed: Option<serde_json::Value>,
    authed: &ApiAuthed,
) -> Result<()> {
    let Some(deployed) = deployed else {
        return Ok(());
    };
    if windmill_common::can_preserve_on_behalf_of(authed) {
        return Ok(());
    }
    let deployed = serde_json::from_value::<Policy>(deployed).ok();
    if deployed
        .as_ref()
        .is_some_and(|p| !policy_runs_as_another(p, authed))
    {
        return Ok(());
    }
    let runs_as = deployed
        .as_ref()
        .and_then(|p| {
            p.on_behalf_of_email
                .as_deref()
                .or(p.on_behalf_of.as_deref())
        })
        .unwrap_or("another user");
    Err(Error::PermissionDenied(format!(
        "app {path} runs as {runs_as}: only admins and members of wm_deployers can deploy it \
         without its policy, and a deploy with its policy makes it run as you"
    )))
}

async fn require_runnables_readable(
    authed: &ApiAuthed,
    db: &DB,
    user_db: &UserDB,
    w_id: &str,
    referenced: Vec<(AppRunnableKind, String)>,
) -> Result<()> {
    if referenced.is_empty() {
        return Ok(());
    }
    // Each script version carries its own grants, and a path reused after its versions were
    // archived starts with none. Check the version a run would pick, found without RLS, not
    // whichever version the caller happens to see. Resolved before the transaction opens so no
    // request holds two pool connections at once.
    let mut hashes = Vec::with_capacity(referenced.len());
    for (kind, path) in &referenced {
        hashes.push(if *kind == AppRunnableKind::Script {
            windmill_common::get_latest_script_hash(db, path, w_id).await?
        } else {
            None
        });
    }
    let mut tx = user_db.clone().begin(authed).await?;
    for ((kind, path), hash) in referenced.into_iter().zip(hashes) {
        let readable = match kind {
            AppRunnableKind::Flow => sqlx::query_scalar!(
                "SELECT EXISTS(SELECT 1 FROM flow WHERE workspace_id = $1 AND path = $2)",
                w_id,
                path,
            )
            .fetch_one(&mut *tx)
            .await?
            .unwrap_or(false),
            AppRunnableKind::Agent => sqlx::query_scalar!(
                "SELECT EXISTS(SELECT 1 FROM resource WHERE workspace_id = $1 AND path = $2 AND resource_type = 'ai_agent')",
                w_id,
                path,
            )
            .fetch_one(&mut *tx)
            .await?
            .unwrap_or(false),
            AppRunnableKind::Script => match hash {
                Some(hash) => sqlx::query_scalar!(
                    "SELECT EXISTS(SELECT 1 FROM script WHERE workspace_id = $1 AND hash = $2)",
                    w_id,
                    hash,
                )
                .fetch_one(&mut *tx)
                .await?
                .unwrap_or(false),
                None => false,
            },
        };
        // One message for every cause: telling "no runnable version" apart from "not readable"
        // would reveal that a path the caller cannot read exists.
        if !readable {
            return Err(Error::PermissionDenied(match kind {
                AppRunnableKind::Flow => {
                    format!("Flow {path} does not exist or is not readable by you")
                }
                AppRunnableKind::Agent => {
                    format!("Agent {path} does not exist or is not readable by you")
                }
                AppRunnableKind::Script => format!(
                    "Script {path} does not exist, is not readable by you, or has not finished deploying"
                ),
            }));
        }
    }
    tx.commit().await?;
    Ok(())
}

macro_rules! process_app_multipart {
    ($authed:expr, $user_db:expr, $db:expr, $w_id:expr, $path:expr, $multipart:expr, $internal_fn:expr) => {
        async {
            let mut saved_app = None;
            let mut uploaded_js = false;

            let request_size_limit_mb = *crate::REQUEST_SIZE_LIMIT.read().await / (1024 * 1024);
            let raw_app_limit_mb = request_size_limit_mb * 5;
            let mut multipart = $multipart;
            while let Some(field) = multipart
                .next_field()
                .await
                .map_err(|e| Error::BadRequest(format!("failed to read multipart field: {e}. Could be due to the request size limit for raw app bundles which is {raw_app_limit_mb}MB (adjustable in instance settings)")))?
            {
                let name = field
                    .name()
                    .ok_or_else(|| Error::BadRequest("multipart field missing name".to_string()))?
                    .to_string();
                let data = field.bytes().await.map_err(|e| {
                    Error::BadRequest(format!("failed to read multipart stream: {e}. Could be due to the request size limit for raw app bundles which is {raw_app_limit_mb}MB (adjustable in instance settings)"))
                })?;
                if name == "app" {
                    let app = serde_json::from_slice(&data).map_err(|e| {
                        Error::BadRequest(format!("invalid `app` field: {e}"))
                    })?;
                    let (ntx, npath, nid) = $internal_fn(
                        $authed.clone(),
                        $db.clone(),
                        $user_db.clone(),
                        $w_id,
                        $path,
                        true,
                        app,
                    )
                    .await?;
                    saved_app = Some((npath, nid, ntx));
                } else if name == "js" {
                    if let Some((_npath, id, tx)) = saved_app.as_mut() {
                        store_raw_app_file($w_id, &id, "js", data, tx).await?;
                        uploaded_js = true;
                    } else {
                        return Err(Error::BadRequest(
                            "App payload need to be created first".to_string(),
                        ));
                    }
                } else if name == "css" {
                    if let Some((_npath, id, tx)) = saved_app.as_mut() {
                        store_raw_app_file($w_id, &id, "css", data, tx).await?;
                    } else {
                        return Err(Error::BadRequest(
                            "App payload need to be created first".to_string(),
                        ));
                    }
                } else {
                    return Err(Error::BadRequest(format!("Unsupported field: {}", name)));
                }
            }
            if !uploaded_js {
                return Err(Error::BadRequest("js or css file not uploaded".to_string()));
            }
            if let Some((npath, id, tx)) = saved_app {
                tx.commit().await?;
                Ok((npath, id))
            } else {
                Err(Error::BadRequest("App not created".to_string()))
            }
        }
    };
}

async fn create_app_raw<'a>(
    authed: ApiAuthed,
    Extension(user_db): Extension<UserDB>,
    Extension(db): Extension<DB>,
    Extension(webhook): Extension<WebhookShared>,
    Path(w_id): Path<String>,
    multipart: Multipart,
) -> Result<(StatusCode, String)> {
    check_operator_can_build(&db, &w_id, &authed, BuilderKind::Apps, "create apps").await?;

    if let RuleCheckResult::Blocked(msg) = check_deploy_rules(
        &w_id,
        AuditAuthorable::username(&authed),
        &authed.groups,
        authed.is_admin,
        &db,
    )
    .await?
    {
        return Err(Error::PermissionDenied(msg));
    }

    let (path, _id) = process_app_multipart!(
        authed,
        user_db,
        db,
        &w_id,
        "",
        multipart,
        |authed, db, user_db, w_id, _path, raw_app, app| create_app_internal(
            authed, db, user_db, w_id, raw_app, app
        )
    )
    .await?;

    webhook.send_message(
        w_id.clone(),
        WebhookMessage::CreateApp { workspace: w_id, path: path.clone() },
    );
    Ok((StatusCode::CREATED, path))
}

async fn list_paths_from_workspace_runnable(
    authed: ApiAuthed,
    Extension(user_db): Extension<UserDB>,
    Path((w_id, runnable_kind, path)): Path<(String, RunnableKind, StripPath)>,
) -> JsonResult<Vec<String>> {
    let mut tx = user_db.begin(&authed).await?;
    let mut runnables = sqlx::query_scalar!(
        r#"SELECT a.path
            FROM workspace_runnable_dependencies wru 
            JOIN app a
                ON wru.app_path = a.path AND wru.workspace_id = a.workspace_id
            WHERE wru.runnable_path = $1 AND wru.runnable_is_flow = $2 AND wru.workspace_id = $3"#,
        path.to_path(),
        matches!(runnable_kind, RunnableKind::Flow),
        w_id
    )
    .fetch_all(&mut *tx)
    .await?;
    tx.commit().await?;
    let allowed = build_scope_path_predicate(&authed, "apps", "read");
    runnables.retain(|p| allowed(p));
    Ok(Json(runnables))
}

async fn create_app(
    authed: ApiAuthed,
    Extension(user_db): Extension<UserDB>,
    Extension(db): Extension<DB>,
    Extension(webhook): Extension<WebhookShared>,
    Path(w_id): Path<String>,
    Json(app): Json<CreateApp>,
) -> Result<(StatusCode, String)> {
    require_full_apps(&db, &w_id, &authed, "create low-code apps").await?;
    let path = app.path.clone();

    if let RuleCheckResult::Blocked(msg) = check_deploy_rules(
        &w_id,
        AuditAuthorable::username(&authed),
        &authed.groups,
        authed.is_admin,
        &db,
    )
    .await?
    {
        return Err(Error::PermissionDenied(msg));
    }

    // scope is enforced inside create_app_internal, before any persistence.
    let (new_tx, _path, _id) = create_app_internal(authed, db, user_db, &w_id, false, app).await?;

    new_tx.commit().await?;

    webhook.send_message(
        w_id.clone(),
        WebhookMessage::CreateApp { workspace: w_id, path: path.clone() },
    );

    Ok((StatusCode::CREATED, path))
}

lazy_static! {
    /// The `app_custom_path_check` constraint, `^[\w-]+(/[\w-]+)*$`, with Postgres' `\w`
    /// spelled out as `check_proper_path` spells it.
    static ref CUSTOM_PATH_RE: regex::Regex =
        regex::Regex::new(r"^[\p{Alphabetic}\p{Nd}_-]+(/[\p{Alphabetic}\p{Nd}_-]+)*$").unwrap();
}

/// A custom path is served at `/a/<custom path>` and placed in URLs the frontend builds. The
/// database constraint already holds it to names of letters, digits, `_` and `-` separated by
/// `/`; checking first gives the caller a plain 400. Where the two classify a letter differently
/// (Postgres' `\w` follows the database locale), an update that leaves the stored value
/// unchanged is not checked, so a row the database accepted stays editable.
fn check_custom_path(custom_path: &str) -> Result<()> {
    if CUSTOM_PATH_RE.is_match(custom_path) {
        return Ok(());
    }
    Err(Error::BadRequest(format!(
        "Custom path '{custom_path}' is not valid: use letters, digits, '-' and '_', in names \
         separated by '/'"
    )))
}

/// Actionable error when a custom path is already taken. In global mode (not
/// CLOUD_HOSTED and `app_workspaced_route` off) custom paths are unique across
/// the whole instance, so the conflicting copy may live in another workspace
/// (e.g. the same app deployed/git-synced to staging and prod) — name it so
/// the operator knows exactly what to remove.
fn custom_path_conflict_error(
    custom_path: &str,
    conflict_path: &str,
    conflict_workspace: &str,
    scoped: bool,
) -> Error {
    if scoped {
        Error::BadRequest(format!(
            "Custom path '{}' is already used by app '{}' in this workspace",
            custom_path, conflict_path
        ))
    } else {
        Error::BadRequest(format!(
            "Custom path '{}' is already used by app '{}' in workspace '{}'. \
             Custom paths must be unique across the whole instance unless the \
             'app_workspaced_route' instance setting is enabled.",
            custom_path, conflict_path, conflict_workspace
        ))
    }
}

/// A raw app's `value.files` paths and `value.runnables` ids both become on-disk
/// paths a puller writes under the app folder (`wmill sync pull`): file keys are
/// app-root-relative paths, runnable ids name `<backend>/<id>.yaml`. A `..`
/// segment in either resolves outside that folder, so reject it at deploy time:
/// a pulled file must stay within its own app's folder.
///
/// Validate the value as it will be *stored and later read*, not as it arrived:
/// the INSERT strips NUL escapes (a `/..\u0000/` key becomes `/../` on disk) and
/// a puller parses with last-duplicate-wins JSON semantics. Mirror both — strip
/// first, then parse to `serde_json::Value` — so a key that looks safe on the
/// wire but is unsafe once stored cannot slip past.
fn validate_raw_app_value(value: &RawValue) -> Result<()> {
    let stored = strip_json_nul(value.get());
    // Fail closed on a value we can't parse: `Box<RawValue>` accepts JSON nested
    // past serde's recursion limit while `Value` does not, so a value that fails
    // here could hide a traversal key in a part we never inspected.
    let parsed: serde_json::Value = serde_json::from_str(&stored)
        .map_err(|e| Error::BadRequest(format!("raw app value could not be validated: {e}")))?;
    // The low-code editor renders a `grid` in the page, so a full-code app carrying one would
    // be rendered there under the full-code app's isolation answers.
    if parsed.get("grid").is_some() {
        return Err(Error::BadRequest(
            "a full-code app value cannot carry a low-code `grid`".to_string(),
        ));
    }
    for map in ["files", "runnables"] {
        let Some(entries) = parsed.get(map).and_then(|f| f.as_object()) else {
            continue;
        };
        for key in entries.keys() {
            // Mirror the CLI's write: it strips one leading `/` and joins the rest
            // under the app folder. Any `..` segment (either separator, since a
            // checkout can be pulled on Windows) escapes it.
            let rel = key.strip_prefix('/').unwrap_or(key);
            if rel.split(['/', '\\']).any(|seg| seg == "..") {
                return Err(Error::BadRequest(format!(
                    "raw app {map} path {key:?} is not allowed: keys must stay within \
                     the app folder and cannot contain '..' segments"
                )));
            }
        }
    }
    Ok(())
}

/// Who started the job `authed` comes from, when that is not the user the job runs as: a job can
/// run as another member (an on-behalf-of run, a trigger or schedule's identity). `None` outside a
/// job, for a job that user started, and for one run from a schedule or trigger they last edited.
/// A schedule or trigger starter is a name like `schedule-<path>`, which no member holds
/// (usernames are `[A-Za-z0-9_]`), cut to the 50 characters `created_by` columns take.
pub(crate) async fn job_started_by_other(
    db: &DB,
    authed: &ApiAuthed,
    w_id: &str,
) -> Result<Option<String>> {
    let Some(job_id) = authed.job_id else {
        return Ok(None);
    };
    // A flow step carries its flow's trigger on the root job.
    let row: Option<(String, Option<String>, Option<String>)> = sqlx::query_as(
        "SELECT j.created_by, r.trigger_kind::text, r.trigger
            FROM v2_job j
            LEFT JOIN v2_job r ON r.id = COALESCE(j.root_job, j.parent_job, j.id)
            WHERE j.id = $1 AND j.workspace_id = $2",
    )
    .bind(job_id)
    .bind(w_id)
    .fetch_optional(db)
    .await?;
    let Some((started_by, trigger_kind, trigger)) = row else {
        return Ok(None);
    };
    if started_by == authed.username {
        return Ok(None);
    }
    let table = match trigger_kind.as_deref() {
        Some("schedule") => Some("schedule"),
        Some("http") => Some("http_trigger"),
        Some("websocket") => Some("websocket_trigger"),
        Some("kafka") => Some("kafka_trigger"),
        Some("email") => Some("email_trigger"),
        Some("nats") => Some("nats_trigger"),
        Some("postgres") => Some("postgres_trigger"),
        Some("sqs") => Some("sqs_trigger"),
        Some("gcp") => Some("gcp_trigger"),
        Some("mqtt") => Some("mqtt_trigger"),
        Some("amqp") => Some("amqp_trigger"),
        Some("azure") => Some("azure_trigger"),
        _ => None,
    };
    if let (Some(table), Some(trigger)) = (table, trigger) {
        let edited_by: Option<String> = sqlx::query_scalar(&format!(
            "SELECT edited_by FROM {table} WHERE workspace_id = $1 AND path = $2"
        ))
        .bind(w_id)
        .bind(&trigger)
        .fetch_optional(db)
        .await?;
        if edited_by.as_deref() == Some(authed.username.as_str()) {
            return Ok(None);
        }
    }
    Ok(Some(started_by.chars().take(50).collect()))
}

/// Joins starter and run identity in the author of a version a job deployed for someone other
/// than the user it runs as. No username holds it, and `version_trust` counts such a version as
/// nobody's own: the code that deployed it was not necessarily its starter's or that user's.
const JOB_DEPLOY_AUTHOR_SEP: &str = "-via-";

/// The username a new app version is stamped with, which `version_trust` reads as who deployed it.
async fn version_author(db: &DB, authed: &ApiAuthed, w_id: &str) -> Result<String> {
    Ok(match job_started_by_other(db, authed, w_id).await? {
        // The starter is cut so the separator always fits in the 50-character column.
        Some(started_by) => format!(
            "{}{JOB_DEPLOY_AUTHOR_SEP}{}",
            started_by.chars().take(40).collect::<String>(),
            authed.username
        )
        .chars()
        .take(50)
        .collect(),
        None => authed.username.clone(),
    })
}

async fn create_app_internal<'a>(
    authed: ApiAuthed,
    db: sqlx::Pool<sqlx::Postgres>,
    user_db: UserDB,
    w_id: &String,
    raw_app: bool,
    mut app: CreateApp,
) -> Result<(sqlx::Transaction<'a, sqlx::Postgres>, String, i64)> {
    // Enforce scope before any persistence: the raw-app create path commits
    // inside process_app_multipart!, so checking after this call would leave a
    // denied app committed in the DB.
    check_scopes(&authed, || format!("apps:write:{}", &app.path))?;
    check_proper_path(&app.path)?;
    validate_frontend_sdk_scopes(&app.policy)?;
    check_policy_tags(&db, w_id, &app.policy, &authed).await?;
    require_isolation_unless_optional(&app.path, &mut app.policy, false)?;
    let (icon, icon_image) = match icon_columns(app.icon.as_ref())? {
        (icon, IconImage::Set(src)) => (icon, Some(src)),
        (_, IconImage::Stored(_)) => {
            return Err(Error::BadRequest(
                "A new app stores no icon image yet; send the image as src".to_string(),
            ))
        }
        (icon, IconImage::Clear | IconImage::Keep) => (icon, None),
    };
    if raw_app {
        validate_raw_app_value(&app.value.0)?;
        fill_policy_pins(&app.value.0, &mut app.policy)?;
    }
    windmill_common::worker::check_deno_enabled_in_app(w_id, &app.value.0)?;
    windmill_common::worker::check_ansible_enabled_in_app(&app.value.0)?;
    if caller_capabilities(&db, w_id, &authed).await?.apps == AuthorLevel::Compose {
        validate_operator_composed_app(
            &authed,
            &db,
            &user_db,
            w_id,
            BuilderAppWrite::Deploy,
            raw_app,
            Some(&app.value.0),
            Some(&mut app.policy),
        )
        .await?;
    }
    if *CLOUD_HOSTED {
        let nb_apps =
            sqlx::query_scalar!("SELECT COUNT(*) FROM app WHERE workspace_id = $1", &w_id)
                .fetch_one(&db)
                .await?;
        if nb_apps.unwrap_or(0) >= 1000 {
            return Err(Error::BadRequest(
                    "You have reached the maximum number of apps (1000) on cloud. Check your usage in Workspace Settings > General > Cloud Quotas. Contact support@windmill.dev to increase the limit"
                        .to_string(),
                ));
        }
        if app.summary.len() > 300 {
            return Err(Error::BadRequest(
                "Summary must be less than 300 characters on cloud".to_string(),
            ));
        }
        if app.policy.execution_mode() == ExecutionMode::Anonymous
            && !public_apps_allowed(&db, w_id).await?
        {
            return Err(public_app_requires_plan(&app.path));
        }
    }
    // Resolve the on-behalf-of defaults on the (non-RLS) pool *before* opening
    // the RLS transaction below: doing these lookups mid-transaction would hold
    // a second simultaneous connection while `tx` is still checked out. The race this
    // leaves with a concurrent rename or removal, including a freed username later
    // rebinding the stored principal, is known and accepted: see `resolve_on_behalf_of`.
    let should_preserve = app.preserve_on_behalf_of.unwrap_or(false)
        && windmill_common::can_preserve_on_behalf_of(&authed)
        && (app.policy.on_behalf_of.is_some() || app.policy.on_behalf_of_email.is_some());

    let mut preserved_on_behalf_of: Option<String> = None;
    if should_preserve {
        app.policy.on_behalf_of = windmill_common::resolve_on_behalf_of(
            app.policy.on_behalf_of_email.as_deref(),
            app.policy.on_behalf_of.as_deref(),
            true,
            &authed,
            w_id,
            &db,
        )
        .await?;
    } else {
        let folder_default = if windmill_common::can_preserve_on_behalf_of(&authed) {
            windmill_common::folders::resolve_folder_default_permissioned_as(&db, w_id, &app.path)
                .await?
        } else {
            None
        };
        app.policy.on_behalf_of =
            Some(folder_default.unwrap_or_else(|| username_to_permissioned_as(&authed.username)));
    }
    app.policy.on_behalf_of_email = stored_on_behalf_of_email(&app.policy, w_id, &db).await?;
    if should_preserve {
        preserved_on_behalf_of = audited_on_behalf_of(&app.policy, &authed);
    }

    // Reject a forged superadmin run identity in the (possibly preserved) policy.
    // Done on the non-RLS pool before the transaction below, like the resolution
    // above, to avoid holding a second connection while `tx` is checked out.
    windmill_common::auth::validate_on_behalf_of(
        app.policy.on_behalf_of.as_deref(),
        app.policy.on_behalf_of_email.as_deref(),
    )?;

    let mut tx = user_db.clone().begin(&authed).await?;
    let path = app.path.clone();
    if &app.path == "" {
        return Err(Error::BadRequest("App path cannot be empty".to_string()));
    }
    let exists = sqlx::query_scalar!(
        "SELECT EXISTS(SELECT 1 FROM app WHERE path = $1 AND workspace_id = $2)",
        &app.path,
        w_id
    )
    .fetch_one(&mut *tx)
    .await?
    .unwrap_or(false);
    if exists {
        return Err(Error::BadRequest(format!(
            "App with path {} already exists",
            &app.path
        )));
    }
    if let Some(custom_path) = &app.custom_path {
        require_admin(authed.is_admin, &authed.username)?;
        if !custom_path.is_empty() {
            check_custom_path(custom_path)?;
        }
        let scoped =
            *CLOUD_HOSTED || APP_WORKSPACED_ROUTE.load(std::sync::atomic::Ordering::Relaxed);

        let conflict = sqlx::query!(
            "SELECT workspace_id, path FROM app WHERE custom_path = $1 AND ($2::TEXT IS NULL OR workspace_id = $2) LIMIT 1",
            custom_path,
            if scoped { Some(w_id) } else { None }
        )
        .fetch_optional(&mut *tx)
        .await?;

        if let Some(conflict) = conflict {
            return Err(custom_path_conflict_error(
                custom_path,
                &conflict.path,
                &conflict.workspace_id,
                scoped,
            ));
        }
    }
    // Pin the mode the app is created under, so the stored policy states one
    // even when the caller did not.
    app.policy.set_execution_mode(app.policy.execution_mode());
    refuse_unscopable_guest_app(&app.path, app.policy.execution_mode())?;
    refuse_guest_mode_where_unavailable(&app.path, app.policy.execution_mode(), None)?;
    if let Some(rule) = deployment_rule_for_mode(app.policy.execution_mode()) {
        if let RuleCheckResult::Blocked(msg) = check_user_against_rule(
            w_id,
            &rule,
            &authed.username,
            &authed.groups,
            authed.is_admin,
            &db,
        )
        .await?
        {
            return Err(Error::PermissionDenied(msg));
        }
    }
    // CLI / git-sync deploys ask us to preserve any existing user draft at this
    // path instead of wiping it as part of the deploy. Only wipe the deployer's
    // own draft (plus the legacy NULL-email row); see scripts.rs.
    if !app.skip_draft_deletion.unwrap_or(false) {
        sqlx::query!(
            "DELETE FROM draft WHERE path = $1 AND workspace_id = $2 AND typ IN ('app', 'raw_app') \
             AND (email = $3 OR email IS NULL)",
            &app.path,
            &w_id,
            &authed.email,
        )
        .execute(&mut *tx)
        .await?;
    }
    windmill_common::user_drafts::clear_draft_moves_from(
        &mut tx,
        &w_id,
        &[UserDraftItemKind::App, UserDraftItemKind::RawApp],
        &app.path,
        None,
    )
    .await?;
    let id = sqlx::query_scalar!(
        "INSERT INTO app
            (workspace_id, path, summary, policy, versions, custom_path, labels, icon, icon_image)
            VALUES ($1, $2, $3, $4, '{}', $5, $6, $7, $8) RETURNING id",
        w_id,
        app.path,
        app.summary,
        json!(app.policy),
        app.custom_path
            .as_ref()
            .map(|s| if s.is_empty() { None } else { Some(s) })
            .flatten(),
        app.labels.as_deref() as Option<&[String]>,
        icon,
        icon_image
    )
    .fetch_one(&mut *tx)
    .await?;
    // `.get()` keeps the raw text (and thus key order); strip any NUL so the
    // `json`→`jsonb` conversion downstream (fork, indexing) can't choke on it.
    let value = strip_json_nul(app.value.0.get());
    if matches!(value, Cow::Owned(_)) {
        tracing::warn!(path = %app.path, "stripped NUL character(s) from app value on create");
    }
    let author = version_author(&db, &authed, w_id).await?;
    let v_id = sqlx::query_scalar!(
        "INSERT INTO app_version
            (app_id, value, created_by, raw_app)
            VALUES ($1, $2::text::json, $3, $4) RETURNING id",
        id,
        value.as_ref(),
        author,
        raw_app
    )
    .fetch_one(&mut *tx)
    .await?;
    sqlx::query!(
        "UPDATE app SET versions = array_append(versions, $1::bigint) WHERE id = $2",
        v_id,
        id
    )
    .execute(&mut *tx)
    .await?;

    audit_log(
        &mut *tx,
        &authed,
        "apps.create",
        ActionKind::Create,
        w_id,
        Some(&app.path),
        None,
    )
    .await?;
    if let Some(ref obo_email) = preserved_on_behalf_of {
        audit_log(
            &mut *tx,
            &authed,
            "apps.on_behalf_of",
            ActionKind::Create,
            w_id,
            Some(&app.path),
            Some([("on_behalf_of", obo_email.as_str()), ("action", "create")].into()),
        )
        .await?;
    }
    let mut args: HashMap<String, Box<serde_json::value::RawValue>> = HashMap::new();
    if let Some(dm) = &app.deployment_message {
        args.insert("deployment_message".to_string(), to_raw_value(&dm));
    }
    let tx = PushIsolationLevel::Transaction(tx);
    let (dependency_job_uuid, new_tx) = push(
        &db,
        tx,
        w_id,
        JobPayload::AppDependencies {
            path: app.path.clone(),
            version: v_id,
            debouncing_settings: Default::default(),
        },
        PushArgs { args: &args, extra: None },
        &authed.username,
        &authed.email,
        windmill_common::users::username_to_permissioned_as(&authed.username),
        authed.token_prefix.as_deref(),
        authed.username_override.as_deref(),
        None,
        None,
        None,
        None,
        None,
        None,
        false,
        false,
        None,
        true,
        None,
        None,
        None,
        None,
        Some(&authed.clone().into()),
        false,
        None,
        None,
        None,
        None,
    )
    .await?;
    tracing::info!("Pushed app dependency job {}", dependency_job_uuid);

    Ok((new_tx, path, v_id))
}

async fn list_hub_apps(Extension(db): Extension<DB>) -> impl IntoResponse {
    let (status_code, headers, body) = query_elems_from_hub(
        &HTTP_CLIENT,
        &format!("{}/searchUiData?approved=true", **HUB_BASE_URL.load()),
        None,
        &db,
    )
    .await?;
    Ok::<_, Error>((status_code, headers, body))
}

#[derive(Deserialize)]
struct HubAppReview {
    app: Option<HubAppReviewFields>,
}

#[derive(Deserialize)]
struct HubAppReviewFields {
    approved: Option<bool>,
    project_id: Option<serde::de::IgnoredAny>,
}

/// The public Hub serves an app by id whether or not a reviewer passed it. Only an approved
/// one, or an item of a project (which the Hub serves only once its project version is
/// approved), seeds an editor. An operator-configured Hub (`HUB_BASE_URL` set elsewhere) is
/// the operator's own and is served as is.
fn refuse_unapproved_hub_app(raw: &serde_json::value::RawValue, kind: &str, id: i32) -> Result<()> {
    if **HUB_BASE_URL.load() != windmill_common::DEFAULT_HUB_BASE_URL {
        return Ok(());
    }
    if hub_app_is_approved(raw) {
        Ok(())
    } else {
        Err(Error::NotFound(format!(
            "hub {kind} {id} has not been approved on the Hub, so it cannot be opened from it here. \
             To use it anyway, export its JSON from the Hub and import it as a new app"
        )))
    }
}

fn hub_app_is_approved(raw: &serde_json::value::RawValue) -> bool {
    matches!(
        serde_json::from_str::<HubAppReview>(raw.get()),
        Ok(HubAppReview { app: Some(app) }) if app.approved == Some(true) || app.project_id.is_some()
    )
}

#[cfg(test)]
mod hub_app_review_tests {
    use super::hub_app_is_approved;

    fn approved(json: &str) -> bool {
        hub_app_is_approved(&serde_json::value::RawValue::from_string(json.to_string()).unwrap())
    }

    #[test]
    fn only_reviewed_hub_apps_seed_an_editor() {
        assert!(approved(
            r#"{"app":{"approved":true,"project_id":null,"value":{}}}"#
        ));
        assert!(approved(
            r#"{"app":{"approved":false,"project_id":7,"value":{}}}"#
        ));
        assert!(!approved(
            r#"{"app":{"approved":false,"project_id":null,"value":{}}}"#
        ));
        assert!(!approved(r#"{"app":{"value":{}}}"#));
        assert!(!approved(r#"{"error":"Raw app not found"}"#));
    }
}

async fn get_hub_app_json(
    db: &DB,
    kind: &str,
    route: &str,
    id: i32,
) -> Result<Box<serde_json::value::RawValue>> {
    let value: Box<serde_json::value::RawValue> = http_get_from_hub(
        &HTTP_CLIENT,
        &format!("{}/{route}/{id}/json", **HUB_BASE_URL.load()),
        false,
        None,
        Some(db),
    )
    .await?
    .json()
    .await
    .map_err(to_anyhow)?;
    refuse_unapproved_hub_app(&value, kind, id)?;
    Ok(value)
}

pub async fn get_hub_app_by_id(
    Path(id): Path<i32>,
    Extension(db): Extension<DB>,
) -> JsonResult<Box<serde_json::value::RawValue>> {
    Ok(Json(get_hub_app_json(&db, "app", "apps", id).await?))
}

pub async fn get_hub_raw_app_by_id(
    Path(id): Path<i32>,
    Extension(db): Extension<DB>,
) -> JsonResult<Box<serde_json::value::RawValue>> {
    Ok(Json(
        get_hub_app_json(&db, "raw app", "raw_apps", id).await?,
    ))
}

async fn delete_app(
    authed: ApiAuthed,
    Extension(db): Extension<DB>,
    Extension(user_db): Extension<UserDB>,
    Extension(webhook): Extension<WebhookShared>,
    Path((w_id, path)): Path<(String, StripPath)>,
) -> Result<String> {
    let apps_level =
        check_operator_can_build(&db, &w_id, &authed, BuilderKind::Apps, "delete apps").await?;
    let path = path.to_path();
    check_scopes(&authed, || format!("apps:write:{}", path))?;
    // One endpoint deletes both kinds, and builder rights only cover full-code apps.
    if apps_level == AuthorLevel::Compose
        && deployed_app_kind(&user_db, &authed, &w_id, path).await? != Some(true)
    {
        return Err(Error::PermissionDenied(
            "Your role can only delete full-code apps".to_string(),
        ));
    }

    if path == "g/all/setup_app" && w_id == "admins" {
        return Err(Error::BadRequest(
            "Cannot delete the global setup app".to_string(),
        ));
    }

    if let RuleCheckResult::Blocked(msg) = check_deploy_rules(
        &w_id,
        AuditAuthorable::username(&authed),
        &authed.groups,
        authed.is_admin,
        &db,
    )
    .await?
    {
        return Err(Error::PermissionDenied(msg));
    }

    // Check if it's a raw app before deletion
    let is_raw_app = sqlx::query_scalar!(
        "SELECT app_version.raw_app FROM app
         JOIN app_version ON app_version.id = app.versions[array_upper(app.versions, 1)]
         WHERE app.path = $1 AND app.workspace_id = $2",
        path,
        &w_id
    )
    .fetch_optional(&db)
    .await?
    .unwrap_or(false);

    let mut tx = user_db.begin(&authed).await?;

    // Capture all related data for trashbin before deleting (CASCADE will remove app_version, etc.)
    let trash_app: Option<serde_json::Value> =
        sqlx::query_scalar("SELECT to_jsonb(t) FROM app t WHERE path = $1 AND workspace_id = $2")
            .bind(path)
            .bind(&w_id)
            .fetch_optional(&mut *tx)
            .await?;

    let trash_app_versions: Vec<serde_json::Value> = sqlx::query_scalar(
        "SELECT to_jsonb(t) FROM app_version t WHERE app_id = (SELECT id FROM app WHERE path = $1 AND workspace_id = $2)",
    )
    .bind(path)
    .bind(&w_id)
    .fetch_all(&mut *tx)
    .await?;

    let trash_drafts: Vec<serde_json::Value> = sqlx::query_scalar(
        "SELECT to_jsonb(t) FROM draft t WHERE path = $1 AND workspace_id = $2 AND typ IN ('app', 'raw_app')",
    )
    .bind(path)
    .bind(&w_id)
    .fetch_all(&mut *tx)
    .await?;

    // First, and checked: the drafts and deployment metadata below go only with an app row
    // this statement actually removed.
    let deleted = sqlx::query!(
        "DELETE FROM app WHERE path = $1 AND workspace_id = $2",
        path,
        &w_id
    )
    .execute(&mut *tx)
    .await?
    .rows_affected();
    if deleted == 0 {
        return Err(Error::NotFound(format!("App {path} not found")));
    }

    // Both `app` and `raw_app` draft kinds back the same `app` table.
    sqlx::query!(
        "DELETE FROM draft WHERE path = $1 AND workspace_id = $2 AND typ IN ('app', 'raw_app')",
        path,
        &w_id
    )
    .execute(&mut *tx)
    .await?;

    if let Some(app_data) = trash_app {
        let mut trash_data = serde_json::json!({"row": app_data});
        if !trash_app_versions.is_empty() {
            trash_data["app_versions"] = serde_json::Value::Array(trash_app_versions);
        }
        if !trash_drafts.is_empty() {
            trash_data["drafts"] = serde_json::Value::Array(trash_drafts);
        }
        windmill_common::trashbin::move_to_trash(
            &mut *tx,
            &w_id,
            "app",
            path,
            trash_data,
            &authed.username,
        )
        .await?;
    }

    audit_log(
        &mut *tx,
        &authed,
        "apps.delete",
        ActionKind::Delete,
        &w_id,
        Some(path),
        None,
    )
    .await?;
    tx.commit().await?;

    let deployed_object = if is_raw_app {
        DeployedObject::RawApp {
            path: path.to_string(),
            parent_path: Some(path.to_string()),
            version: 0, // dummy version as it will not get inserted in db
        }
    } else {
        DeployedObject::App {
            path: path.to_string(),
            parent_path: Some(path.to_string()),
            version: 0, // dummy version as it will not get inserted in db
        }
    };

    handle_deployment_metadata(
        &authed.email,
        &authed.username,
        &db,
        &w_id,
        deployed_object,
        Some(format!("App '{}' deleted", path)),
        true,
        None,
    )
    .await?;

    sqlx::query!(
        "DELETE FROM deployment_metadata WHERE path = $1 AND workspace_id = $2 AND app_version IS NOT NULL",
        path,
        w_id
    )
    .execute(&db)
    .await
    .map_err(|e| {
        Error::internal_err(format!(
            "error deleting deployment metadata for script with path {path} in workspace {w_id}: {e:#}"
        ))
    })?;

    webhook.send_message(
        w_id.clone().clone(),
        WebhookMessage::DeleteApp { workspace: w_id, path: path.to_owned() },
    );

    Ok(format!("app {} deleted", path))
}

/// Report the path an app rename left behind (see `tally_rename_vacated_path`).
/// `raw_app` decides the diff row's kind, so read it back rather than guess — a
/// wrong kind writes a row nothing reads.
async fn tally_app_rename(db: &DB, w_id: &str, opath: &str, npath: &str, v_id: i64) {
    if opath == npath {
        return;
    }
    let raw_app = match sqlx::query_scalar!("SELECT raw_app FROM app_version WHERE id = $1", v_id)
        .fetch_optional(db)
        .await
    {
        Ok(raw_app) => raw_app.unwrap_or(false),
        Err(e) => {
            tracing::error!(%e, "could not read app_version {v_id} to tally the rename");
            return;
        }
    };
    let vacated = if raw_app {
        DeployedObject::RawApp { path: opath.to_string(), version: v_id, parent_path: None }
    } else {
        DeployedObject::App { path: opath.to_string(), version: v_id, parent_path: None }
    };
    if let Err(e) = windmill_git_sync::tally_rename_vacated_path(db, w_id, vacated).await {
        tracing::error!(%e, "error tallying the path renamed away from");
    }
}

async fn update_app(
    authed: ApiAuthed,
    Extension(db): Extension<DB>,
    Extension(user_db): Extension<UserDB>,
    Extension(webhook): Extension<WebhookShared>,
    Path((w_id, path)): Path<(String, StripPath)>,
    Json(ns): Json<EditApp>,
) -> JsonResult<AppDeployed> {
    let path = path.to_path();
    // The deploy panel saves a deployed full-code app's access and frontend scopes here. A
    // builder may change those settings; the app itself only through `update_app_raw`.
    let apps_level =
        check_operator_can_build(&db, &w_id, &authed, BuilderKind::Apps, "update apps").await?;
    if apps_level == AuthorLevel::Compose {
        if ns.value.is_some()
            || deployed_app_kind(&user_db, &authed, &w_id, path).await? != Some(true)
        {
            return Err(Error::PermissionDenied(
                "Your role can only change the settings of full-code apps".to_string(),
            ));
        }
    }
    check_scopes(&authed, || format!("apps:write:{}", path))?;

    if let RuleCheckResult::Blocked(msg) = check_deploy_rules(
        &w_id,
        AuditAuthorable::username(&authed),
        &authed.groups,
        authed.is_admin,
        &db,
    )
    .await?
    {
        return Err(Error::PermissionDenied(msg));
    }

    let opath = path.to_string();
    let db2 = db.clone();
    // Settings-only for an operator, of an app checked above to be full-code.
    let raw_app = apps_level == AuthorLevel::Compose;
    let (new_tx, npath, v_id) =
        update_app_internal(authed, db, user_db, &w_id, path, raw_app, ns, None).await?;
    new_tx.commit().await?;

    tally_app_rename(&db2, &w_id, &opath, &npath, v_id).await;

    webhook.send_message(
        w_id.clone(),
        WebhookMessage::UpdateApp {
            workspace: w_id.clone(),
            old_path: opath.clone(),
            new_path: npath.clone(),
        },
    );

    Ok(Json(AppDeployed { path: npath, version: v_id }))
}

/// Deploy a raw app from its sources, compiling them on a worker. `update_raw`
/// takes the bundle the caller already built (the editor and the CLI both
/// bundle before calling it); an API client has nothing to build with, so this
/// is the raw-app deploy an MCP agent or a script can actually reach.
async fn update_app_raw_source(
    authed: ApiAuthed,
    Extension(user_db): Extension<UserDB>,
    Extension(db): Extension<DB>,
    Extension(webhook): Extension<WebhookShared>,
    Path((w_id, path)): Path<(String, StripPath)>,
    Json(ns): Json<EditApp>,
) -> JsonResult<AppDeployed> {
    // Stays closed to operators even with builder rights, unlike `create_app_raw`/`update_app_raw`
    // next to it: this path compiles caller-supplied sources with a bundler job on a worker, which
    // is arbitrary code execution. Builders lose nothing: the browser and the CLI both bundle
    // locally and deploy through the multipart endpoints.
    require_full_apps(&db, &w_id, &authed, "build apps on a worker").await?;

    let path = path.to_path();
    check_scopes(&authed, || format!("apps:write:{}", path))?;
    // The sources are compiled by a job on a worker: dependency resolution and
    // the build run there, on caller-supplied input. A token that can't run jobs
    // must not gain that through an app write, so require both scopes.
    check_scopes(&authed, || "jobs:run".to_string())?;

    if let RuleCheckResult::Blocked(msg) = check_deploy_rules(
        &w_id,
        AuditAuthorable::username(&authed),
        &authed.groups,
        authed.is_admin,
        &db,
    )
    .await?
    {
        return Err(Error::PermissionDenied(msg));
    }

    let Some(value) = ns.value.as_ref() else {
        return Err(Error::BadRequest(
            "value with the app's `files` is required to deploy a raw app".to_string(),
        ));
    };
    let value: RawAppSourceValue = serde_json::from_str(value.0.get())
        .map_err(|e| Error::BadRequest(format!("app value is not a raw app source: {e}")))?;

    // All before the compile, which costs a job on a worker: it must not run for
    // a path with no app, for a caller who can only read one (RLS refuses the
    // write, but not until their sources have been built), or for an app of the
    // other kind, which update_app_internal refuses anyway.
    let deployed_raw_app = deployed_app_kind(&user_db, &authed, &w_id, path)
        .await?
        .ok_or_else(|| Error::NotFound(format!("App {path} not found")))?;
    if !can_write_app(&user_db, &authed, &w_id, path).await? {
        return Err(Error::PermissionDenied(format!(
            "You do not have permission to update app {path}"
        )));
    }
    if !ns.allow_kind_change.unwrap_or(false) {
        reject_kind_change(path, true, Some(deployed_raw_app))?;
    }
    // Also before the compile; the binding check runs again under the row lock.
    if ns.policy.is_none() && !windmill_common::can_preserve_on_behalf_of(&authed) {
        let mut tx = user_db.clone().begin(&authed).await?;
        let deployed = sqlx::query_scalar!(
            "SELECT policy FROM app WHERE path = $1 AND workspace_id = $2 FOR UPDATE",
            path,
            w_id
        )
        .fetch_optional(&mut *tx)
        .await?;
        tx.commit().await?;
        refuse_value_without_policy(path, deployed, &authed)?;
    }

    let bundled = apps_raw_bundle::bundle_raw_app_sources(
        &db,
        &user_db,
        &authed,
        &w_id,
        &value.files,
        &value.runnables,
    )
    .await?;

    let opath = path.to_string();
    let db2 = db.clone();
    // The new sources bring new runnables, so the deployed triggerables no longer
    // describe them. Merged inside, under the app-row lock.
    let (mut tx, npath, v_id) = update_app_internal(
        authed,
        db,
        user_db,
        &w_id,
        path,
        true,
        ns,
        Some(bundled.triggerables_v2),
    )
    .await?;
    store_raw_app_file(&w_id, &v_id, "js", bytes::Bytes::from(bundled.js), &mut tx).await?;
    if !bundled.css.is_empty() {
        store_raw_app_file(
            &w_id,
            &v_id,
            "css",
            bytes::Bytes::from(bundled.css),
            &mut tx,
        )
        .await?;
    }
    tx.commit().await?;
    tally_app_rename(&db2, &w_id, &opath, &npath, v_id).await;

    webhook.send_message(
        w_id.clone(),
        WebhookMessage::UpdateApp {
            workspace: w_id.clone(),
            old_path: opath.clone(),
            new_path: npath.clone(),
        },
    );

    Ok(Json(AppDeployed { path: npath, version: v_id }))
}

/// Whether the caller may create an app at `path` — asked of the database rather
/// than restated here, like `can_write_app`: the app's RLS grants group members
/// write on a `g/<group>/…` path, which a hand-written check misses. The probe is
/// the insert itself, rolled back; `app` has no insert trigger, so the only trace
/// is a consumed sequence value.
async fn can_create_app(
    user_db: &UserDB,
    authed: &ApiAuthed,
    w_id: &str,
    path: &str,
) -> Result<bool> {
    let mut tx = user_db.clone().begin(authed).await?;
    let allowed = sqlx::query_scalar!(
        "INSERT INTO app (workspace_id, path, summary, policy, versions)
         VALUES ($1, $2, '', '{}'::jsonb, '{}') RETURNING 1",
        w_id,
        path
    )
    .fetch_optional(&mut *tx)
    .await;
    tx.rollback().await?;
    match allowed {
        Ok(row) => Ok(row.is_some()),
        Err(sqlx::Error::Database(e)) => match e.code().as_deref() {
            // RLS refuses an insert outright rather than filtering it out.
            Some("42501") => Ok(false),
            // The path was taken between the existence check and this probe.
            // Permission is not what is wrong, so let the real insert say so.
            Some("23505") => Ok(true),
            _ => Err(sqlx::Error::Database(e).into()),
        },
        Err(e) => Err(e.into()),
    }
}

/// Whether a deployed app already occupies `path`. Through the privileged pool
/// on purpose: a path taken by an app the caller can't see is still taken, and
/// `create_app_internal` would fail on the unique index either way.
async fn app_exists(db: &DB, w_id: &str, path: &str) -> Result<bool> {
    Ok(sqlx::query_scalar!(
        "SELECT EXISTS(SELECT 1 FROM app WHERE path = $1 AND workspace_id = $2)",
        path,
        w_id
    )
    .fetch_one(db)
    .await?
    .unwrap_or(false))
}

/// Create a raw app from its sources, compiling them on a worker. The counterpart
/// of `update_app_raw_source`: `create_raw` takes a bundle the caller already
/// built, which an API client has no way to produce.
async fn create_app_raw_source(
    authed: ApiAuthed,
    Extension(user_db): Extension<UserDB>,
    Extension(db): Extension<DB>,
    Extension(webhook): Extension<WebhookShared>,
    Path(w_id): Path<String>,
    Json(mut app): Json<CreateApp>,
) -> Result<(StatusCode, String)> {
    // Closed to builders too, for the reason on `update_app_raw_source`.
    require_full_apps(&db, &w_id, &authed, "build apps on a worker").await?;

    let path = app.path.clone();
    check_scopes(&authed, || format!("apps:write:{}", path))?;
    // See update_app_raw_source: the compile runs caller-supplied sources on a
    // worker, so writing an app must not be a way to gain that.
    check_scopes(&authed, || "jobs:run".to_string())?;

    if let RuleCheckResult::Blocked(msg) = check_deploy_rules(
        &w_id,
        AuditAuthorable::username(&authed),
        &authed.groups,
        authed.is_admin,
        &db,
    )
    .await?
    {
        return Err(Error::PermissionDenied(msg));
    }

    let value: RawAppSourceValue = serde_json::from_str(app.value.0.get())
        .map_err(|e| Error::BadRequest(format!("app value is not a raw app source: {e}")))?;

    // Before the compile, which costs a job on a worker: it must not run for a
    // path already taken, nor for one the caller can't write. `create_app_internal`
    // rejects both, but only after the sources have been built.
    check_proper_path(&path)?;
    if app_exists(&db, &w_id, &path).await? {
        return Err(Error::BadRequest(format!("App {path} already exists")));
    }
    if !can_create_app(&user_db, &authed, &w_id, &path).await? {
        return Err(Error::PermissionDenied(format!(
            "You do not have permission to create app {path}"
        )));
    }

    let bundled = apps_raw_bundle::bundle_raw_app_sources(
        &db,
        &user_db,
        &authed,
        &w_id,
        &value.files,
        &value.runnables,
    )
    .await?;
    // The bundle carries the grants for the runnables it was built from, so the
    // app cannot be deployed with a policy that does not describe them.
    app.policy.triggerables = None;
    app.policy.triggerables_v2 = Some(bundled.triggerables_v2);

    let (mut tx, npath, v_id) = create_app_internal(authed, db, user_db, &w_id, true, app).await?;
    store_raw_app_file(&w_id, &v_id, "js", bytes::Bytes::from(bundled.js), &mut tx).await?;
    if !bundled.css.is_empty() {
        store_raw_app_file(
            &w_id,
            &v_id,
            "css",
            bytes::Bytes::from(bundled.css),
            &mut tx,
        )
        .await?;
    }
    tx.commit().await?;

    webhook.send_message(
        w_id.clone(),
        WebhookMessage::CreateApp { workspace: w_id, path: npath.clone() },
    );

    Ok((StatusCode::CREATED, npath))
}

/// The part of a raw app's value the source endpoints read: `files` to bundle,
/// and `runnables` to derive the policy from, passed through untouched because
/// the CLI is what reads them.
#[derive(Deserialize)]
struct RawAppSourceValue {
    #[serde(default)]
    files: HashMap<String, String>,
    #[serde(default = "empty_runnables")]
    runnables: Box<RawValue>,
}

fn empty_runnables() -> Box<RawValue> {
    RawValue::from_string("{}".to_string()).expect("valid json")
}

fn reject_kind_change(path: &str, raw_app: bool, deployed_raw_app: Option<bool>) -> Result<()> {
    if !deployed_raw_app.is_some_and(|deployed| deployed != raw_app) {
        return Ok(());
    }
    // Name the folder suffix too: a sync push picks the endpoint from the repo
    // layout, so its operator has no endpoint to swap, only a folder.
    let (kind, endpoint, folder) = if raw_app {
        ("a low-code app", "/apps/update", ".app")
    } else {
        ("a raw app", "/apps/update_raw", ".raw_app")
    };
    Err(Error::BadRequest(format!(
        "App {path} is {kind}: deploying a value to it through the other kind's endpoint \
         would convert it and strand its bundle. Deploy it through {endpoint} instead \
         (from a synced repo, from a `{folder}` folder), or set allow_kind_change to \
         convert it on purpose."
    )))
}

/// Whether the caller may write the app — decided by the database rather than by
/// restating its policies here, which is how a hand-written check came to miss
/// that the app's RLS grants group members write on a `g/<group>/…` path. The
/// probe is the write itself, rolled back; `path = path` touches no column any
/// trigger watches.
async fn can_write_app(
    user_db: &UserDB,
    authed: &ApiAuthed,
    w_id: &str,
    path: &str,
) -> Result<bool> {
    let mut tx = user_db.clone().begin(authed).await?;
    let allowed = sqlx::query_scalar!(
        "UPDATE app SET path = path WHERE path = $1 AND workspace_id = $2 RETURNING 1",
        path,
        w_id
    )
    .fetch_optional(&mut *tx)
    .await?
    .is_some();
    tx.rollback().await?;
    Ok(allowed)
}

/// Whether the app deployed at `path` is raw, or None when there is none the
/// caller can see. Through `user_db`, so it can't tell a caller anything about
/// an app they aren't allowed to read.
async fn deployed_app_kind(
    user_db: &UserDB,
    authed: &ApiAuthed,
    w_id: &str,
    path: &str,
) -> Result<Option<bool>> {
    let mut tx = user_db.clone().begin(authed).await?;
    let deployed_raw_app = sqlx::query_scalar!(
        "SELECT app_version.raw_app FROM app
         JOIN app_version ON app_version.id = app.versions[array_upper(app.versions, 1)]
         WHERE app.path = $1 AND app.workspace_id = $2",
        path,
        w_id
    )
    .fetch_optional(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(deployed_raw_app)
}

async fn update_app_raw<'a>(
    authed: ApiAuthed,
    Extension(user_db): Extension<UserDB>,
    Extension(db): Extension<DB>,
    Extension(webhook): Extension<WebhookShared>,
    Path((w_id, path)): Path<(String, StripPath)>,
    multipart: Multipart,
) -> JsonResult<AppDeployed> {
    let apps_level =
        check_operator_can_build(&db, &w_id, &authed, BuilderKind::Apps, "update apps").await?;

    if let RuleCheckResult::Blocked(msg) = check_deploy_rules(
        &w_id,
        AuditAuthorable::username(&authed),
        &authed.groups,
        authed.is_admin,
        &db,
    )
    .await?
    {
        return Err(Error::PermissionDenied(msg));
    }

    let path = path.to_path();
    check_scopes(&authed, || format!("apps:write:{}", path))?;
    // `update_app_internal` only compares kinds when a new value is deployed, so a
    // policy-only update would otherwise let a builder rewrite a low-code app's policy.
    if apps_level == AuthorLevel::Compose
        && deployed_app_kind(&user_db, &authed, &w_id, path).await? != Some(true)
    {
        return Err(Error::PermissionDenied(
            "Your role can only update full-code apps".to_string(),
        ));
    }
    let opath = path.to_string();
    let db2 = db.clone();
    let (npath, v_id) = process_app_multipart!(
        authed,
        user_db,
        db,
        &w_id,
        path,
        multipart,
        // `/apps/update_raw` carries a whole prebuilt app: its policy comes from
        // the caller (the editor, the CLI), which derived the triggerables itself.
        |authed, db, user_db, w_id, path, raw_app, app: EditApp| async move {
            // The js/css parts are stored under the version this update creates; without a
            // value there is none, and they would overwrite the deployed version's bundle.
            if app.value.is_none() {
                return Err(Error::BadRequest(
                    "a raw app update must carry a `value`: use /apps/update to change only \
                     the app's metadata"
                        .to_string(),
                ));
            }
            update_app_internal(authed, db, user_db, w_id, path, raw_app, app, None).await
        }
    )
    .await?;
    tally_app_rename(&db2, &w_id, &opath, &npath, v_id).await;

    webhook.send_message(
        w_id.clone(),
        WebhookMessage::UpdateApp {
            workspace: w_id.clone(),
            old_path: opath.to_owned(),
            new_path: npath.clone(),
        },
    );

    Ok(Json(AppDeployed { path: npath, version: v_id }))
}
// async fn create_app_internal<'a>(
//     authed: ApiAuthed,
//     db: sqlx::Pool<sqlx::Postgres>,
//     user_db: UserDB,
//     w_id: &String,
//     app: &mut CreateApp,
// )

async fn update_app_internal<'a>(
    authed: ApiAuthed,
    db: sqlx::Pool<sqlx::Postgres>,
    user_db: UserDB,
    w_id: &str,
    path: &str,
    raw_app: bool,
    mut ns: EditApp,
    // Raw-app source deploys derive these from the value on a worker. Merged
    // into the policy here rather than by the caller so it happens under the
    // app-row lock taken below.
    derived_triggerables: Option<HashMap<String, PolicyTriggerableInputs>>,
) -> Result<(sqlx::Transaction<'a, sqlx::Postgres>, String, i64)> {
    use sql_builder::prelude::*;

    // A rename moves the app to ns.path, so the destination must also be within
    // the token's write scope, not just the source path.
    if let Some(npath) = ns.path.as_deref() {
        check_scopes(&authed, || format!("apps:write:{}", npath))?;
        if npath != path {
            check_proper_path(npath)?;
        }
    }

    if raw_app {
        if let Some(value) = ns.value.as_ref() {
            validate_raw_app_value(&value.0)?;
            if let Some(policy) = ns.policy.as_mut() {
                fill_policy_pins(&value.0, policy)?;
            }
        }
    }
    if let Some(value) = ns.value.as_ref() {
        windmill_common::worker::check_deno_enabled_in_app(w_id, &value.0)?;
        windmill_common::worker::check_ansible_enabled_in_app(&value.0)?;
    }
    let new_icon = ns
        .icon
        .as_ref()
        .map(|icon| icon_columns(icon.as_ref()))
        .transpose()?;

    if ns.policy.is_some() && ns.execution_mode.is_some() {
        return Err(Error::BadRequest(
            "Send execution_mode either inside the policy or alone, not both".to_string(),
        ));
    }
    // The policy a mode-only change writes is only known under the row lock, so a builder's
    // check on it runs there.
    let mode_only = ns.policy.is_none() && ns.value.is_none() && ns.execution_mode.is_some();

    let composes_only = caller_capabilities(&db, w_id, &authed).await?.apps == AuthorLevel::Compose;
    if composes_only {
        // Restoring a full-code version always sends allow_kind_change. A builder converts
        // nothing, so drop it and let the locked kind check below refuse an actual conversion.
        ns.allow_kind_change = None;
    }
    if composes_only && !mode_only {
        validate_operator_composed_app(
            &authed,
            &db,
            &user_db,
            w_id,
            BuilderAppWrite::Deploy,
            raw_app,
            ns.value.as_ref().map(|v| v.0.as_ref()),
            ns.policy.as_mut(),
        )
        .await?;
    }

    // Resolved on the (non-RLS) pool before the RLS transaction opens, for the reason
    // `create_app` states, with the same known, accepted rename race (see
    // `resolve_on_behalf_of`). Submitting a policy is how a deployer claims the app's execution
    // identity; a deploy that sent none claims nothing, so whoever the app already runs as
    // stays, which `refuse_value_without_policy` allows only to who may keep it.
    let mut preserved_on_behalf_of: Option<String> = None;
    if let Some(npolicy) = ns.policy.as_mut() {
        let should_preserve = ns.preserve_on_behalf_of.unwrap_or(false)
            && windmill_common::can_preserve_on_behalf_of(&authed)
            && (npolicy.on_behalf_of.is_some() || npolicy.on_behalf_of_email.is_some());

        if should_preserve {
            npolicy.on_behalf_of = windmill_common::resolve_on_behalf_of(
                npolicy.on_behalf_of_email.as_deref(),
                npolicy.on_behalf_of.as_deref(),
                true,
                &authed,
                w_id,
                &db,
            )
            .await?;
        } else {
            npolicy.on_behalf_of = Some(username_to_permissioned_as(&authed.username));
        }
        npolicy.on_behalf_of_email = stored_on_behalf_of_email(npolicy, w_id, &db).await?;
        if should_preserve {
            preserved_on_behalf_of = audited_on_behalf_of(npolicy, &authed);
        }
    }

    // Resolved before the transaction for the reason above; checked against the row
    // as written, once every field below has landed.
    let public_apps_allowed = public_apps_allowed(&db, w_id).await?;

    let mut tx = user_db.clone().begin(&authed).await?;

    // `app_version.raw_app` is set by whichever endpoint writes the version, so a
    // value deployed through the wrong one converts the app and strands its bundle.
    // `FOR UPDATE` holds the app row until this transaction appends its own version,
    // so a concurrent deploy of the other kind can't land between check and append.
    // A conversion the caller allows to a kind the app never had makes it a new app of that
    // kind, which runs isolated: the policy is rewritten below with `sandbox_optional`
    // dropped. Going back to a kind of its own history (a restore) keeps the marker.
    let kind_changes = if ns.value.is_some() {
        let deployed_version = sqlx::query_scalar!(
            "SELECT versions[array_upper(versions, 1)] FROM app
             WHERE path = $1 AND workspace_id = $2 FOR UPDATE",
            path,
            w_id
        )
        .fetch_optional(&mut *tx)
        .await?
        .flatten();
        let deployed_raw_app = match deployed_version {
            // A separate statement: it needs the head the lock above pinned, not
            // the snapshot the locking statement started from.
            Some(version) => {
                sqlx::query_scalar!("SELECT raw_app FROM app_version WHERE id = $1", version)
                    .fetch_optional(&mut *tx)
                    .await?
            }
            None => None,
        };
        if !ns.allow_kind_change.unwrap_or(false) {
            reject_kind_change(path, raw_app, deployed_raw_app)?;
        }
        deployed_raw_app.is_some_and(|deployed| deployed != raw_app)
            && !sqlx::query_scalar::<_, bool>(
                "SELECT EXISTS(SELECT 1 FROM app_version v JOIN app a ON a.id = v.app_id
                 WHERE a.path = $1 AND a.workspace_id = $2 AND v.raw_app = $3)",
            )
            .bind(path)
            .bind(w_id)
            .bind(raw_app)
            .fetch_one(&mut *tx)
            .await?
    } else {
        false
    };

    // Under the row lock, so a policy naming someone else cannot land between this check and
    // the version appended below.
    if ns.value.is_some()
        && ns.policy.is_none()
        && !windmill_common::can_preserve_on_behalf_of(&authed)
    {
        let deployed = sqlx::query_scalar!(
            "SELECT policy FROM app WHERE path = $1 AND workspace_id = $2 FOR UPDATE",
            path,
            w_id
        )
        .fetch_optional(&mut *tx)
        .await?;
        refuse_value_without_policy(path, deployed, &authed)?;
    }

    let npath = if ns.policy.is_some()
        || ns.path.is_some()
        || ns.summary.is_some()
        || ns.custom_path.is_some()
        || new_icon.is_some()
        || ns.execution_mode.is_some()
        // A source deploy may send nothing but the value, and its runnables are
        // what the derived grants describe: skipping the UPDATE here would keep
        // the grants keyed to the sources this deploy just replaced.
        || derived_triggerables.is_some()
        || kind_changes
    {
        let mut sqlb = SqlBuilder::update_table("app");
        sqlb.and_where_eq("path", "?".bind(&path));
        sqlb.and_where_eq("workspace_id", "?".bind(&w_id));

        if let Some(npath) = &ns.path {
            if npath != path {
                require_owner_of_path(&authed, path)?;
                windmill_api_auth::require_rename_destination_writer(
                    &authed, npath, w_id, &mut *tx,
                )
                .await?;

                // The destination is what a guest session would be scoped to. A rename
                // that carries no policy keeps the deployed mode, read under the row
                // lock so a policy update landing alongside cannot slip a guest app
                // onto a path it cannot be scoped to.
                let stated = ns
                    .policy
                    .as_ref()
                    .and_then(|p| p.stated_execution_mode())
                    .or(ns.execution_mode);
                let mode = match stated {
                    Some(mode) => mode,
                    None => sqlx::query_scalar::<_, Option<String>>(
                        "SELECT policy->>'execution_mode' FROM app
                         WHERE path = $1 AND workspace_id = $2 FOR UPDATE",
                    )
                    .bind(path)
                    .bind(w_id)
                    .fetch_optional(&mut *tx)
                    .await?
                    .flatten()
                    .and_then(|m| {
                        serde_json::from_value::<ExecutionMode>(serde_json::Value::String(m)).ok()
                    })
                    .unwrap_or_default(),
                };
                refuse_unscopable_guest_app(npath, mode)?;

                let exists = sqlx::query_scalar!(
                    "SELECT EXISTS(SELECT 1 FROM app WHERE path = $1 AND workspace_id = $2)",
                    npath,
                    w_id
                )
                .fetch_one(&mut *tx)
                .await?
                .unwrap_or(false);

                if exists {
                    return Err(Error::BadRequest(format!(
                        "App with path {} already exists",
                        npath
                    )));
                }
            }
            sqlb.set_str("path", npath);
        }

        if let Some(nsummary) = &ns.summary {
            sqlb.set_str("summary", nsummary);
        }

        if let Some((icon, icon_image)) = &new_icon {
            match icon {
                Some(icon) => sqlb.set_str("icon", icon.to_string()),
                None => sqlb.set("icon", "NULL"),
            };
            match icon_image {
                IconImage::Set(src) => {
                    sqlb.set_str("icon_image", src);
                }
                IconImage::Clear => {
                    sqlb.set("icon_image", "NULL");
                }
                IconImage::Keep => {}
                IconImage::Stored(hash) => check_stored_image(&mut *tx, w_id, path, hash).await?,
            }
        }

        if let Some(ncustom_path) = &ns.custom_path {
            require_admin(authed.is_admin, &authed.username)?;
            let scoped =
                *CLOUD_HOSTED || APP_WORKSPACED_ROUTE.load(std::sync::atomic::Ordering::Relaxed);

            if ncustom_path.is_empty() {
                sqlb.set("custom_path", "NULL");
            } else {
                if check_custom_path(ncustom_path).is_err() {
                    let stored = sqlx::query_scalar::<_, Option<String>>(
                        "SELECT custom_path FROM app WHERE path = $1 AND workspace_id = $2",
                    )
                    .bind(path)
                    .bind(w_id)
                    .fetch_optional(&mut *tx)
                    .await?
                    .flatten();
                    if stored.as_deref() != Some(ncustom_path.as_str()) {
                        check_custom_path(ncustom_path)?;
                    }
                }
                // Same predicate as before (the check is correct): the app's
                // own row in this workspace is excluded, so a single-workspace
                // edit still works. In global mode a copy of this app in
                // another workspace is a genuine conflict (one global route) —
                // surface which workspace so it can be resolved.
                let conflict = sqlx::query!(
                    "SELECT workspace_id, path FROM app WHERE custom_path = $1 AND ($2::TEXT IS NULL OR workspace_id = $2) AND NOT (path = $3 AND workspace_id = $4) LIMIT 1",
                    ncustom_path,
                    if scoped { Some(w_id) } else { None },
                    path,
                    w_id
                )
                .fetch_optional(&mut *tx)
                .await?;

                if let Some(conflict) = conflict {
                    return Err(custom_path_conflict_error(
                        ncustom_path,
                        &conflict.path,
                        &conflict.workspace_id,
                        scoped,
                    ));
                }
                sqlb.set_str("custom_path", ncustom_path);
            }
        }

        // A source deploy brings triggerables derived from its value but may send
        // no policy at all, in which case the rest of the deployed one carries
        // over. Either way a policy is about to be written wholesale.
        let caller_sent_policy = ns.policy.is_some();
        if caller_sent_policy
            || derived_triggerables.is_some()
            || ns.execution_mode.is_some()
            || kind_changes
        {
            // A policy written without a new version is no longer the version author's alone: a
            // viewer's approval exempts neither unless both are (`app_deployers_exempt`).
            if ns.value.is_none() {
                let editor = version_author(&db, &authed, w_id).await?;
                sqlx::query(
                    "UPDATE app SET policy_edited_by = $1, policy_edited_at = now()
                        WHERE path = $2 AND workspace_id = $3",
                )
                .bind(editor)
                .bind(path)
                .bind(w_id)
                .execute(&mut *tx)
                .await?;
            }
            // One locked read serving everything below: the mode an omitted one
            // inherits, the already-anonymous check, and the policy a source
            // deploy or a mode-only change carries over. FOR UPDATE holds the row
            // until this transaction's UPDATE commits, so a policy edit landing
            // between the read and the write cannot be clobbered by this stale
            // snapshot.
            let deployed_row = sqlx::query!(
                "SELECT policy, sandbox_optional FROM app WHERE path = $1 AND workspace_id = $2 FOR UPDATE",
                path,
                w_id
            )
            .fetch_optional(&mut *tx)
            .await?;
            let sandbox_optional =
                !kind_changes && deployed_row.as_ref().is_some_and(|r| r.sandbox_optional);
            let deployed = deployed_row.map(|r| r.policy);
            let deployed_policy = deployed
                .as_ref()
                .and_then(|p| serde_json::from_value::<Policy>(p.clone()).ok());

            let stated_sandbox = ns.policy.as_ref().and_then(|p| p.sandbox);
            let mut npolicy = match ns.policy.take() {
                Some(npolicy) => npolicy,
                None if deployed.is_none() => {
                    return Err(Error::NotFound(format!("App {path} not found")))
                }
                // Carrying the deployed policy forward is only safe if all of it
                // survived the round trip; a partial one would silently drop
                // `on_behalf_of`, sandboxing or S3 rules.
                None => deployed_policy.clone().ok_or_else(|| {
                    Error::internal_err(format!("app {path} has no readable policy to update"))
                })?,
            };
            if let Some(triggerables) = derived_triggerables {
                npolicy.triggerables = None;
                npolicy.triggerables_v2 = Some(triggerables);
            }
            // A policy that does not state `sandbox` keeps the app's current setting, and the
            // stored policy always states it, so no reader depends on what a missing key means.
            npolicy.sandbox = match stated_sandbox {
                Some(stated) => Some(stated),
                None if kind_changes => Some(true),
                None => Some(
                    deployed_policy
                        .as_ref()
                        .and_then(|d| d.sandbox)
                        .unwrap_or(true),
                ),
            };
            require_isolation_unless_optional(path, &mut npolicy, sandbox_optional)?;
            if let Some(mode) = ns.execution_mode {
                // A policy write from someone who cannot keep the run-as user rebinds it
                // to them, so the mode alone must not let them open an app running as
                // someone else to a new audience. A builder who may keep it is refused too:
                // its deploy checks the triggerables against its own RLS, which needs a
                // second pool connection and so cannot run under this lock.
                if policy_runs_as_another(&npolicy, &authed)
                    && (composes_only || !windmill_common::can_preserve_on_behalf_of(&authed))
                {
                    let runs_as = npolicy
                        .on_behalf_of_email
                        .as_deref()
                        .or(npolicy.on_behalf_of.as_deref())
                        .unwrap_or("another user");
                    return Err(Error::PermissionDenied(if composes_only {
                        format!(
                            "app {path} runs as {runs_as}: change who can open it by deploying it"
                        )
                    } else {
                        format!(
                            "app {path} runs as {runs_as}: only admins and members of \
                             wm_deployers can change who can open it without deploying it, and a \
                             deploy from you makes it run as you"
                        )
                    }));
                }
                npolicy.set_execution_mode(mode);
                if composes_only {
                    // A mode-only change keeps every other field, so turning an unsandboxed app
                    // into a sandboxed one is left to a deploy.
                    if npolicy.sandbox == Some(false) {
                        return Err(Error::PermissionDenied(format!(
                            "app {path} is not sandboxed: change who can open it by deploying it"
                        )));
                    }
                    check_operator_composed_app(
                        BuilderAppWrite::Deploy,
                        raw_app,
                        None,
                        Some(&mut npolicy),
                    )?;
                }
            }
            validate_frontend_sdk_scopes(&npolicy)?;
            check_policy_tags(&db, w_id, &npolicy, &authed).await?;
            // The policy is written wholesale, so one that states no mode would
            // otherwise re-permission the app to the create-time default: a
            // `viewer` app would start running on the publisher's identity. Keep
            // the deployed mode instead, and make the stored policy state it. A
            // builder may not deploy `Viewer` (see `check_operator_composed_app`),
            // so a builder's redeploy over a viewer-mode app makes it `Publisher`.
            if npolicy.stated_execution_mode().is_none() {
                let deployed_mode = deployed_policy
                    .as_ref()
                    .map(|d| d.execution_mode())
                    .unwrap_or_default();
                npolicy.set_execution_mode(
                    if composes_only && deployed_mode == ExecutionMode::Viewer {
                        ExecutionMode::Publisher
                    } else {
                        deployed_mode
                    },
                );
            }
            refuse_unscopable_guest_app(
                ns.path.as_deref().unwrap_or(path),
                npolicy.execution_mode(),
            )?;
            // An unreadable deployed policy reads as not already-in-mode, the strict
            // direction, as for the protection rule below.
            refuse_guest_mode_where_unavailable(
                ns.path.as_deref().unwrap_or(path),
                npolicy.execution_mode(),
                deployed_policy.as_ref().map(|d| d.execution_mode()),
            )?;
            if let Some(rule) =
                deployment_rule_for_mode(npolicy.execution_mode()).filter(|_| !authed.is_admin)
            {
                // Restricted users may keep deploying an app that is already open
                // to this audience, but widening one is gated by the matching
                // protection rule. An unreadable deployed policy reads as not
                // already-widened, the strict direction.
                let already_in_mode = deployed
                    .as_ref()
                    .and_then(|p| p.get("execution_mode"))
                    .and_then(|m| m.as_str())
                    == Some(npolicy.execution_mode().as_str());
                if !already_in_mode {
                    if let RuleCheckResult::Blocked(msg) = check_user_against_rule(
                        w_id,
                        &rule,
                        &authed.username,
                        &authed.groups,
                        authed.is_admin,
                        &db,
                    )
                    .await?
                    {
                        return Err(Error::PermissionDenied(msg));
                    }
                }
            }
            sqlb.set(
                "policy",
                quote(serde_json::to_string(&json!(npolicy)).map_err(|e| {
                    Error::BadRequest(format!("failed to serialize policy: {}", e))
                })?),
            );
            if kind_changes {
                sqlb.set("sandbox_optional", "false");
            }
        }

        sqlb.returning("path");

        let sql = sqlb.sql().map_err(|e| Error::internal_err(e.to_string()))?;
        let npath_o: Option<String> = sqlx::query_scalar(&sql).fetch_optional(&mut *tx).await?;
        not_found_if_none(npath_o, "App", path)?
    } else {
        path.to_owned()
    };
    // Outside the builder above, which needs at least one column of its own to SET.
    if let Some(nlabels) = &ns.labels {
        let updated = sqlx::query_scalar!(
            "UPDATE app SET labels = $1 WHERE path = $2 AND workspace_id = $3 RETURNING path",
            nlabels as &[String],
            &npath,
            w_id
        )
        .fetch_optional(&mut *tx)
        .await?;
        not_found_if_none(updated, "App", &npath)?;
    }
    let v_id = if let Some(nvalue) = &ns.value {
        let app_id = sqlx::query_scalar!(
            "SELECT id FROM app WHERE path = $1 AND workspace_id = $2",
            npath,
            w_id
        )
        .fetch_optional(&mut *tx)
        .await?;
        let app_id = not_found_if_none(app_id, "App", &npath)?;

        // `.get()` keeps the raw text (and thus key order); strip any NUL so the
        // `json`→`jsonb` conversion downstream (fork, indexing) can't choke on it.
        let value = strip_json_nul(nvalue.0.get());
        if matches!(value, Cow::Owned(_)) {
            tracing::warn!(path = %npath, "stripped NUL character(s) from app value on update");
        }
        let author = version_author(&db, &authed, w_id).await?;
        let v_id = sqlx::query_scalar!(
            "INSERT INTO app_version
                (app_id, value, created_by, raw_app)
                VALUES ($1, $2::text::json, $3, $4) RETURNING id",
            app_id,
            value.as_ref(),
            author,
            raw_app
        )
        .fetch_one(&mut *tx)
        .await?;

        let updated = sqlx::query!(
            "UPDATE app SET versions = array_append(versions, $1::bigint) WHERE path = $2 AND workspace_id = $3",
            v_id,
            npath,
            w_id
        )
        .execute(&mut *tx)
        .await?
        .rows_affected();
        // Rolls back the version inserted above when no app row was updated.
        if updated == 0 {
            return Err(Error::NotFound(format!("App {npath} not found")));
        }
        sqlx::query(
            "UPDATE app SET policy_edited_by = NULL, policy_edited_at = NULL
                WHERE path = $1 AND workspace_id = $2",
        )
        .bind(&npath)
        .bind(w_id)
        .execute(&mut *tx)
        .await?;
        v_id
    } else {
        let v_id = sqlx::query_scalar!(
            "SELECT  app.versions[array_upper(app.versions, 1)] FROM app WHERE path = $1 AND workspace_id = $2",
            npath,
            w_id
        )
        .fetch_optional(&mut *tx)
        .await?;
        let v_id = not_found_if_none(v_id, "App", &npath)?;
        if let Some(v_id) = v_id {
            v_id
        } else {
            return Err(Error::BadRequest(format!(
                "App with path {} not found",
                npath
            )));
        }
    };
    if !public_apps_allowed
        && sqlx::query_scalar!(
            "SELECT policy->>'execution_mode' = 'anonymous' FROM app
             WHERE path = $1 AND workspace_id = $2",
            npath,
            w_id
        )
        .fetch_one(&mut *tx)
        .await?
        .unwrap_or(false)
    {
        return Err(public_app_requires_plan(&npath));
    }
    // CLI / git-sync deploys ask us to preserve any existing user draft at this
    // path instead of wiping it as part of the deploy. Only wipe the deployer's
    // own draft (plus the legacy NULL-email row) — see create_app_internal.
    // A mode-only change publishes nothing from the draft, so it keeps it.
    if !ns.skip_draft_deletion.unwrap_or(false) && !mode_only {
        sqlx::query!(
            "DELETE FROM draft WHERE path = $1 AND workspace_id = $2 AND typ IN ('app', 'raw_app') \
             AND (email = $3 OR email IS NULL)",
            path,
            &w_id,
            &authed.email,
        )
        .execute(&mut *tx)
        .await?;
    }
    if npath != path {
        // Everything left at the old path is a draft this deploy didn't consume
        // — teammates' rows, and the deployer's own when the caller asked us to
        // keep it. Carry them rather than strand them.
        windmill_common::user_drafts::move_drafts_for_path(
            &mut tx,
            &w_id,
            &[UserDraftItemKind::App, UserDraftItemKind::RawApp],
            path,
            &npath,
        )
        .await?;
    }
    audit_log(
        &mut *tx,
        &authed,
        "apps.update",
        ActionKind::Update,
        w_id,
        Some(&npath),
        None,
    )
    .await?;
    if let Some(on_behalf_of) = preserved_on_behalf_of {
        audit_log(
            &mut *tx,
            &authed,
            "apps.on_behalf_of",
            ActionKind::Update,
            w_id,
            Some(&npath),
            Some(
                [
                    ("on_behalf_of", on_behalf_of.as_str()),
                    ("action", "update"),
                ]
                .into(),
            ),
        )
        .await?;
    }
    let tx = PushIsolationLevel::Transaction(tx);
    let mut args: HashMap<String, Box<serde_json::value::RawValue>> = HashMap::new();
    if let Some(dm) = ns.deployment_message {
        args.insert("deployment_message".to_string(), to_raw_value(&dm));
    }
    args.insert("parent_path".to_string(), to_raw_value(&path));
    let (dependency_job_uuid, new_tx) = push(
        &db,
        tx,
        w_id,
        JobPayload::AppDependencies {
            path: npath.clone(),
            version: v_id,
            debouncing_settings: Default::default(),
        },
        PushArgs { args: &args, extra: None },
        &authed.username,
        &authed.email,
        windmill_common::users::username_to_permissioned_as(&authed.username),
        authed.token_prefix.as_deref(),
        authed.username_override.as_deref(),
        None,
        None,
        None,
        None,
        None,
        None,
        false,
        false,
        None,
        true,
        None,
        None,
        None,
        None,
        Some(&authed.clone().into()),
        false,
        None,
        None,
        None,
        None,
    )
    .await?;
    tracing::info!("Pushed app dependency job {}", dependency_job_uuid);
    Ok((new_tx, npath, v_id))
}

#[derive(Debug, Deserialize, Clone)]
pub struct ExecuteApp {
    /// The app version the caller last loaded. Used only as a policy-cache
    /// freshness hint: when it differs from the cached entry the policy is
    /// refetched, so a redeploy takes effect immediately. It does not select which
    /// version runs — the policy and runnables are always the app's current ones.
    pub version: Option<i64>,
    /// The app script id (from the `app_script` table) to execute.
    pub id: Option<i64>,
    pub args: HashMap<String, Box<RawValue>>,
    // - script: script/<path>
    // - flow: flow/<path>
    pub path: Option<String>,
    pub component: String,
    /// Preview only: the version of the `script/<path>` runnable to run, as its pin in the app
    /// being edited names it. A deployed app takes its pin from the policy.
    pub hash: Option<ScriptHash>,
    pub raw_code: Option<RawCode>,
    // if set, the app is executed as viewer with the given static fields
    pub force_viewer_static_fields: Option<StaticFields>,
    pub force_viewer_one_of_fields: Option<OneOfFields>,
    pub force_viewer_allow_user_resources: Option<AllowUserResources>,
    pub force_viewer_sensitive_inputs: Option<Vec<String>>,
    pub force_viewer_delete_after_secs: Option<i32>,
    /// Runnable query parameters (e.g., memory_id for chat-enabled flows)
    pub run_query_params: Option<RunJobQuery>,
    /// Map of relative-import script path -> temp storage hash. Only honored for
    /// inline-script (raw_code, preview) execution so `wmill app dev` resolves
    /// those imports from not-yet-deployed local content instead of deployed.
    pub temp_script_refs: Option<HashMap<String, String>>,
    /// Preview mode only: run as this identity instead of the caller, as the deployed app
    /// would in publisher mode. See `jobs::preview_on_behalf_of`.
    pub on_behalf_of: Option<String>,
    /// Preview mode only: the inline runnable's `viewer_data_access` policy setting, which run
    /// mode reads from the deployed policy instead.
    pub viewer_data_access: Option<bool>,
    /// Preview mode only: run the caller's own draft of the workspace script the runnable
    /// names, as `/jobs/run/preview_flow` does for flow steps.
    #[serde(default)]
    pub use_drafts: bool,
}

fn digest(code: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(code);
    let result = hasher.finalize();
    format!("rawscript/{:x}", result)
}

/// Canonical `runnable_path` for a run-mode no-id inline app component:
/// `<app_path>/<component>` — byte-for-byte what the runtime frontend sends. It is
/// the relative-import base, so the caller must not steer it: reject a `component`
/// that isn't a single non-empty path segment (empty, a separator, or `.`/`..`
/// would walk the base out of the app, and a bare `rawscript/<sha>` policy key
/// does not pin the component).
fn inline_run_path(app_path: &str, component: &str) -> Result<String> {
    if component.is_empty()
        || component.contains('/')
        || component.contains('\\')
        || component == "."
        || component == ".."
    {
        return Err(Error::BadRequest(
            "component id must be a single non-empty path segment".to_string(),
        ));
    }
    Ok(format!("{app_path}/{component}"))
}

/// The language and cache TTL of a deployed `inlineScript` object. `None` for one that names no
/// job language (a `frontend` script), which therefore never runs as a job.
fn deployed_inline_settings(script: &serde_json::Value) -> Option<(ScriptLang, Option<i32>)> {
    let language = serde_json::from_value(script.get("language")?.clone()).ok()?;
    let cache_ttl = script
        .get("cache_ttl")
        .and_then(|t| t.as_i64())
        .and_then(|t| i32::try_from(t).ok());
    Some((language, cache_ttl))
}

/// The database studio runs its queries under its own component id or that id with one of
/// these suffixes (`appPolicy.ts` pins them so), as `(component, component id)`.
fn db_explorer_component_ids(component: &str) -> (String, String) {
    let base = ["_count", "_insert", "_delete", "_update"]
        .iter()
        .find_map(|s| component.strip_suffix(s))
        .unwrap_or(component);
    (component.to_string(), base.to_string())
}

/// The language the database studio builds its queries in for the database type its
/// component is configured with (`getLanguageByResourceType`).
fn db_explorer_language(selected: &str) -> Option<ScriptLang> {
    Some(match selected {
        "postgresql" | "datatable" => ScriptLang::Postgresql,
        "mysql" => ScriptLang::Mysql,
        "ms_sql_server" | "mssql" => ScriptLang::Mssql,
        "snowflake" | "snowflake_oauth" => ScriptLang::Snowflake,
        "bigquery" => ScriptLang::Bigquery,
        "ducklake" | "duckdb" => ScriptLang::DuckDb,
        _ => return None,
    })
}

async fn get_on_behalf_details_from_policy_and_authed(
    policy: &Policy,
    opt_authed: &Option<ApiAuthed>,
    w_id: &str,
    db: &DB,
) -> Result<(String, String, String)> {
    // A guest acts only through an app open to guests — or to everyone. A members-only
    // mode means the policy changed after the session was issued. Decided here, in the
    // one resolver every on-behalf path (runs, S3 reads, uploads) goes through.
    if opt_authed
        .as_ref()
        .is_some_and(|a| windmill_api_auth::scopes::has_guest_sentinel(a.scopes.as_deref()))
        && !matches!(
            policy.execution_mode(),
            ExecutionMode::Guest | ExecutionMode::Anonymous
        )
    {
        return Err(Error::PermissionDenied(
            "this app is not open to guests".to_string(),
        ));
    }
    let (username, permissioned_as, email) = match policy.execution_mode() {
        ExecutionMode::Anonymous => {
            let username = opt_authed
                .as_ref()
                .map(|a| a.username.clone())
                .unwrap_or_else(|| windmill_common::usernames::ANONYMOUS_USERNAME.to_string());
            let (permissioned_as, email) = get_on_behalf_of(&policy, w_id, db).await?;
            (username, permissioned_as, email)
        }
        // Guest runs as the publisher exactly as Publisher does; the two differ only
        // in who is let through the door, which is settled before we get here.
        ExecutionMode::Publisher | ExecutionMode::Guest => {
            let username = opt_authed
                .as_ref()
                .map(|a| a.username.clone())
                .ok_or_else(|| {
                    Error::BadRequest(
                        "publisher execution mode requires authentication".to_string(),
                    )
                })?;
            let (permissioned_as, email) = get_on_behalf_of(&policy, w_id, db).await?;
            (username, permissioned_as, email)
        }
        ExecutionMode::Viewer => {
            let (username, email) = opt_authed
                .as_ref()
                .map(|a| (a.username.clone(), a.email.clone()))
                .ok_or_else(|| {
                    Error::BadRequest("Required to be authed in viewer mode".to_string())
                })?;
            (
                username.clone(),
                username_to_permissioned_as(&username),
                email,
            )
        }
    };

    Ok((username, permissioned_as, email))
}

/// Convert the triggerables from the old format to the new format.
fn empty_triggerables(mut policy: Policy) -> Policy {
    use std::mem::take;
    if let Some(triggerables) = take(&mut policy.triggerables) {
        let mut triggerables_v2 = take(&mut policy.triggerables_v2).unwrap_or_default();
        for (k, static_inputs) in triggerables.into_iter() {
            triggerables_v2.insert(
                k,
                PolicyTriggerableInputs { static_inputs, ..Default::default() },
            );
        }
        policy.triggerables_v2 = Some(triggerables_v2);
    }
    policy
}

lazy_static! {
    /// Deployed-app policies keyed by `(workspace_id, path)`, value
    /// `(cached_version, policy, cached_at)`. The policy carries the
    /// authorization-critical `execution_mode` (anonymous/public), so a stale entry
    /// keeps a revoked app publicly executable (GHSA-r5v4-cxh9-7qhq). An entry is
    /// reused only when all three freshness signals agree, each covering a case the
    /// others can't:
    /// - the caller's `version` still matches `cached_version` (a redeploy bumps the
    ///   version -> instant refetch, for free since it's in the request);
    /// - the `notify_app_policy_change` event has not evicted the key (policy-only
    ///   change or deletion, which don't bump the version — see
    ///   `invalidate_app_policy_cache` and `process_notify_event`);
    /// - the entry is within its TTL (backstop for a missed event or a restart).
    static ref APP_POLICY_CACHE: cache::Cache<(String, String), (Option<i64>, Arc<DeployedPolicy>, std::time::Instant)> =
        cache::Cache::new(1000);
}

/// What `execute_component` runs a deployed app against.
struct DeployedPolicy {
    policy: Policy,
    /// Runnable id -> argument -> context property (`username`, `email`, `groups`,
    /// `workspace`, `author`), for every context input the app's runnables declare
    /// (`app_ctx_inputs`). Read
    /// from the deployed app rather than taken from the request, which only says what
    /// the browser chose to send: a runnable filters rows on these. A deploy that
    /// changes them under an unchanged policy evicts nothing, so a caller still naming
    /// the replaced version keeps the previous declarations until the entry's TTL.
    ctx_inputs: HashMap<String, HashMap<String, String>>,
    /// The version `policy` was read with, which the run's inline scripts and context inputs
    /// come from too: a viewer's approval is checked against it, so what runs is what they
    /// approved even when the app is deployed again meanwhile.
    deployed: Option<DeployedVersion>,
}

/// An app's live version, as a viewer approves running it as them.
#[derive(Clone)]
struct DeployedVersion {
    id: i64,
    deployed_by: String,
    deployed_at: chrono::DateTime<chrono::Utc>,
    /// The policy changes without a new version on a policy-only update, and decides what runs
    /// (static inputs, the execution mode): an approval covers the one it was given with.
    settings_digest: i64,
    /// Who changed the policy since this version was deployed, without deploying one.
    policy_edited: Option<(String, chrono::DateTime<chrono::Utc>)>,
}

/// The version of a runnable an app's policy names by path, as a viewer approves it.
#[derive(Clone)]
struct RunnablePin {
    version: i64,
    /// Who deployed that version and when; `None` for an agent, whose resource does not record
    /// who last edited it, so it is always approved.
    deployer: Option<(String, chrono::DateTime<chrono::Utc>)>,
}

/// `script/<path>`, `flow/<path>` and `agent/<path>` of every runnable the policy names: what the
/// app runs by path, at whatever is deployed there when it runs. Keyed as a run resolves them
/// (`execute_component` looks `{component}:{path}` up with an unrestricted component, so each
/// suffix after a colon is a candidate). Hub scripts are pinned by their path already.
/// A script pinned to a version is keyed by it too: two runnables can pin one path differently.
fn declared_runnables(policy: &Policy) -> BTreeSet<String> {
    policy
        .triggerables_v2
        .iter()
        .flat_map(|t| t.iter().map(|(key, inputs)| (key, inputs.hash)))
        .chain(
            policy
                .triggerables
                .iter()
                .flat_map(|t| t.keys().map(|key| (key, None))),
        )
        .flat_map(|(key, hash)| {
            std::iter::once(key.as_str())
                .chain(key.match_indices(':').map(|(i, _)| &key[i + 1..]))
                .map(move |candidate| (candidate, hash))
        })
        .filter_map(|(candidate, hash)| match candidate.strip_prefix("agent/") {
            Some(agent) => {
                let agent = agent.strip_prefix('/').unwrap_or(agent);
                (!agent.is_empty()).then(|| format!("agent/{agent}"))
            }
            None => RunnableRef::from_prefixed(candidate)
                .ok()
                .filter(|r| r.hub_id().is_none())
                .map(|r| match hash {
                    Some(hash) if !r.is_flow() => pinned_script_key(r.path(), hash),
                    _ => pin_key(r.is_flow(), r.path()),
                }),
        })
        .collect()
}

fn pin_key(is_flow: bool, path: &str) -> String {
    format!("{}/{path}", if is_flow { "flow" } else { "script" })
}

fn pinned_script_key(path: &str, hash: ScriptHash) -> String {
    format!("script/{path}@{hash}")
}

/// The path and version of a `pinned_script_key` without its `script/`.
fn split_pinned_script(key_path: &str) -> Option<(&str, ScriptHash)> {
    let (path, hash) = key_path.rsplit_once('@')?;
    Some((
        path,
        ScriptHash(windmill_common::scripts::to_i64(hash).ok()?),
    ))
}

/// What an agent's pin covers: its resource value, which says what it runs.
pub(crate) fn agent_pin(value: &serde_json::Value) -> i64 {
    settings_digest(&value.to_string())
}

/// The version deployed now of each runnable in `keys`, as a run resolves it.
async fn current_pins(
    db: &DB,
    w_id: &str,
    keys: &BTreeSet<String>,
) -> Result<BTreeMap<String, RunnablePin>> {
    let paths = |kind: &str| -> Vec<String> {
        keys.iter()
            .filter_map(|k| k.strip_prefix(kind))
            .map(str::to_string)
            .collect()
    };
    let (mut scripts, flows) = (paths("script/"), paths("flow/"));
    let mut pins = BTreeMap::new();
    let mut pinned = vec![];
    scripts.retain(|p| match split_pinned_script(p) {
        Some((_, hash)) => {
            pinned.push((format!("script/{p}"), hash));
            false
        }
        None => true,
    });
    for (key, hash) in pinned {
        let deployer: Option<(String, chrono::DateTime<chrono::Utc>)> = sqlx::query_as(
            "SELECT created_by, created_at FROM script WHERE hash = $1 AND workspace_id = $2",
        )
        .bind(hash.0)
        .bind(w_id)
        .fetch_optional(db)
        .await?;
        // A pin to a version this workspace lacks fails when it runs: nothing to approve.
        if let Some(deployer) = deployer {
            pins.insert(
                key,
                RunnablePin { version: hash.0, deployer: Some(deployer) },
            );
        }
    }
    if !scripts.is_empty() {
        let rows: Vec<(String, i64, String, chrono::DateTime<chrono::Utc>)> = sqlx::query_as(
            "SELECT DISTINCT ON (path) path, hash, created_by, created_at FROM script
                WHERE workspace_id = $1 AND path = ANY($2) AND deleted = false
                    AND lock IS NOT NULL AND lock_error_logs IS NULL
                ORDER BY path, created_at DESC",
        )
        .bind(w_id)
        .bind(&scripts)
        .fetch_all(db)
        .await?;
        for (path, version, deployed_by, deployed_at) in rows {
            pins.insert(
                format!("script/{path}"),
                RunnablePin { version, deployer: Some((deployed_by, deployed_at)) },
            );
        }
    }
    if !flows.is_empty() {
        let rows: Vec<(String, i64, String, chrono::DateTime<chrono::Utc>)> = sqlx::query_as(
            "SELECT f.path, fv.id, fv.created_by, fv.created_at FROM flow f
                JOIN flow_version fv ON fv.id = f.versions[array_upper(f.versions, 1)]
                WHERE f.workspace_id = $1 AND f.path = ANY($2)",
        )
        .bind(w_id)
        .bind(&flows)
        .fetch_all(db)
        .await?;
        for (path, version, deployed_by, deployed_at) in rows {
            pins.insert(
                format!("flow/{path}"),
                RunnablePin { version, deployer: Some((deployed_by, deployed_at)) },
            );
        }
    }
    let agents = paths("agent/");
    if !agents.is_empty() {
        let rows: Vec<(String, sqlx::types::Json<serde_json::Value>)> = sqlx::query_as(
            "SELECT path, value FROM resource
                WHERE workspace_id = $1 AND path = ANY($2) AND resource_type = 'ai_agent'",
        )
        .bind(w_id)
        .bind(&agents)
        .fetch_all(db)
        .await?;
        for (path, sqlx::types::Json(value)) in rows {
            pins.insert(
                format!("agent/{path}"),
                RunnablePin { version: agent_pin(&value), deployer: None },
            );
        }
    }
    Ok(pins)
}

/// Whether the viewer need not approve the app's own code (its version and its settings): they,
/// or a current admin, deployed the version, and changed the policy since if anyone did.
async fn app_deployers_exempt(
    db: &DB,
    w_id: &str,
    authed: &ApiAuthed,
    deployed: &DeployedVersion,
) -> Result<bool> {
    use crate::run_approval::needs_approval;
    if needs_approval(
        db,
        w_id,
        &authed.email,
        &deployed.deployed_by,
        deployed.deployed_at,
    )
    .await?
    {
        return Ok(false);
    }
    Ok(match &deployed.policy_edited {
        Some((by, at)) => !needs_approval(db, w_id, &authed.email, by, *at).await?,
        None => true,
    })
}

/// What a viewer approves of an app and whether they did: the version and settings, unless
/// exempt, and each runnable the policy names by path at its deployed version, unless its own
/// deployer is exempt.
struct AppReview {
    approved: bool,
    /// Covers the version, its settings and the runnables' versions: what a POST must name.
    review_digest: i64,
    pins: BTreeMap<String, RunnablePin>,
    previous: Option<crate::run_approval::Approval>,
}

async fn review_app(
    db: &DB,
    w_id: &str,
    app_path: &str,
    authed: &ApiAuthed,
    policy: &Policy,
    deployed: &DeployedVersion,
) -> Result<AppReview> {
    let pins = current_pins(db, w_id, &declared_runnables(policy)).await?;
    let mut review = format!("{}:{}", deployed.id, deployed.settings_digest);
    for (key, pin) in &pins {
        review.push_str(&format!("|{key}={}", pin.version));
    }
    let previous = crate::run_approval::approved_version(
        db,
        w_id,
        &authed.email,
        crate::run_approval::APP_KIND,
        app_path,
    )
    .await?;
    let approved = if windmill_api_auth::scopes::has_guest_sentinel(authed.scopes.as_deref()) {
        true
    } else {
        let mut approved = app_deployers_exempt(db, w_id, authed, deployed).await?
            || previous.as_ref().is_some_and(|a| {
                a.version == deployed.id && a.settings_digest == Some(deployed.settings_digest)
            });
        for (key, pin) in &pins {
            if !approved {
                break;
            }
            approved = previous
                .as_ref()
                .is_some_and(|a| a.runnable_versions.get(key) == Some(&pin.version))
                || match &pin.deployer {
                    Some((by, at)) => {
                        !crate::run_approval::needs_approval(db, w_id, &authed.email, by, *at)
                            .await?
                    }
                    None => false,
                };
        }
        approved
    };
    Ok(AppReview { approved, review_digest: settings_digest(&review), pins, previous })
}

/// A Viewer-mode run of a runnable the app names by path: what it pushes must be the version the
/// viewer approved (for an agent, its value), unless its deployer is exempt.
async fn named_runnable_run_approved(
    db: &DB,
    w_id: &str,
    app_path: &str,
    authed: &ApiAuthed,
    key: &str,
    version: i64,
) -> Result<bool> {
    if windmill_api_auth::scopes::has_guest_sentinel(authed.scopes.as_deref()) {
        return Ok(true);
    }
    let deployer: Option<(String, chrono::DateTime<chrono::Utc>)> = if key.starts_with("agent/") {
        None
    } else if key.starts_with("flow/") {
        sqlx::query_as("SELECT created_by, created_at FROM flow_version WHERE id = $1")
            .bind(version)
            .fetch_optional(db)
            .await?
    } else {
        sqlx::query_as(
            "SELECT created_by, created_at FROM script WHERE hash = $1 AND workspace_id = $2",
        )
        .bind(version)
        .bind(w_id)
        .fetch_optional(db)
        .await?
    };
    if let Some((by, at)) = deployer {
        if !crate::run_approval::needs_approval(db, w_id, &authed.email, &by, at).await? {
            return Ok(true);
        }
    }
    Ok(crate::run_approval::approved_version(
        db,
        w_id,
        &authed.email,
        crate::run_approval::APP_KIND,
        app_path,
    )
    .await?
    .is_some_and(|a| a.runnable_versions.get(key) == Some(&version)))
}

fn settings_digest(policy_text: &str) -> i64 {
    let hash = Sha256::digest(policy_text.as_bytes());
    i64::from_be_bytes(hash[..8].try_into().expect("a sha256 is 32 bytes"))
}

/// The app's policy and the live version it was deployed with, read together.
async fn live_app_version(
    db: &DB,
    w_id: &str,
    path: &str,
) -> Result<Option<(String, Option<DeployedVersion>)>> {
    let row: Option<(
        String,
        Option<i64>,
        Option<String>,
        Option<chrono::DateTime<chrono::Utc>>,
        Option<String>,
        Option<chrono::DateTime<chrono::Utc>>,
    )> = sqlx::query_as(
        "SELECT a.policy::text, av.id, av.created_by, av.created_at, a.policy_edited_by,
                a.policy_edited_at
            FROM app a
            LEFT JOIN app_version av ON av.id = a.versions[array_upper(a.versions, 1)]
            WHERE a.path = $1 AND a.workspace_id = $2",
    )
    .bind(path)
    .bind(w_id)
    .fetch_optional(db)
    .await?;
    Ok(row.map(
        |(policy, id, deployed_by, deployed_at, edited_by, edited_at)| {
            let deployed = match (id, deployed_by, deployed_at) {
                (Some(id), Some(deployed_by), Some(deployed_at)) => Some(DeployedVersion {
                    id,
                    deployed_by,
                    deployed_at,
                    settings_digest: settings_digest(&policy),
                    policy_edited: edited_by.zip(edited_at),
                }),
                _ => None,
            };
            (policy, deployed)
        },
    ))
}

async fn load_deployed_policy(db: &DB, w_id: &str, path: &str) -> Result<DeployedPolicy> {
    let (policy, deployed) =
        not_found_if_none(live_app_version(db, w_id, path).await?, "App", path)?;
    let policy: Policy = empty_triggerables(serde_json::from_str(&policy)?);
    let ctx_inputs = deployed_ctx_inputs(db, w_id, path, deployed.as_ref().map(|d| d.id)).await?;
    Ok(DeployedPolicy { policy, ctx_inputs, deployed })
}

async fn deployed_ctx_inputs(
    db: &DB,
    w_id: &str,
    path: &str,
    version: Option<i64>,
) -> Result<HashMap<String, HashMap<String, String>>> {
    let value = sqlx::query_scalar::<_, Option<sqlx::types::Json<serde_json::Value>>>(
        "SELECT app_version.value FROM app
        JOIN app_version ON app_version.id = COALESCE($3, app.versions[array_upper(app.versions, 1)])
        WHERE app.path = $1 AND app.workspace_id = $2",
    )
    .bind(path)
    .bind(w_id)
    .bind(version)
    .fetch_optional(db)
    .await?
    .flatten();
    Ok(value.map(|v| app_ctx_inputs(&v.0)).unwrap_or_default())
}

/// Whether `authed` may have `app_path`'s runnables run as them by the app: any app not in Viewer
/// mode, and a Viewer-mode one on a version they need not approve or approved, with the settings
/// it has (`run_approval`).
async fn viewer_runs_approved(
    db: &DB,
    w_id: &str,
    app_path: &str,
    authed: &ApiAuthed,
    policy: &Policy,
    deployed: Option<&DeployedVersion>,
) -> Result<bool> {
    if policy.execution_mode() != ExecutionMode::Viewer {
        return Ok(true);
    }
    version_runs_approved(db, w_id, app_path, authed, deployed).await
}

async fn version_runs_approved(
    db: &DB,
    w_id: &str,
    app_path: &str,
    authed: &ApiAuthed,
    deployed: Option<&DeployedVersion>,
) -> Result<bool> {
    // A guest's identity exists for the app it was let into, and reaches nothing else.
    if windmill_api_auth::scopes::has_guest_sentinel(authed.scopes.as_deref()) {
        return Ok(true);
    }
    let Some(deployed) = deployed else {
        return Ok(true);
    };
    if app_deployers_exempt(db, w_id, authed, deployed).await? {
        return Ok(true);
    }
    crate::run_approval::is_approved(
        db,
        w_id,
        &authed.email,
        crate::run_approval::APP_KIND,
        app_path,
        deployed.id,
        Some(deployed.settings_digest),
    )
    .await
}

fn run_approval_required(app_path: &str) -> Error {
    Error::Generic(
        StatusCode::PRECONDITION_REQUIRED,
        format!(
            "App {app_path} runs its scripts with your access: reload it to review and approve \
             this version (or read GET and send POST /apps/run_approval/p/{app_path})"
        ),
    )
}

/// The check every route that acts as the viewer for a deployed app's policy makes: in Viewer
/// mode, refused until the viewer approved the live version, and refused to a role that cannot
/// run.
#[cfg(feature = "parquet")]
async fn require_viewer_runs_approved(
    db: &DB,
    w_id: &str,
    app_path: &str,
    opt_authed: &Option<ApiAuthed>,
    policy: &Policy,
    deployed: Option<&DeployedVersion>,
) -> Result<()> {
    let Some(authed) = opt_authed.as_ref() else {
        return Ok(());
    };
    if policy.execution_mode() != ExecutionMode::Viewer {
        return Ok(());
    }
    check_role_can_run(db, w_id, authed).await?;
    // `deployed` is read with `policy`, which the operation applies: a Viewer-mode policy with no
    // deployment beside it has nothing approved to apply.
    let Some(deployed) = deployed else {
        return Err(run_approval_required(app_path));
    };
    if !viewer_runs_approved(db, w_id, app_path, authed, policy, Some(deployed)).await? {
        return Err(run_approval_required(app_path));
    }
    Ok(())
}

/// Runnable id -> argument -> context property, read from an app value: a raw app's
/// `runnables.<id>.fields` of type `ctx`, and a low-code app's runnable inputs (a component's,
/// an action's, a background runnable's `bg_<index>`) whose expression is exactly `ctx.<prop>`,
/// which its editor shows as provided by the backend.
fn app_ctx_inputs(value: &serde_json::Value) -> HashMap<String, HashMap<String, String>> {
    fn low_code_fields(fields: &serde_json::Value) -> HashMap<String, String> {
        fields
            .as_object()
            .into_iter()
            .flatten()
            .filter(|(_, f)| {
                matches!(
                    f.get("type").and_then(|t| t.as_str()),
                    Some("eval" | "evalv2")
                )
            })
            .filter_map(|(arg, f)| {
                let prop = f.get("expr")?.as_str()?.strip_prefix("ctx.")?;
                matches!(
                    prop,
                    "workspace" | "groups" | "username" | "email" | "author"
                )
                .then(|| (arg.clone(), prop.to_string()))
            })
            .collect()
    }
    fn walk(v: &serde_json::Value, out: &mut HashMap<String, HashMap<String, String>>) {
        match v {
            serde_json::Value::Object(m) => {
                if let (Some(id), Some(fields)) = (
                    m.get("id").and_then(|i| i.as_str()),
                    m.get("componentInput").and_then(|c| c.get("fields")),
                ) {
                    let ctx = low_code_fields(fields);
                    if !ctx.is_empty() {
                        out.entry(id.to_string()).or_default().extend(ctx);
                    }
                }
                m.values().for_each(|v| walk(v, out));
            }
            serde_json::Value::Array(a) => a.iter().for_each(|v| walk(v, out)),
            _ => {}
        }
    }
    let mut out = HashMap::new();
    if let Some(serde_json::Value::Object(runnables)) = value.get("runnables") {
        for (id, runnable) in runnables {
            let ctx: HashMap<String, String> = runnable
                .get("fields")
                .and_then(|f| f.as_object())
                .into_iter()
                .flatten()
                .filter(|(_, f)| f.get("type").and_then(|t| t.as_str()) == Some("ctx"))
                .filter_map(|(arg, f)| Some((arg.clone(), f.get("ctx")?.as_str()?.to_string())))
                .collect();
            if !ctx.is_empty() {
                out.insert(id.clone(), ctx);
            }
        }
        return out;
    }
    for key in ["grid", "subgrids"] {
        if let Some(v) = value.get(key) {
            walk(v, &mut out);
        }
    }
    if let Some(serde_json::Value::Array(scripts)) = value.get("hiddenInlineScripts") {
        for (i, script) in scripts.iter().enumerate() {
            let ctx = script
                .get("fields")
                .map(low_code_fields)
                .unwrap_or_default();
            if !ctx.is_empty() {
                out.insert(format!("bg_{i}"), ctx);
            }
        }
    }
    out
}

/// Backstop time-to-live for an [`APP_POLICY_CACHE`] entry — the maximum a policy
/// change can go unreflected if its invalidation event is never consumed.
const APP_POLICY_CACHE_TTL: std::time::Duration = std::time::Duration::from_secs(300);

/// Drop the cached policy for one app so the next execute re-reads it live. Invoked
/// by the `notify_app_policy_change` poller arm on every policy change or deletion.
pub fn invalidate_app_policy_cache(workspace_id: &str, path: &str) {
    APP_POLICY_CACHE.remove(&(workspace_id.to_string(), path.to_string()));
}

async fn execute_component(
    OptAuthed(opt_authed): OptAuthed,
    tokened: OptTokened,
    Extension(db): Extension<DB>,
    Extension(user_db): Extension<UserDB>,
    Path((w_id, path)): Path<(String, StripPath)>,
    Json(mut payload): Json<ExecuteApp>,
) -> Result<String> {
    let path = path.to_path();
    // Authorize before touching the payload: the route layer is resource-blind, so a
    // path-scoped caller (app embed token, or a picker-minted `apps:run|write:<path>`)
    // is confined to its own app only here. No-op for unscoped callers; anonymous ones
    // are policy-gated below, and a guest's confinement waits for the app's mode
    // (`guest_caller_for_mode`).
    if let Some(authed) = opt_authed
        .as_ref()
        .filter(|a| !windmill_api_auth::scopes::has_guest_sentinel(a.scopes.as_deref()))
    {
        check_scopes(authed, || format!("apps:run:{}", path))?;
    }
    // Only honor temp_script_refs for the inline-script preview path:
    // preview/editor mode (force_viewer_static_fields set, == `is_preview`),
    // raw_code present, and no deployed app_script id — i.e. `wmill app dev`.
    let temp_script_refs = payload.temp_script_refs.take();
    let inject_temp_refs = temp_script_refs.is_some()
        && payload.force_viewer_static_fields.is_some()
        && payload.raw_code.is_some()
        && payload.id.is_none();
    match (payload.path.is_some(), payload.raw_code.is_some()) {
        (false, false) => {
            return Err(Error::BadRequest(
                "path or raw_code is required".to_string(),
            ))
        }
        (true, true) => {
            return Err(Error::BadRequest(
                "path and raw_code cannot be set at the same time".to_string(),
            ))
        }
        _ => {}
    };

    // An agent path names an `ai_agent` resource, which is not a runnable.
    let agent_path = payload
        .path
        .as_deref()
        .and_then(|p| p.strip_prefix("agent/"))
        .map(str::to_string);
    let runnable = match payload.path.as_deref() {
        Some(p) if agent_path.is_none() => Some(RunnableRef::from_prefixed(p)?),
        _ => None,
    };
    let preview_path = runnable
        .as_ref()
        .map(|r| r.path())
        .or(agent_path.as_deref());

    let arc_policy: Arc<DeployedPolicy>;
    let policy_triggerables_default = Default::default();
    // Preview mode means the request was issued from the editor; the editing
    // user is already trusted by the policy check, so client-supplied `tag`
    // on the inline script is honored. In any other case we must read the
    // tag from the deployed policy and ignore the request body.
    let is_preview = payload.force_viewer_static_fields.is_some();
    let is_inline = payload.raw_code.is_some();
    // Whether the caller, rather than the deployed app, chose `payload.path`: always in preview,
    // and in run mode when a Viewer app falls back to a runnable its policy does not declare.
    let mut caller_named_path = is_preview;
    // Run mode only: the language and cache TTL of the deployed inline script the run resolves
    // to, which the job takes in place of the request's.
    let mut deployed_inline: Option<(ScriptLang, Option<i32>)> = None;
    // Preview with `use_drafts`: the caller's draft a script runnable runs in place of the script.
    let mut draft_code: Option<RawCode> = None;

    // Preview mode runs request-supplied code as a `Viewer`-mode job (the
    // app-editor equivalent of `/jobs/run/preview`), so it enforces the same
    // guards. Operators must never run preview jobs. `jobs:run` is required
    // because this route is reachable with an `apps:run`-scoped token (the
    // route maps to the `apps` scope domain), which must not be able to escalate
    // to arbitrary code execution. The client-supplied inline `raw_code.tag`
    // must stay within the caller's allowed worker tags. A preview can also
    // *reference* an existing runnable the caller may not be allowed to read — a
    // deployed script/flow via `payload.path` or a persisted `app_script` via
    // `payload.id`, both resolved with the root DB handle — so those (and only
    // those) are confined to paths the caller can read. Inline `raw_code` is not
    // path-gated: a non-operator member can already run arbitrary inline code
    // via `/jobs/run/preview`.
    if is_preview {
        let authed = opt_authed.as_ref().ok_or_else(|| {
            Error::NotAuthorized("App component preview requires authentication".to_string())
        })?;
        // A builder testing the app it is composing only ever previews a deployed runnable
        // (`path`), confined below to what it may read. Inline `raw_code`, which an `id` also
        // requires, is authoring code, so it stays closed to every operator. A hub path,
        // which `require_path_read_access_for_preview` admits for everyone, is held further on
        // to `check_can_name_runnable`, as it is when a builder saves it as a step.
        let caps = caller_capabilities(&db, &w_id, authed).await?;
        if !caps.code && (caps.apps == AuthorLevel::None || payload.raw_code.is_some()) {
            return Err(Error::PermissionDenied(
                "Your role cannot run preview jobs in this workspace".to_string(),
            ));
        }
        // A preview runs as the caller, not on the app's policy.
        if !caps.run {
            return Err(Error::PermissionDenied(
                "Your role cannot run scripts, flows or AI agents in this workspace".to_string(),
            ));
        }
        check_scopes(authed, || format!("jobs:run"))?;
        require_path_read_access_for_preview(authed, &preview_path.map(str::to_string))?;
        if let Some(id) = payload.id {
            let owner_path = sqlx::query_scalar!(
                "SELECT a.path FROM app_script s JOIN app a ON a.id = s.app
                 WHERE s.id = $1 AND a.workspace_id = $2",
                id,
                &w_id,
            )
            .fetch_optional(&db)
            .await?
            .ok_or_else(|| {
                Error::NotAuthorized(format!(
                    "App script {id} does not belong to an app in this workspace"
                ))
            })?;
            require_path_read_access_for_preview(authed, &Some(owner_path))?;
        }
        if payload.use_drafts && caps.code {
            if let Some(r) = runnable
                .as_ref()
                .filter(|r| !r.is_flow() && r.hub_id().is_none() && !r.path().starts_with("hub/"))
            {
                draft_code = crate::draft_overlay::DraftOverlay::new(authed, &db, &user_db, &w_id)
                    .script_code(r.path())
                    .await?;
            }
        }
    }

    // Two cases here:
    // 1. The component is executed from the editor (i.e. in "preview" mode), then:
    //    - The policy is set to default (in `Viewer` execution mode).
    //    - The policy triggerables are built by the frontend and retrieved from the request
    //      payload.
    //    - In case of inline script, the `RawCode` from the request is pushed as is to the
    //      job queue.
    // 2. Otherwise (i.e. "run" mode):
    //    - The policy and triggerables are fetched from the database.
    //    - In case of inline script, if an entry exists in the `app_script` table, push
    //      an `AppScript` job payload, as in (.1) otherwise.
    let (policy, policy_triggerables, ctx_inputs) = match payload {
        // 1. "preview" mode.
        ExecuteApp {
            force_viewer_static_fields: Some(static_inputs),
            force_viewer_one_of_fields,
            force_viewer_allow_user_resources,
            force_viewer_sensitive_inputs,
            force_viewer_delete_after_secs,
            viewer_data_access,
            hash,
            ..
        } => (
            &Policy { stated_execution_mode: Some(ExecutionMode::Viewer), ..Default::default() },
            &PolicyTriggerableInputs {
                static_inputs,
                one_of_inputs: force_viewer_one_of_fields.unwrap_or_default(),
                allow_user_resources: force_viewer_allow_user_resources.unwrap_or_default(),
                delete_after_secs: force_viewer_delete_after_secs,
                sensitive_inputs: force_viewer_sensitive_inputs.unwrap_or_default(),
                tag: None,
                // Never for a job token: see `run_preview_script`.
                viewer_data_access: opt_authed.as_ref().is_some_and(|a| a.job_id.is_none())
                    && viewer_data_access.unwrap_or(false),
                hash,
            },
            None,
        ),
        // 2. "run" mode.
        _ => {
            // Serve the policy from the `(workspace, path)`-keyed cache, refetching
            // unless all three freshness signals agree (GHSA-r5v4-cxh9-7qhq): the
            // caller's `version` matches, the key wasn't evicted by
            // `notify_app_policy_change`, and the entry is within its TTL.
            let cache_key = (w_id.to_string(), path.to_string());
            let fresh = APP_POLICY_CACHE
                .get(&cache_key)
                .filter(|(v, _, cached_at)| {
                    *v == payload.version && cached_at.elapsed() < APP_POLICY_CACHE_TTL
                })
                .map(|(_, p, _)| p);
            let from_cache = fresh.is_some();
            let mut deployed_policy = match fresh {
                Some(p) => p,
                None => Arc::new(load_deployed_policy(&db, &w_id, path).await?),
            };
            // In Viewer mode the runs are the viewer's own, started by the app's code as it opens
            // and as it is used: they need the viewer's approval of the version (and settings)
            // they run. Read again once before refusing, in case the cache holds an older one.
            if let Some(authed) = opt_authed.as_ref() {
                let p = &deployed_policy;
                if from_cache
                    && !viewer_runs_approved(
                        &db,
                        &w_id,
                        path,
                        authed,
                        &p.policy,
                        p.deployed.as_ref(),
                    )
                    .await?
                {
                    deployed_policy = Arc::new(load_deployed_policy(&db, &w_id, path).await?);
                }
                let p = &deployed_policy;
                if !viewer_runs_approved(&db, &w_id, path, authed, &p.policy, p.deployed.as_ref())
                    .await?
                {
                    return Err(run_approval_required(path));
                }
                if deployed_policy.policy.execution_mode() == ExecutionMode::Viewer {
                    check_role_can_run(&db, &w_id, authed).await?;
                }
            }
            if !from_cache {
                APP_POLICY_CACHE.insert(
                    cache_key,
                    (
                        payload.version,
                        deployed_policy.clone(),
                        std::time::Instant::now(),
                    ),
                );
            }
            arc_policy = deployed_policy;
            let policy = &arc_policy.policy;
            let pinned_version = arc_policy.deployed.as_ref().map(|d| d.id);

            // Caller-supplied inline code (`raw_code`), with or without an
            // `app_script` id. Its resolved `rawscript/<sha>` key must be present
            // in the policy triggerables below — it must never resolve via the
            // Viewer default fallback. Without `id` the caller supplies the code
            // verbatim, which lets a caller run code the publisher never pinned
            // for this app; with `id` the row must also belong to this app.
            let is_inline_raw_code = payload.raw_code.is_some();

            // The policy key covers only an inline script's own code, not the lock and modules
            // its `app_script` row runs with, so it cannot tell the deployed row from an older
            // one (or from id-less code, which runs with neither). A row runs only if the deployed
            // version names it, in its lite value or, until that exists, its full value. Once the
            // lite value exists, a deployed row's code runs only through that row, and id-less code
            // only as the database studio's runtime-built queries, which have no row. Those are
            // limited to the languages it emits: the pin covers content, not language, and the
            // policy also pins frontend scripts, which must never run as e.g. bash.
            // Checked on every run: a deploy moves it.
            if let Some(raw_code) = payload.raw_code.as_ref() {
                let id_less_sql = payload.id.is_none()
                    && matches!(
                        raw_code.language,
                        ScriptLang::Postgresql
                            | ScriptLang::Mysql
                            | ScriptLang::Mssql
                            | ScriptLang::Snowflake
                            | ScriptLang::Bigquery
                            | ScriptLang::DuckDb
                    );
                let id_less_sha256 = id_less_sql
                    .then(|| format!("{:x}", Sha256::digest(raw_code.content.as_bytes())));
                let explorer_ids =
                    id_less_sql.then(|| db_explorer_component_ids(&payload.component));
                // `deployed_script` is the deployed `inlineScript` the run resolves to: the one
                // with this `id`, or, before the lite value exists, the one with this content.
                // Components with the same code share an `app_script` row whatever their language
                // and cache TTL, so it is looked up under the requesting component first (a grid
                // item, table/grid action or menu item, `bg_<i>` hidden script, raw app runnable),
                // and anywhere in the value only when that component holds no such script.
                // `explorer_type` is the database type of the database studio component whose
                // runtime-built queries an id-less SQL run belongs to.
                let deployed = sqlx::query!(
                    "SELECT l.id IS NOT NULL as \"has_lite!\",
                        CASE WHEN $3::bigint IS NULL THEN NOT EXISTS (
                            SELECT 1 FROM app_script s
                            WHERE s.app = a.id AND s.code_sha256 = $4::text
                                AND jsonb_path_exists(l.value, '$.**.inlineScript.id ? (@ == $id)',
                                    jsonb_build_object('id', s.id)))
                        ELSE coalesce(jsonb_path_exists(coalesce(l.value, v.value::jsonb),
                            '$.**.inlineScript.id ? (@ == $id)',
                            jsonb_build_object('id', $3::bigint)), false)
                        END as \"may_run!\",
                        CASE WHEN $3::bigint IS NOT NULL OR l.id IS NULL THEN coalesce(
                            jsonb_path_query_first(d.val,
                                '$.** ? (@.id == $c).data.componentInput.runnable.inlineScript
                                    ? ($id != null && @.id == $id || $id == null && @.content == $content
                                        && @.language != \"frontend\")', d.vars),
                            jsonb_path_query_first(d.val,
                                '$.** ? (@.id == $c).componentInput.runnable.inlineScript
                                    ? ($id != null && @.id == $id || $id == null && @.content == $content
                                        && @.language != \"frontend\")', d.vars),
                            jsonb_path_query_first(
                                coalesce(d.val #> array['runnables', $8::text, 'inlineScript'],
                                    d.val -> 'hiddenInlineScripts'
                                        -> CASE WHEN $8::text ~ '^bg_[0-9]{1,6}$'
                                            THEN substr($8::text, 4)::int END
                                        -> 'inlineScript'),
                                '$ ? ($id != null && @.id == $id || $id == null && @.content == $content
                                    && @.language != \"frontend\")', d.vars),
                            jsonb_path_query_first(d.val,
                                '$.**.inlineScript ? ($id != null && @.id == $id || $id == null
                                    && @.content == $content && @.language != \"frontend\")',
                                d.vars))
                        END as \"deployed_script: sqlx::types::Json<serde_json::Value>\",
                        CASE WHEN $6::text IS NOT NULL THEN jsonb_path_query_first(
                                coalesce(l.value, v.value::jsonb),
                                '$.** ? (@.id == $id || @.id == $base_id)
                                    ? (@.data.type == \"dbexplorercomponent\")
                                    .data.configuration.type.selected',
                                jsonb_build_object('id', $6::text, 'base_id', $7::text)) #>> '{}'
                        END as explorer_type
                    FROM app a
                    LEFT JOIN app_version_lite l
                        ON l.id = COALESCE($9::bigint, a.versions[array_upper(a.versions, 1)])
                    LEFT JOIN app_version v
                        ON v.id = COALESCE($9::bigint, a.versions[array_upper(a.versions, 1)])
                    CROSS JOIN LATERAL (SELECT coalesce(l.value, v.value::jsonb) as val,
                        jsonb_build_object('id', $3::bigint, 'content', $5::text, 'c', $8::text)
                            as vars) d
                    WHERE a.path = $1 AND a.workspace_id = $2",
                    path,
                    &w_id,
                    payload.id,
                    id_less_sha256,
                    raw_code.content,
                    explorer_ids.as_ref().map(|(id, _)| id.as_str()),
                    explorer_ids.as_ref().map(|(_, base)| base.as_str()),
                    payload.component,
                    pinned_version,
                )
                .fetch_optional(&db)
                .await?;
                let may_run = payload.id.is_some() || id_less_sql;
                let refused = deployed.as_ref().is_some_and(|d| {
                    if d.has_lite {
                        !(may_run && d.may_run)
                    } else {
                        payload.id.is_some() && !d.may_run
                    }
                });
                deployed_inline = deployed.and_then(|d| {
                    d.deployed_script
                        .and_then(|s| deployed_inline_settings(&s.0))
                        .or_else(|| {
                            d.explorer_type
                                .as_deref()
                                .and_then(db_explorer_language)
                                .map(|l| (l, None))
                        })
                });
                if refused {
                    return Err(Error::Generic(
                        StatusCode::CONFLICT,
                        format!(
                            "This runnable is not part of the deployed version of app {path} \
                             (the app was redeployed since this page loaded). Reload the app."
                        ),
                    ));
                }
            }

            // Compute the path for the triggerables map:
            // - flow: `flow/<payload.path>`
            // - script: `script/<payload.path>`
            // - inline script: `rawscript/<sha256(raw_code.content)>`
            let app_script_key: Arc<String>;
            let path = match &payload {
                // flow or script: just use the `payload.path`.
                ExecuteApp { path: Some(path), .. } => path,
                // inline script: without entry in the `app_script` table.
                ExecuteApp { raw_code: Some(raw_code), id: None, .. } => &digest(&raw_code.content),
                // inline script: with an entry in the `app_script` table.
                // Scoped to this app: the policy key covers only the entrypoint's code, while the
                // row also carries the modules (and lock) the job runs, so another app's row with
                // the same entrypoint would run its own modules under this app's identity.
                ExecuteApp { raw_code: Some(_), id: Some(id), .. } => {
                    lazy_static! {
                        static ref APP_SCRIPT_KEY_CACHE: cache::Cache<(String, String, i64), Arc<String>> =
                            cache::Cache::new(10000);
                    }
                    let cache_key = (w_id.to_string(), path.to_string(), *id);
                    app_script_key = match APP_SCRIPT_KEY_CACHE.get(&cache_key) {
                        Some(key) => key,
                        None => {
                            let key = sqlx::query_scalar!(
                                "SELECT format('rawscript/%s', s.code_sha256) as \"path!: String\"
                                FROM app_script s JOIN app a ON a.id = s.app
                                WHERE s.id = $1 AND a.path = $2 AND a.workspace_id = $3",
                                id,
                                path,
                                &w_id,
                            )
                            .fetch_optional(&db)
                            .await?
                            .map(Arc::new)
                            .ok_or_else(|| {
                                Error::NotAuthorized(format!(
                                    "App script {id} does not belong to app {path}"
                                ))
                            })?;
                            // A row never changes app, so a hit stays valid.
                            APP_SCRIPT_KEY_CACHE.insert(cache_key, key.clone());
                            key
                        }
                    };
                    &**app_script_key
                }
                _ => unreachable!(),
            };

            // Retrieve the triggerables from the policy on `path` or `<component>:<path>`.
            let triggerables_v2 = policy
                .triggerables_v2
                .as_ref()
                .ok_or_else(|| Error::BadRequest(format!("Policy is missing triggerables")))?;

            let policy_triggerables = triggerables_v2
                .get(path) // start with `path` in case we can avoid the next` format!`.
                .or_else(|| triggerables_v2.get(&format!("{}:{}", payload.component, &path)))
                .or_else(|| match policy.execution_mode() {
                    // A Viewer app may invoke any deployed `script`/`flow` it
                    // references (resolved as the caller), but caller-supplied
                    // inline `raw_code` must match a publisher-pinned
                    // `rawscript/<sha>` entry — otherwise an unauthorized caller
                    // (e.g. an operator, barred from `/jobs/run/preview`) could
                    // run code the publisher never pinned for this app.
                    //
                    // The run reads the parsed path, so a spelling that parses to a key
                    // stored in parsed form must get that pin rather than run without one.
                    ExecutionMode::Viewer if !is_inline_raw_code => runnable
                        .as_ref()
                        .map(|r| r.prefixed())
                        .and_then(|p| {
                            triggerables_v2.get(&p).or_else(|| {
                                triggerables_v2.get(&format!("{}:{p}", payload.component))
                            })
                        })
                        .or_else(|| {
                            caller_named_path = true;
                            Some(&policy_triggerables_default)
                        }),
                    _ => None,
                })
                .ok_or_else(|| Error::BadRequest(format!("Path {path} forbidden by policy")))?;

            (
                policy,
                policy_triggerables,
                arc_policy.ctx_inputs.get(&payload.component),
            )
        }
    };

    // Rate limit for executions by callers the workspace does not know: anonymous
    // viewers, and guests — on an instance whose provider accepts any consumer
    // account, "anyone the IdP authenticates" is close to the anonymous population,
    // and each run costs a job as the publisher.
    let is_guest_caller = opt_authed
        .as_ref()
        .is_some_and(|a| windmill_api_auth::scopes::has_guest_sentinel(a.scopes.as_deref()));
    if (matches!(policy.execution_mode(), ExecutionMode::Anonymous) && opt_authed.is_none())
        || is_guest_caller
    {
        if let Some(limit) = crate::workspaces::get_public_app_rate_limit(&db, &w_id).await? {
            if limit > 0 {
                crate::public_app_rate_limit::check_and_increment(&w_id, limit)?;
            }
        }
    }

    let opt_authed = guest_caller_for_mode(opt_authed, policy.execution_mode(), path)?;

    // Execution is publisher and an user is authenticated: check if the user is authorized to
    // execute the app.
    if let (ExecutionMode::Publisher, Some(authed)) = (policy.execution_mode(), opt_authed.as_ref())
    {
        lazy_static! {
            /// When each (caller, app) was last granted the permit to execute.
            static ref PERMIT_CACHE: cache::Cache<[u8; 32], std::time::Instant> =
                cache::Cache::new(1000);
        }
        // The outcome follows the app's `extra_perms` and the caller's groups and
        // folders, all mutable and absent from the key. Only grants are cached, and
        // briefly: a refusal is rechecked every time so a new grant applies at once,
        // and a revocation takes effect within the TTL.
        const PERMIT_TTL: std::time::Duration = std::time::Duration::from_secs(60);

        let permit_key: [u8; 32] = [authed.email.as_bytes(), path.as_bytes(), w_id.as_bytes()]
            .iter()
            .fold(Sha256::new(), |hasher, bytes| {
                hasher
                    .chain_update((bytes.len() as u32).to_be_bytes())
                    .chain_update(bytes)
            })
            .finalize()
            .into();

        let granted = match PERMIT_CACHE.get(&permit_key) {
            Some(at) if at.elapsed() < PERMIT_TTL => true,
            _ => {
                let mut tx = user_db.clone().begin(authed).await?;
                // Permissions are checked by the database; just fetch a row from app using `user_db`:
                let row = sqlx::query_scalar!(
                    "SELECT 1 FROM app WHERE path = $1 AND workspace_id = $2 LIMIT 1",
                    path,
                    &w_id,
                )
                .fetch_optional(&mut *tx)
                .await?;
                tx.commit().await?;
                let granted = row.is_some_and(|x| x.is_some());
                if granted {
                    PERMIT_CACHE.insert(permit_key, std::time::Instant::now());
                }
                granted
            }
        };

        if !granted {
            return Err(Error::NotAuthorized(format!(
                "Missing read permissions on the `{}` app to execute `{}` runnable",
                path, payload.component
            )));
        }
    }

    let (mut username, mut permissioned_as, mut email) =
        get_on_behalf_details_from_policy_and_authed(&policy, &opt_authed, &w_id, &db).await?;
    // A job running as someone it was not started by starts this one under its own starter, as
    // the run routes do, so what this job deploys is not taken for that user's own either.
    if let Some(authed) = opt_authed.as_ref() {
        if let Some(started_by) = job_started_by_other(&db, authed, &w_id).await? {
            username = started_by;
        }
    }
    let preview_obo = match opt_authed.as_ref().filter(|_| is_preview) {
        Some(authed) => {
            crate::jobs::preview_on_behalf_of(authed, payload.on_behalf_of.as_deref(), &w_id, &db)
                .await?
        }
        None => None,
    };
    if let Some(obo) = preview_obo.as_ref() {
        permissioned_as = obo.permissioned_as.clone();
        email = obo.email.clone();
    }

    let resolved_delete_secs =
        resolve_delete_after_secs(None, policy_triggerables.delete_after_secs);

    // The caller here is a viewer of the app, down to an anonymous visitor of a public one,
    // and the job runs as the app's identity on code the policy pins. So the viewer fills in
    // the runnable's inputs and nothing else: not the function called instead of `main`
    // (which would reach helpers the app never exposes, as the publisher), not the module
    // files written into the job directory, and not `_TEMP_SCRIPT_REFS`, which would
    // redirect relative-import resolution, unpinned, as the app identity. The legitimate
    // `_TEMP_SCRIPT_REFS` is server-injected into `extra` further below, which this leaves
    // alone — as it does the policy's own `static_inputs`, which the publisher writes.
    sanitize_untrusted_args(&mut payload.args);

    // The conversation a turn belongs to, which names the runnable's memory rather than an input
    // of its run. Without it an agent's run is a single one, as on the direct agent endpoint.
    let memory_id = payload
        .run_query_params
        .as_ref()
        .and_then(|q| q.memory_id.clone())
        .filter(|m| !m.trim().is_empty());

    // An agent runnable takes the message and its files.
    if agent_path.is_some() {
        payload.args.retain(|k, _| {
            matches!(
                k.as_str(),
                "user_message" | "user_attachments" | "previous_messages"
            )
        });
    }

    let (mut args, job_id) = build_args(
        policy,
        policy_triggerables,
        ctx_inputs,
        payload.args,
        opt_authed.as_ref(),
        &user_db,
        &db,
        &w_id,
    )
    .await?;

    if inject_temp_refs {
        if let Some(refs) = temp_script_refs {
            args.extra
                .get_or_insert_with(HashMap::new)
                .insert("_TEMP_SCRIPT_REFS".to_string(), to_raw_value(&refs));
        }
    }

    let flow_path = runnable.as_ref().filter(|r| r.is_flow()).map(|r| r.path());
    // A chat-mode flow keeps its conversations as an agent does, and is scoped like one below.
    let chat_flow_path = match (flow_path, &memory_id) {
        (Some(p), Some(_)) if !p.starts_with("hub/") => {
            windmill_common::get_latest_flow_version_info_for_path(None, &db, &w_id, p, true)
                .await?
                .chat_input_enabled
                .unwrap_or(false)
                .then(|| p.to_string())
        }
        _ => None,
    };

    // Tag for inline-script jobs is read from the deployed policy in run mode;
    // only preview mode (editor) honors the client-supplied tag. This applies to
    // both the `id`-bearing app_script path and the legacy `rawscript/<sha>`
    // path that has no app_script entry yet.
    let resolved_inline_tag = |client_tag: Option<String>| -> Option<String> {
        if is_preview {
            client_tag
        } else {
            policy_triggerables.tag.clone()
        }
        .filter(|t| !t.is_empty())
    };
    // Likewise the language and cache TTL: the policy pins an inline script's content only,
    // so run mode takes them from the deployed version (`deployed_inline`).
    let resolved_inline_settings =
        |language: ScriptLang, cache_ttl: Option<i32>| -> Result<(ScriptLang, Option<i32>)> {
            if is_preview {
                Ok((language, cache_ttl))
            } else {
                deployed_inline.ok_or_else(|| {
                    Error::BadRequest(format!(
                        "The language of this runnable could not be resolved from the deployed \
                         version of app {path}. Reload the app."
                    ))
                })
            }
        };
    if agent_path.is_some() {
        #[cfg(feature = "enterprise")]
        crate::jobs::check_license_key_valid().await?;
        let has_attachments = !crate::agent_runs::run_attachments(&args.args)?.is_empty();
        match opt_authed.as_ref() {
            // The agent reads the files with the app's token: a viewer attaches only what they
            // could download themselves.
            Some(_viewer) if has_attachments => {
                #[cfg(all(feature = "parquet", feature = "private"))]
                crate::agent_runs::check_attachments_readable(&db, _viewer, &w_id, &args.args)
                    .await?;
            }
            None if has_attachments => {
                return Err(Error::BadRequest(
                    "an anonymous viewer cannot send files to an agent".to_string(),
                ));
            }
            _ => {}
        }
    }
    // Filed under the viewer, who must therefore be kept past the push below.
    let conversation_viewer = memory_id.as_ref().and(opt_authed.clone());
    let mut agent_run_path = None;

    let component = payload.component.clone();
    // A runnable the deployed app does not declare has no pin; a preview's is the caller's.
    let pinned_hash = policy_triggerables
        .hash
        .filter(|_| is_preview || !caller_named_path);
    let (job_payload, tag, _runnable_on_behalf_of) =
        match (runnable.as_ref(), payload.raw_code, payload.id) {
            (None, None, None) if agent_path.is_some() => {
                let agent = agent_path.as_deref().unwrap_or_default();
                // An agent the app does not declare is a direct run, scoped as
                // `/jobs/run/agent` scopes it.
                if caller_named_path {
                    match opt_authed.as_ref() {
                        Some(viewer)
                            if windmill_api_auth::scopes::has_app_embed_sentinel(
                                viewer.scopes.as_deref(),
                            ) =>
                        {
                            return Err(Error::NotAuthorized(format!(
                                "{agent} is not declared by this app"
                            )));
                        }
                        Some(viewer) => {
                            check_scopes(viewer, || format!("jobs:run:agents:{agent}"))?
                        }
                        None => {
                            return Err(Error::NotAuthorized(
                                "Required to be authed in viewer mode".to_string(),
                            ))
                        }
                    }
                }
                // Read as the identity the app runs as: reading the agent is what allows running
                // it. The app's identity is also the run's, never the agent's own on-behalf-of.
                let run_as = windmill_api_auth::fetch_api_authed_from_permissioned_as(
                    permissioned_as.clone(),
                    email.clone(),
                    &w_id,
                    &db,
                    None,
                )
                .await?;
                let turn = crate::agent_runs::agent_turn(
                    &run_as,
                    &user_db,
                    &w_id,
                    agent,
                    memory_id.is_some(),
                )
                .await?;
                // An agent the app names runs as the viewer as it was when they approved it:
                // checked on the configuration this turn was built from.
                if let (false, false, ExecutionMode::Viewer, Some(authed)) = (
                    is_preview,
                    caller_named_path,
                    policy.execution_mode(),
                    opt_authed.as_ref(),
                ) {
                    let key = format!("agent/{}", agent.strip_prefix('/').unwrap_or(agent));
                    if !named_runnable_run_approved(
                        &db,
                        &w_id,
                        path,
                        authed,
                        &key,
                        turn.value_digest,
                    )
                    .await?
                    {
                        return Err(run_approval_required(path));
                    }
                }
                agent_run_path = Some(turn.run_path.clone());
                (
                    JobPayload::RawFlow {
                        value: turn.flow_value,
                        path: Some(turn.run_path),
                        restarted_from: None,
                    },
                    None,
                    None,
                )
            }
            // A script runnable whose draft runs in its place, in preview with `use_drafts`.
            (Some(_), None, None) if draft_code.is_some() => {
                let code = draft_code.take().expect("checked by the guard");
                let tag = resolved_inline_tag(code.tag.clone());
                (JobPayload::Code(code), tag, None)
            }
            // flow or script:
            (Some(runnable), None, None) => {
                let viewer = match opt_authed.as_ref() {
                    Some(viewer) if caller_named_path => {
                        // `apps:run:<app>` covers what the app declares. A runnable the caller
                        // names is a direct run, scoped as `/jobs/run/p` scopes it; an embed
                        // token stands for the app's own code and runs only what it declares.
                        if windmill_api_auth::scopes::has_app_embed_sentinel(
                            viewer.scopes.as_deref(),
                        ) {
                            return Err(Error::NotAuthorized(format!(
                                "{} is not declared by this app",
                                runnable.path()
                            )));
                        }
                        let kind = if runnable.is_flow() {
                            "flows"
                        } else {
                            "scripts"
                        };
                        check_scopes(viewer, || format!("jobs:run:{kind}:{}", runnable.path()))?;
                        Some(viewer.to_authed_ref())
                    }
                    None if caller_named_path => {
                        return Err(Error::NotAuthorized(
                            "Required to be authed in viewer mode".to_string(),
                        ))
                    }
                    _ => None,
                };
                // A path the caller named is read through their RLS, as `/jobs/run/p` reads it:
                // the app's policy vouches only for the runnables it declares.
                let (origin, db_authed) = match viewer.as_ref() {
                    Some(viewer) => (
                        RunOrigin::NamedBy(viewer.clone()),
                        Some(UserDbWithAuthed { db: user_db.clone(), authed: viewer }),
                    ),
                    None => (RunOrigin::Deployed, None),
                };
                let resolved = match pinned_hash {
                    Some(hash) => {
                        if runnable.is_flow() || runnable.hub_id().is_some() {
                            return Err(Error::BadRequest(format!(
                                "{} cannot be pinned to a version: only a workspace script can",
                                runnable.path()
                            )));
                        }
                        let info = windmill_common::get_script_info_for_hash(
                            db_authed, &db, &w_id, hash.0,
                        )
                        .await?;
                        // Scopes, the job's path and a viewer's approval prompt all read the path,
                        // so the version must be one of it.
                        if info.path != runnable.path() {
                            return Err(Error::BadRequest(format!(
                                "Version {hash} is not a version of {}",
                                runnable.path()
                            )));
                        }
                        let (payload, tag, _, _, _, on_behalf_of) =
                            windmill_common::jobs::script_info_to_payload(
                                info,
                                runnable.path(),
                                &db,
                                &w_id,
                                Some(true),
                            )
                            .await?;
                        (payload, tag, on_behalf_of)
                    }
                    None => {
                        runnable_ref_to_payload_with_rls(&runnable, origin, db_authed, &db, &w_id)
                            .await?
                    }
                };
                // A runnable the app names runs as the viewer at the version they approved: the
                // app's approval covers it at that version, not whatever is deployed there since.
                if let (false, false, ExecutionMode::Viewer, Some(authed)) = (
                    is_preview,
                    caller_named_path,
                    policy.execution_mode(),
                    opt_authed.as_ref(),
                ) {
                    let pinned = match &resolved.0 {
                        JobPayload::ScriptHash { hash, path: p, .. } => Some((
                            match pinned_hash {
                                Some(pin) => pinned_script_key(p, pin),
                                None => pin_key(false, p),
                            },
                            hash.0,
                        )),
                        JobPayload::Flow { path: p, version, .. } => {
                            Some((pin_key(true, p), *version))
                        }
                        _ => None,
                    };
                    if let Some((key, version)) = pinned {
                        if !named_runnable_run_approved(&db, &w_id, path, authed, &key, version)
                            .await?
                        {
                            return Err(run_approval_required(path));
                        }
                    }
                }
                resolved
            }
            // inline script: "preview" mode, or run mode without an entry in the
            // `app_script` table (legacy `rawscript/<sha>`-keyed triggerables).
            (None, Some(raw_code), None) => {
                let tag = resolved_inline_tag(raw_code.tag.clone());
                let raw_code = if is_preview {
                    // Preview (editor / `wmill app dev`): the caller runs their own
                    // code, like `/jobs/run/preview` — honored verbatim.
                    raw_code
                } else {
                    // Run mode. Legacy back-compat only: current deploys assign an
                    // `app_script` id (reduce_app) and take the `Some(id)` arm;
                    // drop this branch once id-less deployed apps are gone.
                    //
                    // Only `content` is pinned (`rawscript/<sha>`), so keep just
                    // that, take `language`/`cache_ttl` from the deployed version,
                    // derive `path` server-side (`inline_run_path`), and default the
                    // rest: a caller `hash`/`lock`/`modules`/`path`/`dedicated_worker`
                    // would otherwise run or install unpinned code as the app identity.
                    // Reconstructing (vs nulling) keeps a new field defaulting safe.
                    let (language, cache_ttl) =
                        resolved_inline_settings(raw_code.language, raw_code.cache_ttl)?;
                    RawCode {
                        content: raw_code.content,
                        language,
                        path: Some(inline_run_path(path, &component)?),
                        cache_ttl,
                        ..Default::default()
                    }
                };
                (JobPayload::Code(raw_code), tag, None)
            }
            // inline script: run mode (deployed app) with an entry in `app_script`.
            // The path is derived like the legacy arm's: job identity (e.g. OIDC `sub`)
            // reads it, so a caller must not choose it.
            (None, Some(RawCode { language, cache_ttl, tag, .. }), Some(id)) => {
                let (language, cache_ttl) = resolved_inline_settings(language, cache_ttl)?;
                (
                    JobPayload::AppScript {
                        id: AppScriptId(id),
                        cache_ttl,
                        language,
                        path: Some(inline_run_path(path, &component)?),
                    },
                    resolved_inline_tag(tag),
                    None,
                )
            }
            _ => unreachable!(),
        };
    // Preview honors the client-supplied inline tag (`resolved_inline_tag`), so
    // — like `/jobs/run/preview` — confine it to worker tags the caller may use
    // (a `if_jobs:filter_tags`-restricted token must not escape its filter).
    // `is_preview` implies an authed caller (the guard above returns otherwise).
    let push_args = PushArgs { args: &args.args, extra: args.extra };
    if is_preview {
        if let Some(authed) = opt_authed.as_ref() {
            crate::jobs::check_tag_available_for_workspace(&db, &w_id, &tag, &push_args, authed)
                .await?;
        }
    }
    // In preview mode the identity is the caller (the policy is forced to
    // `ExecutionMode::Viewer`), or the gated `on_behalf_of` resolved above. The
    // enqueue stays root-isolated — switching the insert to user-RLS is not what
    // contains the bypass (the auth guards above are) and would add unnecessary
    // breakage risk to the legitimate editor flow.
    let tx = PushIsolationLevel::IsolatedRoot(db.clone());

    // An app component runs on-behalf of the APP identity (resolved above), never
    // the referenced runnable's own `on_behalf_of` — else a Viewer-mode app could
    // execute as that identity and a preview would run as it, not as the editor chose.
    // (Direct `/jobs/run` still honors a runnable's `on_behalf_of`.)
    let (email, permissioned_as) = (email.as_str(), permissioned_as);

    let end_user_email =
        get_end_user_email(&db, opt_authed.as_ref(), tokened.token.as_deref()).await;

    // Stamp app-origination (trigger_kind='app' + trigger=<app path>), the signal
    // the deployed-app S3 provenance gate trusts (unforgeable via `/jobs/run`).
    // Deployed runs only: a preview runs request-supplied code and is read back as the
    // caller (viewer-scoped), so it must never be app-provenanced (else it could forge one).
    let app_trigger =
        (!is_preview).then(|| TriggerMetadata::new(Some(path.to_string()), JobTriggerKind::App));

    let scope_ceiling = match opt_authed.as_ref() {
        Some(authed) => windmill_api_auth::caller_scope_ceiling(&db, authed).await?,
        None => None,
    };
    if !is_preview {
        // The tag was stored with the app or the runnable it names, so it is judged for the
        // workspace whoever opens the app, an anonymous visitor included.
        windmill_queue::check_tag_reserved_for_push(
            &db,
            &w_id,
            windmill_queue::routed_tag(&job_payload, tag.as_deref(), scope_ceiling.as_deref()),
            &push_args,
            windmill_common::auth::run_identity_lifts_tag_restrictions(email),
        )
        .await?;
    }
    let preview_obo_author = preview_obo.as_ref().and(opt_authed.clone());
    let (uuid, mut tx) = push(
        &db,
        tx,
        &w_id,
        job_payload,
        push_args,
        &username,
        email,
        permissioned_as,
        opt_authed
            .and_then(|a| a.token_prefix)
            .or_else(|| {
                tokened
                    .token
                    .and_then(|t| t.get(..TOKEN_PREFIX_LEN).map(str::to_owned))
            })
            .as_deref(),
        // The caller of an app run is whoever used the app, which `push` already derives from
        // `username` here — the app identity took `permissioned_as`.
        None,
        None,
        None,
        None,
        None,
        None,
        job_id,
        false,
        false,
        None,
        true,
        tag,
        None,
        None,
        None,
        None,
        false,
        end_user_email,
        app_trigger,
        None,
        scope_ceiling.as_deref(),
    )
    .await?;

    if let (Some(obo), Some(authed)) = (preview_obo.as_ref(), preview_obo_author.as_ref()) {
        crate::jobs::audit_preview_on_behalf_of(&mut tx, authed, &w_id, uuid, Some(path), obo)
            .await?;
    }

    if policy_triggerables.viewer_data_access && is_inline {
        sqlx::query!(
            "UPDATE job_perms SET viewer_data_access = true WHERE job_id = $1",
            uuid
        )
        .execute(&mut *tx)
        .await?;
    }

    let conversation_path = agent_run_path.as_deref().or(chat_flow_path.as_deref());
    if let (Some(run_path), Some(memory_id)) = (conversation_path, memory_id.as_deref()) {
        // A signed-in viewer's turn is filed under them: nobody else may continue their
        // conversation. An anonymous visitor's id is derived per app so that it can name no
        // signed-in user's conversation (a bare UUID is used as is). Either way the
        // conversation's row lock refuses a turn while one runs, and retention collects its
        // memory with its messages.
        let (owner, is_admin, memory_id) = match conversation_viewer.as_ref() {
            Some(viewer) => (
                viewer.username.clone(),
                viewer.is_admin,
                memory_id.to_string(),
            ),
            None => (
                windmill_common::flow_conversations::ANONYMOUS_CONVERSATION_OWNER.to_string(),
                false,
                windmill_common::flow_conversations::memory_key(
                    &w_id,
                    run_path,
                    &format!("anonymous:{path}:{memory_id}"),
                )
                .to_string(),
            ),
        };
        let run_query = RunJobQuery { memory_id: Some(memory_id), ..Default::default() };
        crate::jobs::file_chat_turn(
            &mut tx,
            &owner,
            is_admin,
            &w_id,
            run_path,
            &run_query,
            args.args.get("user_message"),
            uuid,
            // Never a test conversation, even from the app editor's preview: an app runs the
            // deployed flow or agent, and a test conversation is one run on the editor's draft.
            false,
            &args.args,
        )
        .await?;
        if let Some(key) = run_query.memory_key(&w_id, run_path) {
            crate::jobs::set_flow_memory_id(&mut tx, &w_id, uuid, key).await?;
        }
    } else if let (Some(flow_path), Some(memory_id)) = (flow_path, memory_id) {
        // A flow keeping no conversation has no row to own its memory, so the key itself is
        // derived per app and viewer: no viewer can name another's memory.
        let viewer = conversation_viewer
            .as_ref()
            .map_or("anonymous".to_string(), |v| format!("u/{}", v.username));
        let key = windmill_common::flow_conversations::memory_key(
            &w_id,
            flow_path,
            &format!("app:{path}:{viewer}:{memory_id}"),
        );
        crate::jobs::set_flow_memory_id(&mut tx, &w_id, uuid, key).await?;
    }

    tx.commit().await?;

    if let Some(secs) = resolved_delete_secs {
        if let Err(e) = schedule_job_deletion(&db, uuid, &w_id, secs).await {
            tracing::error!("Failed to schedule deletion for app job {uuid} after {secs}s: {e:#}");
        }
    }

    Ok(uuid.to_string())
}

#[cfg(not(feature = "parquet"))]
async fn upload_s3_file_from_app() -> Result<()> {
    return Err(Error::BadRequest(
        "This endpoint requires the parquet feature to be enabled".to_string(),
    ));
}

#[cfg(not(feature = "parquet"))]
async fn delete_s3_file_from_app() -> Result<()> {
    return Err(Error::BadRequest(
        "This endpoint requires the parquet feature to be enabled".to_string(),
    ));
}

#[cfg(feature = "parquet")]
#[derive(Debug, Deserialize, Clone)]
struct UploadFileToS3Query {
    file_key: Option<String>,
    file_extension: Option<String>,
    s3_resource_path: Option<String>,
    content_type: Option<String>,
    content_disposition: Option<String>,
    force_viewer_file_key_regex: Option<String>,
    force_viewer_allow_user_resources: Option<bool>,
    force_viewer_allow_workspace_resource: Option<bool>,
    force_viewer_allowed_resources: Option<String>,
}

#[cfg(feature = "parquet")]
#[derive(Serialize, Deserialize)]
struct S3DeleteTokenClaims {
    file_key: String,
    /// The object the upload wrote (`uploaded_object_version`). Absent from tokens issued before
    /// it was recorded, which then delete only a server-named upload.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    object_version: Option<String>,
    on_behalf_of_email: String,
    permissioned_as: String,
    username: String,
    s3_resource_path: Option<String>,
    workspace: String,
    pub exp: usize,
}

#[cfg(feature = "parquet")]
const SIGN_S3_DEFAULT_EXPIRY_SECS: i64 = 12 * 60 * 60;
#[cfg(feature = "parquet")]
const SIGN_S3_MIN_EXPIRY_SECS: i64 = 60;
#[cfg(feature = "parquet")]
const SIGN_S3_MAX_EXPIRY_SECS: i64 = 7 * 24 * 60 * 60;

#[cfg(feature = "parquet")]
#[derive(Deserialize)]
struct S3TokenRequestBody {
    s3_objects: Vec<S3Object>,
    expiry_secs: Option<i64>,
}
#[cfg(feature = "parquet")]
async fn sign_s3_objects(
    authed: ApiAuthed,
    Extension(db): Extension<DB>,
    Path(w_id): Path<String>,
    Json(body): Json<S3TokenRequestBody>,
) -> Result<Json<Vec<S3Object>>> {
    let workspace_key = get_workspace_key(&w_id, &db).await?;

    let expiry_secs = body
        .expiry_secs
        .unwrap_or(SIGN_S3_DEFAULT_EXPIRY_SECS)
        .clamp(SIGN_S3_MIN_EXPIRY_SECS, SIGN_S3_MAX_EXPIRY_SECS);
    let exp = (chrono::Utc::now() + chrono::Duration::seconds(expiry_secs)).timestamp();

    let futures = body.s3_objects.into_iter().map(|s3_object| async {
        // The signature this mints is a transferable bearer capability: `validate_s3_signature`
        // only checks the HMAC and expiry, so anyone who obtains the string can read this key.
        // Authorize the CALLER's own read permission before signing — otherwise any workspace
        // member (operators included) could mint a signature for any key and bypass the advanced
        // S3 permission rules. This is the fix; do NOT move the check to validation time.
        // ...and refuse outright when the storage does not resolve, because
        // `get_workspace_s3_resource_and_check_paths` returns early in that case, *before* the
        // permission loop below runs at all. Checked here rather than on its `None` return: that
        // is also `None` when the resource resolved but was denied (an RLS miss, or an instance
        // bucket restriction), and those ran the loop and must keep their existing behaviour.
        if get_large_file_storage(&db, &w_id, s3_object.storage.clone())
            .await?
            .is_none()
        {
            return Err(windmill_object_store::workspace_storage_not_found(
                s3_object.storage.as_deref(),
            ));
        }
        let db_with_opt_authed = DbWithOptAuthed::from_authed(&authed, db.clone(), None);
        get_workspace_s3_resource_and_check_paths(
            &db_with_opt_authed,
            Some(&authed),
            &w_id,
            s3_object.storage.clone(),
            &[(&s3_object.s3, S3Permission::READ)],
            None,
        )
        .await?;

        let message = format!(
            "file_key={}&exp={}{}",
            s3_object.s3.clone(),
            exp,
            windmill_object_store::s3_signature_storage_fragment(s3_object.storage.as_deref())
        );

        let mut max = HmacSha256::new_from_slice(workspace_key.as_bytes())
            .map_err(|err| Error::internal_err(format!("Failed to create hmac: {}", err)))?;
        max.update(message.as_bytes());
        let result = max.finalize();
        let signature = hex::encode(result.into_bytes());

        let presigned = format!("exp={}&sig={}", exp, signature);

        Ok::<_, Error>(S3Object { presigned: Some(presigned), ..s3_object })
    });

    let signed_s3_objects = futures::future::try_join_all(futures).await?;

    Ok(Json(signed_s3_objects))
}

#[cfg(not(feature = "parquet"))]
async fn sign_s3_objects() -> Result<()> {
    return Err(Error::BadRequest(
        "This endpoint requires the parquet feature to be enabled".to_string(),
    ));
}

#[cfg(feature = "parquet")]
#[derive(Serialize)]
struct AppUploadFileResponse {
    file_key: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    delete_token: Option<String>,
}

/// Folder of the keys the server picks for an unnamed upload (`get_random_file_name`) and the
/// editor's default for a file input without a path template.
#[cfg(feature = "parquet")]
const APP_UPLOADS_FOLDER: &str = "windmill_uploads/";

/// Whether an upload input admits `file_key` by name. The pattern must match the whole key, and
/// an empty pattern is the input of unnamed uploads, whose key the server picks: it admits none.
#[cfg(feature = "parquet")]
fn s3_input_admits_named_key(file_key_regex: &str, file_key: &str) -> bool {
    if file_key_regex.is_empty() {
        return false;
    }
    match Regex::new(&format!("^(?:{file_key_regex})$")) {
        Ok(re) => re.is_match(file_key),
        Err(e) => {
            tracing::error!("Error compiling app upload file_key_regex: {e}");
            false
        }
    }
}

/// The folder every key a pattern admits starts with: its literal head up to the last `/`.
/// `None` when it has no such folder or has an alternation, which this does not follow.
#[cfg(feature = "parquet")]
fn file_key_regex_literal_folder(file_key_regex: &str) -> Option<String> {
    if file_key_regex.contains('|') {
        return None;
    }
    let pattern = file_key_regex.strip_prefix('^').unwrap_or(file_key_regex);
    let mut chars = pattern.chars().peekable();
    let mut literal = String::new();
    while let Some(c) = chars.next() {
        let ch = match c {
            '\\' => match chars.next() {
                Some(e) if e.is_ascii_punctuation() => e,
                _ => break,
            },
            '.' | '*' | '+' | '?' | '(' | ')' | '[' | ']' | '{' | '}' | '^' | '$' => break,
            c => c,
        };
        // A quantified character may be absent: the literal head ends before it.
        if matches!(chars.peek(), Some('?' | '*' | '{')) {
            break;
        }
        literal.push(ch);
    }
    let end = literal.rfind('/')? + 1;
    Some(literal[..end].to_string())
}

/// Whether a caller who is not a member of the workspace (an anonymous visitor or a guest) keeps
/// the key it names: only under the uploads folder or under the folder the input's pattern fixes.
#[cfg(feature = "parquet")]
fn non_member_may_name_key(file_key_regex: &str, file_key: &str) -> bool {
    file_key.starts_with(APP_UPLOADS_FOLDER)
        || file_key_regex_literal_folder(file_key_regex)
            .is_some_and(|folder| file_key.starts_with(&folder))
}

#[cfg(feature = "parquet")]
fn is_non_member_caller(opt_authed: &Option<ApiAuthed>) -> bool {
    opt_authed.as_ref().map_or(true, |a| {
        windmill_api_auth::scopes::has_guest_sentinel(a.scopes.as_deref())
    })
}

/// A key an app names is a plain relative object path: one spelling per object, so that the
/// pattern matched is the key written. One leading `/` is accepted, as the store drops it.
#[cfg(feature = "parquet")]
fn validate_app_file_key(file_key: &str) -> Result<()> {
    let key = file_key.strip_prefix('/').unwrap_or(file_key);
    let lower = key.to_ascii_lowercase();
    let problem = if key.is_empty() {
        "is empty"
    } else if key.starts_with('/') {
        "starts with `//`"
    } else if key.contains('\\') {
        "contains a backslash"
    } else if key.chars().any(char::is_control) {
        "contains a control character"
    } else if lower.contains("%2f") || lower.contains("%5c") {
        "contains an encoded `/` or `\\`"
    } else if key
        .split('/')
        .any(|s| s.is_empty() || s == "." || s == "..")
    {
        "has an empty, `.` or `..` segment"
    } else {
        return Ok(());
    };
    Err(Error::BadRequest(format!(
        "file key {file_key:?} {problem}: use a relative path such as `folder/file.csv`"
    )))
}

/// The extension of a server-named upload, from the name of the file sent: kept to letters,
/// digits, `_` and `-`, so that the key stays one file under the uploads folder.
#[cfg(feature = "parquet")]
fn upload_extension(file_extension: Option<String>) -> Option<String> {
    const MAX_EXTENSION_CHARS: usize = 32;
    let ext = file_extension?
        .chars()
        .filter(|c| c.is_alphanumeric() || *c == '_' || *c == '-')
        .take(MAX_EXTENSION_CHARS)
        .collect::<String>();
    (!ext.is_empty()).then_some(ext)
}

/// What a non-member may store with an object: a valid media type, and a disposition of
/// `inline` or `attachment` with at most a plain quoted filename.
#[cfg(feature = "parquet")]
fn validate_non_member_upload_headers(
    content_type: Option<&str>,
    content_disposition: Option<&str>,
) -> Result<()> {
    if let Some(ct) = content_type {
        if ct.parse::<mime_guess::mime::Mime>().is_err() {
            return Err(Error::BadRequest(format!(
                "content type {ct:?} is not a valid media type"
            )));
        }
    }
    if let Some(cd) = content_disposition {
        let mut parts = cd.split(';').map(|p| p.trim_matches(' '));
        let kind_ok = !cd.chars().any(char::is_control)
            && parts.next().is_some_and(|k| {
                k.eq_ignore_ascii_case("inline") || k.eq_ignore_ascii_case("attachment")
            });
        let params_ok = parts.all(|p| {
            p.strip_prefix("filename=")
                .and_then(|v| v.strip_prefix('"'))
                .and_then(|v| v.strip_suffix('"'))
                .is_some_and(|name| {
                    !name.is_empty()
                        && !name
                            .chars()
                            .any(|c| c == '"' || c == '\\' || c.is_control())
                })
        });
        if !kind_ok || !params_ok {
            return Err(Error::BadRequest(format!(
                "content disposition {cd:?} is not allowed here: use `inline`, `attachment` or \
                 `attachment; filename=\"<name>\"`"
            )));
        }
    }
    Ok(())
}

/// Identifies the object an upload wrote, so that its delete token removes that object and not
/// one written at the same key later.
#[cfg(feature = "parquet")]
fn uploaded_object_version(e_tag: Option<&str>, size: u64) -> String {
    format!("{}|{size}", e_tag.unwrap_or(""))
}

/// The store refused to say whether an object exists: credentials that may write but not read.
#[cfg(feature = "parquet")]
fn is_read_refused(e: &windmill_object_store::object_store_reexports::ObjectStoreError) -> bool {
    use windmill_object_store::object_store_reexports::ObjectStoreError as E;
    matches!(e, E::PermissionDenied { .. } | E::Unauthenticated { .. })
}

/// In publisher mode a member uses the app's files as its publisher only if they can read the
/// app, as for running its components.
#[cfg(feature = "parquet")]
async fn require_member_app_read_for_files(
    db: &DB,
    policy: &Policy,
    opt_authed: &Option<ApiAuthed>,
    path: &str,
    w_id: &str,
) -> Result<()> {
    let Some(authed) = opt_authed.as_ref() else {
        return Ok(());
    };
    if !matches!(policy.execution_mode(), ExecutionMode::Publisher)
        || windmill_api_auth::scopes::has_guest_sentinel(authed.scopes.as_deref())
    {
        return Ok(());
    }
    let mut tx = UserDB::new(db.clone()).begin(authed).await?;
    let row = sqlx::query_scalar!(
        "SELECT 1 FROM app WHERE path = $1 AND workspace_id = $2 LIMIT 1",
        path,
        w_id,
    )
    .fetch_optional(&mut *tx)
    .await?;
    tx.commit().await?;
    if row.flatten().is_none() {
        return Err(Error::NotAuthorized(format!(
            "Missing read permissions on the `{path}` app to use its files"
        )));
    }
    Ok(())
}

#[cfg(feature = "parquet")]
async fn upload_s3_file_from_app(
    OptAuthed(opt_authed): OptAuthed,
    Extension(db): Extension<DB>,
    Path((w_id, path)): Path<(String, StripPath)>,
    Query(query): Query<UploadFileToS3Query>,
    request: axum::extract::Request,
) -> JsonResult<AppUploadFileResponse> {
    // Same path confinement as `execute_component`: without it a token scoped to app A
    // could drive app B's upload policy. A guest's waits for the app's mode, below.
    if let Some(authed) = opt_authed
        .as_ref()
        .filter(|a| !windmill_api_auth::scopes::has_guest_sentinel(a.scopes.as_deref()))
    {
        check_scopes(authed, || format!("apps:run:{}", path.to_path()))?;
    }
    let is_preview_policy = query.force_viewer_file_key_regex.is_some();
    let mut deployed = None;
    let policy = if let Some(file_key_regex) = query.force_viewer_file_key_regex {
        // `force_viewer_*` lets the caller supply a synthetic upload policy that
        // bypasses the deployed app's file_key_regex / resource restrictions.
        // It is intended for the app editor's preview path, so it must enforce
        // the same guards as `execute_component`'s preview mode (PR #9235):
        // authed caller, not an operator, and `apps:write` scope to make sure
        // an `apps:run`-scoped token cannot pick its own policy.
        let authed = opt_authed.as_ref().ok_or_else(|| {
            Error::NotAuthorized("App S3 preview upload requires authentication".to_string())
        })?;
        require_full_apps(&db, &w_id, authed, "run app S3 previews").await?;
        check_scopes(authed, || format!("apps:write:{}", path.to_path()))?;
        Some(Policy {
            stated_execution_mode: Some(ExecutionMode::Viewer),
            triggerables: None,
            triggerables_v2: None,
            on_behalf_of: None,
            on_behalf_of_email: None,
            s3_inputs: Some(vec![S3Input {
                file_key_regex: file_key_regex,
                allow_user_resources: query.force_viewer_allow_user_resources.unwrap_or(false),
                allow_workspace_resource: query
                    .force_viewer_allow_workspace_resource
                    .unwrap_or(false),
                allowed_resources: query
                    .force_viewer_allowed_resources
                    .map(|s| s.split(',').map(|s| s.to_string()).collect())
                    .unwrap_or_default(),
            }]),
            allowed_s3_keys: None,
            sandbox: None,
            frontend_sdk_scopes: None,
        })
    } else {
        match live_app_version(&db, &w_id, &path.0).await? {
            Some((policy_text, d)) => {
                deployed = d;
                Some(serde_json::from_str::<Policy>(&policy_text).map_err(to_anyhow)?)
            }
            None => None,
        }
    };
    let opt_authed = guest_caller_for_mode(
        opt_authed,
        policy
            .as_ref()
            .map(Policy::execution_mode)
            .unwrap_or_default(),
        path.to_path(),
    )?;
    if let Some(policy) = policy.as_ref().filter(|_| !is_preview_policy) {
        require_member_app_read_for_files(&db, policy, &opt_authed, path.to_path(), &w_id).await?;
        require_viewer_runs_approved(
            &db,
            &w_id,
            path.to_path(),
            &opt_authed,
            policy,
            deployed.as_ref(),
        )
        .await?;
    }
    let non_member = is_non_member_caller(&opt_authed);
    if non_member {
        validate_non_member_upload_headers(
            query.content_type.as_deref(),
            query.content_disposition.as_deref(),
        )?;
    }

    let user_db = UserDB::new(db.clone());

    let (
        s3_resource_opt,
        file_key,
        on_behalf_of_email,
        permissioned_as,
        username,
        is_workspace_storage,
    ) = if policy.as_ref().is_some_and(|p| p.s3_inputs.is_some()) {
        let policy = policy.unwrap();
        let s3_inputs = policy.s3_inputs.as_ref().unwrap();

        let (username, permissioned_as, email) =
            get_on_behalf_details_from_policy_and_authed(&policy, &opt_authed, &w_id, &db).await?;

        let on_behalf_authed = fetch_api_authed_from_permissioned_as(
            permissioned_as.clone(),
            email.clone(),
            &w_id,
            &db,
            Some(username.clone()),
        )
        .await?;

        if let Some(file_key) = query.file_key {
            // file key is provided => requires workspace, user or list policy and must match the regex
            validate_app_file_key(&file_key)?;
            let matching_s3_inputs = if let Some(ref s3_resource_path) = query.s3_resource_path {
                s3_inputs
                    .iter()
                    .filter(|s3_input| {
                        s3_input.allowed_resources.contains(s3_resource_path)
                            || s3_input.allow_user_resources
                    })
                    .sorted_by_key(|i| i.allow_user_resources) // consider user resources last
                    .collect::<Vec<_>>()
            } else {
                s3_inputs
                    .iter()
                    .filter(|s3_input| s3_input.allow_workspace_resource)
                    .collect::<Vec<_>>()
            };

            let admitting_inputs = matching_s3_inputs
                .into_iter()
                .filter(|s3_input| s3_input_admits_named_key(&s3_input.file_key_regex, &file_key))
                .collect::<Vec<_>>();
            // A non-member keeps the key only inside the input's folder or the uploads folder;
            // any other key it names is stored under a fresh folder of the uploads folder, and
            // the response carries the key written.
            let (matched_input, file_key) = match admitting_inputs.iter().find(|s3_input| {
                !non_member || non_member_may_name_key(&s3_input.file_key_regex, &file_key)
            }) {
                Some(input) => (Some(input), file_key),
                None => match admitting_inputs.first() {
                    Some(input) => {
                        let relocated = format!(
                            "{APP_UPLOADS_FOLDER}{}/{}",
                            Uuid::new_v4(),
                            file_key.strip_prefix('/').unwrap_or(&file_key)
                        );
                        (Some(input), relocated)
                    }
                    None => (None, file_key),
                },
            };

            if let Some(matched_input) = matched_input {
                if let Some(ref s3_resource_path) = query.s3_resource_path {
                    if matched_input.allow_user_resources {
                        if let Some(authed) = opt_authed {
                            let viewer = policy_granted_viewer(&authed);
                            let db_with_opt_authed = DbWithOptAuthed::from_authed(
                                &viewer,
                                db.clone(),
                                Some(user_db.clone()),
                            );
                            (
                                Some(
                                    get_s3_resource(
                                        &db_with_opt_authed,
                                        &w_id,
                                        s3_resource_path,
                                        None,
                                        None,
                                    )
                                    .await?,
                                ),
                                file_key,
                                email,
                                permissioned_as,
                                username,
                                false,
                            )
                        } else {
                            return Err(Error::BadRequest(
                                "User resources are not allowed without being logged in"
                                    .to_string(),
                            ));
                        }
                    } else {
                        let db_with_opt_authed = DbWithOptAuthed::from_authed(
                            &on_behalf_authed,
                            db.clone(),
                            Some(user_db.clone()),
                        );
                        (
                            Some(
                                get_s3_resource(
                                    &db_with_opt_authed,
                                    &w_id,
                                    s3_resource_path,
                                    None,
                                    None,
                                )
                                .await?,
                            ),
                            file_key,
                            email,
                            permissioned_as,
                            username,
                            false,
                        )
                    }
                } else {
                    let db_with_opt_authed = DbWithOptAuthed::from_authed(
                        &on_behalf_authed,
                        db.clone(),
                        Some(user_db.clone()),
                    );
                    let (_, s3_resource_opt) = get_workspace_s3_resource_and_check_paths(
                        &db_with_opt_authed,
                        Some(&on_behalf_authed),
                        &w_id,
                        None,
                        &[(&file_key, S3Permission::WRITE)],
                        None,
                    )
                    .await?;
                    (
                        s3_resource_opt,
                        file_key,
                        email,
                        permissioned_as,
                        username,
                        true,
                    )
                }
            } else {
                return Err(Error::BadRequest(format!(
                    "file key {file_key:?} is not allowed by this app's upload policy: no file \
                     input's path pattern matches the whole key"
                )));
            }
        } else {
            // no file key => requires unnamed upload policy => allow workspace resource and file_key_regex is empty
            let has_unnamed_policy = s3_inputs.iter().any(|s3_input| {
                s3_input.allow_workspace_resource && s3_input.file_key_regex.is_empty()
            });

            if !has_unnamed_policy {
                return Err(Error::BadRequest(
                    "no policy found for unnamed s3 file upload".to_string(),
                ));
            }

            // for now, we place all files into `windmill_uploads` folder with a random name
            // TODO: make the folder configurable via the workspace settings
            let file_key = get_random_file_name(upload_extension(query.file_extension));
            let db_with_opt_authed =
                DbWithOptAuthed::from_authed(&on_behalf_authed, db.clone(), None);
            let (_, s3_resource_opt) = get_workspace_s3_resource_and_check_paths(
                &db_with_opt_authed,
                Some(&on_behalf_authed),
                &w_id,
                None,
                &[(&file_key, S3Permission::WRITE)],
                None,
            )
            .await?;

            (
                s3_resource_opt,
                file_key,
                email,
                permissioned_as,
                username,
                true,
            )
        }
    } else {
        // backward compatibility (no policy)
        // if no policy but logged in, use the user's auth to get the s3 resource. A guest
        // has no standing of its own to upload with, so without a policy it is refused
        // exactly as an anonymous caller is. A scope-restricted token is refused too: it
        // would write a key of its choosing with its owner's full S3 perms. Unless it holds
        // `job_helpers:write`, with which `job_helpers/upload_s3_file` already lets it do
        // exactly that (e.g. an external JWT confined by the workspace's S3 rules). Tokens
        // standing for an app's viewer (embed, guest, raw-app SDK) never qualify.
        if let Some(authed) = opt_authed.filter(|a| match a.scopes.as_deref() {
            s if windmill_api_auth::is_effectively_unscoped(s) => true,
            Some(s) => {
                !windmill_api_auth::scopes::is_app_surface_token(s)
                    && check_scopes(a, || "job_helpers:write".to_string()).is_ok()
            }
            None => false,
        }) {
            let file_key = query
                .file_key
                .unwrap_or_else(|| get_random_file_name(query.file_extension));

            let (on_behalf_of_email, permissioned_as, username) = (
                authed.email.clone(),
                username_to_permissioned_as(&authed.username),
                authed.display_username().to_string(),
            );

            if let Some(ref s3_resource_path) = query.s3_resource_path {
                let db_with_opt_authed =
                    DbWithOptAuthed::from_authed(&authed, db.clone(), Some(user_db.clone()));
                (
                    Some(
                        get_s3_resource(&db_with_opt_authed, &w_id, s3_resource_path, None, None)
                            .await?,
                    ),
                    file_key,
                    on_behalf_of_email,
                    permissioned_as,
                    username,
                    false,
                )
            } else {
                let db_with_opt_authed = DbWithOptAuthed::from_authed(&authed, db.clone(), None);
                let (_, s3_resource) = get_workspace_s3_resource_and_check_paths(
                    &db_with_opt_authed,
                    Some(&authed),
                    &w_id,
                    None,
                    &[(&file_key, S3Permission::WRITE)],
                    None,
                )
                .await?;

                (
                    s3_resource,
                    file_key,
                    on_behalf_of_email,
                    permissioned_as,
                    username,
                    true,
                )
            }
        } else {
            return Err(Error::BadRequest("Missing s3 policy".to_string()));
        }
    };

    let s3_resource = s3_resource_opt.ok_or(Error::internal_err(
        "No files storage resource defined at the workspace level".to_string(),
    ))?;
    // The quota sizes an overwrite by the fork's own copy: a fork's write never replaces the
    // ancestor's object its reads fall through to.
    type Client = std::sync::Arc<dyn windmill_object_store::object_store_reexports::ObjectStore>;
    let (s3_client, _quota_client): (Client, Client) = if is_workspace_storage {
        let store =
            windmill_object_store::fork_store::workspace_fork_store(&db, &w_id, None, &s3_resource)
                .await?;
        let own_only = store.own_only();
        (store, own_only)
    } else {
        let client = windmill_object_store::build_object_store_client(&s3_resource).await?;
        (client.clone(), client)
    };

    let object_path = windmill_object_store::object_store_reexports::Path::parse(&file_key)
        .map_err(|e| Error::BadRequest(format!("Invalid file key {file_key:?}: {e}")))?;
    // A non-member only adds objects: what is already stored stays as it is, and the delete token
    // below then always names an object this request created. The check and the write are not
    // atomic; a concurrent writer of the same key wins either way.
    // Storage whose credentials cannot read keeps the upload, without a delete token for it.
    let mut issue_delete_token = true;
    if non_member {
        match s3_client.head(&object_path).await {
            Ok(_) => {
                return Err(Error::BadRequest(format!(
                    "a file already exists at {file_key:?}: choose another file name, or sign in \
                     to the workspace to replace it"
                )))
            }
            Err(windmill_object_store::object_store_reexports::ObjectStoreError::NotFound {
                ..
            }) => {}
            Err(e) if is_read_refused(&e) => issue_delete_token = false,
            Err(e) => return Err(windmill_object_store::object_store_error_to_error(e)),
        }
    }

    let options = Attributes::from_iter(vec![
        (
            Attribute::ContentType,
            query.content_type.unwrap_or_else(|| {
                mime_guess::from_path(&file_key)
                    .first_or_octet_stream()
                    .to_string()
            }),
        ),
        (
            Attribute::ContentDisposition,
            query.content_disposition.unwrap_or("inline".to_string()),
        ),
    ])
    .into();

    // Only workspace storage is quota-metered; a custom-resource upload lands in
    // the user's own bucket and is neither capped nor counted. An overwrite of an
    // existing key only spends the difference over its current size.
    let _is_workspace_storage = query.s3_resource_path.is_none();
    #[cfg(all(feature = "parquet", not(feature = "enterprise")))]
    if _is_workspace_storage {
        reject_reserved_volume_key(&file_key)?;
    }
    #[cfg(all(feature = "parquet", not(feature = "enterprise")))]
    let (max_size, _existing_size) = if _is_workspace_storage {
        let content_length = request
            .headers()
            .get(http::header::CONTENT_LENGTH)
            .and_then(|h| h.to_str().ok())
            .and_then(|s| s.parse::<i64>().ok());
        let budget =
            ce_upload_budget(&db, &w_id, &_quota_client, &file_key, content_length).await?;
        (Some(budget.max_size), budget.existing_size)
    } else {
        (None, 0)
    };
    #[cfg(any(not(feature = "parquet"), feature = "enterprise"))]
    let max_size: Option<usize> = None;

    let put_result = match upload_file_from_req(
        s3_client.clone(),
        &file_key,
        request,
        options,
        max_size,
    )
    .await
    {
        Ok((put_result, _size)) => {
            #[cfg(all(feature = "parquet", not(feature = "enterprise")))]
            if _is_workspace_storage {
                bump_storage_usage(
                    &db,
                    &w_id,
                    windmill_object_store::DEFAULT_STORAGE,
                    _size as i64 - _existing_size,
                )
                .await;
            }
            (put_result, _size)
        }
        Err(e) => {
            #[cfg(all(feature = "parquet", not(feature = "enterprise")))]
            spawn_storage_usage_recount_floored(&db, &w_id);
            return Err(e);
        }
    };

    if !issue_delete_token {
        return Ok(Json(AppUploadFileResponse { file_key, delete_token: None }));
    }
    let (put_result, size) = put_result;
    let delete_token = jwt::encode_with_internal_secret(S3DeleteTokenClaims {
        object_version: Some(uploaded_object_version(
            put_result.e_tag.as_deref(),
            size as u64,
        )),
        file_key: file_key.clone(),
        on_behalf_of_email,
        permissioned_as,
        username,
        s3_resource_path: query.s3_resource_path,
        workspace: w_id.clone(),
        exp: (chrono::Utc::now() + chrono::Duration::hours(12)).timestamp() as usize,
    })
    .await?;

    return Ok(Json(AppUploadFileResponse {
        file_key,
        delete_token: Some(delete_token),
    }));
}

#[cfg(feature = "parquet")]
#[derive(Deserialize)]
struct DeleteS3FileQuery {
    delete_token: String,
}

#[cfg(feature = "parquet")]
async fn delete_s3_file_from_app(
    Extension(db): Extension<DB>,
    Extension(user_db): Extension<UserDB>,
    Path(w_id): Path<String>,
    Query(query): Query<DeleteS3FileQuery>,
) -> Result<()> {
    let S3DeleteTokenClaims {
        file_key,
        object_version,
        on_behalf_of_email,
        permissioned_as,
        username,
        s3_resource_path,
        workspace,
        ..
    } = jwt::decode_with_internal_secret::<S3DeleteTokenClaims>(&query.delete_token).await?;

    let path = windmill_object_store::object_store_reexports::Path::parse(file_key.as_str())
        .map_err(|e| Error::internal_err(format!("Error parsing file key: {}", e)))?;

    if workspace != w_id {
        return Err(Error::BadRequest("Invalid workspace".to_string()));
    }

    let on_behalf_authed = fetch_api_authed_from_permissioned_as(
        permissioned_as,
        on_behalf_of_email,
        &w_id,
        &db,
        Some(username),
    )
    .await?;

    let is_workspace_storage = s3_resource_path.is_none();
    let s3_resource = if let Some(s3_resource_path) = s3_resource_path {
        let db_with_opt_authed =
            DbWithOptAuthed::from_authed(&on_behalf_authed, db.clone(), Some(user_db.clone()));
        get_s3_resource(
            &db_with_opt_authed,
            &w_id,
            s3_resource_path.as_str(),
            None,
            None,
        )
        .await?
    } else {
        let db_with_opt_authed = DbWithOptAuthed::from_authed(&on_behalf_authed, db.clone(), None);
        let (_, s3_resource) = get_workspace_s3_resource_and_check_paths(
            &db_with_opt_authed,
            Some(&on_behalf_authed),
            &w_id,
            None,
            &[(&path.to_string(), S3Permission::DELETE)],
            None,
        )
        .await?;

        s3_resource.ok_or(Error::internal_err(
            "No files storage resource defined at the workspace level".to_string(),
        ))?
    };

    let s3_client = if is_workspace_storage {
        windmill_object_store::fork_store::workspace_object_store(&db, &w_id, None, &s3_resource)
            .await?
    } else {
        windmill_object_store::build_object_store_client(&s3_resource).await?
    };

    match object_version {
        // Storage that refuses reads cannot be checked; the token's holder wrote the key.
        Some(expected) => match s3_client.head(&path).await {
            Ok(current) => {
                if uploaded_object_version(current.e_tag.as_deref(), current.size) != expected {
                    return Err(Error::BadRequest(format!(
                        "the file at {file_key:?} has changed since it was uploaded and was not \
                         deleted"
                    )));
                }
            }
            Err(e) if is_read_refused(&e) => {}
            Err(e) => return Err(windmill_object_store::object_store_error_to_error(e)),
        },
        None if !file_key.starts_with(APP_UPLOADS_FOLDER) => {
            return Err(Error::BadRequest(
                "this delete token has expired: upload the file again to delete it".to_string(),
            ));
        }
        None => {}
    }

    s3_client.delete(&path).await.map_err(|err| {
        tracing::error!("Error deleting file: {:?}", err);
        Error::internal_err(format!("Error deleting file: {}", err.to_string()))
    })?;

    Ok(())
}

#[cfg(not(feature = "parquet"))]
async fn download_s3_file_from_app() -> Result<()> {
    return Err(Error::BadRequest(
        "This endpoint requires the parquet feature to be enabled".to_string(),
    ));
}

#[cfg(feature = "parquet")]
async fn get_on_behalf_authed_from_app(
    db: &DB,
    path: &str,
    w_id: &str,
    opt_authed: &Option<ApiAuthed>,
    force_allowed_s3_keys: Option<Vec<S3Key>>,
    file_query: &AppS3FileQuery,
) -> Result<(ApiAuthed, Policy)> {
    let is_preview_policy = force_allowed_s3_keys.is_some();
    // A signed key is readable by whoever holds the link: its signature is validated by the
    // gate that follows, and app access adds nothing to it. Unsigned keys need the app.
    let is_signed = cfg!(feature = "private") && file_query.sig.is_some();
    let mut deployed = None;
    // No app at `path`: the viewer's own identity with no app code, so nothing to approve.
    let mut app_found = false;
    let policy = if let Some(force_allowed_s3_keys) = force_allowed_s3_keys {
        Policy {
            stated_execution_mode: Some(ExecutionMode::Viewer),
            triggerables: None,
            triggerables_v2: None,
            on_behalf_of: None,
            on_behalf_of_email: None,
            s3_inputs: None,
            allowed_s3_keys: Some(force_allowed_s3_keys),
            sandbox: None,
            frontend_sdk_scopes: None,
        }
    } else {
        let policy_o = match live_app_version(db, w_id, path).await? {
            Some((policy_text, d)) => {
                deployed = d;
                Some(serde_json::from_str::<Policy>(&policy_text).map_err(to_anyhow)?)
            }
            None => None,
        };
        app_found = policy_o.is_some();
        policy_o.unwrap_or_else(|| Policy {
            stated_execution_mode: Some(ExecutionMode::Viewer),
            triggerables: None,
            triggerables_v2: None,
            on_behalf_of: None,
            on_behalf_of_email: None,
            s3_inputs: None,
            allowed_s3_keys: None,
            sandbox: None,
            frontend_sdk_scopes: None,
        })
    };

    let opt_authed = guest_caller_for_mode(opt_authed.clone(), policy.execution_mode(), path)?;
    if !is_preview_policy && !is_signed {
        require_member_app_read_for_files(db, &policy, &opt_authed, path, w_id).await?;
        if app_found {
            require_viewer_runs_approved(db, w_id, path, &opt_authed, &policy, deployed.as_ref())
                .await?;
        }
    }
    let (username, permissioned_as, email) =
        get_on_behalf_details_from_policy_and_authed(&policy, &opt_authed, &w_id, &db).await?;

    let on_behalf_authed =
        fetch_api_authed_from_permissioned_as(permissioned_as, email, &w_id, &db, Some(username))
            .await?;

    Ok((on_behalf_authed, policy))
}

/// Which identity a deployed `apps_u/*` S3 read runs as.
#[cfg(feature = "parquet")]
enum AppS3ReadIdentity {
    /// The gate passed: read with the policy's on-behalf identity (the app author in
    /// author-mode, the viewer in viewer-mode).
    OnBehalf,
    /// The gate did not pass but a logged-in, non-embed viewer is present: read with
    /// the viewer's OWN identity so the downstream S3 permission check self-enforces
    /// their entitlement (never the author's).
    AsViewer(ApiAuthed),
}

#[cfg(feature = "parquet")]
async fn check_if_allowed_to_access_s3_file_from_app(
    db: &DB,
    opt_authed: &Option<ApiAuthed>,
    file_query: &AppS3FileQuery,
    w_id: &str,
    path: &str,
    policy: &Policy,
) -> Result<AppS3ReadIdentity> {
    let is_app_embed = opt_authed.as_ref().is_some_and(|authed| {
        windmill_api_auth::scopes::has_app_embed_sentinel(authed.scopes.as_deref())
    });

    // A valid presigned bearer is a self-authorizing capability, so it short-circuits
    // the provenance gate. OSS builds cannot validate signatures (no workspace-key
    // HMAC), so there the bearer is ignored and the request falls through to the
    // checks below — the same path these routes took before presigning.
    if file_query.sig.is_some() {
        #[cfg(feature = "private")]
        {
            crate::s3_proxy_ee::validate_s3_signature(
                &file_query.s3,
                &file_query.sig,
                &file_query.exp,
                &file_query.storage,
                w_id,
                &db,
            )
            .await?;
            return Ok(AppS3ReadIdentity::OnBehalf);
        }
    }

    if matches!(policy.execution_mode(), ExecutionMode::Viewer)
        && opt_authed.as_ref().map_or(true, |a| {
            windmill_api_auth::is_effectively_unscoped(a.scopes.as_deref())
        })
    {
        // Viewer mode: the on-behalf identity IS the viewer, so the downstream
        // get_workspace_s3_resource_and_check_paths already bounds the read by
        // their own perms — no provenance gate (it would over-restrict). A
        // scope-restricted token (embed, guest, `apps:read`/`apps:run`) is not its
        // owner's full identity: the viewer's perms would exceed its scopes, so it
        // stays confined by the gate below, as on `job_helpers/*`.
        return Ok(AppS3ReadIdentity::OnBehalf);
    }

    // Author-mode/embed: confine reads to the app's declared keys or files THIS
    // app produced, else a viewer could launder the author's S3 perms via an
    // arbitrary file_key (confused deputy). Provenance is the un-forgeable
    // app-origination marker (`trigger_kind='app'` + `trigger=<this app>`);
    // `created_by=<caller>` is ANDed only as a per-viewer isolation filter (it
    // can narrow — one viewer can't read another's result — never forge).
    let creator = opt_authed
        .as_ref()
        .map(|authed| authed.username.clone())
        .unwrap_or_else(|| "anonymous".to_string());
    let allowed = policy.allowed_s3_keys.as_ref().is_some_and(|keys| {
        keys.iter()
            .any(|key| key.s3_path == file_query.s3 && key.storage == file_query.storage)
    }) || {
        // The result is the S3 object itself or a list of them. The storage is matched with
        // the key: the read goes to the requested storage as the author.
        sqlx::query_scalar!(
            r#"SELECT EXISTS (
                SELECT 1 FROM v2_job_completed c JOIN v2_job j USING (id)
                WHERE j.workspace_id = $2
                    AND c.started_at > now() - interval '3 hours'
                    AND j.trigger_kind = 'app'
                    AND j.trigger = $3
                    AND j.created_by = $4
                    AND EXISTS (
                        SELECT 1 FROM jsonb_array_elements(CASE jsonb_typeof(c.result)
                            WHEN 'array' THEN c.result ELSE jsonb_build_array(c.result) END) o
                        WHERE o->>'s3' = $1 AND o->>'storage' IS NOT DISTINCT FROM $5
                    )
            )"#,
            file_query.s3,
            w_id,
            path,
            creator,
            file_query.storage,
        )
        .fetch_one(db)
        .await?
        .unwrap_or(false)
    };

    if allowed {
        return Ok(AppS3ReadIdentity::OnBehalf);
    }

    // Gate denied. A viewer whose token is effectively unscoped falls back to reading
    // as THEMSELVES: the file is still bounded by their own S3 perms downstream, and
    // such a token can already fetch it via `job_helpers/download_s3_file`, so the
    // fallback adds zero capability. `is_effectively_unscoped` (the same predicate the
    // route-scope middleware uses) is what makes that true: a genuinely scope-restricted
    // token (e.g. `apps:read:<path>`) is allowed on `apps_u/*` but REJECTED on
    // `job_helpers/*`, so serving it the file here WOULD be a new capability — it stays
    // gated. `!is_app_embed` keeps that confinement explicit (embed tokens carry the
    // `app_embed` scope, so they are already scope-restricted). Anonymous callers (no
    // identity) also have no viewer to fall back to. Only the confused-deputy denial
    // reaches the message below.
    match opt_authed.as_ref() {
        Some(viewer)
            if !is_app_embed
                && windmill_api_auth::is_effectively_unscoped(viewer.scopes.as_deref()) =>
        {
            Ok(AppS3ReadIdentity::AsViewer(viewer.clone()))
        }
        _ => Err(Error::BadRequest(format!(
            "S3 file \"{}\" is not accessible from this app. A deployed app running on \
             behalf of its author only serves files it generated, files in its declared \
             allowlist, or presigned files. To expose a pre-existing file, sign it \
             (signS3Object / sign_s3_object) or set the app's execution mode to \"viewer\".",
            file_query.s3
        ))),
    }
}

#[cfg(feature = "parquet")]
#[derive(Deserialize, Debug)]
struct AppS3FileQuery {
    s3: String,
    storage: Option<String>,
    sig: Option<String>,
    #[cfg(feature = "private")]
    exp: Option<String>,
}

#[cfg(feature = "parquet")]
#[derive(Deserialize, Debug)]
struct AppS3FileQueryWithForceViewerAllowedS3Keys {
    #[serde(flatten)]
    pub file_query: AppS3FileQuery,
    pub force_viewer_allowed_s3_keys: Option<String>,
}

/// Confine a scoped caller to THIS app's S3 files, or it could read another app's
/// through that app's on-behalf policy. Either grant reads them: `apps:read:<path>`
/// (app embed tokens) or `apps:run:<path>` (a run-scoped token fetching back what its
/// own runs produced). Unscoped/anonymous callers fall through to the provenance gate.
#[cfg(feature = "parquet")]
fn check_app_s3_read_scope(opt_authed: &Option<ApiAuthed>, path: &str) -> Result<()> {
    let Some(authed) = opt_authed.as_ref() else {
        return Ok(());
    };
    // A guest's confinement waits for the app's mode (`get_on_behalf_authed_from_app`).
    if windmill_api_auth::scopes::has_guest_sentinel(authed.scopes.as_deref()) {
        return Ok(());
    }
    check_scopes(authed, || format!("apps:run:{}", path))
        .or_else(|_| check_scopes(authed, || format!("apps:read:{}", path)))
}

#[cfg(feature = "parquet")]
async fn download_s3_file_from_app(
    OptAuthed(opt_authed): OptAuthed,
    Extension(db): Extension<DB>,
    Path((w_id, path)): Path<(String, StripPath)>,
    Query(query): Query<AppS3FileQueryWithForceViewerAllowedS3Keys>,
) -> Result<Response> {
    use crate::db::OptJobAuthed;

    let path = path.to_path();

    check_app_s3_read_scope(&opt_authed, path)?;

    let force_viewer_allowed_s3_keys = if let Some(force_viewer_allowed_s3_keys) =
        query.force_viewer_allowed_s3_keys.clone()
    {
        // `force_viewer_allowed_s3_keys` lets the caller supply a synthetic
        // allowlist that bypasses the deployed app policy. Apply the same
        // preview-mode guard as `execute_component` (PR #9235): authed, not an
        // operator, `apps:write` scope so an `apps:run`-scoped token cannot
        // pick its own allowlist.
        let authed = opt_authed.as_ref().ok_or_else(|| {
            Error::NotAuthorized("App S3 preview download requires authentication".to_string())
        })?;
        require_full_apps(&db, &w_id, authed, "run app S3 previews").await?;
        check_scopes(authed, || format!("apps:write:{}", path))?;
        Some(serde_json::from_str::<Vec<S3Key>>(&force_viewer_allowed_s3_keys).unwrap_or_default())
    } else {
        None
    };

    let (on_behalf_authed, policy) = get_on_behalf_authed_from_app(
        &db,
        &path,
        &w_id,
        &opt_authed,
        force_viewer_allowed_s3_keys,
        &query.file_query,
    )
    .await?;

    let read_authed = match check_if_allowed_to_access_s3_file_from_app(
        &db,
        &opt_authed,
        &query.file_query,
        &w_id,
        &path,
        &policy,
    )
    .await?
    {
        AppS3ReadIdentity::OnBehalf => on_behalf_authed,
        AppS3ReadIdentity::AsViewer(viewer) => viewer,
    };

    download_s3_file_internal(
        OptJobAuthed { authed: read_authed, job_id: None },
        &db,
        None,
        &w_id,
        DownloadFileQuery {
            file_key: query.file_query.s3,
            s3_resource_path: None,
            storage: query.file_query.storage,
        },
    )
    .await
}

// Presigned bearer params (`exp=..&sig=..`) extracted as a second `Query` so the
// app-scoped preview/count/metadata routes honor a presigned key the same way the
// raw `download_s3_file` route does.
#[cfg(feature = "parquet")]
#[derive(Deserialize)]
struct AppS3Sig {
    sig: Option<String>,
    #[cfg(feature = "private")]
    exp: Option<String>,
}

#[cfg(feature = "parquet")]
fn app_s3_file_query(s3: String, storage: Option<String>, sig: AppS3Sig) -> AppS3FileQuery {
    AppS3FileQuery {
        s3,
        storage,
        sig: sig.sig,
        #[cfg(feature = "private")]
        exp: sig.exp,
    }
}

/// Shared entry for every app-scoped (`apps_u/*`) S3 display op: confine a scoped
/// caller to this app, resolve the on-behalf identity per `execution_mode`, then run
/// the provenance gate (`check_if_allowed_to_access_s3_file_from_app`) once before
/// dispatching to the S3 helpers.
#[cfg(feature = "parquet")]
async fn app_s3_on_behalf_and_provenance(
    db: &DB,
    path: &str,
    w_id: &str,
    opt_authed: &Option<ApiAuthed>,
    file_query: &AppS3FileQuery,
) -> Result<crate::db::OptJobAuthed> {
    check_app_s3_read_scope(opt_authed, path)?;
    let (on_behalf_authed, policy) =
        get_on_behalf_authed_from_app(db, path, w_id, opt_authed, None, file_query).await?;
    let read_authed = match check_if_allowed_to_access_s3_file_from_app(
        db, opt_authed, file_query, w_id, path, &policy,
    )
    .await?
    {
        AppS3ReadIdentity::OnBehalf => on_behalf_authed,
        AppS3ReadIdentity::AsViewer(viewer) => viewer,
    };
    Ok(crate::db::OptJobAuthed { authed: read_authed, job_id: None })
}

// The app-scoped display ops carry the app path in the URL and everything else
// (file_key + op args) in the query, so they avoid a second `{*path}` wildcard.
// `LoadCountQuery` / `LoadPreviewQuery` don't include the file key (it's a path
// param on the raw `job_helpers/*` route), so restate their fields here with the
// file key added. Do NOT `#[serde(flatten)]` the inner struct: axum's `Query`
// uses `serde_urlencoded`, which cannot deserialize a flattened field's typed
// (numeric/bool) values and 400s on `limit`/`offset` — the fields must be
// declared directly on the outer struct.
#[cfg(feature = "parquet")]
#[derive(Deserialize)]
struct AppLoadCountQuery {
    file_key: String,
    search_col: Option<String>,
    search_term: Option<String>,
    storage: Option<String>,
    csv_separator: Option<String>,
    csv_has_header: Option<bool>,
    filters: Option<String>,
}

#[cfg(feature = "parquet")]
impl AppLoadCountQuery {
    fn into_inner(self) -> (String, LoadCountQuery) {
        (
            self.file_key,
            LoadCountQuery {
                search_col: self.search_col,
                search_term: self.search_term,
                storage: self.storage,
                s3_resource_path: None,
                csv_separator: self.csv_separator,
                csv_has_header: self.csv_has_header,
                filters: self.filters,
            },
        )
    }
}

#[cfg(feature = "parquet")]
#[derive(Deserialize)]
struct AppLoadPreviewQuery {
    file_key: String,
    limit: Option<u32>,
    offset: Option<i64>,
    sort_col: Option<String>,
    sort_desc: Option<bool>,
    search_col: Option<String>,
    search_term: Option<String>,
    storage: Option<String>,
    csv_separator: Option<String>,
    csv_has_header: Option<bool>,
    filters: Option<String>,
}

#[cfg(feature = "parquet")]
impl AppLoadPreviewQuery {
    fn into_inner(self) -> (String, LoadPreviewQuery) {
        (
            self.file_key,
            LoadPreviewQuery {
                limit: self.limit,
                offset: self.offset,
                sort_col: self.sort_col,
                sort_desc: self.sort_desc,
                search_col: self.search_col,
                search_term: self.search_term,
                storage: self.storage,
                csv_separator: self.csv_separator,
                s3_resource_path: None,
                csv_has_header: self.csv_has_header,
                filters: self.filters,
            },
        )
    }
}

#[cfg(feature = "parquet")]
async fn app_download_s3_parquet_file_as_csv(
    OptAuthed(opt_authed): OptAuthed,
    Extension(db): Extension<DB>,
    Path((w_id, path)): Path<(String, StripPath)>,
    Query(query): Query<DownloadFileQuery>,
    Query(sig): Query<AppS3Sig>,
) -> Result<Response> {
    let path = path.to_path();
    let file_query = app_s3_file_query(query.file_key.clone(), query.storage.clone(), sig);
    let job_authed =
        app_s3_on_behalf_and_provenance(&db, &path, &w_id, &opt_authed, &file_query).await?;
    crate::job_helpers_oss::download_s3_parquet_file_as_csv_internal(
        job_authed,
        &db,
        None,
        &w_id,
        DownloadFileQuery {
            file_key: query.file_key,
            s3_resource_path: None,
            storage: query.storage,
        },
    )
    .await
}

#[cfg(feature = "parquet")]
async fn app_load_file_metadata(
    OptAuthed(opt_authed): OptAuthed,
    Extension(db): Extension<DB>,
    Path((w_id, path)): Path<(String, StripPath)>,
    Query(mut query): Query<LoadFileMetadataQuery>,
    Query(sig): Query<AppS3Sig>,
) -> Result<Response> {
    let path = path.to_path();
    let file_query = app_s3_file_query(query.file_key.clone(), query.storage.clone(), sig);
    let job_authed =
        app_s3_on_behalf_and_provenance(&db, &path, &w_id, &opt_authed, &file_query).await?;
    // On-behalf app reads are confined to the workspace storage; a
    // viewer-supplied custom resource must not be honored.
    query.s3_resource_path = None;
    let resp =
        crate::job_helpers_oss::load_file_metadata_internal(job_authed, &db, None, &w_id, query)
            .await?;
    Ok(Json(resp).into_response())
}

#[cfg(feature = "parquet")]
async fn app_load_file_preview(
    OptAuthed(opt_authed): OptAuthed,
    Extension(db): Extension<DB>,
    Path((w_id, path)): Path<(String, StripPath)>,
    Query(mut query): Query<LoadFilePreviewQuery>,
    Query(sig): Query<AppS3Sig>,
) -> Result<Response> {
    let path = path.to_path();
    let file_query = app_s3_file_query(query.file_key.clone(), query.storage.clone(), sig);
    let job_authed =
        app_s3_on_behalf_and_provenance(&db, &path, &w_id, &opt_authed, &file_query).await?;
    // On-behalf app reads are confined to the workspace storage; a
    // viewer-supplied custom resource must not be honored.
    query.s3_resource_path = None;
    let resp =
        crate::job_helpers_oss::load_file_preview_internal(job_authed, &db, None, &w_id, query)
            .await?;
    Ok(Json(resp).into_response())
}

#[cfg(feature = "parquet")]
async fn app_load_table_count(
    OptAuthed(opt_authed): OptAuthed,
    Extension(db): Extension<DB>,
    Path((w_id, path)): Path<(String, StripPath)>,
    Query(query): Query<AppLoadCountQuery>,
    Query(sig): Query<AppS3Sig>,
) -> Result<Response> {
    let path = path.to_path();
    let (file_key, inner) = query.into_inner();
    let file_query = app_s3_file_query(file_key.clone(), inner.storage.clone(), sig);
    let job_authed =
        app_s3_on_behalf_and_provenance(&db, &path, &w_id, &opt_authed, &file_query).await?;
    let resp = crate::job_helpers_oss::load_table_count_internal(
        job_authed, &db, None, &w_id, file_key, inner,
    )
    .await?;
    Ok(Json(resp).into_response())
}

#[cfg(feature = "parquet")]
async fn app_load_parquet_preview(
    OptAuthed(opt_authed): OptAuthed,
    Extension(db): Extension<DB>,
    Path((w_id, path)): Path<(String, StripPath)>,
    Query(query): Query<AppLoadPreviewQuery>,
    Query(sig): Query<AppS3Sig>,
) -> Result<Response> {
    let path = path.to_path();
    let (file_key, inner) = query.into_inner();
    let file_query = app_s3_file_query(file_key.clone(), inner.storage.clone(), sig);
    let job_authed =
        app_s3_on_behalf_and_provenance(&db, &path, &w_id, &opt_authed, &file_query).await?;
    let resp = crate::job_helpers_oss::load_preview_internal(
        job_authed, &db, None, &w_id, file_key, inner, true,
    )
    .await?;
    Ok(Json(resp).into_response())
}

#[cfg(feature = "parquet")]
async fn app_load_csv_preview(
    OptAuthed(opt_authed): OptAuthed,
    Extension(db): Extension<DB>,
    Path((w_id, path)): Path<(String, StripPath)>,
    Query(query): Query<AppLoadPreviewQuery>,
    Query(sig): Query<AppS3Sig>,
) -> Result<Response> {
    let path = path.to_path();
    let (file_key, inner) = query.into_inner();
    let file_query = app_s3_file_query(file_key.clone(), inner.storage.clone(), sig);
    let job_authed =
        app_s3_on_behalf_and_provenance(&db, &path, &w_id, &opt_authed, &file_query).await?;
    let resp = crate::job_helpers_oss::load_preview_internal(
        job_authed, &db, None, &w_id, file_key, inner, false,
    )
    .await?;
    Ok(Json(resp).into_response())
}

#[cfg(not(feature = "parquet"))]
async fn app_download_s3_parquet_file_as_csv() -> Result<()> {
    Err(Error::BadRequest(
        "This endpoint requires the parquet feature to be enabled".to_string(),
    ))
}

#[cfg(not(feature = "parquet"))]
async fn app_load_file_metadata() -> Result<()> {
    Err(Error::BadRequest(
        "This endpoint requires the parquet feature to be enabled".to_string(),
    ))
}

#[cfg(not(feature = "parquet"))]
async fn app_load_file_preview() -> Result<()> {
    Err(Error::BadRequest(
        "This endpoint requires the parquet feature to be enabled".to_string(),
    ))
}

#[cfg(not(feature = "parquet"))]
async fn app_load_table_count() -> Result<()> {
    Err(Error::BadRequest(
        "This endpoint requires the parquet feature to be enabled".to_string(),
    ))
}

#[cfg(not(feature = "parquet"))]
async fn app_load_parquet_preview() -> Result<()> {
    Err(Error::BadRequest(
        "This endpoint requires the parquet feature to be enabled".to_string(),
    ))
}

#[cfg(not(feature = "parquet"))]
async fn app_load_csv_preview() -> Result<()> {
    Err(Error::BadRequest(
        "This endpoint requires the parquet feature to be enabled".to_string(),
    ))
}

/// The address to store beside the principal. Derived from it, never taken from the request, so
/// the stored copy can only ever agree with the principal — the drift it used to allow is what
/// this replaces.
///
/// Written unconditionally, including for the versions that could derive it instead: a replica
/// predating that fallback fails outright when the key is absent, which would 400 every
/// anonymous, publisher and guest app for the length of a rolling deploy. The write is what
/// holds the key in place — see `docs/app-policy-email-removal.md`.
async fn stored_on_behalf_of_email(policy: &Policy, w_id: &str, db: &DB) -> Result<Option<String>> {
    let Some(permissioned_as) = policy.on_behalf_of.as_deref() else {
        return Ok(None);
    };
    Ok(Some(
        windmill_common::users::get_email_from_permissioned_as_uncached(permissioned_as, w_id, db)
            .await?,
    ))
}

/// The address to record in the `apps.on_behalf_of` audit entry: the one the app will run as,
/// when it is not the deployer's own. `None` when they match — a deployer handing an app their
/// own identity is not an on-behalf-of deploy.
///
/// Reads the address `stored_on_behalf_of_email` just resolved rather than looking it up again,
/// so the audit row and the policy row can only ever name the same account.
fn audited_on_behalf_of(policy: &Policy, authed: &ApiAuthed) -> Option<String> {
    policy
        .on_behalf_of_email
        .as_deref()
        .filter(|email| *email != authed.email)
        .map(str::to_string)
}

/// The identity an anonymous, publisher or guest execution runs as.
///
/// `on_behalf_of_email` is optional: every write stores it, so it is present on anything this
/// release deployed, and it is only derived for a policy that predates that. Deriving is the
/// fallback rather than the rule so that removing the key later is a change of default, not a
/// change of behavior — see `docs/app-policy-email-removal.md`.
async fn get_on_behalf_of(policy: &Policy, w_id: &str, db: &DB) -> Result<(String, String)> {
    let permissioned_as = policy
        .on_behalf_of
        .as_ref()
        .ok_or_else(|| {
            Error::BadRequest(
                "on_behalf_of is missing in the app policy and is required for anonymous execution"
                    .to_string(),
            )
        })?
        .to_string();
    let email = match policy.on_behalf_of_email.as_deref() {
        Some(email) => email.to_string(),
        // Cached on purpose, up to one notify poll stale: the accepted dispatch case
        // `get_email_from_permissioned_as` documents.
        None => {
            windmill_common::users::get_email_from_permissioned_as(&permissioned_as, w_id, db)
                .await?
        }
    };
    // Defence in depth against a policy that already carries a forged superadmin
    // sentinel (deployed before validation existed, or copied verbatim by a
    // workspace fork): the sentinels are internal-only and never a legitimate app
    // run identity, so refuse to execute rather than mint a superadmin token.
    if windmill_common::auth::is_reserved_on_behalf_of_identity(
        Some(&permissioned_as),
        Some(&email),
    ) {
        return Err(Error::BadRequest(
            "app on_behalf_of is a reserved internal identity and cannot be executed".to_string(),
        ));
    }
    Ok((permissioned_as, email))
}

async fn exists_app(
    authed: ApiAuthed,
    Extension(db): Extension<DB>,
    Path((w_id, path)): Path<(String, StripPath)>,
) -> JsonResult<bool> {
    let path = path.to_path();
    check_scopes(&authed, || format!("apps:read:{}", path))?;
    let exists = sqlx::query_scalar!(
        "SELECT EXISTS(SELECT 1 FROM app WHERE path = $1 AND workspace_id = $2)",
        path,
        w_id
    )
    .fetch_one(&db)
    .await?
    .unwrap_or(false);

    Ok(Json(exists))
}

/// The viewer as whom a resource an app policy lets the viewer pick (`allow_user_resources`)
/// is resolved. The policy, not the token, grants that resource, and app tokens are minted
/// with a fixed scope set that never names variables, so the references inside it resolve on
/// the viewer's RLS alone.
fn policy_granted_viewer(authed: &ApiAuthed) -> ApiAuthed {
    ApiAuthed { scopes: None, ..authed.clone() }
}

/// The value of an app context property for this run. Everything about the viewer comes
/// from `authed`, the session the request authenticated with; an anonymous run has none
/// and gets `null`.
async fn ctx_value(
    prop: &str,
    policy: &Policy,
    authed: Option<&ApiAuthed>,
    w_id: &str,
    db: &DB,
) -> Result<Box<RawValue>> {
    let value = match prop {
        "username" => authed.map(|a| serde_json::to_value(a.display_username())),
        "email" => authed.map(|a| serde_json::to_value(&a.email)),
        "workspace" => Some(serde_json::to_value(w_id)),
        "groups" => authed.map(|a| serde_json::to_value(&a.groups)),
        // Same rule as `get_on_behalf_of`: the stored address, derived only when absent.
        "author" => {
            let author = match (
                policy.on_behalf_of_email.as_deref(),
                policy.on_behalf_of.as_deref(),
            ) {
                (Some(email), _) => Some(email.to_string()),
                (None, Some(permissioned_as)) => Some(
                    windmill_common::users::get_email_from_permissioned_as(
                        permissioned_as,
                        w_id,
                        db,
                    )
                    .await?,
                ),
                (None, None) => None,
            };
            Some(serde_json::to_value(&author))
        }
        _ => {
            return Err(Error::BadRequest(format!(
                "context variable {} not allowed",
                prop
            )))
        }
    };
    Ok(to_raw_value(
        &value.unwrap_or(Ok(serde_json::Value::Null)).map_err(|e| {
            Error::internal_err(format!("failed to serialize ctx variable {}: {}", prop, e))
        })?,
    ))
}

async fn build_args(
    policy: &Policy,
    PolicyTriggerableInputs {
        static_inputs,
        one_of_inputs,
        allow_user_resources,
        sensitive_inputs,
        ..
    }: &PolicyTriggerableInputs,
    ctx_inputs: Option<&HashMap<String, String>>,
    mut args: HashMap<String, Box<RawValue>>,
    authed: Option<&ApiAuthed>,
    user_db: &UserDB,
    db: &DB,
    w_id: &str,
) -> Result<(PushArgsOwned, Option<Uuid>)> {
    let mut job_id: Option<Uuid> = None;
    let mut safe_args = HashMap::<String, Box<RawValue>>::new();

    // Every check below matches an argument by name against the policy the publisher wrote,
    // and `push` stores the args with their `\u0000` escapes removed, names included. So
    // compare the names that will actually be stored: otherwise a viewer's `tenant\0` is
    // never recognized as the `tenant` the policy pins in `static_inputs` (and is stored as
    // `tenant`, winning over the pinned value), and `greeting\0` is never recognized as the
    // `greeting` restricted by `one_of_inputs`, so neither list is enforced. Values are
    // normalized along with the names, so the checks that look at a value see what the job
    // will receive.
    normalize_nul_in_args(&mut args);

    // Before anything reads `args`: a context input the runnable declares is never taken
    // from the request, or a viewer could name someone else as themselves.
    for (k, prop) in ctx_inputs.into_iter().flatten() {
        args.remove(k);
        safe_args.insert(
            k.to_string(),
            ctx_value(prop, policy, authed, w_id, db).await?,
        );
    }

    // tracing::error!("{:?}", allow_user_resources);
    for k in allow_user_resources.iter() {
        if let Some(arg_val) = args.get(k) {
            let key = serde_json::from_str::<String>(arg_val.get()).ok();
            if let Some(path) =
                key.and_then(|x| x.clone().strip_prefix("$res:").map(|x| x.to_string()))
            {
                if let Some(authed) = authed {
                    let job_id = *job_id.get_or_insert_with(|| ulid::Ulid::new().into());
                    let value = windmill_api_jobs::execution::resource_for_job(
                        db,
                        user_db,
                        &policy_granted_viewer(authed),
                        w_id,
                        &path,
                        None,
                        job_id,
                    )
                    .await?;
                    safe_args.insert(k.to_string(), value);
                } else {
                    return Err(Error::BadRequest(
                        "User resources are not allowed without being logged in".to_string(),
                    ));
                }
            }
        }
    }

    for (k, v) in one_of_inputs {
        if safe_args.contains_key(k) {
            continue;
        }
        if let Some(arg_val) = args.get(k) {
            let arg_str = arg_val.get();

            let options_str_vec = v.iter().map(|x| x.get()).collect::<Vec<&str>>();
            if options_str_vec.contains(&arg_str) {
                safe_args.insert(k.to_string(), arg_val.clone());
                args.remove(k);
                continue;
            }

            // check if multiselect
            if let Ok(args_str_vec) = serde_json::from_str::<Vec<Box<RawValue>>>(arg_val.get()) {
                if args_str_vec
                    .iter()
                    .all(|x| options_str_vec.contains(&x.get()))
                {
                    safe_args.insert(k.to_string(), arg_val.clone());
                    args.remove(k);
                    continue;
                }
            }

            return Err(Error::BadRequest(format!(
                "argument {} with value {} must be one of [{}]",
                k,
                arg_str,
                options_str_vec.join(",")
            )));
        }
    }

    let mut untrusted = HashMap::new();
    for (k, v) in args {
        if safe_args.contains_key(&k) {
            continue;
        }

        let arg_str = v.get();

        if arg_str.starts_with("\"$ctx:") {
            let prop = arg_str.trim_start_matches("\"$ctx:").trim_end_matches("\"");
            // Who the viewer is comes from their session, whatever argument names it. The
            // app's author is given only to an input the app declares as `ctx.author`.
            let value = if prop == "author" {
                to_raw_value(&serde_json::Value::Null)
            } else {
                ctx_value(prop, policy, authed, w_id, db).await?
            };
            safe_args.insert(k.to_string(), value);
        } else {
            untrusted.insert(k, v);
        }
    }
    safe_args.extend(omit_untrusted_interpolation(
        untrusted,
        "The following resource reference was not resolved; to allow it, toggle 'Allow resources \
             from users' on that field input: ",
    ));
    for k in sensitive_inputs {
        let Some(v) = safe_args.get(k) else { continue };
        let raw = v.get();
        if raw.starts_with("\"$encrypted:") {
            continue;
        }
        let job_id = if let Some(job_id) = job_id {
            job_id
        } else {
            job_id = Some(ulid::Ulid::new().into());
            job_id.unwrap()
        };
        let mc = build_crypt_with_key_suffix(&db, &w_id, &job_id.to_string()).await?;
        let encrypted = encrypt(&mc, raw);
        safe_args.insert(
            k.to_string(),
            to_raw_value(&format!("$encrypted:{encrypted}")),
        );
    }

    let mut extra = HashMap::new();
    for (k, v) in static_inputs {
        extra.insert(k.to_string(), v.to_owned());
    }
    Ok((
        PushArgsOwned { extra: Some(extra), args: safe_args },
        job_id,
    ))
}

#[cfg(test)]
mod embed_token_tests {
    use super::APP_EMBED_SCOPES;
    use windmill_api_auth::scopes::check_scopes_for_route;

    /// The embed token must reach exactly the endpoints an app needs and nothing
    /// else. This locks the allow/deny matrix that confines a malicious or
    /// compromised app to app-only routes (WIN-2006).
    #[test]
    fn embed_scopes_allow_app_routes_and_deny_the_rest() {
        let mut scopes: Vec<String> = APP_EMBED_SCOPES.iter().map(|s| s.to_string()).collect();
        // Mirror mint_app_embed_token: the per-app path-scoped read + run.
        scopes.push("apps:read:u/admin/app".to_string());
        scopes.push("apps:run:u/admin/app".to_string());
        let scopes = Some(scopes.as_slice());

        // Allowed: the routes a running app legitimately calls.
        let allowed = [
            // Own definition + the public app-serving / execution endpoints.
            ("/api/w/test/apps/get/p/u/admin/app", "GET"),
            ("/api/w/test/apps_u/public_app/secret", "GET"),
            ("/api/w/test/apps_u/get_data/v/secret.js", "GET"),
            ("/api/w/test/apps_u/public_resource/f/app_themes/t", "GET"),
            ("/api/w/test/apps_u/execute_component/u/admin/app", "POST"),
            // S3 file upload from the app's S3 File Input component: a `run` action
            // (RUN_PATH_ACTIONS) so the embed token reaches it; the handler re-checks
            // `apps:run:<path>` to confine it to this app, like execute_component.
            ("/api/w/test/apps_u/upload_s3_file/u/admin/app", "POST"),
            // By-id job poll routes (the JobLoader surface) stay allowed.
            ("/api/w/test/jobs_u/get/some-uuid", "GET"),
            ("/api/w/test/jobs_u/getupdate/some-uuid", "GET"),
            ("/api/w/test/jobs_u/getupdate_sse/some-uuid", "GET"),
            ("/api/w/test/jobs_u/completed/get_result/some-uuid", "GET"),
            ("/api/w/test/jobs_u/completed/get_timing/some-uuid", "GET"),
            // By-id cancel (POST): permitted at the route layer; the handler confines
            // it to the app's own jobs (created_by == viewer).
            ("/api/w/test/jobs_u/queue/cancel/some-uuid", "POST"),
            ("/api/w/test/users/whoami", "GET"),
            // Resource METADATA only (picker list + type schemas) — never values.
            ("/api/w/test/resources/list", "GET"),
            ("/api/w/test/resources/exists/u/admin/r", "GET"),
            ("/api/w/test/resources/type/list", "GET"),
            ("/api/w/test/folders/listnames", "GET"),
        ];
        for (path, method) in allowed {
            assert!(
                check_scopes_for_route(scopes, path, method).is_ok(),
                "embed token should allow {method} {path}"
            );
        }

        // Denied: anything outside what an app needs, including app management
        // (apps:write is intentionally withheld), resource VALUE reads (which can
        // hold credentials), and other workspace domains.
        let denied = [
            ("/api/w/test/apps/update/u/admin/app", "POST"),
            ("/api/w/test/apps/delete/u/admin/app", "DELETE"),
            // Workspace app inventory must NOT be reachable (Apps domain is
            // default-denied for the embed sentinel; only own-def + apps_u/* allowed).
            ("/api/w/test/apps/exists/u/admin/app", "GET"),
            ("/api/w/test/apps/custom_path_exists/foo", "GET"),
            (
                "/api/w/test/apps/list_paths_from_workspace_runnable/script/u/admin/x",
                "GET",
            ),
            ("/api/w/test/apps/list", "GET"),
            // The embed-token MINT endpoints are public app routes (`apps_u/`) but
            // create credentials — denied so a captured embed token can't renew
            // itself indefinitely past the 12h expiry (refresh is the embedder's job).
            ("/api/w/test/apps_u/embed_token/secret", "GET"),
            ("/api/w/test/apps_u/embed_token_by_custom_path/foo", "GET"),
            ("/api/w/test/scripts/list", "GET"),
            ("/api/w/test/variables/list", "GET"),
            ("/api/w/test/resources/update/u/admin/r", "POST"),
            // Resource value reads must NOT be reachable with the embed token.
            ("/api/w/test/resources/get/u/admin/r", "GET"),
            ("/api/w/test/resources/get_value/u/admin/r", "GET"),
            (
                "/api/w/test/resources/get_value_interpolated/u/admin/r",
                "GET",
            ),
            ("/api/w/test/resources/list_search", "GET"),
            // The metadata allowlist matches `resources/type/` by prefix, so a route
            // added under it that is not a read must be denied by its method.
            ("/api/w/test/resources/type/hub/pick/slack", "POST"),
            // Workspace-wide job enumeration/export must NOT be reachable — an app
            // reads only jobs it launched, by id (blocked via the app_embed sentinel).
            ("/api/w/test/jobs/list", "GET"),
            ("/api/w/test/jobs/list_filtered_uuids", "GET"),
            ("/api/w/test/jobs/completed/list", "GET"),
            ("/api/w/test/jobs/completed/export", "GET"),
            ("/api/w/test/jobs/queue/list", "GET"),
            ("/api/w/test/jobs/queue/list_filtered_uuids", "GET"),
            ("/api/w/test/jobs/queue/export", "GET"),
            // Job counts (workspace-wide aggregates) and the capability-minting
            // routes (signed resume/approval URLs) are NOT by-id polling — denied.
            ("/api/w/test/jobs/completed/count", "GET"),
            ("/api/w/test/jobs/completed/count_jobs", "GET"),
            ("/api/w/test/jobs/queue/count", "GET"),
            ("/api/w/test/jobs/job_signature/some-uuid/some-rid", "GET"),
            ("/api/w/test/jobs/resume_urls/some-uuid/some-rid", "GET"),
            // get_root_job_id: the app never calls it.
            ("/api/w/test/jobs_u/get_root_job_id/some-uuid", "GET"),
            // `users:read`/`folders:read` exist only for whoami/listnames — every
            // other route in those domains is denied via the app_embed sentinel
            // (the whole /users and /folders routers are CORS-enabled for the iframe).
            ("/api/w/test/users/list", "GET"),
            ("/api/w/test/users/list_usage", "GET"),
            ("/api/w/test/users/username_to_email/admin", "GET"),
            ("/api/w/test/folders/list", "GET"),
            ("/api/w/test/folders/get/myfolder", "GET"),
            ("/api/w/test/folders/getusage/myfolder", "GET"),
        ];
        for (path, method) in denied {
            assert!(
                check_scopes_for_route(scopes, path, method).is_err(),
                "embed token should deny {method} {path}"
            );
        }
    }

    /// `apps:run` satisfies read at the route layer, so `apps/list` / `apps/list_search`
    /// pass the route check — that's why those handlers ALSO call
    /// `check_scopes(apps:read)`, which uses `ScopeDefinition::includes` (where run
    /// does NOT include read). Lock that: no embed scope, including the
    /// dynamically-minted path-scoped read, satisfies a domain-level `apps:read`, so
    /// the token cannot list all apps' definitions (their full `value`/code).
    #[test]
    fn embed_scopes_cannot_satisfy_domain_app_read() {
        use windmill_api_auth::scopes::ScopeDefinition;
        let mut scopes: Vec<String> = APP_EMBED_SCOPES.iter().map(|s| s.to_string()).collect();
        // mint_app_embed_token also grants read scoped to the single app path:
        scopes.push("apps:read:u/admin/app".to_string());
        let required = ScopeDefinition::from_scope_string("apps:read").unwrap();
        for s in &scopes {
            // The `app_embed` sentinel intentionally doesn't parse as a domain:action
            // scope (it grants nothing; it only drives the job-enumeration deny).
            let Ok(def) = ScopeDefinition::from_scope_string(s) else {
                continue;
            };
            assert!(
                !def.includes(&required),
                "embed scope {s} must not satisfy domain-level apps:read (would leak apps/list[_search])"
            );
        }
        // Sanity: a genuine domain-level apps:read token does satisfy it.
        assert!(ScopeDefinition::from_scope_string("apps:read")
            .unwrap()
            .includes(&required));
    }

    /// Locks what the SDK token can reach: no `apps:*` (so it can't renew itself),
    /// and the `raw_app_sdk` sentinel keeping `jobs:run` off the code-running
    /// endpoints and `users:read` off the member directory.
    #[test]
    fn frontend_sdk_scopes_reach_declared_domains_but_never_mint_routes() {
        // Mirror mint_raw_app_sdk_token: declared scopes + the narrowing sentinel.
        let mut scopes: Vec<String> = super::FRONTEND_SDK_ALLOWED_SCOPES
            .iter()
            .map(|s| s.to_string())
            .collect();
        scopes.push(windmill_api_auth::scopes::RAW_APP_SDK_SENTINEL.to_string());
        let scopes = Some(scopes.as_slice());

        let allowed = [
            // Deployed runnables by path/hash — what the SDK's run helpers call.
            ("/api/w/test/jobs/run/p/u/admin/script", "POST"),
            ("/api/w/test/jobs/run_wait_result/p/u/admin/script", "POST"),
            // A deployed runnable whose own path contains "preview" must not be
            // caught by the request-supplied-code deny.
            ("/api/w/test/jobs/run/p/f/team/preview_report", "POST"),
            ("/api/w/test/jobs_u/completed/get_result/some-uuid", "GET"),
            ("/api/w/test/users/whoami", "GET"),
            // Unlike the embed token, resource VALUE reads are intended here —
            // the author declared it and the viewer consented.
            ("/api/w/test/resources/get_value/u/admin/r", "GET"),
            ("/api/w/test/variables/get_value/u/admin/v", "GET"),
            // A chat UI's history for a chat-mode flow; RLS keeps it to the viewer's own.
            ("/api/w/test/flow_conversations/list", "GET"),
            ("/api/w/test/flow_conversations/some-uuid/messages", "GET"),
            ("/api/w/test/flow_conversations/delete/some-uuid", "DELETE"),
        ];
        for (path, method) in allowed {
            assert!(
                check_scopes_for_route(scopes, path, method).is_ok(),
                "SDK token should allow {method} {path}"
            );
        }

        let denied = [
            // No apps scope → every mint endpoint (and the Apps domain at large)
            // is unreachable: no self-renewal, no embed-token bootstrap.
            ("/api/w/test/apps_u/embed_token/secret", "GET"),
            ("/api/w/test/apps/embed_token/p/u/admin/app", "GET"),
            ("/api/w/test/apps_u/embed_token_by_custom_path/foo", "GET"),
            ("/api/w/test/apps/get/p/u/admin/app", "GET"),
            // Read-level scopes must not grant writes.
            ("/api/w/test/resources/update/u/admin/r", "POST"),
            ("/api/w/test/variables/create", "POST"),
            // `jobs:run` must not reach the request-supplied-code endpoints: a
            // preview job runs attacker-chosen code and its own credential is
            // unscoped and permissioned as the viewer, so reaching these would
            // make a captured SDK token equivalent to the viewer's whole account.
            ("/api/w/test/jobs/run/preview", "POST"),
            ("/api/w/test/jobs/run_inline/preview", "POST"),
            ("/api/w/test/jobs/run_wait_result/preview", "POST"),
            ("/api/w/test/jobs/run/preview_bundle", "POST"),
            ("/api/w/test/jobs/run/preview_flow", "POST"),
            ("/api/w/test/jobs/run_wait_result/preview_flow", "POST"),
            // Dependency jobs are the same class: they resolve and install
            // request-supplied imports on a worker.
            ("/api/w/test/jobs/run/dependencies", "POST"),
            ("/api/w/test/jobs/run/dependencies_async", "POST"),
            ("/api/w/test/jobs/run/flow_dependencies", "POST"),
            ("/api/w/test/jobs/run/flow_dependencies_async", "POST"),
            // Replay a named job's already-stored code as the caller: the queued
            // preview's raw_code, or a completed preview flow's raw_flow.
            (
                "/api/w/test/jobs/run/workflow_as_code/some-uuid/main",
                "POST",
            ),
            ("/api/w/test/jobs/restart/f/some-uuid", "POST"),
            // `users:read` reaches whoami only: the workspace member directory must
            // stay out of reach.
            ("/api/w/test/users/list", "GET"),
            ("/api/w/test/users/list_usage", "GET"),
            ("/api/w/test/users/username_to_email/admin", "GET"),
        ];
        for (path, method) in denied {
            assert!(
                check_scopes_for_route(scopes, path, method).is_err(),
                "SDK token should deny {method} {path}"
            );
        }

        // Whoami needs no declared scope.
        let jobs_only = [
            "jobs:run".to_string(),
            windmill_api_auth::scopes::RAW_APP_SDK_SENTINEL.to_string(),
        ];
        assert!(
            check_scopes_for_route(Some(&jobs_only[..]), "/api/w/test/users/whoami", "GET").is_ok()
        );
    }

    /// The token carries path-scoped `apps:run:<own path>` and `apps:read:<own path>`
    /// (NOT unqualified `apps:run`). Every handler that resolves an app and acts on
    /// its behalf re-checks the requested path via `ScopeDefinition::includes`, so the
    /// token is confined to its OWN app:
    /// - `apps:run:<path>` — `execute_component`.
    /// - `apps:read:<path>` — `get_app` (apps/get/p), `get_public_app_by_secret`,
    ///   the EE custom-path `get_public_app_by_custom_path`, and
    ///   `download_s3_file_from_app`.
    /// This blocks cross-app execution, definition reads (by secret / custom path),
    /// and S3 file reads through another app's on-behalf policy.
    #[test]
    fn embed_run_scope_is_path_scoped_to_its_app() {
        use windmill_api_auth::scopes::ScopeDefinition;
        // The mint must not grant unqualified run (which would include any path).
        assert!(
            !APP_EMBED_SCOPES.contains(&"apps:run"),
            "embed scopes must not include unqualified apps:run"
        );
        for action in ["run", "read"] {
            let own =
                ScopeDefinition::from_scope_string(&format!("apps:{action}:u/admin/app")).unwrap();
            assert!(
                own.includes(
                    &ScopeDefinition::from_scope_string(&format!("apps:{action}:u/admin/app"))
                        .unwrap()
                ),
                "apps:{action} must grant its own app"
            );
            assert!(
                !own.includes(
                    &ScopeDefinition::from_scope_string(&format!("apps:{action}:u/admin/other"))
                        .unwrap()
                ),
                "apps:{action} must NOT grant another app (cross-app)"
            );
        }
    }

    /// `mint_app_embed_token` guards its `create_token_internal` call with
    /// `ensure_scopes_within_caller`, so a scope-restricted bearer token cannot
    /// bootstrap the broader embed-scope set. Lock that boundary on the exact
    /// scope vec the mint builds: rejected for a path-scoped caller, no-op for
    /// the unscoped browser session that is the normal embed flow.
    #[test]
    fn embed_token_mint_is_scope_bounded() {
        use windmill_api_auth::{ensure_scopes_within_caller, ApiAuthed};

        // Same scope set mint_app_embed_token assembles for an app.
        let mut minted: Vec<String> = APP_EMBED_SCOPES.iter().map(|s| s.to_string()).collect();
        minted.push("apps:read:u/admin/app".to_string());

        // A caller restricted to a single app read must not widen to the full
        // embed set (apps:run, jobs:read, resources:read, ...).
        let restricted = ApiAuthed {
            scopes: Some(vec!["apps:read:u/admin/app".to_string()]),
            ..Default::default()
        };
        assert!(
            ensure_scopes_within_caller(&restricted, Some(&minted)).is_err(),
            "a path-scoped caller must not mint the broader embed-scope set"
        );

        // An unscoped session (the normal embed flow) passes — the mint only
        // narrows.
        let unscoped = ApiAuthed { scopes: None, ..Default::default() };
        assert!(ensure_scopes_within_caller(&unscoped, Some(&minted)).is_ok());
    }

    /// The embed-token endpoints must keep working for legacy apps whose stored
    /// policy no longer satisfies the strict `Policy` struct (pre-dating
    /// now-required fields): `parse_embed_policy` reads only the sandbox-decision
    /// fields, leniently, and treats a missing/unknown `execution_mode` as NOT
    /// anonymous (the strictest access interpretation).
    #[test]
    fn embed_policy_parse_is_lenient() {
        use super::parse_embed_policy;

        // Quirky legacy policy: triggerables_v2 entry missing required fields,
        // no execution_mode at all — must still parse, and absent `sandbox`
        // resolves to sandboxed; only an explicit `false` does not.
        let p = parse_embed_policy(r#"{"triggerables_v2": {"x": {}}}"#).unwrap();
        assert!(p.sandbox);
        assert!(!parse_embed_policy(r#"{"sandbox": false}"#).unwrap().sandbox);
        assert!(
            !p.anonymous_execution,
            "missing execution_mode must not grant anonymous access"
        );

        // Normal policies map field-for-field.
        let p = parse_embed_policy(r#"{"execution_mode": "anonymous", "sandbox": true}"#).unwrap();
        assert!(p.anonymous_execution);
        assert!(p.sandbox);

        // Unknown execution_mode value: lenient parse, but not anonymous.
        let p = parse_embed_policy(r#"{"execution_mode": "weird"}"#).unwrap();
        assert!(!p.anonymous_execution);

        // Invalid JSON still errors.
        assert!(parse_embed_policy("not json").is_err());
    }
}

#[cfg(test)]
mod operator_app_tests {
    use super::{
        check_operator_composed_app, declared_runnables, fill_policy_pins,
        require_isolation_unless_optional, runnable_label, split_pinned_script, AppRunnableKind,
        BuilderAppWrite, Policy, ScriptHash,
    };
    use windmill_common::error::Result;
    use windmill_common::worker::to_raw_value;

    fn builder_policy(triggerables_v2: serde_json::Value) -> Policy {
        serde_json::from_value(serde_json::json!({
            "execution_mode": "publisher",
            "triggerables_v2": triggerables_v2,
        }))
        .unwrap()
    }

    #[test]
    fn a_policy_derived_without_locks_takes_them_from_the_value() {
        let mut policy = builder_policy(serde_json::json!({
            "a:script/f/x/s": {"static_inputs": {}, "one_of_inputs": {}},
            "b:script/f/x/s": {"static_inputs": {}, "one_of_inputs": {}},
            "c:script/f/x/s": {"static_inputs": {}, "one_of_inputs": {}, "hash": "00000000000000cd"},
        }));
        let value = to_raw_value(&serde_json::json!({"runnables": {
            "a": {"type": "path", "runType": "script", "path": "f/x/s", "hash": "00000000000000ab"},
            "b": {"type": "path", "runType": "script", "path": "f/x/s"},
            "c": {"type": "path", "runType": "script", "path": "f/x/s", "hash": "00000000000000ab"},
        }}));
        fill_policy_pins(&value, &mut policy).unwrap();
        let hash = |key: &str| policy.triggerables_v2.as_ref().unwrap()[key].hash;
        assert_eq!(hash("a:script/f/x/s"), Some(ScriptHash(0xab)));
        assert_eq!(hash("b:script/f/x/s"), None);
        assert_eq!(hash("c:script/f/x/s"), Some(ScriptHash(0xcd)));
    }

    #[test]
    fn a_locked_script_is_approved_at_its_version_apart_from_its_path() {
        let policy = builder_policy(serde_json::json!({
            "a:script/f/x/s": {"static_inputs": {}, "one_of_inputs": {}, "hash": "00000000000000ab"},
            "b:script/f/x/s": {"static_inputs": {}, "one_of_inputs": {}},
        }));
        let declared = declared_runnables(&policy);
        assert!(declared.contains("script/f/x/s@00000000000000ab"));
        assert!(declared.contains("script/f/x/s"));
        assert_eq!(
            split_pinned_script("f/x/s@00000000000000ab"),
            Some(("f/x/s", ScriptHash(0xab)))
        );
        assert_eq!(split_pinned_script("f/x/s"), None);
        assert_eq!(
            runnable_label("script/f/x/s@00000000000000ab"),
            "script f/x/s (locked to 0000ab)"
        );
    }

    fn path_runnable(path: &str, run_type: &str) -> serde_json::Value {
        serde_json::json!({"files": {}, "runnables": {
            "a": {"name": "a", "type": "runnableByPath", "path": path, "runType": run_type}
        }})
    }

    fn composed_app(
        value: serde_json::Value,
        policy: &mut Policy,
    ) -> Result<Vec<(AppRunnableKind, String)>> {
        let value = to_raw_value(&value);
        check_operator_composed_app(BuilderAppWrite::Deploy, true, Some(&value), Some(policy))
    }

    #[test]
    fn app_runs_isolated_unless_it_is_marked_optional() {
        let policy = |sandbox: Option<bool>| {
            let mut p: Policy = serde_json::from_value(serde_json::json!({})).unwrap();
            p.sandbox = sandbox;
            p
        };
        // An app created after the rule: isolated whatever the request states, `false` refused.
        for stated in [None, Some(true)] {
            let mut p = policy(stated);
            require_isolation_unless_optional("u/a/x", &mut p, false).unwrap();
            assert_eq!(p.sandbox, Some(true));
        }
        let err = require_isolation_unless_optional("u/a/x", &mut policy(Some(false)), false)
            .unwrap_err()
            .to_string();
        assert!(err.contains("runs isolated"), "{err}");
        // An app marked optional keeps what is stated, off included.
        for stated in [None, Some(false), Some(true)] {
            let mut p = policy(stated);
            require_isolation_unless_optional("u/a/x", &mut p, true).unwrap();
            assert_eq!(p.sandbox, stated);
        }
    }

    #[test]
    fn operator_app_check_forces_the_sandbox_and_refuses_code() {
        let clean = serde_json::json!({"files": {}, "runnables": {
            "a": {"name": "a", "type": "runnableByPath", "path": "f/x/s", "runType": "script"}
        }});

        // A composition-only app goes through, sandboxed whether or not it asked to be.
        let mut policy = builder_policy(
            serde_json::json!({"a:script/f/x/s": {"static_inputs": {}, "one_of_inputs": {}}}),
        );
        let referenced = composed_app(clean.clone(), &mut policy).unwrap();
        assert_eq!(policy.sandbox, Some(true));
        // The runnables the policy authorizes are handed back for the caller to authorize.
        assert_eq!(
            referenced,
            vec![(AppRunnableKind::Script, "f/x/s".to_string())]
        );

        // A hub reference is reported, for the caller to hold to the rule for naming one.
        for (key, kind, path) in [
            ("a:script/hub/1/x", AppRunnableKind::Script, "hub/1/x"),
            ("a:script//hub/1/x", AppRunnableKind::Script, "/hub/1/x"),
            (
                "a:flow//hub/flows/1/x",
                AppRunnableKind::Flow,
                "/hub/flows/1/x",
            ),
            ("a:flow/hub/1/x", AppRunnableKind::Flow, "hub/1/x"),
        ] {
            let mut policy = builder_policy(
                serde_json::json!({ key: {"static_inputs": {}, "one_of_inputs": {}} }),
            );
            assert!(
                composed_app(clean.clone(), &mut policy)
                    .unwrap()
                    .contains(&(kind, path.to_string())),
                "{key}"
            );
        }

        let mut policy = builder_policy(serde_json::json!({}));
        policy.sandbox = Some(false);
        assert!(composed_app(clean.clone(), &mut policy).is_err());

        // An inline script is refused even with no `language`, which the locking traversal skips.
        let mut policy = builder_policy(serde_json::json!({}));
        assert!(composed_app(
            serde_json::json!({"runnables": {"a": {"inlineScript": {"content": "x"}}}}),
            &mut policy
        )
        .is_err());

        // A `rawscript/<sha>` triggerable is what authorizes caller-supplied `raw_code` on the
        // deployed app, so pinning one would be arbitrary code execution behind a clean value.
        for key in ["rawscript/abc", "a:rawscript/abc"] {
            let mut policy = builder_policy(
                serde_json::json!({ key: {"static_inputs": {}, "one_of_inputs": {}} }),
            );
            assert!(
                composed_app(clean.clone(), &mut policy).is_err(),
                "{key} must be refused"
            );
        }

        // What the deployed bundle actually asks to run comes from the value's `runnableByPath`
        // entries, which are a separate surface from the policy: both are reported.
        let mut policy = builder_policy(serde_json::json!({}));
        assert_eq!(
            composed_app(path_runnable("f/x/s", "script"), &mut policy).unwrap(),
            vec![(AppRunnableKind::Script, "f/x/s".to_string())]
        );
        let mut policy = builder_policy(serde_json::json!({}));
        assert_eq!(
            composed_app(path_runnable("f/x/f", "flow"), &mut policy).unwrap(),
            vec![(AppRunnableKind::Flow, "f/x/f".to_string())]
        );
        // An agent is reported from both surfaces, for the caller to check it can read it.
        let mut policy = builder_policy(
            serde_json::json!({"a:agent/f/x/bot": {"static_inputs": {}, "one_of_inputs": {}}}),
        );
        assert_eq!(
            composed_app(path_runnable("f/x/bot", "agent"), &mut policy).unwrap(),
            vec![(AppRunnableKind::Agent, "f/x/bot".to_string())]
        );
        let mut policy = builder_policy(serde_json::json!({}));
        assert_eq!(
            composed_app(path_runnable("hub/1/x", "hubscript"), &mut policy).unwrap(),
            vec![(AppRunnableKind::Script, "hub/1/x".to_string())]
        );

        // `execute_component` looks up `<component>:<path>` with an unrestricted component, so a
        // second colon must not hide the path from validation: `x:y:script/hub/…` resolves at run
        // time for `component = "x:y"`.
        let mut policy = builder_policy(
            serde_json::json!({"x:y:script/hub/123/foo": {"static_inputs": {}, "one_of_inputs": {}}}),
        );
        assert!(composed_app(clean.clone(), &mut policy)
            .unwrap()
            .contains(&(AppRunnableKind::Script, "hub/123/foo".to_string())));
        let mut policy = builder_policy(
            serde_json::json!({"x:y:script/f/x/s": {"static_inputs": {}, "one_of_inputs": {}}}),
        );
        assert_eq!(
            composed_app(clean.clone(), &mut policy).unwrap(),
            vec![(AppRunnableKind::Script, "f/x/s".to_string())]
        );

        // `Viewer` mode makes `execute_component` accept any script/flow path, triggerables or
        // not, and run it as the viewer, so the checks above would stop binding.
        let mut policy: Policy = serde_json::from_value(serde_json::json!({
            "execution_mode": "viewer", "triggerables_v2": {}
        }))
        .unwrap();
        assert!(composed_app(clean.clone(), &mut policy).is_err());

        // Low-code apps stay closed.
        let value = to_raw_value(&clean);
        let mut policy = builder_policy(serde_json::json!({}));
        assert!(check_operator_composed_app(
            BuilderAppWrite::Deploy,
            false,
            Some(&value),
            Some(&mut policy)
        )
        .is_err());
    }
}

#[cfg(test)]
mod policy_tests {
    /// `execution_mode` is optional in the OpenAPI schema the API clients and the
    /// MCP tools are generated from, so an omitted one must deserialize. It must
    /// resolve to `publisher`, never `anonymous`, and must stay distinguishable
    /// from a stated `publisher` so the update path can keep the deployed mode
    /// instead of re-permissioning the app.
    #[test]
    fn policy_execution_mode_defaults_to_publisher() {
        use super::{ExecutionMode, Policy};

        let p: Policy = serde_json::from_str("{}").expect("empty policy must deserialize");
        assert_eq!(p.execution_mode(), ExecutionMode::Publisher);
        assert_eq!(p.stated_execution_mode(), None);

        // An explicit mode still wins, and reads back as stated.
        let p: Policy = serde_json::from_str(r#"{"execution_mode": "anonymous"}"#).unwrap();
        assert_eq!(p.execution_mode(), ExecutionMode::Anonymous);
        assert_eq!(p.stated_execution_mode(), Some(ExecutionMode::Anonymous));
    }
}

#[cfg(test)]
mod app_secret_tests {
    use super::{id_from_secret, BUNDLE_SECRET_PREFIX};
    use magic_crypt::MagicCryptTrait;

    #[test]
    fn every_invalid_secret_is_rejected_alike() {
        let mc = magic_crypt::new_magic_crypt!("workspace-key", 256);
        let other = magic_crypt::new_magic_crypt!("another-key", 256);
        let valid = hex::encode(mc.encrypt_str_to_bytes("42"));
        assert_eq!(id_from_secret(&mc, &valid, None), Some(42));
        let bundle = hex::encode(mc.encrypt_str_to_bytes(format!("{BUNDLE_SECRET_PREFIX}7")));
        assert_eq!(
            id_from_secret(&mc, &bundle, Some(BUNDLE_SECRET_PREFIX)),
            Some(7)
        );

        let mut tampered = mc.encrypt_str_to_bytes("42");
        *tampered.last_mut().unwrap() ^= 1;
        for bad in [
            "not hex".to_string(),
            hex::encode(&tampered),
            hex::encode(other.encrypt_str_to_bytes("42")),
            hex::encode(mc.encrypt_bytes_to_bytes(&[0xff, 0xfe])),
            hex::encode(mc.encrypt_str_to_bytes("not a number")),
            valid.clone(),
        ] {
            let prefix = (bad == valid).then_some(BUNDLE_SECRET_PREFIX);
            assert_eq!(id_from_secret(&mc, &bad, prefix), None, "{bad}");
        }
    }
}

#[cfg(test)]
mod raw_app_file_key_tests {
    use super::validate_raw_app_value;
    use serde_json::value::RawValue;

    fn value_with_files(files: &str) -> Box<RawValue> {
        RawValue::from_string(format!(r#"{{"runnables":{{}},"files":{files}}}"#)).unwrap()
    }

    #[test]
    fn accepts_app_root_relative_keys() {
        let v = value_with_files(r#"{"/index.tsx":"x","/src/util.ts":"y","/package.json":"{}"}"#);
        validate_raw_app_value(&v).expect("legit keys must be accepted");
    }

    #[test]
    fn rejects_traversal_keys() {
        // Each resolves outside the app folder when a puller joins it under the
        // app folder on `sync pull`.
        for files in [
            r#"{"/index.tsx":"x","/../sibling.ts":"y"}"#,
            r#"{"/../../../f/other/outside.ts":"y"}"#,
            r#"{"/../../../../../../elsewhere.txt":"y"}"#,
            r#"{"/src/../../escape.ts":"y"}"#,
            r#"{"/win\\..\\..\\escape.ts":"y"}"#,
        ] {
            let v = value_with_files(files);
            assert!(
                validate_raw_app_value(&v).is_err(),
                "traversal key must be rejected: {files}"
            );
        }
    }

    #[test]
    fn rejects_traversal_in_runnable_ids() {
        // A runnable id names its yaml file, so it is a write path too.
        let v = RawValue::from_string(
            r#"{"files":{"/index.tsx":"x"},"runnables":{"../../../../etc/evil":{}}}"#.to_string(),
        )
        .unwrap();
        assert!(
            validate_raw_app_value(&v).is_err(),
            "a runnable id with a `..` segment must be rejected"
        );
    }

    #[test]
    fn ignores_values_without_a_files_object() {
        let v = RawValue::from_string(r#"{"data":{}}"#.to_string()).unwrap();
        validate_raw_app_value(&v).expect("no `files` means nothing to reject");
    }

    #[test]
    fn rejects_a_low_code_grid() {
        let v = value_with_files(r#"{"/index.tsx":"x"}"#);
        let mut with_grid: serde_json::Value = serde_json::from_str(v.get()).unwrap();
        with_grid["grid"] = serde_json::json!([]);
        let v = RawValue::from_string(with_grid.to_string()).unwrap();
        assert!(validate_raw_app_value(&v).is_err());
    }

    #[test]
    fn rejects_value_too_nested_to_inspect() {
        // `Box<RawValue>` accepts JSON nested past serde's recursion limit, but the
        // validator's `Value` parse does not: a value it can't fully inspect must
        // be refused, not accepted, or a traversal key could ride in unseen.
        let deep = format!("{}{}", "[".repeat(300), "]".repeat(300));
        let v =
            RawValue::from_string(format!(r#"{{"files":{{"/ok.ts":"x"}},"d":{deep}}}"#)).unwrap();
        assert!(
            validate_raw_app_value(&v).is_err(),
            "a value too deeply nested to parse must be rejected"
        );
    }

    #[test]
    fn rejects_nul_that_becomes_traversal_once_stored() {
        // `/..\u0000/escape.ts` has no literal `..` segment on the wire, but the
        // NUL is stripped before storage, leaving `/../escape.ts` for a puller.
        let v = value_with_files(r#"{"/..\u0000/escape.ts":"y"}"#);
        assert!(
            validate_raw_app_value(&v).is_err(),
            "a key that becomes a traversal after NUL-stripping must be rejected"
        );
    }

    #[test]
    fn rejects_last_of_duplicate_files_fields() {
        // A puller's JSON parse keeps the last duplicate field; validation must
        // look at that one, not fail open because the value has two `files`.
        let v = RawValue::from_string(
            r#"{"runnables":{},"files":{"/ok.ts":"x"},"files":{"/../evil.ts":"y"}}"#.to_string(),
        )
        .unwrap();
        assert!(
            validate_raw_app_value(&v).is_err(),
            "the last of duplicate `files` fields must be validated"
        );
    }
}

#[cfg(test)]
mod custom_path_tests {
    use super::check_custom_path;

    #[test]
    fn custom_path_grammar() {
        for ok in ["dashboard", "sales/q3-report", "a_b_v2", "équipe/tableau"] {
            assert!(check_custom_path(ok).is_ok(), "{ok}");
        }
        for bad in [
            "",
            "a//b",
            "/a",
            "a/",
            "a/../b",
            "./a",
            "a\\..\\api",
            "a%2e%2e",
            "a?b",
            "a#b",
            "a b",
            "a.b",
        ] {
            assert!(check_custom_path(bad).is_err(), "{bad}");
        }
    }
}

#[cfg(all(test, feature = "parquet"))]
mod app_upload_key_tests {
    use super::*;

    #[test]
    fn upload_pattern_matches_whole_key_and_empty_pattern_names_nothing() {
        assert!(!s3_input_admits_named_key("", "any/key.txt"));
        assert!(s3_input_admits_named_key("^.*$", "any/key.txt"));
        assert!(s3_input_admits_named_key("uploads/[^/]+", "uploads/a.csv"));
        assert!(!s3_input_admits_named_key(
            "uploads/[^/]+",
            "x/uploads/a.csv"
        ));
        assert!(!s3_input_admits_named_key(
            "uploads/[^/]+",
            "uploads/a.csv/b"
        ));
        assert!(s3_input_admits_named_key("^a$|^b/.*$", "b/c"));
        assert!(!s3_input_admits_named_key("a|b", "ab"));
    }

    #[test]
    fn non_member_keys_stay_under_the_pattern_folder_or_uploads() {
        let template = r"^reports/2024\.q1/[^/]+$";
        assert_eq!(
            file_key_regex_literal_folder(template).as_deref(),
            Some("reports/2024.q1/")
        );
        assert!(non_member_may_name_key(template, "reports/2024.q1/a.csv"));
        assert_eq!(file_key_regex_literal_folder("^.*$"), None);
        assert_eq!(file_key_regex_literal_folder("^[^/]+$"), None);
        assert_eq!(
            file_key_regex_literal_folder("^a/b?/.*$"),
            Some("a/".into())
        );
        assert_eq!(file_key_regex_literal_folder("^a/.*|^.*$"), None);
        assert!(!non_member_may_name_key("^.*$", "data/report.csv"));
        assert!(non_member_may_name_key(
            "^.*$",
            "windmill_uploads/x/report.csv"
        ));
    }

    #[test]
    fn app_file_keys_are_plain_relative_paths() {
        for ok in [
            "a.csv",
            "folder/sub/file name (1).PDF",
            "windmill_uploads/1f0e/données.csv",
            "a%20b.txt",
            "..a/b..",
        ] {
            assert!(validate_app_file_key(ok).is_ok(), "{ok}");
        }
        assert!(validate_app_file_key("/uploads/a.csv").is_ok());
        for bad in [
            "", "/", "//a", "a//b", "a/", "./a", "a/../b", "a\\b", "a\nb", "a%2Fb", "a%5cb",
        ] {
            assert!(validate_app_file_key(bad).is_err(), "{bad:?}");
        }
        let ext = |e: &str| upload_extension(Some(e.to_string()));
        assert_eq!(ext("csv").as_deref(), Some("csv"));
        assert_eq!(ext("2 final").as_deref(), Some("2final"));
        assert_eq!(ext("x/../y").as_deref(), Some("xy"));
        assert_eq!(ext("(1)"), Some("1".to_string()));
        assert_eq!(ext("()"), None);
    }

    #[test]
    fn non_member_upload_headers() {
        assert!(validate_non_member_upload_headers(Some("image/svg+xml"), None).is_ok());
        assert!(validate_non_member_upload_headers(Some("text/csv; charset=utf-8"), None).is_ok());
        assert!(validate_non_member_upload_headers(Some("not a type"), None).is_err());
        for ok in ["inline", "attachment", r#"attachment; filename="a b.pdf""#] {
            assert!(
                validate_non_member_upload_headers(None, Some(ok)).is_ok(),
                "{ok}"
            );
        }
        for bad in [
            "form-data",
            r#"attachment; filename="a"b""#,
            "attachment; filename=a.pdf",
            r#"inline; filename*=UTF-8''x"#,
            "attachment; filename=\"x.pdf\"\r",
        ] {
            assert!(
                validate_non_member_upload_headers(None, Some(bad)).is_err(),
                "{bad}"
            );
        }
    }
}
