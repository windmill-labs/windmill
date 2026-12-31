/*
 * Author: Ruben Fiszel
 * Copyright: Windmill Labs, Inc 2022
 * This file and its contents are licensed under the AGPLv3 License.
 * Please see the included NOTICE for copyright information and
 * LICENSE-AGPL for a copy of the license.
 */

use axum::extract::Multipart;
use windmill_api_auth::{
    auth::{list_tokens_internal, AuthCache, TruncatedTokenWithEmail},
    build_scope_path_predicate, check_scopes, maybe_refresh_folders, require_is_writer,
    require_owner_of_path, ApiAuthed,
};
use windmill_common::{
    user_drafts::{overlay_or_draft_only, DraftUserRef, UserDraftItemKind, WithDraftOverlay},
    utils::{BulkDeleteRequest, WithStarredInfoQuery, HTTP_CLIENT},
    webhook::{WebhookMessage, WebhookShared},
    workspaces::{check_deploy_rules, RuleCheckResult},
    DeletedScriptVersions, DB,
};
use windmill_queue::schedule::clear_schedule;

use axum::{
    extract::{Extension, Path, Query},
    response::IntoResponse,
    routing::{delete, get, post},
    Json, Router,
};
use futures::future::try_join_all;
use http::header;
use hyper::StatusCode;
use itertools::Itertools;
use quick_cache::sync::Cache;
use serde::{Deserialize, Serialize};
use serde_json::json;
use sql_builder::prelude::*;
use sqlx::{FromRow, Postgres, Transaction};
use std::{collections::HashMap, sync::Arc};
use windmill_audit::audit_oss::{audit_log, AuditAuthorable};
use windmill_audit::ActionKind;
use windmill_dep_map::scoped_dependency_map::ScopedDependencyMap;
use windmill_dep_map::{
    ci_tests::{CiTestBatchItem, CiTestBatchOutcome},
    lock_hash::record_lock_hashes,
    process_relative_imports,
};

use windmill_common::{
    assets::{
        clear_script_triggers, clear_static_asset_usage, clear_static_asset_usage_by_script_hash,
        derive_pipeline_asset_trigger_refs, insert_script_trigger, parse_duration_secs,
        parse_pipeline_annotations, replace_static_asset_usage, trigger_spec_to_row,
        AssetUsageKind, ScriptTriggerKind, TriggerSpec,
    },
    error::{self, to_anyhow},
    min_version::{MIN_VERSION_SUPPORTS_DEBOUNCING, MIN_VERSION_SUPPORTS_DEBOUNCING_V2},
    runnable_settings::{
        min_version_supports_runnable_settings_v0, RunnableSettings, RunnableSettingsTrait,
    },
    scripts::{hash_script, ScriptRunnableSettingsHandle, ScriptRunnableSettingsInline},
    utils::{paginate_optional, paginate_without_limits, WarnAfterExt},
    worker::CLOUD_HOSTED,
};
use windmill_object_store::upload_artifact_to_store;

use windmill_common::{
    db::UserDB,
    error::{Error, JsonResult, Result},
    jobs::JobPayload,
    schedule::Schedule,
    schema::should_validate_schema,
    scripts::{
        to_i64, HubScript, ListScriptQuery, ListableScript, NewScript, Schema, Script, ScriptHash,
        ScriptHistory, ScriptHistoryUpdate, ScriptKind, ScriptLang, ScriptModule,
        ScriptWithStarred,
    },
    triggers::MovedNativeTrigger,
    users::username_to_permissioned_as,
    utils::{not_found_if_none, query_elems_from_hub, require_admin, Pagination, StripPath},
    worker::to_raw_value,
    HUB_BASE_URL,
};
use windmill_git_sync::{handle_deployment_metadata, DeployedObject};
use windmill_queue::{
    schedule::push_scheduled_job, PushIsolationLevel, WMDEBUG_FORCE_NO_LEGACY_DEBOUNCING_COMPAT,
};

const MAX_HASH_HISTORY_LENGTH_STORED: usize = 20;

pub fn global_service() -> Router {
    Router::new()
        .route("/hub/top", get(get_top_hub_scripts))
        .route("/hub/get/{*path}", get(get_hub_script_by_path))
        .route("/hub/get_full/{*path}", get(get_full_hub_script_by_path))
        .route("/hub/pick/{*path}", get(pick_hub_script_by_path))
}

pub fn global_unauthed_service() -> Router {
    Router::new()
        .route(
            "/tokened_raw/{workspace}/{token}/{*path}",
            get(get_tokened_raw_script_by_path),
        )
        .route("/empty_ts/{*path}", get(get_empty_ts_script_by_path))
}

pub fn workspaced_service() -> Router {
    Router::new()
        .route("/list", get(list_scripts))
        .route("/list_search", get(list_search_scripts))
        .route("/create", post(create_script))
        .route("/update/{*path}", post(update_script))
        .route("/create_snapshot", post(create_snapshot_script))
        .route("/archive/p/{*path}", post(archive_script_by_path))
        .route("/get/p/{*path}", get(get_script_by_path))
        .route("/list_tokens/{*path}", get(list_tokens))
        .route("/raw/p/{*path}", get(raw_script_by_path))
        .route("/raw_unpinned/p/{*path}", get(raw_script_by_path_unpinned))
        .route("/exists/p/{*path}", get(exists_script_by_path))
        .route("/archive/h/{hash}", post(archive_script_by_hash))
        .route("/delete/h/{hash}", post(delete_script_by_hash))
        .route("/delete/p/{*path}", post(delete_script_by_path))
        .route("/delete_bulk", delete(delete_scripts_bulk))
        // By hash, a script is read without the folder/path ACL that `/get/p` and `/raw/p`
        // apply (`get/h` only does with `?authed=true`); both still enforce the token's
        // `scripts:read:<path>` scope. Ideally the ACL would apply too, but the hash acts as the
        // secret: a member reaching one (e.g. via a flow they can read) is by design.
        .route("/get/h/{hash}", get(get_script_by_hash))
        .route("/raw/h/{hash}", get(raw_script_by_hash))
        .route("/deployment_status/h/{hash}", get(get_deployment_status))
        .route("/list_paths", get(list_paths))
        .route(
            "/toggle_workspace_error_handler/p/{*path}",
            post(toggle_workspace_error_handler),
        )
        .route("/history/p/{*path}", get(get_script_history))
        .route("/get_latest_version/{*path}", get(get_latest_version))
        .route(
            "/list_paths_from_workspace_runnable/{*path}",
            get(list_paths_from_workspace_runnable),
        )
        .route(
            "/history_update/h/{hash}/p/{*path}",
            post(update_script_history),
        )
        .route("/list_dedicated_with_deps", get(list_dedicated_with_deps))
        // Temporary raw script storage for CLI lock generation
        .route("/raw_temp/store", post(store_raw_script_temp))
        .route("/raw_temp/diff", post(diff_raw_scripts_with_deployed))
        // CI test results
        .route("/ci_test_results/{kind}/{*path}", get(get_ci_test_results))
        .route("/ci_test_results_batch", post(get_ci_test_results_batch))
        .route("/trigger_ci_tests_batch", post(trigger_ci_tests_batch))
        // Save-time schema-contract check (pipelines gap #2b)
        .route(
            "/check_schema_contracts",
            post(check_schema_contracts).layer(axum::extract::DefaultBodyLimit::max(
                // The code, JSON-escaped, next to a path and a language.
                windmill_parser::max_parsed_source_bytes().saturating_mul(2) + 64 * 1024,
            )),
        )
}

#[derive(Serialize, FromRow)]
pub struct SearchScript {
    path: String,
    content: String,
}
async fn list_search_scripts(
    authed: ApiAuthed,
    Path(w_id): Path<String>,
    Extension(user_db): Extension<UserDB>,
) -> JsonResult<Vec<SearchScript>> {
    let mut tx = user_db.begin(&authed).await?;
    let n = 10000;

    let allowed = build_scope_path_predicate(&authed, "scripts", "read");
    let rows = sqlx::query_as!(
        SearchScript,
        "SELECT path, content from script WHERE workspace_id = $1 AND archived = false LIMIT $2",
        &w_id,
        n
    )
    .fetch_all(&mut *tx)
    .await?
    .into_iter()
    .filter(|r| allowed(&r.path))
    .collect::<Vec<_>>();
    tx.commit().await?;
    Ok(Json(rows))
}

async fn list_scripts(
    authed: ApiAuthed,
    Extension(user_db): Extension<UserDB>,
    Extension(db): Extension<DB>,
    Path(w_id): Path<String>,
    Query(pagination): Query<Pagination>,
    Query(lq): Query<ListScriptQuery>,
) -> JsonResult<Vec<ListableScript>> {
    // A role that cannot write code lists only what it can run or compose: no libraries, no drafts.
    let cannot_code = !windmill_common::roles::caller_capabilities(&db, &w_id, &authed)
        .await?
        .code;
    let (per_page, offset) = paginate_without_limits(pagination);
    let mut sqlb = SqlBuilder::select_from("script as o")
        .fields(&[
            "hash",
            "o.path",
            "summary",
            "o.created_at as created_at",
            "archived",
            "extra_perms",
            if !lq.without_description.unwrap_or(false) {
                "description"
            } else {
                "NULL as description"
            },
            "CASE WHEN lock_error_logs IS NOT NULL THEN true ELSE false END as has_deploy_errors",
            "language",
            "favorite.path IS NOT NULL as starred",
            "tag",
            "ws_error_handler_muted",
            "auto_kind",
            "codebase IS NOT NULL as use_codebase",
            "kind",
            "o.labels",
            "draft.email IS NOT NULL as is_draft",
            // Canonical reference for the draft-feature comments; flows/apps point here.
            // Per-path draft owners as a JSON array (`Json<Vec<DraftUserRef>>`); NULL -> None,
            // never an empty array. LEFT JOIN `usr` keeps orphaned drafts (user left workspace)
            // visible with `username = None`. A superadmin authoring in a workspace they are not
            // a member of has no `usr` row, so fall back to their instance-derived username
            // (`password.username`), or their email when derivation is disabled — this keeps the
            // raw email out of the payload whenever a derived username exists. The genuine
            // NULL-email legacy row stays None (no `usr`/`password` match, `d.email` is NULL),
            // which is why an owner that resolves to no name at all — an external JWT's subject
            // has neither row — is dropped: None is read as "legacy" downstream.
            "(SELECT json_agg(json_build_object('username', COALESCE(u.username, p.username, CASE WHEN p.email IS NOT NULL THEN d.email END)) ORDER BY COALESCE(u.username, p.username, CASE WHEN p.email IS NOT NULL THEN d.email END) NULLS LAST) \
              FROM draft d \
              LEFT JOIN usr u ON u.workspace_id = d.workspace_id AND u.email = d.email \
              LEFT JOIN password p ON p.email = d.email AND p.super_admin = true \
              WHERE d.workspace_id = o.workspace_id AND d.path = o.path AND d.typ = 'script' \
                AND (d.email IS NULL OR u.username IS NOT NULL OR p.email IS NOT NULL)) as draft_users",
            "folder_labels(o.workspace_id, o.path) as inherited_labels"
        ])
        .left()
        .join("favorite")
        .on(
            "favorite.favorite_kind = 'script' AND favorite.workspace_id = o.workspace_id AND favorite.path = o.path AND favorite.usr = ?"
                .bind(&authed.username),
        )
        .left()
        .join("draft")
        .on(
            "draft.path = o.path AND draft.workspace_id = o.workspace_id AND draft.typ = 'script' AND draft.email = ?"
                .bind(&authed.email),
        )
        .order_desc("favorite.path IS NOT NULL")
        .order_by("created_at", lq.order_desc.unwrap_or(true))
        .and_where("o.workspace_id = ?".bind(&w_id))
        .offset(offset)
        .limit(per_page)
        .clone();

    let mut lowercased_kinds: Option<Vec<String>> = lq
        .kinds
        .map(|x| x.split(",").map(&str::to_lowercase).collect());

    if cannot_code {
        lowercased_kinds.get_or_insert_with(|| vec!["script".to_string()]);
        // A preprocessor has no main, so it is a 'lib' that a composed flow can still use.
        sqlb.and_where("(o.auto_kind IS NULL OR o.auto_kind <> 'lib' OR o.kind = 'preprocessor')");
    } else if !lq.include_without_main.unwrap_or(false)
        && lowercased_kinds
            .as_ref()
            .map(|x| !x.contains(&"preprocessor".to_string()))
            .unwrap_or(true)
    {
        // only include scripts that have a runnable entrypoint. Use a
        // deny-list: anything that isn't a 'lib' (library script without
        // main) is callable, including future `auto_kind` values.
        sqlb.and_where("(o.auto_kind IS NULL OR o.auto_kind <> 'lib')");
    }

    if lq.show_archived.unwrap_or(false) {
        sqlb.and_where_eq(
            "o.ctid",
            "(SELECT ctid FROM script 
              WHERE path = o.path 
                AND workspace_id = ? 
              ORDER BY created_at DESC 
              LIMIT 1)"
                .bind(&w_id),
        );
        sqlb.and_where_eq("archived", true);
    } else {
        sqlb.and_where_eq("archived", false);
    }
    if let Some(ps) = &lq.path_start {
        sqlb.and_where_like_left("o.path", ps);
    }
    if let Some(p) = &lq.path_exact {
        sqlb.and_where_eq("o.path", "?".bind(p));
    }
    if let Some(cb) = &lq.created_by {
        sqlb.and_where_eq("created_by", "?".bind(cb));
    }
    if let Some(ph) = &lq.first_parent_hash {
        sqlb.and_where_eq("parent_hashes[1]", &ph.0);
    }
    if let Some(ph) = &lq.last_parent_hash {
        sqlb.and_where_eq("parent_hashes[array_upper(parent_hashes, 1)]", &ph.0);
    }
    if let Some(ph) = &lq.parent_hash {
        // ANY() only ever sits on the right of the comparison; `and_where_eq` would
        // emit it on the left and Postgres rejects that as a syntax error.
        sqlb.and_where("? = ANY(parent_hashes)".bind(&ph.0));
    }
    if let Some(it) = &lq.is_template {
        sqlb.and_where_eq("is_template", it);
    }
    if let Some(dw) = &lq.dedicated_worker {
        sqlb.and_where_eq("dedicated_worker", dw);
    }
    if let Some(label) = &lq.label {
        for l in label.split(',') {
            // `binds` fills every `?` in one pass; chained `bind`s would re-scan a `?` in the bound value
            sqlb.and_where(
                "(o.labels @> ARRAY[?] OR folder_labels(o.workspace_id, o.path) @> ARRAY[?])"
                    .binds(&[&l.trim()]),
            );
        }
    }
    if let Some(lowercased_kinds) = lowercased_kinds {
        let safe_kinds = lowercased_kinds
            .into_iter()
            .map(sql_builder::quote)
            .collect_vec();
        if safe_kinds.len() > 0 {
            sqlb.and_where_in("kind", safe_kinds.as_slice());
        }
    }
    if lq.starred_only.unwrap_or(false) {
        sqlb.and_where_is_not_null("favorite.path");
    }

    if lq.with_deployment_msg.unwrap_or(false) {
        sqlb.join("deployment_metadata dm")
            .left()
            .on("dm.script_hash = o.hash AND dm.workspace_id = o.workspace_id")
            .fields(&["dm.deployment_msg"]);
    }

    if let Some(languages) = &lq.languages {
        sqlb.and_where_in(
            "language",
            &languages
                .iter()
                .map(|language| quote(language.as_str()))
                .collect_vec(),
        );
    }

    let sql = sqlb.sql().map_err(|e| Error::internal_err(e.to_string()))?;
    let mut tx = user_db.begin(&authed).await?;
    let allowed = build_scope_path_predicate(&authed, "scripts", "read");
    let mut rows = sqlx::query_as::<_, ListableScript>(&sql)
        .fetch_all(&mut *tx)
        .await?
        .into_iter()
        .filter(|r| allowed(&r.path))
        .collect::<Vec<_>>();
    tx.commit().await?;

    // Canonical reference for draft-only synthesis; the other kinds point here.
    // Append the authed user's drafts at paths with no deployed script. Gated on
    // `include_draft_only` so picker callers stay deployed-only (home page opts in);
    // skipped past page 0 or under any narrowing filter to keep pagination clean.
    if lq.include_draft_only.unwrap_or(false)
        && !cannot_code
        && offset == 0
        && lq.path_start.is_none()
        && lq.path_exact.is_none()
        && lq.created_by.is_none()
        && lq.first_parent_hash.is_none()
        && lq.last_parent_hash.is_none()
        && lq.parent_hash.is_none()
        && lq.is_template.is_none()
        && lq.dedicated_worker.is_none()
        && lq.label.is_none()
        && lq.languages.is_none()
        && !lq.starred_only.unwrap_or(false)
        && !lq.show_archived.unwrap_or(false)
    {
        // `(email = $2 OR email IS NULL)` surfaces the user's own draft-only rows plus
        // legacy NULL-email workspace rows; `DISTINCT ON (path)` ordered `email IS NULL`
        // last collapses a path holding both to the owned row.
        let draft_only_rows = sqlx::query!(
            r#"SELECT DISTINCT ON (path)
                      path,
                      value as "value!: sqlx::types::Json<Box<serde_json::value::RawValue>>",
                      created_at,
                      email IS NULL as "legacy!"
               FROM draft
               WHERE workspace_id = $1
                 AND typ = 'script'
                 AND (email = $2 OR email IS NULL)
                 AND NOT EXISTS (
                     SELECT 1 FROM script s
                     WHERE s.workspace_id = draft.workspace_id
                       AND s.path = draft.path
                 )
               ORDER BY path, (email IS NULL)"#,
            &w_id,
            &authed.email,
        )
        .fetch_all(&db)
        .await?;

        for row in draft_only_rows {
            let v: serde_json::Value =
                serde_json::from_str(row.value.0.get()).unwrap_or(serde_json::Value::Null);
            let language: ScriptLang = v
                .get("language")
                .and_then(|x| serde_json::from_value(x.clone()).ok())
                .unwrap_or_default();
            let kind: ScriptKind = v
                .get("kind")
                .and_then(|x| serde_json::from_value(x.clone()).ok())
                .unwrap_or(ScriptKind::Script);
            // Scripts bind the Path widget to `script.path`, so the typed path
            // round-trips through the draft JSON's own `path` (no `draft_path` field).
            let draft_path = v
                .get("path")
                .and_then(|s| s.as_str())
                .filter(|s| !s.is_empty() && *s != row.path.as_str())
                .map(|s| s.to_string());
            // A draft-only pipeline node (`// pipeline`) has no deployed row to carry
            // auto_kind, so compute it from the draft content — mirroring the create
            // path — so the home page folds it into its pipeline like a deployed member.
            // Otherwise fall back to the `auto_kind` the frontend saved into the draft
            // (e.g. `lib` for scripts without a `main`); the content-derived pipeline
            // annotation keeps priority since it mirrors the deploy-time computation.
            let auto_kind = v
                .get("content")
                .and_then(|s| s.as_str())
                .filter(|c| parse_pipeline_annotations(c).in_pipeline)
                .map(|_| "pipeline".to_string())
                .or_else(|| {
                    v.get("auto_kind")
                        .and_then(|s| s.as_str())
                        .map(|s| s.to_string())
                });
            rows.push(ListableScript {
                hash: ScriptHash(0),
                path: row.path,
                summary: v
                    .get("summary")
                    .and_then(|s| s.as_str())
                    .unwrap_or("")
                    .to_string(),
                created_at: row.created_at,
                archived: false,
                extra_perms: serde_json::Value::Object(serde_json::Map::new()),
                language,
                starred: false,
                tag: v.get("tag").and_then(|s| s.as_str()).map(|s| s.to_string()),
                description: v
                    .get("description")
                    .and_then(|s| s.as_str())
                    .map(|s| s.to_string()),
                draft_only: Some(true),
                has_deploy_errors: false,
                ws_error_handler_muted: None,
                auto_kind,
                use_codebase: false,
                deployment_msg: None,
                kind,
                labels: None,
                // Synthesized rows have no deployed row to inherit folder labels from.
                inherited_labels: None,
                is_draft: true,
                draft_path,
                // A legacy (`email IS NULL`) row belongs to nobody: naming the caller would
                // route every discard to their own (absent) row and leave it undeletable.
                draft_users: Some(sqlx::types::Json(vec![DraftUserRef {
                    username: (!row.legacy).then(|| authed.username.clone()),
                }])),
            });
        }
    }

    Ok(Json(rows))
}

#[derive(Deserialize)]
struct TopHubScriptsQuery {
    limit: Option<i64>,
    app: Option<String>,
    kind: Option<String>,
    allowed: Option<String>,
}

async fn get_top_hub_scripts(
    Query(query): Query<TopHubScriptsQuery>,
    Extension(db): Extension<DB>,
) -> impl IntoResponse {
    let mut query_params = vec![];
    if let Some(query_limit) = query.limit {
        query_params.push(("limit", query_limit.to_string().clone()));
    }
    if let Some(query_app) = query.app {
        query_params.push(("app", query_app.to_string().clone()));
    }
    if let Some(query_kind) = query.kind {
        query_params.push(("kind", query_kind.to_string().clone()));
    }
    if let Some(allowed) = query.allowed {
        query_params.push(("allowed", allowed));
    }

    let (status_code, headers, response) = query_elems_from_hub(
        &HTTP_CLIENT,
        &format!("{}/scripts/top", **HUB_BASE_URL.load()),
        Some(query_params),
        &db,
    )
    .await?;
    Ok::<_, Error>((status_code, headers, response))
}

/// Re-point the webhooks of the native triggers a rename carried onto the new path.
///
/// Runs after the deploy transaction commits — repointing a webhook is not undoable — and off the
/// request, because it waits on a third-party service that may be slow or gone, and a deploy that
/// already committed must not look like it failed. The rename itself marked these rows
/// `REREGISTRATION_PENDING`, so nothing is lost silently if this never finishes.
fn reregister_moved_native_triggers(
    db: &DB,
    authed: &ApiAuthed,
    w_id: &str,
    moved: Vec<MovedNativeTrigger>,
) {
    if moved.is_empty() {
        return;
    }
    #[cfg(feature = "native_trigger")]
    {
        let (db, authed, w_id) = (db.clone(), authed.clone(), w_id.to_string());
        tokio::spawn(async move {
            windmill_native_triggers::rename::reregister_triggers_after_rename(
                &db, &authed, &w_id, &moved,
            )
            .await;
        });
    }
    #[cfg(not(feature = "native_trigger"))]
    let _ = (db, authed, w_id, moved);
}

/// Carries what a deploy saved without, one header per warning, so the body stays the bare
/// hash every client already parses. Percent-encoded (as `decodeURIComponent` reads it)
/// because a path may hold non-ASCII letters, which a header value cannot; `,` is encoded too
/// so a client reading the joined header can split it on ", ".
const DEPLOY_WARNING_HEADER: &str = "x-windmill-warning";

fn deploy_response(hash: String, warnings: &[String]) -> (StatusCode, http::HeaderMap, String) {
    let mut headers = http::HeaderMap::new();
    for w in warnings {
        let mut enc = String::with_capacity(w.len());
        for b in w.bytes() {
            if (0x20..0x7f).contains(&b) && b != b'%' && b != b',' {
                enc.push(b as char);
            } else {
                enc.push_str(&format!("%{b:02X}"));
            }
        }
        if let Ok(v) = http::HeaderValue::from_str(&enc) {
            headers.append(DEPLOY_WARNING_HEADER, v);
        }
    }
    (StatusCode::CREATED, headers, hash)
}

async fn create_snapshot_script(
    authed: ApiAuthed,
    Extension(user_db): Extension<UserDB>,
    Extension(webhook): Extension<WebhookShared>,
    Extension(db): Extension<DB>,
    Path(w_id): Path<String>,
    Query(query): Query<CreateScriptQuery>,
    mut multipart: Multipart,
) -> Result<(StatusCode, http::HeaderMap, String)> {
    // TODO: Check for debouncing here as well.
    let mut script_hash = None;
    let mut tx = None;
    let mut uploaded = false;
    let mut handle_deployment_metadata = None;
    let mut moved_native_triggers = Vec::new();
    let mut ci_test_warnings = Vec::new();
    let mut deployed_path = None;
    let mut deployed_perpetual = false;
    while let Some(field) = multipart.next_field().await.unwrap() {
        let name = field.name().unwrap().to_string();
        let data = field.bytes().await.unwrap();
        if name == "script" {
            let ns: NewScript = Some(serde_json::from_slice(&data).map_err(to_anyhow)?).unwrap();
            let is_tar = ns.codebase.as_ref().is_some_and(|x| x.ends_with(".tar"));
            let use_esm = ns.codebase.as_ref().is_some_and(|x| x.contains(".esm"));
            deployed_path = Some(ns.path.clone());
            deployed_perpetual = ns.restart_unless_cancelled == Some(true);
            let (new_hash, ntx, hdm, moved, warnings) = create_script_internal(
                ns,
                w_id.clone(),
                authed.clone(),
                db.clone(),
                user_db.clone(),
                webhook.clone(),
                query.skip_if_noop,
                query.skip_ci_tests,
                None,
            )
            .await?;
            let mut nh = new_hash.to_string();
            if use_esm {
                nh = format!("{nh}.esm");
            }
            if is_tar {
                nh = format!("{nh}.tar");
            }
            script_hash = Some(nh);
            tx = Some(ntx);
            handle_deployment_metadata = hdm;
            moved_native_triggers = moved;
            ci_test_warnings = warnings;
        }
        if name == "file" {
            let hash = script_hash.as_ref().ok_or_else(|| {
                Error::BadRequest(
                    "script need to be passed first in the multipart upload".to_string(),
                )
            })?;

            uploaded = true;

            let path = windmill_object_store::bundle(&w_id, &hash);
            upload_artifact_to_store(
                &path,
                data,
                &windmill_common::worker::ROOT_STANDALONE_BUNDLE_DIR,
            )
            .await?;
        }
        // println!("Length of `{}` is {} bytes", name, data.len());
    }
    if !uploaded {
        return Err(Error::BadRequest("No file uploaded".to_string()));
    }
    if script_hash.is_none() {
        return Err(Error::BadRequest(
            "No script found in the uploaded file".to_string(),
        ));
    }

    tx.unwrap().commit().await?;
    if let Some(script_path) = deployed_path.as_deref() {
        invalidate_script_path_caches(&w_id, script_path);
    }
    reregister_moved_native_triggers(&db, &authed, &w_id, moved_native_triggers);
    if let Some(hdm) = handle_deployment_metadata {
        let runnable_now = matches!(hdm, PostCommitDeploy::Full { .. });
        if let Some(script_path) = deployed_path
            .as_deref()
            .filter(|_| runnable_now && deployed_perpetual)
        {
            windmill_queue::restart_perpetual_runs_on_new_version(
                &db,
                &w_id,
                script_path,
                &authed.username,
            )
            .await;
        }
        hdm.handle(&db).await?;
    }
    return Ok(deploy_response(script_hash.unwrap(), &ci_test_warnings));
}

