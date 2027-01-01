/*
 * Author: Ruben Fiszel
 * Copyright: Windmill Labs, Inc 2022
 * This file and its contents are licensed under the AGPLv3 License.
 * Please see the included NOTICE for copyright information and
 * LICENSE-AGPL for a copy of the license.
 */

use windmill_api_auth::{
    build_scope_path_predicate, check_scopes, maybe_refresh_folders, require_owner_of_path,
    ApiAuthed,
};
use windmill_common::db::{Authable, DB};
use windmill_common::workspaces::{check_deploy_rules, operator_can_draft, RuleCheckResult};

use crate::deploy_rules::check_runtime_write_deploy_rules;
use crate::secret_backend_ext::{
    check_external_ref, delete_secret_from_backend, get_secret_value, http_store_rename_error,
    is_external_ref_value, is_http_store_stored_value, is_vault_stored_value, parse_external_ref,
    rename_vault_secret, resolves_externally, store_managed_secret_value, store_secret_value,
};
use windmill_common::utils::{
    check_proper_path, escape_ilike_pattern, sanitize_db_error, BulkDeleteRequest,
};
use windmill_common::webhook::{WebhookMessage, WebhookShared};

use axum::{
    extract::{Extension, Path, Query},
    routing::{delete, get, post},
    Json, Router,
};
use base64::{engine::general_purpose::STANDARD, Engine as _};
use futures::future::try_join_all;
use hyper::StatusCode;
use serde_json::Value;

use windmill_audit::audit_oss::{audit_log, AuditAuthorable};
use windmill_audit::ActionKind;
use windmill_common::{
    db::{DbWithOptAuthed, UserDB},
    error::{Error, JsonResult, Result},
    scripts::ScriptHash,
    secret_backend::allowed_prefixes,
    user_drafts::{
        decrypt_draft_secret_value, delete_all_drafts_for_path, delete_own_draft_for_path,
        fetch_draft_only, fetch_draft_only_list_rows, maybe_overlay_draft, UserDraftItemKind,
        WithDraftOverlay, ENCRYPTED_DRAFT_PREFIX,
    },
    utils::{not_found_if_none, paginate, require_admin, Pagination, StripPath, WarnAfterExt},
    variables::{
        build_crypt, get_reserved_variables, ContextualVariable, CreateVariable, ListableVariable,
    },
    worker::CLOUD_HOSTED,
};

use crate::var_resource_cache::{
    auth_identity, cache_variable, get_cached_variable, CachedVariable,
};
use lazy_static::lazy_static;
use serde::Deserialize;
use sqlx::{Acquire, Postgres, Transaction};
use windmill_common::git_fork_access_oss::withheld_secret_error;
use windmill_common::variables::encrypt;
use windmill_git_sync::{handle_deployment_metadata, DeployedObject};

lazy_static! {
    pub static ref SECRET_SALT: Option<String> = std::env::var("SECRET_SALT").ok();
}

pub fn workspaced_service() -> Router {
    Router::new()
        .route("/list", get(list_variables))
        .route("/list_contextual", get(list_contextual_variables))
        .route("/get/{*path}", get(get_variable))
        .route("/get_value/{*path}", get(get_value))
        .route("/exists/{*path}", get(exists_variable))
        .route("/update/{*path}", post(update_variable))
        .route("/delete/{*path}", delete(delete_variable))
        .route("/delete_bulk", delete(delete_variables_bulk))
        .route("/create", post(create_variable))
        .route("/encrypt", post(encrypt_value))
        .route(
            "/external_secret_prefixes",
            get(list_external_secret_prefixes),
        )
}

async fn list_contextual_variables(
    Path(w_id): Path<String>,
    authed: ApiAuthed,
    Extension(db): Extension<DB>,
) -> JsonResult<Vec<ContextualVariable>> {
    // The list carries the workspace's environment variables with their values, which
    // belong to no single path.
    check_scopes(&authed, || "variables:read".to_string())?;
    let ApiAuthed { username, email, .. } = authed;
    Ok(Json(
        get_reserved_variables(
            &db.into(),
            &w_id,
            "q1A0qcPuO00yxioll7iph76N9CJDqn",
            &email,
            &username,
            "017e0ad5-f499-73b6-5488-92a61c5196dd",
            format!("u/{username}").as_str(),
            Some("u/user/script_path".to_string()),
            Some("017e0ad5-f499-73b6-5488-92a61c5196dd".to_string()),
            Some("u/user/encapsulating_flow_path".to_string()),
            Some("u/user/triggering_flow_path".to_string()),
            Some("c".to_string()),
            Some("017e0ad5-f499-73b6-5488-92a61c5196dd".to_string()),
            Some("017e0ad5-f499-73b6-5488-92a61c5196dd".to_string()),
            Some(chrono::offset::Utc::now()),
            Some(ScriptHash(1234567890)),
            None,
            None,
        )
        .await
        .to_vec(),
    ))
}

#[derive(Deserialize)]
struct ListVariableQuery {
    pub path_start: Option<String>,
    pub path: Option<String>,
    pub description: Option<String>,
    // filter by matching the non-encrypted value (for non-secrets only)
    pub value: Option<String>,
    pub broad_filter: Option<String>,
    pub label: Option<String>,
    /// When true, append per-user draft-only rows; picker callers leave it off
    /// to stay deployed-only. See list synthesis in scripts.rs.
    pub include_draft_only: Option<bool>,
}

/// The resource that owns the variable, as `resources::is_owned_linked_var` defines it: at the
/// variable's path, or at a prefix of it ending before a `_`, and referencing `$var:<path>`.
/// Candidates are matched by equality so the lookup stays on the primary key.
const LINKED_RESOURCE_JOIN: &str = "LATERAL (SELECT r.path FROM resource r \
     WHERE r.workspace_id = variable.workspace_id \
       AND (r.path = variable.path OR r.path = ANY(ARRAY( \
         SELECT left(variable.path, i - 1) FROM generate_series(2, length(variable.path)) i \
         WHERE substr(variable.path, i, 1) = '_'))) \
       AND strpos(r.value::text, to_jsonb('$var:' || variable.path)::text) > 0 \
     ORDER BY r.path = variable.path DESC, length(r.path) DESC LIMIT 1) linked";

