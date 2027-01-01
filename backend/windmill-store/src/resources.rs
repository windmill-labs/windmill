/*
 * Author: Ruben Fiszel
 * Copyright: Windmill Labs, Inc 2022
 * This file and its contents are licensed under the AGPLv3 License.
 * Please see the included NOTICE for copyright information and
 * LICENSE-AGPL for a copy of the license.
 */

use dashmap::DashMap;
use std::collections::{HashMap, HashSet};
use std::net::IpAddr;
use std::sync::LazyLock;

use windmill_api_auth::{
    build_scope_path_predicate, check_scopes, maybe_refresh_folders, require_owner_of_path,
    require_super_admin_email, ApiAuthed, Tokened,
};
use windmill_common::db::DB;
use windmill_common::jobs::HubNaming;
use windmill_common::per_minute_counter::PerMinuteCounter;
use windmill_common::scopes::ScopeDefinition;
use windmill_common::ssrf::{
    is_private_ip, private_git_host_allowed, private_git_host_hint, GitRemoteCaller,
};
use windmill_common::workspaces::{check_deploy_rules, operator_can_draft, RuleCheckResult};

use crate::deploy_rules::check_runtime_write_deploy_rules;
use crate::secret_backend_ext::{
    http_store_rename_error, is_http_store_stored_value, rename_vault_secret,
};
use crate::var_resource_cache::{auth_identity, cache_resource, get_cached_resource};
use crate::variables::{access_denied_message, folder_perms_of};
use windmill_common::utils::{
    check_proper_path, check_proper_type_name, escape_ilike_pattern, sanitize_db_error,
    BulkDeleteRequest,
};
use windmill_common::webhook::{WebhookMessage, WebhookShared};

use axum::{
    body::Body,
    extract::{Extension, Path, Query},
    response::Response,
    routing::{delete, get, post},
    Json, Router,
};
use futures::future::try_join_all;
use hyper::{header, StatusCode};
use serde::{Deserialize, Serialize};
use serde_json::{value::RawValue, Value};
use sql_builder::{bind::Bind, quote, SqlBuilder};
use sqlx::{Acquire, FromRow, Postgres, Transaction};
use std::process::Stdio;
use tokio::process::Command;
use uuid::Uuid;
use windmill_audit::audit_oss::{audit_log, AuditAuthorable};
use windmill_audit::ActionKind;
use windmill_common::{
    db::{DbWithOptAuthed, UserDB},
    error::{self, Error, JsonResult, Result},
    get_database_url,
    user_drafts::{
        delete_all_drafts_for_path, delete_draft_only_for_path, delete_own_draft_for_path,
        fetch_draft_only, fetch_draft_only_list_rows, maybe_overlay_draft, UserDraftItemKind,
        WithDraftOverlay, WithDraftQuery,
    },
    utils::{not_found_if_none, paginate, require_admin, Pagination, StripPath},
    variables,
    worker::{CLOUD_HOSTED, WINDMILL_DIR},
    PgDatabase,
};

use async_recursion::async_recursion;
use windmill_git_sync::{handle_deployment_metadata, DeployedObject};

pub fn workspaced_service() -> Router {
    Router::new()
        .route("/list", get(list_resources))
        .route("/list_search", get(list_search_resources))
        .route("/list_names/{type}", get(list_names))
        .route("/get/{*path}", get(get_resource))
        .route("/exists/{*path}", get(exists_resource))
        .route("/get_value/{*path}", get(get_resource_value))
        .route(
            "/get_value_interpolated/{*path}",
            get(get_resource_value_interpolated),
        )
        .route("/update/{*path}", post(update_resource))
        .route("/update_value/{*path}", post(update_resource_value))
        .route(
            "/history/p/{*path}",
            get(get_resource_history).delete(clear_resource_history),
        )
        .route("/history/v/{id}", get(get_resource_version))
        .route("/history/restore/v/{id}", post(restore_resource_version))
        .route("/delete/{*path}", delete(delete_resource))
        .route("/delete_bulk", delete(delete_resources_bulk))
        .route("/create", post(create_resource))
        .route("/git_commit_hash/{*path}", get(get_git_commit_hash))
        .route("/type/list", get(list_resource_types))
        .route("/type/listnames", get(list_resource_types_names))
        .route("/type/resource_counts", get(list_resource_counts_by_type))
        .route("/type/hub/info", get(list_hub_resource_type_info))
        .route("/type/hub/pick/{name}", post(pick_hub_resource_type))
        .route("/type/get/{name}", get(get_resource_type))
        .route("/type/exists/{name}", get(exists_resource_type))
        .route("/type/update/{name}", post(update_resource_type))
        .route("/type/delete/{name}", delete(delete_resource_type))
        .route(
            "/file_resource_type_to_file_ext_map",
            get(file_resource_ext_to_resource_type),
        )
        .route("/type/create", post(create_resource_type))
}

pub fn public_service() -> Router {
    Router::new().route("/custom_component/{name}", get(custom_component))
}

#[derive(FromRow, Serialize, Deserialize)]
pub struct ResourceType {
    pub workspace_id: String,
    pub name: String,
    pub schema: Option<serde_json::Value>,
    pub description: Option<String>,
    pub created_by: Option<String>,
    pub edited_at: Option<chrono::DateTime<chrono::Utc>>,
    pub format_extension: Option<String>,
    pub is_fileset: bool,
    /// The name the product goes by (`gsheets` is "Google Sheets"), null where nobody named it.
    /// Skipped when absent, so the type files of a synced repo gain nothing until one is set.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub display_name: Option<String>,
    /// Set by the hub sync. Skipped when false, for the same reason as `display_name`.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub deprecated: bool,
}

#[derive(Deserialize)]
pub struct CreateResourceType {
    pub name: String,
    pub schema: Option<serde_json::Value>,
    pub description: Option<String>,
    pub format_extension: Option<String>,
    pub is_fileset: Option<bool>,
    pub display_name: Option<String>,
}

#[derive(Deserialize)]
pub struct EditResourceType {
    pub schema: Option<serde_json::Value>,
    pub description: Option<String>,
    pub is_fileset: Option<bool>,
    /// Doubly optional so an edit can distinguish the two things a plain
    /// `Option` conflates: an absent field leaves the extension alone, while an
    /// explicit `null` clears it. A hub pull relies on both — a type that stops
    /// being a file type has to stop being one locally too.
    #[serde(
        default,
        deserialize_with = "windmill_common::more_serde::double_option"
    )]
    pub format_extension: Option<Option<String>>,
    /// Doubly optional for the same reason. A push from a CLI that predates the field omits it,
    /// and must not clear a name the hub set.
    #[serde(
        default,
        deserialize_with = "windmill_common::more_serde::double_option"
    )]
    pub display_name: Option<Option<String>>,
}

#[derive(FromRow, Serialize, Deserialize)]
pub struct Resource {
    pub workspace_id: String,
    pub path: String,
    pub value: Option<serde_json::Value>,
    pub description: Option<String>,
    pub resource_type: String,
    pub extra_perms: serde_json::Value,
    pub created_by: Option<String>,
    pub edited_at: Option<chrono::DateTime<chrono::Utc>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub labels: Option<Vec<String>>,
}

#[derive(FromRow, Serialize, Deserialize)]
pub struct ListableResource {
    pub workspace_id: String,
    pub path: String,
    pub value: Option<serde_json::Value>,
    pub description: Option<String>,
    pub resource_type: String,
    pub extra_perms: serde_json::Value,
    pub created_by: Option<String>,
    pub edited_at: Option<chrono::DateTime<chrono::Utc>>,
    pub is_linked: Option<bool>,
    pub is_refreshed: Option<bool>,
    pub is_oauth: Option<bool>,
    pub is_expired: Option<bool>,
    pub refresh_error: Option<String>,
    pub account: Option<i32>,
    /// The OAuth scopes the linked account was connected with.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub scopes: Option<Vec<String>>,
    /// The OAuth client the linked account refreshes through, which a reconnect goes through
    /// again (a `_sandbox` client included).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub client: Option<String>,
    /// The linked account came through the workspace's own OAuth app, which a reconnect uses
    /// again.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub is_workspace_integration: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub labels: Option<Vec<String>>,
    /// Labels inherited from the parent folder, computed at read time.
    #[sqlx(default)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub inherited_labels: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ws_specific: Option<bool>,
    /// `Some(true)` only on synthesized draft-only rows; `None` on deployed rows.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[sqlx(default)]
    pub draft_only: Option<bool>,
    /// True when the authed user has a per-user draft at this path (drives the
    /// `*` suffix on the resources page).
    #[serde(skip_serializing_if = "Option::is_none")]
    #[sqlx(default)]
    pub is_draft: Option<bool>,
}

/// A row of the resource listing: the resource as a single read returns it, plus what only the
/// listing carries.
#[derive(FromRow, Serialize)]
pub struct ListedResource {
    #[sqlx(flatten)]
    #[serde(flatten)]
    pub resource: ListableResource,
    /// An `ai_agent`'s `memory` setting, the one part of its value a listing shows: whether it
    /// keeps a conversation decides how it is offered. `value` stays unlisted for every type.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[sqlx(default)]
    pub agent_memory: Option<serde_json::Value>,
    /// On a draft-only row, the path its editor has staged when it differs from the storage path
    /// (a new item parked at `u/{user}/draft_{uuid}`), as the other kinds' listings report it.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[sqlx(default)]
    pub draft_path: Option<String>,
    /// The linked OAuth account's grant: `client_credentials` connects as the app, anything
    /// else as the user who connected it.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[sqlx(default)]
    pub grant_type: Option<String>,
}

#[derive(Deserialize)]
pub struct CreateResource {
    pub path: String,
    pub value: Option<Box<RawValue>>,
    pub description: Option<String>,
    pub resource_type: String,
    pub labels: Option<Vec<String>>,
    #[serde(default)]
    pub ws_specific: Option<bool>,
    /// `ai_agent` only: keep the identity `value.on_behalf_of` names, for a caller allowed to
    /// (see `resolve_agent_on_behalf_of`).
    #[serde(default)]
    pub preserve_on_behalf_of: Option<bool>,
}
#[derive(Deserialize)]
struct EditResource {
    path: Option<String>,
    description: Option<String>,
    value: Option<Box<RawValue>>,
    resource_type: Option<String>,
    labels: Option<Vec<String>>,
    ws_specific: Option<bool>,
    preserve_on_behalf_of: Option<bool>,
}

#[derive(Deserialize)]
pub struct ListResourceQuery {
    pub resource_type: Option<String>,
    pub resource_type_exclude: Option<String>,
    pub path_start: Option<String>,
    pub path: Option<String>,
    pub description: Option<String>,
    // filter by matching a subset of the value using base64 encoded json subset
    pub value: Option<String>,
    pub broad_filter: Option<String>,
    pub label: Option<String>,
    /// When true, append per-user draft-only rows; picker callers leave it off
    /// to stay deployed-only. See list synthesis in scripts.rs.
    pub include_draft_only: Option<bool>,
    /// Only the `ai_agent` resources the authed user starred.
    pub starred_only: Option<bool>,
}

#[derive(Serialize, FromRow)]
pub struct NamePath {
    name: String,
    path: String,
}
async fn list_names(
    authed: ApiAuthed,
    Path((w_id, rt)): Path<(String, String)>,
    Extension(user_db): Extension<UserDB>,
) -> JsonResult<Vec<NamePath>> {
    let mut tx = user_db.begin(&authed).await?;
    let allowed = build_scope_path_predicate(&authed, "resources", "read");
    let rows = sqlx::query!(
        "SELECT value->>'name' as name, path from resource WHERE resource_type = $1 AND workspace_id = $2",
        rt,
        &w_id
    )
    .fetch_all(&mut *tx)
    .await?
    .into_iter()
    .filter_map(|x| x.name.map(|name| NamePath { name, path: x.path }))
    .filter(|np| allowed(&np.path))
    .collect::<Vec<_>>();
    tx.commit().await?;
    Ok(Json(rows))
}

#[derive(Serialize, FromRow)]
pub struct SearchResource {
    path: String,
    /// Pretty-printed JSON, capped at `SEARCH_RESOURCE_VALUE_MAX_CHARS`.
    value: String,
    truncated: bool,
}

/// This route hands the browser every readable resource's value at once and the client keeps
/// them all in memory, so without a cap a workspace of large JSON resources sends tens of MB
/// and freezes the tab. Content search only fuzzy-matches and previews a few lines of each.
/// The value is spelled out in `listSearchResource`'s openapi.yaml description; change both.
const SEARCH_RESOURCE_VALUE_MAX_CHARS: i32 = 4000;

async fn list_search_resources(
    authed: ApiAuthed,
    Path(w_id): Path<String>,
    Extension(user_db): Extension<UserDB>,
    Extension(db): Extension<DB>,
) -> JsonResult<Vec<SearchResource>> {
    // Values are searched in bulk here, where the "In forks" rule cannot be applied per item.
    if authed.job_id.is_some() && git_fork_access::is_model_fork(&db, &w_id).await? {
        return Err(Error::PermissionDenied(
            "Searching resource values is not available to jobs in forks".to_string(),
        ));
    }
    let mut tx = user_db.begin(&authed).await?;
    let n = 1000;

    let allowed = build_scope_path_predicate(&authed, "resources", "read");
    let rows = sqlx::query_as!(
        SearchResource,
        // `OFFSET 0` fences the subquery so the planner cannot pull it up: without it
        // jsonb_pretty is inlined into both the left() and the length(), serializing
        // every value twice.
        r#"SELECT resource.path,
                  COALESCE(left(pretty.value, $3), '') as "value!",
                  COALESCE(length(pretty.value) > $3, false) as "truncated!"
           FROM resource, LATERAL (SELECT jsonb_pretty(resource.value) as value OFFSET 0) pretty
           WHERE workspace_id = $1 LIMIT $2"#,
        &w_id,
        n,
        SEARCH_RESOURCE_VALUE_MAX_CHARS
    )
    .fetch_all(&mut *tx)
    .await?
    .into_iter()
    .filter(|r| allowed(&r.path))
    .collect::<Vec<_>>();
    tx.commit().await?;
    Ok(Json(rows))
}

async fn list_resources(
    authed: ApiAuthed,
    Query(lq): Query<ListResourceQuery>,
    Query(pagination): Query<Pagination>,
    Extension(user_db): Extension<UserDB>,
    Extension(db): Extension<DB>,
    Path(w_id): Path<String>,
) -> JsonResult<Vec<ListedResource>> {
    let (per_page, offset) = paginate(pagination);

    let mut sqlb = SqlBuilder::select_from("resource")
        .fields(&[
            "resource.workspace_id",
            "resource.path",
            "null::JSONB as value",
            "resource.description",
            "resource_type",
            "resource.extra_perms",
            "(now() > account.expires_at) as is_expired",
            RESOURCE_IS_LINKED_SQL,
            "account.refresh_token != '' as is_refreshed",
            "variable.is_oauth",
            "variable.account",
            "account.refresh_error",
            "account.grant_type",
            "account.scopes",
            "account.client",
            "account.is_workspace_integration",
            "resource.created_by",
            "resource.edited_at",
            "resource.labels",
            "folder_labels(resource.workspace_id, resource.path) as inherited_labels",
            "ws_specific.path IS NOT NULL as ws_specific",
            "CASE WHEN resource.resource_type = 'ai_agent' THEN resource.value->'memory' END as agent_memory",
        ])
        // Scalar EXISTS flags the authed user's per-user draft without fanning rows out.
        .field(
            &"EXISTS(SELECT 1 FROM draft WHERE draft.workspace_id = resource.workspace_id \
              AND draft.path = resource.path AND draft.typ = 'resource' \
              AND draft.email = ?) as is_draft"
                .bind(&authed.email),
        )
        .left()
        .join("variable")
        .on("variable.path = resource.path AND variable.workspace_id = resource.workspace_id")
        .left()
        .join("ws_specific")
        .on("ws_specific.path = resource.path AND ws_specific.workspace_id = resource.workspace_id AND ws_specific.item_kind = 'resource'")
        .left()
        .join("account")
        .on("variable.account = account.id AND account.workspace_id = variable.workspace_id")
        .order_by("path", true)
        .and_where("resource.workspace_id = ?".bind(&w_id))
        .offset(offset)
        .limit(per_page)
        .clone();

    if let Some(rt) = &lq.resource_type {
        let resource_type_filters = rt.split(',').collect::<Vec<&str>>();
        if resource_type_filters.len() == 1 {
            sqlb.and_where_eq("resource_type", "?".bind(rt));
        } else {
            let mut list = Vec::new();
            for rt in resource_type_filters {
                let quoted_value = quote(rt);
                list.push(quoted_value);
            }
            sqlb.and_where_in("resource_type", list.as_slice());
        }
    }
    if let Some(rt) = &lq.resource_type_exclude {
        for rt in rt.split(',') {
            sqlb.and_where_ne("resource_type", "?".bind(&rt));
        }
    }

    if let Some(path_start) = &lq.path_start {
        sqlb.and_where_like_left("resource.path", path_start);
    }

    if let Some(path) = &lq.path {
        sqlb.and_where_eq("resource.path", "?".bind(path));
    }

    if let Some(description) = &lq.description {
        let pat = format!("%{}%", escape_ilike_pattern(description));
        sqlb.and_where("resource.description ILIKE ?".bind(&pat));
    }

    if let Some(value) = &lq.value {
        if let Ok(v) = serde_json::from_str::<serde_json::Value>(value) {
            sqlb.and_where("resource.value @> ?".bind(&v.to_string()));
        } else {
            sqlb.and_where("FALSE");
        }
    }

    if let Some(broad_filter) = &lq.broad_filter {
        let pat = format!("%{}%", escape_ilike_pattern(broad_filter));
        // `binds` fills every `?` in one pass; chained `bind`s would re-scan a `?` in the bound value
        sqlb.and_where(
            "(resource.path ILIKE ? OR resource.description ILIKE ? OR resource_type ILIKE ? OR resource.value::text ILIKE ?)"
                .binds(&[&pat]),
        );
    }

    if lq.starred_only.unwrap_or(false) {
        sqlb.and_where(
            "EXISTS(SELECT 1 FROM favorite WHERE favorite.workspace_id = resource.workspace_id \
             AND favorite.path = resource.path AND favorite.favorite_kind = 'agent' AND favorite.usr = ?)"
                .bind(&authed.username),
        );
    }

    if let Some(label) = &lq.label {
        for l in label.split(',') {
            // `binds` fills every `?` in one pass; chained `bind`s would re-scan a `?` in the bound value
            sqlb.and_where(
                "(resource.labels @> ARRAY[?] OR folder_labels(resource.workspace_id, resource.path) @> ARRAY[?])"
                    .binds(&[&l.trim()]),
            );
        }
    }

    let sql = sqlb.sql().map_err(|e| Error::internal_err(e.to_string()))?;
    let mut tx = user_db.begin(&authed).await?;
    let allowed = build_scope_path_predicate(&authed, "resources", "read");
    let mut rows = sqlx::query_as::<_, ListedResource>(&sql)
        .fetch_all(&mut *tx)
        .await?
        .into_iter()
        .filter(|r| allowed(&r.resource.path))
        .collect::<Vec<_>>();

    tx.commit().await?;

    // Append the authed user's draft-only resources; see scripts.rs.
    // `resource_type` / `resource_type_exclude` are deliberately NOT in the bail-out
    // list (the resources page always passes `resource_type_exclude`); they're applied
    // per-row below against the draft JSON's `resource_type` instead.
    if lq.include_draft_only.unwrap_or(false)
        && offset == 0
        && lq.path_start.is_none()
        && lq.path.is_none()
        && lq.description.is_none()
        && lq.value.is_none()
        && lq.broad_filter.is_none()
        && lq.label.is_none()
        && !lq.starred_only.unwrap_or(false)
        && operator_can_draft(&db, &w_id, &authed, UserDraftItemKind::Resource).await?
    {
        let rt_filter: Option<Vec<&str>> = lq
            .resource_type
            .as_deref()
            .map(|s| s.split(',').map(str::trim).collect());
        let rt_exclude: Option<Vec<&str>> = lq
            .resource_type_exclude
            .as_deref()
            .map(|s| s.split(',').map(str::trim).collect());
        let draft_only_rows =
            fetch_draft_only_list_rows(&db, &w_id, &authed.email, UserDraftItemKind::Resource)
                .await?;

        for row in draft_only_rows {
            let v: serde_json::Value =
                serde_json::from_str(row.value.0.get()).unwrap_or(serde_json::Value::Null);
            // ResourceEditor's `ResourceState`: { path, description, args, labels?, wsSpecific, resource_type? }
            // Listed at the draft's key rather than its `path`: an editor keys the draft on the path
            // it opened, which is the only one a draft read can find, while `path` moves on rename.
            // The staged `path` is reported beside it as `draft_path`.
            let path = row.path;
            if !allowed(&path) {
                continue;
            }
            let draft_path = v
                .get("path")
                .and_then(|s| s.as_str())
                .filter(|p| !p.is_empty() && *p != path)
                .map(str::to_string);
            let description = v
                .get("description")
                .and_then(|x| x.as_str())
                .map(|s| s.to_string());
            let value = v.get("args").cloned();
            let resource_type = v
                .get("resource_type")
                .and_then(|x| x.as_str())
                .unwrap_or("")
                .to_string();
            // Mirror the deployed query's resource_type narrowing for the
            // synthesized rows (see the gate comment above).
            if let Some(ref rts) = rt_filter {
                if !rts.contains(&resource_type.as_str()) {
                    continue;
                }
            }
            if let Some(ref excl) = rt_exclude {
                if excl.contains(&resource_type.as_str()) {
                    continue;
                }
            }
            let labels = v.get("labels").and_then(|x| {
                x.as_array().map(|arr| {
                    arr.iter()
                        .filter_map(|s| s.as_str().map(|s| s.to_string()))
                        .collect::<Vec<_>>()
                })
            });
            let ws_specific = v.get("wsSpecific").and_then(|x| x.as_bool());
            let agent_memory = if resource_type == "ai_agent" {
                value.as_ref().and_then(|a| a.get("memory")).cloned()
            } else {
                None
            };

            let resource = ListableResource {
                workspace_id: w_id.clone(),
                path,
                value,
                description,
                resource_type,
                extra_perms: serde_json::Value::Object(serde_json::Map::new()),
                created_by: None,
                edited_at: Some(row.created_at),
                is_linked: None,
                is_refreshed: None,
                is_oauth: None,
                is_expired: None,
                refresh_error: None,
                account: None,
                scopes: None,
                client: None,
                is_workspace_integration: None,
                labels,
                // No deployed row to inherit folder labels from.
                inherited_labels: None,
                ws_specific,
                draft_only: Some(true),
                // Synthesized rows are the authed user's draft.
                is_draft: Some(true),
            };
            rows.push(ListedResource { resource, agent_memory, draft_path, grant_type: None });
        }
    }

    Ok(Json(rows))
}

