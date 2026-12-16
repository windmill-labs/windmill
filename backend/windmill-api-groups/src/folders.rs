/*
 * Author: Ruben Fiszel
 * Copyright: Windmill Labs, Inc 2022
 * This file and its contents are licensed under the AGPLv3 License.
 * Please see the included NOTICE for copyright information and
 * LICENSE-AGPL for a copy of the license.
 */

use std::sync::Arc;

use axum::{
    extract::{Extension, Path, Query},
    routing::{delete, get, post},
    Json, Router,
};
use lazy_static::lazy_static;
use regex::Regex;
use windmill_api_auth::{
    build_scope_path_filter, build_scope_path_predicate, check_scopes, ApiAuthed, AuthCache,
    ScopePathFilter,
};
use windmill_audit::audit_oss::{audit_log, AuditAuthorable};
use windmill_audit::ActionKind;
use windmill_common::DB;
use windmill_common::{
    db::UserDB,
    error::{self, to_anyhow, JsonResult, Result},
    users::username_to_permissioned_as,
    utils::{not_found_if_none, paginate, Pagination},
};
use windmill_common::{
    error::Error,
    webhook::{WebhookMessage, WebhookShared},
    workspaces::{check_deploy_rules, RuleCheckResult},
};

use serde::{Deserialize, Serialize};
use sqlx::{FromRow, Postgres, Transaction};
use windmill_git_sync::{handle_deployment_metadata, DeployedObject};

pub fn workspaced_service() -> Router {
    Router::new()
        .route("/list", get(list_folders))
        .route("/listnames", get(list_foldernames))
        .route("/create", post(create_folder))
        .route("/get/{name}", get(get_folder))
        .route("/exists/{name}", get(exists_folder))
        .route("/update/{name}", post(update_folder))
        .route("/getusage/{name}", get(get_folder_usage))
        .route("/delete/{name}", delete(delete_folder))
        .route("/addowner/{name}", post(add_owner))
        .route("/removeowner/{name}", post(remove_owner))
        .route("/is_owner/{*path}", get(is_owner_api))
}

#[derive(FromRow, Serialize, Deserialize, Clone)]
pub struct Folder {
    pub workspace_id: String,
    pub name: String,
    pub display_name: String,
    pub owners: Vec<String>,
    pub extra_perms: serde_json::Value,
    pub summary: Option<String>,
    pub created_by: Option<String>,
    pub edited_at: Option<chrono::DateTime<chrono::Utc>>,
    pub default_permissioned_as: serde_json::Value,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub labels: Option<Vec<String>>,
}

#[derive(Deserialize)]
pub struct NewFolder {
    pub name: String,
    pub summary: Option<String>,
    pub display_name: Option<String>,
    pub owners: Option<Vec<String>>,
    pub extra_perms: Option<serde_json::Value>,
    pub default_permissioned_as: Option<serde_json::Value>,
    pub labels: Option<Vec<String>>,
}

#[derive(Deserialize)]
pub struct UpdateFolder {
    pub summary: Option<String>,
    pub display_name: Option<String>,
    pub owners: Option<Vec<String>>,
    pub extra_perms: Option<serde_json::Value>,
    pub default_permissioned_as: Option<serde_json::Value>,
    pub labels: Option<Vec<String>>,
}

// Folder labels are surfaced verbatim as `inherited_labels` and rendered in keyed
// `{#each}` blocks; a repeated label is a duplicate key that crashes the list views.
// The UI dedups on entry but API/CLI/git-sync writes do not, so normalize on write.
fn dedup_labels(labels: &mut Vec<String>) {
    let mut seen = std::collections::HashSet::new();
    labels.retain(|l| seen.insert(l.clone()));
}

#[derive(Deserialize)]
pub struct Owner {
    pub owner: String,
    pub write: Option<bool>,
}