async fn list_variables(
    authed: ApiAuthed,
    Extension(user_db): Extension<UserDB>,
    Extension(db): Extension<DB>,
    Path(w_id): Path<String>,
    Query(lq): Query<ListVariableQuery>,
    Query(pagination): Query<Pagination>,
) -> JsonResult<Vec<ListableVariable>> {
    use sql_builder::{bind::Bind, SqlBuilder};

    let (per_page, offset) = paginate(pagination);

    let mut sqlb = SqlBuilder::select_from("variable")
        .fields(&[
            "variable.workspace_id",
            "variable.path",
            // An `$external:` reference names where the secret lives, not the secret.
            "CASE WHEN is_secret IS TRUE AND variable.value NOT LIKE '$external:%' THEN null ELSE variable.value::text END as value",
            "is_secret",
            "variable.description",
            "variable.extra_perms",
            "account",
            "is_oauth",
            "(now() > account.expires_at) as is_expired",
            "account.refresh_error",
            "linked.path IS NOT NULL as is_linked",
            "linked.path as linked_resource",
            "account.refresh_token != '' as is_refreshed",
            "variable.expires_at",
            "variable.value_valid_until",
            "variable.labels",
            "folder_labels(variable.workspace_id, variable.path) as inherited_labels",
            "ws_specific.path IS NOT NULL as ws_specific",
            "variable.edited_at",
            "variable.edited_by",
        ])
        // Scalar EXISTS flags the authed user's per-user draft; see resources.rs.
        .field(
            &"EXISTS(SELECT 1 FROM draft WHERE draft.workspace_id = variable.workspace_id \
              AND draft.path = variable.path AND draft.typ = 'variable' \
              AND draft.email = ?) as is_draft"
                .bind(&authed.email),
        )
        .left()
        .join("account")
        .on("variable.account = account.id AND account.workspace_id = ?".bind(&w_id))
        .left()
        .join(LINKED_RESOURCE_JOIN)
        .on("true")
        .left()
        .join("ws_specific")
        .on("ws_specific.path = variable.path AND ws_specific.workspace_id = variable.workspace_id AND ws_specific.item_kind = 'variable'")
        .and_where("variable.workspace_id = ?".bind(&w_id))
        .and_where("variable.path NOT LIKE 'u/' || ? || '/secret_arg/%'".bind(&authed.username))
        .order_by("path", false)
        .limit(per_page)
        .offset(offset)
        .clone();

    if let Some(path_start) = &lq.path_start {
        sqlb.and_where_like_left("variable.path", path_start);
    }

    if let Some(path) = &lq.path {
        sqlb.and_where_eq("variable.path", "?".bind(path));
    }

    if let Some(description) = &lq.description {
        let pat = format!("%{}%", escape_ilike_pattern(description));
        sqlb.and_where("variable.description ILIKE ?".bind(&pat));
    }

    if let Some(value) = &lq.value {
        // Only filter on non-secret variables' value
        let pat = format!("%{}%", escape_ilike_pattern(value));
        sqlb.and_where("(is_secret = FALSE AND variable.value ILIKE ?)".bind(&pat));
    }

    if let Some(broad_filter) = &lq.broad_filter {
        let pat = format!("%{}%", escape_ilike_pattern(broad_filter));
        // `binds` fills every `?` in one pass; chained `bind`s would re-scan a `?` in the bound value
        sqlb.and_where(
            "(variable.path ILIKE ? OR variable.description ILIKE ? OR (is_secret = FALSE AND variable.value ILIKE ?))"
                .binds(&[&pat]),
        );
    }

    if let Some(label) = &lq.label {
        for l in label.split(',') {
            // `binds` fills every `?` in one pass; chained `bind`s would re-scan a `?` in the bound value
            sqlb.and_where(
                "(variable.labels @> ARRAY[?] OR folder_labels(variable.workspace_id, variable.path) @> ARRAY[?])"
                    .binds(&[&l.trim()]),
            );
        }
    }

    let sql = sqlb.sql().map_err(|e| Error::internal_err(e.to_string()))?;
    let mut tx = user_db.begin(&authed).await?;
    let allowed = build_scope_path_predicate(&authed, "variables", "read");
    let mut rows = sqlx::query_as::<_, ListableVariable>(&sql)
        .fetch_all(&mut *tx)
        .await?
        .into_iter()
        .filter(|r| allowed(&r.path))
        .collect::<Vec<_>>();

    tx.commit().await?;

    // Append the authed user's draft-only variables; see scripts.rs.
    if lq.include_draft_only.unwrap_or(false)
        && offset == 0
        && lq.path_start.is_none()
        && lq.path.is_none()
        && lq.description.is_none()
        && lq.value.is_none()
        && lq.broad_filter.is_none()
        && lq.label.is_none()
        && operator_can_draft(&db, &w_id, &authed, UserDraftItemKind::Variable).await?
    {
        let draft_only_rows =
            fetch_draft_only_list_rows(&db, &w_id, &authed.email, UserDraftItemKind::Variable)
                .await?;

        for row in draft_only_rows {
            let v: serde_json::Value =
                serde_json::from_str(row.value.0.get()).unwrap_or(serde_json::Value::Null);
            // VariableEditor's `VariableState`: { path, variable: { value, is_secret, description }, labels?, wsSpecific, value_valid_until? }
            let path = v
                .get("path")
                .and_then(|s| s.as_str())
                .unwrap_or("")
                .to_string();
            if path.is_empty() || !allowed(&path) {
                continue;
            }
            let variable = v
                .get("variable")
                .cloned()
                .unwrap_or(serde_json::Value::Null);
            let is_secret = variable
                .get("is_secret")
                .and_then(|x| x.as_bool())
                .unwrap_or(false);
            let description = variable
                .get("description")
                .and_then(|x| x.as_str())
                .unwrap_or("")
                .to_string();
            // Secret variables never expose their value in the list response, even from a draft.
            let value = if is_secret {
                None
            } else {
                variable
                    .get("value")
                    .and_then(|x| x.as_str())
                    .map(|s| s.to_string())
            };
            let labels = v.get("labels").and_then(|x| {
                x.as_array().map(|arr| {
                    arr.iter()
                        .filter_map(|s| s.as_str().map(|s| s.to_string()))
                        .collect::<Vec<_>>()
                })
            });
            let ws_specific = v.get("wsSpecific").and_then(|x| x.as_bool());
            let value_valid_until = v
                .get("value_valid_until")
                .and_then(|x| x.as_str())
                .and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok())
                .map(|dt| dt.with_timezone(&chrono::Utc));

            rows.push(ListableVariable {
                workspace_id: w_id.clone(),
                path,
                value,
                is_secret,
                description,
                extra_perms: serde_json::Value::Object(serde_json::Map::new()),
                account: None,
                is_oauth: None,
                is_expired: None,
                is_refreshed: None,
                refresh_error: None,
                is_linked: None,
                linked_resource: None,
                expires_at: None,
                value_valid_until,
                labels,
                // No deployed row to inherit folder labels from.
                inherited_labels: None,
                ws_specific,
                edited_at: Some(row.created_at),
                edited_by: None,
                draft_only: Some(true),
                // Synthesized rows are the authed user's draft.
                is_draft: Some(true),
            });
        }
    }

    Ok(Json(rows))
}

// `get_draft` inlined rather than flattened (axum query bool quirk); see GetScriptByPathQuery in scripts.rs.
#[derive(Deserialize)]
struct GetVariableQuery {
    decrypt_secret: Option<bool>,
    include_encrypted: Option<bool>,
    #[serde(default)]
    get_draft: bool,
}

async fn get_variable(
    authed: ApiAuthed,
    Extension(user_db): Extension<UserDB>,
    Extension(db): Extension<DB>,
    Query(q): Query<GetVariableQuery>,
    Path((w_id, path)): Path<(String, StripPath)>,
) -> JsonResult<WithDraftOverlay> {
    let path = path.to_path();
    check_scopes(&authed, || format!("variables:read:{}", path))?;
    let may_load_secret = caller_may_load_secrets(&db, &w_id, &authed).await?;

    let mut tx = user_db.begin(&authed).await?;

    let variable_o = sqlx::query_as::<_, ListableVariable>(&format!(
        "SELECT variable.workspace_id, variable.path, variable.value::text AS value, variable.is_secret,
        variable.description, variable.extra_perms, variable.account, variable.is_oauth,
        variable.expires_at, variable.value_valid_until, variable.labels,
        folder_labels(variable.workspace_id, variable.path) as inherited_labels,
        variable.edited_at, variable.edited_by,
        (now() > account.expires_at) as is_expired, account.refresh_error,
        linked.path IS NOT NULL as is_linked, linked.path as linked_resource,
        account.refresh_token != '' as is_refreshed,
        ws_specific.path IS NOT NULL as ws_specific
        FROM variable
        LEFT JOIN account ON variable.account = account.id
        LEFT JOIN {LINKED_RESOURCE_JOIN} ON true
        LEFT JOIN ws_specific ON ws_specific.path = variable.path AND ws_specific.workspace_id = $2 AND ws_specific.item_kind = 'variable'
        WHERE variable.path = $1 AND variable.workspace_id = $2
        LIMIT 1",
    ))
    .bind(&path)
    .bind(&w_id)
    .fetch_optional(&mut *tx)
    .await?;

    let variable = if let Some(variable) = variable_o {
        variable
    } else if q.get_draft {
        // No deployed row + `get_draft`: fall back to the draft (see scripts.rs).
        // Drop the user_db tx first since `fetch_draft_only` runs on `db`.
        tx.commit().await?;
        if let Some(overlay) =
            fetch_draft_only(&db, &w_id, &authed.email, UserDraftItemKind::Variable, path).await?
        {
            return Ok(Json(overlay));
        }
        explain_variable_perm_error(&path, &w_id, &db, Some(&authed)).await?;
        unreachable!()
    } else {
        drop(tx);
        explain_variable_perm_error(&path, &w_id, &db, Some(&authed)).await?;
        unreachable!()
    };

    // Unasked, a caller who may not load secrets gets the variable without its value: readers
    // that never asked for it (the CLI's `variable get`, page lookups) keep working.
    if variable.is_secret && q.decrypt_secret == Some(true) && !may_load_secret {
        return Err(secret_load_refused(path));
    }
    let decrypt_secret = q.decrypt_secret.unwrap_or(may_load_secret);

    let fork_value = if variable.is_secret && decrypt_secret && authed.job_id.is_some() {
        match fork_variable_override(&db, &w_id, path, Some(&authed)).await? {
            ForkVariable::Own => None,
            ForkVariable::Value(v) => Some(v),
            ForkVariable::Live { workspace, path, in_live } => {
                let v = fetch_variable(&in_live, &workspace, &path, false).await?;
                Some(decrypt_variable(&in_live, &workspace, v, None).await?)
            }
        }
    } else {
        None
    };
    if fork_value.is_none() && is_withheld(variable.value.as_deref()) && authed.job_id.is_some() {
        return Err(withheld_secret_error(path));
    }

    if variable.is_secret && decrypt_secret {
        audit_log(
            &mut *tx,
            &authed,
            "variables.decrypt_secret",
            ActionKind::Execute,
            &w_id,
            Some(&variable.path),
            None,
        )
        .await?;
    }
    // Everything below reads the pool: holding this connection meanwhile would make each
    // concurrent request wait on a second one.
    tx.commit().await?;

    let r = if let Some(v) = fork_value {
        ListableVariable { value: Some(v), ..variable }
    } else if is_withheld(variable.value.as_deref()) {
        ListableVariable { value: None, ..variable }
    } else if variable.is_secret {
        let value = variable.value.unwrap_or_else(|| "".to_string());
        ListableVariable {
            value: if decrypt_secret
                && variable.is_expired.unwrap_or(false)
                && variable.account.is_some()
            {
                #[cfg(feature = "oauth2")]
                {
                    Some(
                        crate::oauth_refresh_oss::_refresh_token(
                            &variable.path,
                            &w_id,
                            variable.account.unwrap(),
                            &db,
                            false,
                        )
                        .await?,
                    )
                }
                #[cfg(not(feature = "oauth2"))]
                return Err(Error::internal_err("Require oauth2 feature".to_string()));
            } else if !value.is_empty() && decrypt_secret {
                // Use secret backend for decryption (supports both DB and Vault)
                Some(get_secret_value(&db, &w_id, &variable.path, &value).await?)
            } else if q.include_encrypted.unwrap_or(false) || is_external_ref_value(&value) {
                Some(value)
            } else {
                None
            },
            ..variable
        }
    } else {
        variable
    };

    let overlay = maybe_overlay_draft(
        &db,
        &w_id,
        &authed.email,
        UserDraftItemKind::Variable,
        path,
        q.get_draft,
        r,
    )
    .await?;
    Ok(Json(overlay))
}

/// Whether a route may hand a secret's plaintext back to the caller: a job token, being how a
/// run reads the secrets it uses, or a member whose role holds `code`, who could print it from a
/// preview anyway. Server-side uses of a secret (encrypted for a job, an MCP tool's call) are not
/// reveals and stay unchecked. Reads the role caches: call it before opening a transaction.
pub async fn caller_may_load_secrets(db: &DB, w_id: &str, authed: &ApiAuthed) -> Result<bool> {
    Ok(authed.job_id.is_some()
        || windmill_common::roles::caller_capabilities(db, w_id, authed)
            .await?
            .code)
}