async fn list_paths_from_workspace_runnable(
    authed: ApiAuthed,
    Extension(user_db): Extension<UserDB>,
    Path((w_id, path)): Path<(String, StripPath)>,
) -> JsonResult<Vec<String>> {
    let mut tx = user_db.begin(&authed).await?;
    let script_allowed = build_scope_path_predicate(&authed, "scripts", "read");
    let flow_allowed = build_scope_path_predicate(&authed, "flows", "read");
    let app_allowed = build_scope_path_predicate(&authed, "apps", "read");
    let runnables = sqlx::query_as::<_, (String, String)>(
        "SELECT importer_path, importer_kind::text FROM dependency_map
            WHERE workspace_id = $1 AND imported_path = $2",
    )
    .bind(&w_id)
    .bind(path.to_path())
    .fetch_all(&mut *tx)
    .await?
    .into_iter()
    .filter(|(p, kind)| match kind.as_str() {
        "script" => script_allowed(p),
        "flow" => flow_allowed(p),
        "app" => app_allowed(p),
        _ => false,
    })
    .map(|(p, _)| p)
    .collect::<Vec<_>>();
    tx.commit().await?;
    Ok(Json(runnables))
}

#[derive(Deserialize, Default, Clone, Copy)]
struct CreateScriptQuery {
    /// When set by the caller (currently only the CLI), the backend
    /// short-circuits deploys whose content, lockfile, and metadata are
    /// identical to the parent: no new version is inserted and the git
    /// sync / promotion callbacks are suppressed.
    #[serde(default)]
    skip_if_noop: bool,
    /// See `windmill_dep_map::ci_tests::SkipCiTestsQuery`; also carried to the dependency job.
    #[serde(default)]
    skip_ci_tests: bool,
}

async fn create_script(
    authed: ApiAuthed,
    Extension(user_db): Extension<UserDB>,
    Extension(webhook): Extension<WebhookShared>,
    Extension(db): Extension<DB>,
    Path(w_id): Path<String>,
    Query(query): Query<CreateScriptQuery>,
    Json(ns): Json<NewScript>,
) -> Result<(StatusCode, http::HeaderMap, String)> {
    deploy_script(
        authed,
        user_db,
        webhook,
        db,
        w_id,
        query.skip_if_noop,
        query.skip_ci_tests,
        ns,
        None,
    )
    .await
}

/// Deploy a new version of the script at `path`, which must already hold one.
///
/// The URL names the version being superseded, so the body needs no `parent_hash`: a
/// caller that cannot read one (an MCP client, whose tool schema has no hash field)
/// still gets a version chained onto the history rather than a fork of it. The body's
/// own `path` is where the script should end up: the URL's again to leave it there,
/// another to move it.
async fn update_script(
    authed: ApiAuthed,
    Extension(user_db): Extension<UserDB>,
    Extension(webhook): Extension<WebhookShared>,
    Extension(db): Extension<DB>,
    Path((w_id, path)): Path<(String, StripPath)>,
    Query(query): Query<CreateScriptQuery>,
    Json(mut ns): Json<NewScript>,
) -> Result<(StatusCode, http::HeaderMap, String)> {
    let path = path.to_path();
    // Superseding the version at this path is a write to it, checked before anything
    // reads the row so a path outside the token's scope answers the same whether or
    // not a script is there.
    check_scopes(&authed, || format!("scripts:write:{}", path))?;

    // Lineage comes from the URL, resolved in the deploying transaction; letting a body
    // field name a parent, or a body flag re-derive one from the destination, would fork
    // the history or turn a move into a copy.
    ns.parent_hash = None;
    ns.auto_parent = None;

    deploy_script(
        authed,
        user_db,
        webhook,
        db,
        w_id,
        query.skip_if_noop,
        query.skip_ci_tests,
        ns,
        Some(path.to_string()),
    )
    .await
}

async fn deploy_script(
    authed: ApiAuthed,
    user_db: UserDB,
    webhook: WebhookShared,
    db: DB,
    w_id: String,
    skip_if_noop: bool,
    skip_ci_tests: bool,
    ns: NewScript,
    supersede_head_at: Option<String>,
) -> Result<(StatusCode, http::HeaderMap, String)> {
    let script_path = ns.path.clone();
    // Only a perpetual deploy can have runs to move, so every other one skips the lookups that
    // would find that out.
    let perpetual = ns.restart_unless_cancelled == Some(true);
    let username = authed.username.clone();
    let authed_for_triggers = authed.clone();
    let (hash, tx, hdm, moved_native_triggers, ci_test_warnings) = create_script_internal(
        ns,
        w_id.clone(),
        authed,
        db.clone(),
        user_db,
        webhook,
        skip_if_noop,
        skip_ci_tests,
        supersede_head_at,
    )
    .await?;
    tx.commit().await?;
    invalidate_script_path_caches(&w_id, &script_path);
    reregister_moved_native_triggers(&db, &authed_for_triggers, &w_id, moved_native_triggers);
    if let Some(hdm) = hdm {
        // Only a script that needed no lock generation is deployed and runnable by
        // now; one that did gets its CI tests from the dependency job instead, so
        // they don't run against a version whose lock does not exist yet — and
        // don't run twice.
        let ready_to_test = matches!(hdm, PostCommitDeploy::Full { .. });
        // The version is runnable, so the perpetual runs of earlier ones move to it here, before
        // anything that can fail this deploy after its commit: a version nothing moved to would
        // leave those runs on the old code with nothing left to notice. A deploy that needed lock
        // generation hands this to its dependency job instead.
        if ready_to_test && perpetual {
            windmill_queue::restart_perpetual_runs_on_new_version(
                &db,
                &w_id,
                &script_path,
                &username,
            )
            .await;
        }
        hdm.handle(&db).await?;
        let db2 = db.clone();
        if ready_to_test && !skip_ci_tests {
            tokio::spawn(async move {
                if let Err(e) = windmill_dep_map::ci_tests::trigger_ci_tests_for_item(
                    &db2,
                    &w_id,
                    &script_path,
                    "script",
                )
                .await
                {
                    tracing::error!(%e, "error triggering CI tests after script deploy");
                }
            });
        }
    }
    Ok(deploy_response(hash.to_string(), &ci_test_warnings))
}

/// Drop the path -> hash entries a just-committed deploy made stale, so this process resolves the
/// path to the new version straight away instead of at the next `notify_event` poll. Must run
/// after the commit, or a concurrent resolution repopulates them from the pre-deploy state.
fn invalidate_script_path_caches(w_id: &str, script_path: &str) {
    windmill_common::invalidate_latest_script_hash_caches(w_id, script_path);
    RAW_SCRIPT_LATEST_HASH_CACHE.remove(&format!("{w_id}:{script_path}"));
}

/// [`DeletedScriptVersions::evict`], plus this crate's own path -> hash cache. Run by the
/// deleting process after its commit and by every process on the deletion event.
pub fn evict_deleted_script_versions(deleted: DeletedScriptVersions) {
    deleted.evict_with(|deleted| {
        for path in &deleted.paths {
            RAW_SCRIPT_LATEST_HASH_CACHE.remove(&format!("{}:{path}", deleted.workspace_id));
        }
    });
}

/// What a script deploy still has to do once its transaction has committed.
enum PostCommitDeploy {
    /// Everything, for a deploy with no dependency job to hand it to.
    Full {
        email: String,
        created_by: String,
        w_id: String,
        obj: DeployedObject,
        deployment_message: Option<String>,
        renamed_from: Option<String>,
    },
    /// Only the path a rename left behind; the dependency job handles the rest.
    /// See `tally_rename_vacated_path`.
    VacatedPath { w_id: String, obj: DeployedObject },
}

impl PostCommitDeploy {
    async fn handle(self, db: &DB) -> Result<()> {
        match self {
            PostCommitDeploy::Full {
                email,
                created_by,
                w_id,
                obj,
                deployment_message,
                renamed_from,
            } => {
                handle_deployment_metadata(
                    &email,
                    &created_by,
                    &db,
                    &w_id,
                    obj,
                    deployment_message,
                    false,
                    renamed_from.as_deref(),
                )
                .await
            }
            PostCommitDeploy::VacatedPath { w_id, obj } => {
                windmill_git_sync::tally_rename_vacated_path(db, &w_id, obj).await
            }
        }
    }
}

/// Returns true when `ns` is effectively identical to its `parent`: same
/// path, content, lockfile, and all persisted metadata. Used by the deploy
/// path to short-circuit no-op re-deploys and suppress the follow-on git
/// sync / promotion callbacks.
///
/// ## How drift is prevented
///
/// `NewScript` grows over time. If a new field is added but not wired in
/// here, a real change would be silently classified as a no-op and
/// dropped. The exhaustive destructure below turns that into a *compile
/// error*: every field of `NewScript` must either feed into a comparison
/// or be explicitly opted out via `field: _` with a one-line rationale.
///
/// When adding a field to `NewScript`:
/// 1. Add it to the destructure here. The compiler will refuse to build
///    until you do.
/// 2. Either add a `!=` comparison against `parent` below, or bind it to
///    `_` and write why it shouldn't affect the no-op decision.
/// 3. Don't forget `impl Hash for NewScript` in windmill-types.
async fn is_noop_deploy_against_parent(
    ns: &NewScript,
    parent: &Script<ScriptRunnableSettingsHandle>,
    resolved_on_behalf_of: Option<&str>,
    resolved_job_token_scopes: Option<&[String]>,
    tx: &mut Transaction<'_, Postgres>,
) -> Result<bool> {
    if parent.archived || parent.deleted {
        return Ok(false);
    }

    // Compile-time drift guard — see the docstring above. The `ns.foo` bindings
    // below shadow each field as `&T`; every binding must be referenced in a
    // comparison (the compiler will warn on any that isn't), and every ignored
    // field (`_`) carries its rationale inline.
    let NewScript {
        path,
        // version-identity field — always differs between child and parent by design
        parent_hash: _,
        summary,
        description,
        content,
        schema,
        is_template,
        lock,
        language,
        kind,
        tag,
        envs,
        concurrency_settings,
        debouncing_settings,
        cache_ttl,
        cache_ignore_s3_path,
        dedicated_worker,
        ws_error_handler_muted,
        priority,
        timeout,
        delete_after_use,
        delete_after_secs,
        restart_unless_cancelled,
        // per-deploy audit field — does not change what the script *is*
        deployment_message: _,
        visible_to_runner_only,
        // derived from `content` at deploy time; content equality implies equality here
        auto_kind: _,
        codebase,
        has_preprocessor,
        // both halves are folded into `resolved_on_behalf_of` before the comparison below,
        // which is the identity that would actually be stored
        on_behalf_of_email: _,
        on_behalf_of: _,
        // caller-intent flag (permission preservation), not script state
        preserve_on_behalf_of: _,
        assets,
        modules,
        // caller-intent flag (auto-resolve parent), not script state
        auto_parent: _,
        labels,
        // resolved against the deployed value into `resolved_job_token_scopes`, compared below
        job_token_scopes: _,
        // caller-intent flag (preserve user drafts on CLI/git-sync deploys);
        // transient, never persisted, does not change what the script *is*
        skip_draft_deletion: _,
    } = ns;

    if path != &parent.path {
        return Ok(false);
    }
    if content != &parent.content {
        return Ok(false);
    }
    // A dbt lock is DERIVED, never supplied: the request carries none — the CLI
    // sends `lock: undefined` and this route discards any anyway — while a
    // deployed parent carries what its dependency job wrote. Comparing them makes
    // every unchanged push a new version, a fresh dependency job and the sync
    // activity `skip_if_noop` exists to prevent. The parent must actually hold
    // one, or a deploy whose dependency job failed could never be retried by
    // pushing the same project again.
    if matches!(language, ScriptLang::Dbt) {
        if normalize_optional_text(parent.lock.as_deref()).is_empty() {
            return Ok(false);
        }
    } else if normalize_optional_text(lock.as_deref())
        != normalize_optional_text(parent.lock.as_deref())
    {
        return Ok(false);
    }
    if summary != &parent.summary {
        return Ok(false);
    }
    if description != &parent.description {
        return Ok(false);
    }
    if language != &parent.language {
        return Ok(false);
    }
    if std::mem::discriminant(kind.as_ref().unwrap_or(&ScriptKind::Script))
        != std::mem::discriminant(&parent.kind)
    {
        return Ok(false);
    }
    if tag != &parent.tag {
        return Ok(false);
    }
    if envs.as_deref().unwrap_or_default() != parent.envs.as_deref().unwrap_or_default() {
        return Ok(false);
    }
    if labels != &parent.labels {
        return Ok(false);
    }
    if cache_ttl != &parent.cache_ttl
        || cache_ignore_s3_path != &parent.cache_ignore_s3_path
        || dedicated_worker != &parent.dedicated_worker
        || ws_error_handler_muted != &parent.ws_error_handler_muted
        || priority != &parent.priority
        || timeout != &parent.timeout
        || delete_after_use != &parent.delete_after_use
        || delete_after_secs != &parent.delete_after_secs
        || restart_unless_cancelled != &parent.restart_unless_cancelled
        || visible_to_runner_only != &parent.visible_to_runner_only
        || has_preprocessor != &parent.has_preprocessor
        || is_template.unwrap_or(false) != parent.is_template.unwrap_or(false)
    {
        return Ok(false);
    }
    if normalize_optional_text(codebase.as_deref())
        != normalize_optional_text(parent.codebase.as_deref())
    {
        return Ok(false);
    }
    if resolved_on_behalf_of != parent.on_behalf_of.as_deref() {
        return Ok(false);
    }
    if resolved_job_token_scopes != parent.job_token_scopes.as_deref() {
        return Ok(false);
    }
    // Both of a dbt script's derived fields are compared as they WOULD BE STORED,
    // not as they arrived: the schema comes from the descriptor and the clients
    // cannot derive it (`windmill-parser-wasm` has no dbt arm), so they send the
    // previous version's or none at all. Comparing what they sent makes every
    // unchanged push differ.
    let dbt_schema = matches!(language, ScriptLang::Dbt)
        .then(|| {
            windmill_parse_helper::dbt_arg_schema_blocking(
                &windmill_parse_helper::ParseCtx::workspace(&parent.workspace_id),
                content,
            )
            .ok()
        })
        .flatten()
        .and_then(|v| serde_json::value::to_raw_value(&v).ok())
        .map(|v| Schema(sqlx::types::Json(v)));
    let effective_schema = if matches!(language, ScriptLang::Dbt) {
        dbt_schema.as_ref()
    } else {
        schema.as_ref()
    };
    if !schema_opt_eq(effective_schema, parent.schema.as_ref()) {
        return Ok(false);
    }
    if !json_serialize_eq(assets, &parent.assets) {
        return Ok(false);
    }
    if !modules_eq(modules.as_ref(), parent.modules.as_ref()) {
        return Ok(false);
    }

    let parent_settings = windmill_common::runnable_settings::from_handle(
        parent.runnable_settings.runnable_settings_handle,
        &mut **tx,
    )
    .await?;
    let (parent_debouncing, parent_concurrency) =
        windmill_common::runnable_settings::prefetch_cached_tx(&parent_settings, tx).await?;
    if concurrency_settings != &parent_concurrency {
        return Ok(false);
    }
    if debouncing_settings != &parent_debouncing {
        return Ok(false);
    }

    Ok(true)
}

/// Treats `None` and `Some("")` as equivalent — matches how the insert path
/// normalizes optional text fields like `lock` and `codebase`.
fn normalize_optional_text(s: Option<&str>) -> &str {
    s.unwrap_or("")
}

fn schema_opt_eq(a: Option<&Schema>, b: Option<&Schema>) -> bool {
    match (a, b) {
        (None, None) => true,
        (Some(x), Some(y)) => {
            match (
                serde_json::from_str::<serde_json::Value>(x.0.get()),
                serde_json::from_str::<serde_json::Value>(y.0.get()),
            ) {
                (Ok(xv), Ok(yv)) => xv == yv,
                _ => false,
            }
        }
        _ => false,
    }
}

fn json_serialize_eq<T: Serialize>(a: &T, b: &T) -> bool {
    match (serde_json::to_value(a), serde_json::to_value(b)) {
        (Ok(av), Ok(bv)) => av == bv,
        _ => false,
    }
}

fn modules_eq(
    a: Option<&HashMap<String, ScriptModule>>,
    b: Option<&HashMap<String, ScriptModule>>,
) -> bool {
    match (a, b) {
        (None, None) => true,
        (Some(x), Some(y)) => {
            if x.len() != y.len() {
                return false;
            }
            x.iter().all(|(k, v)| match y.get(k) {
                Some(ov) => {
                    v.content == ov.content && v.language == ov.language && v.lock == ov.lock
                }
                None => false,
            })
        }
        _ => false,
    }
}

/// Recorded for the empty lock a codebase or a language with no lock generation carries as well as
/// for a real one: the worker writes `hash_script("")` in the same situation, and a path going from
/// a real lock to an empty one has to stop matching what its importers recorded, or they wrongly
/// skip rather than merely relock too often.
fn lock_hash_entry(path: &str, lock: &str) -> [(String, i64); 1] {
    [(path.to_string(), hash_script(lock))]
}

/// The principal a deploy would store, and the address written beside it only while a worker
/// that still reads that address may be live.
async fn resolve_deploy_identity(
    on_behalf_of_email: Option<&str>,
    on_behalf_of: Option<&str>,
    preserve: bool,
    authed: &ApiAuthed,
    w_id: &str,
    db: &DB,
) -> Result<(Option<String>, Option<String>)> {
    let resolved = windmill_common::resolve_on_behalf_of(
        on_behalf_of_email,
        on_behalf_of,
        preserve,
        authed,
        w_id,
        db,
    )
    .await?;
    let legacy_email =
        windmill_common::legacy_on_behalf_of_email(resolved.as_deref(), w_id, db).await?;
    Ok((resolved, legacy_email))
}

/// Lineage reads must see versions the caller cannot, yet run on the deploy's own connection,
/// after the row locks that make them sound: lifting RLS for them is what stands in for asking
/// the pool, which while `tx` is held is a hold-and-wait. Every lift must be undone before `tx`
/// is handed on, or the rest of the deploy writes unscoped.
async fn set_lineage_reads_unscoped(
    tx: &mut Transaction<'_, Postgres>,
    authed: &ApiAuthed,
    unscoped: bool,
) -> Result<()> {
    // An admin's transaction already runs as `windmill_admin`.
    if !authed.is_admin {
        let role = if unscoped {
            "SET LOCAL ROLE windmill_admin"
        } else {
            "SET LOCAL ROLE windmill_user"
        };
        sqlx::query(role).execute(&mut **tx).await?;
    }
    Ok(())
}

/// The folder's default identity for `path` and what deploying under it would store.
async fn resolve_folder_default_identity(
    authed: &ApiAuthed,
    w_id: &str,
    path: &str,
    db: &DB,
) -> Result<Option<(String, String, (Option<String>, Option<String>))>> {
    let Some((email, permissioned_as)) =
        windmill_common::folders::resolve_folder_default_on_behalf_of(db, w_id, path).await?
    else {
        return Ok(None);
    };
    let identity =
        resolve_deploy_identity(Some(&email), Some(&permissioned_as), true, authed, w_id, db)
            .await?;
    Ok(Some((email, permissioned_as, identity)))
}

/// The `dbt://` relation both halves of a deploy have to agree on: a whole
/// `<warehouse>/<schema>/<name>`, under a warehouse this workspace configures.
///
/// Every producer is held to exactly this — a `// materialize` target here, a
/// descriptor's `profile.warehouse` in the worker — so a subscription to anything
/// else names a relation nothing can ever write. No later deploy fixes that and
/// no dormant-edge warning reports it, since the warning fires on a dbt project's
/// ingest and no project can claim a relation under a warehouse that isn't there.
/// Asking here rather than at each site is what keeps the two from drifting into
/// refusing and accepting the same string.
async fn validate_dbt_relation(
    db: &sqlx::Pool<Postgres>,
    w_id: &str,
    relation: &str,
    what: &str,
) -> Result<()> {
    if !windmill_parser::asset_parser::is_full_relation_path(relation) {
        return Err(Error::BadRequest(format!(
            "{what} `dbt://{relation}` is not a whole warehouse relation \
             (`dbt://<warehouse>/<schema>/<name>`)."
        )));
    }
    // `asset.path` is VARCHAR(255) and the manifest ingest drops a relation that
    // outgrows it rather than failing the whole graph, so past the column no
    // producer row can exist on either side — a write would be rejected by
    // Postgres mid-deploy, and `script_trigger.trigger_ref` is unbounded text
    // that would take the subscription and keep it dormant for good.
    let max = windmill_common::dbt_manifest::MAX_ASSET_PATH_LEN;
    if relation.chars().count() > max {
        return Err(Error::BadRequest(format!(
            "{what} `dbt://{relation}` is longer than the {max} characters an asset path \
             holds, so it cannot be recorded."
        )));
    }
    let warehouse = relation.split('/').next().unwrap_or_default();
    // Only the resolver's own "no such warehouse" is the annotation's fault. Its
    // other failures — the query, and a setting entry with no `resource_path` —
    // keep their own error: blaming the warehouse name for those misdescribes
    // them, and flattening the malformed-setting one to a 400 hides a server
    // fault behind a client one.
    windmill_common::workspaces::dbt_warehouse_exists(db, w_id, warehouse)
        .await
        .map_err(|e| match e {
            Error::NotFound(_) => Error::BadRequest(format!(
                "{what} `dbt://{relation}` names a warehouse this workspace does not \
                 configure: {e}"
            )),
            other => other,
        })
}

/// The signature parsers, here and on workers, refuse code over this size.
fn check_source_size(content: &str) -> Result<()> {
    let max_source_bytes = windmill_parser::max_parsed_source_bytes();
    if content.len() > max_source_bytes {
        return Err(Error::BadRequest(format!(
            "the script's code is {} bytes, over the limit of {max_source_bytes} bytes: move \
             large data out of the code, into a resource, a variable or a file (an instance \
             administrator can raise this limit)",
            content.len()
        )));
    }
    Ok(())
}

/// Runs a signature parser over a script's code on a parser thread, refusing code no parser
/// takes and turning a panic in the parser into a 400 for this request alone.
fn guard_parser<T: Send>(content: &str, parse: impl FnOnce() -> T + Send) -> Result<T> {
    windmill_parser::with_parser_stack(content, || {
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(parse)).map_err(|payload| {
            payload
                .downcast_ref::<&str>()
                .map(|s| s.to_string())
                .or_else(|| payload.downcast_ref::<String>().cloned())
                .unwrap_or_default()
        })
    })
    .and_then(|r| r)
    .map_err(|e| Error::BadRequest(format!("cannot parse the script's signature: {e}")))
}

/// Turns a parse that was stopped (over a limit, or its process died) into a 400 for this
/// request, and leaves the parser's own verdict on the source to the caller.
fn refuse_stopped<T>(r: anyhow::Result<T>) -> Result<anyhow::Result<T>> {
    match r {
        Err(e) if windmill_parse_helper::is_stopped(&e) => Err(Error::BadRequest(format!(
            "cannot parse the script's signature: {e}"
        ))),
        r => Ok(r),
    }
}

/// The schema the editor would have derived from `content`, for a deploy that sends
/// none (MCP, a bare API call). `None` for a language whose parser this build lacks,
/// or code that does not parse; an error for code no parser takes or that the parser
/// fails on.
pub fn infer_main_schema(
    w_id: &str,
    language: &ScriptLang,
    kind: Option<&ScriptKind>,
    content: &str,
    previous: Option<&serde_json::Value>,
) -> Result<Option<Schema>> {
    let entrypoint =
        matches!(kind, Some(ScriptKind::Preprocessor)).then(|| "preprocessor".to_string());
    // The database a SQL script runs against is an argument unless the code names
    // it (`-- database f/...`), as in the editor.
    let with_db = |sig: anyhow::Result<windmill_parser::MainArgSignature>, resource: &str| {
        sig.map(|mut sig| {
            if windmill_parser_sql::parse_db_resource(content).is_none() {
                sig.args.insert(
                    0,
                    windmill_parser::Arg {
                        name: "database".to_string(),
                        typ: windmill_parser::Typ::Resource(resource.to_string()),
                        ..Default::default()
                    },
                );
            }
            sig
        })
    };
    let ctx = windmill_parse_helper::ParseCtx::workspace(w_id);
    let isolated = match language {
        ScriptLang::Bun | ScriptLang::Bunnative | ScriptLang::Deno | ScriptLang::Nativets => Some(
            windmill_parse_helper::ts_signature_blocking(&ctx, content, false, false, entrypoint),
        ),
        #[cfg(feature = "python")]
        ScriptLang::Python3 => Some(windmill_parse_helper::py_signature_blocking(
            &ctx, content, entrypoint, false,
        )),
        ScriptLang::Go => Some(windmill_parse_helper::go_signature_blocking(&ctx, content)),
        ScriptLang::Ansible => Some(windmill_parse_helper::ansible_signature_blocking(
            &ctx, content,
        )),
        _ => None,
    };
    let sig = match isolated {
        Some(sig) => Some(refuse_stopped(sig)?),
        None => guard_parser(content, || {
            Some(match language {
                ScriptLang::Bash => windmill_parser_bash::parse_bash_sig(content),
                ScriptLang::Powershell => windmill_parser_bash::parse_powershell_sig(content),
                ScriptLang::Postgresql => {
                    with_db(windmill_parser_sql::parse_pgsql_sig(content), "postgresql")
                }
                ScriptLang::Mysql => {
                    with_db(windmill_parser_sql::parse_mysql_sig(content), "mysql")
                }
                ScriptLang::Bigquery => {
                    with_db(windmill_parser_sql::parse_bigquery_sig(content), "bigquery")
                }
                ScriptLang::Snowflake => with_db(
                    windmill_parser_sql::parse_snowflake_sig(content),
                    "snowflake",
                ),
                ScriptLang::Mssql => with_db(
                    windmill_parser_sql::parse_mssql_sig(content),
                    "ms_sql_server",
                ),
                ScriptLang::OracleDB => {
                    with_db(windmill_parser_sql::parse_oracledb_sig(content), "oracledb")
                }
                ScriptLang::DuckDb => windmill_parser_sql::parse_duckdb_sig(content),
                ScriptLang::Graphql => {
                    windmill_parser_graphql::parse_graphql_sig(content).map(|mut sig| {
                        sig.args.insert(
                            0,
                            windmill_parser::Arg {
                                name: "api".to_string(),
                                typ: windmill_parser::Typ::Resource("graphql".to_string()),
                                ..Default::default()
                            },
                        );
                        sig
                    })
                }
                _ => return None,
            })
        })?,
    };
    let Some(sig) = sig else {
        return Ok(None);
    };
    Ok(match sig {
        Ok(sig) => serde_json::value::to_raw_value(&windmill_parser::json_schema::main_arg_schema(
            &sig,
            previous,
            matches!(
                language.as_str(),
                "python3" | "deno" | "bun" | "bunnative" | "nativets"
            ),
        ))
        .ok()
        .map(|v| Schema(sqlx::types::Json(v))),
        Err(e) => {
            tracing::warn!(
                "could not infer the schema of a {} script: {e:#}",
                language.as_str()
            );
            None
        }
    })
}