async fn list_folders(
    authed: ApiAuthed,
    Extension(user_db): Extension<UserDB>,
    Path(w_id): Path<String>,
    Query(pagination): Query<Pagination>,
) -> JsonResult<Vec<Folder>> {
    let (per_page, offset) = paginate(pagination);
    let mut tx = user_db.begin(&authed).await?;

    let allowed = build_scope_path_predicate(&authed, "folders", "read");
    let rows = sqlx::query_as!(
        Folder,
        "SELECT workspace_id, name, display_name, owners, extra_perms, summary, created_by, edited_at, default_permissioned_as, labels FROM folder WHERE workspace_id = $1 ORDER BY name asc LIMIT $2 OFFSET $3",
        w_id,
        per_page as i64,
        offset as i64
    )
    .fetch_all(&mut *tx)
    .await?
    .into_iter()
    .filter(|r| allowed(&format!("f/{}", r.name)))
    .collect::<Vec<_>>();
    tx.commit().await?;

    Ok(Json(rows))
}
async fn list_foldernames(
    authed: ApiAuthed,
    Extension(user_db): Extension<UserDB>,
    Path(w_id): Path<String>,
    Query(pagination): Query<Pagination>,
) -> JsonResult<Vec<String>> {
    let (per_page, offset) = paginate(pagination);
    let mut tx = user_db.begin(&authed).await?;

    // Push the token's scope grant into the query so LIMIT/OFFSET page over the
    // AUTHORIZED folders — the returned count then reflects the authorized set, so a
    // paginating caller can rely on `< per_page` meaning exhaustion. (Filtering after the
    // LIMIT would let a page return fewer than per_page while authorized folders remain
    // on later DB pages, stopping such a caller early.)
    let mut sql = String::from("SELECT name FROM folder WHERE workspace_id = $1");
    let restricted = match build_scope_path_filter(&authed, "folders", "read") {
        ScopePathFilter::AllowAll => None,
        ScopePathFilter::Restricted { exact, prefix } => {
            // A prefix grant also authorizes the folder at the prefix itself.
            let mut eq = exact;
            eq.append(&mut prefix.clone());
            let like: Vec<String> = prefix
                .iter()
                .map(|p| {
                    format!(
                        "{}/%",
                        p.replace('\\', "\\\\")
                            .replace('%', "\\%")
                            .replace('_', "\\_")
                    )
                })
                .collect();
            sql.push_str(" AND (('f/' || name) = ANY($4) OR ('f/' || name) LIKE ANY($5))");
            Some((eq, like))
        }
    };
    sql.push_str(" ORDER BY name asc LIMIT $2 OFFSET $3");

    let mut query = sqlx::query_scalar::<_, String>(&sql)
        .bind(&w_id)
        .bind(per_page as i64)
        .bind(offset as i64);
    if let Some((eq, like)) = restricted {
        query = query.bind(eq).bind(like);
    }
    let rows = query.fetch_all(&mut *tx).await?;

    tx.commit().await?;

    Ok(Json(rows))
}

fn validate_owner(owner: &str) -> Result<()> {
    if !owner.chars().all(|c| {
        c.is_ascii_alphanumeric() || c == '_' || c == '/' || c == '-' || c == '.' || c == '@'
    }) {
        return Err(error::Error::BadRequest(
            "Invalid owner: must contain only alphanumeric characters, underscores, hyphens, slashes, dots, or at-signs".to_string(),
        ));
    }
    Ok(())
}

fn validate_default_permissioned_as(value: &serde_json::Value) -> Result<()> {
    let arr = value.as_array().ok_or_else(|| {
        error::Error::BadRequest("default_permissioned_as must be a JSON array".to_string())
    })?;
    for (idx, rule) in arr.iter().enumerate() {
        let obj = rule.as_object().ok_or_else(|| {
            error::Error::BadRequest(format!(
                "default_permissioned_as[{idx}] must be an object with path_glob and permissioned_as"
            ))
        })?;
        let path_glob = obj
            .get("path_glob")
            .and_then(|v| v.as_str())
            .ok_or_else(|| {
                error::Error::BadRequest(format!(
                    "default_permissioned_as[{idx}].path_glob must be a string"
                ))
            })?;
        let permissioned_as = obj
            .get("permissioned_as")
            .and_then(|v| v.as_str())
            .ok_or_else(|| {
                error::Error::BadRequest(format!(
                    "default_permissioned_as[{idx}].permissioned_as must be a string"
                ))
            })?;
        globset::Glob::new(path_glob).map_err(|e| {
            error::Error::BadRequest(format!(
                "default_permissioned_as[{idx}].path_glob is not a valid glob: {e}"
            ))
        })?;
        let valid_permissioned_as = permissioned_as.starts_with("u/")
            || permissioned_as.starts_with("g/")
            || permissioned_as.contains('@');
        if !valid_permissioned_as {
            return Err(error::Error::BadRequest(format!(
                "default_permissioned_as[{idx}].permissioned_as must be of the form u/<username>, g/<groupname>, or an email"
            )));
        }
    }
    Ok(())
}

// The rules are applied on the authority of whoever later deploys into the folder, so they
// follow the deployer's own rule for naming a run identity, not folder ownership.
fn require_can_set_default_permissioned_as(authed: &ApiAuthed) -> Result<()> {
    if windmill_common::can_preserve_on_behalf_of(authed) {
        Ok(())
    } else {
        Err(Error::PermissionDenied(
            "Only workspace admins and members of wm_deployers can set default_permissioned_as"
                .to_string(),
        ))
    }
}