enum ForkVariable {
    /// The rule does not apply: the fork's own variable is read.
    Own,
    Value(String),
    /// Read `path` in live as live reads it (decrypted, OAuth-refreshed, masked, audited there).
    Live {
        workspace: String,
        path: String,
        in_live: DbWithOptAuthed<'static, ApiAuthed>,
    },
}

/// A secret variable's value for a job of a Git model fork under live's "In forks" rule. Called
/// once the caller's read of the fork's variable has been allowed.
async fn fork_variable_override(
    db: &DB,
    w_id: &str,
    path: &str,
    authed: Option<&ApiAuthed>,
) -> Result<ForkVariable> {
    use windmill_common::git_fork_access_oss::{ForkItemKind, Override};
    match crate::resources::fork_override_for(db, w_id, ForkItemKind::Variable, path, authed)
        .await?
    {
        Override::NotAFork => Ok(ForkVariable::Own),
        Override::Refused(m) => Err(Error::PermissionDenied(m)),
        Override::Value(v) => Ok(ForkVariable::Value(match v {
            serde_json::Value::String(s) => s,
            v => v.to_string(),
        })),
        Override::Live { workspace, path } => {
            let Some(authed) = authed else {
                return Err(Error::internal_err(
                    "live value read without a job".to_string(),
                ));
            };
            let in_live = DbWithOptAuthed::DB {
                db: db.clone(),
                audit_author: windmill_common::audit::AuditAuthor::from(authed),
            };
            Ok(ForkVariable::Live { workspace, path, in_live })
        }
    }
}

fn is_withheld(value: Option<&str>) -> bool {
    value == Some(windmill_common::git_fork_access_oss::WITHHELD_SECRET)
}

pub fn secret_load_refused(path: &str) -> Error {
    Error::PermissionDenied(format!(
        "Your role cannot load secret values in this workspace: {path} is a secret"
    ))
}

#[derive(Deserialize)]
struct GetValueQuery {
    allow_cache: Option<bool>,
}
async fn get_value(
    authed: ApiAuthed,
    Extension(user_db): Extension<UserDB>,
    Extension(db): Extension<DB>,
    Path((w_id, path)): Path<(String, StripPath)>,
    Query(q): Query<GetValueQuery>,
) -> JsonResult<String> {
    let path = path.to_path();
    check_scopes(&authed, || format!("variables:read:{}", path))?;
    let refuse_secret = !caller_may_load_secrets(&db, &w_id, &authed).await?;
    let userdb_authed = DbWithOptAuthed::from_authed(&authed, db.clone(), Some(user_db.clone()));

    return get_value_checked(
        &userdb_authed,
        &w_id,
        &path,
        q.allow_cache.unwrap_or(false),
        refuse_secret,
        SecretReadAudit::EveryRead,
    )
    .warn_after_seconds(10)
    .await
    .map(Json);
}

/// The grants alone can't explain a denial: a job started on behalf of another
/// user is authorized as that user, so the error has to name who was actually
/// asking or it reads as a grant bug.
fn describe_authed(authed: Option<&(impl Authable + Sync)>) -> String {
    let Some(authed) = authed else {
        return "You are not signed in.".to_string();
    };
    let groups = if authed.groups().is_empty() {
        "none".to_string()
    } else {
        authed.groups().join(", ")
    };
    let folders = if authed.folders().is_empty() {
        "none".to_string()
    } else {
        authed
            .folders()
            .iter()
            .map(|(name, write, owner)| {
                let level = if *owner {
                    "owner"
                } else if *write {
                    "read & write"
                } else {
                    "read only"
                };
                format!("f/{name} ({level})")
            })
            .collect::<Vec<_>>()
            .join(", ")
    };
    format!(
        "You are acting as {} ({}).\n- your groups: {groups}\n- your folders: {folders}",
        authed.username(),
        authed.email(),
    )
}

/// `extra_perms` maps a `u/<user>` or `g/<group>` to whether it may write; the raw `true` /
/// `false` reads as allowed / denied, so name the access level instead.
fn describe_extra_perms(perms: &Value) -> String {
    let Some(map) = perms.as_object().filter(|m| !m.is_empty()) else {
        return "nobody".to_string();
    };
    map.iter()
        .map(|(grantee, can_write)| match can_write.as_bool() {
            Some(true) => format!("{grantee} (read & write)"),
            Some(false) => format!("{grantee} (read only)"),
            None => format!("{grantee} ({can_write})"),
        })
        .collect::<Vec<_>>()
        .join(", ")
}

/// Why the caller cannot read an item that exists: who holds access to it, who the caller
/// acted as, and whom to ask. `kind` is `resource` or `variable`; `folder_perms` is read only
/// for an `f/` path, `None` inside it when the folder does not exist.
pub(crate) fn access_denied_message(
    kind: &str,
    path: &str,
    item_perms: &Value,
    folder_perms: Option<Option<&Value>>,
    authed: Option<&(impl Authable + Sync)>,
) -> String {
    let mut parts = path.splitn(3, '/');
    let (space, name) = (
        parts.next().unwrap_or_default(),
        parts.next().unwrap_or_default(),
    );
    let mut who = format!(
        "- shared on the {kind}: {}",
        describe_extra_perms(item_perms)
    );
    let ask = if space == "f" {
        match folder_perms.flatten() {
            Some(perms) => {
                who.push_str(&format!(
                    "\n- on folder f/{name}: {}",
                    describe_extra_perms(perms)
                ));
                format!("an owner of folder f/{name} or a workspace admin")
            }
            None => {
                who.push_str(&format!("\n- folder f/{name} does not exist"));
                "a workspace admin".to_string()
            }
        }
    } else {
        who.push_str(&format!("\n- its owner: u/{name}"));
        format!("u/{name} or a workspace admin")
    };
    format!(
        "you cannot read the {kind} {path}. It exists, but nothing grants you access to it.\n\n\
         Who has access:\n{who}\n\n{}\n\n\
         To get access, ask {ask} to share it with you or with a group you are in.",
        describe_authed(authed)
    )
}

/// Including the variable's and its folder's `extra_perms` in the error is intended, not a
/// leak: who holds access to an item is not secret within a workspace, and it tells the
/// denied caller whom to ask. Keep the maps in the message.
async fn explain_variable_perm_error(
    path: &str,
    w_id: &str,
    db: &sqlx::Pool<Postgres>,
    authed: Option<&(impl Authable + Sync)>,
) -> windmill_common::error::Result<()> {
    let extra_perms = sqlx::query_scalar!(
        "SELECT extra_perms from variable WHERE path = $1 AND workspace_id = $2",
        path,
        w_id
    )
    .fetch_optional(db)
    .await?
    .ok_or_else(|| Error::NotFound(format!("Variable {} not found", path)))?;
    let folder_perms = folder_perms_of(path, w_id, db).await?;
    Err(Error::NotAuthorized(access_denied_message(
        "variable",
        path,
        &extra_perms,
        folder_perms.as_ref().map(Option::as_ref),
        authed,
    )))
}

/// For an `f/` path, its folder's `extra_perms` (`None` inside when the folder is gone);
/// `None` for any other path.
pub(crate) async fn folder_perms_of(
    path: &str,
    w_id: &str,
    db: &sqlx::Pool<Postgres>,
) -> windmill_common::error::Result<Option<Option<Value>>> {
    let Some(rest) = path.strip_prefix("f/") else {
        return Ok(None);
    };
    let folder = rest.split('/').next().unwrap_or_default();
    Ok(Some(
        sqlx::query_scalar!(
            "SELECT extra_perms from folder WHERE name = $1 AND workspace_id = $2",
            folder,
            w_id
        )
        .fetch_optional(db)
        .await?,
    ))
}

async fn exists_variable(
    authed: ApiAuthed,
    Extension(db): Extension<DB>,
    Path((w_id, path)): Path<(String, StripPath)>,
) -> JsonResult<bool> {
    let path = path.to_path();
    check_scopes(&authed, || format!("variables:read:{}", path))?;

    let exists = sqlx::query_scalar!(
        "SELECT EXISTS(SELECT 1 FROM variable WHERE path = $1 AND workspace_id = $2)",
        path,
        w_id
    )
    .fetch_one(&db)
    .await?
    .unwrap_or(false);

    Ok(Json(exists))
}

async fn check_path_conflict(db: &DB, w_id: &str, path: &str) -> Result<()> {
    let exists = sqlx::query_scalar!(
        "SELECT EXISTS(SELECT 1 FROM variable WHERE path = $1 AND workspace_id = $2)",
        path,
        w_id
    )
    .fetch_one(db)
    .await?
    .unwrap_or(false);
    if exists {
        return Err(Error::BadRequest(format!(
            "Variable {} already exists",
            path
        )));
    }
    return Ok(());
}

/// Reject a secret value flagged as already-encrypted (`already_encrypted=true`)
/// that is not actually workspace-key ciphertext — e.g. plaintext mistakenly
/// pushed as encrypted. Storing plaintext in the encrypted `value` column
/// silently bricks the variable: every later read fails to decrypt it.
///
/// The check is purely structural and never decrypts, so it cannot act as a
/// decryption/padding oracle for a caller who can write but not read secrets.
/// `encrypt` (AES-256-GCM, or legacy AES-256-CBC; see `windmill_common::workspace_crypt`)
/// always yields standard base64 decoding to a non-zero
/// multiple of the 16-byte block size; anything else cannot be our ciphertext.
/// Values stored by an external backend ($vault:/$aws_sm:/$azure_kv:/$http_store: markers)
/// are not workspace ciphertext and are passed through untouched.
fn validate_already_encrypted_secret(path: &str, value: &str) -> Result<()> {
    if resolves_externally(value) {
        return Ok(());
    }
    let looks_like_ciphertext = STANDARD
        .decode(value)
        .map(|bytes| !bytes.is_empty() && bytes.len() % 16 == 0)
        .unwrap_or(false);
    if !looks_like_ciphertext {
        return Err(Error::BadRequest(format!(
            "Variable {path} was sent as already-encrypted (already_encrypted=true) but its \
             value is not valid workspace-encrypted ciphertext. To push a plaintext secret, \
             send it without already_encrypted (CLI: use --plain-secrets) so it gets encrypted."
        )));
    }
    Ok(())
}