async fn create_script_internal<'c>(
    mut ns: NewScript,
    w_id: String,
    authed: ApiAuthed,
    db: sqlx::Pool<Postgres>,
    user_db: UserDB,
    webhook: WebhookShared,
    skip_if_noop: bool,
    skip_ci_tests: bool,
    // When set, the parent is the live head at this path rather than anything the body
    // named, resolved against the deploying transaction.
    supersede_head_at: Option<String>,
) -> Result<(
    ScriptHash,
    Transaction<'c, Postgres>,
    Option<PostCommitDeploy>,
    Vec<MovedNativeTrigger>,
    Vec<String>,
)> {
    // Every route that deploys a script version passes here, so the workspace's deploy rules
    // are checked here rather than by each route.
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
    windmill_common::workspaces::check_role_can_code(&db, &w_id, &authed, "create scripts").await?;
    check_scopes(&authed, || format!("scripts:write:{}", ns.path))?;
    check_source_size(&ns.content)?;
    if ns.language == ScriptLang::Deno {
        windmill_common::worker::check_deno_enabled(&w_id)?;
    }
    if ns.language == ScriptLang::Ansible {
        windmill_common::worker::check_ansible_enabled()?;
    }
    if !authed.is_admin {
        let mut paths = vec![ns.path.clone()];
        paths.extend(supersede_head_at.clone());
        if let Some(parent) = &ns.parent_hash {
            paths.extend(
                sqlx::query_scalar!(
                    "SELECT path FROM script WHERE hash = $1 AND workspace_id = $2",
                    parent.0,
                    &w_id
                )
                .fetch_optional(&db)
                .await?,
            );
        }
        // The process of a dedicated script starts with a workspace admin token.
        let runs_dedicated = sqlx::query_scalar!(
            r#"SELECT EXISTS (SELECT 1 FROM (
                SELECT DISTINCT ON (path) dedicated_worker FROM script
                WHERE workspace_id = $1 AND path = ANY($2) AND archived = false
                ORDER BY path, created_at DESC
            ) s WHERE s.dedicated_worker IS TRUE) AS "e!""#,
            &w_id,
            &paths
        )
        .fetch_one(&db)
        .await?;
        let reason = if ns.dedicated_worker == Some(true) {
            "it would run on dedicated workers"
        } else if runs_dedicated {
            "it runs on dedicated workers"
        } else {
            ""
        };
        if !reason.is_empty() {
            return Err(Error::PermissionDenied(format!(
                "only workspace admins can deploy {}: {reason}. Ask a workspace admin to deploy it.",
                ns.path
            )));
        }
    }

    // Normalize positive-only settings so a `<= 0` value (e.g. a CLI-pushed `0`) persists as
    // disabled rather than as a zero-slot concurrency cap or a 0-second timeout. Deserialization
    // already normalizes the concurrency fields; re-applying here also covers `timeout` and any
    // NewScript built in-process rather than from a request body.
    ns.timeout = windmill_common::runnable_settings::none_if_non_positive(ns.timeout);
    ns.concurrency_settings = ns.concurrency_settings.normalized();

    guard_script_from_debounce_data(&ns).await?;

    let codebase = ns.codebase.as_ref();
    #[cfg(not(feature = "enterprise"))]
    if ns.ws_error_handler_muted.is_some_and(|val| val) {
        return Err(Error::BadRequest(
            "Muting the error handler for certain script is only available in enterprise version"
                .to_string(),
        ));
    }
    if *CLOUD_HOSTED {
        let nb_scripts =
            sqlx::query_scalar!("SELECT COUNT(*) FROM script WHERE workspace_id = $1", &w_id)
                .fetch_one(&db)
                .await?;
        if nb_scripts.unwrap_or(0) >= 5000 {
            return Err(Error::BadRequest(
                    "You have reached the maximum number of scripts (5000) on cloud. Check your usage in Workspace Settings > General > Cloud Quotas. Contact support@windmill.dev to increase the limit"
                        .to_string(),
                ));
        }

        if ns.summary.len() > 300 {
            return Err(Error::BadRequest(
                "Summary must be less than 300 characters on cloud".to_string(),
            ));
        }
        if ns.description.len() > 3000 {
            return Err(Error::BadRequest(
                "Description must be less than 3000 characters on cloud".to_string(),
            ));
        }
    }
    let script_path = ns.path.clone();
    // Caller-intent: CLI / git-sync deploys ask us to preserve any existing
    // user draft at this path instead of wiping it as part of the deploy.
    let skip_draft_deletion = ns.skip_draft_deletion.unwrap_or(false);
    let authed = maybe_refresh_folders(&ns.path, &w_id, authed, &db).await;

    // Everything read from `db` happens before `tx` opens: `user_db` wraps the same pool, so a
    // deploy taking a second connection while holding `tx` lets N concurrent deploys hold the
    // whole pool between them and each wait out the acquire timeout for one more.
    let explicit_preserve = (ns.on_behalf_of_email.is_some() || ns.on_behalf_of.is_some())
        && ns.preserve_on_behalf_of.unwrap_or(false)
        && windmill_common::can_preserve_on_behalf_of(&authed);
    // Held rather than raised: a rule naming a principal that no longer exists fails here, and
    // must fail only a first deploy, which is all the default applies to.
    let folder_default =
        if !explicit_preserve && windmill_common::can_preserve_on_behalf_of(&authed) {
            resolve_folder_default_identity(&authed, &w_id, &ns.path, &db).await
        } else {
            Ok(None)
        };
    // Resolved here rather than at the INSERT so the no-op check below compares the identity
    // that would actually be stored: the parent row holds only the principal, while a
    // preserving push may name that same principal by address alone.
    let requested_identity = resolve_deploy_identity(
        ns.on_behalf_of_email.as_deref(),
        ns.on_behalf_of.as_deref(),
        ns.preserve_on_behalf_of.unwrap_or(false),
        &authed,
        &w_id,
        &db,
    )
    .await?;
    // Not on `tx`: these inserts are cached as written, which a rolled-back deploy would undo.
    let runnable_settings_handle = windmill_common::runnable_settings::insert_rs(
        RunnableSettings {
            debouncing_settings: ns.debouncing_settings.insert_cached(&db).await?,
            concurrency_settings: ns.concurrency_settings.insert_cached(&db).await?,
            retry_settings: None,
        },
        &db,
    )
    .await?;

    let mut tx: Transaction<'_, Postgres> = user_db.begin(&authed).await?;

    // Apply folder default_permissioned_as the first time a script is deployed
    // at this path. Check inside the transaction to avoid TOCTOU with concurrent deploys.
    let path_already_exists = match folder_default {
        Ok(None) => true,
        _ => sqlx::query_scalar!(
            "SELECT EXISTS(SELECT 1 FROM script WHERE path = $1 AND workspace_id = $2)",
            &ns.path,
            &w_id
        )
        .fetch_one(&mut *tx)
        .await?
        .unwrap_or(false),
    };
    let (resolved_on_behalf_of, legacy_on_behalf_of_email) = if path_already_exists {
        requested_identity
    } else {
        match folder_default? {
            Some((default_email, default_permissioned_as, identity)) => {
                ns.on_behalf_of_email = Some(default_email);
                ns.on_behalf_of = Some(default_permissioned_as);
                ns.preserve_on_behalf_of = Some(true);
                identity
            }
            None => requested_identity,
        }
    };
    let authed_principal = windmill_common::users::username_to_permissioned_as(&authed.username);
    // When auto_parent is set, serialize concurrent creates for the same (workspace, path)
    // so the clashing_script query always sees the latest committed head.
    if ns.auto_parent.unwrap_or(false) {
        sqlx::query_scalar!(
            "SELECT pg_advisory_xact_lock(hashtext($1 || '/' || $2))",
            &w_id,
            &ns.path
        )
        .fetch_one(&mut *tx)
        .await?;
    }
    if let Some(source) = supersede_head_at.as_deref() {
        // Locked, or this is a head it once was: nothing below re-checks `archived`, so
        // an archive slipping in leaves the deploy chaining onto the version it retired
        // and reviving it.
        let head = sqlx::query_scalar::<_, i64>(
            "SELECT hash FROM script WHERE path = $1 AND archived = false AND workspace_id = $2 \
             FOR UPDATE",
        )
        .bind(source)
        .bind(&w_id)
        .fetch_optional(&mut *tx)
        .await?;
        let Some(head) = head else {
            // A live version here now means this deploy lost the lock to one that
            // superseded the version it set out to supersede. Calling that "not found",
            // of a path the caller can see holds a script, sends them after the wrong
            // problem — the answer is to read it again and redeploy.
            let superseded = sqlx::query_scalar::<_, i64>(
                "SELECT hash FROM script WHERE path = $1 AND archived = false \
                 AND workspace_id = $2",
            )
            .bind(source)
            .bind(&w_id)
            .fetch_optional(&mut *tx)
            .await?
            .is_some();
            return Err(if superseded {
                Error::BadRequest(format!(
                    "The script at {source} was deployed to concurrently; read it again \
                     and redeploy"
                ))
            } else {
                Error::NotFound(format!("Script not found at path {source}"))
            });
        };
        ns.parent_hash = Some(ScriptHash(head));
    }
    let clashing_script = sqlx::query_as::<_, Script<ScriptRunnableSettingsHandle>>(&format!(
        "SELECT {} FROM script WHERE path = $1 AND archived = false AND workspace_id = $2",
        windmill_common::scripts::SCRIPT_COLUMNS,
    ))
    .bind(&ns.path)
    .bind(&w_id)
    .fetch_optional(&mut *tx)
    .await?;
    struct ParentInfo {
        p_hashes: Vec<i64>,
        perms: serde_json::Value,
        p_path: String,
    }
    // When auto_parent is set, resolve parent_hash to the current head for this path
    // within the transaction. The advisory lock above ensures the second concurrent
    // request waits until the first commits, so this query sees the updated head.
    if ns.auto_parent.unwrap_or(false) {
        if let Some(ref cs) = clashing_script {
            ns.parent_hash = Some(cs.hash.clone());
        } else {
            ns.parent_hash = None;
        }
    }

    // A retired path keeps its versions, and the newest is where a redeploy belongs: hashed
    // as a first deploy instead, unchanged content lands on the row the path's own first
    // version already holds. A deleted version still counts — its row keeps the hash it was
    // deployed under even once the content is wiped, so skipping it is what collides.
    //
    // Any parentless deploy, not only an `auto_parent` one: the CLI names no parent for a
    // path its listing no longer shows, which is where a retried push lands. Gated on
    // nothing being live there, so a parentless deploy onto a live path still meets the
    // path conflict the match below raises.
    let mut parent_adopted_from_retired_path = false;
    // Locked, not merely read: a competing deploy chaining onto this same candidate
    // takes `FOR UPDATE` on it before inserting, so holding the row is what serializes
    // the two. Probe first and the child still uncommitted reads as absent.
    let adoption_candidate = if ns.parent_hash.is_none() && clashing_script.is_none() {
        sqlx::query_scalar::<_, i64>(
            "SELECT hash FROM script WHERE path = $1 AND workspace_id = $2 \
             ORDER BY created_at DESC LIMIT 1 FOR UPDATE",
        )
        .bind(&ns.path)
        .bind(&w_id)
        .fetch_optional(&mut *tx)
        .await?
    } else {
        None
    };
    set_lineage_reads_unscoped(&mut tx, &authed, true).await?;
    if let Some(hash) = adoption_candidate {
        // Adoptable only if nothing already descends from it: a rename leaves its source
        // path holding a version whose child lives at the destination, and a second child
        // forks a lineage the guard below requires to be linear. Nothing adoptable means a
        // fresh lineage, which has no parent to vary its hash and can still collide.
        ns.parent_hash = sqlx::query_scalar!(
            "SELECT 1 FROM script WHERE parent_hashes[1] = $1 AND workspace_id = $2",
            hash,
            &w_id
        )
        .fetch_optional(&mut *tx)
        .await?
        .is_none()
        .then_some(ScriptHash(hash));
        parent_adopted_from_retired_path = ns.parent_hash.is_some();
    }

    // Absent keeps the previous version's value, read once the parent is settled (a rename
    // adopts its source head above), so a client unaware of the setting cannot drop a
    // restriction by redeploying or renaming.
    let resolved_job_token_scopes: Option<Vec<String>> =
        match (&ns.job_token_scopes, &ns.parent_hash) {
            (Some(Some(scopes)), _) => {
                windmill_common::min_version::MIN_VERSION_SUPPORTS_JOB_TOKEN_SCOPES
                    .assert()
                    .await?;
                Some(windmill_common::scopes::validate_job_token_scopes(scopes)?)
            }
            (Some(None), _) => None,
            (None, Some(parent_hash)) => sqlx::query_scalar!(
                "SELECT job_token_scopes FROM script WHERE hash = $1 AND workspace_id = $2",
                parent_hash.0,
                &w_id
            )
            .fetch_optional(&mut *tx)
            .await?
            .flatten(),
            (None, None) => sqlx::query_scalar!(
                "SELECT job_token_scopes FROM script WHERE path = $1 AND workspace_id = $2 \
             AND deleted = false ORDER BY created_at DESC LIMIT 1",
                &ns.path,
                &w_id
            )
            .fetch_optional(&mut *tx)
            .await?
            .flatten(),
        };
    set_lineage_reads_unscoped(&mut tx, &authed, false).await?;
    ns.job_token_scopes = Some(resolved_job_token_scopes.clone());

    // Before hashing, so the hash and the no-op check see the schema that gets stored.
    // `{}` counts as absent: an agent filling every tool argument sends it for "none".
    let schema_absent = ns.schema.as_ref().is_none_or(|s| {
        serde_json::from_str::<serde_json::Map<String, serde_json::Value>>(s.0.get())
            .is_ok_and(|m| m.is_empty())
    });
    if schema_absent && !matches!(ns.language, ScriptLang::Dbt) {
        let previous = match &ns.parent_hash {
            Some(p_hash) => sqlx::query_scalar::<_, Option<sqlx::types::Json<serde_json::Value>>>(
                "SELECT schema FROM script WHERE hash = $1 AND workspace_id = $2",
            )
            .bind(p_hash.0)
            .bind(&w_id)
            .fetch_optional(&mut *tx)
            .await?
            .flatten()
            .map(|s| s.0),
            None => None,
        };
        // Code the server cannot parse keeps the previous version's schema, as it
        // does in the editor, rather than losing it for good.
        ns.schema = infer_main_schema(
            &w_id,
            &ns.language,
            ns.kind.as_ref(),
            &ns.content,
            previous.as_ref(),
        )?
        .or_else(|| {
            previous
                .and_then(|p| serde_json::value::to_raw_value(&p).ok())
                .map(|v| Schema(sqlx::types::Json(v)))
        });
    }

    // Must stay below the parent resolution above: an auto_parent deploy hashed before
    // it carries a first deploy's lineage, so redeploying content the path has held
    // before collides with that archived version instead of superseding it. The
    // folder-derived `on_behalf_of` set further up is likewise covered by the hash.
    // The resolved identity and the deployer are hashed too: script info is cached by
    // (workspace id, hash) with no expiry, and a workspace id can be reused after deletion,
    // so the same request deployed there by someone else must not land on the old entry.
    let hash = ScriptHash(hash_script((
        &ns,
        resolved_on_behalf_of.as_deref(),
        &authed.username,
    )));
    if sqlx::query_scalar!(
        "SELECT 1 FROM script WHERE hash = $1 AND workspace_id = $2",
        hash.0,
        &w_id
    )
    .fetch_optional(&mut *tx)
    .await?
    .is_some()
    {
        return Err(Error::BadRequest(
            "A version with the same hash (same content, settings, run-as identity and deployer) \
             already exists for this path."
                .to_owned(),
        ));
    };

    let parent_hashes_and_perms: Option<ParentInfo> = match (&ns.parent_hash, clashing_script) {
        (None, None) => Ok(None),
        (None, Some(s)) => Err(Error::BadRequest(format!(
            "Path conflict for {} with non-archived hash {}",
            &ns.path, &s.hash
        ))),
        (Some(p_hash), o) => {
            // Lock the parent row to prevent concurrent updates with the same parent_hash
            // This ensures linear lineage - only one script can have a given parent at a time
            if sqlx::query_scalar!(
                "SELECT 1 FROM script WHERE hash = $1 AND workspace_id = $2 FOR UPDATE",
                p_hash.0,
                &w_id
            )
            .fetch_optional(&mut *tx)
            .await?
            .is_none()
            {
                return Err(Error::BadRequest(
                    "The parent hash does not seem to exist".to_owned(),
                ));
            };

            // Unscoped, and sound only under the lock above: linearity is a property of the
            // lineage, not of what this caller may read. A child can sit where they cannot
            // see it — a folder they renamed it into, or grants an adopting deploy reset —
            // and asked through a scoped `tx` it reads as absent, letting the fork through.
            set_lineage_reads_unscoped(&mut tx, &authed, true).await?;
            let clashing_hash_o = sqlx::query_scalar!(
                "SELECT hash FROM script WHERE parent_hashes[1] = $1 AND workspace_id = $2",
                p_hash.0,
                &w_id
            )
            .fetch_optional(&mut *tx)
            .await?;
            set_lineage_reads_unscoped(&mut tx, &authed, false).await?;

            if let Some(clashing_hash) = clashing_hash_o {
                // Named only when the caller could already read it. The probe above has to be
                // unscoped to be correct, but a hash alone reads a script's content back
                // through `raw/h/{hash}`, which applies no folder/path ACL, so echoing one the
                // caller cannot see hands them a way to fetch it.
                let visible_to_caller = sqlx::query_scalar!(
                    "SELECT 1 FROM script WHERE hash = $1 AND workspace_id = $2",
                    clashing_hash,
                    &w_id
                )
                .fetch_optional(&mut *tx)
                .await?
                .is_some();
                return Err(Error::BadRequest(if visible_to_caller {
                    format!(
                        "A script with hash {} with same parent_hash has been found. However, \
                         the lineage must be linear: no 2 scripts can have the same parent",
                        ScriptHash(clashing_hash)
                    )
                } else {
                    "A script with the same parent_hash has been found. However, the lineage \
                     must be linear: no 2 scripts can have the same parent"
                        .to_owned()
                }));
            };

            let ScriptWithStarred { script: ps, .. } =
                get_script_by_hash_internal(&mut tx, &w_id, p_hash, None).await?;

            // No-op detection (opt-in via `?skip_if_noop=true`, currently only
            // passed by the CLI): when the new script is effectively identical
            // to its parent (same path, content, lockfile, and metadata), skip
            // creating a new version entirely. Returning `None` for the
            // deployment-metadata handle also suppresses the follow-on git
            // sync / promotion callbacks — the whole point is that idempotent
            // CLI pushes must not produce phantom commits on the downstream
            // git repository.
            // An unchanged push by a publisher is what makes a library's unloaded macros load.
            let loads_macros = skip_if_noop
                && windmill_common::can_publish_macros(&authed)
                && sqlx::query_scalar!(
                    r#"SELECT EXISTS(SELECT 1 FROM macro_definition WHERE workspace_id = $1
                        AND provider_path = $2 AND NOT publisher_allowed) AS "e!""#,
                    &w_id,
                    &ns.path
                )
                .fetch_one(&mut *tx)
                .await?;
            if skip_if_noop
                && !loads_macros
                && is_noop_deploy_against_parent(
                    &ns,
                    &ps,
                    resolved_on_behalf_of.as_deref(),
                    resolved_job_token_scopes.as_deref(),
                    &mut tx,
                )
                .await?
            {
                tracing::info!(
                    workspace_id = %w_id,
                    path = %ns.path,
                    parent_hash = %p_hash.0,
                    "Skipping no-op script deploy (identical to parent)"
                );
                // The version is unchanged, but the row recording its lock's hash may never have
                // been written — nothing else writes it for a supplied lock, and a path only ever
                // pushed unchanged would otherwise keep its importers relocking forever.
                if let Some(lock) = ps.lock.as_deref() {
                    record_lock_hashes(&mut tx, &w_id, &lock_hash_entry(&ns.path, lock)).await?;
                }
                return Ok((p_hash.clone(), tx, None, Vec::new(), Vec::new()));
            }

            if ps.path != ns.path {
                // A rename writes the source as much as the destination, and only the destination
                // is scope-checked above. `require_owner_of_path` answers whether the *user* owns
                // the source, never what their token is scoped to — so without this a path-scoped
                // token could move a script it has no say over, taking its native triggers along
                // and re-registering them under that token's identity.
                check_scopes(&authed, || format!("scripts:write:{}", ps.path))?;
                require_owner_of_path(&authed, &ps.path)?;
                windmill_api_auth::require_rename_destination_writer(
                    &authed, &ns.path, &w_id, &mut *tx,
                )
                .await?;
            }

            let ph = {
                let v = ps.parent_hashes.map(|x| x.0).unwrap_or_default();
                let mut v: Vec<i64> = v
                    .into_iter()
                    .take(MAX_HASH_HISTORY_LENGTH_STORED - 1)
                    .collect();
                v.insert(0, p_hash.0);
                v
            };
            let r: Result<Option<ParentInfo>> = match o {
                Some(clashing_script)
                    if clashing_script.path == ns.path && clashing_script.hash.0 != p_hash.0 =>
                {
                    Err(Error::BadRequest(format!(
                        "Path conflict for {} with non-archived hash {}",
                        &ns.path, &clashing_script.hash
                    )))
                }
                Some(_) | None => Ok(Some(ParentInfo {
                    p_hashes: ph,
                    // A version adopted above was taken for its lineage, not its grants: a
                    // retired path may be reused by a different script, which must not start
                    // life holding an ACL nobody gave it — including one `delete/h` purged.
                    // A parent the caller named still carries them, as unarchive expects.
                    perms: if parent_adopted_from_retired_path {
                        json!({})
                    } else {
                        ps.extra_perms
                    },
                    p_path: ps.path,
                })),
            };
            sqlx::query!(
                "UPDATE script SET archived = true WHERE hash = $1 AND workspace_id = $2",
                p_hash.0,
                &w_id
            )
            .execute(&mut *tx)
            .await?;

            r
        }
    }?;
    let p_hashes = parent_hashes_and_perms.as_ref().map(|v| &v.p_hashes[..]);
    let extra_perms = parent_hashes_and_perms
        .as_ref()
        .map(|v| v.perms.clone())
        .unwrap_or(json!({}));
    // A dbt lock names a manifest digest and engine versions that only a
    // dependency job can determine, and that job is also what publishes the
    // script's manifest graph. Honouring a supplied one would skip it, leaving
    // the script with no graph — including on the UI paths that round-trip an
    // existing lock, like rename and unarchive.
    if let Some(modules) = ns.modules.as_ref() {
        windmill_common::scripts::check_module_paths(Some(ns.language), modules)?;
    }
    if matches!(ns.language, ScriptLang::Dbt) {
        ns.lock = None;
        // A codebase is a bundle of JS/TS sources; a dbt script's project is
        // its modules. Accepting one takes the branch below that stands in for
        // lock generation, which would suppress the very job that parses the
        // project and publishes the graph.
        if ns.codebase.is_some() {
            return Err(Error::BadRequest(
                "a dbt script has no codebase: its project is its modules, the \
                 `<script>__dbt/` folder the CLI syncs"
                    .to_string(),
            ));
        }
    }
    let lock = if ns.codebase.is_some() {
        Some(String::new())
    } else if !(
        ns.language == ScriptLang::Python3
            || ns.language == ScriptLang::Go
            || ns.language == ScriptLang::Bun
            || ns.language == ScriptLang::Bunnative
            || ns.language == ScriptLang::Deno
            || ns.language == ScriptLang::Rust
            || ns.language == ScriptLang::Ansible
            || ns.language == ScriptLang::CSharp
            || ns.language == ScriptLang::Nu
            || ns.language == ScriptLang::Php
            || ns.language == ScriptLang::Java
            || ns.language == ScriptLang::Ruby
            || ns.language == ScriptLang::Rlang
            || ns.language == ScriptLang::Powershell
            || ns.language == ScriptLang::Dbt
        // for related places search: ADD_NEW_LANG
    ) {
        Some(String::new())
    } else {
        ns.lock.as_ref().and_then(|e| {
            if e.is_empty() {
                None
            } else {
                Some(e.to_string())
            }
        })
    };

    // Always generate a lock for dedicated worker scripts, even if a lock was provided.
    // The dependency job runs on the dedicated worker and triggers a restart so it picks
    // up the new script version (see result_processor.rs: is_dependency_job && is_dedicated_worker).
    let needs_lock_gen =
        (lock.is_none() && codebase.is_none()) || ns.dedicated_worker.is_some_and(|x| x);
    let envs = ns.envs.as_ref().map(|x| x.as_slice());
    let envs = if ns.envs.is_none() || ns.envs.as_ref().unwrap().is_empty() {
        None
    } else {
        envs
    };

    let lang = if &ns.language == &ScriptLang::Bun || &ns.language == &ScriptLang::Bunnative {
        let anns = windmill_common::worker::TypeScriptAnnotations::parse(&ns.content);
        if anns.native {
            ScriptLang::Bunnative
        } else {
            ScriptLang::Bun
        }
    } else {
        ns.language.clone()
    };

    // The dbt run form's arguments come from the descriptor, and only the
    // server can read them: both the browser and the CLI infer schemas through
    // `windmill-parser-wasm`, whose published package has no dbt arm, so they
    // send whatever the previous version had (nothing, for a new script).
    if matches!(lang, ScriptLang::Dbt) {
        let parse = windmill_parse_helper::dbt_arg_schema(
            &windmill_parse_helper::ParseCtx::new(&w_id, &ns.path),
            &ns.content,
        );
        match parse.await {
            Ok(schema) => {
                ns.schema = serde_json::value::to_raw_value(&schema)
                    .ok()
                    .map(|v| Schema(sqlx::types::Json(v)));
            }
            // A descriptor that does not parse fails later with a better
            // message than a schema error would give.
            Err(e) => tracing::warn!("could not derive the dbt schema for {}: {e:#}", ns.path),
        }
    }

    let validate_schema = should_validate_schema(&ns.content, &ns.language);

    let (auto_kind, has_preprocessor) = if matches!(ns.kind, Some(ScriptKind::Preprocessor)) {
        (ns.auto_kind.clone(), ns.has_preprocessor)
    } else {
        match lang {
            ScriptLang::Bun | ScriptLang::Bunnative | ScriptLang::Deno | ScriptLang::Nativets => {
                let parse = windmill_parse_helper::ts_signature(
                    &windmill_parse_helper::ParseCtx::new(&w_id, &ns.path),
                    &ns.content,
                    true,
                    true,
                    None,
                );
                let args = refuse_stopped(parse.await)?;
                match args {
                    Ok(args) => (
                        ns.auto_kind.clone().or(args.auto_kind),
                        args.has_preprocessor,
                    ),
                    Err(e) => {
                        tracing::warn!(
                            "Error parsing deno signature when deploying script {}: {:?}",
                            ns.path,
                            e
                        );
                        (ns.auto_kind.clone(), None)
                    }
                }
            }
            #[cfg(feature = "python")]
            ScriptLang::Python3 => {
                let parse = windmill_parse_helper::py_signature(
                    &windmill_parse_helper::ParseCtx::new(&w_id, &ns.path),
                    &ns.content,
                    None,
                    true,
                );
                let args = refuse_stopped(parse.await)?;
                match args {
                    Ok(args) => (
                        ns.auto_kind.clone().or(args.auto_kind),
                        args.has_preprocessor,
                    ),
                    Err(e) => {
                        tracing::warn!(
                            "Error parsing python signature when deploying script {}: {:?}",
                            ns.path,
                            e
                        );
                        (ns.auto_kind.clone(), None)
                    }
                }
            }
            _ => (ns.auto_kind.clone(), ns.has_preprocessor),
        }
    };

    // Failure, Trigger, and Approval scripts are runnable entrypoints by
    // definition. They must never be marked `auto_kind = 'lib'`, or they
    // disappear from the flow error-handler / trigger / approval pickers
    // (which filter out lib scripts). Strip a stray `lib` here so a parser
    // misclassification — e.g. failing to detect `main` after a deno_ast
    // bump — cannot orphan these scripts in the UI.
    let auto_kind = if matches!(
        ns.kind,
        Some(ScriptKind::Failure) | Some(ScriptKind::Trigger) | Some(ScriptKind::Approval)
    ) && auto_kind.as_deref() == Some("lib")
    {
        None
    } else {
        auto_kind
    };

    let mut ci_test_refs =
        windmill_common::schema::parse_ci_test_annotation(&ns.content, &lang.as_comment_lit());
    // A reference the deployer cannot write is not stored, and the deploy answers with a warning
    // naming it, so the script still saves but the dropped target is never silent. Runs are
    // checked again against the identity they run as.
    let mut ci_test_warnings = Vec::new();
    if let Some(refs) = ci_test_refs.take() {
        let mut kept = Vec::with_capacity(refs.len());
        for item in refs {
            if windmill_dep_map::ci_tests::can_name_ci_test_target(
                &authed, &db, &w_id, &item.kind, &item.path,
            )
            .await?
            {
                kept.push(item);
            } else {
                ci_test_warnings.push(format!(
                    "The test reference {}/{} was not saved: {} cannot write it. A CI test can \
                     only name items its deployer can write, and a wildcard within one user or \
                     folder, as in f/<folder>/**, only one they can write.",
                    item.kind, item.path, authed.username
                ));
            }
        }
        ci_test_refs = Some(kept);
    }
    for w in &ci_test_warnings {
        tracing::warn!(workspace_id = %w_id, script_path = %ns.path, "{w}");
    }
    // `pipeline` wins over `test` and any client-supplied auto_kind. The
    // bare `// pipeline` marker is the opt-in signal for pipeline
    // membership; parsed writes tell us what is produced (we don't record
    // them in auto_kind itself).
    let pipeline_annotations = parse_pipeline_annotations(&ns.content).for_script(&ns.path);
    if let Some(partition) = &pipeline_annotations.partition {
        partition.validate().map_err(Error::BadRequest)?;
    }
    // `// materialize` names what this script produces. Two target kinds, and the
    // runtime behind each is what constrains the annotation:
    //   • `ducklake://<name>/<table>` — the DuckDB executor generates the write
    //     (or, in `manual` mode, records the state the script wrote itself), so
    //     the script has to be a DuckDB one and the target has to name a table.
    //     A non-DuckDB script never reaches that executor.
    //   • `dbt://<warehouse>/<schema>/<name>` — a warehouse relation. Nothing
    //     generates warehouse DDL, so the declaration is track-only (`manual`)
    //     and any language but dbt's own may make it: the script writes the
    //     relation, the worker records the materialization, and the relation's
    //     asset node is shared with whatever dbt model reads it. A dbt project's
    //     own writes are read from its manifest, so it may not declare one.
    // Any other kind would deploy, register a producer in the asset graph, then
    // silently no-op at run time (`build_materialized_query` returns `Ok(None)`).
    // The managed-only checks (single trailing SELECT, no SQL args) come after —
    // a `manual` script owns its DDL and skips them.
    if let Some(m) = pipeline_annotations.materialize.as_ref() {
        use windmill_parser::asset_parser::AssetKind as PAssetKind;
        // The producer half of the rule the trigger loop below applies to `// on`:
        // a dbt project's writes come from its manifest, and the graph ingest
        // republishes this path's asset rows wholesale, so a declared one would be
        // wiped by the very deploy that accepted it while its runs kept stamping
        // the relation.
        if ns.language == ScriptLang::Dbt {
            return Err(Error::BadRequest(
                "a dbt script cannot declare `// materialize`: what a project builds is read \
                 from its manifest and published by the graph ingest, not annotated."
                    .to_string(),
            ));
        }
        match m.target_kind {
            PAssetKind::Ducklake => {
                if ns.language != ScriptLang::DuckDb {
                    return Err(Error::BadRequest(format!(
                        "`// materialize` is only supported for DuckDB scripts, not {}. Use the \
                         wmll.ducklake helpers to materialize from other languages, or declare a \
                         warehouse relation with `// materialize manual dbt://…`.",
                        ns.language.as_str()
                    )));
                }
                if !m.target_path.contains('/') {
                    return Err(Error::BadRequest(format!(
                        "`// materialize` needs a table in the target: \
                         `ducklake://{0}/<table>` (got `ducklake://{0}`).",
                        m.target_path
                    )));
                }
            }
            PAssetKind::Dbt => {
                // `// data_test` runs as verifier probes the DuckDB executor
                // splices around a MANAGED write. Nothing generates a warehouse
                // write, so nothing would run them — and unlike the DuckLake
                // `manual` case, which at least fails loudly in that executor, a
                // declarer in another language would deploy green with its
                // data-quality assertions silently never executed.
                if !pipeline_annotations.data_tests.is_empty() {
                    return Err(Error::BadRequest(
                        "`// data_test` is not supported with a `dbt://` target: the checks run \
                         against a managed materialization, and a warehouse relation is \
                         written by the script itself. Assert on the relation with a dbt \
                         test in the project that reads it."
                            .to_string(),
                    ));
                }
                if !m.manual {
                    return Err(Error::BadRequest(
                        "`// materialize dbt://…` must be `manual`: Windmill generates no \
                         warehouse DDL, so the script issues its own write and only the outcome \
                         is recorded. Write \
                         `// materialize manual dbt://<warehouse>/<schema>/<name>`."
                            .to_string(),
                    ));
                }
                validate_dbt_relation(&db, &w_id, &m.target_path, "`// materialize` target")
                    .await?;
            }
            _ => {
                return Err(Error::BadRequest(
                    "`// materialize` only supports a DuckLake (`ducklake://<name>/<table>`) or \
                     warehouse-relation (`dbt://<warehouse>/<schema>/<name>`) target; other asset \
                     kinds aren't materializable."
                        .to_string(),
                ));
            }
        }
        if !m.manual {
            if let Err(e) = windmill_parser::sql_materialize::classify_wrap(&ns.content) {
                return Err(Error::BadRequest(e.message()));
            }
            // SQL args are supported: managed materialize strips line comments
            // (including `-- $name (type)` declarations) when it wraps the SELECT,
            // but the executor parses the signature from the un-wrapped script, so
            // `$name` references in the SELECT stay bound at run time.
        }
        // Reconciliation strategies are mutually exclusive; surface a conflict
        // rather than silently dropping behavior the author may have intended.
        // Precedence must mirror the runtime (`duckdb_executor` strategy
        // derivation): scd2 (`history`) > append > merge (`key=`) > replace.
        if m.scd2 && m.append {
            tracing::warn!(
                "script {}: both `history`/`scd2` and `append` set on // materialize; history wins (SCD2), append ignored",
                ns.path
            );
        } else if m.unique_key.is_some() && m.append {
            tracing::warn!(
                "script {}: both `key=` and `append` set on // materialize; append wins (INSERT-only, no dedup)",
                ns.path
            );
        }
        // SCD2 (`key=<col> history` / `scd2`) option-combination checks the
        // runtime cannot honor: reject at deploy with a clear message rather
        // than letting the script deploy and fail on its first run. Mirrors the
        // executor's safety-net `MaterializeSpec::validate` (duckdb_executor).
        if let Err(e) = m.validate(pipeline_annotations.partition.is_some()) {
            return Err(Error::BadRequest(e));
        }
        // `manual` materialize never captures a schema (no wrap codegen), so
        // there is no contract for `on_schema_change` to mute downstream.
        if m.manual && m.on_schema_change == windmill_parser::asset_parser::OnSchemaChange::Ignore {
            tracing::warn!(
                "script {}: `on_schema_change=ignore` on a `manual` materialize is inert — manual mode captures no schema, so consumers have no contract to check",
                ns.path
            );
        }
    }
    // A `// data_test` line whose right-hand side doesn't parse into a known
    // check is dropped silently by the parser (fail-safe). For a data-quality
    // assertion that is a footgun — a typo disables the test with no signal —
    // so warn at deploy. Warning, not rejection: it matches the other pipeline
    // deploy checks above and can't false-positive a deploy on an edge the
    // coarse count and the parser disagree on.
    let malformed_data_tests =
        windmill_parser::asset_parser::count_malformed_data_tests(&ns.content);
    if malformed_data_tests > 0 {
        tracing::warn!(
            "script {}: {} `// data_test` line(s) are malformed and were dropped — the intended \
             check(s) will not run. Fix the syntax (e.g. `data_test accepted_values <col> = a,b,c`, \
             `data_test relationships <col> -> <asset>.<refcol>`).",
            ns.path,
            malformed_data_tests
        );
    }
    let (malformed_measures, malformed_dimensions) =
        windmill_parser::asset_parser::count_malformed_metric_annotations(&ns.content);
    if malformed_measures > 0 || malformed_dimensions > 0 {
        tracing::warn!(
            "script {}: {} `// measure` and {} `// dimension` line(s) are malformed and were \
             dropped. Fix the syntax (`measure <name> = <agg> [where <pred>]`, \
             `dimension <name> = <expr>`).",
            ns.path,
            malformed_measures,
            malformed_dimensions
        );
    }
    // `// macros` — this script is a workspace macro library: its body is
    // CREATE [OR REPLACE] MACRO statements plus plain setup, registered into
    // `macro_definition` and injected as TEMP macros into consumer jobs.
    // Pure shape checks happen here; the registry writes and the cross-lib
    // name-collision check run inside the deploy transaction below.
    let macro_lib_defs: Option<Vec<windmill_parser::duckdb_macros::ParsedMacro>> =
        if pipeline_annotations.macros {
            if ns.language != ScriptLang::DuckDb {
                return Err(Error::BadRequest(format!(
                    "`// macros` is only supported for DuckDB scripts, not {}",
                    ns.language.as_str()
                )));
            }
            if pipeline_annotations.materialize.is_some() {
                return Err(Error::BadRequest(
                    "`// macros` and `// materialize` are mutually exclusive — a macro \
                     library defines reusable macros, it does not produce an asset"
                        .to_string(),
                ));
            }
            let lib = windmill_parser::duckdb_macros::parse_macro_library(&ns.content)
                .map_err(Error::BadRequest)?;
            let macros: Vec<_> = lib
                .into_iter()
                .filter_map(|s| match s {
                    windmill_parser::duckdb_macros::LibStatement::Macro(m) => Some(m),
                    windmill_parser::duckdb_macros::LibStatement::Setup(_) => None,
                })
                .collect();
            if macros.is_empty() {
                return Err(Error::BadRequest(
                    "`// macros` library defines no macros".to_string(),
                ));
            }
            let all_names: std::collections::HashSet<String> =
                macros.iter().map(|m| m.name.clone()).collect();
            // DuckDB bind-checks a macro body at CREATE time, so a body may
            // only call same-file macros defined *earlier* — this also makes
            // file order a valid creation order for whole-lib (`// use`)
            // injection and rules out within-lib cycles.
            let mut defined: std::collections::HashSet<String> = Default::default();
            for m in &macros {
                if let Some(reason) = windmill_parser::duckdb_macros::refused_macro_name(&m.name) {
                    return Err(Error::BadRequest(format!(
                        "macro `{}` {reason}; pick another name",
                        m.name
                    )));
                }
                if defined.contains(&m.name) {
                    return Err(Error::BadRequest(format!(
                        "macro `{}` is defined twice in this library",
                        m.name
                    )));
                }
                let called =
                    windmill_parser::duckdb_macros::detect_macro_calls(&m.body, &all_names);
                if let Some(fwd) = called
                    .iter()
                    .find(|c| !defined.contains(*c) && *c != &m.name)
                {
                    return Err(Error::BadRequest(format!(
                        "macro `{}` calls `{}`, which is defined later in the file; define \
                         `{}` first (DuckDB bind-checks macro bodies at creation)",
                        m.name, fwd, fwd
                    )));
                }
                defined.insert(m.name.clone());
            }
            Some(macros)
        } else {
            None
        };
    // dbt is deliberately not a pipeline member: that membership carries an
    // editor whose premise is that the transforms are authored in it, and a dbt
    // project is authored in a local `dbt run` loop. Its models reach the shared
    // graph as `dbt://` assets either way (docs/dbt-runtime.md).
    let in_pipeline = pipeline_annotations.in_pipeline && ns.language != ScriptLang::Dbt;
    // `// trigger all` → AND join barrier (else OR, the default).
    let pipeline_join_all = !pipeline_annotations.join_mode.is_any();
    // Script-level `// debounce <dur>` default; a per-`// on debounce=`
    // overrides it (precedence resolved per edge below).
    let pipeline_debounce_default = pipeline_annotations.debounce_default;
    let pipeline_triggers = pipeline_annotations.triggers;
    // `// tag <name>` overrides the caller-supplied tag at deploy. Source
    // wins, matching the wipe-and-reinsert convention of other pipeline
    // annotations. Applied before the dep-job tag selection below (which
    // special-cases dedicated_worker / bunnative / `$args[`) so that path
    // sees the annotation-overridden value.
    if let Some(t) = pipeline_annotations.tag.clone() {
        ns.tag = Some(t);
    }
    // Refused here with the message a run would get, so the author learns it on deploy. The
    // dependency job below runs on this tag too. A dedicated worker runs on its own tag instead.
    if ns.dedicated_worker != Some(true) && windmill_common::jobs::tags_restricted_per_workspace() {
        if let Some(tag) = ns.tag.as_deref().filter(|t| !t.is_empty()) {
            windmill_common::jobs::check_tag_reserved_for_workspace_internal(
                &db,
                &w_id,
                tag,
                None,
                std::future::ready(w_id.clone()),
                windmill_api_auth::is_super_admin_authed(&db, &authed).await?,
            )
            .await?;
        }
    }
    // `// retry <count> [<delay>]` is persisted to `script_trigger` below (asset
    // edges only) and drives native subscriber retry in the cascade: a failed
    // subscriber re-runs as a `Script` job (not a flow step), so it stays
    // eligible for asset dispatch and can trigger its own downstream on success.
    // Asset presence is server-authoritative: re-parse the deployed content
    // (same parsers the frontend wasm wraps) and union with the client list.
    // The `asset` rows written below drive the asset-trigger cascade, so a
    // client deploying `assets: null` (e.g. broken wasm inference) must not
    // silently kill the producer side while `// on` subscribers stay wired.
    let effective_assets = crate::asset_inference::effective_script_assets(
        &w_id,
        &ns.language,
        &ns.content,
        ns.assets.take(),
    );
    // Register the `// materialize` target as a write asset so the deployed
    // asset graph shows this script as the producer of the managed table — the
    // body's `SELECT` doesn't express the write (the runtime generates it), so
    // server-side inference wouldn't otherwise link it.
    let effective_assets = if let Some(m) = pipeline_annotations.materialize.as_ref() {
        let mut a = effective_assets.unwrap_or_default();
        // Produced assets: the managed table, plus — for managed scd2 — the
        // `<dim>_current` companion view the runtime (re)creates each run
        // (`MaterializeSpec::write_targets`). Registering the view as a write
        // asset lets `// on ducklake://…/<dim>_current` subscribers be
        // dispatched by the cascade (which fans out from these deploy-time asset
        // rows) and connects a consumer that reads only the view back to this
        // producer; without it a subscriber on the view would silently never
        // fire and the view would be an orphan node in the lineage graph.
        for (target_kind, path) in m.write_targets() {
            let kind = windmill_common::assets::asset_kind_from_parser(target_kind);
            use windmill_common::assets::AssetUsageAccessType;
            if let Some(existing) = a.iter_mut().find(|x| x.kind == kind && x.path == path) {
                // The body reads its own managed target (an incremental/merge
                // model `SELECT`ing from the table it materializes). The runtime
                // still generates the write, so the effective access is RW — mark
                // it so, otherwise it stays a plain read and (a) auto-derives a
                // self-cascade edge back to this producer and (b) shows as a muted
                // read on the canvas. Both are wrong: it's the script's own output.
                if existing.access_type != Some(AssetUsageAccessType::W) {
                    existing.access_type = Some(AssetUsageAccessType::RW);
                }
            } else {
                a.push(windmill_common::assets::AssetWithAltAccessType {
                    path,
                    kind,
                    access_type: Some(AssetUsageAccessType::W),
                    alt_access_type: None,
                    columns: None,
                });
            }
        }
        Some(a)
    } else {
        effective_assets
    };
    let auto_kind = if in_pipeline || macro_lib_defs.is_some() {
        // A macro library is a pipeline member (graph node) even without the
        // bare `// pipeline` marker.
        Some("pipeline".to_string())
    } else if ci_test_refs.is_some() {
        Some("test".to_string())
    } else {
        auto_kind
    };

    let (
        guarded_concurrent_limit,
        guarded_concurrency_time_window_s,
        guarded_concurrency_key,
        guarded_debounce_key,
        guarded_debounce_delay_s,
    ) = if min_version_supports_runnable_settings_v0().await {
        Default::default()
    } else {
        (
            ns.concurrency_settings.concurrent_limit.clone(),
            ns.concurrency_settings.concurrency_time_window_s.clone(),
            ns.concurrency_settings.concurrency_key.clone(),
            ns.debouncing_settings.debounce_key.clone(),
            ns.debouncing_settings.debounce_delay_s.clone(),
        )
    };

    sqlx::query!(
        "INSERT INTO script (workspace_id, hash, path, parent_hashes, summary, description, \
         content, created_by, schema, is_template, extra_perms, lock, language, kind, tag, \
         envs, concurrent_limit, concurrency_time_window_s, cache_ttl, \
         dedicated_worker, ws_error_handler_muted, priority, restart_unless_cancelled, \
         delete_after_use, delete_after_secs, timeout, concurrency_key, visible_to_runner_only, auto_kind, codebase, has_preprocessor, schema_validation, assets, debounce_key, debounce_delay_s, cache_ignore_s3_path, runnable_settings_handle, modules, labels, on_behalf_of, on_behalf_of_email, job_token_scopes) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9::text::json, $10, $11, $12, $13, $14, $15, $16, $17, $18, $19, $20, $21, $22, $23, $24, $25, $26, $27, $28, $29, $30, $31, $32, $33, $34, $35, $36, $37, $38, $39, $40, $41, $42)",
        &w_id,
        &hash.0,
        ns.path,
        p_hashes,
        ns.summary,
        ns.description,
        &ns.content,
        &authed.username,
        ns.schema.and_then(|x| serde_json::to_string(&x.0).ok()),
        ns.is_template.unwrap_or(false),
        extra_perms,
        lock,
        lang as ScriptLang,
        ns.kind.unwrap_or(ScriptKind::Script) as ScriptKind,
        ns.tag,
        envs,
        guarded_concurrent_limit,
        guarded_concurrency_time_window_s,
        ns.cache_ttl,
        ns.dedicated_worker,
        ns.ws_error_handler_muted.unwrap_or(false),
        ns.priority,
        ns.restart_unless_cancelled,
        ns.delete_after_use,
        ns.delete_after_secs,
        ns.timeout,
        guarded_concurrency_key,
        ns.visible_to_runner_only,
        auto_kind.as_deref(),
        codebase,
        has_preprocessor.filter(|x: &bool| *x),
        validate_schema,
        effective_assets
            .as_ref()
            .and_then(|a| serde_json::to_value(a).ok()),
        guarded_debounce_key,
        guarded_debounce_delay_s,
        ns.cache_ignore_s3_path,
        runnable_settings_handle,
        ns.modules.as_ref().and_then(|m| serde_json::to_value(m).ok()),
        ns.labels.as_deref() as Option<&[String]>,
        resolved_on_behalf_of,
        legacy_on_behalf_of_email,
        resolved_job_token_scopes.as_deref() as Option<&[String]>,
    )
    .execute(&mut *tx)
    .await?;
    windmill_common::scopes::log_job_token_scopes_deploy(
        "script",
        resolved_job_token_scopes.as_deref(),
    );

    // A lock that is not left to a dependency job queues none, so this is the only place its hash
    // can be recorded. `try_skip_relock` treats a missing hash for an imported script as changed,
    // so leaving the row out makes every importer of this path relock on every deploy of it.
    if let Some(lock) = lock.as_deref() {
        record_lock_hashes(&mut tx, &w_id, &lock_hash_entry(&ns.path, lock)).await?;
    }

    // Update ci_test_reference table for test scripts
    // Delete by both new and old path to handle renames
    let old_path = parent_hashes_and_perms.as_ref().map(|x| x.p_path.as_str());
    sqlx::query!(
        "DELETE FROM ci_test_reference WHERE workspace_id = $1 AND (test_script_path = $2 OR test_script_path = $3)",
        &w_id,
        &ns.path,
        old_path.unwrap_or(&ns.path)
    )
    .execute(&mut *tx)
    .await?;

    if let Some(ref refs) = ci_test_refs {
        let run_once =
            windmill_common::schema::ci_test_runs_once(&ns.content, &lang.as_comment_lit());
        for item in refs {
            sqlx::query!(
                "INSERT INTO ci_test_reference (workspace_id, test_script_path, test_script_hash, tested_item_path, tested_item_kind, run_once) \
                 VALUES ($1, $2, $3, $4, $5, $6)",
                &w_id,
                &ns.path,
                &hash.0,
                &item.path,
                &item.kind,
                run_once
            )
            .execute(&mut *tx)
            .await?;
        }
    }

    // DuckDB workspace macros: wipe-and-reinsert this script's registry rows
    // (as provider) and call-site edges (as consumer), by new+old path so
    // renames are handled — mirrors the ci_test_reference block above.
    // Publishing, changing or dropping macros that jobs load is reserved to macro publishers.
    // Every route that deploys a script version passes here, so this is the one check.
    if !windmill_common::can_publish_macros(&authed) {
        let provides_loaded_macros = sqlx::query_scalar!(
            r#"SELECT EXISTS(SELECT 1 FROM macro_definition WHERE workspace_id = $1
                AND (provider_path = $2 OR provider_path = $3) AND publisher_allowed) AS "e!""#,
            &w_id,
            &ns.path,
            old_path.unwrap_or(&ns.path)
        )
        .fetch_one(&mut *tx)
        .await?;
        if macro_lib_defs.is_some() {
            return Err(windmill_common::macro_publish_refused(&ns.path));
        }
        if provides_loaded_macros {
            return Err(windmill_common::macro_publish_refused(
                old_path.unwrap_or(&ns.path),
            ));
        }
    }
    let macro_defs_deleted = sqlx::query!(
        "DELETE FROM macro_definition WHERE workspace_id = $1 AND (provider_path = $2 OR provider_path = $3)",
        &w_id,
        &ns.path,
        old_path.unwrap_or(&ns.path)
    )
    .execute(&mut *tx)
    .await?
    .rows_affected();
    sqlx::query!(
        "DELETE FROM macro_usage WHERE workspace_id = $1 AND (consumer_path = $2 OR consumer_path = $3)",
        &w_id,
        &ns.path,
        old_path.unwrap_or(&ns.path)
    )
    .execute(&mut *tx)
    .await?;
    // Workers cache the registry per workspace; a mutation must evict it on
    // every replica. Transactional emit — pollers see it only on commit.
    if macro_lib_defs.is_some() || macro_defs_deleted > 0 {
        sqlx::query!(
            "INSERT INTO notify_event (channel, payload) VALUES ('notify_macro_registry_change', $1)",
            &w_id
        )
        .execute(&mut *tx)
        .await?;
    }

    if let Some(ref macros) = macro_lib_defs {
        // Macro names are workspace-unique (they're injected unqualified into
        // consumers). This lib's own rows — old and new path — were deleted
        // just above, so any remaining match is a genuine cross-lib clash.
        let names: Vec<String> = macros.iter().map(|m| m.name.clone()).collect();
        // A row jobs do not load holds its name for nobody: the publisher deploying now takes it.
        sqlx::query!(
            "DELETE FROM macro_definition WHERE workspace_id = $1 AND name = ANY($2) \
             AND NOT publisher_allowed",
            &w_id,
            &names[..]
        )
        .execute(&mut *tx)
        .await?;
        if let Some(clash) = sqlx::query!(
            "SELECT name, provider_path FROM macro_definition WHERE workspace_id = $1 AND name = ANY($2) LIMIT 1",
            &w_id,
            &names[..]
        )
        .fetch_optional(&mut *tx)
        .await?
        {
            return Err(Error::BadRequest(format!(
                "macro `{}` is already defined by `{}`; macro names are workspace-unique",
                clash.name, clash.provider_path
            )));
        }
        for m in macros {
            sqlx::query!(
                "INSERT INTO macro_definition (workspace_id, name, provider_path, params, body, \
                 is_table_macro, provider_hash, publisher_allowed) \
                 VALUES ($1, $2, $3, $4, $5, $6, $7, true)",
                &w_id,
                &m.name,
                &ns.path,
                &m.params,
                &m.body,
                m.is_table,
                &hash.0
            )
            .execute(&mut *tx)
            .await?;
        }
    }

    // Metric catalog: replace this path's declared measures/dimensions wholesale,
    // so the catalog always describes the deployed state. Runs for every language,
    // not just DuckDB: a script that drops its declarations (or changes language,
    // or is replaced at the same path) must clear its old rows.
    for w in windmill_common::data_metrics::sync_metric_catalog(
        &mut *tx,
        &w_id,
        &ns.path,
        old_path,
        &ns.content,
    )
    .await?
    {
        tracing::warn!(workspace_id = %w_id, script_path = %ns.path, "{w}");
        ci_test_warnings.push(w);
    }

    if ns.language == ScriptLang::DuckDb {
        // Record this script's macro-call edges for the asset graph (the
        // worker re-detects calls live at job time, so these are display
        // metadata only). A library's edges point at *other* libs' macros.
        let registry_names: Vec<String> = sqlx::query_scalar!(
            "SELECT name FROM macro_definition WHERE workspace_id = $1 AND provider_path != $2",
            &w_id,
            &ns.path
        )
        .fetch_all(&mut *tx)
        .await?;
        let names_set: std::collections::HashSet<String> = registry_names.into_iter().collect();
        let mut called: Vec<String> =
            windmill_parser::duckdb_macros::detect_macro_calls(&ns.content, &names_set)
                .into_iter()
                .collect();
        called.sort();
        for name in called {
            sqlx::query!(
                "INSERT INTO macro_usage (workspace_id, consumer_path, macro_name) VALUES ($1, $2, $3) ON CONFLICT DO NOTHING",
                &w_id,
                &ns.path,
                &name
            )
            .execute(&mut *tx)
            .await?;
        }
        // `// use` targets should be deployed macro libraries — warn only:
        // git-sync deploys scripts in arbitrary order, so the consumer landing
        // first must not hard-fail. The runtime is the enforcement point.
        for lib in &pipeline_annotations.use_libs {
            let exists = sqlx::query_scalar!(
                r#"SELECT EXISTS(SELECT 1 FROM macro_definition WHERE workspace_id = $1 AND provider_path = $2) AS "e!""#,
                &w_id,
                lib
            )
            .fetch_one(&mut *tx)
            .await?;
            if !exists {
                tracing::warn!(
                    "script {}: `// use {}` does not (yet) match a deployed macro library",
                    ns.path,
                    lib
                );
            }
        }
    } else if !pipeline_annotations.use_libs.is_empty() {
        tracing::warn!(
            "script {}: `// use` is only honored on DuckDB scripts; annotation ignored",
            ns.path
        );
    }

    if let Some(ref macros) = macro_lib_defs {
        // Refresh every other DuckDB script's edges for this lib's names (a
        // redeploy may add/remove macros; late-bound runtime picks changes up
        // regardless — this only keeps the deployed graph current). The rescan
        // covers ALL live DuckDB scripts, not just pipeline members: their
        // edges were recorded at their own deploy and must survive the wipe.
        let names: Vec<String> = macros.iter().map(|m| m.name.clone()).collect();
        sqlx::query!(
            "DELETE FROM macro_usage WHERE workspace_id = $1 AND macro_name = ANY($2) AND consumer_path != $3",
            &w_id,
            &names[..],
            &ns.path
        )
        .execute(&mut *tx)
        .await?;
        let names_set: std::collections::HashSet<String> = names.into_iter().collect();
        let members = sqlx::query!(
            r#"SELECT DISTINCT ON (path) path AS "path!", content AS "content!"
               FROM script
               WHERE workspace_id = $1
                 AND language = 'duckdb'::script_lang
                 AND archived = false
                 AND deleted = false
                 AND path != $2
               ORDER BY path, created_at DESC"#,
            &w_id,
            &ns.path
        )
        .fetch_all(&mut *tx)
        .await?;
        for member in members {
            let mut called: Vec<String> =
                windmill_parser::duckdb_macros::detect_macro_calls(&member.content, &names_set)
                    .into_iter()
                    .collect();
            called.sort();
            for name in called {
                sqlx::query!(
                    "INSERT INTO macro_usage (workspace_id, consumer_path, macro_name) VALUES ($1, $2, $3) ON CONFLICT DO NOTHING",
                    &w_id,
                    &member.path,
                    &name
                )
                .execute(&mut *tx)
                .await?;
            }
        }
    }

    let mut moved_native_triggers = Vec::new();
    let p_path_opt = parent_hashes_and_perms.as_ref().map(|x| x.p_path.clone());
    if let Some(ref p_path) = p_path_opt {
        if !skip_draft_deletion {
            // Canonical: on deploy only wipe the deployer's own draft (plus the legacy
            // NULL-email row). Teammates' drafts are independent — they stay and fire the
            // StaleDraftModal on the teammate's next reload rather than vanishing silently.
            sqlx::query!(
                "DELETE FROM draft WHERE path = $1 AND workspace_id = $2 AND typ = 'script' \
                 AND (email = $3 OR email IS NULL)",
                p_path,
                &w_id,
                &authed.email,
            )
            .execute(&mut *tx)
            .await?;
        }

        if p_path != &ns.path {
            // Everything left at the old path is a draft this deploy didn't
            // consume — teammates' rows, and the deployer's own when the caller
            // asked us to keep it. Carry them rather than strand them.
            windmill_common::user_drafts::move_drafts_for_path(
                &mut tx,
                &w_id,
                &[UserDraftItemKind::Script],
                p_path,
                &ns.path,
            )
            .await?;
        }

        sqlx::query!(
            "UPDATE capture_config SET path = $1 WHERE path = $2 AND workspace_id = $3 AND is_flow IS FALSE",
            ns.path,
            p_path,
            w_id
        )
        .execute(&mut *tx)
        .await?;

        sqlx::query!(
            "UPDATE capture SET path = $1 WHERE path = $2 AND workspace_id = $3 AND is_flow IS FALSE",
            ns.path,
            p_path,
            w_id
        )
        .execute(&mut *tx)
        .await?;

        let mut schedulables = sqlx::query_as::<_, Schedule>(
            "UPDATE schedule SET script_path = $1 WHERE script_path = $2 AND path != $2 AND workspace_id = $3 AND is_flow IS false RETURNING *")
            .bind(&ns.path)
            .bind(&p_path)
            .bind(&w_id)
        .fetch_all(&mut *tx)
        .await?;

        let schedule = sqlx::query_as::<_, Schedule>(
            "UPDATE schedule SET path = $1, script_path = $1 WHERE path = $2 AND script_path = $2 AND workspace_id = $3 AND is_flow IS false RETURNING *")
            .bind(&ns.path)
            .bind(&p_path)
            .bind(&w_id)
        .fetch_optional(&mut *tx)
        .await?;

        if let Some(schedule) = schedule {
            schedulables.push(schedule);
        }

        // Update dynamic_skip references when script is renamed
        sqlx::query!(
            "UPDATE schedule SET dynamic_skip = $1 WHERE dynamic_skip = $2 AND workspace_id = $3",
            &ns.path,
            &p_path,
            &w_id
        )
        .execute(&mut *tx)
        .await?;

        // Update ci_test_reference when a tested item is renamed
        sqlx::query!(
            "UPDATE ci_test_reference SET tested_item_path = $1 WHERE tested_item_path = $2 AND workspace_id = $3 AND tested_item_kind = 'script'",
            &ns.path,
            &p_path,
            &w_id
        )
        .execute(&mut *tx)
        .await?;

        if p_path != &ns.path {
            moved_native_triggers = windmill_common::triggers::update_triggers_script_path(
                &mut tx, &ns.path, p_path, &w_id, false,
            )
            .await
            .map_err(|e| {
                error::Error::internal_err(format!(
                    "Error updating triggers due to runnable path change: {e:#}"
                ))
            })?;
        }

        for schedule in schedulables {
            clear_schedule(&mut tx, &schedule.path, &w_id).await?;

            if schedule.enabled {
                tx = push_scheduled_job(&db, tx, &schedule, None, None).await?;
            }
        }
    } else {
        if !skip_draft_deletion {
            // See the matching branch above — only wipe the deployer's own
            // draft (plus the legacy NULL-email row).
            sqlx::query!(
                "DELETE FROM draft WHERE path = $1 AND workspace_id = $2 AND typ = 'script' \
                 AND (email = $3 OR email IS NULL)",
                ns.path,
                &w_id,
                &authed.email,
            )
            .execute(&mut *tx)
            .await?;
        }
    }
    // Every deploy, not only a new script: an archived script's draft can be moved away
    // (`move_draft` ignores archived rows), and unarchiving redeploys at the same path,
    // where a route left behind would send the live script's saves to the moved draft.
    windmill_common::user_drafts::clear_draft_moves_from(
        &mut tx,
        &w_id,
        &[UserDraftItemKind::Script],
        &ns.path,
        p_path_opt.as_deref(),
    )
    .await?;
    if p_hashes.is_some() && !p_hashes.unwrap().is_empty() {
        audit_log(
            &mut *tx,
            &authed,
            "scripts.update",
            ActionKind::Update,
            &w_id,
            Some(&ns.path),
            Some([("hash", hash.to_string().as_str())].into()),
        )
        .await?;
        if let Some(on_behalf_of) = windmill_common::check_on_behalf_of_preservation(
            resolved_on_behalf_of.as_deref(),
            ns.preserve_on_behalf_of.unwrap_or(false),
            &authed,
            &authed_principal,
        ) {
            audit_log(
                &mut *tx,
                &authed,
                "scripts.on_behalf_of",
                ActionKind::Update,
                &w_id,
                Some(&ns.path),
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
        webhook.send_message(
            w_id.clone(),
            WebhookMessage::UpdateScript {
                workspace: w_id.clone(),
                path: ns.path.clone(),
                hash: hash.to_string(),
            },
        );
    } else {
        audit_log(
            &mut *tx,
            &authed,
            "scripts.create",
            ActionKind::Create,
            &w_id,
            Some(&ns.path),
            Some(
                [
                    ("workspace", w_id.as_str()),
                    ("hash", hash.to_string().as_str()),
                ]
                .into(),
            ),
        )
        .await?;
        if let Some(on_behalf_of) = windmill_common::check_on_behalf_of_preservation(
            resolved_on_behalf_of.as_deref(),
            ns.preserve_on_behalf_of.unwrap_or(false),
            &authed,
            &authed_principal,
        ) {
            audit_log(
                &mut *tx,
                &authed,
                "scripts.on_behalf_of",
                ActionKind::Create,
                &w_id,
                Some(&ns.path),
                Some(
                    [
                        ("on_behalf_of", on_behalf_of.as_str()),
                        ("action", "create"),
                    ]
                    .into(),
                ),
            )
            .await?;
        }
        webhook.send_message(
            w_id.clone(),
            WebhookMessage::CreateScript {
                workspace: w_id.clone(),
                path: ns.path.clone(),
                hash: hash.to_string(),
            },
        );
    }

    // Clear + reinsert this script's producer rows at script_path (== ns.path),
    // invalidating the producer-writes cache once iff the write-producer set
    // changed (see replace_static_asset_usage).
    replace_static_asset_usage(
        &mut tx,
        &w_id,
        &script_path,
        effective_assets.as_deref().unwrap_or(&[]),
    )
    .await?;

    // Pipeline trigger edges: wipe-and-reinsert per deploy so removing an
    // `// on ...` annotation drops the edge. Only Asset / Schedule produce
    // a row — native trigger marker annotations (`// on kafka`, etc.) are
    // discovered by the graph endpoint directly from the per-kind trigger
    // tables, so `trigger_spec_to_row` returns None for those.
    clear_script_triggers(&mut *tx, &w_id, &ns.path, AssetUsageKind::Script).await?;
    // On rename, also drop the OLD path's trigger and producer/asset rows.
    // Both clears are keyed by path, and only `ns.path` is (re)written above
    // (script_triggers here, asset rows via replace_static_asset_usage) — the
    // renamed script no longer lives at the old path, so without this its
    // stale `// on` edges keep matching producers (and would trigger a script
    // later recreated at that path with no annotation, P1) and its producer
    // rows keep it lingering in the asset graph.
    // The dbt GRAPH is deliberately not cleared when a path stops being a dbt
    // script, nor on the rename below. It is keyed by version, and every graph
    // query joins it on `(path, hash)` through a `language = 'dbt'` CTE — so an
    // old version's rows can never attach to whatever lives at that path now,
    // while its own finished runs still render from them. Clearing by path
    // would empty those run pages for good.
    if ns.language != ScriptLang::Dbt {
        // The saved run and environment state do go: nothing regenerates them,
        // both are keyed by path alone, and they carry one user's failed
        // invocation with its arguments and the project's own manifest. No dbt
        // version is live at this path any more to resume or defer to.
        windmill_common::dbt_manifest::clear_dbt_script_state(&mut tx, &w_id, &ns.path).await?;
    }
    if let Some(ref old) = p_path_opt {
        if old != &ns.path {
            clear_script_triggers(&mut *tx, &w_id, old, AssetUsageKind::Script).await?;
            clear_static_asset_usage(&mut *tx, &w_id, old, AssetUsageKind::Script).await?;
            windmill_common::materialization::move_script_materializations(
                &mut tx, &w_id, old, &ns.path,
            )
            .await?;
            // The saved state travels rather than being cleared: nothing
            // regenerates it, so dropping it would throw away a resumable
            // failure and every deferral until the next full run, for what is
            // only a rename. Only while the destination is still dbt — a rename
            // that also converts the language would otherwise reinstate at the
            // new path the state the branch above just cleared, leaving one
            // user's arguments and results under a path no dbt script occupies.
            if ns.language == ScriptLang::Dbt {
                windmill_common::dbt_manifest::move_dbt_script_state(&mut tx, &w_id, old, &ns.path)
                    .await?;
            } else {
                windmill_common::dbt_manifest::clear_dbt_script_state(&mut tx, &w_id, old).await?;
            }
        }
    }
    if codebase.is_some() {
        // Cleanup only: rows left from a plain version of this path. A dedicated-worker lock
        // job or a map rebuild can write them back; `trigger_dependents` is what keeps a lib's
        // lock change from relocking a codebase script.
        sqlx::query!(
            "DELETE FROM dependency_map WHERE workspace_id = $1 AND importer_kind = 'script'
             AND (importer_path = $2 OR importer_path = $3)",
            &w_id,
            &ns.path,
            p_path_opt.as_deref().unwrap_or(&ns.path),
        )
        .execute(&mut *tx)
        .await?;
    }
    for spec in &pipeline_triggers {
        let Some((trigger_kind, trigger_ref)) = trigger_spec_to_row(spec) else {
            continue;
        };
        // A `dbt://` subscription fires only when a NON-dbt job materialized the
        // relation: `// materialize manual dbt://…` declares such a write, while a
        // dbt run records its models and does not dispatch. So refuse exactly the
        // edge that cannot fire — one whose relation is already claimed by dbt and
        // by nothing else — rather than every `dbt://` edge (`sole_dbt_producer`,
        // which takes the workspace pool: under RLS an unreadable native producer
        // would refuse a live subscription).
        if let Some(relation) = trigger_ref.strip_prefix("dbt://") {
            // The subscriber side of the same rule: a dbt project is not woken by
            // the asset cascade. Its graph ingest clears these rows for its own
            // path, so accepting one here would deploy an edge the dependency job
            // then silently removes.
            if ns.language == ScriptLang::Dbt {
                return Err(Error::BadRequest(format!(
                    "a dbt script cannot subscribe to `{trigger_ref}`: dbt orders its own DAG \
                     and a project is run on its schedule, not woken by an asset cascade."
                )));
            }
            validate_dbt_relation(&db, &w_id, relation, "subscription target").await?;
            // Both paths under a rename: the old one's committed write row is
            // still there and this transaction is about to remove it.
            let deploying_paths = match p_path_opt.as_deref().filter(|old| *old != ns.path) {
                Some(old) => vec![ns.path.clone(), old.to_string()],
                None => vec![ns.path.clone()],
            };
            if let Some(dbt_owner) =
                windmill_common::assets::sole_dbt_producer(&db, &w_id, relation, &deploying_paths)
                    .await?
            {
                return Err(Error::BadRequest(format!(
                    "`{trigger_ref}` cannot be subscribed to: it is built by the dbt project at \
                     `{dbt_owner}`, and a dbt run does not trigger downstream runs. Declare the \
                     read without `on` to keep the lineage edge, or schedule this script. A \
                     relation written by a `// materialize manual {trigger_ref}` script can be \
                     subscribed to."
                )));
            }
        }
        // Effective debounce for this edge: per-`// on debounce=` wins,
        // else the script-level `// debounce` default. Debounce only
        // applies to asset-cascade edges; other trigger kinds get none.
        let debounce_s = match spec {
            TriggerSpec::Asset { debounce: Some(d), .. } => parse_duration_secs(d),
            TriggerSpec::Asset { .. } => pipeline_debounce_default
                .as_deref()
                .and_then(parse_duration_secs),
            _ => None,
        };
        // `// retry` applies only to the asset cascade: a failed subscriber is
        // re-run natively (a `Script` job, not a flow step), so it can still
        // trigger its own downstream on success — see asset_dispatch.
        let (retry_count, retry_delay_s) = match spec {
            TriggerSpec::Asset { .. } => (
                pipeline_annotations
                    .retry
                    .as_ref()
                    // `// retry <count>` count is u32; saturate the narrowing to i16.
                    .map(|r| r.count.min(i16::MAX as u32) as i16),
                pipeline_annotations
                    .retry
                    .as_ref()
                    .and_then(|r| r.delay.as_deref())
                    .and_then(parse_duration_secs),
            ),
            _ => (None, None),
        };
        insert_script_trigger(
            &mut *tx,
            &w_id,
            AssetUsageKind::Script,
            &ns.path,
            trigger_kind,
            &trigger_ref,
            pipeline_join_all,
            debounce_s,
            retry_count,
            retry_delay_s,
        )
        .await?;
    }

    // Auto-derived cascade edges: within a `// pipeline`, a read of a ducklake
    // table or s3 object wires the cascade edge straight from the FROM clause,
    // so `// on <asset>` is only needed for edges inference can't see (dynamic
    // SQL) or to carry per-edge opts. `// mute <asset>` / `// mute all` opt out.
    // Explicit `// on` asset edges (inserted just above) win the dedup — they
    // carry the per-edge debounce, so a derived row must not shadow them.
    if in_pipeline && !pipeline_annotations.mute_all {
        let asset_ref = |spec: &TriggerSpec| {
            trigger_spec_to_row(spec)
                .filter(|(k, _)| *k == ScriptTriggerKind::Asset)
                .map(|(_, r)| r)
        };
        let explicit_refs: std::collections::HashSet<String> =
            pipeline_triggers.iter().filter_map(asset_ref).collect();
        let muted_refs: std::collections::HashSet<String> = pipeline_annotations
            .mute
            .iter()
            .filter_map(asset_ref)
            .collect();
        let derived = derive_pipeline_asset_trigger_refs(
            effective_assets.as_deref().unwrap_or(&[]),
            &explicit_refs,
            &muted_refs,
            pipeline_annotations.mute_all,
        );
        // Derived edges have no per-`// on` opts, so they take the script-level
        // `// debounce` default and `// retry` policy — same as writing a bare
        // `// on <asset>` would.
        let derived_debounce_s = pipeline_debounce_default
            .as_deref()
            .and_then(parse_duration_secs);
        let derived_retry_count = pipeline_annotations
            .retry
            .as_ref()
            .map(|r| r.count.min(i16::MAX as u32) as i16);
        let derived_retry_delay_s = pipeline_annotations
            .retry
            .as_ref()
            .and_then(|r| r.delay.as_deref())
            .and_then(parse_duration_secs);
        for trigger_ref in derived {
            insert_script_trigger(
                &mut *tx,
                &w_id,
                AssetUsageKind::Script,
                &ns.path,
                ScriptTriggerKind::Asset,
                &trigger_ref,
                pipeline_join_all,
                derived_debounce_s,
                derived_retry_count,
                derived_retry_delay_s,
            )
            .await?;
        }
    }

    // Schedule annotations (`// on schedule`) are marker-only — the binding
    // lives on the schedule row's own `script_path` field, which the user
    // creates separately via the schedule editor. No script-create-time
    // reconciliation is needed (and there are no "managed" schedules to
    // upsert/delete anymore).

    let permissioned_as = username_to_permissioned_as(&authed.username);
    if let Some(parent_hash) = ns.parent_hash {
        tracing::info!(
            "creating script {hash:?} at path {script_path} with parent {parent_hash} on workspace {w_id}",
        );
    } else {
        tracing::info!("creating script {hash:?} at path {script_path} on workspace {w_id}",);
    }
    if ns.dedicated_worker == Some(true) && resolved_job_token_scopes.is_none() {
        // Its dependency job is tagged for a dedicated worker. One taking it through a
        // `dedicated_workers` pattern only listens to the scripts it found at its last config
        // load: re-saving the group's config reloads it, unless the live version it replaces
        // was served already (a version adopted from a deleted path was not). An entry's one
        // leading `/` is dropped first, as `WorkspacedPath::dedicated` reads it for the worker.
        sqlx::query(
            "UPDATE config SET config = config
             WHERE name LIKE 'worker\\_\\_%'
               AND jsonb_typeof(config->'dedicated_workers') = 'array'
               AND EXISTS (
                   SELECT 1 FROM jsonb_array_elements_text(config->'dedicated_workers') raw,
                       regexp_replace(raw, '^([^:]*):/(?!/)', '\\1:') e
                   WHERE right(e, 2) = '/*' AND starts_with($1 || ':' || $2, left(e, -1)))
               AND NOT EXISTS (
                   SELECT 1 FROM script WHERE workspace_id = $1 AND hash = $3 AND path = $2
                       AND dedicated_worker = true AND job_token_scopes IS NULL)",
        )
        .bind(&w_id)
        .bind(&ns.path)
        .bind(
            p_hashes
                .filter(|_| !parent_adopted_from_retired_path)
                .and_then(|h| h.first().copied()),
        )
        .execute(&mut *tx)
        .await?;
    }
    if needs_lock_gen {
        let tag = windmill_common::scripts::dependency_job_tag(ns.tag, &lang);

        let mut args: HashMap<String, Box<serde_json::value::RawValue>> = HashMap::new();
        if let Some(dm) = ns.deployment_message {
            args.insert("deployment_message".to_string(), to_raw_value(&dm));
        }
        // The version becomes runnable when this job writes its lock, which is where the
        // perpetual runs of earlier versions can move to it. Only a deploy someone made carries
        // this, so a relock triggered by an imported script changing leaves those runs alone.
        if ns.restart_unless_cancelled.is_some_and(|x| x) {
            args.insert("restart_perpetual_runs".to_string(), to_raw_value(&true));
        }
        if let Some(ref p_path) = p_path_opt {
            args.insert("parent_path".to_string(), to_raw_value(&p_path));
        }
        if skip_ci_tests {
            args.insert("skip_ci_tests".to_string(), to_raw_value(&true));
        }

        let tx = PushIsolationLevel::Transaction(tx);
        let (job_id, mut new_tx) = windmill_queue::push(
            &db,
            tx,
            &w_id,
            JobPayload::Dependencies {
                hash,
                language: ns.language,
                path: ns.path.clone(),
                dedicated_worker: ns.dedicated_worker,
                debouncing_settings: Default::default(),
            },
            windmill_queue::PushArgs::from(&args),
            &authed.username,
            &authed.email,
            permissioned_as,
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
            tag,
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

        // Store the job_id in deployment_metadata for this script deployment
        sqlx::query!(
            "INSERT INTO deployment_metadata (workspace_id, path, script_hash, job_id)
             VALUES ($1, $2, $3, $4)
             ON CONFLICT (workspace_id, script_hash) WHERE script_hash IS NOT NULL
             DO UPDATE SET job_id = EXCLUDED.job_id",
            w_id,
            ns.path,
            hash.0,
            job_id
        )
        .execute(&mut *new_tx)
        .await?;

        // The dependency job takes it from here, except for the path a rename left.
        let vacated =
            p_path_opt
                .filter(|old| *old != script_path)
                .map(|old| PostCommitDeploy::VacatedPath {
                    w_id: w_id.clone(),
                    obj: DeployedObject::Script {
                        hash: hash.clone(),
                        path: old,
                        parent_path: None,
                    },
                });
        Ok((
            hash,
            new_tx,
            vacated,
            moved_native_triggers,
            ci_test_warnings,
        ))
    } else {
        if codebase.is_none() {
            let db2 = db.clone();
            let w_id2 = w_id.clone();
            let authed2 = authed.clone();
            let permissioned_as2 = permissioned_as.clone();
            let script_path2 = script_path.clone();
            let parent_path = p_path_opt.clone();
            let deployment_message = ns.deployment_message.clone();
            let content = ns.content.clone();
            let language = ns.language.clone();
            let relock_args = skip_ci_tests.then(|| {
                sqlx::types::Json(HashMap::from([(
                    "skip_ci_tests".to_string(),
                    to_raw_value(&true),
                )]))
            });
            tokio::spawn(async move {
                tokio::time::sleep(windmill_dep_map::ci_tests::LOCKED_DEPLOY_RELOCK_DELAY).await;
                if let Err(e) = process_relative_imports(
                    &db2,
                    None,
                    relock_args.as_ref(),
                    &w_id2,
                    &script_path2,
                    parent_path,
                    deployment_message,
                    &content,
                    &Some(language),
                    &authed2.email,
                    &authed2.username,
                    &permissioned_as2,
                )
                .await
                {
                    tracing::error!(%e, "error processing relative imports");
                }
            });
        }

        // handle_deployment_metadata(
        //     &authed.email,
        //     &authed.username,
        //     &db,
        //     &w_id,
        //     DeployedObject::Script {
        //         hash: hash.clone(),
        //         path: script_path.clone(),
        //         parent_path: p_path_opt,
        //     },
        //     ns.deployment_message,
        //     false,
        // )
        // .await?;

        // A caller-supplied lock (CLI, git-sync) queues no dependency job, so this is the
        // only place a deploy of one can also queue the binary build. Pushed on the deploy's
        // own transaction: the build reads the script version back by hash, which an
        // independently pushed job could reach before this commit lands.
        let tx = match windmill_queue::binary_prebuild::binary_prebuild_job(
            &db,
            &script_path,
            hash,
            ns.language,
            lock.as_deref(),
        )
        .await?
        {
            Some(prebuild) => {
                let (job_id, new_tx) = windmill_queue::push(
                    &db,
                    PushIsolationLevel::Transaction(tx),
                    &w_id,
                    prebuild.payload,
                    windmill_queue::PushArgs { args: &prebuild.args, extra: None },
                    &authed.username,
                    &authed.email,
                    permissioned_as,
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
                    prebuild.tag,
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
                tracing::info!("pushed auto-build binary job {job_id} for {script_path}");
                new_tx
            }
            None => tx,
        };

        Ok((
            hash,
            tx,
            Some(PostCommitDeploy::Full {
                email: authed.email,
                created_by: authed.username,
                w_id,
                obj: DeployedObject::Script {
                    hash: hash.clone(),
                    path: script_path.clone(),
                    parent_path: p_path_opt.clone(),
                },
                deployment_message: ns.deployment_message,
                renamed_from: p_path_opt,
            }),
            moved_native_triggers,
            ci_test_warnings,
        ))
    }
}

pub async fn get_hub_script_by_path(
    Path(path): Path<StripPath>,
    Extension(db): Extension<DB>,
) -> Result<String> {
    windmill_common::scripts::get_hub_script_by_path(path, &HTTP_CLIENT, &db).await
}

pub async fn get_full_hub_script_by_path(
    Path(path): Path<StripPath>,
    Extension(db): Extension<DB>,
) -> JsonResult<HubScript> {
    Ok(Json(
        windmill_common::scripts::get_full_hub_script_by_path(path, &HTTP_CLIENT, Some(&db))
            .await?,
    ))
}

pub async fn pick_hub_script_by_path(
    Path(path): Path<StripPath>,
    Extension(db): Extension<DB>,
) -> impl IntoResponse {
    let path_str = path.to_path();

    // Extract version_id from path (format: {hub}/{version_id}/{summary})
    let version_id = path_str.split('/').nth(1).unwrap_or("");

    let hub_base_url = (**HUB_BASE_URL.load()).clone();

    // Determine which hub to use based on version_id
    // If version_id < PRIVATE_HUB_MIN_VERSION, use default hub
    let target_hub_url = if version_id
        .parse::<i32>()
        .is_ok_and(|v| v < windmill_common::PRIVATE_HUB_MIN_VERSION)
    {
        windmill_common::DEFAULT_HUB_BASE_URL
    } else {
        &hub_base_url
    };

    // Call the hub's pick endpoint: /scripts/{version_id}/pick
    let (status_code, headers, response) = query_elems_from_hub(
        &HTTP_CLIENT,
        &format!("{}/scripts/{}/pick", target_hub_url, version_id),
        None,
        &db,
    )
    .await?;

    Ok::<_, Error>((status_code, headers, response))
}

// Canonical: fields inlined rather than `#[serde(flatten)]` from
// `WithStarredInfoQuery` / `WithDraftQuery`. axum's `serde_urlencoded` extractor
// drops type info through flatten, so `?get_draft=true` arrives as a String and
// fails the inner bool deserializer. Inlining lets the bool adapter see it directly.
#[derive(Deserialize)]
struct GetScriptByPathQuery {
    with_starred_info: Option<bool>,
    #[serde(default)]
    get_draft: bool,
}

#[axum::debug_handler]
async fn get_script_by_path(
    authed: ApiAuthed,
    Extension(user_db): Extension<UserDB>,
    Extension(db): Extension<DB>,
    Path((w_id, path)): Path<(String, StripPath)>,
    Query(query): Query<GetScriptByPathQuery>,
) -> JsonResult<WithDraftOverlay> {
    let path = path.to_path();
    check_scopes(&authed, || format!("scripts:read:{}", path))?;
    let mut tx = user_db.begin(&authed).await?;

    let script_o = if query.with_starred_info.unwrap_or(false) {
        sqlx::query_as::<_, ScriptWithStarred<ScriptRunnableSettingsHandle>>(
            "SELECT s.*, favorite.path IS NOT NULL as starred,
                folder_labels(s.workspace_id, s.path) as inherited_labels
            FROM script s
            LEFT JOIN favorite
            ON favorite.favorite_kind = 'script'
                AND favorite.workspace_id = s.workspace_id
                AND favorite.path = s.path
                AND favorite.usr = $3
            WHERE s.path = $1
                AND s.workspace_id = $2
            ORDER BY s.created_at DESC LIMIT 1",
        )
        .bind(path)
        .bind(&w_id)
        .bind(&authed.username)
        .fetch_optional(&mut *tx)
        .await?
    } else {
        sqlx::query_as::<_, ScriptWithStarred<ScriptRunnableSettingsHandle>>(
            &format!(
                "SELECT {}, NULL as starred, folder_labels(workspace_id, path) as inherited_labels FROM script WHERE path = $1 AND workspace_id = $2 ORDER BY created_at DESC LIMIT 1",
                windmill_common::scripts::SCRIPT_COLUMNS,
            ),
        )
        .bind(path)
        .bind(&w_id)
        .fetch_optional(&mut *tx)
        .await?
    };
    tx.commit().await?;

    // Canonical: with no deployed row and `get_draft` set, fall back to the draft
    // table so editing a never-deployed draft works like a deployed reload.
    let deployed = match script_o {
        Some(script_o) => Some(
            windmill_common::scripts::prefetch_cached_script_with_starred(script_o, &db).await?,
        ),
        None => None,
    };
    let overlay = overlay_or_draft_only(
        &db,
        &w_id,
        &authed.email,
        UserDraftItemKind::Script,
        path,
        query.get_draft,
        deployed,
        || windmill_common::error::Error::NotFound(format!("Script not found at path {path}")),
    )
    .await?;

    Ok(Json(overlay))
}

async fn list_tokens(
    authed: ApiAuthed,
    Extension(db): Extension<DB>,
    Path((w_id, path)): Path<(String, StripPath)>,
) -> JsonResult<Vec<TruncatedTokenWithEmail>> {
    let path = path.to_path();
    check_scopes(&authed, || format!("scripts:read:{}", path))?;
    list_tokens_internal(&db, &w_id, &path, false).await
}

async fn get_script_history(
    authed: ApiAuthed,
    Extension(user_db): Extension<UserDB>,
    Path((w_id, path)): Path<(String, StripPath)>,
    Query(pagination): Query<Pagination>,
) -> JsonResult<Vec<ScriptHistory>> {
    let path = path.to_path();
    check_scopes(&authed, || format!("scripts:read:{}", path))?;
    // Unasked-for, this listing stays whole: the deployment-history panels, the restart
    // picker and the CLI all read it without paging. The diff picker asks for a page.
    let (per_page, offset) = paginate_optional(pagination);
    let mut tx = user_db.begin(&authed).await?;
    let query_result = sqlx::query!(
        "SELECT s.hash as hash, dm.deployment_msg as deployment_msg, s.created_at as created_at, s.created_by as created_by
        FROM script s LEFT JOIN deployment_metadata dm ON s.hash = dm.script_hash AND dm.workspace_id = s.workspace_id
        WHERE s.workspace_id = $1 AND s.path = $2
        ORDER by s.created_at DESC
        LIMIT $3 OFFSET $4",
        w_id,
        path,
        per_page,
        offset,
    )
    .fetch_all(&mut *tx)
    .await?;
    tx.commit().await?;

    let result: Vec<ScriptHistory> = query_result
        .into_iter()
        .map(|row| ScriptHistory {
            script_hash: ScriptHash(row.hash),
            deployment_msg: row.deployment_msg,
            created_at: Some(row.created_at),
            created_by: Some(row.created_by),
        })
        .collect();
    return Ok(Json(result));
}

async fn get_latest_version(
    authed: ApiAuthed,
    Extension(user_db): Extension<UserDB>,
    Path((w_id, path)): Path<(String, StripPath)>,
) -> JsonResult<Option<ScriptHistory>> {
    let path = path.to_path();
    check_scopes(&authed, || format!("scripts:read:{}", path))?;
    let mut tx = user_db.begin(&authed).await?;
    let row_o = sqlx::query!(
        "SELECT s.hash as hash, dm.deployment_msg as deployment_msg, s.created_at as created_at, s.created_by as created_by
        FROM script s LEFT JOIN deployment_metadata dm ON s.hash = dm.script_hash AND dm.workspace_id = s.workspace_id
        WHERE s.workspace_id = $1 AND s.path = $2
        ORDER by s.created_at DESC LIMIT 1",
        w_id,
        path,
    )
    .fetch_optional(&mut *tx)
    .await?;
    tx.commit().await?;

    if let Some(row) = row_o {
        let result = ScriptHistory {
            script_hash: ScriptHash(row.hash),
            deployment_msg: row.deployment_msg,
            created_at: Some(row.created_at),
            created_by: Some(row.created_by),
        };
        return Ok(Json(Some(result)));
    } else {
        return Ok(Json(None));
    }
}

async fn update_script_history(
    authed: ApiAuthed,
    Extension(user_db): Extension<UserDB>,
    Path((w_id, script_hash, script_path)): Path<(String, ScriptHash, StripPath)>,
    Json(script_history_update): Json<ScriptHistoryUpdate>,
) -> Result<()> {
    let script_path = script_path.to_path();
    check_scopes(&authed, || format!("scripts:write:{}", script_path))?;

    let mut tx = user_db.begin(&authed).await?;
    // `FOR UPDATE` makes row-level security apply the script's update policies, so only a
    // caller who can edit the script can change its history.
    let found = sqlx::query_scalar!(
        "SELECT 1 FROM script WHERE workspace_id = $1 AND hash = $2 AND path = $3 FOR UPDATE",
        &w_id,
        script_hash.0,
        script_path,
    )
    .fetch_optional(&mut *tx)
    .await?;
    if found.is_none() {
        return Err(Error::NotFound(format!(
            "Script {script_path} with hash {script_hash} not found"
        )));
    }

    sqlx::query!(
        "INSERT INTO deployment_metadata (workspace_id, path, script_hash, deployment_msg) VALUES ($1, $2, $3, $4) ON CONFLICT (workspace_id, script_hash) WHERE script_hash IS NOT NULL
         DO UPDATE SET deployment_msg = EXCLUDED.deployment_msg",
        w_id,
        script_path,
        script_hash.0,
        script_history_update.deployment_msg,
    )
    .fetch_optional(&mut *tx)
    .await?;
    tx.commit().await?;
    return Ok(());
}

async fn list_paths(
    authed: ApiAuthed,
    Extension(user_db): Extension<UserDB>,
    Path(w_id): Path<String>,
) -> JsonResult<Vec<String>> {
    let mut tx = user_db.begin(&authed).await?;

    let allowed = build_scope_path_predicate(&authed, "scripts", "read");
    let scripts = sqlx::query_scalar!(
        "SELECT distinct(path) FROM script WHERE  workspace_id = $1",
        w_id
    )
    .fetch_all(&mut *tx)
    .await?
    .into_iter()
    .filter(|p| allowed(p))
    .collect::<Vec<_>>();
    tx.commit().await?;

    Ok(Json(scripts))
}

#[derive(Deserialize)]
pub struct ToggleWorkspaceErrorHandler {
    #[cfg(feature = "enterprise")]
    pub muted: Option<bool>,
}

#[cfg(not(feature = "enterprise"))]
async fn toggle_workspace_error_handler(
    _authed: ApiAuthed,
    Extension(_user_db): Extension<UserDB>,
    Path((_w_id, _path)): Path<(String, StripPath)>,
    Json(_req): Json<ToggleWorkspaceErrorHandler>,
) -> Result<String> {
    return Err(Error::BadRequest(
        "Muting the error handler for certain script is only available in enterprise version"
            .to_string(),
    ));
}

#[cfg(feature = "enterprise")]
async fn toggle_workspace_error_handler(
    authed: ApiAuthed,
    Extension(user_db): Extension<UserDB>,
    Extension(db): Extension<DB>,
    Path((w_id, path)): Path<(String, StripPath)>,
    Json(req): Json<ToggleWorkspaceErrorHandler>,
) -> Result<String> {
    check_scopes(&authed, || format!("scripts:write:{}", path.to_path()))?;
    let mut tx = user_db.begin(&authed).await?;

    let error_handler_maybe: Option<String> = sqlx::query_scalar!(
        "SELECT error_handler->>'path' FROM workspace_settings WHERE workspace_id = $1",
        w_id
    )
    .fetch_optional(&mut *tx)
    .await?
    .unwrap_or(None);

    match error_handler_maybe {
        Some(_) => {
            let updated = sqlx::query_scalar!(
                "UPDATE script 
                SET ws_error_handler_muted = $3 
                WHERE ctid = (
                    SELECT ctid FROM script
                    WHERE path = $1 AND workspace_id = $2
                    ORDER BY created_at DESC
                    LIMIT 1
                )
",
                path.to_path(),
                w_id,
                req.muted,
            )
            .execute(&mut *tx)
            .await?;
            tx.commit().await?;

            // `ws_error_handler_muted` is part of the synced script metadata, so
            // the toggle is a deploy like any other edit of it. The hash is a
            // placeholder: git sync keys off the path and kind alone. The update
            // runs under RLS, so it can match nothing — deploy only what it
            // actually wrote.
            if updated.rows_affected() > 0 {
                handle_deployment_metadata(
                    &authed.email,
                    &authed.username,
                    &db,
                    &w_id,
                    DeployedObject::Script {
                        hash: ScriptHash(0),
                        path: path.to_path().to_string(),
                        parent_path: None,
                    },
                    Some(format!(
                        "Script '{}' {} the workspace error handler",
                        path.to_path(),
                        if req.muted.unwrap_or(false) {
                            "muted"
                        } else {
                            "unmuted"
                        }
                    )),
                    true,
                    None,
                )
                .await?;
            }

            Ok("".to_string())
        }
        None => {
            tx.commit().await?;
            Err(Error::BadRequest(
                "Workspace error handler needs to be defined".to_string(),
            ))
        }
    }
}

async fn get_tokened_raw_script_by_path(
    windmill_common::client_ip::ClientIp(client_ip): windmill_common::client_ip::ClientIp,
    Extension(user_db): Extension<UserDB>,
    Extension(db): Extension<DB>,
    Extension(cache): Extension<Arc<AuthCache>>,
    Path((w_id, token, path)): Path<(String, String, StripPath)>,
    Query(query): Query<RawScriptByPathQuery>,
) -> Result<StringWithLength> {
    let authed = cache
        .get_authed(Some(w_id.clone()), &token, client_ip)
        .await
        .ok_or_else(|| Error::NotAuthorized("Invalid token".to_string()))?;
    return raw_script_by_path(
        authed,
        Extension(user_db),
        Extension(db),
        Path((w_id, path)),
        Query(query),
    )
    .await;
}

async fn get_empty_ts_script_by_path() -> String {
    return String::new();
}

#[derive(Deserialize)]
struct RawScriptByPathQuery {
    // used to make cache immutable with respect to importer
    cache_key: Option<String>,
    // used specifically for python to cache folders on import success to avoid extra db calls on package fetch
    cache_folders: Option<bool>,
    // If provided, load content from raw_script_temp table using this hash instead of deployed script.
    // Used by CLI lock generation to resolve imports from not-yet-deployed scripts.
    temp_script_hash: Option<String>,
}

struct StringWithLength(String);

impl IntoResponse for StringWithLength {
    fn into_response(self) -> axum::response::Response {
        let len = self.0.len();
        ([(header::CONTENT_LENGTH, len.to_string())], self.0).into_response()
    }
}

async fn raw_script_by_path(
    authed: ApiAuthed,
    Extension(user_db): Extension<UserDB>,
    Extension(db): Extension<DB>,
    Path((w_id, path)): Path<(String, StripPath)>,
    Query(query): Query<RawScriptByPathQuery>,
) -> Result<StringWithLength> {
    if *DEBUG_RAW_SCRIPT_ENDPOINTS {
        tracing::warn!("Raw script by path request: {}", path.to_path());
    }
    let r = raw_script_by_path_internal(path, user_db, db, authed, w_id, false, query).await?;
    Ok(StringWithLength(r))
}

async fn raw_script_by_path_unpinned(
    authed: ApiAuthed,
    Extension(user_db): Extension<UserDB>,
    Extension(db): Extension<DB>,
    Path((w_id, path)): Path<(String, StripPath)>,
    Query(query): Query<RawScriptByPathQuery>,
) -> Result<StringWithLength> {
    let r = raw_script_by_path_internal(path, user_db, db, authed, w_id, true, query).await?;
    Ok(StringWithLength(r))
}

lazy_static::lazy_static! {
    static ref DEBUG_RAW_SCRIPT_ENDPOINTS: bool =
        std::env::var("DEBUG_RAW_SCRIPT_ENDPOINTS").is_ok();

    /// Fallback freshness window (seconds) for [`RAW_SCRIPT_LATEST_HASH_CACHE`].
    /// Primary invalidation is event-driven: deploying a script writes a
    /// `notify_runnable_version_change` row, and the server's polling-events handler
    /// evicts the entry across all replicas (see `main.rs`). This TTL only bounds
    /// staleness if that event is missed. Defaults to 60s (matches
    /// `DEPLOYED_SCRIPT_HASH_CACHE`). Override with `RAW_SCRIPT_CACHE_TTL_SECONDS`.
    static ref RAW_SCRIPT_CACHE_TTL_S: i64 = std::env::var("RAW_SCRIPT_CACHE_TTL_SECONDS")
        .ok()
        .and_then(|s| s.parse::<i64>().ok())
        .filter(|s| *s >= 0)
        .unwrap_or(60);
}

lazy_static::lazy_static! {
    // Imported-script content, keyed by
    // `{ws}:{path}:{importer_cache_key}[:unpinned]:{latest_hash}`. Including the
    // imported script's own latest hash makes each entry immutable, so no
    // per-entry TTL is needed; staleness is bounded by RAW_SCRIPT_LATEST_HASH_CACHE.
    pub static ref RAW_SCRIPT_CACHE: Cache<String, String> = Cache::new(1000);
    // `{ws}:{path}` (bare path) -> (latest non-archived hash, unix_ts cached).
    // Resolving the imported script's own hash and keying content by it is what
    // fixes relative-import staleness for deployed scripts, whose importer hash
    // never moves (see #6769). Evicted on deploy by the `notify_runnable_version_change`
    // handler in main.rs (cross-replica, within a poll interval); RAW_SCRIPT_CACHE_TTL_S
    // is a fallback bound.
    pub static ref RAW_SCRIPT_LATEST_HASH_CACHE: Cache<String, (i64, i64)> = Cache::new(1000);
    pub static ref CACHE_FOLDERS_PATH: Cache<String, i64> = Cache::new(1000);

}

/// Records a [`RAW_SCRIPT_CACHE`] lookup outcome (`hit` / `expired` / `miss`) to
/// the `raw_script_cache_total` counter when the prometheus feature is enabled.
#[cfg(feature = "prometheus")]
fn record_raw_script_cache(result: &str) {
    if let Some(c) = RAW_SCRIPT_CACHE_METRIC.as_ref() {
        c.with_label_values(&[result]).inc();
    }
}

#[cfg(not(feature = "prometheus"))]
fn record_raw_script_cache(_result: &str) {}

#[cfg(feature = "prometheus")]
lazy_static::lazy_static! {
    /// Raw relative-import cache lookups, labeled by `result` (hit/expired/miss).
    static ref RAW_SCRIPT_CACHE_METRIC: Option<prometheus::IntCounterVec> =
        if windmill_common::METRICS_ENABLED.load(std::sync::atomic::Ordering::Relaxed) {
            Some(prometheus::register_int_counter_vec!(
                "raw_script_cache_total",
                "Raw script relative-import cache lookups by result (hit/expired/miss)",
                &["result"]
            ).unwrap())
        } else {
            None
        };
}

async fn raw_script_by_path_internal(
    path: StripPath,
    user_db: UserDB,
    db: DB,
    authed: ApiAuthed,
    w_id: String,
    unpin: bool,
    query: RawScriptByPathQuery,
) -> Result<String> {
    let path = path.to_path();
    check_scopes(&authed, || format!("scripts:read:{}", path))?;

    // If temp_script_hash is provided, try loading from temp storage first.
    // This is used by CLI lock generation to resolve imports from not-yet-deployed scripts.
    // Falls back to the normal deployed script lookup if not found in temp storage.
    if let Some(hash) = query.temp_script_hash {
        if let Ok(content) = windmill_common::cache::raw_script_temp::load(hash, &db).await {
            return Ok(content);
        }
    }

    // Validate + strip the language extension up front so cache keys use the bare
    // script path. This matches the `notify_runnable_version_change` event payload
    // (which carries the bare path), so a deploy can evict RAW_SCRIPT_LATEST_HASH_CACHE
    // by key from the polling-events handler in the server binary.
    if !path.ends_with(".py")
        && !path.ends_with(".ts")
        && !path.ends_with(".go")
        && !path.ends_with(".sh")
        && !path.ends_with(".r")
    {
        return Err(Error::BadRequest(format!(
            "Path must ends with a .py, .ts, .go, .sh or .r extension: {}",
            path
        )));
    }
    let path = path
        .trim_end_matches(".py")
        .trim_end_matches(".bun.ts")
        .trim_end_matches(".deno.ts")
        .trim_end_matches(".ts")
        .trim_end_matches(".go")
        .trim_end_matches(".sh")
        .trim_end_matches(".r");

    // Content cache is keyed by the IMPORTED script's own latest hash, not by the
    // importer's runnable hash (`query.cache_key`). The importer hash never moves
    // when only an imported script's content changes (relock is in-place — see
    // #6769), so keying solely on it served stale content indefinitely. The
    // importer + unpin dimensions are kept to preserve per-runnable authorization
    // scoping (a content-cache hit skips the authed RLS query, so an entry must
    // stay scoped to the runnable that fetched it); the imported latest hash is
    // appended for content correctness.
    let cache_path_base = query
        .cache_key
        .as_ref()
        .map(|x| format!("{w_id}:{path}:{x}{}", if unpin { ":unpinned" } else { "" }));

    // Resolve the imported script's latest hash from RAW_SCRIPT_LATEST_HASH_CACHE
    // (keyed by the bare path so the deploy event can evict it). A fresh entry
    // serves from the immutable content cache with no DB hit; a stale/absent entry
    // falls through to the query below, which refreshes both caches.
    let hash_cache_key = format!("{w_id}:{path}");
    let (fresh_hash, had_stale_hash) = match RAW_SCRIPT_LATEST_HASH_CACHE.get(&hash_cache_key) {
        Some((hash, cached_at))
            if chrono::Utc::now().timestamp() - cached_at <= *RAW_SCRIPT_CACHE_TTL_S =>
        {
            (Some(hash), false)
        }
        Some(_) => (None, true),
        None => (None, false),
    };

    if let (Some(base), Some(latest_hash)) = (cache_path_base.as_ref(), fresh_hash) {
        let content_key = format!("{base}:{latest_hash}");
        if let Some(cached_content) = RAW_SCRIPT_CACHE.get(&content_key) {
            if *DEBUG_RAW_SCRIPT_ENDPOINTS {
                tracing::warn!("Raw script by path request: {path} (cached, key={content_key})");
            }
            record_raw_script_cache("hit");
            return Ok(cached_content);
        }
    }
    if cache_path_base.is_some() {
        record_raw_script_cache(if had_stale_hash { "expired" } else { "miss" });
    }

    if *DEBUG_RAW_SCRIPT_ENDPOINTS {
        tracing::warn!("Raw script by path request: {} (not cached)", path);
    }

    // folder cache is only useful for python given it needs to recuse over all intermediate folders to find the package.
    // When a script exists in a folder, we can cache the fact that the folder exists to avoid extra db calls.
    let mut split_path = path.split("/").collect::<Vec<&str>>();
    let folder_path = if query.cache_folders.is_some() && split_path.len() > 2 {
        Some(format!("{w_id}:{path}/"))
    } else {
        None
    };

    let has_folder_cache = folder_path.is_some();
    if let Some(cache_folders) = folder_path {
        let cached_content = CACHE_FOLDERS_PATH.get(&cache_folders);
        if let Some(cached_ts) = cached_content {
            if cached_ts >= chrono::Utc::now().timestamp() - 300 {
                // 5 minutes
                if *DEBUG_RAW_SCRIPT_ENDPOINTS {
                    tracing::warn!("Raw script by path request: {} (cached folders)", path);
                }
                return Ok("WINDMILL_IS_FOLDER".to_string());
            } else {
                if *DEBUG_RAW_SCRIPT_ENDPOINTS {
                    tracing::warn!(
                        "Raw script by path request: {} (cached folders expired)",
                        path
                    );
                }
            }
        }
    }

    let mut tx = user_db.begin(&authed).await?;

    // Fetch the latest non-archived row's hash AND content in one query: the hash
    // keys the (immutable) content cache and refreshes RAW_SCRIPT_LATEST_HASH_CACHE.
    let row_o = sqlx::query!(
        "SELECT hash, content FROM script WHERE path = $1 AND workspace_id = $2 AND archived = false ORDER BY created_at DESC LIMIT 1",
        path,
        w_id
    )
    .fetch_optional(&mut *tx)
    .warn_after_seconds(5)
    .await?;
    tx.commit().await?;
    let (db_hash, content_o) = match row_o {
        Some(r) => (Some(r.hash), Some(r.content)),
        None => (None, None),
    };
    if *DEBUG_RAW_SCRIPT_ENDPOINTS {
        tracing::warn!(
            "Raw script by path request: {} (content: {:?})",
            path,
            content_o
        );
    }

    if content_o.is_none() {
        let exists = sqlx::query_scalar!(
            "SELECT EXISTS(SELECT 1 FROM script WHERE path = $1 AND workspace_id = $2 AND archived = false ORDER BY created_at DESC LIMIT 1)",
            path,
            w_id
        )
        .fetch_one(&db)
        .warn_after_seconds(5)
        .await?
        .unwrap_or(false);

        if exists {
            return Err(Error::NotFound(format!(
                "Script {path} exists but {} does not have permissions to access it",
                authed.username
            )));
        } else {
            if *DEBUG_RAW_SCRIPT_ENDPOINTS {
                let other_script_o = sqlx::query_scalar!(
                    "SELECT path FROM script WHERE workspace_id = $1 AND archived = false",
                    w_id
                )
                .fetch_all(&db)
                .await?;
                let other_script_archived = sqlx::query_scalar!(
                    "SELECT distinct(path) FROM script WHERE workspace_id = $1 AND archived = true",
                    w_id
                )
                .fetch_all(&db)
                .await?;
                tracing::warn!(
                    "Script {path} does not exist in workspace {w_id} but these paths do, non-archived: {:?} | archived: {:?}",
                    other_script_o.join(", "),
                    other_script_archived.join(", ")
                )
            }
        }
    }

    let content = not_found_if_none(content_o, "Script", path)?;

    let content = if unpin {
        let parse = windmill_parse_helper::ts_remove_pinned_imports(
            &windmill_parse_helper::ParseCtx::new(&w_id, path),
            &content,
        );
        parse.await?
    } else {
        content
    };

    if has_folder_cache {
        while split_path.len() >= 2 {
            split_path.pop();
            let npath = split_path.join("/");
            CACHE_FOLDERS_PATH.insert(format!("{w_id}:{npath}/"), chrono::Utc::now().timestamp());
        }
    }

    // content_o was Some, so db_hash is Some too (same row). Refresh the latest-hash
    // cache and store the content under the hash-qualified key.
    if let Some(db_hash) = db_hash {
        RAW_SCRIPT_LATEST_HASH_CACHE
            .insert(hash_cache_key, (db_hash, chrono::Utc::now().timestamp()));
        if let Some(base) = cache_path_base {
            RAW_SCRIPT_CACHE.insert(format!("{base}:{db_hash}"), content.clone());
        }
    }
    if *DEBUG_RAW_SCRIPT_ENDPOINTS {
        tracing::warn!("Raw script by path request: {} (content response)", path);
    }
    Ok(content)
}

async fn exists_script_by_path(
    authed: ApiAuthed,
    Extension(db): Extension<DB>,
    Path((w_id, path)): Path<(String, StripPath)>,
) -> JsonResult<bool> {
    let path = path.to_path();
    check_scopes(&authed, || format!("scripts:read:{}", path))?;

    let exists = sqlx::query_scalar!(
        "SELECT EXISTS(SELECT 1 FROM script WHERE path = $1 AND workspace_id = $2 AND archived = false ORDER BY created_at DESC LIMIT 1)",
        path,
        w_id
    )
    .fetch_one(&db)
    .await?
    .unwrap_or(false);

    Ok(Json(exists))
}

async fn get_script_by_hash_internal<'c>(
    db: &mut Transaction<'c, Postgres>,
    workspace_id: &str,
    hash: &ScriptHash,
    with_starred_info_for_username: Option<&str>,
) -> Result<ScriptWithStarred<ScriptRunnableSettingsHandle>> {
    let script_o = if let Some(username) = with_starred_info_for_username {
        sqlx::query_as::<_, ScriptWithStarred<ScriptRunnableSettingsHandle>>(
            "SELECT s.*, favorite.path IS NOT NULL as starred,
                folder_labels(s.workspace_id, s.path) as inherited_labels
            FROM script s
            LEFT JOIN favorite
            ON favorite.favorite_kind = 'script'
                AND favorite.workspace_id = s.workspace_id
                AND favorite.path = s.path
                AND favorite.usr = $1
            WHERE s.hash = $2 AND s.workspace_id = $3",
        )
        .bind(&username)
        .bind(hash)
        .bind(workspace_id)
        .fetch_optional(&mut **db)
        .await?
    } else {
        sqlx::query_as::<_, ScriptWithStarred<ScriptRunnableSettingsHandle>>(&format!(
            "SELECT {}, NULL as starred, folder_labels(workspace_id, path) as inherited_labels FROM script WHERE hash = $1 AND workspace_id = $2",
            windmill_common::scripts::SCRIPT_COLUMNS,
        ))
        .bind(hash)
        .bind(workspace_id)
        .fetch_optional(&mut **db)
        .await?
    };

    let script = not_found_if_none(script_o, "Script", hash.to_string())?;
    Ok(script)
}

#[derive(Deserialize)]
struct GetScriptByHashQuery {
    authed: Option<bool>,
}
async fn get_script_by_hash(
    Extension(db): Extension<DB>,
    Extension(user_db): Extension<UserDB>,
    Path((w_id, hash)): Path<(String, ScriptHash)>,
    Query(query): Query<WithStarredInfoQuery>,
    Query(query_auth): Query<GetScriptByHashQuery>,
    Extension(authed): Extension<ApiAuthed>,
) -> JsonResult<ScriptWithStarred<ScriptRunnableSettingsInline>> {
    let mut tx = if query_auth.authed.is_some_and(|x| x) {
        user_db.begin(&authed).await?
    } else {
        db.begin().await?
    };
    let r = get_script_by_hash_internal(
        &mut tx,
        &w_id,
        &hash,
        query.with_starred_info.and_then(|x| {
            if x {
                Some(authed.username.as_str())
            } else {
                None
            }
        }),
    )
    .await?;

    check_scopes(&authed, || format!("scripts:read:{}", &r.script.path))?;

    tx.commit().await?;

    Ok(Json(
        windmill_common::scripts::prefetch_cached_script_with_starred(r, &db).await?,
    ))
}

async fn raw_script_by_hash(
    Extension(db): Extension<DB>,
    Extension(authed): Extension<ApiAuthed>,
    Path((w_id, hash_str)): Path<(String, String)>,
) -> Result<String> {
    let mut tx = db.begin().await?;
    let hash = ScriptHash(to_i64(hash_str.strip_suffix(".ts").ok_or_else(|| {
        Error::BadRequest("Raw script path must end with .ts".to_string())
    })?)?);
    let r = get_script_by_hash_internal(&mut tx, &w_id, &hash, None).await?;
    tx.commit().await?;

    check_scopes(&authed, || format!("scripts:read:{}", &r.script.path))?;

    Ok(r.script.content)
}

#[derive(Serialize)]
struct DeploymentStatus {
    lock: Option<String>,
    lock_error_logs: Option<String>,
    job_id: Option<sqlx::types::Uuid>,
}
async fn get_deployment_status(
    Extension(db): Extension<DB>,
    Path((w_id, hash)): Path<(String, ScriptHash)>,
    Extension(authed): Extension<ApiAuthed>,
) -> JsonResult<DeploymentStatus> {
    let mut tx = db.begin().await?;
    let status_o = sqlx::query!(
        "SELECT s.path, s.lock, s.lock_error_logs, dm.job_id
         FROM script s
         LEFT JOIN deployment_metadata dm ON s.hash = dm.script_hash AND s.workspace_id = dm.workspace_id
         WHERE s.hash = $1 AND s.workspace_id = $2",
        hash.0,
        w_id,
    )
    .fetch_optional(&mut *tx)
    .await?;

    let status = not_found_if_none(status_o, "DeploymentStatus", hash.to_string())?;
    check_scopes(&authed, || format!("scripts:read:{}", status.path))?;

    let deployment_status = DeploymentStatus {
        lock: status.lock,
        lock_error_logs: status.lock_error_logs,
        job_id: status.job_id,
    };

    tx.commit().await?;
    Ok(Json(deployment_status))
}

async fn archive_script_by_path(
    authed: ApiAuthed,
    Extension(webhook): Extension<WebhookShared>,
    Extension(user_db): Extension<UserDB>,
    Extension(db): Extension<DB>,
    Path((w_id, path)): Path<(String, StripPath)>,
) -> Result<()> {
    windmill_common::workspaces::check_role_can_code(&db, &w_id, &authed, "archive scripts")
        .await?;
    let path = path.to_path();
    check_scopes(&authed, || format!("scripts:write:{}", path))?;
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

    require_owner_of_path(&authed, path)?;

    let hash = sqlx::query_scalar!(
        "UPDATE script SET archived = true WHERE path = $1 AND workspace_id = $2 RETURNING hash",
        path,
        &w_id
    )
    // In the SAME transaction as the cleanup below, as the by-hash routes are:
    // committed on its own, a cleanup that then fails leaves dbt state at a path
    // no live version occupies, for whatever is created there next to defer
    // through.
    .fetch_optional(&mut *tx)
    .await
    .map_err(|e| Error::internal_err(format!("archiving script in {w_id}: {e:#}")))?;
    let hash = not_found_if_none(hash, "Script", path)?;

    clear_static_asset_usage(&mut *tx, &w_id, path, AssetUsageKind::Script).await?;
    // The graph stays: the pinned read resolves versions through a CTE that
    // already skips archived rows, so it stops answering for current relations
    // either way, while deleting it would empty the Models panel of every
    // completed run of the project. The saved run and environment state do go —
    // nothing may resume a script that is no longer live, and nothing may defer
    // through what it last built.
    windmill_common::dbt_manifest::clear_dbt_script_state(&mut tx, &w_id, path).await?;
    // Pipeline event hygiene: an archived script must not be triggered by
    // anything. Wipe declared `// on ...` edges (asset-event subscribers
    // look these up).
    clear_script_triggers(&mut *tx, &w_id, path, AssetUsageKind::Script).await?;
    clear_macro_registry(&mut *tx, &authed, &w_id, path).await?;

    audit_log(
        &mut *tx,
        &authed,
        "scripts.archive",
        ActionKind::Delete,
        &w_id,
        Some(&ScriptHash(hash).to_string()),
        Some([("workspace", w_id.as_str())].into()),
    )
    .await?;

    ScopedDependencyMap::clear_map_for_item(path, &w_id, "script", tx, &None)
        .await
        .commit()
        .await?;

    handle_deployment_metadata(
        &authed.email,
        &authed.username,
        &db,
        &w_id,
        DeployedObject::Script {
            hash: ScriptHash(0), // dummy hash as it will not get inserted in db
            path: path.to_string(),
            parent_path: Some(path.to_string()),
        },
        Some(format!("Script '{}' archived", path)),
        true,
        None,
    )
    .await?;

    webhook.send_message(
        w_id.clone(),
        WebhookMessage::DeleteScript { workspace: w_id, hash: hash.to_string() },
    );

    Ok(())
}

async fn archive_script_by_hash(
    authed: ApiAuthed,
    Extension(user_db): Extension<UserDB>,
    Extension(db): Extension<DB>,
    Extension(webhook): Extension<WebhookShared>,
    Path((w_id, hash)): Path<(String, ScriptHash)>,
) -> JsonResult<Script<ScriptRunnableSettingsInline>> {
    windmill_common::workspaces::check_role_can_code(&db, &w_id, &authed, "archive scripts")
        .await?;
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

    let script = sqlx::query_as::<_, Script<ScriptRunnableSettingsHandle>>(
        "UPDATE script SET archived = true WHERE hash = $1 AND workspace_id = $2 RETURNING *",
    )
    .bind(&hash.0)
    .bind(&w_id)
    .fetch_optional(&mut *tx)
    .await
    .map_err(|e| Error::internal_err(format!("archiving script in {w_id}: {e:#}")))?;
    let script = not_found_if_none(script, "Script", hash.to_string())?;

    check_scopes(&authed, || format!("scripts:write:{}", &script.path))?;
    clear_static_asset_usage_by_script_hash(&mut *tx, &w_id, hash).await?;
    // The version's graph stays: its finished runs still render from it, and
    // the live-version CTE already skips archived rows. Deletion clears it.
    windmill_common::dbt_manifest::clear_dbt_script_state_if_path_retired(
        &mut tx,
        &w_id,
        &script.path,
    )
    .await?;
    // Pipeline event hygiene: archived scripts must not be triggered by
    // anything. Wipe declared `// on ...` edges.
    clear_script_triggers(&mut *tx, &w_id, &script.path, AssetUsageKind::Script).await?;
    clear_macro_registry(&mut *tx, &authed, &w_id, &script.path).await?;

    audit_log(
        &mut *tx,
        &authed,
        "scripts.archive",
        ActionKind::Delete,
        &w_id,
        Some(&hash.to_string()),
        Some([("workspace", w_id.as_str())].into()),
    )
    .await?;

    ScopedDependencyMap::clear_map_for_item(&script.path, &w_id, "script", tx, &None)
        .await
        .commit()
        .await?;

    webhook.send_message(
        w_id.clone(),
        WebhookMessage::DeleteScript { workspace: w_id, hash: hash.to_string() },
    );

    Ok(Json(
        windmill_common::scripts::prefetch_cached_script(script, &db).await?,
    ))
}

async fn delete_script_by_hash(
    authed: ApiAuthed,
    Extension(user_db): Extension<UserDB>,
    Extension(webhook): Extension<WebhookShared>,
    Extension(db): Extension<DB>,
    Path((w_id, hash)): Path<(String, ScriptHash)>,
) -> JsonResult<Script<ScriptRunnableSettingsInline>> {
    require_admin(authed.is_admin, &authed.username)?;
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
    let script = sqlx::query_as::<_, Script<ScriptRunnableSettingsHandle>>(
        "UPDATE script SET content = '', archived = true, deleted = true, lock = '', schema = null WHERE hash = $1 AND \
         workspace_id = $2 RETURNING *",
    )
    .bind(&hash.0)
    .bind(&w_id)
    // In the SAME transaction as the cleanup below, as `archive_script_by_hash`
    // already does. Committed on its own, it opens a window where the path has
    // no live version and a concurrent deploy can take it — and the retirement
    // guard below then finds that new script live, keeps the old project's dbt
    // state, and leaves the replacement able to defer through its manifest.
    .fetch_optional(&mut *tx)
    .await
    .map_err(|e| Error::internal_err(format!("deleting script by hash {w_id}: {e:#}")))?;
    let script = not_found_if_none(script, "Script", hash.to_string())?;

    check_scopes(&authed, || format!("scripts:write:{}", &script.path))?;

    // Graph before assets, the order both publishers take them in — the reverse
    // deadlocks against a job that clears its own graph and then rewrites the
    // path's `asset` rows. A clear is needed at all because this route only
    // soft-deletes the `script` row, so nothing cascades.
    windmill_common::dbt_manifest::clear_dbt_manifest_version(&mut tx, &w_id, &script.path, hash.0)
        .await?;
    clear_static_asset_usage_by_script_hash(&mut *tx, &w_id, hash).await?;
    windmill_common::dbt_manifest::clear_dbt_script_state_if_path_retired(
        &mut tx,
        &w_id,
        &script.path,
    )
    .await?;
    // Pipeline event hygiene: a deleted script must not be triggered by
    // anything. Wipe declared `// on ...` edges. Idempotent — safe even if
    // the script was never a pipeline member.
    clear_script_triggers(&mut *tx, &w_id, &script.path, AssetUsageKind::Script).await?;
    clear_macro_registry(&mut *tx, &authed, &w_id, &script.path).await?;
    let deleted = DeletedScriptVersions::new(&w_id, [(script.path.clone(), hash.0)]);
    deleted.notify(&mut *tx).await?;

    audit_log(
        &mut *tx,
        &authed,
        "scripts.delete",
        ActionKind::Delete,
        &w_id,
        Some(&hash.to_string()),
        Some([("workspace", w_id.as_str())].into()),
    )
    .await?;
    tx.commit().await?;
    evict_deleted_script_versions(deleted);

    webhook.send_message(
        w_id.clone(),
        WebhookMessage::DeleteScript { workspace: w_id, hash: hash.to_string() },
    );

    Ok(Json(
        windmill_common::scripts::prefetch_cached_script(script, &db).await?,
    ))
}

#[derive(Deserialize)]
struct DeleteScriptQuery {
    keep_captures: Option<bool>,
}

async fn delete_script_by_path(
    authed: ApiAuthed,
    Extension(user_db): Extension<UserDB>,
    Extension(webhook): Extension<WebhookShared>,
    Extension(db): Extension<DB>,
    Path((w_id, path)): Path<(String, StripPath)>,
    Query(query): Query<DeleteScriptQuery>,
) -> JsonResult<String> {
    let path = path.to_path();

    check_scopes(&authed, || format!("scripts:write:{}", path))?;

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

    require_admin(authed.is_admin, &authed.username)?;

    // Capture all script versions and drafts for trashbin before deleting
    let trash_scripts: Vec<serde_json::Value> = sqlx::query_scalar(
        "SELECT to_jsonb(t) FROM script t WHERE path = $1 AND workspace_id = $2",
    )
    .bind(path)
    .bind(&w_id)
    .fetch_all(&mut *tx)
    .await?;

    let trash_drafts: Vec<serde_json::Value> = sqlx::query_scalar(
        "SELECT to_jsonb(t) FROM draft t WHERE path = $1 AND workspace_id = $2 AND typ = 'script'",
    )
    .bind(path)
    .bind(&w_id)
    .fetch_all(&mut *tx)
    .await?;

    let deleted_hashes = sqlx::query_scalar!(
        "DELETE FROM script WHERE path = $1 AND workspace_id = $2 RETURNING hash",
        path,
        w_id
    )
    .fetch_all(&mut *tx)
    .await
    .map_err(|e| Error::internal_err(format!("deleting script by path {w_id}: {e:#}")))?;
    if deleted_hashes.is_empty() {
        return Err(Error::NotFound(format!(
            "script {path} not found in {w_id}"
        )));
    }
    let script = path.to_string();
    let deleted = DeletedScriptVersions::new(
        &w_id,
        deleted_hashes.into_iter().map(|h| (script.clone(), h)),
    );

    // After the DELETE, never before: every dbt writer locks the `script` row
    // first, so taking a sidecar ahead of it deadlocks one of the pair. The
    // VERSIONED graph needs no clear at all, cascading off `script`; the saved
    // run and environment state do, being keyed by path alone and so inherited
    // by whatever is created here next, and so do the editor's own graphs, whose NULL
    // `script_hash` satisfies that foreign key without riding its cascade.
    windmill_common::dbt_manifest::clear_dbt_script_state(&mut tx, &w_id, path).await?;
    windmill_common::dbt_manifest::clear_dbt_editor_graphs(&mut tx, &w_id, path).await?;

    if !trash_scripts.is_empty() {
        let mut trash_data = serde_json::json!({"scripts": trash_scripts});
        if !trash_drafts.is_empty() {
            trash_data["drafts"] = serde_json::Value::Array(trash_drafts);
        }
        windmill_common::trashbin::move_to_trash(
            &mut *tx,
            &w_id,
            "script",
            path,
            trash_data,
            &authed.username,
        )
        .await?;
    }

    sqlx::query!(
        "DELETE FROM draft WHERE path = $1 AND workspace_id = $2 AND typ = 'script'",
        path,
        w_id
    )
    .execute(&mut *tx)
    .await?;

    // Pipeline event hygiene: a deleted script must not be triggered by
    // anything. Wipe declared `// on ...` edges. Idempotent — safe even if
    // the script was never a pipeline member.
    clear_script_triggers(&mut *tx, &w_id, path, AssetUsageKind::Script).await?;
    clear_macro_registry(&mut *tx, &authed, &w_id, path).await?;
    deleted.notify(&mut *tx).await?;

    if !query.keep_captures.unwrap_or(false) {
        sqlx::query!(
            "DELETE FROM capture_config WHERE path = $1 AND workspace_id = $2 AND is_flow IS FALSE",
            path,
            w_id
        )
        .execute(&mut *tx)
        .await?;

        sqlx::query!(
            "DELETE FROM capture WHERE path = $1 AND workspace_id = $2 AND is_flow IS FALSE",
            path,
            w_id
        )
        .execute(&mut *tx)
        .await?;
    }

    audit_log(
        &mut *tx,
        &authed,
        "scripts.delete",
        ActionKind::Delete,
        &w_id,
        Some(&path),
        Some([("workspace", w_id.as_str())].into()),
    )
    .await?;
    tx.commit().await?;
    evict_deleted_script_versions(deleted);

    handle_deployment_metadata(
        &authed.email,
        &authed.username,
        &db,
        &w_id,
        DeployedObject::Script {
            hash: ScriptHash(0), // Temporary value as it will get removed right after
            path: path.to_string(),
            parent_path: Some(path.to_string()),
        },
        Some(format!("Script '{}' deleted", path)),
        true,
        None,
    )
    .await?;

    sqlx::query!(
        "DELETE FROM deployment_metadata WHERE path = $1 AND workspace_id = $2 AND script_hash IS NOT NULL",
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
        w_id.clone(),
        WebhookMessage::DeleteScriptPath { workspace: w_id, path: path.to_owned() },
    );

    Ok(Json(script))
}

async fn delete_scripts_bulk(
    authed: ApiAuthed,
    Extension(webhook): Extension<WebhookShared>,
    Extension(db): Extension<DB>,
    Path(w_id): Path<String>,
    Json(request): Json<BulkDeleteRequest>,
) -> JsonResult<Vec<String>> {
    for path in &request.paths {
        check_scopes(&authed, || format!("scripts:write:{}", path))?;
    }

    require_admin(authed.is_admin, &authed.username)?;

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

    let mut tx = db.begin().await?;

    // Capture scripts for trashbin per path before bulk delete
    for path in &request.paths {
        let trash_scripts: Vec<serde_json::Value> = sqlx::query_scalar(
            "SELECT to_jsonb(t) FROM script t WHERE path = $1 AND workspace_id = $2",
        )
        .bind(path)
        .bind(&w_id)
        .fetch_all(&mut *tx)
        .await?;

        if !trash_scripts.is_empty() {
            let trash_data = serde_json::json!({"scripts": trash_scripts});
            windmill_common::trashbin::move_to_trash(
                &mut *tx,
                &w_id,
                "script",
                path,
                trash_data,
                &authed.username,
            )
            .await?;
        }
    }

    let deleted = DeletedScriptVersions::new(
        &w_id,
        sqlx::query!(
            "DELETE FROM script WHERE workspace_id = $1 AND path = ANY($2) RETURNING path, hash",
            w_id,
            &request.paths
        )
        .fetch_all(&mut *tx)
        .await
        .map_err(|e| Error::internal_err(format!("deleting scripts in bulk {w_id}: {e:#}")))?
        .into_iter()
        .map(|r| (r.path, r.hash)),
    );
    deleted.notify(&mut *tx).await?;
    let deleted_paths = deleted.paths.clone();

    // Same reason as the single-path delete, over every requested path rather
    // than the deleted ones: a path that had no script left can still hold state.
    for p in &request.paths {
        windmill_common::dbt_manifest::clear_dbt_script_state(&mut tx, &w_id, p).await?;
        windmill_common::dbt_manifest::clear_dbt_editor_graphs(&mut tx, &w_id, p).await?;
    }

    sqlx::query!(
        "DELETE FROM draft WHERE workspace_id = $1 AND path = ANY($2) AND typ = 'script'",
        w_id,
        &deleted_paths
    )
    .execute(&mut *tx)
    .await?;

    sqlx::query!(
        "DELETE FROM capture_config WHERE workspace_id = $1 AND path = ANY($2) AND is_flow IS FALSE",
        w_id,
        &deleted_paths
    )
    .execute(&mut *tx)
    .await?;

    sqlx::query!(
        "DELETE FROM capture WHERE workspace_id = $1 AND path = ANY($2) AND is_flow IS FALSE",
        w_id,
        &deleted_paths
    )
    .execute(&mut *tx)
    .await?;

    for path in &deleted_paths {
        clear_macro_registry(&mut *tx, &authed, &w_id, path).await?;
    }

    audit_log(
        &mut *tx,
        &authed,
        "scripts.delete_bulk",
        ActionKind::Delete,
        &w_id,
        Some(&deleted_paths.join(", ")),
        Some([("workspace", w_id.as_str())].into()),
    )
    .await?;

    tx.commit().await?;
    evict_deleted_script_versions(deleted);

    try_join_all(deleted_paths.iter().map(|path| {
        handle_deployment_metadata(
            &authed.email,
            &authed.username,
            &db,
            &w_id,
            DeployedObject::Script { hash: ScriptHash(0), path: path.clone(), parent_path: None },
            Some(format!("Script '{}' deleted", path)),
            true,
            None,
        )
    }))
    .await?;

    sqlx::query!(
        "DELETE FROM deployment_metadata WHERE workspace_id = $1 AND path = ANY($2) AND script_hash IS NOT NULL",
        w_id,
        &deleted_paths
    )
    .execute(&db)
    .await
    .map_err(|e| {
        Error::internal_err(format!(
            "error deleting deployment metadata for scripts with paths {} in workspace {w_id}: {e:#}", deleted_paths.join(", ")
        ))
    })?;

    for path in &deleted_paths {
        webhook.send_message(
            w_id.clone(),
            WebhookMessage::DeleteScriptPath { workspace: w_id.clone(), path: path.to_owned() },
        );
    }

    Ok(Json(deleted_paths))
}

/// Deployed-macro hygiene for an archived/deleted script: it must neither
/// provide macros to the workspace registry nor keep stale call-site edges.
/// Usage edges pointing at the script's own macros go too (names are
/// workspace-unique, so those edges can only reference this provider).
/// Removing macros that jobs load is reserved to macro publishers.
async fn clear_macro_registry(
    db: &mut sqlx::PgConnection,
    authed: &ApiAuthed,
    w_id: &str,
    path: &str,
) -> Result<()> {
    if !windmill_common::can_publish_macros(authed)
        && sqlx::query_scalar!(
            r#"SELECT EXISTS(SELECT 1 FROM macro_definition WHERE workspace_id = $1
                AND provider_path = $2 AND publisher_allowed) AS "e!""#,
            w_id,
            path
        )
        .fetch_one(&mut *db)
        .await?
    {
        return Err(windmill_common::macro_publish_refused(path));
    }
    sqlx::query!(
        "DELETE FROM macro_usage WHERE workspace_id = $1 AND (consumer_path = $2 \
         OR macro_name IN (SELECT name FROM macro_definition WHERE workspace_id = $1 AND provider_path = $2))",
        w_id,
        path
    )
    .execute(&mut *db)
    .await?;
    let deleted = sqlx::query!(
        "DELETE FROM macro_definition WHERE workspace_id = $1 AND provider_path = $2",
        w_id,
        path
    )
    .execute(&mut *db)
    .await?
    .rows_affected();
    // Evict workers' per-workspace registry cache (transactional emit).
    if deleted > 0 {
        sqlx::query!(
            "INSERT INTO notify_event (channel, payload) VALUES ('notify_macro_registry_change', $1)",
            w_id
        )
        .execute(&mut *db)
        .await?;
    }
    Ok(())
}

/// Validates that script debouncing configuration is supported by all workers
/// Returns an error if debouncing is configured but workers are behind required version
async fn guard_script_from_debounce_data(ns: &NewScript) -> Result<()> {
    if !MIN_VERSION_SUPPORTS_DEBOUNCING.met().await && !ns.debouncing_settings.is_default() {
        tracing::warn!(
            "Script debouncing configuration rejected: workers are behind minimum required version for debouncing feature"
        );
        Err(Error::WorkersAreBehind { feature: "Debouncing".into(), min_version: "1.566.0".into() })
    } else if !MIN_VERSION_SUPPORTS_DEBOUNCING_V2.met().await
        && !ns.debouncing_settings.is_legacy_compatible()
        && !*WMDEBUG_FORCE_NO_LEGACY_DEBOUNCING_COMPAT
    {
        tracing::warn!(
            "Script debouncing configuration rejected: workers are behind minimum required version for debouncing feature"
        );
        Err(Error::WorkersAreBehind {
            feature: "V2 Debouncing".into(),
            min_version: "1.597.0".into(),
        })
    } else {
        Ok(())
    }
}

#[derive(Serialize)]
struct DedicatedScriptDeps {
    path: String,
    language: ScriptLang,
    workspace_dep_names: Vec<String>,
}

async fn list_dedicated_with_deps(
    authed: ApiAuthed,
    Extension(user_db): Extension<UserDB>,
    Path(w_id): Path<String>,
) -> JsonResult<Vec<DedicatedScriptDeps>> {
    let mut tx = user_db.begin(&authed).await?;

    let rows = sqlx::query!(
        "SELECT DISTINCT ON (path) path, language AS \"language: ScriptLang\", content FROM script
         WHERE workspace_id = $1
           AND archived = false
           AND dedicated_worker = true
           AND language = ANY($2::SCRIPT_LANG[])
         ORDER BY path, created_at DESC",
        &w_id,
        &[
            ScriptLang::Python3,
            ScriptLang::Bun,
            ScriptLang::Bunnative,
            ScriptLang::Deno,
        ] as &[ScriptLang],
    )
    .fetch_all(&mut *tx)
    .await?;

    tx.commit().await?;

    let allowed = build_scope_path_predicate(&authed, "scripts", "read");
    let result = rows
        .into_iter()
        .filter(|row| allowed(&row.path))
        .map(|row| {
            let dep_names =
                windmill_common::scripts::extract_workspace_dependencies_annotated_refs(
                    &row.language,
                    &row.content,
                    &row.path,
                )
                .map(|refs| refs.external)
                .unwrap_or_default();
            DedicatedScriptDeps {
                path: row.path,
                language: row.language,
                workspace_dep_names: dep_names,
            }
        })
        .collect();

    Ok(Json(result))
}

// ============================================================================
// Temporary Raw Script Storage for CLI Lock Generation
// ============================================================================

/// Store raw script content temporarily for CLI lock generation.
async fn store_raw_script_temp(
    authed: ApiAuthed,
    Extension(db): Extension<DB>,
    Path(w_id): Path<String>,
    Json(content): Json<String>,
) -> Result<Json<String>> {
    check_scopes(&authed, || "scripts:write".to_string())?;

    let hash = windmill_common::cache::raw_script_temp::compute_hash(&w_id, &content);

    // Store to DB
    sqlx::query!(
        "INSERT INTO raw_script_temp (workspace_id, hash, content, created_at)
         VALUES ($1, $2, $3, NOW())
         ON CONFLICT (workspace_id, hash) DO UPDATE SET created_at = NOW()",
        &w_id,
        &hash,
        &content
    )
    .execute(&db)
    .await?;

    // Clean up old entries (1 week TTL)
    sqlx::query!("DELETE FROM raw_script_temp WHERE created_at < NOW() - INTERVAL '1 week'")
        .execute(&db)
        .await?;

    Ok(Json(hash))
}

/// Compare local script content hashes with deployed versions.
/// Receives a map of path → SHA256(content), returns paths where the hash
/// differs from the deployed script (or the script doesn't exist on remote).
/// Hash comparison is done entirely in Postgres to avoid transferring content.
#[derive(Deserialize)]
struct WorkspaceDepDiff {
    path: String,
    language: ScriptLang,
    name: Option<String>,
    hash: String,
}

#[derive(Deserialize)]
struct DiffRequest {
    scripts: std::collections::HashMap<String, String>,
    #[serde(default)]
    workspace_deps: Vec<WorkspaceDepDiff>,
}

async fn diff_raw_scripts_with_deployed(
    authed: ApiAuthed,
    Extension(db): Extension<DB>,
    Path(w_id): Path<String>,
    Json(req): Json<DiffRequest>,
) -> Result<Json<Vec<String>>> {
    check_scopes(&authed, || "scripts:read".to_string())?;

    let mut matching_set: std::collections::HashSet<String> = std::collections::HashSet::new();
    let mut all_paths: Vec<String> = Vec::new();

    // --- Scripts ---
    if !req.scripts.is_empty() {
        let paths: Vec<String> = req.scripts.keys().cloned().collect();
        let hashes: Vec<String> = paths.iter().map(|p| req.scripts[p].clone()).collect();

        let matching: Vec<String> = sqlx::query_scalar(
            "SELECT local.path FROM \
             unnest($1::text[], $2::text[]) AS local(path, hash) \
             INNER JOIN LATERAL ( \
               SELECT encode(sha256(convert_to(s.content, 'UTF8')), 'hex') AS deployed_hash \
               FROM script s \
               WHERE s.path = local.path AND s.workspace_id = $3 AND s.archived = false \
               ORDER BY s.created_at DESC LIMIT 1 \
             ) deployed ON deployed.deployed_hash = local.hash",
        )
        .bind(&paths)
        .bind(&hashes)
        .bind(&w_id)
        .fetch_all(&db)
        .await?;

        matching_set.extend(matching);
        all_paths.extend(paths);
    }

    // --- Workspace dependencies ---
    for dep in &req.workspace_deps {
        let matching: Option<String> = sqlx::query_scalar(
            "SELECT $1::text \
             WHERE EXISTS ( \
               SELECT 1 FROM workspace_dependencies wd \
               WHERE wd.workspace_id = $2 AND wd.archived = false \
                 AND wd.language = $3::SCRIPT_LANG \
                 AND wd.name IS NOT DISTINCT FROM $4 \
                 AND encode(sha256(convert_to(wd.content, 'UTF8')), 'hex') = $5 \
             )",
        )
        .bind(&dep.path)
        .bind(&w_id)
        .bind(dep.language.as_str())
        .bind(&dep.name)
        .bind(&dep.hash)
        .fetch_optional(&db)
        .await?;

        if let Some(path) = matching {
            matching_set.insert(path);
        }
        all_paths.push(dep.path.clone());
    }

    let mismatched: Vec<String> = all_paths
        .into_iter()
        .filter(|p| !matching_set.contains(p))
        .collect();

    Ok(Json(mismatched))
}

#[derive(Serialize)]
struct CiTestResult {
    test_script_path: String,
    job_id: Option<sqlx::types::Uuid>,
    status: Option<String>,
    started_at: Option<chrono::DateTime<chrono::Utc>>,
    /// Why the test would not run for this item if it were deployed now.
    #[serde(skip_serializing_if = "Option::is_none")]
    skipped_reason: Option<String>,
    /// Named by a wildcard pattern rather than by its own path.
    #[serde(skip)]
    by_pattern: bool,
}

#[derive(FromRow)]
struct CiTestResultRow {
    test_script_path: String,
    job_id: Option<sqlx::types::Uuid>,
    status: Option<String>,
    started_at: Option<chrono::DateTime<chrono::Utc>>,
}

impl From<CiTestResultRow> for CiTestResult {
    fn from(r: CiTestResultRow) -> Self {
        CiTestResult {
            test_script_path: r.test_script_path,
            job_id: r.job_id,
            status: r.status,
            started_at: r.started_at,
            skipped_reason: None,
            by_pattern: false,
        }
    }
}

/// Results of tested items keyed by `(kind, path)`: for each, one result per test, the run
/// named by the item's own path kept over one reached through a pattern, with
/// `skipped_reason` set where the test would be skipped if the item were deployed now, and
/// without the runs that test nothing. The reasons are advisory: when they cannot be worked
/// out the results are returned without them.
async fn attach_ci_test_skips(
    db: &DB,
    w_id: &str,
    results: &mut HashMap<(String, String), Vec<CiTestResult>>,
) {
    let mut runs = vec![];
    for ((kind, path), item_results) in results.iter_mut() {
        item_results.sort_by(|a, b| {
            (&a.test_script_path, a.by_pattern).cmp(&(&b.test_script_path, b.by_pattern))
        });
        item_results.dedup_by(|a, b| a.test_script_path == b.test_script_path);
        runs.extend(
            item_results
                .iter()
                .map(|r| windmill_dep_map::ci_tests::CiTestRun {
                    test_script_path: r.test_script_path.clone(),
                    item_kind: kind.clone(),
                    item_path: path.clone(),
                    by_pattern: r.by_pattern,
                }),
        );
    }
    if runs.is_empty() {
        return;
    }
    let check = match windmill_dep_map::ci_tests::check_ci_test_runs(db, w_id, runs).await {
        Ok(check) => check,
        Err(e) => {
            tracing::warn!("could not check the CI test runs of {w_id}: {e:#}");
            return;
        }
    };
    for run in check.untested {
        if let Some(item_results) = results.get_mut(&(run.item_kind, run.item_path)) {
            item_results.retain(|r| r.test_script_path != run.test_script_path);
        }
    }
    for skip in check.skipped {
        let Some((kind, path)) = skip.tested_item.split_once('/') else {
            continue;
        };
        if let Some(r) = results
            .get_mut(&(kind.to_string(), path.to_string()))
            .and_then(|rs| {
                rs.iter_mut()
                    .find(|r| r.test_script_path == skip.test_script_path)
            })
        {
            r.skipped_reason = Some(skip.reason);
        }
    }
}

#[derive(FromRow)]
struct CiTestResultWithPattern {
    test_script_path: String,
    tested_item_path: String,
    job_id: Option<sqlx::types::Uuid>,
    status: Option<String>,
    started_at: Option<chrono::DateTime<chrono::Utc>>,
}

impl From<CiTestResultWithPattern> for CiTestResult {
    fn from(r: CiTestResultWithPattern) -> Self {
        CiTestResult {
            test_script_path: r.test_script_path,
            job_id: r.job_id,
            status: r.status,
            started_at: r.started_at,
            skipped_reason: None,
            by_pattern: false,
        }
    }
}

async fn get_ci_test_results(
    authed: ApiAuthed,
    Extension(db): Extension<DB>,
    Path((w_id, kind, path)): Path<(String, String, StripPath)>,
) -> JsonResult<Vec<CiTestResult>> {
    let path = path.to_path();
    let expected_trigger = format!("{}/{}", kind, path);

    // Exact matches — uses the primary ci_test_reference index.
    // Job lookup is scoped by trigger so multi-target tests report the right job per target,
    // except a `test once:` test, whose one run (with no trigger) covers all its targets.
    let exact = sqlx::query_as!(
        CiTestResultRow,
        r#"SELECT
            ctr.test_script_path,
            j.id as "job_id?",
            COALESCE(jc.status::text, CASE WHEN j.id IS NOT NULL THEN 'running' ELSE NULL END) as "status?",
            j.created_at as "started_at?"
        FROM ci_test_reference ctr
        LEFT JOIN LATERAL (
            SELECT id, created_at FROM v2_job
            WHERE workspace_id = $1
              AND runnable_path = ctr.test_script_path
              AND trigger_kind = 'ci_test'
              AND (trigger = $4 OR (ctr.run_once AND trigger IS NULL))
            ORDER BY created_at DESC
            LIMIT 1
        ) j ON true
        LEFT JOIN v2_job_completed jc ON jc.id = j.id
        WHERE ctr.workspace_id = $1
          AND ctr.tested_item_path = $2
          AND ctr.tested_item_kind = $3
          AND NOT ctr.has_wildcard"#,
        &w_id,
        path,
        &kind,
        &expected_trigger
    )
    .fetch_all(&db)
    .await?;

    // Wildcard candidates — partial index; filter patterns in Rust.
    let wildcard = sqlx::query_as!(
        CiTestResultWithPattern,
        r#"SELECT
            ctr.test_script_path,
            ctr.tested_item_path,
            j.id as "job_id?",
            COALESCE(jc.status::text, CASE WHEN j.id IS NOT NULL THEN 'running' ELSE NULL END) as "status?",
            j.created_at as "started_at?"
        FROM ci_test_reference ctr
        LEFT JOIN LATERAL (
            SELECT id, created_at FROM v2_job
            WHERE workspace_id = $1
              AND runnable_path = ctr.test_script_path
              AND trigger_kind = 'ci_test'
              AND (trigger = $3 OR (ctr.run_once AND trigger IS NULL))
            ORDER BY created_at DESC
            LIMIT 1
        ) j ON true
        LEFT JOIN v2_job_completed jc ON jc.id = j.id
        WHERE ctr.workspace_id = $1
          AND ctr.tested_item_kind = $2
          AND ctr.has_wildcard"#,
        &w_id,
        &kind,
        &expected_trigger
    )
    .fetch_all(&db)
    .await?;

    // The route scope check covers only domain and action, so a path-scoped token's
    // scripts:read paths are applied to the test scripts here.
    let allowed = build_scope_path_predicate(&authed, "scripts", "read");
    let mut results: Vec<CiTestResult> = exact
        .into_iter()
        .filter(|r| allowed(&r.test_script_path))
        .map(CiTestResult::from)
        .collect();
    results.extend(
        wildcard
            .into_iter()
            .filter(|r| allowed(&r.test_script_path))
            .filter(|r| windmill_common::schema::ci_test_path_matches(path, &r.tested_item_path))
            .map(|r| CiTestResult { by_pattern: true, ..r.into() }),
    );
    let key = (kind, path.to_string());
    let mut by_item = HashMap::from([(key.clone(), results)]);
    attach_ci_test_skips(&db, &w_id, &mut by_item).await;

    Ok(Json(by_item.remove(&key).unwrap_or_default()))
}

#[derive(Deserialize)]
struct CiTestBatchRequest {
    items: Vec<CiTestBatchItem>,
}

#[derive(Deserialize)]
struct TriggerCiTestsBatchRequest {
    items: Vec<CiTestBatchItem>,
    #[serde(default)]
    ignore_pending: bool,
    #[serde(default)]
    defer: bool,
}

async fn trigger_ci_tests_batch(
    authed: ApiAuthed,
    Extension(db): Extension<DB>,
    Path(w_id): Path<String>,
    Json(req): Json<TriggerCiTestsBatchRequest>,
) -> JsonResult<CiTestBatchOutcome> {
    // Each test runs as its own script's identity, so queueing them takes the authority
    // deploying the items does, as a deploy would queue them. No cap on the items: a batch is
    // as large as its push.
    windmill_common::workspaces::check_role_can_run(&db, &w_id, &authed).await?;
    for item in &req.items {
        let Some(perms_query) = windmill_dep_map::ci_tests::ci_test_item_perms_query(&item.kind)
        else {
            return Err(Error::BadRequest(format!(
                "CI tests cannot target an item of kind {}",
                item.kind
            )));
        };
        check_scopes(&authed, || format!("{}s:write:{}", item.kind, item.path))?;
        require_is_writer(
            &authed,
            &item.path,
            &w_id,
            db.clone(),
            perms_query,
            &item.kind,
        )
        .await?;
    }

    let deferrable = req.defer.then(|| req.items.clone());
    let mut outcome = windmill_dep_map::ci_tests::trigger_ci_tests_for_batch(
        &db,
        &w_id,
        req.items,
        req.ignore_pending,
    )
    .await?;
    if let Some(items) = deferrable.filter(|_| !outcome.pending.is_empty() && !req.ignore_pending) {
        tokio::spawn(async move {
            if let Err(e) =
                windmill_dep_map::ci_tests::queue_ci_tests_once_locked(&db, &w_id, items).await
            {
                tracing::error!("CI tests of a deployed batch in {w_id} not all queued: {e:#}");
            }
        });
        outcome.deferred = true;
    }
    Ok(Json(outcome))
}

async fn get_ci_test_results_batch(
    authed: ApiAuthed,
    Extension(db): Extension<DB>,
    Path(w_id): Path<String>,
    Json(req): Json<CiTestBatchRequest>,
) -> JsonResult<HashMap<String, Vec<CiTestResult>>> {
    if req.items.len() > 200 {
        return Err(Error::BadRequest(
            "too many items in batch request (max 200)".to_string(),
        ));
    }

    let allowed = build_scope_path_predicate(&authed, "scripts", "read");

    // Initialize every requested key with an empty vec so the response shape matches input.
    let mut result_map: HashMap<(String, String), Vec<CiTestResult>> = req
        .items
        .iter()
        .map(|it| ((it.kind.clone(), it.path.clone()), Vec::new()))
        .collect();

    // Group paths by kind so we can do one exact query + one wildcard query per distinct kind.
    // Dedupe via HashSet so duplicate items in the input don't push matches multiple times.
    let mut paths_by_kind: HashMap<String, std::collections::HashSet<String>> = HashMap::new();
    for item in &req.items {
        paths_by_kind
            .entry(item.kind.clone())
            .or_default()
            .insert(item.path.clone());
    }

    for (kind, paths) in &paths_by_kind {
        let paths_vec: Vec<String> = paths.iter().cloned().collect();
        // Exact matches for all paths of this kind in one query.
        // Trigger scoping ensures the job returned matches the requested target.
        let exact = sqlx::query_as!(
            CiTestResultWithPattern,
            r#"SELECT
                ctr.test_script_path,
                ctr.tested_item_path,
                j.id as "job_id?",
                COALESCE(jc.status::text, CASE WHEN j.id IS NOT NULL THEN 'running' ELSE NULL END) as "status?",
                j.created_at as "started_at?"
            FROM ci_test_reference ctr
            LEFT JOIN LATERAL (
                SELECT id, created_at FROM v2_job
                WHERE workspace_id = $1
                  AND runnable_path = ctr.test_script_path
                  AND trigger_kind = 'ci_test'
                  AND (trigger = $3 || '/' || ctr.tested_item_path
                       OR (ctr.run_once AND trigger IS NULL))
                ORDER BY created_at DESC
                LIMIT 1
            ) j ON true
            LEFT JOIN v2_job_completed jc ON jc.id = j.id
            WHERE ctr.workspace_id = $1
              AND ctr.tested_item_path = ANY($2::text[])
              AND ctr.tested_item_kind = $3
              AND NOT ctr.has_wildcard"#,
            &w_id,
            &paths_vec[..],
            kind
        )
        .fetch_all(&db)
        .await?;

        for row in exact.into_iter().filter(|r| allowed(&r.test_script_path)) {
            let key = (kind.clone(), row.tested_item_path.clone());
            if let Some(bucket) = result_map.get_mut(&key) {
                bucket.push(row.into());
            }
        }

        // Wildcard candidates for this kind — one row per (pattern, requested_path) pair so the
        // LATERAL can scope the job lookup by the specific trigger.
        let wildcard = sqlx::query!(
            r#"SELECT
                ctr.test_script_path as "test_script_path!",
                ctr.tested_item_path as "tested_item_path!",
                req.path as "requested_path!",
                j.id as "job_id?",
                COALESCE(jc.status::text, CASE WHEN j.id IS NOT NULL THEN 'running' ELSE NULL END) as "status?",
                j.created_at as "started_at?"
            FROM ci_test_reference ctr
            CROSS JOIN unnest($3::text[]) AS req(path)
            LEFT JOIN LATERAL (
                SELECT id, created_at FROM v2_job
                WHERE workspace_id = $1
                  AND runnable_path = ctr.test_script_path
                  AND trigger_kind = 'ci_test'
                  AND (trigger = $2 || '/' || req.path OR (ctr.run_once AND trigger IS NULL))
                ORDER BY created_at DESC
                LIMIT 1
            ) j ON true
            LEFT JOIN v2_job_completed jc ON jc.id = j.id
            WHERE ctr.workspace_id = $1
              AND ctr.tested_item_kind = $2
              AND ctr.has_wildcard"#,
            &w_id,
            kind,
            &paths_vec[..]
        )
        .fetch_all(&db)
        .await?;

        for row in wildcard {
            if allowed(&row.test_script_path)
                && windmill_common::schema::ci_test_path_matches(
                    &row.requested_path,
                    &row.tested_item_path,
                )
            {
                let key = (kind.clone(), row.requested_path);
                if let Some(bucket) = result_map.get_mut(&key) {
                    bucket.push(CiTestResult {
                        test_script_path: row.test_script_path,
                        job_id: row.job_id,
                        status: row.status,
                        started_at: row.started_at,
                        skipped_reason: None,
                        by_pattern: true,
                    });
                }
            }
        }
    }

    attach_ci_test_skips(&db, &w_id, &mut result_map).await;

    Ok(Json(
        result_map
            .into_iter()
            .map(|((kind, path), results)| (format!("{kind}:{path}"), results))
            .collect(),
    ))
}

#[derive(Deserialize)]
struct CheckSchemaContractsRequest {
    language: ScriptLang,
    content: String,
    #[serde(default)]
    path: Option<String>,
}

#[derive(Serialize)]
struct CheckSchemaContractsResponse {
    warnings: Vec<windmill_common::schema_contracts::ContractWarning>,
}

// Save-time schema-contract check (pipelines gap #2b): validate the given
// script content's asset references (body column reads, `// column` lineage,
// `// data_test relationships`) against the latest captured producer schemas
// and return WARNINGS — never errors, and deploy never blocks on this. The
// frontend calls it right after a successful deploy (post-commit, so a
// self-produced target resolves to the fresh content) and the editor mirrors
// the same diff client-side; this endpoint is the authoritative check. Parsing
// uses the same server path as deploy (`effective_script_assets` +
// `parse_pipeline_annotations`) so the verdict matches what deployed.
async fn check_schema_contracts(
    authed: ApiAuthed,
    Extension(db): Extension<DB>,
    Extension(user_db): Extension<UserDB>,
    Path(w_id): Path<String>,
    Json(req): Json<CheckSchemaContractsRequest>,
) -> JsonResult<CheckSchemaContractsResponse> {
    windmill_common::workspaces::check_role_can_code(&db, &w_id, &authed, "check scripts").await?;
    check_source_size(&req.content)?;
    let assets =
        crate::asset_inference::effective_script_assets(&w_id, &req.language, &req.content, None)
            .unwrap_or_default();
    let mut ann = parse_pipeline_annotations(&req.content);
    if let Some(path) = req.path.as_deref() {
        ann = ann.for_script(path);
    }
    let mut tx = user_db.begin(&authed).await?;
    let warnings = windmill_common::schema_contracts::check_schema_contracts(
        &mut tx,
        &w_id,
        &assets,
        &ann.column_lineage,
        &ann.data_tests,
        ann.materialize.as_ref(),
        &ann.measures,
        &ann.dimensions,
    )
    .await?;
    tx.commit().await?;
    Ok(Json(CheckSchemaContractsResponse { warnings }))
}