async fn check_name_conflict<'c>(
    tx: &mut Transaction<'c, Postgres>,
    w_id: &str,
    name: &str,
) -> Result<()> {
    let exists = sqlx::query_scalar!(
        "SELECT EXISTS(SELECT 1 FROM folder WHERE name = $1 AND workspace_id = $2)",
        name,
        w_id
    )
    .fetch_one(&mut **tx)
    .await?
    .unwrap_or(false);
    if exists {
        return Err(windmill_common::error::Error::BadRequest(format!(
            "Folder {} already exists",
            name
        )));
    }
    return Ok(());
}

lazy_static! {
    static ref VALID_FOLDER_NAME: Regex = Regex::new(r#"^[a-zA-Z_0-9-]+$"#).unwrap();
}

async fn create_folder(
    authed: ApiAuthed,
    Extension(db): Extension<DB>,
    Extension(user_db): Extension<UserDB>,
    Extension(webhook): Extension<WebhookShared>,
    Extension(cache): Extension<Arc<AuthCache>>,
    Path(w_id): Path<String>,
    Json(mut ng): Json<NewFolder>,
) -> Result<String> {
    crate::check_demo_workspace_restriction(&authed, &w_id, "Folder creation")?;
    // Admins stay allowed: `wmill sync push` recreates exported folders through this endpoint.
    if !authed.is_admin && windmill_common::RESERVED_FOLDER_NAMES.contains(&ng.name.as_str()) {
        return Err(Error::BadRequest(format!(
            "Folder name {} is reserved by Windmill; only an admin can create it",
            ng.name
        )));
    }
    if let Some(labels) = ng.labels.as_mut() {
        dedup_labels(labels);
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

    crate::refuse_name_with_leftovers(&authed, &db, &w_id, &format!("f/{}", ng.name)).await?;
    let mut tx = user_db.clone().begin(&authed).await?;

    if !VALID_FOLDER_NAME.is_match(&ng.name) {
        return Err(windmill_common::error::Error::BadRequest(format!(
            "Folder name can only contain alphanumeric characters, underscores, and hyphens"
        )));
    }
    check_scopes(&authed, || format!("folders:write:f/{}", ng.name))?;
    check_name_conflict(&mut tx, &w_id, &ng.name).await?;
    let owner = username_to_permissioned_as(&authed.username);
    let owners = ng.owners.unwrap_or_else(|| vec![owner.clone()]);
    let owners = if owners.contains(&owner) {
        owners.clone()
    } else {
        owners
            .iter()
            .cloned()
            .chain(std::iter::once(owner))
            .collect()
    };

    let mut extra_perms = ng
        .extra_perms
        .unwrap_or_else(|| serde_json::Value::Object(serde_json::Map::new()));

    if extra_perms.is_object() {
        let extra_mut = extra_perms.as_object_mut().unwrap();
        for o in &owners {
            extra_mut.insert(o.clone(), serde_json::json!(true));
        }
    } else {
        return Err(error::Error::BadRequest(
            "extra_perms must be an object".to_string(),
        ));
    }

    let default_permissioned_as = ng
        .default_permissioned_as
        .unwrap_or_else(|| serde_json::Value::Array(vec![]));
    validate_default_permissioned_as(&default_permissioned_as)?;
    if default_permissioned_as
        .as_array()
        .is_some_and(|r| !r.is_empty())
    {
        require_can_set_default_permissioned_as(&authed)?;
    }

    if let Err(e) =
    sqlx::query_as!(
        Folder,
        "INSERT INTO folder (workspace_id, name, display_name, owners, extra_perms, summary, created_by, edited_at, default_permissioned_as, labels) VALUES ($1, $2, $3, $4, $5, $6, $7, now(), $8, $9)",
        w_id,
        ng.name,
        ng.display_name.unwrap_or(ng.name.clone()),
        &owners,
        extra_perms,
        ng.summary,
        authed.username,
        default_permissioned_as,
        ng.labels.as_deref().filter(|l| !l.is_empty()) as Option<&[String]>
    )
    .execute(&mut *tx)
    .await {
        drop(tx);
        let mut tx = user_db.begin(&authed).await?;

        let exists_for_user = sqlx::query_scalar!(
            "SELECT EXISTS(SELECT 1 FROM folder WHERE name = $1 AND workspace_id = $2 AND $3 = ANY(owners))",
            ng.name,
            w_id,
            authed.username
        )
        .fetch_one(&mut *tx)
        .await?
        .unwrap_or(false);
        let exists = sqlx::query_scalar!(
            "SELECT EXISTS(SELECT 1 FROM folder WHERE name = $1 AND workspace_id = $2)",
            ng.name,
            w_id
        )
        .fetch_one(&db)
        .await?
        .unwrap_or(false);
        if !exists_for_user && exists {
            return Err(windmill_common::error::Error::BadRequest(format!(
                "Folder '{}' already exists in workspace '{}' but you do not have permission to read to it", ng.name, w_id
            )));
        }  else if exists {
            return Err(windmill_common::error::Error::BadRequest(format!(
                "Folder '{}' already exists in workspace '{}'", ng.name, w_id
            )));
        } else {
            return Err(windmill_common::error::Error::InternalErr(format!(
                "Failed to create folder: {}", e
            )));
        }
    }

    audit_log(
        &mut *tx,
        &authed,
        "folder.create",
        ActionKind::Create,
        &w_id,
        Some(&ng.name.to_string()),
        None,
    )
    .await?;

    log_folder_permission_change(&mut *tx, &w_id, &ng.name, &authed.username, "create", None)
        .await?;

    tx.commit().await?;
    // After the commit: a request resolving the identity in between would cache the old folders.
    cache.invalidate_user(&authed.email);

    handle_deployment_metadata(
        &authed.email,
        &authed.username,
        &db,
        &w_id,
        DeployedObject::Folder { path: format!("f/{}", ng.name) },
        Some(format!("Folder '{}' created", ng.name)),
        true,
        None,
    )
    .await?;

    webhook.send_message(
        w_id.clone(),
        WebhookMessage::CreateFolder { workspace: w_id, name: ng.name.clone() },
    );

    Ok(format!("Created folder {}", ng.name))
}

pub async fn is_owner_api(
    authed: ApiAuthed,
    Path((_w_id, name)): Path<(String, String)>,
) -> JsonResult<bool> {
    Ok(Json(is_owner(&authed, &name)))
}

use windmill_api_auth::is_owner;
pub use windmill_api_auth::require_is_owner;

async fn update_folder(
    authed: ApiAuthed,
    Extension(db): Extension<DB>,
    Extension(user_db): Extension<UserDB>,
    Extension(webhook): Extension<WebhookShared>,
    Path((w_id, name)): Path<(String, String)>,
    Json(mut ng): Json<UpdateFolder>,
) -> Result<String> {
    use sql_builder::prelude::*;
    check_scopes(&authed, || format!("folders:write:f/{}", name))?;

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

    // update_folder can also grant permissions (owners / extra_perms / default_permissioned_as),
    // so it is a sharing path and must honor the demo-workspace sharing restriction.
    if ng.owners.is_some() || ng.extra_perms.is_some() || ng.default_permissioned_as.is_some() {
        crate::check_demo_workspace_restriction(&authed, &w_id, "Sharing")?;
    }

    // `wmill sync push` resends the whole folder.meta.yaml, so an unchanged value from any
    // folder owner is accepted and left as stored.
    if let Some(rules) = ng.default_permissioned_as.as_ref() {
        if let Err(e) = require_can_set_default_permissioned_as(&authed) {
            let mut tx = user_db.clone().begin(&authed).await?;
            let current = get_folderopt(&mut tx, &w_id, &name).await?;
            tx.commit().await?;
            if current.is_some_and(|f| &f.default_permissioned_as != rules) {
                return Err(e);
            }
            ng.default_permissioned_as = None;
        }
    }

    let mut sqlb = SqlBuilder::update_table("folder");
    sqlb.and_where_eq("name", "?".bind(&name));
    sqlb.and_where_eq("workspace_id", "?".bind(&w_id));

    if let Some(display_name) = ng.display_name {
        sqlb.set("display_name", "?".bind(&display_name));
    }

    if let Some(summary) = ng.summary {
        sqlb.set("summary", "?".bind(&summary));
    }

    sqlb.set("edited_at", "now()");

    // Track whether permission-related fields are being updated
    let owners_changed = ng.owners.is_some();
    let extra_perms_changed = ng.extra_perms.is_some();
    let default_permissioned_as_changed = ng.default_permissioned_as.is_some();

    if !authed.is_admin {
        let prefixed_username = format!("u/{}", authed.username);
        if ng.owners.as_ref().is_some_and(|x| {
            !x.contains(&prefixed_username)
                && !authed.groups.iter().any(|g| x.contains(&format!("g/{g}")))
        }) {
            ng.owners.as_mut().unwrap().push(prefixed_username.clone());
            if ng.extra_perms.is_none() {
                ng.extra_perms = Some(serde_json::Value::Object(serde_json::Map::new()));
            }
            ng.extra_perms
                .as_mut()
                .unwrap()
                .as_object_mut()
                .unwrap()
                .insert(prefixed_username, serde_json::json!(true));
        }
    }
    if let Some(owners) = ng.owners {
        sqlb.set(
            "owners",
            "?".bind(&format!(
                "{{{}}}",
                owners
                    .iter()
                    .map(|x| format!("\"{x}\""))
                    .collect::<Vec<_>>()
                    .join(","),
            )),
        );
    }
    if let Some(extra_perms) = ng.extra_perms {
        if !extra_perms.is_object() {
            return Err(windmill_common::error::Error::BadRequest(format!(
                "extra_perms must be an object, received {}",
                extra_perms.to_string()
            )));
        }
        sqlb.set(
            "extra_perms",
            "?".bind(&serde_json::to_string(&extra_perms).map_err(to_anyhow)?),
        );
    }

    if let Some(default_permissioned_as) = ng.default_permissioned_as.as_ref() {
        validate_default_permissioned_as(default_permissioned_as)?;
        sqlb.set(
            "default_permissioned_as",
            "?".bind(&serde_json::to_string(default_permissioned_as).map_err(to_anyhow)?),
        );
    }

    if let Some(labels) = ng.labels.as_mut() {
        dedup_labels(labels);
        if labels.is_empty() {
            // normalize cleared labels to NULL so the field stays out of API/tarball output
            sqlb.set("labels", "NULL");
        } else {
            sqlb.set(
                "labels",
                "?".bind(&format!(
                    "{{{}}}",
                    labels
                        .iter()
                        .map(|x| format!("\"{}\"", x.replace('\\', "\\\\").replace('"', "\\\"")))
                        .collect::<Vec<_>>()
                        .join(","),
                )),
            );
        }
    }

    sqlb.returning("*");

    let mut tx = user_db.begin(&authed).await?;

    let sql = sqlb
        .sql()
        .map_err(|e| error::Error::internal_err(e.to_string()))?;
    let nfolder = sqlx::query_as::<_, Folder>(&sql)
        .fetch_optional(&mut *tx)
        .await?;

    let nfolder = nfolder.ok_or_else(|| {
        windmill_common::error::Error::NotAuthorized(format!(
            "You are not an owner of {} and hence cannot modify it",
            name
        ))
    })?;

    if let Some(extra_perms) = nfolder.extra_perms.as_object() {
        for o in nfolder.owners {
            if !extra_perms
                .get(&o)
                .and_then(|x| x.as_bool())
                .unwrap_or(false)
            {
                return Err(windmill_common::error::Error::BadRequest(format!(
                    "Owner {} would not have permission to write to folder and that is an invalid state",
                    o
                )));
            }
        }
    }

    audit_log(
        &mut *tx,
        &authed,
        "folder.update",
        ActionKind::Update,
        &w_id,
        Some(&name.to_string()),
        None,
    )
    .await?;

    // Log permission changes if owners or extra_perms were updated
    if owners_changed {
        log_folder_permission_change(
            &mut *tx,
            &w_id,
            &name,
            &authed.username,
            "update_owners",
            None,
        )
        .await?;
    }
    if extra_perms_changed {
        log_folder_permission_change(&mut *tx, &w_id, &name, &authed.username, "update_acl", None)
            .await?;
    }
    if default_permissioned_as_changed {
        let rules_json =
            serde_json::to_string(&nfolder.default_permissioned_as).unwrap_or_default();
        audit_log(
            &mut *tx,
            &authed,
            "folder.update_default_permissioned_as",
            ActionKind::Update,
            &w_id,
            Some(&name.to_string()),
            Some([("default_permissioned_as", rules_json.as_str())].into()),
        )
        .await?;
    }

    tx.commit().await?;

    handle_deployment_metadata(
        &authed.email,
        &authed.username,
        &db,
        &w_id,
        DeployedObject::Folder { path: format!("f/{}", name) },
        Some(format!("Folder '{}' updated", name)),
        true,
        None,
    )
    .await?;

    webhook.send_message(
        w_id.clone().clone(),
        WebhookMessage::UpdateFolder { workspace: w_id, name: name.to_owned() },
    );

    Ok(format!("Updated folder {}", name))
}

pub async fn get_folderopt<'c>(
    db: &mut Transaction<'c, Postgres>,
    w_id: &str,
    name: &str,
) -> Result<Option<Folder>> {
    let folderopt = sqlx::query_as!(
        Folder,
        "SELECT workspace_id, name, display_name, owners, extra_perms, summary, created_by, edited_at, default_permissioned_as, labels FROM folder WHERE name = $1 AND workspace_id = $2",
        name,
        w_id
    )
    .fetch_optional(&mut **db)
    .await?;
    Ok(folderopt)
}

async fn get_folder(
    authed: ApiAuthed,
    Extension(user_db): Extension<UserDB>,
    Path((w_id, name)): Path<(String, String)>,
) -> JsonResult<Folder> {
    check_scopes(&authed, || format!("folders:read:f/{}", name))?;
    let mut tx = user_db.begin(&authed).await?;

    let folder = not_found_if_none(get_folderopt(&mut tx, &w_id, &name).await?, "Folder", &name)?;

    tx.commit().await?;
    Ok(Json(folder))
}

async fn exists_folder(
    authed: ApiAuthed,
    Extension(db): Extension<DB>,
    Path((w_id, name)): Path<(String, String)>,
) -> JsonResult<bool> {
    check_scopes(&authed, || format!("folders:read:f/{}", name))?;
    let exists = sqlx::query_scalar!(
        "SELECT EXISTS(SELECT 1 FROM folder WHERE name = $1 AND workspace_id = $2)",
        name,
        w_id
    )
    .fetch_one(&db)
    .await?
    .unwrap_or(false);

    Ok(Json(exists))
}

#[derive(Serialize)]
struct FolderUsage {
    pub scripts: i64,
    pub schedules: i64,
    pub flows: i64,
    pub apps: i64,
    pub resources: i64,
    pub agents: i64,
    pub variables: i64,
}
async fn get_folder_usage(
    authed: ApiAuthed,
    Extension(user_db): Extension<UserDB>,
    Path((w_id, name)): Path<(String, String)>,
) -> JsonResult<FolderUsage> {
    check_scopes(&authed, || format!("folders:read:f/{}", name))?;
    let mut tx = user_db.begin(&authed).await?;

    let scripts = sqlx::query_scalar!(
        "SELECT count(path) FROM script WHERE path LIKE 'f/' || $1 || '%' AND archived IS false AND workspace_id = $2",
        name,
        w_id
    )
    .fetch_one(&mut *tx)
    .await?
    .unwrap_or(0);

    let schedules = sqlx::query_scalar!(
        "SELECT count(path) FROM schedule WHERE path LIKE 'f/' || $1 || '%'  AND workspace_id = $2",
        name,
        w_id
    )
    .fetch_one(&mut *tx)
    .await?
    .unwrap_or(0);

    let flows = sqlx::query_scalar!(
        "SELECT count(path) FROM flow WHERE path LIKE 'f/' || $1 || '%' AND archived IS false AND workspace_id = $2",
        name,
        w_id
    )
    .fetch_one(&mut *tx)
    .await?
    .unwrap_or(0);

    let apps = sqlx::query_scalar!(
        "SELECT count(path) FROM app WHERE path LIKE 'f/' || $1 || '%'  AND workspace_id = $2",
        name,
        w_id
    )
    .fetch_one(&mut *tx)
    .await?
    .unwrap_or(0);

    let raw_apps = sqlx::query_scalar!(
        "SELECT count(path) FROM raw_app WHERE path LIKE 'f/' || $1 || '%'  AND workspace_id = $2",
        name,
        w_id
    )
    .fetch_one(&mut *tx)
    .await?
    .unwrap_or(0);

    // A saved AI agent is an `ai_agent` resource, but it is listed and used as an item of
    // its own, so it is counted apart rather than among the credentials.
    let agents = sqlx::query_scalar!(
        "SELECT count(path) FROM resource WHERE path LIKE 'f/' || $1 || '%' AND resource_type = 'ai_agent' AND workspace_id = $2",
        name,
        w_id
    )
    .fetch_one(&mut *tx)
    .await?
    .unwrap_or(0);

    let resources = sqlx::query_scalar!(
        "SELECT count(path) FROM resource WHERE path LIKE 'f/' || $1 || '%' AND resource_type IS DISTINCT FROM 'ai_agent' AND workspace_id = $2",
        name,
        w_id
    )
    .fetch_one(&mut *tx)
    .await?
    .unwrap_or(0);

    let variables = sqlx::query_scalar!(
        "SELECT count(path) FROM variable WHERE path LIKE 'f/' || $1 || '%'  AND workspace_id = $2",
        name,
        w_id
    )
    .fetch_one(&mut *tx)
    .await?
    .unwrap_or(0);

    tx.commit().await?;
    Ok(Json(FolderUsage {
        scripts,
        flows,
        schedules,
        apps: apps + raw_apps,
        resources,
        agents,
        variables,
    }))
}

async fn delete_folder(
    authed: ApiAuthed,
    Extension(db): Extension<DB>,
    Extension(user_db): Extension<UserDB>,
    Extension(webhook): Extension<WebhookShared>,
    Path((w_id, name)): Path<(String, String)>,
) -> Result<String> {
    check_scopes(&authed, || format!("folders:write:f/{}", name))?;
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

    not_found_if_none(get_folderopt(&mut tx, &w_id, &name).await?, "Folder", &name)?;

    // See the same call in `delete_group`: a freed name must not stay in a tenant list.
    windmill_common::workspaces::remove_datatable_tenant_in_workspace(
        &mut tx,
        &w_id,
        &format!("f/{name}"),
    )
    .await?;

    let del = sqlx::query_scalar!(
        "DELETE FROM folder WHERE name = $1 AND workspace_id = $2 RETURNING 1",
        name,
        w_id
    )
    .fetch_optional(&mut *tx)
    .await?
    .flatten();

    if del.is_none() {
        return Err(windmill_common::error::Error::NotAuthorized(format!(
            "Not authorized to delete folder {}",
            name
        )));
    }

    audit_log(
        &mut *tx,
        &authed,
        "folder.delete",
        ActionKind::Delete,
        &w_id,
        Some(&name.to_string()),
        None,
    )
    .await?;
    tx.commit().await?;

    handle_deployment_metadata(
        &authed.email,
        &authed.username,
        &db,
        &w_id,
        DeployedObject::Folder { path: format!("f/{}", name) },
        Some(format!("Folder '{}' deleted", name)),
        true,
        None,
    )
    .await?;

    webhook.send_message(
        w_id.clone(),
        WebhookMessage::DeleteFolder { workspace: w_id, name: name.clone() },
    );

    Ok(format!("delete folder at name {}", name))
}

async fn add_owner(
    authed: ApiAuthed,
    Extension(user_db): Extension<UserDB>,
    Extension(db): Extension<DB>,
    Extension(webhook): Extension<WebhookShared>,
    Path((w_id, name)): Path<(String, String)>,
    Json(Owner { owner, .. }): Json<Owner>,
) -> Result<String> {
    check_scopes(&authed, || format!("folders:write:f/{}", name))?;
    crate::check_demo_workspace_restriction(&authed, &w_id, "Sharing")?;
    let mut tx = user_db.begin(&authed).await?;

    not_found_if_none(get_folderopt(&mut tx, &w_id, &name).await?, "Folder", &name)?;
    require_is_owner(&authed, &name)?;

    sqlx::query!(
        "UPDATE folder SET owners = array_append(owners::text[], $1) WHERE name = $2 AND workspace_id = $3 AND NOT $1 = ANY(owners) RETURNING name",
        owner,
        &name,
        &w_id,
    )
    .fetch_optional(&mut *tx)
    .await?;

    validate_owner(&owner)?;
    sqlx::query(
        "UPDATE folder SET extra_perms = jsonb_set(extra_perms, array[$4]::text[], to_jsonb($1), \
         true) WHERE name = $2 AND workspace_id = $3 RETURNING extra_perms",
    )
    .bind(true)
    .bind(&name)
    .bind(&w_id)
    .bind(&owner)
    .fetch_optional(&mut *tx)
    .await?;

    audit_log(
        &mut *tx,
        &authed,
        "folder.add_owner",
        ActionKind::Update,
        &w_id,
        Some(&name.to_string()),
        Some([("owner", owner.as_str())].into()),
    )
    .await?;

    log_folder_permission_change(
        &mut *tx,
        &w_id,
        &name,
        &authed.username,
        "grant_admin",
        Some(&owner),
    )
    .await?;

    tx.commit().await?;

    handle_deployment_metadata(
        &authed.email,
        &authed.username,
        &db,
        &w_id,
        DeployedObject::Folder { path: format!("f/{}", name) },
        Some(format!("Folder '{}' changed permissions", name)),
        true,
        None,
    )
    .await?;

    webhook.send_message(
        w_id.clone(),
        WebhookMessage::UpdateFolder { workspace: w_id, name: name.clone() },
    );

    Ok(format!("Added {} to folder {}", owner, name))
}

async fn remove_owner(
    authed: ApiAuthed,
    Extension(user_db): Extension<UserDB>,
    Extension(db): Extension<DB>,
    Extension(webhook): Extension<WebhookShared>,
    Path((w_id, name)): Path<(String, String)>,
    Json(Owner { owner, write }): Json<Owner>,
) -> Result<String> {
    check_scopes(&authed, || format!("folders:write:f/{}", name))?;
    // remove_owner with a `write` value is a grant path: it jsonb_set's the owner's
    // permission level into extra_perms (only write=None is a pure revoke), so the
    // demo-workspace sharing restriction must apply when a level is being set.
    if write.is_some() {
        crate::check_demo_workspace_restriction(&authed, &w_id, "Sharing")?;
    }

    let mut tx = user_db.begin(&authed).await?;

    not_found_if_none(get_folderopt(&mut tx, &w_id, &name).await?, "Folder", &name)?;
    require_is_owner(&authed, &name)?;
    validate_owner(&owner)?;

    let folder = sqlx::query!(
        "UPDATE folder SET owners = array_remove(owners, $1::varchar) WHERE name = $2 AND workspace_id = $3 AND $1 = ANY(owners) RETURNING name",
        owner,
        &name,
        &w_id,
    )
    .fetch_optional(&mut *tx)
    .await?;

    if folder.is_none() && write.is_none() {
        return Ok(format!(
            "Owner {} is already not a member of folder {}",
            owner, name
        ));
    }

    if let Some(write) = write {
        let old_write = sqlx::query_scalar::<_, Option<bool>>(
            "UPDATE folder SET extra_perms = jsonb_set(extra_perms, array[$4]::text[], to_jsonb($1), \
             true) FROM (SELECT (extra_perms->>$4)::boolean as old_val FROM folder WHERE name = $2 AND workspace_id = $3) old \
             WHERE name = $2 AND workspace_id = $3 RETURNING old.old_val"
        )
        .bind(write)
        .bind(&name)
        .bind(&w_id)
        .bind(&owner)
        .fetch_optional(&mut *tx)
        .await?
        .flatten();

        if folder.is_none() && old_write.is_none_or(|ow| ow == write) {
            return Ok(format!(
                "Owner {} is already not a member of folder {} and write permission was already {}",
                owner, name, write
            ));
        }
    }

    audit_log(
        &mut *tx,
        &authed,
        "folder.remove_owner",
        ActionKind::Update,
        &w_id,
        Some(&name.to_string()),
        Some([("owner", owner.as_str())].into()),
    )
    .await?;

    let change_type = match write {
        Some(true) => "grant_writer_only",
        Some(false) => "grant_viewer_only",
        None => "revoke_all",
    };
    log_folder_permission_change(
        &mut *tx,
        &w_id,
        &name,
        &authed.username,
        change_type,
        Some(&owner),
    )
    .await?;

    tx.commit().await?;

    handle_deployment_metadata(
        &authed.email,
        &authed.username,
        &db,
        &w_id,
        DeployedObject::Folder { path: format!("f/{}", name) },
        Some(format!("Folder '{}' changed permissions", name)),
        true,
        None,
    )
    .await?;

    webhook.send_message(
        w_id.clone(),
        WebhookMessage::UpdateFolder { workspace: w_id, name: name.clone() },
    );

    Ok(format!("Removed {} to folder {}", owner, name))
}

pub async fn log_folder_permission_change<'c, E: sqlx::Executor<'c, Database = Postgres>>(
    db: E,
    workspace_id: &str,
    folder_name: &str,
    changed_by: &str,
    change_type: &str,
    affected: Option<&str>,
) -> Result<()> {
    sqlx::query!(
        "INSERT INTO folder_permission_history
         (workspace_id, folder_name, changed_by, change_type, affected)
         VALUES ($1, $2, $3, $4, $5)",
        workspace_id,
        folder_name,
        changed_by,
        change_type,
        affected
    )
    .execute(db)
    .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folder_name_allows_hyphens() {
        // #8474: hyphens are valid in folder names, consistent with owner/path
        // validation (which already permits them) and with folders created via
        // the CLI / by deploying to an `f/<folder>/...` path.
        assert!(VALID_FOLDER_NAME.is_match("folder-name"));
        assert!(VALID_FOLDER_NAME.is_match("foo_bar"));
        assert!(VALID_FOLDER_NAME.is_match("Foo123"));
        // Disallowed characters are still rejected.
        assert!(!VALID_FOLDER_NAME.is_match("foo/bar"));
        assert!(!VALID_FOLDER_NAME.is_match("foo bar"));
        assert!(!VALID_FOLDER_NAME.is_match(""));
    }
}