/// Creating, repointing or removing an `$external:` reference takes a workspace
/// admin. Every reference resolves with the instance's one store identity, so
/// the allow-list cannot tell users apart: any writer could point a variable at
/// a secret under an allowed prefix and read it.
fn check_external_ref_change(
    is_admin: bool,
    old_ref: Option<&str>,
    new_ref: Option<&str>,
) -> Result<()> {
    if !is_admin && old_ref != new_ref {
        return Err(Error::PermissionDenied(
            "Only workspace admins can create, repoint or remove an external secret reference"
                .to_string(),
        ));
    }
    Ok(())
}

/// The `value` column for a secret sent to create or update, replacing
/// `old_ref` when the variable currently holds a reference. An `$external:`
/// reference is checked against the workspace's allowed prefixes and kept
/// verbatim, including when pushed as already encrypted by sync; any other
/// value goes to the configured secret backend, or with `windmill_writes`
/// (an OAuth token Windmill refreshes) to [`store_managed_secret_value`].
async fn secret_value_to_store(
    db: &DB,
    w_id: &str,
    path: &str,
    value: String,
    already_encrypted: bool,
    op: &'static str,
    is_admin: bool,
    old_ref: Option<&str>,
    windmill_writes: bool,
) -> Result<String> {
    if already_encrypted && !is_external_ref_value(&value) {
        check_external_ref_change(is_admin, old_ref, None)?;
        // Stored verbatim, so it must be ciphertext and not plaintext mislabeled as encrypted.
        validate_already_encrypted_secret(path, &value)?;
        return Ok(value);
    }
    // A restored draft sends the `$encrypted:` marker as-is; decrypt it back
    // (validating against the workspace key) before storing it.
    let value = if value.starts_with(ENCRYPTED_DRAFT_PREFIX) {
        decrypt_draft_secret_value(db, w_id, &value).await?
    } else {
        value
    };
    check_external_ref_change(
        is_admin,
        old_ref,
        is_external_ref_value(&value).then_some(value.as_str()),
    )?;
    if is_external_ref_value(&value) {
        check_external_ref(db, w_id, &value).await?;
        windmill_common::feature_usage::log_feature_usage("external_secret_ref", "saved", op);
        return Ok(value);
    }
    if windmill_writes {
        store_managed_secret_value(db, w_id, path, &value).await
    } else {
        store_secret_value(db, w_id, path, &value).await
    }
}

async fn create_variable(
    authed: ApiAuthed,
    Extension(db): Extension<DB>,
    Extension(user_db): Extension<UserDB>,
    Extension(webhook): Extension<WebhookShared>,
    Path(w_id): Path<String>,
    Query(AlreadyEncrypted { already_encrypted }): Query<AlreadyEncrypted>,
    Json(variable): Json<CreateVariable>,
) -> Result<(StatusCode, String)> {
    let path = variable.path.clone();
    create_variable_with_account(
        authed,
        &db,
        user_db,
        &webhook,
        w_id,
        variable,
        already_encrypted.unwrap_or(false),
        None,
    )
    .await?;
    Ok((StatusCode::CREATED, format!("variable {path} created")))
}

/// An OAuth account to create with the variable that holds its access token.
pub struct NewOAuthAccount {
    pub client: String,
    pub expires_in: i64,
    pub refresh_token: Option<String>,
    pub grant_type: String,
    pub cc_client_id: Option<String>,
    pub cc_client_secret: Option<String>,
    pub cc_token_url: Option<String>,
    pub mcp_server_url: Option<String>,
    pub scopes: Option<Vec<String>>,
    /// Issued by the workspace's own OAuth app for the service named by `client`, which is then
    /// what refreshes it. A wrong flag only breaks this account's refresh: a refresh token works
    /// with the client that issued it alone.
    pub is_workspace_integration: bool,
}

async fn insert_account(
    tx: &mut sqlx::PgConnection,
    w_id: &str,
    a: NewOAuthAccount,
) -> Result<i32> {
    Ok(sqlx::query_scalar!(
        "INSERT INTO account (workspace_id, client, expires_at, refresh_token, grant_type, cc_client_id, cc_client_secret, cc_token_url, mcp_server_url, scopes, is_workspace_integration) VALUES ($1, $2, now() + ($3 || ' seconds')::interval, $4, $5, $6, $7, $8, $9, $10, $11) RETURNING id",
        w_id,
        a.client,
        a.expires_in.to_string(),
        a.refresh_token,
        a.grant_type,
        a.cc_client_id,
        a.cc_client_secret,
        a.cc_token_url,
        a.mcp_server_url,
        a.scopes.as_deref(),
        a.is_workspace_integration
    )
    .fetch_one(&mut *tx)
    .await?)
}

/// Delete an account once no variable links it any more. Any variable can link any account, so
/// another one may still hold it; the check needs `db`, since a caller's own transaction does not
/// see variables it cannot read.
pub async fn delete_unlinked_account(db: &DB, workspace_id: &str, account_id: Option<i32>) {
    let Some(account_id) = account_id else {
        return;
    };
    if let Err(e) = sqlx::query!(
        "DELETE FROM account WHERE workspace_id = $1 AND id = $2
         AND NOT EXISTS (SELECT 1 FROM variable WHERE workspace_id = $1 AND account = $2)",
        workspace_id,
        account_id,
    )
    .execute(db)
    .await
    {
        tracing::error!("Failed to delete account {account_id} in {workspace_id}: {e}");
    }
}

/// Swaps the token and account of the OAuth variable at `path` in place: its sharing and
/// description, and the resources and triggers pointing at it, stay as they are. The account it
/// held is deleted unless another variable still uses it. Returns the new account's id.
pub async fn replace_variable_account(
    authed: ApiAuthed,
    db: &DB,
    user_db: UserDB,
    webhook: &WebhookShared,
    w_id: String,
    path: String,
    value: String,
    account: NewOAuthAccount,
) -> Result<i32> {
    check_scopes(&authed, || format!("variables:write:{path}"))?;
    if let RuleCheckResult::Blocked(msg) = check_deploy_rules(
        &w_id,
        AuditAuthorable::username(&authed),
        &authed.groups,
        authed.is_admin,
        db,
    )
    .await?
    {
        return Err(Error::PermissionDenied(msg));
    }
    let authed = maybe_refresh_folders(&path, &w_id, authed, db).await;

    let mut tx = user_db.begin(&authed).await?;
    // Locked before the secret is written, which an external backend does by path: a refresh of
    // the old account writes there under the same lock, so it lands either before this token or
    // not at all. Row-level security hides a variable the caller may not write.
    let old = sqlx::query!(
        "SELECT value::text AS \"value!\", account FROM variable
         WHERE path = $1 AND workspace_id = $2 FOR UPDATE",
        path,
        w_id
    )
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(|| Error::NotAuthorized(format!("You cannot write the variable at {path}")))?;
    let old_ref = is_external_ref_value(&old.value).then_some(old.value.as_str());
    let value = secret_value_to_store(
        db,
        &w_id,
        &path,
        value,
        false,
        "update",
        authed.is_admin,
        old_ref,
        true,
    )
    .await?;

    let account_id = insert_account(&mut tx, &w_id, account).await?;
    sqlx::query!(
        "UPDATE variable SET value = $3, account = $4, edited_by = $5, edited_at = now()
         WHERE workspace_id = $1 AND path = $2",
        w_id,
        path,
        value,
        account_id,
        authed.username,
    )
    .execute(&mut *tx)
    .await?;
    audit_log(
        &mut *tx,
        &authed,
        "variables.update",
        ActionKind::Update,
        &w_id,
        Some(&path),
        None,
    )
    .await?;
    tx.commit().await?;
    delete_unlinked_account(db, &w_id, old.account).await;

    handle_deployment_metadata(
        &authed.email,
        &authed.username,
        db,
        &w_id,
        DeployedObject::Variable { path: path.clone(), parent_path: None },
        Some(format!("Variable '{path}' reconnected")),
        true,
        None,
    )
    .await?;
    webhook.send_message(
        w_id.clone(),
        WebhookMessage::UpdateVariable { workspace: w_id, old_path: path.clone(), new_path: path },
    );

    Ok(account_id)
}