async fn get_resource(
    authed: ApiAuthed,
    Extension(user_db): Extension<UserDB>,
    Extension(db): Extension<DB>,
    Path((w_id, path)): Path<(String, StripPath)>,
    Query(q): Query<WithDraftQuery>,
) -> JsonResult<WithDraftOverlay> {
    let path = path.to_path();
    check_scopes(&authed, || format!("resources:read:{}", path))?;
    let mut tx = user_db.begin(&authed).await?;

    let resource_o = sqlx::query_as!(
        ListableResource,
        // `null::bool` columns align with the struct fields; deployed rows are never draft-only.
        "SELECT resource.workspace_id, resource.path, resource.value, resource.description,
        resource.resource_type, resource.extra_perms, resource.created_by, resource.edited_at,
        resource.labels,
        folder_labels(resource.workspace_id, resource.path) as \"inherited_labels?\",
        (now() > account.expires_at) as is_expired, account.refresh_token != '' as is_refreshed,
        account.refresh_error, account.scopes as \"scopes?\", account.client as \"client?\",
        account.is_workspace_integration as \"is_workspace_integration?\",
        EXISTS(SELECT 1 FROM variable lv WHERE lv.workspace_id = resource.workspace_id
            AND lv.path = ANY(ARRAY(SELECT substr(r.node #>> '{}', 6)
                FROM jsonb_path_query(resource.value, 'lax $.**') AS r(node)
                WHERE jsonb_typeof(r.node) = 'string' AND (r.node #>> '{}' = '$var:' || resource.path
                 OR starts_with(r.node #>> '{}', '$var:' || resource.path || '_'))))) as is_linked,
        variable.is_oauth as \"is_oauth?\",
        variable.account,
        ws_specific.path IS NOT NULL as ws_specific,
        null::bool as draft_only,
        null::bool as is_draft
        FROM resource
        LEFT JOIN variable ON variable.path = resource.path AND variable.workspace_id = $2
        LEFT JOIN account ON variable.account = account.id AND account.workspace_id = $2
        LEFT JOIN ws_specific ON ws_specific.path = resource.path AND ws_specific.workspace_id = $2 AND ws_specific.item_kind = 'resource'
        WHERE resource.path = $1 AND resource.workspace_id = $2",
        path.to_owned(),
        &w_id
    )
    .fetch_optional(&mut *tx)
    .await?;
    tx.commit().await?;
    if resource_o.is_none() && q.get_draft {
        // No deployed row + `get_draft`: synthesize the response from the draft
        // alone (`no_deployed = true`); see scripts.rs.
        if let Some(overlay) =
            fetch_draft_only(&db, &w_id, &authed.email, UserDraftItemKind::Resource, path).await?
        {
            return Ok(Json(overlay));
        }
    }
    if resource_o.is_none() {
        explain_resource_perm_error(&path, &w_id, &db, &authed).await?;
    }
    let mut resource = not_found_if_none(resource_o, "Resource", path)?;
    if let Some(v) = fork_raw_value(&db, &w_id, path, &authed).await? {
        resource.value = v;
    }
    let overlay = maybe_overlay_draft(
        &db,
        &w_id,
        &authed.email,
        UserDraftItemKind::Resource,
        path,
        q.get_draft,
        resource,
    )
    .await?;
    Ok(Json(overlay))
}

async fn exists_resource(
    authed: ApiAuthed,
    Extension(db): Extension<DB>,
    Path((w_id, path)): Path<(String, StripPath)>,
) -> JsonResult<bool> {
    let path = path.to_path();
    // App embed and guest tokens carry only `resources:run`, which grants resource
    // metadata (this route included) but never values; see `resource_metadata_route_allowed`.
    if let Err(e) = check_scopes(&authed, || format!("resources:read:{}", path)) {
        check_scopes(&authed, || format!("resources:run:{}", path)).map_err(|_| e)?;
    }

    let exists = sqlx::query_scalar!(
        "SELECT EXISTS(SELECT 1 FROM resource WHERE path = $1 AND workspace_id = $2)",
        path,
        w_id
    )
    .fetch_one(&db)
    .await?
    .unwrap_or(false);

    Ok(Json(exists))
}

async fn get_resource_value(
    authed: ApiAuthed,
    Extension(user_db): Extension<UserDB>,
    Extension(db): Extension<DB>,
    Path((w_id, path)): Path<(String, StripPath)>,
) -> JsonResult<Option<serde_json::Value>> {
    let path = path.to_path();
    check_scopes(&authed, || format!("resources:read:{}", path))?;

    let mut tx = user_db.begin(&authed).await?;

    let value_o = sqlx::query_scalar!(
        "SELECT value from resource WHERE path = $1 AND workspace_id = $2",
        path.to_owned(),
        &w_id
    )
    .fetch_optional(&mut *tx)
    .await?;

    tx.commit().await?;
    if value_o.is_none() {
        explain_resource_perm_error(&path, &w_id, &db, &authed).await?;
    }

    let value = not_found_if_none(value_o, "Resource", path)?;
    if let Some(v) = fork_raw_value(&db, &w_id, path, &authed).await? {
        return Ok(Json(v));
    }

    Ok(Json(value))
}

/// Including the resource's and its folder's `extra_perms` in the error is intended, not a
/// leak: who holds access to an item is not secret within a workspace, and it tells the
/// denied caller whom to ask. Keep the maps in the message.
pub async fn explain_resource_perm_error(
    path: &str,
    w_id: &str,
    db: &sqlx::Pool<Postgres>,
    authed: &ApiAuthed,
) -> windmill_common::error::Result<()> {
    let extra_perms = sqlx::query_scalar!(
        "SELECT extra_perms from resource WHERE path = $1 AND workspace_id = $2",
        path,
        w_id
    )
    .fetch_optional(db)
    .await?
    .ok_or_else(|| Error::NotFound(format!("Resource {} not found", path)))?;
    let folder_perms = folder_perms_of(path, w_id, db).await?;
    Err(Error::NotAuthorized(access_denied_message(
        "resource",
        path,
        &extra_perms,
        folder_perms.as_ref().map(Option::as_ref),
        Some(authed),
    )))
}

async fn custom_component(
    Extension(db): Extension<DB>,
    Path((w_id, name)): Path<(String, String)>,
) -> Result<Response> {
    let cc_o = sqlx::query_scalar!(
        "SELECT value->>'js' FROM resource
        WHERE path = $1 AND workspace_id = $2",
        format!("f/app_custom/{name}"),
        &w_id
    )
    .fetch_optional(&db)
    .await?
    .flatten();

    let cc = not_found_if_none(cc_o, "Custom Component", name)?;
    let res = Response::builder().header(header::CONTENT_TYPE, "text/javascript");

    Ok(res.body(Body::from(cc)).unwrap())
}

#[derive(Deserialize)]
pub struct JobInfo {
    pub job_id: Option<Uuid>,
    pub allow_cache: Option<bool>,
}

async fn get_resource_value_interpolated(
    authed: ApiAuthed,
    Extension(user_db): Extension<UserDB>,
    Extension(db): Extension<DB>,
    Tokened { token }: Tokened,
    Path((w_id, path)): Path<(String, StripPath)>,
    Query(job_info): Query<JobInfo>,
) -> JsonResult<Option<serde_json::Value>> {
    let path = path.to_path();
    check_scopes(&authed, || format!("resources:read:{}", path))?;

    if let Some(dbname) = path.strip_prefix("CUSTOM_INSTANCE_DB/") {
        return custom_instance_db_value(&authed, &db, dbname)
            .await
            .map(|v| Json(Some(v)));
    }
    let budget = if crate::variables::caller_may_load_secrets(&db, &w_id, &authed).await? {
        InterpolationBudget::new()
    } else {
        InterpolationBudget::refusing_secrets()
    };
    let db_with_opt_authed =
        DbWithOptAuthed::from_authed(&authed, db.clone(), Some(user_db.clone()));
    interpolate_resource_value(
        &db_with_opt_authed,
        w_id.as_str(),
        path,
        job_info.job_id,
        Some(token.as_str()),
        job_info.allow_cache.unwrap_or(false),
        budget,
    )
    .await
    .map(|success| Json(success))
}

/// The instance database's own credentials for `CUSTOM_INSTANCE_DB/<dbname>`. Only reachable from
/// a route where the caller names that path in their own request: a lookup made on someone's
/// behalf (an app's inputs resolved as its viewer, a resource value's references) must never
/// reach it, so `get_resource_value_interpolated_internal` does not serve it.
pub async fn custom_instance_db_value(
    authed: &ApiAuthed,
    db: &DB,
    dbname: &str,
) -> Result<serde_json::Value> {
    // A job's WM_TOKEN must never reach this superadmin-only path even if it runs on behalf of a
    // superadmin. Read the job provenance from the *authenticated* identity, never a
    // caller-supplied `job_id` param.
    if authed.job_id.is_some() {
        return Err(Error::NotAuthorized(
            "CUSTOM_INSTANCE_DB cannot be resolved from a job token ($WM_TOKEN)".to_string(),
        ));
    }
    if authed.super_admin_withheld {
        return Err(Error::NotAuthorized(
            "CUSTOM_INSTANCE_DB requires a token carrying superadmin rights".to_string(),
        ));
    }
    require_super_admin_email(db, &authed.email).await?;
    let mut pg_creds = PgDatabase::parse_uri(&get_database_url().await?.as_str().await)?;
    pg_creds.dbname = dbname.to_string();
    serde_json::to_value(&pg_creds)
        .map_err(|e| Error::internal_err(format!("Error serializing pg creds: {}", e)))
}

/// Refuses `CUSTOM_INSTANCE_DB/<db>` on a lookup that is not the caller's own request for it.
fn refuse_custom_instance_db(path: &str) -> Result<()> {
    match path.strip_prefix("CUSTOM_INSTANCE_DB/") {
        Some(dbname) => Err(Error::BadRequest(format!(
            "CUSTOM_INSTANCE_DB/{dbname} is resolved only when a superadmin requests it directly. \
             It cannot be an app input or be referenced from another resource; create a \
             postgresql resource with those credentials instead."
        ))),
        None => Ok(()),
    }
}

pub async fn get_resource_value_interpolated_internal<'a>(
    db_with_opt_authed: &'a DbWithOptAuthed<'a, ApiAuthed>,
    workspace: &str,
    path: &str,
    job_id: Option<Uuid>,
    token_for_context: Option<&str>,
    allow_cache: bool,
) -> Result<Option<serde_json::Value>> {
    interpolate_resource_value(
        db_with_opt_authed,
        workspace,
        path,
        job_id,
        token_for_context,
        allow_cache,
        InterpolationBudget::new(),
    )
    .await
}

fn secret_read_audit(budget: &InterpolationBudget) -> crate::variables::SecretReadAudit {
    if budget.is_background_poll() {
        crate::variables::SecretReadAudit::Periodic
    } else {
        crate::variables::SecretReadAudit::EveryRead
    }
}

async fn interpolate_resource_value<'a>(
    db_with_opt_authed: &'a DbWithOptAuthed<'a, ApiAuthed>,
    workspace: &str,
    path: &str,
    job_id: Option<Uuid>,
    token_for_context: Option<&str>,
    allow_cache: bool,
    budget: InterpolationBudget,
) -> Result<Option<serde_json::Value>> {
    refuse_custom_instance_db(path)?;
    // A cached value may hold secrets resolved before the caller's role lost `code`, and a fork
    // job's read is decided by live's rule at the moment it reads.
    let allow_cache = allow_cache
        && !budget.refuses_secrets()
        && !is_fork_job(
            db_with_opt_authed.db(),
            workspace,
            db_with_opt_authed.authed(),
        )
        .await?;
    // Scope the cache to the caller's full authorization identity (not just email): the
    // cached value is already decrypted/interpolated under this caller's RLS context, so it
    // must never be served to a context that resolves to different permissions. Only
    // job-independent values are ever stored (see the write below), so a hit is always safe
    // to return regardless of the current `job_id`.
    let cache_identity = allow_cache.then(|| match db_with_opt_authed.authed() {
        Some(authed) => auth_identity(authed),
        None => format!("\0system:{}", db_with_opt_authed.email()),
    });

    if let Some(identity) = cache_identity.as_deref() {
        if let Some(cached_value) = get_cached_resource(&workspace, &path, identity) {
            return Ok(Some(cached_value));
        }
    }
    use sqlx::Acquire;
    let mut tx = db_with_opt_authed.begin().await?;

    let value_o = sqlx::query_scalar!(
        "SELECT value from resource WHERE path = $1 AND workspace_id = $2",
        path,
        workspace
    )
    .fetch_optional(&mut *tx)
    .await?;
    tx.commit().await?;
    if value_o.is_none() {
        if let Some(authed) = db_with_opt_authed.authed() {
            let db = db_with_opt_authed.db();
            explain_resource_perm_error(path, workspace, db, authed).await?;
        }
    }

    let value = not_found_if_none(value_o, "Resource", path)?;
    let used_job_context = std::sync::atomic::AtomicBool::new(false);
    let value = match fork_override_for(
        db_with_opt_authed.db(),
        workspace,
        ForkItemKind::Resource,
        path,
        db_with_opt_authed.authed(),
    )
    .await?
    {
        Override::NotAFork => value,
        Override::Refused(m) => return Err(Error::PermissionDenied(m)),
        Override::Value(v) => Some(v),
        Override::Live { workspace: live, path: live_path } => {
            return read_live_resource(
                db_with_opt_authed,
                &live,
                &live_path,
                &used_job_context,
                &budget,
            )
            .await
            .map(Some);
        }
    };
    if let Some(value) = value {
        // Track whether interpolation pulled in a `$WM_*` contextual variable. If it did, the
        // result is job-dependent (and may embed `$WM_TOKEN`) and must not be cached; if not,
        // it's job-independent and safe to cache and to serve to any job context.
        let r = transform_json_value_tracked(
            &db_with_opt_authed,
            workspace,
            value,
            &job_id,
            token_for_context,
            0,
            &used_job_context,
            Some(path),
            &budget,
        )
        .await?;
        if let Some(identity) = cache_identity.as_deref() {
            if !used_job_context.load(std::sync::atomic::Ordering::Relaxed) {
                cache_resource(&workspace, &path, identity, r.clone());
            }
        }
        Ok(Some(r))
    } else {
        Ok(None)
    }
}

use windmill_common::workspaces::InterpolationBudget;
pub use windmill_common::workspaces::MAX_RESOURCE_INTERPOLATION_DEPTH;

use windmill_common::git_fork_access_oss::{self as git_fork_access, ForkItemKind, Override};

/// The "In forks" rule of a Git model fork for a read by `authed`. Only a job's token is subject
/// to it: a person browsing the fork reads the fork's own item.
pub async fn fork_override_for(
    db: &DB,
    w_id: &str,
    kind: ForkItemKind,
    path: &str,
    authed: Option<&ApiAuthed>,
) -> Result<Override> {
    let job = authed
        .and_then(|a| a.job_id)
        .map(|job_id| git_fork_access::JobContext { job_id });
    git_fork_access::fork_override(db, w_id, kind, path, job).await
}

/// Whether `authed` is a job of a Git model fork, whose reads no cache may serve.
pub async fn is_fork_job(db: &DB, w_id: &str, authed: Option<&ApiAuthed>) -> Result<bool> {
    Ok(authed.is_some_and(|a| a.job_id.is_some())
        && git_fork_access::is_model_fork(db, w_id).await?)
}

/// The stored (uninterpolated) value a fork job gets under live's rule, `None` when the rule does
/// not apply. Called once the caller's read of the fork's item has been allowed.
async fn fork_raw_value(
    db: &DB,
    w_id: &str,
    path: &str,
    authed: &ApiAuthed,
) -> Result<Option<Option<Value>>> {
    match fork_override_for(db, w_id, ForkItemKind::Resource, path, Some(authed)).await? {
        Override::NotAFork => Ok(None),
        Override::Refused(m) => Err(Error::PermissionDenied(m)),
        Override::Value(v) => Ok(Some(Some(v))),
        Override::Live { workspace, path } => {
            let v = sqlx::query_scalar::<_, Option<Value>>(
                "SELECT value FROM resource WHERE path = $1 AND workspace_id = $2",
            )
            .bind(&path)
            .bind(&workspace)
            .fetch_optional(db)
            .await?;
            Ok(Some(not_found_if_none(v, "Resource", &path)?))
        }
    }
}

/// Live's current value of `path` for a fork job, read the way live reads it: its references
/// resolved in live, secrets masked and audited, OAuth tokens refreshed. The job's own permission
/// to the fork's copy has been checked; live's item is read as the rule allows.
async fn read_live_resource(
    db_with_opt_authed: &DbWithOptAuthed<'_, ApiAuthed>,
    live: &str,
    path: &str,
    used_job_context: &std::sync::atomic::AtomicBool,
    budget: &InterpolationBudget,
) -> Result<Value> {
    let Some(authed) = db_with_opt_authed.authed() else {
        return Err(Error::internal_err(
            "live value read without a job".to_string(),
        ));
    };
    let db = db_with_opt_authed.db();
    let v = sqlx::query_scalar::<_, Option<Value>>(
        "SELECT value FROM resource WHERE path = $1 AND workspace_id = $2",
    )
    .bind(path)
    .bind(live)
    .fetch_optional(db)
    .await?;
    let Some(v) = not_found_if_none(v, "Resource", path)? else {
        return Ok(Value::Null);
    };
    let in_live = DbWithOptAuthed::<ApiAuthed>::DB {
        db: db.clone(),
        audit_author: windmill_common::audit::AuditAuthor::from(authed),
    };
    transform_json_value_tracked(
        &in_live,
        live,
        v,
        &None,
        None,
        0,
        used_job_context,
        Some(path),
        budget,
    )
    .await
}

pub async fn transform_json_value(
    db_with_opt_authed: &DbWithOptAuthed<'_, ApiAuthed>,
    workspace: &str,
    v: Value,
    job_id: &Option<Uuid>,
    token: Option<&str>,
    depth: u8,
) -> Result<Value> {
    // Discard the job-context flag; callers that need it use `transform_json_value_tracked`.
    let used_job_context = std::sync::atomic::AtomicBool::new(false);
    transform_json_value_tracked(
        db_with_opt_authed,
        workspace,
        v,
        job_id,
        token,
        depth,
        &used_job_context,
        None,
        &InterpolationBudget::new(),
    )
    .await
}

/// RLS resolves a reference as the token's user, not as the token: a token scoped to one
/// resource would otherwise read, through that resource, every variable or resource its
/// user can. Job tokens carry no scopes, so what a runnable resolves is unaffected.
/// `resource_path` is the resource being expanded: see [`check_resource_var_ref_scope`].
fn check_interpolation_scope(
    db_with_opt_authed: &DbWithOptAuthed<'_, ApiAuthed>,
    domain: &str,
    path: &str,
    resource_path: Option<&str>,
) -> Result<()> {
    match (db_with_opt_authed.authed(), resource_path) {
        (Some(authed), Some(r)) if domain == "variables" => {
            check_resource_var_ref_scope(authed, r, path)
        }
        (Some(authed), _) => check_scopes(authed, || format!("{domain}:read:{path}")),
        (None, _) => Ok(()),
    }
}

/// The scope a token needs to resolve variable `var_path` referenced by resource
/// `resource_path`: `variables:read` on it, unless it is the resource's own linked secret
/// ([`is_owned_linked_var`]) or a wildcard pattern of the token's `resources:` scopes
/// matches it. An exact path, or a scope naming no path at all, grants no variable: RLS
/// lets the token resolve any variable its user can read.
pub fn check_resource_var_ref_scope(
    authed: &ApiAuthed,
    resource_path: &str,
    var_path: &str,
) -> Result<()> {
    if is_owned_linked_var(resource_path, var_path) {
        return Ok(());
    }
    let denied = match check_scopes(authed, || format!("variables:read:{var_path}")) {
        Ok(()) => return Ok(()),
        Err(e) => e,
    };
    let required = ScopeDefinition::new("variables", "read", None, Some(vec![var_path.into()]));
    let covered = authed.scopes.iter().flatten().any(|scope| {
        let Ok(scope) = ScopeDefinition::from_scope_string(scope) else {
            return false;
        };
        if scope.domain != "resources" {
            return false;
        }
        let patterns = scope
            .resource
            .into_iter()
            .flatten()
            .filter(|r| r.contains('*'))
            .collect::<Vec<_>>();
        !patterns.is_empty()
            && ScopeDefinition::new("variables", &scope.action, None, Some(patterns))
                .includes(&required)
    });
    if covered {
        Ok(())
    } else {
        Err(denied)
    }
}

/// Like [`transform_json_value`], but records into `used_job_context` whether the value
/// contains a `$WM_*` contextual variable (resolved from `job_id`/`token`). A value that did
/// not is job-independent and safe to cache; one that did must not be cached or shared across
/// jobs.
#[async_recursion]
pub async fn transform_json_value_tracked(
    db_with_opt_authed: &DbWithOptAuthed<'_, ApiAuthed>,
    workspace: &str,
    v: Value,
    job_id: &Option<Uuid>,
    token: Option<&str>,
    depth: u8,
    used_job_context: &std::sync::atomic::AtomicBool,
    resource_path: Option<&str>,
    budget: &InterpolationBudget,
) -> Result<Value> {
    if depth >= MAX_RESOURCE_INTERPOLATION_DEPTH {
        return Err(windmill_common::workspaces::interpolation_depth_exceeded());
    }
    match v {
        Value::String(y) if y.starts_with("$var:") => {
            let path = y.strip_prefix("$var:").unwrap();
            check_interpolation_scope(db_with_opt_authed, "variables", path, resource_path)?;
            budget.lookup()?;

            let v = crate::variables::get_value_checked(
                &db_with_opt_authed,
                workspace,
                path,
                false,
                budget.refuses_secrets(),
                secret_read_audit(budget),
            )
            .await?;
            budget.charge_variable(path, v.len())?;
            Ok(Value::String(v))
        }
        Value::String(y) if y.starts_with("$jsonvar:") => {
            let path = y.strip_prefix("$jsonvar:").unwrap();
            check_interpolation_scope(db_with_opt_authed, "variables", path, resource_path)?;
            budget.lookup()?;

            let v = crate::variables::get_value_checked(
                &db_with_opt_authed,
                workspace,
                path,
                false,
                budget.refuses_secrets(),
                secret_read_audit(budget),
            )
            .await?;
            budget.charge_variable(path, v.len())?;
            serde_json::from_str::<Value>(&v).map_err(|e| {
                Error::internal_err(format!("Failed to parse $jsonvar value as JSON: {e}"))
            })
        }
        Value::String(y) if y.starts_with("$res:") => {
            let path = y.strip_prefix("$res:").unwrap();
            if path.split("/").count() < 2 {
                return Err(Error::internal_err(format!(
                    "Invalid resource path: {path}"
                )));
            }
            refuse_custom_instance_db(path)?;
            check_interpolation_scope(db_with_opt_authed, "resources", path, None)?;
            budget.lookup()?;
            if let Some(v) = budget.cached(path)? {
                return Ok(v);
            }
            budget.enter(path)?;
            let mut tx: Transaction<'_, Postgres> = db_with_opt_authed.begin().await?;
            let v = sqlx::query_scalar!(
                "SELECT value from resource WHERE path = $1 AND workspace_id = $2",
                path,
                &workspace
            )
            .fetch_optional(&mut *tx)
            .await?;
            tx.commit().await?;
            let v = not_found_if_none(v, "Resource", path)?;
            let v = match fork_override_for(
                db_with_opt_authed.db(),
                workspace,
                ForkItemKind::Resource,
                path,
                db_with_opt_authed.authed(),
            )
            .await?
            {
                Override::NotAFork => v,
                Override::Refused(m) => return Err(Error::PermissionDenied(m)),
                Override::Value(v) => Some(v),
                Override::Live { workspace: live, path: live_path } => {
                    let v = read_live_resource(
                        db_with_opt_authed,
                        &live,
                        &live_path,
                        used_job_context,
                        budget,
                    )
                    .await?;
                    budget.remember(path, &v);
                    return Ok(v);
                }
            };
            if let Some(v) = v {
                let resolved = transform_json_value_tracked(
                    db_with_opt_authed,
                    workspace,
                    v,
                    job_id,
                    token,
                    depth + 1,
                    used_job_context,
                    Some(path),
                    budget,
                )
                .await?;
                budget.remember(path, &resolved);
                Ok(resolved)
            } else {
                budget.remember(path, &Value::Null);
                Ok(Value::Null)
            }
        }
        // `$WM_*` is the reserved contextual-variable namespace (`$WM_TOKEN`, `$WM_JOB_ID`,
        // ...); its resolved value depends on the job, so a value containing one is
        // job-dependent and must never be cached — including on a no-job read, where the
        // placeholder is left unresolved (caching it would then serve a stale placeholder to a
        // later job read). Any other `$...` string (custom workspace envs, `$5.00`, `$HOME`, jq
        // paths) is NOT interpolated here — it resolves to itself regardless of context and so
        // stays cacheable (handled by the catch-all below). Note: custom workspace envs are
        // intentionally not resolved inside resource values (they remain available to scripts).
        Value::String(y) if y.starts_with("$WM_") => {
            used_job_context.store(true, std::sync::atomic::Ordering::Relaxed);
            let Some(job_id) = *job_id else {
                // No job context to resolve against; leave the placeholder unchanged.
                return Ok(Value::String(y));
            };
            let mut tx = db_with_opt_authed.begin().await?;
            let job = sqlx::query!(
                "SELECT
                    v2_job.permissioned_as_email,
                    v2_job.created_by,
                    v2_job.parent_job,
                    v2_job.permissioned_as,
                    v2_job.runnable_path,
                    CASE WHEN v2_job.trigger_kind = 'schedule'::job_trigger_kind THEN v2_job.trigger END AS schedule_path,
                    CASE WHEN v2_job.trigger_kind = 'ci_test'::job_trigger_kind THEN v2_job.trigger END AS tested_runnable,
                    v2_job.flow_step_id,
                    v2_job.flow_innermost_root_job,
                    v2_job.root_job,
                    v2_job_queue.scheduled_for AS \"scheduled_for: chrono::DateTime<chrono::Utc>\"
                FROM v2_job INNER JOIN v2_job_queue ON v2_job.id = v2_job_queue.id
                WHERE v2_job.id = $1 AND v2_job.workspace_id = $2",
                job_id,
                workspace
            )
            .fetch_optional(&mut *tx)
            .await?;
            tx.commit().await?;

            let job = not_found_if_none(job, "Job", job_id.to_string())?;

            let flow_path = if let Some(uuid) = job.parent_job {
                let mut tx: Transaction<'_, Postgres> = db_with_opt_authed.begin().await?;
                let p = sqlx::query_scalar!("SELECT runnable_path FROM v2_job WHERE id = $1", uuid)
                    .fetch_optional(&mut *tx)
                    .await?
                    .flatten();
                tx.commit().await?;
                p
            } else {
                None
            };

            let variables = variables::get_reserved_variables(
                &db_with_opt_authed.db().into(),
                workspace,
                token.unwrap_or_else(|| "no_token_available"),
                &job.permissioned_as_email,
                &job.created_by,
                &job_id.to_string(),
                &job.permissioned_as,
                job.runnable_path.clone(),
                job.parent_job.map(|x| x.to_string()),
                flow_path,
                job.schedule_path.clone(),
                job.flow_step_id.clone(),
                job.flow_innermost_root_job.map(|x| x.to_string()),
                job.root_job.map(|x| x.to_string()),
                Some(job.scheduled_for.clone()),
                None,
                None,
                job.tested_runnable.clone(),
            )
            .await;

            let name = y.strip_prefix("$").unwrap();

            let value = variables
                .iter()
                .find(|x| x.name == name)
                .map(|x| x.value.clone())
                .unwrap_or_else(|| y);
            Ok(serde_json::json!(value))
        }
        Value::Array(mut arr) if depth <= 2 && arr.len() <= 1000 => {
            for i in 0..arr.len() {
                let val = std::mem::take(&mut arr[i]);
                arr[i] = transform_json_value_tracked(
                    db_with_opt_authed,
                    workspace,
                    val,
                    job_id,
                    token,
                    depth + 1,
                    used_job_context,
                    resource_path,
                    budget,
                )
                .await?;
            }
            Ok(Value::Array(arr))
        }
        Value::Array(arr) => {
            if arr.len() > 1000 {
                tracing::warn!(
                    "Array with {} items exceeds 1000 item limit for variable/resource resolution, skipping",
                    arr.len()
                );
            }
            Ok(Value::Array(arr))
        }
        Value::Object(mut m) => {
            for (a, b) in m.clone().into_iter() {
                let v = transform_json_value_tracked(
                    db_with_opt_authed,
                    workspace,
                    b,
                    job_id,
                    token,
                    depth + 1,
                    used_job_context,
                    resource_path,
                    budget,
                )
                .await?;
                m.insert(a.clone(), v);
            }
            Ok(Value::Object(m))
        }
        a @ _ => Ok(a),
    }
}

/// A value referencing its own resource can never resolve. Longer cycles are left to the
/// read-side depth and work bounds.
fn refuse_self_reference(path: &str, value: Option<&serde_json::Value>) -> Result<()> {
    let own = format!("$res:{path}");
    let mut stack: Vec<&serde_json::Value> = value.into_iter().collect();
    while let Some(v) = stack.pop() {
        match v {
            Value::String(s) if *s == own => {
                return Err(Error::BadRequest(format!(
                    "{path} references itself (`{own}`). Point it at another resource."
                )));
            }
            Value::Array(a) => stack.extend(a),
            Value::Object(m) => stack.extend(m.values()),
            _ => {}
        }
    }
    Ok(())
}

fn parse_raw_value(v: Option<&RawValue>) -> Option<serde_json::Value> {
    v.and_then(|v| serde_json::from_str(v.get()).ok())
}

async fn check_path_conflict<'c>(
    tx: &mut Transaction<'c, Postgres>,
    w_id: &str,
    path: &str,
) -> Result<()> {
    let exists = sqlx::query_scalar!(
        "SELECT EXISTS(SELECT 1 FROM resource WHERE path = $1 AND workspace_id = $2)",
        path,
        w_id
    )
    .fetch_one(&mut **tx)
    .await?
    .unwrap_or(false);
    if exists {
        return Err(Error::BadRequest(format!(
            "Resource {} already exists",
            path
        )));
    }
    return Ok(());
}

/// Resource types the platform writes on its own behalf rather than users editing them:
/// `state` backs `setState` and `cache` backs cached job results, so both are rewritten on
/// every job run. Workspace export skips them for the same reason the `record_resource_version`
/// trigger does; that trigger repeats this list in SQL, so the two have to move together.
pub const INTERNAL_RESOURCE_TYPES: [&str; 2] = ["state", "cache"];

/// Versions retained per resource path. The monitor sweep enforces it eventually; the history
/// endpoint caps its own read at the same number so a burst of writes between two sweeps cannot
/// make the drawer fetch an unbounded list.
pub const MAX_RESOURCE_VERSIONS: i64 = 100;

/// Above any plausible hand-editing cadence, and the rate at which the retained history stops
/// being useful: at this many writes a minute, MAX_RESOURCE_VERSIONS covers only five minutes.
/// Counting is per process, so N servers raise the effective threshold to N times this; erring
/// low is the safe direction for something that only ever logs.
const RESOURCE_WRITE_ADVISORY_PER_MIN: u32 = 20;

/// Writes seen per (workspace, path) per minute. Purely advisory, and deliberately so: nothing
/// is throttled, the count is per process and resets on restart, so it undercounts across
/// servers. That is affordable for a log line and is what keeps this off the write path proper.
static RESOURCE_WRITE_RATES: LazyLock<PerMinuteCounter<(String, String)>> =
    LazyLock::new(PerMinuteCounter::new);

/// Notice a caller rewriting one resource in a loop and point them at a store meant for it.
/// Counts writes rather than versions: an unchanged value records nothing, but it still costs a
/// row rewrite, an audit entry and a webhook, and is still a caller who wants a different store.
fn note_resource_write(w_id: &str, path: &str, resource_type: &str) {
    // `state` and `cache` are rewritten once per job by design. Counting them would fire the
    // advisory hardest on exactly the traffic it is not about, which is how a warning becomes
    // noise people filter out.
    if INTERNAL_RESOURCE_TYPES.contains(&resource_type) {
        return;
    }
    let writes = RESOURCE_WRITE_RATES.increment((w_id.to_string(), path.to_string()));
    // Once per minute per path: `==` rather than `>=` so a sustained loop logs at the crossing
    // and then stays quiet until the bucket rolls over.
    if writes == RESOURCE_WRITE_ADVISORY_PER_MIN {
        tracing::warn!(
            workspace_id = %w_id,
            path = %path,
            "resource written {} times in a minute; each write rewrites the whole value, and a \
             changed one also records a version. High-frequency writes belong in a state resource, \
             object storage, or a datatable.",
            RESOURCE_WRITE_ADVISORY_PER_MIN
        );
    }
}

#[derive(Deserialize)]
struct CreateResourceQuery {
    update_if_exists: Option<bool>,
    #[serde(default)]
    skip_ci_tests: bool,
}
async fn create_resource(
    authed: ApiAuthed,
    Extension(db): Extension<DB>,
    Extension(user_db): Extension<UserDB>,
    Extension(webhook): Extension<WebhookShared>,
    Path(w_id): Path<String>,
    Query(q): Query<CreateResourceQuery>,
    Json(resource): Json<CreateResource>,
) -> Result<(StatusCode, String)> {
    check_scopes(&authed, || format!("resources:write:{}", resource.path))?;
    check_proper_path(&resource.path)?;
    check_proper_type_name(&resource.resource_type)?;
    refuse_self_reference(
        &resource.path,
        parse_raw_value(resource.value.as_deref()).as_ref(),
    )?;
    let only_as_deployed_job = check_runtime_write_deploy_rules(&authed, &w_id, &db).await?;
    // Marking a resource workspace-specific also marks the variables its value links: that
    // changes existing items' configuration.
    if only_as_deployed_job && resource.ws_specific == Some(true) {
        return Err(Error::PermissionDenied(
            "a job may create a resource under the workspace's deploy rules, but not mark it \
             workspace-specific"
                .to_string(),
        ));
    }
    if *CLOUD_HOSTED {
        let nb_resources = sqlx::query_scalar!(
            "SELECT COUNT(*) FROM resource WHERE workspace_id = $1",
            &w_id
        )
        .fetch_one(&db)
        .await?;
        if nb_resources.unwrap_or(0) >= 10000 {
            return Err(Error::BadRequest(
                    "You have reached the maximum number of resources (10000) on cloud. Check your usage in Workspace Settings > General > Cloud Quotas. Contact support@windmill.dev to increase the limit"
                        .to_string(),
                ));
        }
    }
    let authed = maybe_refresh_folders(&resource.path, &w_id, authed, &db).await;

    let parsed_value = resource
        .value
        .as_deref()
        .and_then(|v| serde_json::from_str::<serde_json::Value>(v.get()).ok());
    authorize_value_references(
        &authed,
        &db,
        &user_db,
        &w_id,
        &resource.path,
        parsed_value.as_ref(),
    )
    .await?;
    authorize_azure_devops_reference(&authed, &db, &user_db, &w_id, parsed_value.as_ref()).await?;
    let hub = if resource.value.is_some() && resource.resource_type == "ai_agent" {
        agent_hub_naming(&authed, &db, &w_id, parsed_value.as_ref()).await?
    } else {
        HubNaming::ANY
    };

    let mut tx = user_db.begin(&authed).await?;

    // An upsert over an existing resource rewrites its type and description, which is
    // configuration: a job past the rules only as deployed code may create, not overwrite.
    let update_if_exists = q.update_if_exists.unwrap_or(false) && !only_as_deployed_job;
    if update_if_exists {
        let stored = sqlx::query_scalar!(
            "SELECT resource_type FROM resource WHERE workspace_id = $1 AND path = $2 FOR UPDATE",
            &w_id,
            &resource.path
        )
        .fetch_optional(&mut *tx)
        .await?;
        refuse_product_type_change(stored.as_deref(), &resource.resource_type)?;
    } else {
        check_path_conflict(&mut tx, &w_id, &resource.path).await?;
    }

    let mut res_value = resource.value.unwrap_or_default();
    if resource.resource_type == "ai_agent" {
        res_value = resolve_agent_raw_value(
            &mut tx,
            &authed,
            &db,
            &w_id,
            &resource.path,
            &res_value,
            resource.preserve_on_behalf_of.unwrap_or(false),
            true,
            &hub,
        )
        .await?;
    }
    let raw_json = sqlx::types::Json(res_value.as_ref());

    if update_if_exists {
        // The check above locks nothing when the path is free, so a row created meanwhile is
        // held to the same rule here.
        let written = sqlx::query!(
            "INSERT INTO resource
                (workspace_id, path, value, description, resource_type, created_by, edited_at, labels)
                VALUES ($1, $2, $3, $4, $5, $6, now(), $7) ON CONFLICT (workspace_id, path)
                DO UPDATE SET value = EXCLUDED.value, description = EXCLUDED.description, resource_type = EXCLUDED.resource_type, edited_at = now(), labels = EXCLUDED.labels
                WHERE resource.resource_type = EXCLUDED.resource_type
                    OR NOT (resource.resource_type = ANY($8) OR EXCLUDED.resource_type = ANY($8))",
            w_id,
            resource.path,
            raw_json as sqlx::types::Json<&RawValue>,
            resource.description,
            resource.resource_type,
            authed.username,
            resource.labels.as_deref() as Option<&[String]>,
            &PRODUCT_RESOURCE_TYPES as &[&str]
        )
        .execute(&mut *tx)
        .await
        .map_err(sanitize_db_error)?;
        if written.rows_affected() == 0 {
            let stored = sqlx::query_scalar!(
                "SELECT resource_type FROM resource WHERE workspace_id = $1 AND path = $2 FOR UPDATE",
                &w_id,
                &resource.path
            )
            .fetch_optional(&mut *tx)
            .await?;
            refuse_product_type_change(stored.as_deref(), &resource.resource_type)?;
            return Err(Error::BadRequest(format!(
                "Resource {} changed while it was written, try again",
                resource.path
            )));
        }
    } else {
        // Create-only (the default): DO NOTHING + a row-count guard, so a path that appears between
        // check_path_conflict above and this insert is rejected rather than overwritten. A plain
        // DO UPDATE here would clobber a concurrently-created resource, breaking create-only callers
        // (e.g. Compare & Deploy "Create in <other>").
        let inserted = sqlx::query!(
            "INSERT INTO resource
                (workspace_id, path, value, description, resource_type, created_by, edited_at, labels)
                VALUES ($1, $2, $3, $4, $5, $6, now(), $7) ON CONFLICT (workspace_id, path) DO NOTHING",
            w_id,
            resource.path,
            raw_json as sqlx::types::Json<&RawValue>,
            resource.description,
            resource.resource_type,
            authed.username,
            resource.labels.as_deref() as Option<&[String]>
        )
        .execute(&mut *tx)
        .await
        .map_err(sanitize_db_error)?;
        if inserted.rows_affected() == 0 {
            return Err(Error::BadRequest(format!(
                "Resource {} already exists",
                resource.path
            )));
        }
    }

    // Mirror update_resource: Some(true) inserts, Some(false) clears (only
    // meaningful on the upsert path, since a pure create has no existing row),
    // None leaves the existing flag alone.
    match resource.ws_specific {
        Some(true) => {
            sqlx::query!(
                "INSERT INTO ws_specific (workspace_id, item_kind, path) VALUES ($1, 'resource', $2) ON CONFLICT DO NOTHING",
                w_id,
                resource.path,
            )
            .execute(&mut *tx)
            .await?;

            mark_linked_variables_ws_specific(&mut tx, &authed, &w_id, &resource.path).await?;
        }
        Some(false) if update_if_exists => {
            sqlx::query!(
                "DELETE FROM ws_specific WHERE workspace_id = $1 AND item_kind = 'resource' AND path = $2",
                w_id,
                resource.path,
            )
            .execute(&mut *tx)
            .await?;
        }
        _ => {}
    }

    audit_log(
        &mut *tx,
        &authed,
        "resources.create",
        ActionKind::Create,
        &w_id,
        Some(&resource.path),
        None,
    )
    .await?;
    if authed.is_admin {
        windmill_common::git_sync_oss::approve_github_app_repo(&mut *tx, &w_id, &resource.path)
            .await?;
    }
    tx.commit().await?;

    let app_folder = [
        ("f/app_themes/", "app_themes", "App Themes"),
        ("f/app_custom/", "app_custom", "App Custom Components"),
        ("f/app_groups/", "app_groups", "App Groups"),
    ]
    .into_iter()
    .find(|(prefix, _, _)| resource.path.starts_with(prefix));
    if let Some((_, name, display_name)) = app_folder {
        // An existing folder of that name is brought back to no owners and read for `g/all`;
        // read grants an admin gave other groups are kept, anything that grants write is not.
        // It runs after the commit so a write the caller is refused leaves the folder untouched.
        let reset = sqlx::query!(
            "WITH prev AS (SELECT owners, extra_perms FROM folder WHERE workspace_id = $1 AND name = $2)
             INSERT INTO folder (workspace_id, name, display_name, owners, extra_perms, created_by, edited_at)
             VALUES ($1, $2, $3, ARRAY[]::TEXT[], '{\"g/all\": false}', $4, now())
             ON CONFLICT (workspace_id, name) DO UPDATE SET
                 owners = EXCLUDED.owners,
                 extra_perms = COALESCE(
                     (SELECT jsonb_object_agg(k, v) FROM jsonb_each(folder.extra_perms) AS e(k, v)
                      WHERE starts_with(k, 'g/') AND v = 'false'::jsonb),
                     '{}'::jsonb
                 ) || EXCLUDED.extra_perms
             RETURNING (SELECT owners FROM prev) AS \"prev_owners?\",
                       (SELECT extra_perms FROM prev) AS \"prev_extra_perms?\",
                       owners, extra_perms",
            w_id,
            name,
            display_name,
            authed.username,
        )
        .fetch_one(&db)
        .await?;
        if let (Some(prev_owners), Some(prev_extra_perms)) =
            (reset.prev_owners, reset.prev_extra_perms)
        {
            if prev_owners != reset.owners || prev_extra_perms != reset.extra_perms {
                let prev_owners = prev_owners.join(",");
                let prev_extra_perms = prev_extra_perms.to_string();
                audit_log(
                    &db,
                    &authed,
                    "folder.update",
                    ActionKind::Update,
                    &w_id,
                    Some(name),
                    Some(
                        [
                            ("reset_to_product_defaults", "true"),
                            ("previous_owners", prev_owners.as_str()),
                            ("previous_extra_perms", prev_extra_perms.as_str()),
                        ]
                        .into(),
                    ),
                )
                .await?;
            }
        }
    }

    handle_deployment_metadata(
        &authed.email,
        &authed.username,
        &db,
        &w_id,
        DeployedObject::Resource { path: resource.path.clone(), parent_path: None },
        Some(format!("Resource '{}' created", resource.path.clone())),
        true,
        None,
    )
    .await?;

    webhook.send_message(
        w_id.clone(),
        WebhookMessage::CreateResource { workspace: w_id.clone(), path: resource.path.clone() },
    );

    // Trigger CI tests for items that reference this resource
    if !q.skip_ci_tests {
        let db2 = db.clone();
        let path2 = resource.path.clone();
        tokio::spawn(async move {
            if let Err(e) = windmill_dep_map::ci_tests::trigger_ci_tests_for_item(
                &db2, &w_id, &path2, "resource",
            )
            .await
            {
                tracing::error!(%e, "error triggering CI tests after resource creation");
            }
        });
    }

    Ok((
        StatusCode::CREATED,
        format!("resource {} created", resource.path),
    ))
}

async fn delete_resource(
    authed: ApiAuthed,
    Extension(db): Extension<DB>,
    Extension(user_db): Extension<UserDB>,
    Extension(webhook): Extension<WebhookShared>,
    Path((w_id, path)): Path<(String, StripPath)>,
) -> Result<String> {
    let path = path.to_path();

    check_scopes(&authed, || format!("resources:write:{}", path))?;

    // Ahead of the deploy rules: nothing is deployed at a draft-only path, so
    // gating this discard on them would strand the row in a protected workspace.
    // Ahead of the transaction too — the not-found branch other kinds hang this
    // off is the `not_found_if_none` below, past the linked-variable cascade.
    if delete_draft_only_for_path(&db, &w_id, UserDraftItemKind::Resource, path, &authed.email)
        .await?
    {
        return Ok(format!("draft-only resource {} deleted", path));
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

    let cascade = plan_linked_var_cascade(&db, &w_id, &[path.to_string()]).await?;

    let mut tx = user_db.begin(&authed).await?;

    // The whole row comes back out of the delete, so the trashbin entry below is built from
    // what RLS actually removed, and the cascade runs only once RLS has allowed the delete.
    let deleted: Option<(String, serde_json::Value)> = sqlx::query_as(
        "DELETE FROM resource AS t WHERE t.path = $1 AND t.workspace_id = $2
         RETURNING t.path, to_jsonb(t)",
    )
    .bind(path)
    .bind(&w_id)
    .fetch_optional(&mut *tx)
    .await?;
    let (deleted_path, res_data) = not_found_if_none(deleted, "Resource", &path)?;

    sqlx::query!(
        "DELETE FROM ws_specific WHERE workspace_id = $1 AND item_kind = 'resource' AND path = $2",
        w_id,
        path
    )
    .execute(&mut *tx)
    .await?;

    let linked_var_paths = cascade.resolve(std::slice::from_ref(&deleted_path));

    // A scoped token must not delete linked variables it lacks variables:write for. Erroring
    // here rolls the resource delete back with it, so nothing is deleted either way.
    check_linked_var_delete_scopes(&authed, &linked_var_paths)?;

    // Capture linked variables for trashbin before deleting them
    let trash_linked_vars: Vec<(String, serde_json::Value)> = sqlx::query_as(
        "SELECT path, to_jsonb(t) FROM variable t WHERE workspace_id = $1 AND path = ANY($2)",
    )
    .bind(&w_id)
    .bind(&linked_var_paths)
    .fetch_all(&mut *tx)
    .await?;

    let deleted_linked_variables = sqlx::query_scalar!(
        "DELETE FROM variable WHERE workspace_id = $1 AND path = ANY($2) RETURNING path",
        w_id,
        &linked_var_paths
    )
    .fetch_all(&mut *tx)
    .await?;

    // ws_specific has no FK to variable, so a row mark_linked_variables_ws_specific inserted
    // would survive as an orphan and a variable later recreated at that path would inherit
    // the stale flag.
    sqlx::query!(
        "DELETE FROM ws_specific
         WHERE workspace_id = $1 AND item_kind = 'variable' AND path = ANY($2)",
        w_id,
        &deleted_linked_variables
    )
    .execute(&mut *tx)
    .await?;

    // Only the rows that actually went: the snapshot above is what the caller could read,
    // which is not necessarily what RLS let it delete, and the trashbin must not hold a copy
    // of a secret that is still live.
    let trash_linked_vars: Vec<serde_json::Value> = trash_linked_vars
        .into_iter()
        .filter(|(var_path, _)| deleted_linked_variables.contains(var_path))
        .map(|(_, row)| row)
        .collect();

    let mut trash_data = serde_json::json!({"row": res_data});
    if !trash_linked_vars.is_empty() {
        trash_data["linked_variables"] = serde_json::Value::Array(trash_linked_vars);
    }
    windmill_common::trashbin::move_to_trash(
        &mut *tx,
        &w_id,
        "resource",
        path,
        trash_data,
        &authed.username,
    )
    .await?;

    audit_log(
        &mut *tx,
        &authed,
        "resources.delete",
        ActionKind::Delete,
        &w_id,
        Some(path),
        None,
    )
    .await?;

    // The cascade is the one way a variable dies without a variables/delete request of its
    // own, so give each one the audit row it would have had, stamped with what took it.
    for var_path in &deleted_linked_variables {
        let mut params = HashMap::new();
        params.insert("via_resource", path);
        audit_log(
            &mut *tx,
            &authed,
            "variables.delete",
            ActionKind::Delete,
            &w_id,
            Some(var_path),
            Some(params),
        )
        .await?;
    }

    tx.commit().await?;

    // Resource gone for everyone: wipe ALL users' drafts at this path (and any linked
    // variables cascaded into) so teammates' drafts don't orphan. Idempotent on no-draft.
    delete_all_drafts_for_path(&db, &w_id, UserDraftItemKind::Resource, path).await?;
    for var_path in &deleted_linked_variables {
        delete_all_drafts_for_path(&db, &w_id, UserDraftItemKind::Variable, var_path).await?;
    }

    handle_deployment_metadata(
        &authed.email,
        &authed.username,
        &db,
        &w_id,
        DeployedObject::Resource { path: path.to_string(), parent_path: Some(path.to_string()) },
        Some(format!("Resource '{}' deleted", path)),
        true,
        None,
    )
    .await?;

    webhook.send_message(
        w_id.clone(),
        WebhookMessage::DeleteResource { workspace: w_id.clone(), path: path.to_owned() },
    );

    for var_path in &deleted_linked_variables {
        handle_deployment_metadata(
            &authed.email,
            &authed.username,
            &db,
            &w_id,
            DeployedObject::Variable {
                path: var_path.clone(),
                parent_path: Some(var_path.clone()),
            },
            Some(format!(
                "Variable '{}' deleted (linked resource deleted)",
                var_path
            )),
            true,
            None,
        )
        .await?;

        webhook.send_message(
            w_id.clone(),
            WebhookMessage::DeleteVariable { workspace: w_id.clone(), path: var_path.clone() },
        );
    }

    // Name what else went: the cascade is silent from the caller's side otherwise, and a
    // secret it took is not something to discover later from a failing job.
    if deleted_linked_variables.is_empty() {
        Ok(format!("resource {} deleted", path))
    } else {
        Ok(format!(
            "resource {} deleted, along with its linked variables: {}",
            path,
            deleted_linked_variables.join(", ")
        ))
    }
}

/// The forms that resolve a variable path against `variable`, so a value carrying any of them
/// breaks when that variable goes. Only `$var:` is minted by the resource editor, which is why
/// `collect_var_refs` stays narrower than this.
const REFERRER_PREFIXES: [&str; 2] = ["$var:", "$jsonvar:"];

/// Recursively collect the variable paths a JSON value references through any of `prefixes`.
fn collect_refs_with_prefixes(value: &serde_json::Value, prefixes: &[&str], out: &mut Vec<String>) {
    match value {
        serde_json::Value::String(s) => {
            if let Some(var_path) = prefixes.iter().find_map(|p| s.strip_prefix(p)) {
                out.push(var_path.to_string());
            }
        }
        serde_json::Value::Object(m) => {
            for v in m.values() {
                collect_refs_with_prefixes(v, prefixes, out);
            }
        }
        serde_json::Value::Array(arr) => {
            for v in arr {
                collect_refs_with_prefixes(v, prefixes, out);
            }
        }
        _ => {}
    }
}

/// Whether the resource's value references a variable it owns ([`is_owned_linked_var`]). The
/// `strpos` guard skips the walk of every value that names no variable under its path. The paths
/// go through `ARRAY(..)` because, joined directly, RLS keeps them out of the index condition
/// and a non-admin's listing scans every variable of the workspace per resource.
const RESOURCE_IS_LINKED_SQL: &str =
    "(strpos(resource.value::text, '\"$var:' || resource.path) > 0 AND \
     EXISTS(SELECT 1 FROM variable lv WHERE lv.workspace_id = resource.workspace_id \
      AND lv.path = ANY(ARRAY(SELECT substr(r.node #>> '{}', 6) \
       FROM jsonb_path_query(resource.value, 'lax $.**') AS r(node) \
       WHERE jsonb_typeof(r.node) = 'string' AND (r.node #>> '{}' = '$var:' || resource.path \
        OR starts_with(r.node #>> '{}', '$var:' || resource.path || '_')))))) as is_linked";

/// Recursively collect all `$var:path` references from a JSON value.
fn collect_var_refs(value: &serde_json::Value, out: &mut Vec<String>) {
    collect_refs_with_prefixes(value, &["$var:"], out)
}

/// Replace every string of `value` that is a key of `renames` with its target; whether any was.
fn rewrite_var_refs(value: &mut serde_json::Value, renames: &HashMap<String, String>) -> bool {
    match value {
        serde_json::Value::String(s) => match renames.get(s.as_str()) {
            Some(new) => {
                *s = new.clone();
                true
            }
            None => false,
        },
        serde_json::Value::Object(m) => m
            .values_mut()
            .fold(false, |acc, v| rewrite_var_refs(v, renames) || acc),
        serde_json::Value::Array(arr) => arr
            .iter_mut()
            .fold(false, |acc, v| rewrite_var_refs(v, renames) || acc),
        _ => false,
    }
}

/// Whether the variable at `var_path` is the resource's own secret rather than one its value
/// merely points at: the same-path twin `delete_variable` and the `update_resource` rename
/// already act on, or `<resource path>_<field>`, which the connect form mints for a resource
/// type with several secret fields. Anything else is a standalone workspace variable, and
/// deleting one destroys a secret its other referrers still need.
///
/// `update_resource` moves these with a rename, and the `is_linked` listings flag the same set,
/// so the three must agree on what this returns.
///
/// `RESOURCE_IS_LINKED_SQL`, `get_resource`'s `is_linked` and the variables' `linked_resource`
/// lateral join are its SQL copies.
fn is_owned_linked_var(resource_path: &str, var_path: &str) -> bool {
    var_path == resource_path
        || var_path
            .strip_prefix(resource_path)
            .is_some_and(|suffix| suffix.starts_with('_'))
}

/// The variables a rename of `resource_path` to `npath` moves: the same-path twin always, and
/// each `<path>_<field>` secret its value references that no other resource does, since moving
/// that one would break its other referrer. Runs on the non-RLS pool before the rename's
/// transaction opens: a second connection taken while that one holds its row locks can wait out
/// a small pool, and a destination the caller cannot read is still taken.
async fn owned_vars_to_move(
    db: &DB,
    w_id: &str,
    resource_path: &str,
    npath: &str,
) -> Result<Vec<String>> {
    let value = sqlx::query_scalar!(
        "SELECT value FROM resource WHERE path = $1 AND workspace_id = $2",
        resource_path,
        w_id
    )
    .fetch_optional(db)
    .await?
    .flatten();
    let mut field_vars = vec![];
    if let Some(v) = &value {
        collect_var_refs(v, &mut field_vars);
    }
    field_vars.retain(|v| v != resource_path && is_owned_linked_var(resource_path, v));
    field_vars.sort();
    field_vars.dedup();
    let shared =
        linked_vars_referenced_elsewhere(db, w_id, &field_vars, &[resource_path.to_string()])
            .await?;
    let to_move: Vec<String> = std::iter::once(resource_path.to_string())
        .chain(field_vars.into_iter().filter(|v| !shared.contains(v)))
        .collect();
    let taken = sqlx::query_scalar!(
        "SELECT d.path FROM variable s
         JOIN variable d ON d.workspace_id = s.workspace_id
          AND d.path = $3 || substr(s.path, length($2) + 1)
         WHERE s.workspace_id = $1 AND s.path = ANY($4)
         LIMIT 1",
        w_id,
        resource_path,
        npath,
        &to_move
    )
    .fetch_optional(db)
    .await?;
    if let Some(taken) = taken {
        return Err(Error::BadRequest(format!(
            "Variable {taken} already exists"
        )));
    }
    Ok(to_move)
}

/// Which of `var_paths` a resource outside `excluded_resource_paths` still references.
///
/// Must run off the non-RLS pool: a referrer in a folder the caller cannot read is precisely
/// the one whose variable has to survive. Nothing from those rows reaches the response.
async fn linked_vars_referenced_elsewhere(
    db: &DB,
    w_id: &str,
    var_paths: &[String],
    excluded_resource_paths: &[String],
) -> Result<HashSet<String>> {
    if var_paths.is_empty() {
        return Ok(HashSet::new());
    }
    // The quotes around the pattern are what make it a whole-JSON-string match rather than a
    // prefix one, so `f/db` does not match `"$var:f/db_replica"`. Paths are `proper_id`
    // segments, so no JSON escaping or LIKE wildcard can reach this.
    let referenced = sqlx::query_scalar!(
        "WITH survivors AS (
             SELECT value::text AS rendered FROM resource
             WHERE workspace_id = $1 AND NOT (path = ANY($2::text[]))
         )
         SELECT v.path FROM unnest($3::text[]) AS v(path)
         WHERE EXISTS (
             SELECT 1 FROM survivors s
             WHERE strpos(s.rendered, '\"$var:' || v.path || '\"') > 0
                OR strpos(s.rendered, '\"$jsonvar:' || v.path || '\"') > 0
         )",
        w_id,
        excluded_resource_paths,
        var_paths,
    )
    .fetch_all(db)
    .await?;
    Ok(referenced.into_iter().flatten().collect())
}

/// A resource delete's candidate cascade, gathered before the caller's transaction opens: the
/// referrer scan runs on `db` because it has to see resources RLS hides, and a second acquire
/// from that same pool under an open `user_db` transaction stalls to the acquire timeout when
/// `DATABASE_CONNECTIONS` is small. `resolve` then decides without touching the database.
///
/// So a resource that starts referencing a candidate between the scan and the delete keeps a
/// `$var:` pointing at nothing. Narrowing that window means running the scan on the
/// transaction's own connection under a tightly scoped `SET LOCAL ROLE NONE` (the elevation
/// `windmill-queue/src/schedule.rs` uses); closing it needs a lock on every resource write.
struct LinkedVarCascade {
    /// Each owned `$var:` path with the requested resource whose value carries it.
    candidates: Vec<(String, String)>,
    /// Requested resource paths, each with every variable path its value references.
    requested: Vec<(String, Vec<String>)>,
    /// Candidate paths a resource outside the requested set still references.
    referenced_outside: HashSet<String>,
}

impl LinkedVarCascade {
    /// The variables to delete, now that RLS has settled which resources went.
    ///
    /// A requested resource left standing is the one referrer the scan could not account for,
    /// having had to exclude every requested path before RLS had ruled.
    fn resolve(&self, deleted_paths: &[String]) -> Vec<String> {
        let referenced_by_survivors: HashSet<&str> = self
            .requested
            .iter()
            .filter(|(path, _)| !deleted_paths.contains(path))
            .flat_map(|(_, refs)| refs.iter().map(String::as_str))
            .collect();

        let mut resolved: Vec<String> = self
            .candidates
            .iter()
            .filter(|(var_path, owner)| {
                deleted_paths.contains(owner)
                    && !self.referenced_outside.contains(var_path.as_str())
                    && !referenced_by_survivors.contains(var_path.as_str())
            })
            .map(|(var_path, _)| var_path.clone())
            .collect();
        resolved.sort();
        resolved.dedup();
        resolved
    }

    /// Which deleted resource the cascade took `var_path` for, to stamp on its audit row.
    fn owner_of<'a>(&'a self, var_path: &str, deleted_paths: &[String]) -> Option<&'a str> {
        self.candidates
            .iter()
            .find(|(candidate, owner)| candidate == var_path && deleted_paths.contains(owner))
            .map(|(_, owner)| owner.as_str())
    }
}

/// Gather what `LinkedVarCascade::resolve` needs for a delete of `paths`.
async fn plan_linked_var_cascade(
    db: &DB,
    w_id: &str,
    paths: &[String],
) -> Result<LinkedVarCascade> {
    let rows: Vec<(String, Option<serde_json::Value>)> = sqlx::query_as(
        "SELECT path, value FROM resource WHERE workspace_id = $1 AND path = ANY($2)",
    )
    .bind(w_id)
    .bind(paths)
    .fetch_all(db)
    .await?;

    let mut candidates: Vec<(String, String)> = Vec::new();
    let mut requested: Vec<(String, Vec<String>)> = Vec::new();
    for (path, value) in rows {
        let mut owned: Vec<String> = Vec::new();
        let mut refs: Vec<String> = Vec::new();
        if let Some(value) = &value {
            collect_var_refs(value, &mut owned);
            collect_refs_with_prefixes(value, &REFERRER_PREFIXES, &mut refs);
        }
        candidates.extend(
            owned
                .into_iter()
                .filter(|var_path| is_owned_linked_var(&path, var_path))
                .map(|var_path| (var_path, path.clone())),
        );
        requested.push((path, refs));
    }
    candidates.sort();
    candidates.dedup();

    let mut candidate_paths: Vec<String> = candidates
        .iter()
        .map(|(var_path, _)| var_path.clone())
        .collect();
    candidate_paths.dedup();
    let referenced_outside =
        linked_vars_referenced_elsewhere(db, w_id, &candidate_paths, paths).await?;
    Ok(LinkedVarCascade { candidates, requested, referenced_outside })
}

/// Deleting a resource cascades into the `$var:` variables it owns. A scoped token must not
/// use that cascade to delete variables it could not delete directly via `delete_variable`
/// (which gates on `variables:write:<path>`), so require `variables:write` for EVERY cascaded
/// variable and fail the whole delete otherwise.
///
/// No co-located-path exemption: a resource and a variable may share a path, and a
/// resource-write token can create a resource over an existing standalone variable and
/// self-reference it, so "same path as the deleted resource" is attacker-forgeable and
/// cannot stand in for variable scope. No-op for unscoped tokens (`check_scopes` passes),
/// so a full token's cascade cleanup is unchanged.
fn check_linked_var_delete_scopes(authed: &ApiAuthed, linked_var_paths: &[String]) -> Result<()> {
    for var_path in linked_var_paths {
        check_scopes(authed, || format!("variables:write:{}", var_path))?;
    }
    Ok(())
}

/// Marks every variable referenced by the resource at `resource_path` as workspace-specific.
///
/// AUTH CONTRACT: this mutates `ws_specific` and does NOT check authorization itself. The caller
/// MUST verify that `authed` has write access to the resource at `resource_path` in `w_id` (e.g. via
/// `require_owner_of_path`) before calling it.
pub async fn mark_linked_variables_ws_specific(
    tx: &mut Transaction<'_, Postgres>,
    authed: &ApiAuthed,
    w_id: &str,
    resource_path: &str,
) -> Result<()> {
    let resource_value: Option<Option<serde_json::Value>> =
        sqlx::query_scalar("SELECT value FROM resource WHERE path = $1 AND workspace_id = $2")
            .bind(resource_path)
            .bind(w_id)
            .fetch_optional(&mut **tx)
            .await?;

    let mut linked_var_paths: Vec<String> = Vec::new();
    if let Some(Some(ref value)) = resource_value {
        collect_var_refs(value, &mut linked_var_paths);
    }

    linked_var_paths.sort();
    linked_var_paths.dedup();

    if linked_var_paths.is_empty() {
        return Ok(());
    }

    // RETURNING gives us only the rows actually inserted (RFC: ON CONFLICT
    // DO NOTHING + RETURNING returns the affected rows, i.e. the new ones).
    let newly_marked: Vec<String> = sqlx::query_scalar(
        "INSERT INTO ws_specific (workspace_id, item_kind, path)
         SELECT workspace_id, 'variable', path
         FROM variable
         WHERE workspace_id = $1 AND path = ANY($2::text[])
         ON CONFLICT DO NOTHING
         RETURNING path",
    )
    .bind(w_id)
    .bind(&linked_var_paths)
    .fetch_all(&mut **tx)
    .await?;

    // Audit each variable that was actually flipped to ws_specific so the
    // change is traceable to the resource save that caused it.
    for var_path in &newly_marked {
        let mut params = HashMap::new();
        params.insert("via_resource", resource_path);
        audit_log(
            &mut **tx,
            authed,
            "variables.set_ws_specific",
            ActionKind::Update,
            w_id,
            Some(var_path),
            Some(params),
        )
        .await?;
    }

    Ok(())
}

async fn delete_resources_bulk(
    authed: ApiAuthed,
    Extension(db): Extension<DB>,
    Extension(user_db): Extension<UserDB>,
    Extension(webhook): Extension<WebhookShared>,
    Path(w_id): Path<String>,
    Json(request): Json<BulkDeleteRequest>,
) -> JsonResult<Vec<String>> {
    for path in &request.paths {
        check_scopes(&authed, || format!("resources:write:{}", path))?;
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

    let cascade = plan_linked_var_cascade(&db, &w_id, &request.paths).await?;

    let mut tx = user_db.begin(&authed).await?;

    // Whole rows out of the delete; see delete_resource. RLS can leave a requested resource
    // standing, so everything below is driven by this list rather than by `request.paths`.
    let deleted: Vec<(String, serde_json::Value)> = sqlx::query_as(
        "DELETE FROM resource AS t WHERE t.path = ANY($1) AND t.workspace_id = $2
         RETURNING t.path, to_jsonb(t)",
    )
    .bind(&request.paths)
    .bind(&w_id)
    .fetch_all(&mut *tx)
    .await?;
    let deleted_paths: Vec<String> = deleted.iter().map(|(path, _)| path.clone()).collect();

    sqlx::query!(
        "DELETE FROM ws_specific WHERE workspace_id = $1 AND item_kind = 'resource' AND path = ANY($2)",
        w_id,
        &deleted_paths
    )
    .execute(&mut *tx)
    .await?;

    let linked_var_paths = cascade.resolve(&deleted_paths);

    // A scoped token must not delete linked variables it lacks variables:write for. Erroring
    // here rolls the resource deletes back with it.
    check_linked_var_delete_scopes(&authed, &linked_var_paths)?;

    // Snapshot before the delete below: the trashbin entries need the rows.
    let trash_linked_vars: Vec<(String, serde_json::Value)> = sqlx::query_as(
        "SELECT path, to_jsonb(t) FROM variable t WHERE workspace_id = $1 AND path = ANY($2)",
    )
    .bind(&w_id)
    .bind(&linked_var_paths)
    .fetch_all(&mut *tx)
    .await?;

    let deleted_linked_variables = sqlx::query_scalar!(
        "DELETE FROM variable WHERE workspace_id = $1 AND path = ANY($2) RETURNING path",
        w_id,
        &linked_var_paths
    )
    .fetch_all(&mut *tx)
    .await?;

    // See delete_resource: ws_specific has no FK, so the rows would orphan.
    sqlx::query!(
        "DELETE FROM ws_specific
         WHERE workspace_id = $1 AND item_kind = 'variable' AND path = ANY($2)",
        w_id,
        &deleted_linked_variables
    )
    .execute(&mut *tx)
    .await?;

    for (path, res_data) in &deleted {
        // Every cascaded variable this resource's value points at, ownership aside: restoring
        // it on its own must bring back each secret it needs, and the one it borrowed from a
        // sibling in the same batch is gone too.
        let mut refs: Vec<String> = Vec::new();
        if let Some(value) = res_data.get("value") {
            collect_var_refs(value, &mut refs);
        }
        let this_linked: Vec<serde_json::Value> = trash_linked_vars
            .iter()
            .filter(|(var_path, _)| {
                refs.contains(var_path) && deleted_linked_variables.contains(var_path)
            })
            .map(|(_, row)| row.clone())
            .collect();

        let mut trash_data = serde_json::json!({"row": res_data});
        if !this_linked.is_empty() {
            trash_data["linked_variables"] = serde_json::Value::Array(this_linked);
        }
        windmill_common::trashbin::move_to_trash(
            &mut *tx,
            &w_id,
            "resource",
            path,
            trash_data,
            &authed.username,
        )
        .await?;
    }

    audit_log(
        &mut *tx,
        &authed,
        "resources.delete_bulk",
        ActionKind::Delete,
        &w_id,
        Some(&deleted_paths.join(", ")),
        None,
    )
    .await?;

    // See delete_resource: a cascaded variable gets the audit row it would have had.
    for var_path in &deleted_linked_variables {
        let params = cascade
            .owner_of(var_path, &deleted_paths)
            .map(|resource_path| HashMap::from([("via_resource", resource_path)]));
        audit_log(
            &mut *tx,
            &authed,
            "variables.delete",
            ActionKind::Delete,
            &w_id,
            Some(var_path),
            params,
        )
        .await?;
    }

    tx.commit().await?;

    // Wipe ALL users' drafts at these paths (and linked variables); see delete_resource.
    for path in &deleted_paths {
        delete_all_drafts_for_path(&db, &w_id, UserDraftItemKind::Resource, path).await?;
    }
    for var_path in &deleted_linked_variables {
        delete_all_drafts_for_path(&db, &w_id, UserDraftItemKind::Variable, var_path).await?;
    }

    try_join_all(deleted_paths.iter().map(|path| {
        handle_deployment_metadata(
            &authed.email,
            &authed.username,
            &db,
            &w_id,
            DeployedObject::Resource {
                path: path.to_string(),
                parent_path: Some(path.to_string()),
            },
            Some(format!("Resource '{}' deleted", path)),
            true,
            None,
        )
    }))
    .await?;

    for path in &deleted_paths {
        webhook.send_message(
            w_id.clone(),
            WebhookMessage::DeleteResource { workspace: w_id.clone(), path: path.to_owned() },
        );
    }

    Ok(Json(deleted_paths))
}

async fn update_resource(
    authed: ApiAuthed,
    Extension(db): Extension<DB>,
    Extension(user_db): Extension<UserDB>,
    Extension(webhook): Extension<WebhookShared>,
    Path((w_id, path)): Path<(String, StripPath)>,
    Query(ci): Query<windmill_dep_map::ci_tests::SkipCiTestsQuery>,
    Json(ns): Json<EditResource>,
) -> Result<String> {
    use sql_builder::prelude::*;

    let path = path.to_path();
    check_scopes(&authed, || format!("resources:write:{}", path))?;
    // A rename moves the resource (and its linked variable) to ns.path, so the
    // destination must also be within the token's write scope, not just the
    // source path.
    if let Some(npath) = ns.path.as_deref() {
        check_scopes(&authed, || format!("resources:write:{}", npath))?;
        check_proper_path(npath)?;
    }
    if let Some(nrt) = ns.resource_type.as_deref() {
        check_proper_type_name(nrt)?;
    }
    refuse_self_reference(
        ns.path.as_deref().unwrap_or(path),
        parse_raw_value(ns.value.as_deref()).as_ref(),
    )?;
    // An agent's value, identity and Hub tools included, is resolved from the value the request
    // carries. Refused before anything is written: a rename moves a linked external secret first.
    if ns.value.is_none() && ns.resource_type.as_deref() == Some("ai_agent") {
        return Err(Error::BadRequest(
            "Send the value when setting a resource's type to ai_agent".to_string(),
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

    let mut sqlb = SqlBuilder::update_table("resource");
    sqlb.and_where_eq("path", "?".bind(&path));
    sqlb.and_where_eq("workspace_id", "?".bind(&w_id));

    if let Some(npath) = &ns.path {
        sqlb.set_str("path", npath);
    }
    if let Some(nrt) = &ns.resource_type {
        sqlb.set_str("resource_type", nrt);
    }
    if let Some(ndesc) = ns.description {
        sqlb.set_str("description", ndesc);
    }
    sqlb.set_str("edited_at", "now()");

    sqlb.returning("path");
    let authed = maybe_refresh_folders(path, &w_id, authed, &db).await;

    let parsed_value = ns
        .value
        .as_deref()
        .and_then(|v| serde_json::from_str::<serde_json::Value>(v.get()).ok());
    authorize_value_references(
        &authed,
        &db,
        &user_db,
        &w_id,
        ns.path.as_deref().unwrap_or(path),
        parsed_value.as_ref(),
    )
    .await?;
    authorize_azure_devops_reference(&authed, &db, &user_db, &w_id, parsed_value.as_ref()).await?;
    let hub = agent_hub_naming(&authed, &db, &w_id, parsed_value.as_ref()).await?;

    let vars_to_move = match ns.path.as_deref() {
        Some(npath) if npath != path => owned_vars_to_move(&db, &w_id, path, npath).await?,
        _ => vec![],
    };

    let mut tx = user_db.begin(&authed).await?;
    if let Some(nrt) = ns.resource_type.as_deref() {
        let stored = sqlx::query_scalar!(
            "SELECT resource_type FROM resource WHERE workspace_id = $1 AND path = $2 FOR UPDATE",
            &w_id,
            path
        )
        .fetch_optional(&mut *tx)
        .await?;
        refuse_product_type_change(stored.as_deref(), nrt)?;
    }
    let mut moved_vars: Vec<(String, String)> = vec![];
    let mut renamed_stored_value: Option<serde_json::Value> = None;

    if let Some(npath) = ns.path.clone() {
        if npath != path {
            check_path_conflict(&mut tx, &w_id, &npath).await?;

            require_owner_of_path(&authed, path)?;
            windmill_api_auth::require_rename_destination_writer(&authed, &npath, &w_id, &mut *tx)
                .await?;

            // A linked secret is moved in the secret backend before the rows, so both rows are
            // locked through the caller's transaction first: that applies the UPDATE policies,
            // and a row the caller may not write is not found.
            let resource = sqlx::query!(
                "SELECT value FROM resource WHERE path = $1 AND workspace_id = $2 FOR UPDATE",
                path,
                w_id
            )
            .fetch_optional(&mut *tx)
            .await?;
            let resource = not_found_if_none(resource, "Resource", path)?;
            if ns.value.is_none() {
                refuse_self_reference(&npath, resource.value.as_ref())?;
            }

            let owned_vars = sqlx::query!(
                "SELECT path, value::text AS \"value!\", is_secret FROM variable
                 WHERE path = ANY($1) AND workspace_id = $2 FOR UPDATE",
                &vars_to_move,
                w_id
            )
            .fetch_all(&mut *tx)
            .await?;

            // Every refusal, `owned_vars_to_move`'s taken destination included, comes before
            // anything moves: an external secret is renamed outside the transaction, so a later
            // refusal could not undo an earlier rename.
            for var in &owned_vars {
                let new_var_path = format!("{npath}{}", &var.path[path.len()..]);
                // The variable moves with the resource, so a scoped token needs write access to it
                // at both paths.
                check_scopes(&authed, || format!("variables:write:{}", var.path))?;
                check_scopes(&authed, || format!("variables:write:{}", new_var_path))?;
                if var.is_secret && is_http_store_stored_value(&var.value) {
                    return Err(http_store_rename_error(&var.path));
                }
            }
            renamed_stored_value = resource.value;
            for var in owned_vars {
                let new_var_path = format!("{npath}{}", &var.path[path.len()..]);
                if var.is_secret {
                    if let Some(new_value) =
                        rename_vault_secret(&db, &w_id, &var.path, &new_var_path, &var.value)
                            .await?
                    {
                        sqlx::query!(
                            "UPDATE variable SET value = $1 WHERE path = $2 AND workspace_id = $3",
                            new_value,
                            var.path,
                            w_id
                        )
                        .execute(&mut *tx)
                        .await?;
                    }
                }
                sqlx::query!(
                    "UPDATE variable SET path = $1 WHERE path = $2 AND workspace_id = $3",
                    new_var_path,
                    var.path,
                    w_id
                )
                .execute(&mut *tx)
                .await?;
                sqlx::query!(
                    "UPDATE ws_specific SET path = $1 WHERE workspace_id = $2 AND item_kind = 'variable' AND path = $3",
                    new_var_path,
                    w_id,
                    var.path
                )
                .execute(&mut *tx)
                .await?;
                moved_vars.push((var.path, new_var_path));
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

            // Update ci_test_reference when a tested resource is renamed
            sqlx::query!(
                "UPDATE ci_test_reference SET tested_item_path = $1 WHERE tested_item_path = $2 AND workspace_id = $3 AND tested_item_kind = 'resource'",
                npath,
                path,
                w_id
            )
            .execute(&mut *tx)
            .await?;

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

    lock_resource_row(&mut tx, &w_id, path).await?;
    let current = sqlx::query_scalar!(
        "SELECT resource_type FROM resource WHERE workspace_id = $1 AND path = $2",
        &w_id,
        path
    )
    .fetch_optional(&mut *tx)
    .await?;
    let resource_type = ns.resource_type.or(current);
    let mut new_value: Option<String> = None;
    if let Some(nvalue) = ns.value.clone() {
        let nvalue = if resource_type.as_deref() == Some("ai_agent") {
            resolve_agent_raw_value(
                &mut tx,
                &authed,
                &db,
                &w_id,
                ns.path.as_deref().unwrap_or(path),
                &nvalue,
                ns.preserve_on_behalf_of.unwrap_or(false),
                false,
                &hub,
            )
            .await?
        } else {
            nvalue
        };
        new_value = Some(nvalue.to_string());
    }
    // References to the moved variables are rewritten in the same UPDATE, so no version of the
    // resource is recorded pointing at paths the rename just vacated.
    if !moved_vars.is_empty() {
        let renames: HashMap<String, String> = moved_vars
            .iter()
            .map(|(old, new)| (format!("$var:{old}"), format!("$var:{new}")))
            .collect();
        let base = match &new_value {
            Some(v) => serde_json::from_str(v).ok(),
            None => renamed_stored_value.take(),
        };
        if let Some(mut value) = base {
            if rewrite_var_refs(&mut value, &renames) {
                new_value = Some(value.to_string());
            }
        }
    }
    if let Some(v) = new_value {
        sqlb.set_str("value", v);
    }

    let sql = sqlb.sql().map_err(|e| Error::internal_err(e.to_string()))?;
    let npath_o: Option<String> = sqlx::query_scalar(&sql)
        .fetch_optional(&mut *tx)
        .await
        .map_err(sanitize_db_error)?;

    let npath = not_found_if_none(npath_o, "Resource", path)?;

    if let Some(nlabels) = &ns.labels {
        sqlx::query!(
            "UPDATE resource SET labels = $1 WHERE path = $2 AND workspace_id = $3",
            nlabels as &[String],
            &npath,
            &w_id
        )
        .execute(&mut *tx)
        .await?;
    }

    if let Some(ws_specific) = ns.ws_specific {
        if ws_specific {
            sqlx::query!(
                "INSERT INTO ws_specific (workspace_id, item_kind, path) VALUES ($1, 'resource', $2) ON CONFLICT DO NOTHING",
                w_id,
                &npath,
            )
            .execute(&mut *tx)
            .await?;
        } else {
            sqlx::query!(
                "DELETE FROM ws_specific WHERE workspace_id = $1 AND item_kind = 'resource' AND path = $2",
                w_id,
                &npath,
            )
            .execute(&mut *tx)
            .await?;
        }
    }

    // Only re-mark linked variables when something that could change them
    // actually changed: a new value (different $var: refs) or ws_specific
    // freshly enabled. Skipping when neither changed avoids re-running an
    // INSERT (and audit logs) on every save.
    let needs_remark = ns.value.is_some() || ns.ws_specific == Some(true);
    if needs_remark {
        let effective_ws_specific = if let Some(ws_specific) = ns.ws_specific {
            ws_specific
        } else {
            sqlx::query_scalar::<_, bool>(
                "SELECT EXISTS(SELECT 1 FROM ws_specific WHERE workspace_id = $1 AND item_kind = 'resource' AND path = $2)",
            )
            .bind(&w_id)
            .bind(&npath)
            .fetch_one(&mut *tx)
            .await?
        };

        if effective_ws_specific {
            mark_linked_variables_ws_specific(&mut tx, &authed, &w_id, &npath).await?;
        }
    }

    audit_log(
        &mut *tx,
        &authed,
        "resources.update",
        ActionKind::Update,
        &w_id,
        Some(path),
        None,
    )
    .await?;
    if authed.is_admin && ns.value.is_some() {
        windmill_common::git_sync_oss::approve_github_app_repo(&mut *tx, &w_id, &npath).await?;
    }
    tx.commit().await?;

    // Detect if this was a rename operation
    let old_path_if_renamed = if npath != path { Some(path) } else { None };

    // On rename the draft at the OLD path orphans (no SQL FK); clear the deployer's
    // own (+ legacy NULL) there, teammates keep theirs (StaleDraftModal). The linked
    // variables rename alongside the resource, so their old-path drafts orphan too.
    if let Some(old_path) = old_path_if_renamed {
        delete_own_draft_for_path(
            &db,
            &w_id,
            UserDraftItemKind::Resource,
            old_path,
            &authed.email,
        )
        .await?;
        let old_var_paths = std::iter::once(old_path).chain(
            moved_vars
                .iter()
                .map(|(old, _)| old.as_str())
                .filter(|p| *p != old_path),
        );
        for old_var_path in old_var_paths {
            delete_own_draft_for_path(
                &db,
                &w_id,
                UserDraftItemKind::Variable,
                old_var_path,
                &authed.email,
            )
            .await?;
        }
    }

    handle_deployment_metadata(
        &authed.email,
        &authed.username,
        &db,
        &w_id,
        DeployedObject::Resource { path: npath.to_string(), parent_path: Some(path.to_string()) },
        Some(format!("Resource '{}' updated", npath)),
        true,
        old_path_if_renamed,
    )
    .await?;

    webhook.send_message(
        w_id.clone(),
        WebhookMessage::UpdateResource {
            workspace: w_id.clone(),
            old_path: path.to_owned(),
            new_path: npath.clone(),
        },
    );

    // Trigger CI tests for items that reference this resource
    if !ci.skip_ci_tests {
        let db2 = db.clone();
        let npath2 = npath.clone();
        tokio::spawn(async move {
            if let Err(e) = windmill_dep_map::ci_tests::trigger_ci_tests_for_item(
                &db2, &w_id, &npath2, "resource",
            )
            .await
            {
                tracing::error!(%e, "error triggering CI tests after resource update");
            }
        });
    }

    Ok(format!("resource {} updated (npath: {:?})", path, npath))
}

#[derive(FromRow, Serialize, Deserialize)]
struct UpdateResource {
    value: Option<serde_json::Value>,
}

async fn update_resource_value(
    authed: ApiAuthed,
    Extension(db): Extension<DB>,
    Extension(user_db): Extension<UserDB>,
    Extension(webhook): Extension<WebhookShared>,
    Path((w_id, path)): Path<(String, StripPath)>,
    Json(nv): Json<UpdateResource>,
) -> Result<String> {
    let path = path.to_path();
    check_scopes(&authed, || format!("resources:write:{}", path))?;
    check_runtime_write_deploy_rules(&authed, &w_id, &db).await?;
    set_resource_value(
        &authed,
        &db,
        &user_db,
        &webhook,
        &w_id,
        path,
        nv.value,
        "resources.update",
    )
    .await?;
    Ok(format!("value of resource {} updated", path))
}

/// Rewrites the identity an `ai_agent` runs as (`value.on_behalf_of`), resolved on every write of
/// it as a flow's `on_behalf_of` is on every deploy. It exists only while the agent's
/// `run_on_behalf_of` is set: then the writer's own, unless one allowed to keep the one the value
/// names asks to, and a folder's default for a new agent. The value is written by anyone who can
/// write the agent, so the key it arrives with is only a request.
///
/// Every write of an agent passes here, so this is also where an operator's is held to the
/// composed-flow rules: a flow step linking the agent runs its tools unchecked.
async fn resolve_agent_on_behalf_of(
    tx: &mut Transaction<'_, Postgres>,
    authed: &ApiAuthed,
    db: &DB,
    w_id: &str,
    path: &str,
    value: &mut serde_json::Value,
    preserve: bool,
    created: bool,
    hub: &HubNaming,
) -> Result<()> {
    if authed.is_operator {
        windmill_api_auth::composed::validate_operator_agent(value, authed, db, tx, w_id, hub)
            .await?;
    }
    // Every writer of an agent, who names the runnables its tools start.
    let old = if created {
        None
    } else {
        // Only a value that was itself written as an agent's had its tools checked.
        sqlx::query_scalar::<_, Option<sqlx::types::Json<serde_json::Value>>>(
            "SELECT value FROM resource WHERE workspace_id = $1 AND path = $2
             AND resource_type = 'ai_agent'",
        )
        .bind(w_id)
        .bind(path)
        .fetch_optional(&mut **tx)
        .await?
        .flatten()
        .map(|v| v.0)
    };
    windmill_api_auth::composed::authorize_agent_named_runnables(
        value,
        old.as_ref(),
        authed,
        db,
        tx,
        w_id,
    )
    .await?;
    let Some(obj) = value.as_object_mut() else {
        return Ok(());
    };
    let mut requested = obj
        .remove("on_behalf_of")
        .and_then(|v| v.as_str().map(str::to_string));
    if obj.get("run_on_behalf_of").and_then(|v| v.as_bool()) != Some(true) {
        return Ok(());
    }
    let mut preserve = preserve;
    let explicit =
        requested.is_some() && preserve && windmill_common::can_preserve_on_behalf_of(authed);
    if created && !explicit && windmill_common::can_preserve_on_behalf_of(authed) {
        if let Some((_, folder_default)) =
            windmill_common::folders::resolve_folder_default_on_behalf_of(db, w_id, path).await?
        {
            requested = Some(folder_default);
            preserve = true;
        }
    }
    let own = windmill_common::users::username_to_permissioned_as(&authed.username);
    // Nothing requested is the writer's own.
    let resolved = windmill_common::resolve_on_behalf_of(
        None,
        Some(requested.as_deref().unwrap_or(&own)),
        preserve,
        authed,
        w_id,
        db,
    )
    .await?;
    if let Some(resolved) = resolved.as_ref() {
        obj.insert("on_behalf_of".to_string(), resolved.clone().into());
    }
    if let Some(kept) = windmill_common::check_on_behalf_of_preservation(
        resolved.as_deref(),
        preserve,
        authed,
        &own,
    ) {
        audit_log(
            &mut **tx,
            authed,
            "resources.on_behalf_of",
            if created {
                ActionKind::Create
            } else {
                ActionKind::Update
            },
            w_id,
            Some(path),
            Some([("on_behalf_of", kept.as_str())].into()),
        )
        .await?;
    }
    Ok(())
}

/// Types whose values the product itself reads as configuration, each validated on write as that
/// type: a resource is created as one, never converted into or out of one.
const PRODUCT_RESOURCE_TYPES: [&str; 3] = ["ai_agent", "ai_skill", "ai_instruction"];

fn refuse_product_type_change(stored: Option<&str>, requested: &str) -> Result<()> {
    let Some(stored) = stored else {
        return Ok(());
    };
    if stored == requested {
        return Ok(());
    }
    if let Some(product) = [stored, requested]
        .into_iter()
        .find(|t| PRODUCT_RESOURCE_TYPES.contains(t))
    {
        return Err(Error::BadRequest(format!(
            "The type of a resource cannot be changed from {stored} to {requested}: \
             {product} resources keep the type they are created with. Create a new resource at \
             another path instead"
        )));
    }
    Ok(())
}

/// Held until the write commits: whether a value is resolved as an agent's depends on the type
/// read after this, and a concurrent retype into an agent must not land between the two. A
/// missing row is refused rather than passed over: nothing would be locked, and a resource
/// created meanwhile would take a write judged against no type at all.
async fn lock_resource_row(
    tx: &mut Transaction<'_, Postgres>,
    w_id: &str,
    path: &str,
) -> Result<()> {
    let locked =
        sqlx::query("SELECT 1 FROM resource WHERE workspace_id = $1 AND path = $2 FOR UPDATE")
            .bind(w_id)
            .bind(path)
            .fetch_optional(&mut **tx)
            .await?;
    not_found_if_none(locked, "Resource", path)?;
    Ok(())
}

/// What `resolve_agent_on_behalf_of` checks an operator's agent against, resolved before the
/// write's transaction from the value it will write.
async fn agent_hub_naming(
    authed: &ApiAuthed,
    db: &DB,
    w_id: &str,
    value: Option<&serde_json::Value>,
) -> Result<HubNaming> {
    match value {
        Some(value) if authed.is_operator => {
            windmill_api_auth::composed::resolve_agent_hub_naming(value, authed, db, w_id).await
        }
        _ => Ok(HubNaming::ANY),
    }
}

/// `resolve_agent_on_behalf_of` on a value as the request carried it.
async fn resolve_agent_raw_value(
    tx: &mut Transaction<'_, Postgres>,
    authed: &ApiAuthed,
    db: &DB,
    w_id: &str,
    path: &str,
    value: &RawValue,
    preserve: bool,
    created: bool,
    hub: &HubNaming,
) -> Result<Box<RawValue>> {
    let mut parsed: serde_json::Value = serde_json::from_str(value.get())?;
    resolve_agent_on_behalf_of(
        tx,
        authed,
        db,
        w_id,
        path,
        &mut parsed,
        preserve,
        created,
        hub,
    )
    .await?;
    Ok(serde_json::value::to_raw_value(&parsed)?)
}

/// Write a resource's value and run everything that has to follow it: a version row, the audit
/// entry, deployment metadata, the webhook, and dependent CI tests. Shared with version restore
/// so a restored value is indistinguishable downstream from any other edit. The deploy rules are
/// the callers' to check: a deployed job may update a value under them, but not restore one.
async fn set_resource_value(
    authed: &ApiAuthed,
    db: &DB,
    user_db: &UserDB,
    webhook: &WebhookShared,
    w_id: &str,
    path: &str,
    value: Option<serde_json::Value>,
    audit_action: &str,
) -> Result<()> {
    refuse_self_reference(path, value.as_ref())?;
    authorize_value_references(authed, db, user_db, w_id, path, value.as_ref()).await?;
    authorize_azure_devops_reference(authed, db, user_db, w_id, value.as_ref()).await?;
    let hub = agent_hub_naming(authed, db, w_id, value.as_ref()).await?;

    let mut tx = user_db.clone().begin(authed).await?;

    let mut value = value;
    if let Some(v) = value.as_mut() {
        lock_resource_row(&mut tx, w_id, path).await?;
        let resource_type = sqlx::query_scalar!(
            "SELECT resource_type FROM resource WHERE workspace_id = $1 AND path = $2",
            w_id,
            path
        )
        .fetch_optional(&mut *tx)
        .await?;
        if resource_type.as_deref() == Some("ai_agent") {
            resolve_agent_on_behalf_of(&mut tx, authed, db, w_id, path, v, false, false, &hub)
                .await?;
        }
    }

    // `RETURNING resource_type` rather than a second lookup: the advisory below has to know the
    // type to leave `state` and `cache` alone, and this statement already runs.
    let updated = sqlx::query_scalar!(
        "UPDATE resource SET value = $1, edited_at = now() WHERE path = $2 AND workspace_id = $3
         RETURNING resource_type",
        value,
        path,
        w_id
    )
    .fetch_optional(&mut *tx)
    .await?;
    let Some(resource_type) = updated else {
        return Err(Error::NotFound(format!("Resource {} not found", path)));
    };
    audit_log(
        &mut *tx,
        authed,
        audit_action,
        ActionKind::Update,
        w_id,
        Some(path),
        None,
    )
    .await?;
    if authed.is_admin {
        windmill_common::git_sync_oss::approve_github_app_repo(&mut *tx, w_id, path).await?;
    }
    tx.commit().await?;

    note_resource_write(w_id, path, &resource_type);

    handle_deployment_metadata(
        &authed.email,
        &authed.username,
        db,
        w_id,
        DeployedObject::Resource { path: path.to_string(), parent_path: Some(path.to_string()) },
        None,
        true,
        None,
    )
    .await?;

    webhook.send_message(
        w_id.to_string(),
        WebhookMessage::UpdateResource {
            workspace: w_id.to_string(),
            old_path: path.to_owned(),
            new_path: path.to_owned(),
        },
    );

    // Trigger CI tests for items that reference this resource
    {
        let db2 = db.clone();
        let w_id2 = w_id.to_string();
        let path2 = path.to_string();
        tokio::spawn(async move {
            if let Err(e) = windmill_dep_map::ci_tests::trigger_ci_tests_for_item(
                &db2, &w_id2, &path2, "resource",
            )
            .await
            {
                tracing::error!(%e, "error triggering CI tests after resource value update");
            }
        });
    }

    Ok(())
}

#[derive(Serialize)]
struct ResourceVersion {
    /// Addresses a version; `version` is the per-resource number it is presented by.
    id: i64,
    version: i64,
    created_at: chrono::DateTime<chrono::Utc>,
    created_by: Option<String>,
}

#[derive(Serialize)]
struct ResourceVersionWithValue {
    id: i64,
    version: i64,
    created_at: chrono::DateTime<chrono::Utc>,
    created_by: Option<String>,
    value: Option<serde_json::Value>,
    /// `$var:`/`$res:` paths in this version that no longer resolve. Restoring is still allowed —
    /// the reference may be about to be recreated, and refusing would make a version unrestorable
    /// for a reason outside the resource — but the caller should say so before confirming.
    missing_references: Vec<String>,
}

/// Deliberately does not carry the resource's live value. Every write mints a version, so the
/// newest one already holds it, and `resource_version` rows are immutable — reading the live
/// value from `resource` instead would mean comparing a mutable row against this list, which at
/// READ COMMITTED can disagree with it. The drawer reads only versions, and by id, so there is
/// nothing for a concurrent write to make incoherent.
#[derive(Serialize)]
pub struct ResourceHistory {
    versions: Vec<ResourceVersion>,
    /// Whether this resource's history can ever fill, so the drawer can say an empty one is
    /// permanent rather than promising versions from the next edit. Decided here rather than by
    /// shipping the type out, so INTERNAL_RESOURCE_TYPES is not restated in TypeScript too.
    /// Compared against nothing, so unlike the value it carries no coherence risk.
    versioned: bool,
}

async fn get_resource_history(
    authed: ApiAuthed,
    Extension(user_db): Extension<UserDB>,
    Path((w_id, path)): Path<(String, StripPath)>,
) -> JsonResult<ResourceHistory> {
    let path = path.to_path();
    check_scopes(&authed, || format!("resources:read:{}", path))?;
    let mut tx = user_db.begin(&authed).await?;

    let versions = sqlx::query_as!(
        ResourceVersion,
        "SELECT id, version, created_at, created_by FROM resource_version
         WHERE workspace_id = $1 AND path = $2 ORDER BY id DESC LIMIT $3",
        w_id,
        path,
        MAX_RESOURCE_VERSIONS
    )
    .fetch_all(&mut *tx)
    .await?;
    let resource_type = sqlx::query_scalar!(
        "SELECT resource_type FROM resource WHERE workspace_id = $1 AND path = $2",
        w_id,
        path
    )
    .fetch_optional(&mut *tx)
    .await?;
    tx.commit().await?;

    Ok(Json(ResourceHistory {
        versions,
        versioned: resource_type
            .map(|t| !INTERNAL_RESOURCE_TYPES.contains(&t.as_str()))
            .unwrap_or(true),
    }))
}

/// Collect the references in `value` that no longer point at anything. Covers the three
/// path-addressed forms — `$var:` and `$jsonvar:` resolve against `variable`, `$res:` against
/// `resource`. `$encrypted:` carries its payload inline so there is nothing to look up, and
/// neither resolution nor this check follows references transitively.
///
/// Runs on the caller's RLS-scoped transaction, so a referenced item the caller cannot read is
/// reported as missing. That errs towards warning rather than staying silent, and the reference
/// is unusable to them either way.
async fn missing_references(
    tx: &mut sqlx::PgConnection,
    w_id: &str,
    value: Option<&serde_json::Value>,
) -> Result<Vec<String>> {
    const VAR_PREFIXES: [&str; 2] = ["$var:", "$jsonvar:"];
    const RES_PREFIX: &str = "$res:";

    let mut refs: Vec<String> = vec![];
    fn collect(v: &serde_json::Value, out: &mut Vec<String>) {
        match v {
            // Stated once: adding a form to the consts above must not need a second edit here,
            // or the new form would be collected but never checked (or the reverse).
            serde_json::Value::String(s)
                if VAR_PREFIXES.iter().any(|p| s.starts_with(p)) || s.starts_with(RES_PREFIX) =>
            {
                out.push(s.clone())
            }
            serde_json::Value::Array(a) => a.iter().for_each(|x| collect(x, out)),
            serde_json::Value::Object(o) => o.values().for_each(|x| collect(x, out)),
            _ => {}
        }
    }
    if let Some(v) = value {
        collect(v, &mut refs);
    }
    refs.sort();
    refs.dedup();

    let mut var_paths: Vec<String> = vec![];
    let mut res_paths: Vec<String> = vec![];
    for r in &refs {
        match VAR_PREFIXES.iter().find_map(|p| r.strip_prefix(p)) {
            Some(p) => var_paths.push(p.to_string()),
            None => {
                if let Some(p) = r.strip_prefix(RES_PREFIX) {
                    res_paths.push(p.to_string())
                }
            }
        }
    }

    // Sets, not Vecs: a value carries as many references as its author put in it, and a linear
    // scan per reference would make the cost of one version fetch quadratic in caller-controlled
    // input.
    let existing_vars: std::collections::HashSet<String> = sqlx::query_scalar!(
        "SELECT path FROM variable WHERE workspace_id = $1 AND path = ANY($2)",
        w_id,
        &var_paths[..]
    )
    .fetch_all(&mut *tx)
    .await?
    .into_iter()
    .collect();
    let existing_res: std::collections::HashSet<String> = sqlx::query_scalar!(
        "SELECT path FROM resource WHERE workspace_id = $1 AND path = ANY($2)",
        w_id,
        &res_paths[..]
    )
    .fetch_all(&mut *tx)
    .await?
    .into_iter()
    .collect();

    Ok(refs
        .into_iter()
        .filter(
            |r| match VAR_PREFIXES.iter().find_map(|p| r.strip_prefix(p)) {
                Some(p) => !existing_vars.contains(p),
                None => match r.strip_prefix(RES_PREFIX) {
                    Some(p) => !existing_res.contains(p),
                    None => false,
                },
            },
        )
        .collect())
}

async fn get_resource_version(
    authed: ApiAuthed,
    Extension(user_db): Extension<UserDB>,
    Extension(db): Extension<DB>,
    Path((w_id, id)): Path<(String, i64)>,
) -> JsonResult<ResourceVersionWithValue> {
    let mut tx = user_db.begin(&authed).await?;

    let row = sqlx::query!(
        "SELECT id, version, path, created_at, created_by, value FROM resource_version
         WHERE workspace_id = $1 AND id = $2",
        w_id,
        id
    )
    .fetch_optional(&mut *tx)
    .await?;
    let row = not_found_if_none(row, "ResourceVersion", id.to_string())?;
    check_scopes(&authed, || format!("resources:read:{}", row.path))?;

    let missing = missing_references(&mut tx, &w_id, row.value.as_ref()).await?;
    tx.commit().await?;
    // A fork job gets every version of a copied item as live's rule gives the item itself.
    let value = match fork_raw_value(&db, &w_id, &row.path, &authed).await? {
        Some(v) => v,
        None => row.value,
    };

    Ok(Json(ResourceVersionWithValue {
        id: row.id,
        version: row.version,
        created_at: row.created_at,
        created_by: row.created_by,
        value,
        missing_references: missing,
    }))
}

/// Drop every version of a resource except the one matching its current value.
///
/// The remediation for a credential that was stored inline in a resource value (which `wmill`
/// pushes and `setResource` writes can do, unlike the UI form) and has since been rotated:
/// without this, rotating leaves the old secret readable in the history by anyone who can read
/// the resource. All-but-current rather than per-version because such a secret sits in every
/// version from its introduction to the rotation, so deleting them one at a time would silently
/// leave copies behind.
async fn clear_resource_history(
    authed: ApiAuthed,
    Extension(db): Extension<DB>,
    Extension(user_db): Extension<UserDB>,
    Path((w_id, path)): Path<(String, StripPath)>,
) -> Result<String> {
    let path = path.to_path();
    check_scopes(&authed, || format!("resources:write:{}", path))?;
    require_owner_of_path(&authed, path)?;

    // Confirm the caller can see the resource under their own RLS before deleting anything with
    // the unrestricted pool — resource_version grants users SELECT only, so the delete cannot run
    // through user_db.
    let mut tx = user_db.begin(&authed).await?;
    let exists = sqlx::query_scalar!(
        "SELECT EXISTS(SELECT 1 FROM resource WHERE workspace_id = $1 AND path = $2)",
        w_id,
        path
    )
    .fetch_one(&mut *tx)
    .await?;
    tx.commit().await?;
    if !exists.unwrap_or(false) {
        return Err(Error::NotFound(format!("Resource {} not found", path)));
    }

    let mut tx = db.begin().await?;
    let deleted = sqlx::query!(
        "DELETE FROM resource_version rv
         WHERE rv.workspace_id = $1 AND rv.path = $2
           AND rv.id != (
               SELECT max(id) FROM resource_version l
               WHERE l.workspace_id = rv.workspace_id AND l.path = rv.path
           )",
        w_id,
        path
    )
    .execute(&mut *tx)
    .await?;
    audit_log(
        &mut *tx,
        &authed,
        "resources.clear_history",
        ActionKind::Delete,
        &w_id,
        Some(path),
        None,
    )
    .await?;
    tx.commit().await?;

    Ok(format!(
        "cleared {} past versions of resource {}",
        deleted.rows_affected(),
        path
    ))
}

async fn restore_resource_version(
    authed: ApiAuthed,
    Extension(db): Extension<DB>,
    Extension(user_db): Extension<UserDB>,
    Extension(webhook): Extension<WebhookShared>,
    Path((w_id, id)): Path<(String, i64)>,
) -> Result<String> {
    let mut tx = user_db.clone().begin(&authed).await?;
    let row = sqlx::query!(
        "SELECT path, value, version FROM resource_version WHERE workspace_id = $1 AND id = $2",
        w_id,
        id
    )
    .fetch_optional(&mut *tx)
    .await?;
    let row = not_found_if_none(row, "ResourceVersion", id.to_string())?;
    tx.commit().await?;

    check_scopes(&authed, || format!("resources:write:{}", row.path))?;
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

    // Writes the old value forward as a new version rather than rewinding, so the history stays
    // append-only, the restore is itself attributable, and the restore can be undone in turn.
    set_resource_value(
        &authed,
        &db,
        &user_db,
        &webhook,
        &w_id,
        &row.path,
        row.value,
        "resources.restore_version",
    )
    .await?;

    Ok(format!(
        "resource {} restored to version {}",
        row.path, row.version
    ))
}

#[derive(Serialize)]
pub struct FileResourceTypeInfo {
    pub format_extension: Option<String>,
    pub is_fileset: bool,
}

async fn file_resource_ext_to_resource_type(
    Extension(db): Extension<DB>,
    Path(w_id): Path<String>,
) -> JsonResult<HashMap<String, FileResourceTypeInfo>> {
    #[derive(sqlx::FromRow)]
    struct LocalFileResourceExtension {
        name: String,
        format_extension: Option<String>,
        is_fileset: bool,
    }

    let r = sqlx::query_as!(LocalFileResourceExtension, "
        SELECT name, format_extension, is_fileset FROM resource_type WHERE (format_extension IS NOT NULL OR is_fileset = true) AND (workspace_id = $1 OR workspace_id = 'admins')", w_id)
        .fetch_all(&db)
        .await?;

    let hashmap: HashMap<String, FileResourceTypeInfo> = r
        .into_iter()
        .map(|entry| {
            (
                entry.name,
                FileResourceTypeInfo {
                    format_extension: entry.format_extension,
                    is_fileset: entry.is_fileset,
                },
            )
        })
        .collect();

    Ok(Json(hashmap))
}

async fn list_resource_types(
    Extension(db): Extension<DB>,
    Path(w_id): Path<String>,
) -> JsonResult<Vec<ResourceType>> {
    let rows = sqlx::query_as!(
        ResourceType,
        "SELECT workspace_id, name, schema, description, created_by, edited_at, format_extension, is_fileset, display_name, deprecated from resource_type WHERE (workspace_id = $1 OR workspace_id = 'admins') ORDER \
         BY name",
        &w_id
    )
    .fetch_all(&db)
    .await?;

    Ok(Json(rows))
}

async fn list_resource_types_names(
    Extension(db): Extension<DB>,
    Path(w_id): Path<String>,
) -> JsonResult<Vec<String>> {
    let rows = sqlx::query_scalar!(
        "SELECT name from resource_type WHERE (workspace_id = $1 OR workspace_id = 'admins') \
         ORDER BY name",
        &w_id
    )
    .fetch_all(&db)
    .await?;

    Ok(Json(rows))
}

#[derive(Serialize)]
struct ResourceTypeCount {
    resource_type: String,
    count: i64,
}

/// How many resources of each type this workspace holds — how popular a type is *here*,
/// which is what the pickers rank on below the hub's own pick counts.
async fn list_resource_counts_by_type(
    authed: ApiAuthed,
    Extension(user_db): Extension<UserDB>,
    Path(w_id): Path<String>,
) -> JsonResult<Vec<ResourceTypeCount>> {
    // A count per type is aggregate, so there is no path to narrow it by: a token scoped
    // to individual resources gets nothing rather than a total spanning paths it cannot
    // read. Callers treat the refusal as "no local signal".
    check_scopes(&authed, || "resources:read".to_string())?;
    let mut tx = user_db.begin(&authed).await?;
    let rows = sqlx::query!(
        "SELECT resource_type, count(*) as \"count!\" FROM resource WHERE workspace_id = $1 GROUP BY resource_type",
        &w_id
    )
    .fetch_all(&mut *tx)
    .await?;
    tx.commit().await?;

    Ok(Json(
        rows.into_iter()
            .map(|r| ResourceTypeCount { resource_type: r.resource_type, count: r.count })
            .collect(),
    ))
}

/// A hub read, remembered with the hub it came from: `hub_base_url` is a live instance
/// setting, so a cache ignoring it would keep serving the previous hub's answers.
struct HubCached<T> {
    hub_base_url: String,
    fetched_at: std::time::Instant,
    value: T,
}

/// The index changes only when a resource type is published to the hub; picks move slowly
/// and only reorder a list. Both are read on every drawer open, hence caching at all.
const HUB_RT_INDEX_TTL: std::time::Duration = std::time::Duration::from_secs(60 * 60);
const HUB_RT_PICKS_TTL: std::time::Duration = std::time::Duration::from_secs(5 * 60);

/// How long a *failed* index read is remembered. Short, and deliberately not the hour a
/// success is good for: this read is on the path of every picker open, so an unreachable
/// hub must not cost an outbound timeout each time, while one blip must not silence pick
/// reporting for an hour.
const HUB_RT_INDEX_FAILURE_TTL: std::time::Duration = std::time::Duration::from_secs(60);

static HUB_RT_INDEX: LazyLock<
    std::sync::RwLock<Option<HubCached<Option<HashMap<String, HubResourceType>>>>>,
> = LazyLock::new(|| std::sync::RwLock::new(None));
static HUB_RT_PICKS: LazyLock<std::sync::RwLock<Option<HubCached<Vec<HubResourceTypePicks>>>>> =
    LazyLock::new(|| std::sync::RwLock::new(None));

fn hub_cache_get<T: Clone>(
    cache: &std::sync::RwLock<Option<HubCached<T>>>,
    hub_base_url: &str,
    ttl: std::time::Duration,
) -> Option<T> {
    let guard = cache.read().ok()?;
    let entry = guard.as_ref()?;
    (entry.hub_base_url == hub_base_url && entry.fetched_at.elapsed() < ttl)
        .then(|| entry.value.clone())
}

fn hub_cache_put<T>(cache: &std::sync::RwLock<Option<HubCached<T>>>, hub_base_url: &str, value: T) {
    if let Ok(mut guard) = cache.write() {
        *guard = Some(HubCached {
            hub_base_url: hub_base_url.to_string(),
            fetched_at: std::time::Instant::now(),
            value,
        });
    }
}

#[derive(Deserialize)]
struct HubResourceTypeEntry {
    id: i64,
    name: String,
    /// Optional so a hub that does not send it costs only the mapping. Required, it would
    /// fail the whole parse and take pick reporting — which needs just the id — with it.
    #[serde(default)]
    app: Option<String>,
}

#[derive(Clone)]
struct HubResourceType {
    id: i64,
    /// The integration the type belongs to. Usually the type's own name, but not always:
    /// `discord_webhook` and `discord_bot_configuration` are both `discord`, and only the
    /// hub knows that. Without it a workspace holding a `discord_webhook` resource looks
    /// like one that has never touched Discord.
    app: String,
}

/// Reads the index cache, choosing the TTL by what is stored: a failure expires far sooner
/// than a success. `None` is a miss, `Some(None)` a remembered failure.
fn hub_index_cached(hub_base_url: &str) -> Option<Option<HashMap<String, HubResourceType>>> {
    let guard = HUB_RT_INDEX.read().ok()?;
    let entry = guard.as_ref()?;
    if entry.hub_base_url != hub_base_url {
        return None;
    }
    let ttl = if entry.value.is_some() {
        HUB_RT_INDEX_TTL
    } else {
        HUB_RT_INDEX_FAILURE_TTL
    };
    (entry.fetched_at.elapsed() < ttl).then(|| entry.value.clone())
}

/// What the hub knows about every published resource type, keyed by the name Windmill
/// addresses it by. `None` when the hub cannot be reached or does not answer with a list.
async fn hub_resource_types(
    db: &DB,
    hub_base_url: &str,
) -> Option<HashMap<String, HubResourceType>> {
    if let Some(cached) = hub_index_cached(hub_base_url) {
        return cached;
    }
    let index = async {
        let response = windmill_common::utils::http_get_from_hub(
            &windmill_common::utils::HTTP_CLIENT,
            &format!("{hub_base_url}/resource_types/list"),
            false,
            None,
            Some(db),
        )
        .await
        .ok()?;
        if !response.status().is_success() {
            return None;
        }
        // Only the id and the app are kept. That listing carries every type's schema —
        // around a megabyte — and neither reporting a pick nor grouping types by
        // integration needs it.
        Some(
            response
                .json::<Vec<HubResourceTypeEntry>>()
                .await
                .ok()?
                .into_iter()
                .map(|rt| {
                    let app = rt.app.unwrap_or_else(|| rt.name.clone());
                    (rt.name, HubResourceType { id: rt.id, app })
                })
                .collect::<HashMap<String, HubResourceType>>(),
        )
    }
    .await;

    hub_cache_put(&HUB_RT_INDEX, hub_base_url, index.clone());
    index
}

#[derive(Serialize)]
struct PickHubResourceTypeResult {
    success: bool,
}

/// Tells the hub a resource type was taken into a workspace, which is the counter its
/// `/resource_types/picked` ranking reads.
///
/// Never fails the caller: a hub predating the route, an unreachable one, and a type that
/// is local-only all mean the same thing — not counted — and the request that reaches here
/// has already saved the user's resource.
///
/// POST, and scoped as a write, because it changes state on the hub under the instance's
/// own credentials. The sibling `/type/*` routes are metadata reads that a `resources:run`
/// app-embed token may make, and both the method and this check keep such a token — which
/// is untrusted app JavaScript — from driving hub counters through us.
async fn pick_hub_resource_type(
    authed: ApiAuthed,
    Extension(db): Extension<DB>,
    Path((_w_id, name)): Path<(String, String)>,
) -> JsonResult<PickHubResourceTypeResult> {
    check_scopes(&authed, || "resources:write".to_string())?;
    let hub_base_url = (**windmill_common::HUB_BASE_URL.load()).clone();
    let success = async {
        let id = hub_resource_types(&db, &hub_base_url).await?.get(&name)?.id;
        let response = windmill_common::utils::http_get_from_hub(
            &windmill_common::utils::HTTP_CLIENT,
            &format!("{hub_base_url}/resource_types/{id}/pick"),
            false,
            None,
            Some(&db),
        )
        .await
        .ok()?;
        Some(response.status().is_success())
    }
    .await
    .unwrap_or(false);

    if !success {
        tracing::debug!("hub did not record a pick for resource type {name}");
    }
    Ok(Json(PickHubResourceTypeResult { success }))
}

#[derive(Deserialize, Clone)]
struct HubResourceTypePicks {
    name: String,
    /// The hub counts picks in a bigint, which its driver serialises as a string.
    #[serde(deserialize_with = "windmill_common::more_serde::maybe_number")]
    picks: i64,
}

#[derive(Deserialize)]
struct HubPickedResourceTypes {
    resource_types: Vec<HubResourceTypePicks>,
}

#[cfg(test)]
mod hub_picks_tests {
    use super::*;

    /// Two properties of the index cache that a later edit could quietly drop: it is keyed on
    /// the hub it came from, and a failure is forgotten long before a success is.
    #[test]
    fn the_index_cache_is_keyed_on_the_hub_and_forgets_failures_sooner() {
        let index = || {
            Some(HashMap::from([(
                "slack".to_string(),
                HubResourceType { id: 1, app: "slack".to_string() },
            )]))
        };

        hub_cache_put(&HUB_RT_INDEX, "https://hub.example", index());
        assert!(hub_index_cached("https://hub.example").is_some_and(|v| v.is_some()));
        // Switching hubs must miss rather than serve the previous hub's mapping.
        assert!(hub_index_cached("https://other.example").is_none());

        // A remembered failure reads as a hit (so the hub is not re-attempted) carrying
        // nothing, and only until the shorter of the two TTLs.
        hub_cache_put(&HUB_RT_INDEX, "https://hub.example", None);
        assert!(hub_index_cached("https://hub.example").is_some_and(|v| v.is_none()));
        assert!(HUB_RT_INDEX_FAILURE_TTL < HUB_RT_INDEX_TTL);

        if let Ok(mut guard) = HUB_RT_INDEX.write() {
            *guard = None;
        }
    }

    /// The hub counts picks in a bigint, which postgres.js serialises as a string. Typing
    /// the field as a plain i64 fails the whole response, and the ranking silently empties.
    #[test]
    fn picks_decode_from_a_string_or_a_number() {
        let parsed: HubPickedResourceTypes = serde_json::from_str(
            r#"{"resource_types":[{"name":"slack","picks":"42"},{"name":"github","picks":7}]}"#,
        )
        .unwrap();
        assert_eq!(
            parsed
                .resource_types
                .iter()
                .map(|rt| (rt.name.as_str(), rt.picks))
                .collect::<Vec<_>>(),
            vec![("slack", 42), ("github", 7)]
        );
    }
}

/// One hub resource type as the pickers need it.
#[derive(Serialize)]
struct HubResourceTypeInfo {
    name: String,
    /// The integration it belongs to, so a caller can total a workspace's resources per
    /// integration rather than per type.
    app: String,
    picks: i64,
}

/// What the hub knows about its resource types: which integration each belongs to, and how
/// often each has been picked.
///
/// Empty rather than an error when the hub answers neither read, so the pickers treat an
/// older or private hub as "no hub signal" and fall back to what the workspace itself uses.
/// The two reads degrade independently: a hub that lists types but has no `picked` route
/// still supplies the type-to-integration mapping, which is what decides whether a
/// workspace's resources are recognised as belonging to an integration at all.
async fn list_hub_resource_type_info(
    Extension(db): Extension<DB>,
) -> JsonResult<Vec<HubResourceTypeInfo>> {
    let hub_base_url = (**windmill_common::HUB_BASE_URL.load()).clone();
    let picks = match hub_cache_get(&HUB_RT_PICKS, &hub_base_url, HUB_RT_PICKS_TTL) {
        Some(picks) => picks,
        None => {
            let fetched = async {
                let response = windmill_common::utils::http_get_from_hub(
                    &windmill_common::utils::HTTP_CLIENT,
                    &format!("{hub_base_url}/resource_types/picked"),
                    false,
                    Some(vec![("limit", "200".to_string())]),
                    Some(&db),
                )
                .await
                .ok()?;
                if !response.status().is_success() {
                    return None;
                }
                Some(
                    response
                        .json::<HubPickedResourceTypes>()
                        .await
                        .ok()?
                        .resource_types,
                )
            }
            .await
            .unwrap_or_default();
            hub_cache_put(&HUB_RT_PICKS, &hub_base_url, fetched.clone());
            fetched
        }
    };

    let mut picks_by_name: HashMap<String, i64> =
        picks.into_iter().map(|rt| (rt.name, rt.picks)).collect();
    let index = hub_resource_types(&db, &hub_base_url)
        .await
        .unwrap_or_default();

    let mut info: Vec<HubResourceTypeInfo> = index
        .into_iter()
        .map(|(name, rt)| HubResourceTypeInfo {
            picks: picks_by_name.remove(&name).unwrap_or(0),
            name,
            app: rt.app,
        })
        .collect();
    // What the index did not account for is a type the picks read knows and the listing does
    // not — which is what a hub answering only the second read looks like. Its own name is
    // the same guess a caller makes for any type the mapping misses.
    info.extend(
        picks_by_name
            .into_iter()
            .map(|(name, picks)| HubResourceTypeInfo { app: name.clone(), name, picks }),
    );

    Ok(Json(info))
}

async fn get_resource_type(
    authed: ApiAuthed,
    Extension(user_db): Extension<UserDB>,
    Path((w_id, name)): Path<(String, String)>,
) -> JsonResult<ResourceType> {
    let mut tx = user_db.begin(&authed).await?;

    let resource_type_o = sqlx::query_as!(
        ResourceType,
        "SELECT workspace_id, name, schema, description, created_by, edited_at, format_extension, is_fileset, display_name, deprecated from resource_type WHERE name = $1 AND (workspace_id = $2 OR workspace_id = 'admins')",
        &name,
        &w_id
    )
    .fetch_optional(&mut *tx)
    .await?;
    tx.commit().await?;

    let resource_type = not_found_if_none(resource_type_o, "ResourceType", name)?;
    Ok(Json(resource_type))
}

async fn exists_resource_type(
    Extension(db): Extension<DB>,
    Path((w_id, name)): Path<(String, String)>,
) -> JsonResult<bool> {
    let exists = sqlx::query_scalar!(
        "SELECT EXISTS(SELECT 1 FROM resource_type WHERE name = $1 AND (workspace_id = $2 OR workspace_id = 'admins'))",
        name,
        w_id
    )
    .fetch_one(&db)
    .await?
    .unwrap_or(false);

    Ok(Json(exists))
}

/// Trimmed, blank as none, and held to the column's 100 characters, so an over-long name is
/// refused with a message rather than a database error.
fn normalize_display_name(name: Option<&str>) -> Result<Option<String>> {
    let Some(name) = name.map(str::trim).filter(|n| !n.is_empty()) else {
        return Ok(None);
    };
    if name.chars().count() > 100 {
        return Err(Error::BadRequest(
            "display_name must be at most 100 characters".to_string(),
        ));
    }
    Ok(Some(name.to_string()))
}

async fn create_resource_type(
    authed: ApiAuthed,
    Extension(db): Extension<DB>,
    Extension(user_db): Extension<UserDB>,
    Extension(webhook): Extension<WebhookShared>,
    Path(w_id): Path<String>,
    Json(resource_type): Json<CreateResourceType>,
) -> Result<(StatusCode, String)> {
    // Resource types are shared by the whole workspace, so a path-scoped token cannot write them.
    check_scopes(&authed, || "resources:write".to_string())?;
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

    check_proper_type_name(&resource_type.name)?;

    let mut tx = user_db.begin(&authed).await?;

    check_rt_path_conflict(&mut tx, &w_id, &resource_type.name).await?;

    let is_fileset = resource_type.is_fileset.unwrap_or(false);

    if is_fileset && resource_type.format_extension.is_some() {
        return Err(Error::BadRequest(
            "A fileset resource type cannot have a format_extension".to_string(),
        ));
    }
    let display_name = normalize_display_name(resource_type.display_name.as_deref())?;

    sqlx::query!(
        "INSERT INTO resource_type
            (workspace_id, name, schema, description, created_by, format_extension, is_fileset, display_name, edited_at)
            VALUES ($1, $2, $3, $4, $5, $6, $7, $8, now())",
        w_id,
        resource_type.name,
        resource_type.schema,
        resource_type.description,
        authed.username,
        resource_type.format_extension,
        is_fileset,
        display_name,
    )
    .execute(&mut *tx)
    .await?;

    audit_log(
        &mut *tx,
        &authed,
        "resource_types.create",
        ActionKind::Create,
        &w_id,
        Some(&resource_type.name),
        None,
    )
    .await?;
    tx.commit().await?;

    handle_deployment_metadata(
        &authed.email,
        &authed.username,
        &db,
        &w_id,
        DeployedObject::ResourceType { path: resource_type.name.clone() },
        Some(format!(
            "Resource Type '{}' created",
            resource_type.name.clone()
        )),
        true,
        None,
    )
    .await?;

    webhook.send_message(
        w_id.clone(),
        WebhookMessage::CreateResourceType { name: resource_type.name.clone() },
    );

    Ok((
        StatusCode::CREATED,
        format!("resource_type {} created", resource_type.name),
    ))
}

async fn check_rt_path_conflict<'c>(
    tx: &mut Transaction<'c, Postgres>,
    w_id: &str,
    name: &str,
) -> Result<()> {
    let exists = sqlx::query_scalar!(
        "SELECT EXISTS(SELECT 1 FROM resource_type WHERE name = $1 AND workspace_id = $2)",
        name,
        w_id
    )
    .fetch_one(&mut **tx)
    .await?
    .unwrap_or(false);
    if exists {
        return Err(Error::BadRequest(format!(
            "Resource type {} already exists",
            name
        )));
    }
    return Ok(());
}

async fn delete_resource_type(
    authed: ApiAuthed,
    Extension(db): Extension<DB>,
    Extension(user_db): Extension<UserDB>,
    Extension(webhook): Extension<WebhookShared>,
    Path((w_id, name)): Path<(String, String)>,
) -> Result<String> {
    require_admin(authed.is_admin, &authed.username)?;
    check_scopes(&authed, || "resources:write".to_string())?;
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

    let deleted_name = sqlx::query_scalar!(
        "DELETE FROM resource_type WHERE name = $1 AND workspace_id = $2 RETURNING name",
        name,
        w_id
    )
    .fetch_optional(&mut *tx)
    .await?;

    not_found_if_none(deleted_name, "ResourceType", &name)?;

    audit_log(
        &mut *tx,
        &authed,
        "resource_types.delete",
        ActionKind::Delete,
        &w_id,
        Some(&name),
        None,
    )
    .await?;
    tx.commit().await?;

    handle_deployment_metadata(
        &authed.email,
        &authed.username,
        &db,
        &w_id,
        DeployedObject::ResourceType { path: name.clone() },
        None,
        true,
        None,
    )
    .await?;

    webhook.send_message(
        w_id.clone(),
        WebhookMessage::DeleteResourceType { name: name.clone() },
    );

    Ok(format!("resource_type {} deleted", name))
}

async fn update_resource_type(
    authed: ApiAuthed,
    Extension(db): Extension<DB>,
    Extension(user_db): Extension<UserDB>,
    Extension(webhook): Extension<WebhookShared>,
    Path((w_id, name)): Path<(String, String)>,
    Json(ns): Json<EditResourceType>,
) -> Result<String> {
    check_scopes(&authed, || "resources:write".to_string())?;
    use sql_builder::prelude::*;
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

    let mut sqlb = SqlBuilder::update_table("resource_type");
    sqlb.and_where_eq("name", "?".bind(&name));
    sqlb.and_where_eq("workspace_id", "?".bind(&w_id));
    if let Some(nschema) = ns.schema {
        sqlb.set_str("schema", nschema);
    }
    if let Some(ndesc) = ns.description {
        sqlb.set_str("description", ndesc);
    }
    if let Some(is_fileset) = ns.is_fileset {
        sqlb.set("is_fileset", if is_fileset { "TRUE" } else { "FALSE" });
    }
    if let Some(format_extension) = ns.format_extension.clone() {
        match format_extension {
            Some(ext) => sqlb.set_str("format_extension", ext),
            None => sqlb.set("format_extension", "NULL"),
        };
    }
    if let Some(display_name) = &ns.display_name {
        match normalize_display_name(display_name.as_deref())? {
            Some(name) => sqlb.set_str("display_name", name),
            None => sqlb.set("display_name", "NULL"),
        };
    }
    sqlb.set_str("edited_at", "now()");
    let sql = sqlb.sql().map_err(|e| Error::internal_err(e.to_string()))?;
    let mut tx = user_db.begin(&authed).await?;

    // Creation refuses the pair outright, so an edit must too — otherwise the same
    // impossible type (a set of files that is also one file) is reachable by setting
    // either half on an existing row. Whichever half the request omits is read from
    // the row being edited, inside this transaction and with the row locked: read
    // outside it, two concurrent edits each supplying one half would both pass.
    let current = sqlx::query!(
        "SELECT is_fileset, format_extension FROM resource_type
         WHERE name = $1 AND workspace_id = $2 FOR UPDATE",
        &name,
        &w_id
    )
    .fetch_optional(&mut *tx)
    .await?;
    let effective_is_fileset = ns
        .is_fileset
        .unwrap_or_else(|| current.as_ref().map(|c| c.is_fileset).unwrap_or(false));
    let effective_format_extension = match &ns.format_extension {
        Some(value) => value.clone(),
        None => current.and_then(|c| c.format_extension),
    };
    if effective_is_fileset && effective_format_extension.is_some() {
        return Err(Error::BadRequest(
            "A fileset resource type cannot have a format_extension".to_string(),
        ));
    }

    sqlx::query(&sql).execute(&mut *tx).await?;
    audit_log(
        &mut *tx,
        &authed,
        "resource_types.update",
        ActionKind::Update,
        &w_id,
        Some(&name),
        None,
    )
    .await?;
    tx.commit().await?;

    handle_deployment_metadata(
        &authed.email,
        &authed.username,
        &db,
        &w_id,
        DeployedObject::ResourceType { path: name.clone() },
        None,
        true,
        None,
    )
    .await?;

    webhook.send_message(
        w_id.clone(),
        WebhookMessage::UpdateResourceType { name: name.clone() },
    );

    Ok(format!("resource_type {} updated", name))
}

#[cfg(any(
    feature = "http_trigger",
    feature = "postgres_trigger",
    feature = "mqtt_trigger",
    feature = "amqp_trigger",
    all(
        feature = "enterprise",
        any(
            feature = "sqs_trigger",
            feature = "gcp_trigger",
            feature = "azure_trigger",
            feature = "kafka",
            feature = "nats"
        )
    )
))]
pub async fn try_get_resource_from_db_as<T>(
    authed: &ApiAuthed,
    user_db: Option<UserDB>,
    db: &DB,
    resource_path: &str,
    w_id: &str,
) -> Result<T>
where
    T: serde::de::DeserializeOwned,
{
    let resource = get_resource_value_interpolated_internal(
        &DbWithOptAuthed::from_authed(authed, db.clone(), user_db),
        &w_id,
        &resource_path,
        None,
        None,
        false,
    )
    .await?;

    let resource = match resource {
        Some(resource) => serde_json::from_value::<T>(resource)
            .map_err(|e| Error::SerdeJson { error: e, location: "resources.rs".to_string() })?,
        None => {
            return {
                Err(Error::NotFound(format!(
                    "resource at path :{} do not exist",
                    &resource_path
                )))
            }
        }
    };

    Ok(resource)
}

#[derive(Deserialize, Serialize)]
struct GitRepositoryResource {
    url: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    branch: Option<String>,
}

/// Extracts the hostname from a git URL.
///
/// Handles standard URLs (`https://host/path`, `ssh://user@host/path`) and
/// SCP-style (`user@host:path`).
fn extract_host_from_git_url(url: &str) -> Option<String> {
    if let Some(after_scheme) = url.split("://").nth(1) {
        // The authority ends at the first '/', '?', or '#'; the credentials '@'
        // must be searched only within it, else a '@' in the path/query/fragment
        // mis-scopes the host (SSRF bypass, GHSA-p5cj-8cfh-mjv6).
        let authority_end = after_scheme
            .find(|c| c == '/' || c == '?' || c == '#')
            .unwrap_or(after_scheme.len());
        let authority = &after_scheme[..authority_end];
        let host_part = match authority.rfind('@') {
            Some(pos) => &authority[pos + 1..],
            None => authority,
        };
        // Handle IPv6 in brackets: [::1]
        if host_part.starts_with('[') {
            let end = host_part.find(']')?;
            let host = &host_part[1..end];
            return if host.is_empty() {
                None
            } else {
                Some(host.to_lowercase())
            };
        }
        let host = host_part.rsplit_once(':').map_or(host_part, |(h, _)| h);
        if host.is_empty() {
            return None;
        }
        return Some(host.to_lowercase());
    }

    // SCP-style: user@host:path. The host is bounded by the first ':' (which
    // begins the path); credentials are taken from the last '@' within that
    // authority, mirroring the scheme path so a planted '@' cannot mis-scope it.
    if url.contains('@') {
        let authority = url.split(':').next().unwrap_or(url);
        let host = match authority.rfind('@') {
            Some(pos) => &authority[pos + 1..],
            None => authority,
        };
        if host.is_empty() {
            return None;
        }
        return Some(host.to_lowercase());
    }

    None
}

/// Strip the userinfo from a git URL. These probes run against URLs that embed a
/// credential (a `$var:` token, or one minted from an `AZURE_DEVOPS_TOKEN(...)`
/// placeholder), and their errors are persisted as the repository's sync status and
/// rendered in the UI. git's own redaction cannot be relied on — it drops the userinfo
/// from `unable to access '<url>'` but echoes it in `could not read Password for
/// '<url>'` — so anything that formats a probe URL has to strip it here.
fn redact_git_url_credentials(url: &str) -> String {
    match git_url_userinfo_range(url) {
        Some(r) => format!("{}***{}", &url[..r.start], &url[r.end..]),
        None => url.to_string(),
    }
}

/// Byte range of a git URL's userinfo (the credentials before the authority's '@'),
/// for both `scheme://user[:pass]@host/path` and SCP-style `user@host:path`.
///
/// The authority ends at the first '/', '?' or '#' and the credentials are the *last*
/// '@' within it, so an '@' planted in the path cannot mis-scope the split
/// (GHSA-p5cj-8cfh-mjv6).
fn git_url_userinfo_range(url: &str) -> Option<std::ops::Range<usize>> {
    let (authority_start, authority) = match url.find("://") {
        Some(scheme_sep) => {
            let start = scheme_sep + 3;
            let after = &url[start..];
            let end = after
                .find(|c| c == '/' || c == '?' || c == '#')
                .unwrap_or(after.len());
            (start, &after[..end])
        }
        // SCP-style `[user@]host:path` has no scheme, and its authority is bounded by
        // the first ':' — never by the last '@', which an '@' in the path would move
        // (the same mis-scoping `extract_host_from_git_url` guards against). scp syntax
        // has no password field, so bounding this way cannot cut a credential in half.
        None if url.contains('@') => (0, url.split(':').next().unwrap_or(url)),
        None => return None,
    };
    let at = authority.rfind('@')?;
    (at > 0).then(|| authority_start..authority_start + at)
}

fn git_url_userinfo(url: &str) -> Option<&str> {
    git_url_userinfo_range(url).map(|r| &url[r])
}

/// Validates a git URL to prevent option injection, SSRF, and local file read. The
/// syntax and scheme checks apply to every caller; the private-host refusal only
/// where [`private_git_host_allowed`] refuses `caller`.
async fn validate_git_url(url: &str, caller: GitRemoteCaller) -> Result<()> {
    let url = url.trim();
    if url.is_empty() {
        return Err(Error::BadRequest("Git URL cannot be empty".to_string()));
    }
    if url.starts_with('-') {
        return Err(Error::BadRequest(
            "Git URL cannot start with '-' (potential option injection)".to_string(),
        ));
    }
    if url.contains('\0') || url.contains('\n') || url.contains('\r') {
        return Err(Error::BadRequest(
            "Git URL contains invalid characters".to_string(),
        ));
    }
    // Reject query/fragment components. git remote URLs never need them, and
    // allowing them lets the URL's true authority (what git actually dials)
    // diverge from the host we validate, e.g.
    // `http://127.0.0.1/repo.git#@github.com/...` (SSRF, GHSA-p5cj-8cfh-mjv6).
    if url.contains('?') || url.contains('#') {
        return Err(Error::BadRequest(
            "Git URL cannot contain '?' or '#' characters".to_string(),
        ));
    }
    // Every probe URL is validated, so this catches a caller that reached git without
    // expanding the placeholder — which git would otherwise report as an unresolvable
    // host, the placeholder's own '/' having truncated the authority.
    if url.contains(AZURE_DEVOPS_TOKEN_PLACEHOLDER) {
        return Err(Error::BadRequest(
            "Git URL still contains an unexpanded AZURE_DEVOPS_TOKEN(...) placeholder".to_string(),
        ));
    }

    let lower = url.to_lowercase();

    // Allowlist of URL formats — blocks file://, ftp://, local paths, etc.
    let has_valid_scheme = lower.starts_with("https://")
        || lower.starts_with("http://")
        || lower.starts_with("git://")
        || lower.starts_with("ssh://");

    // SCP-style: user@host:path (no scheme, has @ before :)
    let is_scp_style = !url.contains("://") && url.contains('@') && url.contains(':');

    if !has_valid_scheme && !is_scp_style {
        return Err(Error::BadRequest(
            "Git URL must use https://, http://, git://, ssh://, or user@host:path format"
                .to_string(),
        ));
    }

    let host = extract_host_from_git_url(url)
        .ok_or_else(|| Error::BadRequest("Could not parse hostname from git URL".to_string()))?;

    // Scheme and option-injection validation above applies to every caller.
    if private_git_host_allowed(caller) {
        return Ok(());
    }
    let hint = private_git_host_hint(caller)
        .map(|h| format!(" {h}"))
        .unwrap_or_default();

    if host == "localhost" || host.ends_with(".local") || host == "[::1]" {
        return Err(Error::BadRequest(format!(
            "Git URLs targeting localhost or local network are not allowed.{hint}"
        )));
    }

    // Check literal IP addresses
    if let Ok(ip) = host.parse::<IpAddr>() {
        if is_private_ip(&ip) {
            return Err(Error::BadRequest(format!(
                "Git URLs targeting private or reserved IP addresses are not allowed.{hint}"
            )));
        }
    } else {
        // Hostname — resolve via DNS and reject if any address is private. Fail
        // closed: a resolution error (or an empty answer) must not skip the
        // private-IP check, else an unresolvable-at-check-time host slips
        // straight through to git.
        let addrs: Vec<std::net::SocketAddr> = tokio::net::lookup_host(format!("{}:443", host))
            .await
            .map_err(|e| {
                Error::BadRequest(format!("Failed to resolve git URL host '{}': {}", host, e))
            })?
            .collect();
        if addrs.is_empty() {
            return Err(Error::BadRequest(format!(
                "Git URL host '{}' did not resolve to any address",
                host
            )));
        }
        for addr in addrs {
            if is_private_ip(&addr.ip()) {
                return Err(Error::BadRequest(format!(
                    "Git URL hostname resolves to a private or reserved IP address.{hint}"
                )));
            }
        }
    }

    Ok(())
}

use windmill_common::git_sync_oss::validate_git_ref;

#[derive(Serialize)]
struct GitCommitHashResponse {
    commit_hash: String,
}

#[derive(Deserialize)]
struct GitCommitHashQuery {
    git_ssh_identity: Option<String>,
}

async fn get_git_commit_hash(
    authed: ApiAuthed,
    Extension(user_db): Extension<UserDB>,
    Extension(db): Extension<DB>,
    Path((w_id, path)): Path<(String, StripPath)>,
    Query(query): Query<GitCommitHashQuery>,
) -> JsonResult<GitCommitHashResponse> {
    let path = path.to_path();

    check_scopes(&authed, || format!("resources:read:{}", path))?;

    let db_with_opt_authed =
        DbWithOptAuthed::from_authed(&authed, db.clone(), Some(user_db.clone()));
    let git_repo_resource_value = get_resource_value_interpolated_internal(
        &db_with_opt_authed,
        &w_id,
        path,
        None,
        None,
        false,
    )
    .await
    .map_err(|e| Error::NotFound(format!("Access to resource {} denied: ({e})", path)))?;

    let Some(git_repo_resource_value) = git_repo_resource_value else {
        return Err(Error::NotFound(format!("Resource {} not found", path)).into());
    };
    let caller = if authed.is_admin {
        GitRemoteCaller::AdminOrSystem
    } else {
        GitRemoteCaller::NonAdmin
    };

    // App-backed repos store a tokenless URL, so the `ls-remote` below can't
    // authenticate. Reuse the poller's REST head lookup, which mints an
    // installation token server-side rather than embedding one in a URL here.
    // It returns `None` for a repo that isn't app-backed, which is exactly the
    // ls-remote case below. It serves a non-admin only the repository an admin
    // approved on the resource.
    #[cfg(all(feature = "enterprise", feature = "private"))]
    if git_repo_resource_value
        .get("is_github_app")
        .and_then(|v| v.as_bool())
        .unwrap_or(false)
    {
        if let Some((_, commit_hash)) =
            windmill_common::git_sync_ee::get_app_repo_head_for_autopull(&db, &w_id, path, caller)
                .await?
        {
            return Ok(Json(GitCommitHashResponse { commit_hash }));
        }
    }

    let mut git_resource: GitRepositoryResource = serde_json::from_value(git_repo_resource_value)
        .map_err(|e| {
        Error::BadRequest(format!("Invalid git repository resource format: {}", e))
    })?;
    git_resource.url =
        resolve_azure_devops_url(&db_with_opt_authed, &w_id, &git_resource.url, false, caller)
            .await?;
    // A credential is stored under the repository it was issued for, so a
    // resource repointed elsewhere finds none. Which credential can be attached
    // is bounded by that; who may use it is bounded here: admins only, since
    // nothing records an admin's approval of the URL as for the installation
    // credential above.
    let plain_url = git_resource.url.clone();
    git_resource.url =
        windmill_common::git_sync_oss::with_stored_credential(&db, &w_id, git_resource.url).await?;
    if git_resource.url != plain_url {
        require_admin(authed.is_admin, &authed.username)?;
    }

    let identities: Vec<String> = query
        .git_ssh_identity
        .map(|s| {
            s.split(",")
                .filter_map(|s| {
                    if !s.is_empty() {
                        Some(s.to_string())
                    } else {
                        None
                    }
                })
                .collect()
        })
        .unwrap_or(vec![]);

    let (git_ssh_cmd, filenames) =
        get_git_ssh_cmd(&authed, &user_db, &db, &w_id, identities).await?;

    let commit_hash = get_repo_latest_commit_hash(&git_resource, git_ssh_cmd, caller).await;

    delete_paths(&filenames).await;

    Ok(Json(GitCommitHashResponse { commit_hash: commit_hash? }))
}

async fn write_ssh_file(
    authed: &ApiAuthed,
    user_db: &UserDB,
    db: &DB,
    w_id: &str,
    var_path: &str,
) -> std::result::Result<std::path::PathBuf, (error::Error, std::path::PathBuf)> {
    let id_file_name = format!(".ssh_id_priv_{}", Uuid::new_v4());
    let loc = std::path::Path::new(&*WINDMILL_DIR)
        .join("ssh_ids")
        .join(id_file_name);

    let userdb_authed = DbWithOptAuthed::from_authed(authed, db.clone(), Some(user_db.clone()));
    let mut content = crate::variables::get_value_internal(&userdb_authed, &w_id, &var_path, false)
        .await
        .map_err(|e| {
            (
                error::Error::NotFound(format!(
                    "Variable {var_path} not found for git ssh identity: {e:#}"
                )),
                loc.clone(),
            )
        })?;
    content.push_str("\n");

    if let Some(p) = &loc.parent() {
        tokio::fs::create_dir_all(p)
            .await
            .map_err(|e| (e.into(), loc.clone()))?;
    }
    tokio::fs::write(&loc, content)
        .await
        .map_err(|e| (e.into(), loc.clone()))?;

    #[cfg(unix)]
    {
        let perm = std::os::unix::fs::PermissionsExt::from_mode(0o600);
        tokio::fs::set_permissions(&loc, perm)
            .await
            .map_err(|e| (e.into(), loc.clone()))?;
    }

    return Ok(loc);
}

async fn delete_paths(paths: &Vec<std::path::PathBuf>) {
    for path in paths {
        let _ = tokio::fs::remove_file(&path).await;
    }
}

async fn get_git_ssh_cmd(
    authed: &ApiAuthed,
    user_db: &UserDB,
    db: &DB,
    w_id: &str,
    git_ssh_identity: Vec<String>,
) -> error::Result<(Option<String>, Vec<std::path::PathBuf>)> {
    if git_ssh_identity.len() > 5 {
        return Err(error::Error::BadRequest(
            "Too many ssh identities, try using at most 1".to_string(),
        ));
    }
    if git_ssh_identity.len() == 0 {
        return Ok((None, vec![]));
    }

    let mut ssh_id_files = vec![];
    let mut file_paths = vec![];
    for var_path in git_ssh_identity.iter() {
        match write_ssh_file(authed, user_db, db, w_id, &var_path).await {
            Ok(loc) => {
                ssh_id_files.push(format!(
                    " -i '{}'",
                    loc.to_string_lossy().replace('\'', r"'\''")
                ));
                file_paths.push(loc);
            }
            Err((e, loc)) => {
                file_paths.push(loc);
                delete_paths(&file_paths).await;
                return Err(e);
            }
        }
    }

    let git_ssh_cmd = format!("ssh -o StrictHostKeyChecking=no{}", ssh_id_files.join(""));
    Ok((Some(git_ssh_cmd), file_paths))
}

/// Run a git remote probe with a hard per-command deadline. The auto-pull poller
/// polls a bounded number of repositories at once, so an unresponsive remote must
/// not keep its place among them (or leave a hung child process behind — `output_with_timeout` kills and reaps its whole process group).
const GIT_PROBE_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(60);

/// `git` command for a remote probe, with HTTP redirects disabled. `validate_git_url`
/// checks the host in the URL, never one a redirect names; git's default
/// (`http.followRedirects=initial`) would let a public remote 302 the probe of a
/// caller refused private hosts onto one. Build every probe through this.
///
/// The transports are pinned too: an SCP-shaped remote-helper string such as
/// `ext::<command>@host:path` passes the URL check for a caller allowed private
/// hosts, and only git's own config would stop it from running the command.
fn git_probe_command() -> Command {
    let mut git_cmd = Command::new("git");
    git_cmd.args(["-c", "http.followRedirects=false"]);
    git_cmd.env("GIT_ALLOW_PROTOCOL", "http:https:ssh:git");
    git_cmd
}

/// Whether git gave up on a redirect it was told not to follow. libcurl reports it
/// as a plain status, so the code is all there is to key on.
fn is_refused_redirect(stderr: &str) -> bool {
    stderr.contains("returned error: 30")
}

/// Decode a failed probe's stderr, naming the remedy when the remote redirected
/// somewhere the `.git` retry could not reach (an `http://` URL upgraded to https,
/// say) — `git_probe_command` refuses redirects, so nothing else explains the status.
///
/// `probe_url` is the URL the probe ran against, and its userinfo is scrubbed from the
/// output: git strips credentials from some messages but not all — a token in the
/// username position comes back verbatim in `could not read Password for
/// 'https://<token>@host'` — and these strings are persisted as a repository's sync
/// status and rendered in the UI.
fn git_probe_stderr(stderr: Vec<u8>, probe_url: &str) -> String {
    let stderr =
        String::from_utf8(stderr).unwrap_or_else(|_| "Failed to decode stderr".to_string());
    // Scrub the `<userinfo>@` form git prints, not the bare userinfo: a one-character
    // username would otherwise be replaced everywhere it happens to occur.
    let stderr = match git_url_userinfo(probe_url) {
        Some(userinfo) => stderr.replace(&format!("{userinfo}@"), "***@"),
        None => stderr,
    };
    if is_refused_redirect(&stderr) {
        format!(
            "{} (the remote redirects, and redirects are not followed; set the repository URL to the address it redirects to)",
            stderr.trim_end()
        )
    } else {
        stderr
    }
}

/// The `.git` form of an http(s) repository URL, when that is a different URL.
/// Hosts that serve the bare path as a redirect (gitlab.com answers
/// `/group/project` with a 301 to `/group/project.git`) are otherwise unreachable
/// now that probes refuse redirects.
fn dot_git_url(url: &str) -> Option<String> {
    let url = url.trim().trim_end_matches('/');
    let lower = url.to_lowercase();
    let after_scheme = lower
        .strip_prefix("https://")
        .or_else(|| lower.strip_prefix("http://"))?;
    // Only a non-empty path may be extended. With nothing after the authority,
    // appending lands inside it instead — `https://host` becomes the unvalidated
    // host `https://host.git`, `https://host:8443` a bogus port — which is the hop
    // onto an unchecked address that refusing redirects exists to prevent.
    let path = after_scheme.split_once('/')?.1;
    if path.is_empty() || path.ends_with(".git") {
        return None;
    }
    Some(format!("{}.git", url))
}

/// Run a remote probe, retrying against [`dot_git_url`] if the remote answered the
/// URL as given with a redirect. Extending the path keeps the retry on the host of
/// the URL `validate_git_url` checked, which is exactly what following the redirect
/// would not guarantee. `build` must produce the probe for the URL it is handed.
///
/// A retry that also fails reports the *original* failure, so the caller's message
/// describes the URL the user configured.
async fn run_git_probe_for_url<F>(url: &str, what: &str, build: F) -> Result<std::process::Output>
where
    F: Fn(&str) -> Command,
{
    let output = run_git_probe(build(url), what).await?;
    if output.status.success() || !is_refused_redirect(&String::from_utf8_lossy(&output.stderr)) {
        return Ok(output);
    }
    let Some(retry_url) = dot_git_url(url) else {
        return Ok(output);
    };
    let retried = run_git_probe(build(&retry_url), what).await?;
    Ok(if retried.status.success() {
        retried
    } else {
        output
    })
}

async fn run_git_probe(git_cmd: Command, what: &str) -> Result<std::process::Output> {
    match windmill_common::child_process::output_with_timeout(git_cmd, GIT_PROBE_TIMEOUT)
        .await
        .map_err(|e| Error::internal_err(format!("Failed to execute git command: {}", e)))?
    {
        Some(output) => Ok(output),
        None => Err(Error::internal_err(format!(
            "git {} timed out after {}s",
            what,
            GIT_PROBE_TIMEOUT.as_secs()
        ))),
    }
}

/// Git-sync repository URLs may carry `AZURE_DEVOPS_TOKEN(<path/to/azure/resource>)`
/// where a credential belongs: an Azure DevOps access token minted at use time from
/// that `azure` resource's client credentials. The hub sync scripts expand it in
/// TypeScript before running git; the probes below shell out to git from the backend,
/// so they must expand it too or git is handed the literal placeholder (whose '/'
/// truncates the authority, and curl rejects the resulting hostname).
const AZURE_DEVOPS_TOKEN_PLACEHOLDER: &str = "AZURE_DEVOPS_TOKEN(";

/// Azure DevOps resource id the token is minted for, and the endpoint that mints it —
/// both identical to the hub sync scripts', so a repository that authenticates for a
/// sync job authenticates for these probes too.
const AZURE_DEVOPS_RESOURCE_ID: &str = "499b84ac-1321-427f-aa17-267ca6975798/.default";
const AZURE_LOGIN_HOST: &str = "https://login.microsoftonline.com";

/// Minted tokens, keyed by a digest of the credentials they came from — never by
/// resource path, so a cache hit cannot hand a token to a caller who was not able to
/// read the resource itself. Auto-pull probes every repository on an interval; without
/// this, every tick would mint a fresh token.
static AZURE_DEVOPS_TOKEN_CACHE: LazyLock<DashMap<String, (String, i64)>> =
    LazyLock::new(DashMap::new);

/// Shaved off a token's advertised lifetime so one is never handed out as it expires.
const AZURE_TOKEN_EXPIRY_MARGIN_S: i64 = 60;

/// Lifetime assumed when the token response omits `expires_in`.
const AZURE_TOKEN_FALLBACK_LIFETIME_S: i64 = 300;

/// Whether the span `start..end` of `url` is the userinfo of an https authority.
/// The placeholder contains '/', which truncates the authority for any left-to-right
/// parse, so terminators falling inside the span are skipped rather than honored.
///
/// https only: over plaintext an on-path attacker answers the probe's first request
/// with a Basic challenge, and git retries carrying the minted token.
fn span_is_https_userinfo(url: &str, start: usize, end: usize) -> bool {
    let Some(scheme_sep) = url.find("://") else {
        return false;
    };
    if !url[..scheme_sep].eq_ignore_ascii_case("https") {
        return false;
    }
    let body_start = scheme_sep + 3;
    if start < body_start {
        return false;
    }
    let authority_end = url[body_start..]
        .char_indices()
        .map(|(i, c)| (body_start + i, c))
        .find(|&(i, c)| (i < start || i >= end) && (c == '/' || c == '?' || c == '#'))
        .map_or(url.len(), |(i, _)| i);
    // Taking the authority's *last* '@' is what makes one inside the span harmless:
    // such a match sits before `end` and fails the comparison.
    url[body_start..authority_end]
        .rfind('@')
        .is_some_and(|rel| end <= body_start + rel)
}

/// Locate the placeholder in a git URL, returning `(whole placeholder, resource path)`.
fn parse_azure_devops_placeholder(url: &str) -> Result<Option<(&str, &str)>> {
    let Some(start) = url.find(AZURE_DEVOPS_TOKEN_PLACEHOLDER) else {
        return Ok(None);
    };
    let after = &url[start + AZURE_DEVOPS_TOKEN_PLACEHOLDER.len()..];
    // Greedy to the last ')', matching the hub scripts' `AZURE_DEVOPS_TOKEN\((.+)\)`.
    let end = after.rfind(')').ok_or_else(|| {
        Error::BadRequest(
            "Git repository URL has an unterminated AZURE_DEVOPS_TOKEN(...) placeholder"
                .to_string(),
        )
    })?;
    let end = start + AZURE_DEVOPS_TOKEN_PLACEHOLDER.len() + end + 1;
    // Anywhere but the userinfo, the minted token would be spliced into a part of the
    // URL that git echoes verbatim in its failure messages (which are persisted as the
    // repository's sync status) and that credential redaction does not cover.
    if !span_is_https_userinfo(url, start, end) {
        return Err(Error::BadRequest(
            "The AZURE_DEVOPS_TOKEN(...) placeholder must be the credentials of an https git URL, i.e. directly before the '@'".to_string(),
        ));
    }
    Ok(Some((
        &url[start..end],
        &after[..end - start - AZURE_DEVOPS_TOKEN_PLACEHOLDER.len() - 1],
    )))
}

/// Hosts an Azure DevOps token may be sent to. The minted token is an AAD token for
/// the Azure DevOps resource id, so Microsoft is the only party it is meaningful to.
fn is_azure_devops_host(host: &str) -> bool {
    let host = host.trim_end_matches('.');
    host == "dev.azure.com"
        || host.ends_with(".dev.azure.com")
        || host == "visualstudio.com"
        || host.ends_with(".visualstudio.com")
}

/// Expand an `AZURE_DEVOPS_TOKEN(...)` placeholder in a git URL, or return the URL
/// unchanged when it has none. The referenced resource is read through `dba`, so an
/// authed caller only reaches credentials they can already read.
async fn resolve_azure_devops_url(
    dba: &DbWithOptAuthed<'_, ApiAuthed>,
    w_id: &str,
    url: &str,
    allow_cache: bool,
    caller: GitRemoteCaller,
) -> Result<String> {
    // Trim first: the http(s) gates the callers apply trim too, so a stored URL with
    // leading whitespace must not reach the scheme check here as a non-http one.
    let url = url.trim();
    let Some((placeholder, resource_path)) = parse_azure_devops_placeholder(url)? else {
        return Ok(url.to_string());
    };

    // Vet the destination before minting: a URL the host checks would reject must not
    // cost a live credential (nor cache one), and whoever can edit the URL would
    // otherwise drive a token mint per poll tick.
    let probe_url = url.replace(placeholder, "windmill");
    validate_git_url(&probe_url, caller).await?;

    // The background poller reads the referenced resource under the system identity,
    // which bypasses RLS. Confining the destination is what keeps that from becoming an
    // exfiltration primitive: whoever can write this URL picks both the resource path
    // and the host, so an unconfined splice would hand a credential they cannot read to
    // a host they choose. Unlike `$var:`, which substitutes a whole value and so cannot
    // place a secret inside a caller-chosen URL, this placeholder is a substring.
    let host = extract_host_from_git_url(&probe_url)
        .ok_or_else(|| Error::BadRequest("Could not parse hostname from git URL".to_string()))?;
    if !is_azure_devops_host(&host) {
        return Err(Error::BadRequest(format!(
            "An AZURE_DEVOPS_TOKEN(...) placeholder is only allowed on an Azure DevOps URL (dev.azure.com or visualstudio.com), not '{host}'"
        )));
    }

    let value =
        get_git_sync_resource_value(dba, w_id, resource_path, allow_cache)
            .await
            .map_err(|e| {
                Error::BadRequest(format!(
                    "Azure resource '{resource_path}' referenced by the git repository URL could not be read: {e}"
                ))
            })?
            .ok_or_else(|| {
                Error::NotFound(format!(
                    "Azure resource '{resource_path}' referenced by the git repository URL was not found"
                ))
            })?;

    let field = |name: &str| -> Result<String> {
        value
            .get(name)
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
            .map(|s| s.to_string())
            .ok_or_else(|| {
                Error::BadRequest(format!(
                    "Azure resource '{resource_path}' referenced by the git repository URL has no '{name}'"
                ))
            })
    };
    let token = mint_azure_devops_token(
        &field("azureTenantId")?,
        &field("azureClientId")?,
        &field("azureClientSecret")?,
        allow_cache,
    )
    .await?;

    Ok(url.replace(placeholder, &token))
}

fn collect_value_refs<'a>(v: &'a serde_json::Value, out: &mut Vec<&'a str>) {
    match v {
        serde_json::Value::String(s)
            if s.starts_with("$var:") || s.starts_with("$jsonvar:") || s.starts_with("$res:") =>
        {
            out.push(s)
        }
        serde_json::Value::Array(a) => a.iter().for_each(|x| collect_value_refs(x, out)),
        serde_json::Value::Object(o) => o.values().for_each(|x| collect_value_refs(x, out)),
        _ => {}
    }
}

/// A resource value may only hold `$var:`/`$res:` references its writer can resolve. Some
/// resources are resolved by the workspace rather than a user (those named in the workspace
/// settings, and what they reference in turn), so the check runs on every write of a value,
/// not only on what the write adds: a kept reference rides along with the rest of the value.
/// A reference to a path that does not exist yet is allowed where the writer could create it,
/// so nothing created there later is out of the writer's reach. Readability is checked by
/// visibility rather than by resolving, so no secret is decrypted for the check.
pub async fn authorize_value_references(
    authed: &ApiAuthed,
    db: &DB,
    user_db: &UserDB,
    w_id: &str,
    path: &str,
    value: Option<&serde_json::Value>,
) -> Result<()> {
    let Some(value) = value else {
        return Ok(());
    };
    if authed.is_admin {
        return Ok(());
    }
    let mut refs = vec![];
    collect_value_refs(value, &mut refs);
    if refs.is_empty() {
        return Ok(());
    }
    let mut tx = user_db.clone().begin(authed).await?;
    let mut pending = vec![(
        path.to_string(),
        refs.into_iter().map(String::from).collect::<Vec<_>>(),
    )];
    let mut seen_resources = std::collections::HashSet::new();
    while let Some((owner, refs)) = pending.pop() {
        for r in refs {
            let (kind, ref_path) = r.split_once(':').unwrap_or_default();
            let is_res = kind == "$res";
            if is_res && !seen_resources.insert(ref_path.to_string()) {
                check_scopes(authed, || format!("resources:read:{ref_path}"))?;
                continue;
            }
            let visible = if is_res {
                let v = sqlx::query_scalar!(
                    "SELECT value from resource WHERE path = $1 AND workspace_id = $2",
                    ref_path,
                    &w_id
                )
                .fetch_optional(&mut *tx)
                .await?;
                if let Some(Some(v)) = &v {
                    let mut nested = vec![];
                    collect_value_refs(v, &mut nested);
                    let nested = nested.into_iter().map(String::from).collect();
                    pending.push((ref_path.to_string(), nested));
                }
                v.is_some()
            } else {
                sqlx::query_scalar!(
                    "SELECT EXISTS(SELECT 1 FROM variable WHERE path = $1 AND workspace_id = $2)",
                    ref_path,
                    w_id
                )
                .fetch_one(&mut *tx)
                .await?
                .unwrap_or(false)
            };
            let domain = if is_res { "resources" } else { "variables" };
            if visible {
                if is_res {
                    check_scopes(authed, || format!("resources:read:{ref_path}"))?;
                } else {
                    check_resource_var_ref_scope(authed, &owner, ref_path)?;
                }
                continue;
            }
            let exists = if is_res {
                sqlx::query_scalar!(
                    "SELECT EXISTS(SELECT 1 FROM resource WHERE path = $1 AND workspace_id = $2)",
                    ref_path,
                    w_id
                )
                .fetch_one(db)
                .await?
            } else {
                sqlx::query_scalar!(
                    "SELECT EXISTS(SELECT 1 FROM variable WHERE path = $1 AND workspace_id = $2)",
                    ref_path,
                    w_id
                )
                .fetch_one(db)
                .await?
            };
            let creatable = exists == Some(false)
                && windmill_api_auth::require_rename_destination_writer(authed, ref_path, w_id, db)
                    .await
                    .is_ok();
            if !creatable {
                return Err(Error::PermissionDenied(format!(
                    "The value references {r}, which you cannot read"
                )));
            }
            check_scopes(authed, || format!("{domain}:write:{ref_path}"))?;
        }
    }
    tx.commit().await?;
    Ok(())
}

/// Gate writing an `AZURE_DEVOPS_TOKEN(...)` reference into a resource value.
///
/// The background probes mint from the named `azure` resource under the system identity,
/// which bypasses RLS, and no principal exists at that point to authorize against — so
/// authorization cannot be enforced where the credential is used, only where the
/// reference is introduced. A read check alone would not survive that gap: the reference
/// names a resource whose own value stays mutable, and repointing it at `$res:`/`$var:`
/// the writer cannot read would be a later write this never sees.
///
/// Hence workspace admin, who can already read every resource in the workspace: the
/// escalation a mutable reference would otherwise buy is one the configurer already has.
/// The read check stays as a typo guard, so a reference to a nonexistent resource fails
/// at configuration time rather than as a puzzling sync error later.
///
/// Only the `url` field is inspected, and with the same parser the probes use, so the
/// path checked here is exactly the path they will resolve.
pub async fn authorize_azure_devops_reference(
    authed: &ApiAuthed,
    db: &DB,
    user_db: &UserDB,
    w_id: &str,
    value: Option<&serde_json::Value>,
) -> Result<()> {
    let Some(url) = value.and_then(|v| v.get("url")).and_then(|u| u.as_str()) else {
        return Ok(());
    };
    let Some((_, resource_path)) = parse_azure_devops_placeholder(url.trim())? else {
        return Ok(());
    };

    if !authed.is_admin {
        return Err(Error::PermissionDenied(format!(
            "Only a workspace admin can point a git repository URL at AZURE_DEVOPS_TOKEN({resource_path}): background sync mints that credential under an identity that bypasses resource permissions"
        )));
    }

    let dba = DbWithOptAuthed::from_authed(authed, db.clone(), Some(user_db.clone()));
    let readable =
        get_resource_value_interpolated_internal(&dba, w_id, resource_path, None, None, false)
            .await
            .unwrap_or(None);
    if readable.is_none() {
        return Err(Error::PermissionDenied(format!(
            "Cannot reference AZURE_DEVOPS_TOKEN({resource_path}) in a git repository URL: no such resource"
        )));
    }
    Ok(())
}

/// `allow_cache` carries the caller's freshness requirement through to the token, not
/// just to the resource read: an on-demand check must not succeed on a token minted
/// before the Azure app's permissions were last changed.
async fn mint_azure_devops_token(
    tenant_id: &str,
    client_id: &str,
    client_secret: &str,
    allow_cache: bool,
) -> Result<String> {
    use sha2::{Digest, Sha256};

    let mut hasher = Sha256::new();
    for part in [tenant_id, client_id, client_secret] {
        hasher.update(part.as_bytes());
        hasher.update([0u8]);
    }
    let cache_key = hex::encode(hasher.finalize());
    let now = chrono::Utc::now().timestamp();
    // Entries are only ever replaced by a later mint for the same credentials, so a
    // rotated secret's entry would otherwise sit here for the process's lifetime.
    AZURE_DEVOPS_TOKEN_CACHE.retain(|_, (_, expires_at)| *expires_at > now);
    if allow_cache {
        let cached = AZURE_DEVOPS_TOKEN_CACHE
            .get(&cache_key)
            .map(|e| e.value().0.clone());
        if let Some(token) = cached {
            return Ok(token);
        }
    }

    let response = windmill_common::utils::HTTP_CLIENT
        .post(format!("{AZURE_LOGIN_HOST}/{tenant_id}/oauth2/token"))
        .form(&[
            ("client_id", client_id),
            ("client_secret", client_secret),
            ("grant_type", "client_credentials"),
            ("resource", AZURE_DEVOPS_RESOURCE_ID),
        ])
        .send()
        .await
        .map_err(|e| {
            Error::BadRequest(format!("Failed to request an Azure DevOps token: {e:#}"))
        })?;

    let status = response.status();
    let body = response.text().await.unwrap_or_default();
    if !status.is_success() {
        return Err(Error::BadRequest(format!(
            "Azure DevOps token request failed ({status}): {}",
            windmill_common::utils::truncate_with_ellipsis(&body, 500)
        )));
    }

    #[derive(Deserialize)]
    struct AzureTokenResponse {
        access_token: String,
        expires_in: Option<Value>,
    }
    let parsed: AzureTokenResponse = serde_json::from_str(&body)
        .map_err(|e| Error::BadRequest(format!("Unexpected Azure DevOps token response: {e}")))?;

    // The v1 token endpoint returns `expires_in` as a string, the v2 one as a number.
    let lifetime = parsed
        .expires_in
        .as_ref()
        .and_then(|v| {
            v.as_i64()
                .or_else(|| v.as_str().and_then(|s| s.parse::<i64>().ok()))
        })
        .unwrap_or(AZURE_TOKEN_FALLBACK_LIFETIME_S);
    AZURE_DEVOPS_TOKEN_CACHE.insert(
        cache_key,
        (
            parsed.access_token.clone(),
            now + (lifetime - AZURE_TOKEN_EXPIRY_MARGIN_S).max(0),
        ),
    );

    Ok(parsed.access_token)
}

/// A resource read by the git probes. Only the auto-pull poller passes `allow_cache`, and it
/// re-reads the same credentials every tick, so its secret reads are audited periodically; an
/// on-demand check is audited every time.
async fn get_git_sync_resource_value(
    dba: &DbWithOptAuthed<'_, ApiAuthed>,
    w_id: &str,
    resource_path: &str,
    allow_cache: bool,
) -> Result<Option<serde_json::Value>> {
    let budget = if allow_cache {
        InterpolationBudget::for_background_poll()
    } else {
        InterpolationBudget::new()
    };
    interpolate_resource_value(dba, w_id, resource_path, None, None, allow_cache, budget).await
}

/// System identity used by background git-sync polling. SECURITY: bypasses resource
/// RLS — see [`resolve_git_repository_resource`] for the caller obligations.
fn git_sync_system_dba(db: &DB) -> DbWithOptAuthed<'static, ApiAuthed> {
    DbWithOptAuthed::DB {
        db: db.clone(),
        audit_author: windmill_common::audit::AuditAuthor {
            username: "git_sync_auto_pull".to_string(),
            email: windmill_common::users::SUPERADMIN_SYNC_EMAIL.to_string(),
            username_override: None,
            token_prefix: None,
        },
    }
}

async fn get_repo_latest_commit_hash(
    git_resource: &GitRepositoryResource,
    git_ssh_command: Option<String>,
    caller: GitRemoteCaller,
) -> Result<String> {
    // Validate URL and branch to prevent option injection and SSRF attacks
    validate_git_url(&git_resource.url, caller).await?;

    let ref_spec = git_resource
        .branch
        .as_deref()
        .filter(|s| !s.is_empty())
        .unwrap_or("HEAD");

    // Validate ref_spec if it's not the default HEAD
    if ref_spec != "HEAD" {
        validate_git_ref(ref_spec)?;
    }

    let output = run_git_probe_for_url(&git_resource.url, "ls-remote", |url| {
        let mut git_cmd = git_probe_command();
        git_cmd.args(["ls-remote", url, ref_spec]);
        if let Some(git_ssh_command) = git_ssh_command.as_deref() {
            git_cmd.env("GIT_SSH_COMMAND", git_ssh_command);
        }
        git_cmd.stderr(Stdio::piped());
        git_cmd
    })
    .await?;

    if !output.status.success() {
        let stderr = git_probe_stderr(output.stderr, &git_resource.url);
        return Err(Error::BadRequest(format!(
            "Error getting git repo commit hash: {}",
            stderr
        )));
    }

    let stdout = String::from_utf8(output.stdout)
        .map_err(|e| Error::internal_err(format!("Failed to decode git output: {}", e)))?;

    let lines: Vec<&str> = stdout.lines().collect();

    if lines.is_empty() {
        return Err(Error::BadRequest(format!(
            "No commits found for reference '{}' in repository '{}'",
            ref_spec,
            redact_git_url_credentials(&git_resource.url)
        )));
    }

    let commit_hash = lines
        .first()
        .and_then(|line| line.split_whitespace().next())
        .map(|s| s.to_string())
        .ok_or_else(|| {
            Error::BadRequest("Unexpected output format for git ls-remote".to_string())
        })?;

    Ok(commit_hash)
}

/// Load a git-sync repository resource's value with `$var:`/`$res:` references
/// resolved. Shared by the auto-pull poller (`get_git_repo_head_for_autopull`)
/// and deploy-mode detection so the interpolation lives in exactly one place.
///
/// SECURITY: reads under the system identity (`SUPERADMIN_SYNC_EMAIL`), so it
/// **bypasses resource RLS** and returns fully-interpolated JSON that **may
/// contain credentials** — an embedded `$var:` token in the URL, or the `azure`
/// resource named by an `AZURE_DEVOPS_TOKEN(...)` placeholder. Both name a path
/// chosen by whoever can write the repository URL, not by the reader. Callers must
/// have already authorized access to `w_id`, must use it only for git-sync
/// `git_repository` resources, and must **not** return the resolved value to a
/// client — derive and return only non-sensitive facts. Pass `allow_cache=true`
/// only for the poller (its secret reads are audited periodically, not every tick);
/// pass `false` for on-demand reads that must reflect the current resource.
pub async fn resolve_git_repository_resource(
    db: &DB,
    w_id: &str,
    git_repo_resource_path: &str,
    allow_cache: bool,
) -> Result<Option<serde_json::Value>> {
    let resource_path = git_repo_resource_path
        .strip_prefix("$res:")
        .unwrap_or(git_repo_resource_path);

    get_git_sync_resource_value(&git_sync_system_dba(db), w_id, resource_path, allow_cache).await
}

/// Digest of what the auto-pull poller reaches a repository with: its resolved resource, the
/// credential Windmill stores for its URL, the Azure resource that URL may name and the GitHub
/// App installations. The poller retries a failing repository at once when it changes. Keyed
/// with the workspace's encryption key, so that the stored digest gives no way to test guesses
/// of a credential. `None` when one of them cannot be read.
///
/// SECURITY: reads under the system identity, bypassing resource RLS, with the caller
/// obligations of [`resolve_git_repository_resource`]. For the auto-pull poller; never return
/// the digest to a client.
pub async fn auto_pull_credential_fingerprint(
    db: &DB,
    w_id: &str,
    git_repo_resource_path: &str,
) -> Option<String> {
    let value = resolve_git_repository_resource(db, w_id, git_repo_resource_path, true)
        .await
        .ok()??;
    let url = value.get("url").and_then(|v| v.as_str()).unwrap_or("");
    let azure = match parse_azure_devops_placeholder(url.trim()) {
        Ok(Some((_, path))) => {
            get_git_sync_resource_value(&git_sync_system_dba(db), w_id, path, true)
                .await
                .ok()?
        }
        _ => None,
    };
    let url = windmill_common::git_sync_oss::with_stored_credential(db, w_id, url.to_string())
        .await
        .ok()?;
    #[cfg(all(feature = "enterprise", feature = "private"))]
    let app = if value.get("is_github_app").and_then(|v| v.as_bool()) == Some(true) {
        let (holder, installations) =
            windmill_common::git_sync_ee::git_app_installations_for(db, w_id)
                .await
                .ok()?;
        // Reconnecting the managed App replaces this under the same installation id. The
        // installation tokens beside it are left out: they rotate every hour.
        let jwts = sqlx::query_scalar::<_, Option<serde_json::Value>>(
            "SELECT jsonb_path_query_array(git_app_installations, '$[*].jwt_token')
             FROM workspace_settings WHERE workspace_id = $1",
        )
        .bind(&holder)
        .fetch_optional(db)
        .await
        .ok()?
        .flatten();
        let config = windmill_common::global_settings::load_value_from_global_settings(
            db,
            windmill_common::global_settings::GITHUB_ENTERPRISE_APP_SETTING,
        )
        .await
        .ok()?;
        Some((installations, jwts, config))
    } else {
        None
    };
    #[cfg(not(all(feature = "enterprise", feature = "private")))]
    let app = ();
    let key = windmill_common::variables::get_workspace_key(w_id, db)
        .await
        .ok()?;
    Some(windmill_common::utils::calculate_hash(
        &serde_json::json!([key, value, url, azure, app]).to_string(),
    ))
}

/// Resolve a workspace git-sync repository and return its current head commit
/// `(ref_spec, sha)` for the tracked branch, for background auto-pull polling.
/// Returns `Ok(None)` for repos that cannot be polled in-process (GitHub-App
/// repos, which sync via webhooks instead).
pub async fn get_git_repo_head_for_autopull(
    db: &DB,
    w_id: &str,
    git_repo_resource_path: &str,
) -> Result<Option<(String, String)>> {
    let value = resolve_git_repository_resource(db, w_id, git_repo_resource_path, true)
        .await?
        .ok_or_else(|| {
            Error::BadRequest(format!(
                "Git repository resource '{}' not found",
                git_repo_resource_path
                    .strip_prefix("$res:")
                    .unwrap_or(git_repo_resource_path)
            ))
        })?;

    if value
        .get("is_github_app")
        .and_then(|v| v.as_bool())
        .unwrap_or(false)
    {
        return Ok(None);
    }

    let mut git_resource: GitRepositoryResource = serde_json::from_value(value)
        .map_err(|e| Error::BadRequest(format!("Invalid git repository resource: {}", e)))?;

    // The SSH identity is supplied per-call in the authed commit-hash path; the
    // background poller has none, so an SSH remote can't authenticate here. Fail
    // with an actionable message instead of a confusing ls-remote auth error —
    // these repos should use an HTTPS token URL or the GitHub App for auto-pull.
    if !git_resource.url.trim_start().starts_with("http://")
        && !git_resource.url.trim_start().starts_with("https://")
    {
        return Err(Error::BadRequest(
            "Automatic pull can't authenticate an SSH git remote in the background. Use an HTTPS URL with an embedded token, or connect the repository through the GitHub App.".to_string(),
        ));
    }
    git_resource.url = resolve_azure_devops_url(
        &git_sync_system_dba(db),
        w_id,
        &git_resource.url,
        true,
        GitRemoteCaller::AdminOrSystem,
    )
    .await?;
    // A repo whose credential Windmill holds carries none in its URL, so the
    // poller has to attach it here or every probe would be unauthenticated.
    git_resource.url =
        windmill_common::git_sync_oss::with_stored_credential(db, w_id, git_resource.url).await?;

    if let Some(branch) = git_resource.branch.as_deref().filter(|s| !s.is_empty()) {
        let branch = branch.to_string();
        let sha = get_repo_latest_commit_hash(&git_resource, None, GitRemoteCaller::AdminOrSystem)
            .await?;
        return Ok(Some((branch, sha)));
    }

    // No explicit branch: resolve the remote's default-branch NAME along with
    // its head in one call. Fork sync needs the concrete name to scope
    // `wm-fork/<branch>/*`, so a bare "HEAD" ref would silently disable it.
    validate_git_url(&git_resource.url, GitRemoteCaller::AdminOrSystem).await?;
    let output = run_git_probe_for_url(&git_resource.url, "ls-remote --symref HEAD", |url| {
        let mut git_cmd = git_probe_command();
        git_cmd.args(["ls-remote", "--symref", url, "HEAD"]);
        git_cmd.stderr(Stdio::piped());
        git_cmd
    })
    .await?;
    if !output.status.success() {
        let stderr = git_probe_stderr(output.stderr, &git_resource.url);
        return Err(Error::BadRequest(format!(
            "Error resolving git repo HEAD: {}",
            stderr
        )));
    }
    let stdout = String::from_utf8(output.stdout)
        .map_err(|e| Error::internal_err(format!("Failed to decode git output: {}", e)))?;
    let (branch, sha) = parse_ls_remote_symref_head(&stdout);
    let sha = sha.ok_or_else(|| {
        Error::BadRequest(format!(
            "No HEAD found in repository '{}'",
            redact_git_url_credentials(&git_resource.url)
        ))
    })?;
    Ok(Some((branch.unwrap_or_else(|| "HEAD".to_string()), sha)))
}

/// Parse `git ls-remote --symref <url> HEAD` output: the `ref:` line names the
/// default branch, the plain line carries its head sha.
fn parse_ls_remote_symref_head(stdout: &str) -> (Option<String>, Option<String>) {
    let mut branch = None;
    let mut sha = None;
    for line in stdout.lines() {
        let mut parts = line.split_whitespace();
        match (parts.next(), parts.next()) {
            (Some("ref:"), Some(target)) => {
                if let Some(name) = target.strip_prefix("refs/heads/") {
                    branch = Some(name.to_string());
                }
            }
            (Some(hash), Some("HEAD")) => {
                sha = Some(hash.to_string());
            }
            _ => {}
        }
    }
    (branch, sha)
}

/// List the head sha of every `wm-fork/<base_branch>/*` branch — plus any
/// `extra_refs` (dev workspaces' environment-label branches, e.g. `dev`,
/// `staging`) — of a workspace git-sync repository in one `git ls-remote` call,
/// for parent-managed fork sync polling. Same auth model and app-repo exclusion
/// as [`get_git_repo_head_for_autopull`]: returns `Ok(None)` for
/// GitHub-App-backed repos (polled over the API instead) and errors on SSH
/// remotes.
pub async fn get_git_repo_fork_heads_for_autopull(
    db: &DB,
    w_id: &str,
    git_repo_resource_path: &str,
    base_branch: &str,
    extra_refs: &[String],
) -> Result<Option<Vec<(String, String)>>> {
    let resource_path = git_repo_resource_path
        .strip_prefix("$res:")
        .unwrap_or(git_repo_resource_path);

    let dba = git_sync_system_dba(db);
    let value = get_git_sync_resource_value(&dba, w_id, resource_path, true)
        .await?
        .ok_or_else(|| {
            Error::BadRequest(format!(
                "Git repository resource '{}' not found",
                resource_path
            ))
        })?;

    if value
        .get("is_github_app")
        .and_then(|v| v.as_bool())
        .unwrap_or(false)
    {
        return Ok(None);
    }

    let mut git_resource: GitRepositoryResource = serde_json::from_value(value)
        .map_err(|e| Error::BadRequest(format!("Invalid git repository resource: {}", e)))?;
    if !git_resource.url.trim_start().starts_with("http://")
        && !git_resource.url.trim_start().starts_with("https://")
    {
        return Err(Error::BadRequest(
            "Automatic pull can't authenticate an SSH git remote in the background. Use an HTTPS URL with an embedded token, or connect the repository through the GitHub App.".to_string(),
        ));
    }
    git_resource.url = resolve_azure_devops_url(
        &dba,
        w_id,
        &git_resource.url,
        true,
        GitRemoteCaller::AdminOrSystem,
    )
    .await?;
    // Same reason as the head probe above: a repository whose credential Windmill
    // holds carries none in its URL, and listing the fork branches is the half of
    // polling that would otherwise go out unauthenticated.
    git_resource.url =
        windmill_common::git_sync_oss::with_stored_credential(db, w_id, git_resource.url).await?;
    validate_git_url(&git_resource.url, GitRemoteCaller::AdminOrSystem).await?;
    validate_git_ref(base_branch)?;

    for r in extra_refs {
        validate_git_ref(r)?;
    }

    let output = run_git_probe_for_url(&git_resource.url, "ls-remote (fork branches)", |url| {
        let mut git_cmd = git_probe_command();
        git_cmd.args([
            "ls-remote",
            url,
            &format!("refs/heads/wm-fork/{}/*", base_branch),
        ]);
        for r in extra_refs {
            git_cmd.arg(format!("refs/heads/{}", r));
        }
        git_cmd.stderr(Stdio::piped());
        git_cmd
    })
    .await?;
    if !output.status.success() {
        let stderr = git_probe_stderr(output.stderr, &git_resource.url);
        return Err(Error::BadRequest(format!(
            "Error listing fork branches: {}",
            stderr
        )));
    }
    let stdout = String::from_utf8(output.stdout)
        .map_err(|e| Error::internal_err(format!("Failed to decode git output: {}", e)))?;
    let heads = stdout
        .lines()
        .filter_map(|line| {
            let mut parts = line.split_whitespace();
            let sha = parts.next()?;
            let branch = parts.next()?.strip_prefix("refs/heads/")?;
            Some((branch.to_string(), sha.to_string()))
        })
        .collect();
    Ok(Some(heads))
}

#[cfg(all(
    feature = "enterprise",
    any(feature = "nats", feature = "kafka", feature = "sqs_trigger")
))]
pub async fn interpolate(
    authed: &ApiAuthed,
    db: &DB,
    w_id: &str,
    s: String,
) -> std::result::Result<String, anyhow::Error> {
    use serde_json::Value;
    use windmill_common::db::DbWithOptAuthed;
    let value = Value::String(s);
    match transform_json_value(
        &DbWithOptAuthed::from_authed(authed, db.clone(), None),
        w_id,
        value,
        &None,
        None,
        0,
    )
    .await?
    {
        Value::String(s) => Ok(s),
        v => Err(anyhow::anyhow!("Expected string, got {:?}", v)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::sync::{Arc, Mutex};
    use windmill_common::audit::AuditAuthor;
    use windmill_common::db::DbWithOptAuthed;

    #[test]
    fn parse_symref_head_resolves_default_branch() {
        let out = "ref: refs/heads/main\tHEAD\n7ddb8cec9a0000000000000000000000000000aa\tHEAD\n";
        assert_eq!(
            parse_ls_remote_symref_head(out),
            (
                Some("main".to_string()),
                Some("7ddb8cec9a0000000000000000000000000000aa".to_string())
            )
        );
        // Detached/unknown symref: sha still parses, branch stays None.
        let out2 = "1234567890000000000000000000000000000000\tHEAD\n";
        assert_eq!(
            parse_ls_remote_symref_head(out2),
            (
                None,
                Some("1234567890000000000000000000000000000000".to_string())
            )
        );
        assert_eq!(parse_ls_remote_symref_head(""), (None, None));
    }

    fn test_db_with_opt_authed(db: DB) -> DbWithOptAuthed<'static, ApiAuthed> {
        DbWithOptAuthed::DB {
            db,
            audit_author: AuditAuthor {
                username: "test".to_string(),
                email: "test@test.com".to_string(),
                username_override: None,
                token_prefix: None,
            },
        }
    }

    #[tokio::test]
    async fn test_transform_array_over_1000_passthrough() {
        let db_url = std::env::var("DATABASE_URL")
            .unwrap_or("postgres://postgres:changeme@localhost:5432/windmill".to_string());
        let pool = sqlx::PgPool::connect(&db_url).await.unwrap();
        let dba = test_db_with_opt_authed(pool);

        let arr: Vec<Value> = (0..1001).map(|i| json!(format!("$var:x/{i}"))).collect();
        let input = Value::Array(arr.clone());

        let result = transform_json_value(&dba, "test", input, &None, None, 0)
            .await
            .unwrap();

        assert_eq!(result, Value::Array(arr));
    }

    #[tokio::test]
    async fn test_transform_array_non_matching_strings_passthrough() {
        let db_url = std::env::var("DATABASE_URL")
            .unwrap_or("postgres://postgres:changeme@localhost:5432/windmill".to_string());
        let pool = sqlx::PgPool::connect(&db_url).await.unwrap();
        let dba = test_db_with_opt_authed(pool);

        let input = json!(["hello", "world", 42, true, null, {"key": "val"}]);

        let result = transform_json_value(&dba, "test", input.clone(), &None, None, 0)
            .await
            .unwrap();

        assert_eq!(result, input);
    }

    #[tokio::test]
    async fn test_transform_array_resolved_inside_object() {
        let db_url = std::env::var("DATABASE_URL")
            .unwrap_or("postgres://postgres:changeme@localhost:5432/windmill".to_string());
        let pool = sqlx::PgPool::connect(&db_url).await.unwrap();
        let dba = test_db_with_opt_authed(pool);

        let input = json!({"urls": ["$var:u/test/nonexistent", "plain"]});

        let result = transform_json_value(&dba, "test", input, &None, None, 0).await;

        assert!(result.is_err());
    }

    #[tokio::test]
    async fn test_transform_array_attempts_matching_items() {
        let db_url = std::env::var("DATABASE_URL")
            .unwrap_or("postgres://postgres:changeme@localhost:5432/windmill".to_string());
        let pool = sqlx::PgPool::connect(&db_url).await.unwrap();
        let dba = test_db_with_opt_authed(pool);

        let input = json!(["$var:u/test/nonexistent", "plain"]);

        let result = transform_json_value(&dba, "test", input, &None, None, 0).await;

        assert!(result.is_err());
    }

    // Regression test for WIN-1957: deeply nested structures must be bounded so
    // that interpolation cannot recurse without limit (which would otherwise
    // overflow the stack).
    #[tokio::test]
    async fn test_transform_json_value_bounds_recursion_depth() {
        let db_url = std::env::var("DATABASE_URL")
            .unwrap_or("postgres://postgres:changeme@localhost:5432/windmill".to_string());
        let pool = sqlx::PgPool::connect(&db_url).await.unwrap();
        let dba = test_db_with_opt_authed(pool);

        // Build an object nested deeper than the allowed interpolation depth.
        // No `$res:`/`$var:` leaves are involved, so this exercises the depth
        // guard purely on structural recursion (no DB lookups required).
        let mut input = Value::String("plain".to_string());
        for _ in 0..(MAX_RESOURCE_INTERPOLATION_DEPTH as usize + 5) {
            let mut m = serde_json::Map::new();
            m.insert("a".to_string(), input);
            input = Value::Object(m);
        }

        let result = transform_json_value(&dba, "test", input, &None, None, 0).await;

        let err = result.expect_err("deeply nested value should be rejected");
        assert!(
            err.to_string().contains("interpolation depth"),
            "unexpected error: {err}"
        );
    }

    // Regression test for WIN-1957: two resources whose values reference each
    // other via `$res:` must NOT recurse forever (stack overflow / process
    // crash). The resolution terminates with an error at the first repeat.
    //
    // This test needs the real `workspace`/`resource` schema, so it uses
    // `#[sqlx::test]` which provisions a migrated ephemeral database per test
    // (the bare `DATABASE_URL` database in CI has no migrations applied, which
    // previously made the workspace INSERT panic with `relation "workspace"
    // does not exist` — WIN-1958).
    #[sqlx::test(migrations = "../migrations")]
    async fn test_transform_json_value_mutual_resource_recursion_terminates(pool: DB) {
        let w_id = format!("dostest{}", Uuid::new_v4().simple());

        sqlx::query("INSERT INTO workspace (id, name, owner) VALUES ($1, $1, 'test@windmill.dev')")
            .bind(&w_id)
            .execute(&pool)
            .await
            .unwrap();

        sqlx::query(
            "INSERT INTO resource (workspace_id, path, value, resource_type) VALUES \
             ($1, 'f/test/dos_a', $2, 'object'), \
             ($1, 'f/test/dos_b', $3, 'object')",
        )
        .bind(&w_id)
        .bind(json!("$res:f/test/dos_b"))
        .bind(json!("$res:f/test/dos_a"))
        .execute(&pool)
        .await
        .unwrap();

        let dba = test_db_with_opt_authed(pool.clone());
        let result = transform_json_value(
            &dba,
            &w_id,
            Value::String("$res:f/test/dos_a".to_string()),
            &None,
            None,
            0,
        )
        .await;

        // The ephemeral test database is dropped automatically, so no manual
        // row cleanup is required.
        let err = result.expect_err("mutually recursive resources should error, not crash");
        assert!(
            err.to_string().contains("references itself"),
            "unexpected error: {err}"
        );
    }

    #[test]
    fn test_only_a_reference_to_the_resource_itself_is_refused() {
        let path = "f/test/a";
        assert!(refuse_self_reference(path, Some(&json!({"x": ["$res:f/test/a"]}))).is_err());
        for value in [
            json!({"x": "$res:f/test/ab"}),
            json!({"x": "$res:f/test"}),
            json!({"x": "see $res:f/test/a"}),
            json!({"$res:f/test/a": 1}),
            json!({"x": "$var:f/test/a"}),
        ] {
            assert!(refuse_self_reference(path, Some(&value)).is_ok(), "{value}");
        }
    }

    #[test]
    fn test_extract_host_from_git_url() {
        // Standard HTTPS
        assert_eq!(
            extract_host_from_git_url("https://github.com/user/repo.git"),
            Some("github.com".to_string())
        );
        // HTTPS with port
        assert_eq!(
            extract_host_from_git_url("https://git.example.com:8443/repo.git"),
            Some("git.example.com".to_string())
        );
        // SSH with scheme
        assert_eq!(
            extract_host_from_git_url("ssh://git@github.com/user/repo.git"),
            Some("github.com".to_string())
        );
        // SCP-style
        assert_eq!(
            extract_host_from_git_url("git@github.com:user/repo.git"),
            Some("github.com".to_string())
        );
        // Git protocol
        assert_eq!(
            extract_host_from_git_url("git://example.com/repo.git"),
            Some("example.com".to_string())
        );
        // IPv6 in brackets
        assert_eq!(
            extract_host_from_git_url("http://[::1]:8080/repo.git"),
            Some("::1".to_string())
        );
        // Fragment/query must not leak into the authority (GHSA-p5cj-8cfh-mjv6):
        // the host is the real authority, not the '@' planted in the fragment/query.
        assert_eq!(
            extract_host_from_git_url(
                "http://127.0.0.1:40173/repo.git#@github.com/windmill-labs/windmill.git"
            ),
            Some("127.0.0.1".to_string())
        );
        assert_eq!(
            extract_host_from_git_url(
                "http://127.0.0.1:40173/repo.git?@github.com/windmill-labs/windmill.git"
            ),
            Some("127.0.0.1".to_string())
        );
        // Path-less authority terminated by the fragment (exercises the '#' branch
        // of the authority boundary directly).
        assert_eq!(
            extract_host_from_git_url("http://127.0.0.1#@github.com"),
            Some("127.0.0.1".to_string())
        );
        // SCP-style with a planted extra '@' must resolve to the real host, not the
        // credential segment.
        assert_eq!(
            extract_host_from_git_url("a@b@127.0.0.1:user/repo.git"),
            Some("127.0.0.1".to_string())
        );
        // No host extractable
        assert_eq!(extract_host_from_git_url("/local/path"), None);
        assert_eq!(
            extract_host_from_git_url("file:///etc/passwd"),
            Some("".to_string()).filter(|s| !s.is_empty())
        );
    }

    // A caller let through to private hosts must still hit the scheme check.
    #[tokio::test]
    async fn test_validate_git_url_blocks_file_scheme() {
        let result = validate_git_url("file:///etc/passwd", GitRemoteCaller::AdminOrSystem).await;
        assert!(result.is_err());
        assert!(result.unwrap_err().to_string().contains("https://"));
    }

    #[tokio::test]
    async fn test_validate_git_url_blocks_private_ips() {
        let v = |url: &'static str| validate_git_url(url, GitRemoteCaller::NonAdmin);
        assert!(v("http://127.0.0.1/repo.git").await.is_err());
        assert!(v("http://169.254.169.254/latest/meta-data/").await.is_err());
        let err = v("http://10.0.0.1/repo.git").await.unwrap_err();
        assert!(err.to_string().contains("ALLOW_LOCAL_GIT_REMOTES"), "{err}");
        assert!(v("http://172.16.0.1/repo.git").await.is_err());
        assert!(v("http://192.168.1.1/repo.git").await.is_err());
        assert!(v("git://0.0.0.0/repo.git").await.is_err());
        // IPv6 loopback, unique-local, and link-local literals
        assert!(v("git://[::1]/repo.git").await.is_err());
        assert!(v("git://[fd00::1]/repo.git").await.is_err());
        assert!(v("git://[fe80::1]/repo.git").await.is_err());
    }

    #[tokio::test]
    async fn test_validate_git_url_lets_admins_reach_private_hosts() {
        assert!(
            validate_git_url("http://10.0.0.1/repo.git", GitRemoteCaller::AdminOrSystem)
                .await
                .is_ok()
        );
    }

    #[tokio::test]
    async fn test_validate_git_url_blocks_localhost() {
        let v = |url: &'static str| validate_git_url(url, GitRemoteCaller::NonAdmin);
        assert!(v("http://localhost/repo.git").await.is_err());
        assert!(v("http://myhost.local/repo.git").await.is_err());
    }

    #[tokio::test]
    async fn test_validate_git_url_blocks_local_paths() {
        let v = |url: &'static str| validate_git_url(url, GitRemoteCaller::AdminOrSystem);
        assert!(v("/etc/passwd").await.is_err());
        assert!(v("../relative/path").await.is_err());
        assert!(v("./local/repo").await.is_err());
    }

    /// Minimal loopback HTTP server: replies to every request with `response` and
    /// records the request lines it saw. Returns its port and that log.
    async fn spawn_http_stub(response: String) -> (u16, Arc<Mutex<Vec<String>>>) {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let requests = Arc::new(Mutex::new(Vec::new()));
        let requests_srv = requests.clone();
        tokio::spawn(async move {
            while let Ok((mut sock, _)) = listener.accept().await {
                let mut buf = vec![0u8; 4096];
                let n = sock.read(&mut buf).await.unwrap_or(0);
                let line = String::from_utf8_lossy(&buf[..n])
                    .lines()
                    .next()
                    .unwrap_or_default()
                    .to_string();
                requests_srv.lock().unwrap().push(line);
                let _ = sock.write_all(response.as_bytes()).await;
            }
        });
        (port, requests)
    }

    /// A probe against `path` on a stub that redirects everything to `target_port`.
    async fn probe_redirecting_stub(
        path: &str,
        target_port: u16,
    ) -> (std::process::Output, Arc<Mutex<Vec<String>>>) {
        let (redirector_port, redirector_requests) = spawn_http_stub(format!(
            "HTTP/1.1 301 Moved Permanently\r\nLocation: http://127.0.0.1:{}/moved/info/refs?service=git-upload-pack\r\nContent-Length: 0\r\n\r\n",
            target_port
        ))
        .await;
        let url = format!("http://127.0.0.1:{}{}", redirector_port, path);
        let output = run_git_probe_for_url(&url, "ls-remote (test)", |url| {
            let mut git_cmd = git_probe_command();
            git_cmd.args(["ls-remote", url, "HEAD"]);
            git_cmd.env("GIT_TERMINAL_PROMPT", "0");
            // curl routes even loopback through an ambient `http_proxy`, which
            // would leave the stub unreached and the assertions vacuously true.
            git_cmd.env("no_proxy", "*").env("NO_PROXY", "*");
            git_cmd.stderr(Stdio::piped());
            git_cmd
        })
        .await
        .unwrap();
        (output, redirector_requests)
    }

    #[tokio::test]
    async fn test_git_probe_refuses_redirects() {
        // `validate_git_url` only vets the URL's host, so a probe that follows a
        // 301 dials an address nothing validated. Redirect one probe and require
        // git to stop at the 301 without ever reaching the target.
        let (target_port, target_requests) = spawn_http_stub(
            "HTTP/1.1 500 Internal Server Error\r\nContent-Length: 0\r\n\r\n".to_string(),
        )
        .await;
        let (output, _) = probe_redirecting_stub("/repo.git", target_port).await;

        assert!(!output.status.success());
        assert!(
            target_requests.lock().unwrap().is_empty(),
            "git followed the redirect to the unvalidated target"
        );
        let stderr = git_probe_stderr(output.stderr, "");
        assert!(
            stderr.contains("301") && stderr.contains("redirects are not followed"),
            "the failure should name the refused redirect and its remedy, got: {stderr}"
        );
    }

    #[tokio::test]
    async fn test_git_probe_retries_dot_git_on_redirect() {
        // gitlab.com answers `/group/project` with a redirect to the `.git` form,
        // which refusing redirects would otherwise make unreachable. The retry must
        // extend the path only — never leave the host `validate_git_url` cleared.
        let (target_port, target_requests) = spawn_http_stub(
            "HTTP/1.1 500 Internal Server Error\r\nContent-Length: 0\r\n\r\n".to_string(),
        )
        .await;
        let (_, redirector_requests) = probe_redirecting_stub("/group/project", target_port).await;

        let requests = redirector_requests.lock().unwrap().clone();
        assert!(
            requests
                .iter()
                .any(|r| r.contains("/group/project.git/info/refs")),
            "the redirect should have been retried against the .git path, saw: {requests:?}"
        );
        assert!(
            target_requests.lock().unwrap().is_empty(),
            "the retry left the validated host"
        );
    }

    #[test]
    fn test_dot_git_url_only_extends_the_path() {
        assert_eq!(
            dot_git_url("https://gitlab.com/group/project").as_deref(),
            Some("https://gitlab.com/group/project.git")
        );
        assert_eq!(
            dot_git_url("https://gitlab.com/group/project/").as_deref(),
            Some("https://gitlab.com/group/project.git")
        );
        assert_eq!(
            dot_git_url("https://user:tok@gitlab.com:8443/group/project").as_deref(),
            Some("https://user:tok@gitlab.com:8443/group/project.git")
        );
        // A pathless URL has only its authority to extend, so `example.com` would
        // become the unvalidated host `example.com.git`. Never retry those.
        assert_eq!(dot_git_url("https://example.com"), None);
        assert_eq!(dot_git_url("https://example.com/"), None);
        assert_eq!(dot_git_url("http://example.com:8080/"), None);
        // Nothing to retry: already the `.git` form, or no HTTP redirect surface.
        assert_eq!(dot_git_url("https://gitlab.com/group/project.git"), None);
        assert_eq!(dot_git_url("git@github.com:user/repo"), None);
        assert_eq!(dot_git_url("ssh://git@github.com/user/repo"), None);
    }

    #[tokio::test]
    async fn test_validate_git_url_fails_closed_on_unresolvable_host() {
        // `.invalid` never resolves (RFC 6761). The private-IP check is only
        // meaningful if a failed lookup rejects instead of falling through.
        let result = validate_git_url(
            "https://this-host-does-not-exist.invalid/repo.git",
            GitRemoteCaller::NonAdmin,
        )
        .await;
        assert!(
            result.is_err(),
            "an unresolvable host was allowed — does this resolver synthesize records for NXDOMAIN?"
        );
        assert!(result.unwrap_err().to_string().contains("resolve"));
    }

    #[tokio::test]
    async fn test_validate_git_url_allows_valid_urls() {
        // Needs DNS: validation fails closed on a host it cannot resolve.
        let v = |url: &'static str| validate_git_url(url, GitRemoteCaller::NonAdmin);
        assert!(v("https://github.com/user/repo.git").await.is_ok());
        assert!(v("git@github.com:user/repo.git").await.is_ok());
        assert!(v("ssh://git@github.com/user/repo.git").await.is_ok());
    }

    #[tokio::test]
    async fn test_git_probe_refuses_remote_helpers() {
        // A caller allowed private hosts skips the DNS step that would reject this
        // SCP-shaped string, so the transport pin is what keeps git from running it.
        let output = git_probe_command()
            .args(["ls-remote", "testhelper::x@127.0.0.1:repo"])
            .output()
            .await
            .unwrap();
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            stderr.contains("transport 'testhelper' not allowed"),
            "{stderr}"
        );
    }

    #[tokio::test]
    async fn test_validate_git_url_blocks_option_injection() {
        let v = |url: &'static str| validate_git_url(url, GitRemoteCaller::AdminOrSystem);
        assert!(v("-evil").await.is_err());
        assert!(v("--upload-pack=evil").await.is_err());
    }

    #[test]
    fn test_parse_azure_devops_placeholder() {
        // The resource path holds '/', so the placeholder must be cut at its own
        // closing ')' rather than at the first path separator.
        let url = "https://AZURE_DEVOPS_TOKEN(f/azure/devops)@dev.azure.com/org/proj/_git/repo";
        assert_eq!(
            parse_azure_devops_placeholder(url).unwrap(),
            Some(("AZURE_DEVOPS_TOKEN(f/azure/devops)", "f/azure/devops"))
        );
        assert_eq!(
            parse_azure_devops_placeholder("https://token@github.com/user/repo.git").unwrap(),
            None
        );
        assert!(parse_azure_devops_placeholder(
            "https://AZURE_DEVOPS_TOKEN(f/azure@dev.azure.com/o"
        )
        .is_err());
        // Outside the userinfo the minted token would land in a URL component that git
        // echoes back in its errors and redaction does not cover.
        assert!(parse_azure_devops_placeholder(
            "https://dev.azure.com/org/AZURE_DEVOPS_TOKEN(f/azure)/repo"
        )
        .is_err());
        assert!(parse_azure_devops_placeholder(
            "ssh://AZURE_DEVOPS_TOKEN(f/azure)@dev.azure.com/o"
        )
        .is_err());
        // Plaintext would let an on-path Basic challenge harvest the minted token.
        assert!(parse_azure_devops_placeholder(
            "http://AZURE_DEVOPS_TOKEN(f/azure)@dev.azure.com/o"
        )
        .is_err());
        // A `user:token` userinfo is still the credentials position.
        assert_eq!(
            parse_azure_devops_placeholder("https://u:AZURE_DEVOPS_TOKEN(f/azure)@dev.azure.com/o")
                .unwrap(),
            Some(("AZURE_DEVOPS_TOKEN(f/azure)", "f/azure"))
        );
    }

    #[test]
    fn test_is_azure_devops_host() {
        assert!(is_azure_devops_host("dev.azure.com"));
        assert!(is_azure_devops_host("vssps.dev.azure.com"));
        assert!(is_azure_devops_host("myorg.visualstudio.com"));
        // The whole point: a token must never be splice-able onto a chosen host.
        assert!(!is_azure_devops_host("attacker.example"));
        assert!(!is_azure_devops_host("dev.azure.com.attacker.example"));
        assert!(!is_azure_devops_host("notvisualstudio.com"));
        assert!(!is_azure_devops_host("github.com"));
    }

    #[test]
    fn test_redact_git_url_credentials() {
        assert_eq!(
            redact_git_url_credentials("https://tok@dev.azure.com/o/p"),
            "https://***@dev.azure.com/o/p"
        );
        assert_eq!(
            redact_git_url_credentials("https://user:tok@github.com/u/r.git"),
            "https://***@github.com/u/r.git"
        );
        // SCP-style `[user@]host:path` carries its credential in the user position.
        assert_eq!(
            redact_git_url_credentials("tok@github.com:u/r.git"),
            "***@github.com:u/r.git"
        );
        // A '@' in the path must not be mistaken for the credentials separator.
        assert_eq!(
            redact_git_url_credentials("https://github.com/u/r@v1.git"),
            "https://github.com/u/r@v1.git"
        );
        // A userinfo that also occurs in the scheme must not be redacted there.
        assert_eq!(
            redact_git_url_credentials("https://s@https.com/r"),
            "https://***@https.com/r"
        );
    }

    #[test]
    fn test_git_probe_stderr_scrubs_the_probe_url_credentials() {
        // git echoes a username-position token verbatim in this message, and the result
        // is persisted as the repository's sync status.
        let stderr = b"fatal: could not read Password for 'https://SECRET@dev.azure.com'".to_vec();
        let out = git_probe_stderr(stderr, "https://SECRET@dev.azure.com/o/p");
        assert!(!out.contains("SECRET"), "token survived redaction: {out}");
    }

    #[tokio::test]
    async fn test_validate_git_url_blocks_fragment_query_ssrf() {
        // GHSA-p5cj-8cfh-mjv6: a loopback authority must stay blocked, and the
        // fragment/query `@public-host` bypasses of #8600 must be rejected so the
        // host git dials can never diverge from the validated host.
        let v = |url: &'static str| validate_git_url(url, GitRemoteCaller::NonAdmin);
        assert!(v("http://127.0.0.1:40173/repo.git").await.is_err());
        assert!(
            v("http://127.0.0.1:40173/repo.git#@github.com/windmill-labs/windmill.git")
                .await
                .is_err()
        );
        assert!(
            v("http://127.0.0.1:40173/repo.git?@github.com/windmill-labs/windmill.git")
                .await
                .is_err()
        );
        // A legitimate public repo URL still validates.
        assert!(v("https://github.com/windmill-labs/windmill.git")
            .await
            .is_ok());
    }
}