/// Creates a variable and, given `account`, the OAuth account it refreshes through, linked in the
/// same transaction. Reading a linked variable refreshes through its account and hands the reader
/// the fresh token, so this is the only way a variable gets a link: `variable.account` is ignored.
/// Returns the new account's id.
pub async fn create_variable_with_account(
    authed: ApiAuthed,
    db: &DB,
    user_db: UserDB,
    webhook: &WebhookShared,
    w_id: String,
    mut variable: CreateVariable,
    already_encrypted: bool,
    account: Option<NewOAuthAccount>,
) -> Result<Option<i32>> {
    let db = db.clone();
    check_scopes(&authed, || format!("variables:write:{}", variable.path))?;
    check_proper_path(&variable.path)?;
    // Linking an OAuth account is configuration, so no job writes it past the rules.
    if account.is_some() {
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
    } else {
        check_runtime_write_deploy_rules(&authed, &w_id, &db).await?;
    }

    if *CLOUD_HOSTED {
        let nb_variables = sqlx::query_scalar!(
            "SELECT COUNT(*) FROM variable WHERE workspace_id = $1",
            &w_id
        )
        .fetch_one(&db)
        .await?;
        if nb_variables.unwrap_or(0) >= 10000 {
            return Err(Error::BadRequest(
                    "You have reached the maximum number of variables (10000) on cloud. Check your usage in Workspace Settings > General > Cloud Quotas. Contact support@windmill.dev to increase the limit"
                        .to_string(),
                ));
        }
    }
    let authed = maybe_refresh_folders(&variable.path, &w_id, authed, &db).await;

    check_path_conflict(&db, &w_id, &variable.path).await?;
    // A secret is inserted empty and stored once the row is in: the insert is what shows the
    // caller may write the path and holds it until commit, and a secret backend stores by path.
    let (value, secret_value) = if variable.is_secret {
        (String::new(), Some(std::mem::take(&mut variable.value)))
    } else {
        (std::mem::take(&mut variable.value), None)
    };

    let mut tx = user_db.begin(&authed).await?;

    let account_id = match account {
        Some(a) => Some(insert_account(&mut tx, &w_id, a).await?),
        None => None,
    };

    sqlx::query!(
        "INSERT INTO variable
            (workspace_id, path, value, is_secret, description, account, is_oauth, expires_at, value_valid_until, labels, edited_by)
            VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11)",
        &w_id,
        variable.path,
        value,
        variable.is_secret,
        variable.description,
        account_id,
        variable.is_oauth.unwrap_or(false),
        variable.expires_at,
        variable.value_valid_until,
        variable.labels.as_deref() as Option<&[String]>,
        &authed.username
    )
    .execute(&mut *tx)
    .await
    .map_err(sanitize_db_error)?;

    if let Some(secret_value) = secret_value {
        let value = secret_value_to_store(
            &db,
            &w_id,
            &variable.path,
            secret_value,
            already_encrypted,
            "create",
            authed.is_admin,
            None,
            account_id.is_some(),
        )
        .await?;
        sqlx::query!(
            "UPDATE variable SET value = $3 WHERE workspace_id = $1 AND path = $2",
            &w_id,
            variable.path,
            value,
        )
        .execute(&mut *tx)
        .await?;
    }

    if variable.ws_specific.unwrap_or(false) {
        sqlx::query!(
            "INSERT INTO ws_specific (workspace_id, item_kind, path) VALUES ($1, 'variable', $2) ON CONFLICT DO NOTHING",
            w_id,
            variable.path,
        )
        .execute(&mut *tx)
        .await?;
    }

    audit_log(
        &mut *tx,
        &authed,
        "variables.create",
        ActionKind::Create,
        &w_id,
        Some(&variable.path),
        None,
    )
    .await?;

    tx.commit().await?;

    handle_deployment_metadata(
        &authed.email,
        &authed.username,
        &db,
        &w_id,
        DeployedObject::Variable { path: variable.path.clone(), parent_path: None },
        Some(format!("Variable '{}' created", variable.path.clone())),
        true,
        None,
    )
    .await?;

    webhook.send_message(
        w_id.clone(),
        WebhookMessage::CreateVariable { workspace: w_id, path: variable.path.clone() },
    );

    Ok(account_id)
}

async fn list_external_secret_prefixes(
    authed: ApiAuthed,
    Extension(db): Extension<DB>,
    Path(w_id): Path<String>,
) -> JsonResult<Vec<String>> {
    require_admin(authed.is_admin, &authed.username)?;
    Ok(Json(allowed_prefixes(&db, &w_id).await?))
}

async fn encrypt_value(
    Extension(db): Extension<DB>,
    Path(w_id): Path<String>,
    Json(variable): Json<String>,
) -> Result<String> {
    let mc = build_crypt(&db, &w_id).await?;
    let value = encrypt(&mc, &variable);

    Ok(value)
}

async fn delete_variable(
    authed: ApiAuthed,
    Extension(db): Extension<DB>,
    Extension(user_db): Extension<UserDB>,
    Extension(webhook): Extension<WebhookShared>,
    Path((w_id, path)): Path<(String, StripPath)>,
) -> Result<String> {
    let path = path.to_path();
    check_proper_path(path)?;

    check_scopes(&authed, || format!("variables:write:{}", path))?;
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

    let mut tx = user_db.begin(&authed).await?;

    // Capture data for trashbin before deleting
    let trash_var: Option<serde_json::Value> = sqlx::query_scalar(
        "SELECT to_jsonb(t) FROM variable t WHERE path = $1 AND workspace_id = $2",
    )
    .bind(path)
    .bind(&w_id)
    .fetch_optional(&mut *tx)
    .await?;

    let trash_linked_resource: Option<serde_json::Value> = sqlx::query_scalar(
        "SELECT to_jsonb(t) FROM resource t WHERE path = $1 AND workspace_id = $2
           AND strpos(value::text, to_jsonb('$var:' || path)::text) > 0",
    )
    .bind(path)
    .bind(&w_id)
    .fetch_optional(&mut *tx)
    .await?;

    // Only a secret the caller deleted is removed from the secret backend. An external reference
    // is excluded: its path may name a secret Windmill does not own.
    let is_secret = sqlx::query_scalar!(
        r#"DELETE FROM variable WHERE path = $1 AND workspace_id = $2
           RETURNING is_secret AND value NOT LIKE '$external:%' AS "is_secret!""#,
        path,
        w_id
    )
    .fetch_optional(&mut *tx)
    .await?;
    // Before anything else is written: the linked resource, ws_specific rows and drafts go only
    // with a variable row this statement actually removed.
    let is_secret = not_found_if_none(is_secret, "Variable", path)?;
    let deleted_linked_resource = sqlx::query_scalar!(
        "DELETE FROM resource WHERE path = $1 AND workspace_id = $2
           AND strpos(value::text, to_jsonb('$var:' || path)::text) > 0
         RETURNING path",
        path,
        w_id
    )
    .fetch_optional(&mut *tx)
    .await?;
    // ws_specific has no FK to resource: without this, a resource later recreated at the same
    // path would inherit a stale ws_specific flag.
    if deleted_linked_resource.is_some() {
        sqlx::query!(
            "DELETE FROM ws_specific
             WHERE workspace_id = $1 AND item_kind = 'resource' AND path = $2",
            w_id,
            path
        )
        .execute(&mut *tx)
        .await?;
    }
    // The resource at the same path goes with the variable, so a scoped token needs write access
    // to it too. Erroring rolls the whole delete back.
    if deleted_linked_resource.is_some() {
        check_scopes(&authed, || format!("resources:write:{}", path))?;
    }

    if let Some(var_data) = trash_var {
        let mut trash_data = serde_json::json!({"row": var_data});
        if let Some(linked) = trash_linked_resource {
            trash_data["linked_resource"] = linked;
        }
        windmill_common::trashbin::move_to_trash(
            &mut *tx,
            &w_id,
            "variable",
            path,
            trash_data,
            &authed.username,
        )
        .await?;
    }

    sqlx::query!(
        "DELETE FROM ws_specific WHERE workspace_id = $1 AND item_kind = 'variable' AND path = $2",
        w_id,
        path
    )
    .execute(&mut *tx)
    .await?;

    audit_log(
        &mut *tx,
        &authed,
        "variables.delete",
        ActionKind::Delete,
        &w_id,
        Some(path),
        None,
    )
    .await?;

    tx.commit().await?;

    // Variable gone for everyone: wipe ALL users' drafts at this path (see resources.rs).
    // Resource included because variables cascade-delete the linked resource at the same path.
    delete_all_drafts_for_path(&db, &w_id, UserDraftItemKind::Variable, path).await?;
    if deleted_linked_resource.is_some() {
        delete_all_drafts_for_path(&db, &w_id, UserDraftItemKind::Resource, path).await?;
    }

    // If variable was a secret, also delete from Vault backend (if configured)
    if is_secret {
        delete_secret_from_backend(&db, &w_id, path).await?;
    }

    handle_deployment_metadata(
        &authed.email,
        &authed.username,
        &db,
        &w_id,
        DeployedObject::Variable { path: path.to_string(), parent_path: Some(path.to_string()) },
        Some(format!("Variable '{}' deleted", path)),
        true,
        None,
    )
    .await?;

    webhook.send_message(
        w_id.clone(),
        WebhookMessage::DeleteVariable { workspace: w_id.clone(), path: path.to_owned() },
    );

    if deleted_linked_resource.is_some() {
        handle_deployment_metadata(
            &authed.email,
            &authed.username,
            &db,
            &w_id,
            DeployedObject::Resource {
                path: path.to_string(),
                parent_path: Some(path.to_string()),
            },
            Some(format!(
                "Resource '{}' deleted (linked variable deleted)",
                path
            )),
            true,
            None,
        )
        .await?;

        webhook.send_message(
            w_id.clone(),
            WebhookMessage::DeleteResource { workspace: w_id, path: path.to_owned() },
        );
    }

    Ok(format!("variable {} deleted", path))
}

async fn delete_variables_bulk(
    authed: ApiAuthed,
    Extension(db): Extension<DB>,
    Extension(user_db): Extension<UserDB>,
    Extension(webhook): Extension<WebhookShared>,
    Path(w_id): Path<String>,
    Json(request): Json<BulkDeleteRequest>,
) -> JsonResult<Vec<String>> {
    for path in &request.paths {
        check_scopes(&authed, || format!("variables:write:{}", path))?;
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

    // Query which paths are secrets before deletion (for Vault cleanup), external references excluded
    let secret_paths: Vec<String> = sqlx::query_scalar!(
        "SELECT path FROM variable WHERE path = ANY($1) AND workspace_id = $2 AND is_secret = true AND value NOT LIKE '$external:%'",
        &request.paths,
        &w_id
    )
    .fetch_all(&db)
    .await?;

    let mut tx = user_db.begin(&authed).await?;

    // Captured before the delete, trashed after it: only for the paths it actually removed.
    let mut trash_rows = Vec::new();
    for path in &request.paths {
        let trash_var: Option<serde_json::Value> = sqlx::query_scalar(
            "SELECT to_jsonb(t) FROM variable t WHERE path = $1 AND workspace_id = $2",
        )
        .bind(path)
        .bind(&w_id)
        .fetch_optional(&mut *tx)
        .await?;

        if let Some(var_data) = trash_var {
            let trash_linked: Option<serde_json::Value> = sqlx::query_scalar(
                "SELECT to_jsonb(t) FROM resource t WHERE path = $1 AND workspace_id = $2
                   AND strpos(value::text, to_jsonb('$var:' || path)::text) > 0",
            )
            .bind(path)
            .bind(&w_id)
            .fetch_optional(&mut *tx)
            .await?;

            let mut trash_data = serde_json::json!({"row": var_data});
            if let Some(linked) = trash_linked {
                trash_data["linked_resource"] = linked;
            }
            trash_rows.push((path, trash_data));
        }
    }

    let deleted_paths = sqlx::query_scalar!(
        "DELETE FROM variable WHERE path = ANY($1) AND workspace_id = $2 RETURNING path",
        &request.paths,
        w_id
    )
    .fetch_all(&mut *tx)
    .await?;
    for (path, trash_data) in trash_rows {
        if deleted_paths.contains(path) {
            windmill_common::trashbin::move_to_trash(
                &mut *tx,
                &w_id,
                "variable",
                path,
                trash_data,
                &authed.username,
            )
            .await?;
        }
    }
    let deleted_resource_paths = sqlx::query_scalar!(
        "DELETE FROM resource WHERE path = ANY($1) AND workspace_id = $2
           AND strpos(value::text, to_jsonb('$var:' || path)::text) > 0
         RETURNING path",
        &deleted_paths,
        w_id
    )
    .fetch_all(&mut *tx)
    .await?;
    // Mirror single delete_variable: no stale ws_specific marker for the deleted resources.
    sqlx::query!(
        "DELETE FROM ws_specific WHERE workspace_id = $1 AND item_kind = 'resource' AND path = ANY($2)",
        w_id,
        &deleted_resource_paths
    )
    .execute(&mut *tx)
    .await?;
    for rpath in &deleted_resource_paths {
        check_scopes(&authed, || format!("resources:write:{}", rpath))?;
    }

    sqlx::query!(
        "DELETE FROM ws_specific WHERE workspace_id = $1 AND item_kind = 'variable' AND path = ANY($2)",
        w_id,
        &deleted_paths
    )
    .execute(&mut *tx)
    .await?;

    audit_log(
        &mut *tx,
        &authed,
        "variables.delete_bulk",
        ActionKind::Delete,
        &w_id,
        Some(&deleted_paths.join(", ")),
        None,
    )
    .await?;

    tx.commit().await?;

    // Wipe ALL users' drafts at these paths (and linked resources); see delete_variable.
    for path in &deleted_paths {
        delete_all_drafts_for_path(&db, &w_id, UserDraftItemKind::Variable, path).await?;
    }
    for path in &deleted_resource_paths {
        delete_all_drafts_for_path(&db, &w_id, UserDraftItemKind::Resource, path).await?;
    }

    // Delete secrets from Vault backend (if configured)
    for path in &secret_paths {
        if deleted_paths.contains(path) {
            delete_secret_from_backend(&db, &w_id, path).await?;
        }
    }

    try_join_all(deleted_paths.iter().map(|path| {
        handle_deployment_metadata(
            &authed.email,
            &authed.username,
            &db,
            &w_id,
            DeployedObject::Variable {
                path: path.to_string(),
                parent_path: Some(path.to_string()),
            },
            Some(format!("Variable '{}' deleted", path)),
            true,
            None,
        )
    }))
    .await?;

    for path in &deleted_paths {
        webhook.send_message(
            w_id.clone(),
            WebhookMessage::DeleteVariable { workspace: w_id.clone(), path: path.to_owned() },
        );
    }

    Ok(Json(deleted_paths))
}

#[derive(Deserialize)]
struct EditVariable {
    path: Option<String>,
    value: Option<String>,
    is_secret: Option<bool>,
    description: Option<String>,
    labels: Option<Vec<String>>,
    ws_specific: Option<bool>,
    /// Absent leaves the stored expiry alone and `null` clears it, so a partial update
    /// never clears it by omission.
    #[serde(
        default,
        deserialize_with = "windmill_common::more_serde::double_option"
    )]
    value_valid_until: Option<Option<chrono::DateTime<chrono::Utc>>>,
    /// Detaches the OAuth account the variable refreshes through, for a token that no longer
    /// comes from it.
    #[serde(default)]
    unlink_account: bool,
}

#[derive(Deserialize)]
struct AlreadyEncrypted {
    already_encrypted: Option<bool>,
}

async fn update_variable(
    authed: ApiAuthed,
    Extension(db): Extension<DB>,
    Extension(user_db): Extension<UserDB>,
    Extension(webhook): Extension<WebhookShared>,
    Path((w_id, path)): Path<(String, StripPath)>,
    Query(AlreadyEncrypted { already_encrypted }): Query<AlreadyEncrypted>,
    Json(ns): Json<EditVariable>,
) -> Result<String> {
    use sql_builder::prelude::*;

    let path = path.to_path();
    check_proper_path(path)?;
    // Only a value write is runtime state: a rename, a secrecy or description change, or an
    // account unlink is configuration, held to the rules whoever makes it.
    let only_value = ns.path.as_deref().is_none_or(|p| p == path)
        && ns.is_secret.is_none()
        && ns.description.is_none()
        && ns.labels.is_none()
        && ns.ws_specific.is_none()
        && ns.value_valid_until.is_none()
        && !ns.unlink_account;
    if only_value {
        check_runtime_write_deploy_rules(&authed, &w_id, &db).await?;
    } else if let RuleCheckResult::Blocked(msg) = check_deploy_rules(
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

    check_scopes(&authed, || format!("variables:write:{}", path))?;
    // A rename moves the (possibly secret) variable to ns.path, so the
    // destination must also be within the token's write scope, not just the
    // source path.
    if let Some(npath) = ns.path.as_deref() {
        check_scopes(&authed, || format!("variables:write:{}", npath))?;
        check_proper_path(npath)?;
    }
    let authed = maybe_refresh_folders(&path, &w_id, authed, &db).await;

    let mut sqlb = SqlBuilder::update_table("variable");
    let mut has_sql_updates = false;
    sqlb.and_where_eq("path", "?".bind(&path));
    sqlb.and_where_eq("workspace_id", "?".bind(&w_id));

    if let Some(npath) = &ns.path {
        sqlb.set_str("path", npath);
        has_sql_updates = true;
    }
    let mut tx: Transaction<'_, Postgres> = user_db.begin(&authed).await?;
    // Every check runs before a secret is stored, since a secret backend stores by path. Locking
    // through the caller's transaction applies the UPDATE policies, so the row is found only when
    // the caller may write it; the lock also keeps a refresh of an account this update unlinks
    // from landing its token after this one (see `replace_variable_account`).
    let old = sqlx::query!(
        "SELECT value::text AS \"value!\", is_secret FROM variable
         WHERE path = $1 AND workspace_id = $2 FOR UPDATE",
        path,
        w_id
    )
    .fetch_optional(&mut *tx)
    .await?;
    let old = not_found_if_none(old, "Variable", path)?;

    let ns_value_is_none = ns.value.is_none();
    if let Some(nbool) = ns.is_secret {
        if old.is_secret != nbool && ns_value_is_none {
            return Err(Error::BadRequest(
                "cannot change is_secret without updating value too".to_string(),
            ));
        }
    }

    let rename_to = ns.path.as_deref().filter(|npath| *npath != path);
    // Locked so the value written back on rename is the one stored now, not one a concurrent
    // resource write has since replaced.
    let mut linked_resource = None;
    if let Some(npath) = rename_to {
        check_path_conflict(&db, &w_id, npath).await?;
        require_owner_of_path(&authed, path)?;
        windmill_api_auth::require_rename_destination_writer(&authed, npath, &w_id, &mut *tx)
            .await?;
        if old.is_secret && is_http_store_stored_value(&old.value) {
            return Err(http_store_rename_error(path));
        }
        linked_resource = sqlx::query_scalar!(
            "SELECT value FROM resource WHERE path = $1 AND workspace_id = $2 FOR UPDATE",
            path,
            w_id
        )
        .fetch_optional(&mut *tx)
        .await?;
        // The resource at the same path moves with the variable.
        if linked_resource.is_some() {
            check_scopes(&authed, || format!("resources:write:{}", path))?;
            check_scopes(&authed, || format!("resources:write:{}", npath))?;
        }
    }

    // Determine the target path for storing secrets (use new path if provided)
    let target_path = ns.path.as_deref().unwrap_or(path);
    if let Some(nvalue) = ns.value.clone() {
        let is_secret = ns.is_secret.unwrap_or(old.is_secret);
        let old_ref =
            (old.is_secret && is_external_ref_value(&old.value)).then_some(old.value.as_str());

        let value = if is_secret {
            // Stored at target_path (the new path when renaming)
            secret_value_to_store(
                &db,
                &w_id,
                target_path,
                nvalue,
                already_encrypted.unwrap_or(false),
                "update",
                authed.is_admin,
                old_ref,
                false,
            )
            .await?
        } else {
            check_external_ref_change(authed.is_admin, old_ref, None)?;
            nvalue
        };
        sqlb.set_str("value", &value);
        has_sql_updates = true;
    }

    if let Some(desc) = ns.description {
        sqlb.set_str("description", &desc);
        has_sql_updates = true;
    }

    if let Some(nvalue_valid_until) = ns.value_valid_until {
        // Nothing to reset: the sweep compares the date with `expiration_dispatched_for`, so
        // moving it re-arms the handler and rewriting the same date does not.
        match nvalue_valid_until {
            Some(ts) => sqlb.set("value_valid_until", "?".bind(&ts.to_rfc3339())),
            None => sqlb.set("value_valid_until", "NULL"),
        };
        has_sql_updates = true;
    }

    if let Some(nbool) = ns.is_secret {
        sqlb.set_str("is_secret", nbool);
        has_sql_updates = true;
    }

    if let Some(npath) = ns.path.as_deref() {
        if npath != path {
            // Handle Vault secret rename if the variable is a secret stored in Vault
            if old.is_secret && is_vault_stored_value(&old.value) {
                if ns.value.is_some() {
                    // New value was provided and already stored at new path
                    // Just delete the old secret from Vault
                    delete_secret_from_backend(&db, &w_id, path).await?;
                } else {
                    // No new value - rename the secret in Vault
                    if let Some(new_value) =
                        rename_vault_secret(&db, &w_id, path, npath, &old.value).await?
                    {
                        // Update the variable's value to point to the new Vault path
                        sqlb.set_str("value", &new_value);
                        has_sql_updates = true;
                    }
                }
            }

            if let Some(v) = linked_resource {
                let v = v.map(|old_v| {
                    replace_path(old_v, &format!("$var:{path}"), &format!("$var:{npath}"))
                });
                sqlx::query!(
                    "UPDATE resource SET path = $1, value = $2, edited_at = now() WHERE path = $3 AND workspace_id = $4",
                    npath,
                    v,
                    path,
                    w_id
                )
                .execute(&mut *tx)
                .await?;
            }

            sqlx::query!(
                "UPDATE native_trigger SET connection_path = $1 WHERE workspace_id = $2 AND connection_path = $3",
                npath,
                w_id,
                path
            )
            .execute(&mut *tx)
            .await?;

            sqlx::query!(
                "UPDATE workspace_integrations SET resource_path = $1 WHERE workspace_id = $2 AND resource_path = $3",
                npath,
                w_id,
                path
            )
            .execute(&mut *tx)
            .await?;

            sqlx::query!(
                "UPDATE ws_specific SET path = $1 WHERE workspace_id = $2 AND item_kind = 'variable' AND path = $3",
                npath,
                w_id,
                path
            )
            .execute(&mut *tx)
            .await?;

            // The linked resource at the same path is renamed above; move
            // its ws_specific 'resource' marker too so an explicitly-flagged
            // resource doesn't lose its ws_specific status on rename and
            // doesn't leave a stale marker at the old path. Symmetric with
            // update_resource's rename block.
            sqlx::query!(
                "UPDATE ws_specific SET path = $1 WHERE workspace_id = $2 AND item_kind = 'resource' AND path = $3",
                npath,
                w_id,
                path
            )
            .execute(&mut *tx)
            .await?;
        }
    }

    let npath = if has_sql_updates {
        sqlb.set("edited_at", "now()");
        sqlb.set_str("edited_by", &authed.username);
        sqlb.returning("path");
        let sql = sqlb.sql().map_err(|e| Error::internal_err(e.to_string()))?;
        let npath_o: Option<String> = sqlx::query_scalar(&sql)
            .fetch_optional(&mut *tx)
            .await
            .map_err(sanitize_db_error)?;
        not_found_if_none(npath_o, "Variable", path)?
    } else {
        // `has_sql_updates` is guaranteed true whenever `ns.path` is provided
        // (set unconditionally above when ns.path is Some). So this branch
        // only runs for non-rename edits (e.g. labels-only or ws_specific-only)
        // and the rename-side queries (secret table, variable_history,
        // ws_specific path UPDATE) in the rename block above are skipped.
        debug_assert!(
            ns.path.is_none(),
            "has_sql_updates should be true when ns.path is Some"
        );
        let exists = sqlx::query_scalar::<_, bool>(
            "SELECT EXISTS(SELECT 1 FROM variable WHERE path = $1 AND workspace_id = $2)",
        )
        .bind(path)
        .bind(&w_id)
        .fetch_one(&mut *tx)
        .await?;
        not_found_if_none(
            if exists { Some(path.to_string()) } else { None },
            "Variable",
            path,
        )?
    };

    if let Some(nlabels) = &ns.labels {
        sqlx::query!(
            "UPDATE variable SET labels = $1, edited_at = now(), edited_by = $4 WHERE path = $2 AND workspace_id = $3",
            nlabels as &[String],
            &npath,
            &w_id,
            &authed.username
        )
        .execute(&mut *tx)
        .await?;
    }

    if let Some(ws_specific) = ns.ws_specific {
        if ws_specific {
            sqlx::query!(
                "INSERT INTO ws_specific (workspace_id, item_kind, path) VALUES ($1, 'variable', $2) ON CONFLICT DO NOTHING",
                w_id,
                &npath,
            )
            .execute(&mut *tx)
            .await?;
        } else {
            sqlx::query!(
                "DELETE FROM ws_specific WHERE workspace_id = $1 AND item_kind = 'variable' AND path = $2",
                w_id,
                &npath,
            )
            .execute(&mut *tx)
            .await?;
        }
    }

    let mut unlinked_account = None;
    if ns.unlink_account {
        unlinked_account = sqlx::query_scalar!(
            "UPDATE variable v SET account = NULL FROM variable o
             WHERE o.workspace_id = v.workspace_id AND o.path = v.path
               AND v.workspace_id = $1 AND v.path = $2 AND v.account IS NOT NULL
             RETURNING o.account",
            w_id,
            &npath,
        )
        .fetch_optional(&mut *tx)
        .await?
        .flatten();
    }

    audit_log(
        &mut *tx,
        &authed,
        "variables.update",
        ActionKind::Update,
        &w_id,
        Some(path),
        None,
    )
    .await?;

    tx.commit().await?;
    delete_unlinked_account(&db, &w_id, unlinked_account).await;

    // Detect if this was a rename operation
    let old_path_if_renamed = if npath != path { Some(path) } else { None };

    // On rename the old-path draft orphans (see resources.rs); the linked resource
    // renames alongside the variable, so its old-path draft orphans too.
    if let Some(old_path) = old_path_if_renamed {
        delete_own_draft_for_path(
            &db,
            &w_id,
            UserDraftItemKind::Variable,
            old_path,
            &authed.email,
        )
        .await?;
        delete_own_draft_for_path(
            &db,
            &w_id,
            UserDraftItemKind::Resource,
            old_path,
            &authed.email,
        )
        .await?;
    }

    handle_deployment_metadata(
        &authed.email,
        &authed.username,
        &db,
        &w_id,
        DeployedObject::Variable { path: npath.clone(), parent_path: Some(path.to_string()) },
        None,
        true,
        old_path_if_renamed,
    )
    .await?;

    webhook.send_message(
        w_id.clone(),
        WebhookMessage::UpdateVariable {
            workspace: w_id,
            old_path: path.to_owned(),
            new_path: npath.clone(),
        },
    );

    Ok(format!("variable {} updated (npath: {:?})", path, npath))
}

fn replace_path(v: serde_json::Value, path: &str, npath: &str) -> Value {
    match v {
        Value::Object(v) => Value::Object(
            v.into_iter()
                .map(|(k, v)| (k, replace_path(v, path, npath)))
                .collect(),
        ),
        Value::Array(arr) => Value::Array(
            arr.into_iter()
                .map(|v| replace_path(v, path, npath))
                .collect(),
        ),
        Value::String(s) if s == path => Value::String(npath.to_owned()),
        _ => v,
    }
}

/// Emit the `variables.decrypt_secret` audit event for a secret-variable read. Run on both
/// the cache-miss and cache-hit paths so `allow_cache` never skips secret-access auditing.
async fn audit_decrypt_secret(
    db_with_opt_authed: &DbWithOptAuthed<'_, ApiAuthed>,
    w_id: &str,
    path: &str,
) -> Result<()> {
    let mut tx = db_with_opt_authed.db().begin().await?;
    audit_log(
        &mut *tx,
        db_with_opt_authed,
        "variables.decrypt_secret",
        ActionKind::Execute,
        w_id,
        Some(path),
        None,
    )
    .await?;
    tx.commit().await?;
    Ok(())
}

pub async fn get_value_internal<'a>(
    db_with_opt_authed: &'a DbWithOptAuthed<'a, ApiAuthed>,
    w_id: &str,
    path: &str,
    allow_cache: bool,
) -> Result<String> {
    get_value_checked(
        db_with_opt_authed,
        w_id,
        path,
        allow_cache,
        false,
        SecretReadAudit::EveryRead,
    )
    .await
}

/// How a secret read reaches the audit log.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum SecretReadAudit {
    EveryRead,
    /// Audit the first read, any read returning a different value, and otherwise one read per
    /// [`PERIODIC_SECRET_AUDIT_INTERVAL`]. A read that fails leaves no row. Only for a server loop
    /// reading as the system: a read made for a user or a job must leave its own row.
    Periodic,
}

const PERIODIC_SECRET_AUDIT_INTERVAL: std::time::Duration = std::time::Duration::from_secs(3600);

lazy_static::lazy_static! {
    /// Digest of the value and time of the last audited [`SecretReadAudit::Periodic`] read, per
    /// workspace and path. An evicted entry only costs an extra audit row.
    static ref PERIODIC_SECRET_AUDITS: quick_cache::sync::Cache<String, ([u8; 32], std::time::Instant)> =
        quick_cache::sync::Cache::new(1000);
}

async fn audit_periodic_secret_read(
    db_with_opt_authed: &DbWithOptAuthed<'_, ApiAuthed>,
    w_id: &str,
    path: &str,
    value: &str,
) -> Result<()> {
    use sha2::{Digest, Sha256};

    let key = crate::var_resource_cache::cache_key(w_id, path);
    let digest: [u8; 32] = Sha256::digest(value.as_bytes()).into();
    let audited = PERIODIC_SECRET_AUDITS
        .get(&key)
        .is_some_and(|(last, at)| last == digest && at.elapsed() < PERIODIC_SECRET_AUDIT_INTERVAL);
    if !audited {
        audit_decrypt_secret(db_with_opt_authed, w_id, path).await?;
        PERIODIC_SECRET_AUDITS.insert(key, (digest, std::time::Instant::now()));
    }
    Ok(())
}

/// [`get_value_internal`], refusing a secret before it is decrypted or audited when
/// `refuse_secret` (see [`caller_may_load_secrets`]).
pub async fn get_value_checked<'a>(
    db_with_opt_authed: &'a DbWithOptAuthed<'a, ApiAuthed>,
    w_id: &str,
    path: &str,
    allow_cache: bool,
    refuse_secret: bool,
    audit: SecretReadAudit,
) -> Result<String> {
    // A fork job's read is decided by live's rule at the moment it reads.
    let allow_cache = allow_cache
        && !crate::resources::is_fork_job(
            db_with_opt_authed.db(),
            w_id,
            db_with_opt_authed.authed(),
        )
        .await?;
    // Scope the cache to the caller's full authorization identity (not just email): the
    // cached value is the decrypted variable, resolved under this caller's RLS context.
    let cache_identity = allow_cache.then(|| match db_with_opt_authed.authed() {
        Some(authed) => auth_identity(authed),
        None => format!("\0system:{}", db_with_opt_authed.email()),
    });

    if let Some(identity) = cache_identity.as_deref() {
        if let Some(cached) = get_cached_variable(&w_id, &path, identity) {
            if cached.is_secret && refuse_secret {
                return Err(secret_load_refused(path));
            }
            // A cache hit must be observably equivalent to a miss: re-run the per-read side
            // effects a secret read performs (the `variables.decrypt_secret` audit and
            // running-job secret registration) so `allow_cache` never silently skips them.
            if cached.is_secret {
                match audit {
                    SecretReadAudit::EveryRead => {
                        audit_decrypt_secret(db_with_opt_authed, &w_id, &path).await?
                    }
                    SecretReadAudit::Periodic => {
                        audit_periodic_secret_read(db_with_opt_authed, &w_id, &path, &cached.value)
                            .await?
                    }
                }
                if !cached.value.is_empty() {
                    windmill_common::sensitive_log_masks::register_secret_for_all_running_jobs(
                        &cached.value,
                    );
                }
            }
            return Ok(cached.value);
        }
    }

    let variable = fetch_variable(db_with_opt_authed, w_id, path, refuse_secret).await?;
    if variable.is_secret {
        match fork_variable_override(
            db_with_opt_authed.db(),
            w_id,
            path,
            db_with_opt_authed.authed(),
        )
        .await?
        {
            ForkVariable::Own => (),
            ForkVariable::Value(v) => {
                audit_decrypt_secret(db_with_opt_authed, &w_id, &variable.path).await?;
                if !v.is_empty() {
                    windmill_common::sensitive_log_masks::register_secret_for_all_running_jobs(&v);
                }
                return Ok(v);
            }
            ForkVariable::Live { workspace, path, in_live } => {
                let variable = fetch_variable(&in_live, &workspace, &path, refuse_secret).await?;
                return decrypt_variable(&in_live, &workspace, variable, None).await;
            }
        }
    }
    decrypt_variable(
        db_with_opt_authed,
        w_id,
        variable,
        cache_identity.as_deref(),
    )
    .await
}

struct StoredVariable {
    value: String,
    account: Option<i32>,
    is_expired: Option<bool>,
    is_secret: bool,
    path: String,
}

async fn fetch_variable(
    db_with_opt_authed: &DbWithOptAuthed<'_, ApiAuthed>,
    w_id: &str,
    path: &str,
    refuse_secret: bool,
) -> Result<StoredVariable> {
    let mut tx = db_with_opt_authed.begin().await?;
    let variable_o = sqlx::query!(
        "SELECT value::text AS \"value!\", account, (now() > account.expires_at) as is_expired, is_secret, path from variable
        LEFT JOIN account ON variable.account = account.id WHERE variable.path = $1 AND variable.workspace_id = $2", path, w_id
    )
    .fetch_optional(&mut *tx)
    .warn_after_seconds(5)
    .await?;
    drop(tx);

    let variable = if let Some(v) = variable_o {
        StoredVariable {
            value: v.value,
            account: v.account,
            is_expired: v.is_expired,
            is_secret: v.is_secret,
            path: v.path,
        }
    } else {
        explain_variable_perm_error(
            path,
            w_id,
            &db_with_opt_authed.db(),
            db_with_opt_authed.authed(),
        )
        .await?;
        unreachable!()
    };
    if variable.is_secret && refuse_secret {
        return Err(secret_load_refused(path));
    }
    Ok(variable)
}

async fn decrypt_variable(
    db_with_opt_authed: &DbWithOptAuthed<'_, ApiAuthed>,
    w_id: &str,
    variable: StoredVariable,
    cache_identity: Option<&str>,
) -> Result<String> {
    let path = variable.path.as_str();
    if is_withheld(Some(&variable.value)) {
        return Err(withheld_secret_error(path));
    }
    // A reference is resolved on every read, so Vault rotation and allow-list changes apply at once.
    let cacheable = !is_external_ref_value(&variable.value);
    let whole_secret_ref = is_external_ref_value(&variable.value)
        && parse_external_ref(&variable.value).is_ok_and(|r| r.key.is_none());
    let r = if variable.is_secret {
        if audit == SecretReadAudit::EveryRead {
            audit_decrypt_secret(db_with_opt_authed, &w_id, &variable.path).await?;
        }

        let value = variable.value;
        let resolved = if variable.is_expired.unwrap_or(false) && variable.account.is_some() {
            #[cfg(feature = "oauth2")]
            {
                crate::oauth_refresh_oss::_refresh_token(
                    &variable.path,
                    &w_id,
                    variable.account.unwrap(),
                    db_with_opt_authed.db(),
                    false,
                )
                .await?
            }
            #[cfg(not(feature = "oauth2"))]
            return Err(Error::internal_err("Require oauth2 feature".to_string()));
        } else if !value.is_empty() {
            // Use secret backend for decryption (supports both DB and Vault)
            get_secret_value(db_with_opt_authed.db(), &w_id, &variable.path, &value).await?
        } else {
            "".to_string()
        };
        if audit == SecretReadAudit::Periodic {
            audit_periodic_secret_read(db_with_opt_authed, &w_id, &variable.path, &resolved)
                .await?;
        }
        resolved
    } else {
        variable.value
    };

    if variable.is_secret && !r.is_empty() {
        if whole_secret_ref {
            windmill_common::sensitive_log_masks::register_secret_and_fields_for_all_running_jobs(
                &r,
            );
        } else {
            windmill_common::sensitive_log_masks::register_secret_for_all_running_jobs(&r);
        }
    }

    // Cache the result when explicitly allowed. Secrets are cached too: their per-read side
    // effects (audit + running-job registration) are re-run on a hit (see the hit path above),
    // and `is_secret` is stored so the hit knows to do so.
    if let Some(identity) = cache_identity.filter(|_| cacheable) {
        cache_variable(
            &w_id,
            &path,
            identity,
            CachedVariable { value: r.clone(), is_secret: variable.is_secret },
        );
    }

    Ok(r)
}

#[cfg(test)]
mod tests {
    use super::*;
    use magic_crypt::MagicCryptTrait;

    #[test]
    fn accepts_real_workspace_ciphertext() {
        // The exact shape produced by `encrypt` (AES-256-CBC, base64).
        let mc = magic_crypt::new_magic_crypt!("a-test-workspace-key", 256);
        for plain in [
            "",
            "original-secret",
            "some: plaintext\n",
            "a".repeat(500).as_str(),
        ] {
            let ciphertext = mc.encrypt_str_to_base64(plain);
            assert!(
                validate_already_encrypted_secret("f/x/cfg", &ciphertext).is_ok(),
                "should accept genuine ciphertext for plaintext {plain:?}: {ciphertext}"
            );
        }
    }

    #[test]
    fn rejects_plaintext_mislabeled_as_encrypted() {
        // Plaintext mislabeled as encrypted: storing it verbatim would make the
        // variable undecryptable on every read, so it must be rejected.
        for plaintext in [
            "some: plaintext\n",
            "original-secret",
            "hunter2",
            "{\"a\": 1}",
            "not base64!!",
            " leading-space",
        ] {
            assert!(
                validate_already_encrypted_secret("f/x/cfg", plaintext).is_err(),
                "should reject plaintext mislabeled as encrypted: {plaintext:?}"
            );
        }
    }

    #[test]
    fn rejects_empty_and_non_block_aligned() {
        // Valid base64 but not a whole number of AES blocks -> cannot be our ciphertext.
        assert!(validate_already_encrypted_secret("p", "").is_err());
        assert!(validate_already_encrypted_secret("p", "dGVzdA==").is_err()); // "test" -> 4 bytes
    }

    #[test]
    fn passes_through_external_backend_markers() {
        // External secret backends store $-prefixed markers, not workspace ciphertext.
        for marker in [
            "$vault:f/x/cfg",
            "$aws_sm:f/x/cfg",
            "$azure_kv:f/x/cfg",
            "$http_store:f/x/cfg",
        ] {
            assert!(validate_already_encrypted_secret("f/x/cfg", marker).is_ok());
        }
    }
}
