/*
 * Author: Ruben Fiszel
 * Copyright: Windmill Labs, Inc 2024
 * This file and its contents are licensed under the AGPLv3 License.
 * Please see the included NOTICE for copyright information and
 * LICENSE-AGPL for a copy of the license.
 */

use crate::db::{ApiAuthed, DB};
use crate::utils::{build_scope_path_predicate, check_scopes};

use axum::{
    extract::{Extension, Path, Query},
    routing::{get, post},
    Json, Router,
};
use serde::{Deserialize, Serialize};
use windmill_api_flows::flows::validate_operator_flow;
use windmill_audit::{audit_oss::audit_log, ActionKind};
use windmill_common::roles::AuthorLevel;
use windmill_common::workspaces::BuilderKind;
use windmill_common::{
    db::UserDB,
    error::{Error, Result},
    flows::FlowValue,
    user_drafts::{DraftUserRef, UserDraftItemKind, ENCRYPTED_DRAFT_PREFIX},
    users::resolve_username_to_email,
    utils::{check_proper_path, require_admin, strip_json_nul},
    variables::{build_crypt, encrypt},
    workspaces::operator_can_draft,
};

pub fn workspaced_service() -> Router {
    Router::new()
        .route("/list", get(list_drafts))
        .route("/get/{kind}/{*path}", get(get_draft_for_user))
        .route("/get_own/{kind}/{*path}", get(get_own_draft))
        .route("/update/{kind}/{*path}", post(update_draft))
        .route(
            "/delete_for_user/{kind}/{*path}",
            post(delete_draft_for_user),
        )
        .route("/move/{kind}/{*path}", post(move_draft))
        .route("/migrate_legacy/{kind}/{*path}", post(migrate_legacy_draft))
        .route("/transfer", post(transfer_drafts))
        .route("/linked", post(linked_drafts))
}

#[derive(Deserialize)]
struct LinkedFlow {
    value: FlowValue,
}

/// What a test run would execute: a flow, and workspace scripts named by path.
#[derive(Deserialize)]
struct LinkedDraftsRequest {
    flow: Option<LinkedFlow>,
    #[serde(default)]
    scripts: Vec<String>,
}

/// The caller's drafts a `use_drafts` test run of the request would use.
async fn linked_drafts(
    authed: ApiAuthed,
    Extension(db): Extension<DB>,
    Extension(user_db): Extension<UserDB>,
    Path(w_id): Path<String>,
    Json(req): Json<LinkedDraftsRequest>,
) -> Result<Json<Vec<crate::draft_overlay::LinkedDraft>>> {
    let mut overlay = crate::draft_overlay::DraftOverlay::new(&authed, &db, &user_db, &w_id);
    // The same role gates as the previews that run them: a flow preview takes script drafts only
    // for a full flow builder, an app preview only for a role that may code.
    let caps = windmill_common::roles::caller_capabilities(&db, &w_id, &authed).await?;
    let flows_level = caps.level(BuilderKind::Flows);
    if let Some(mut flow) = req.flow.filter(|_| flows_level != AuthorLevel::None) {
        overlay
            .overlay_flow(&mut flow.value, flows_level == AuthorLevel::Full)
            .await?;
    }
    for path in req.scripts.iter().filter(|_| caps.code) {
        overlay.script_code(path).await?;
    }
    Ok(Json(overlay.used.into_iter().collect()))
}

#[derive(Serialize, sqlx::FromRow)]
pub struct DraftListItem {
    pub kind: UserDraftItemKind,
    pub path: String,
    /// Best-effort, read from the draft JSON's `summary` field when present, or its
    /// `description` for an agent's draft.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
    /// User-typed friendly path read from the draft JSON's `draft_path` (set by
    /// the editors when it differs from the storage path, e.g. a never-deployed
    /// item parked at `u/{user}/draft_{uuid}`). `None` when absent. Lets the
    /// review page show the friendly name instead of the storage path, like the
    /// home-page list endpoints.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub draft_path: Option<String>,
    /// A `resource` draft's type: the deployed row's, which a deploy keeps, else the one the
    /// draft names. Tells an agent's draft apart without reading each one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub resource_type: Option<String>,
    /// No deployed counterpart exists at this path — the draft is the whole
    /// item. Kinds without a per-path backing table report `true`.
    pub draft_only: bool,
    /// The listed row is a legacy workspace-level draft (`email IS NULL`),
    /// predating the per-user drafts migration. Only `true` when no per-user
    /// row exists at this (path, kind) — the DISTINCT ON prefers an owned row.
    pub legacy_draft: bool,
    pub created_at: chrono::DateTime<chrono::Utc>,
    /// All draft authors at this `(path, kind)`, for the shared full-page-editor
    /// kinds (script/flow/app/raw_app) only — feeds the home-page-style owner
    /// circles on the review page. `None` for drawer kinds, which keep their
    /// drafts private.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub draft_users: Option<sqlx::types::Json<Vec<DraftUserRef>>>,
    /// Whether the authed user may deploy/discard this draft — the same check
    /// the deploy/discard endpoints enforce. Computed per row after the query,
    /// so it defaults to `false` when read from the row.
    #[sqlx(default)]
    pub can_write: bool,
    /// `true` when this draft is identical (jsonb-equal) to the parent's draft at
    /// the same (path, kind, owner). `None` unless the request passed a valid
    /// `compare_to_workspace`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub unchanged_from_parent: Option<bool>,
    /// The listed row belongs to the authed user (own draft or the legacy
    /// no-owner row) and is therefore actionable by them. Always `true` in the
    /// default (own-drafts) listing; only meaningful with `all_users=true`,
    /// where other users' rows surface as `false` (view-only — you can't deploy
    /// someone else's draft).
    pub mine: bool,
}

#[derive(Deserialize)]
pub struct ListDraftsQuery {
    /// List every draft in the workspace (all users), not just the authed
    /// user's own + legacy rows. Other users' rows come back with `mine=false`.
    pub all_users: Option<bool>,
    /// A fork passes its parent workspace id here to have each row flagged with
    /// `unchanged_from_parent`. Honored only when it is this workspace's actual
    /// `parent_workspace_id` (enforced in `list_drafts`).
    pub compare_to_workspace: Option<String>,
}

/// Every draft the authed user has in this workspace, across all kinds — the
/// single source for the "Review & deploy drafts" page and the home-page
/// draft-count banner. One query over `draft`; `draft_only` is computed per
/// kind against the deployed table.
async fn list_drafts(
    authed: ApiAuthed,
    Extension(db): Extension<DB>,
    Extension(user_db): Extension<UserDB>,
    Path(w_id): Path<String>,
    Query(query): Query<ListDraftsQuery>,
) -> Result<Json<Vec<DraftListItem>>> {
    let all_users = query.all_users.unwrap_or(false);
    let in_scope = build_scope_path_predicate(&authed, "drafts", "read");
    // Only honor `compare_to_workspace` when it is genuinely this workspace's
    // parent (a fork comparing against its source). Any other value is dropped
    // so the value-equality subquery can't be used to probe an unrelated
    // workspace's draft contents.
    let compare_to_workspace = match &query.compare_to_workspace {
        Some(candidate) => {
            let parent: Option<String> = sqlx::query_scalar::<_, Option<String>>(
                "SELECT parent_workspace_id FROM workspace WHERE id = $1",
            )
            .bind(&w_id)
            .fetch_optional(&db)
            .await?
            .flatten();
            if parent.as_deref() == Some(candidate.as_str()) {
                Some(candidate.clone())
            } else {
                None
            }
        }
        None => None,
    };
    let mut rows = sqlx::query_as::<_, DraftListItem>(&list_drafts_query(all_users))
        .bind(&w_id)
        .bind(&authed.email)
        .bind(&compare_to_workspace)
        .fetch_all(&db)
        .await?;
    rows.retain(|row| in_scope(&row.path));
    // Per-row permission gating:
    //  - own drafts (incl. legacy no-owner rows, `mine = true`): the actionable
    //    gate is write permission — run the exact check deploy/discard enforce so
    //    the UI never offers an action that would 403.
    //  - other users' drafts (only present with `all_users`, `mine = false`): the
    //    UI never lets you act on them (`isSelectable` requires `mine`), so skip
    //    the write probe (`can_write = false`) and instead require READ access —
    //    otherwise the broadened listing would disclose the path/summary/authors
    //    of items the caller can't see. Unreadable rows are dropped, mirroring the
    //    `require_can_read_path` gate on `/drafts/get`.
    // The folder set is refreshed once here, so the per-row read checks need not each
    // refresh it for every draft in a folder the caller cannot read.
    let unknown_folder = rows.iter().find(|row| {
        !row.mine
            && row.path.strip_prefix("f/").is_some_and(|rest| {
                let folder = rest.split('/').next().unwrap_or_default();
                !authed.folders.iter().any(|(name, _, _)| name == folder)
            })
    });
    let authed = match unknown_folder {
        Some(_) => with_current_folders(authed, &w_id, &db).await?,
        None => authed,
    };
    let mut out = Vec::with_capacity(rows.len());
    for mut row in rows {
        if row.mine {
            row.can_write =
                match require_can_write_path(&authed, &db, &user_db, &w_id, row.kind, &row.path)
                    .await
                {
                    Ok(()) => true,
                    // A stored draft can sit at an unwritable path — unauthorized,
                    // refused to an operator (`PermissionDenied`), or malformed
                    // (`BadRequest`; the `draft` table has no path constraint).
                    // Either way it's not writable, and one bad row must not fail
                    // the whole listing.
                    Err(Error::NotAuthorized(_))
                    | Err(Error::PermissionDenied(_))
                    | Err(Error::BadRequest(_)) => false,
                    Err(e) => return Err(e),
                };
            out.push(row);
        } else {
            // `require_can_read_path` denies with `NotFound` (it hides existence)
            // and, for some paths, `NotAuthorized` — both mean "not visible to the
            // caller", so drop the row. Any other error is a real failure.
            match require_can_read_path(&authed, None, &user_db, &w_id, row.kind, &row.path).await {
                Ok(()) => {
                    row.can_write = false;
                    out.push(row);
                }
                Err(Error::NotFound(_)) | Err(Error::NotAuthorized(_)) => {}
                Err(e) => return Err(e),
            }
        }
    }
    Ok(Json(out))
}

/// Build the `list_drafts` SQL, generating the `draft_only` CASE from
/// `deployed_table()` (shared single source — can't drift from the access
/// check). Table names come from the closed enum, never user input. Kinds
/// with no path-keyed table get no arm and fall to `ELSE true`.
/// `$1` = workspace_id, `$2` = email, `$3` = the parent workspace to compare
/// against (nullable; drives `unchanged_from_parent`). With `all_users` the
/// owner filter is dropped so every workspace draft is listed (others' rows get
/// `mine=false`).
fn list_drafts_query(all_users: bool) -> String {
    let mut case = String::from("CASE d.typ::text\n");
    for kind in UserDraftItemKind::ALL {
        let Some(table) = kind.deployed_table() else {
            continue;
        };
        // `script` rows are soft-deleted — a deleted script counts as "not
        // deployed". No other backing table has a `deleted` flag.
        let extra = if matches!(kind, UserDraftItemKind::Script) {
            " AND t.deleted = false"
        } else {
            ""
        };
        case.push_str(&format!(
            "  WHEN '{}' THEN NOT EXISTS(SELECT 1 FROM {} t WHERE t.workspace_id = d.workspace_id AND t.path = d.path{})\n",
            kind.as_str(),
            table,
            extra
        ));
    }
    case.push_str("  ELSE true\nEND");
    // Owner circles, mirroring the home-page list subquery (see apps.rs): every
    // draft author at this (path, kind), legacy NULL-email row surfaced as a
    // null username. Restricted to the shared full-page-editor kinds — drawer
    // kinds keep their drafts private, so we never reveal their authors.
    // A superadmin authoring in a workspace they are not a member of has no `usr`
    // row: fall back to their instance-derived username (`password.username`), or
    // their email when derivation is disabled (`password.username` is NULL). This
    // keeps the raw email out of the payload whenever a derived username exists.
    // A null username means the legacy row downstream, so an owner that resolves to
    // no name at all — an external JWT's subject has neither row — is dropped rather
    // than surfaced as a second legacy entry.
    let draft_users = r#"CASE WHEN d.typ::text IN ('script', 'flow', 'app', 'raw_app') THEN (
                      SELECT json_agg(json_build_object('username', COALESCE(u.username, p.username, CASE WHEN p.email IS NOT NULL THEN du.email END))
                                      ORDER BY COALESCE(u.username, p.username, CASE WHEN p.email IS NOT NULL THEN du.email END) NULLS LAST)
                      FROM draft du
                      LEFT JOIN usr u ON u.workspace_id = du.workspace_id AND u.email = du.email
                      LEFT JOIN password p ON p.email = du.email AND p.super_admin = true
                      WHERE du.workspace_id = d.workspace_id AND du.path = d.path AND du.typ = d.typ
                        AND (du.email IS NULL OR u.username IS NOT NULL OR p.email IS NOT NULL)
                    ) ELSE NULL END"#;
    // Default lists the user's own drafts AND the legacy NULL-email rows; with
    // `all_users` the filter is dropped to list every workspace draft.
    let owner_filter = if all_users {
        ""
    } else {
        " AND (d.email = $2 OR d.email IS NULL)"
    };
    // `DISTINCT ON (d.path, d.typ)` keeps one row per item; the ORDER BY
    // priority below picks the user's own row first, then the legacy NULL row,
    // then (only with `all_users`) another user's row. `mine`/`legacy_draft`
    // describe that kept row.
    format!(
        r#"SELECT DISTINCT ON (d.path, d.typ)
                  d.path,
                  d.typ AS kind,
                  d.created_at,
                  -- An agent's summary is its resource's description.
                  CASE WHEN rt.resource_type = 'ai_agent'
                       THEN d.value ->> 'description'
                       ELSE d.value ->> 'summary' END AS summary,
                  rt.resource_type,
                  {draft_users} AS draft_users,
                  -- Friendly typed path, by kind (mirrors the home-page list
                  -- endpoints): scripts and agents bind the Path widget to the
                  -- item's own `path`, so it round-trips through the draft JSON's `path`;
                  -- flows/apps/raw-apps carry a separate `draft_path`. NULLIF
                  -- drops it when empty or equal to the storage path.
                  NULLIF(
                    NULLIF(
                      CASE WHEN d.typ::text = 'script' OR rt.resource_type = 'ai_agent'
                           THEN d.value ->> 'path'
                           ELSE d.value ->> 'draft_path' END,
                      ''),
                    d.path
                  ) AS draft_path,
                  (d.email IS NULL) AS legacy_draft,
                  (d.email = $2 OR d.email IS NULL) AS mine,
                  {case} AS draft_only,
                  -- value is a `json` column (no `=` operator), so compare as jsonb.
                  CASE WHEN $3::text IS NULL THEN NULL::bool
                       ELSE EXISTS(
                         SELECT 1 FROM draft pd
                         WHERE pd.workspace_id = $3
                           AND pd.path = d.path
                           AND pd.typ = d.typ
                           AND pd.email IS NOT DISTINCT FROM d.email
                           AND pd.value::jsonb = d.value::jsonb
                       )
                  END AS unchanged_from_parent
           FROM draft d
           LEFT JOIN LATERAL (
             SELECT COALESCE(
               (SELECT r.resource_type FROM resource r
                WHERE r.workspace_id = d.workspace_id AND r.path = d.path),
               d.value ->> 'resource_type') AS resource_type
             WHERE d.typ = 'resource'
           ) rt ON true
           WHERE d.workspace_id = $1{owner_filter}
           ORDER BY d.path, d.typ,
                    CASE WHEN d.email = $2 THEN 0 WHEN d.email IS NULL THEN 1 ELSE 2 END"#
    )
}

#[derive(Deserialize, Debug)]
pub struct SaveDraftRequest {
    /// Draft content to save. `null` (or omitted) signals a delete — the
    /// row is removed under the same conflict rules as an upsert.
    #[serde(default)]
    pub value: Option<sqlx::types::Json<Box<serde_json::value::RawValue>>>,
    /// Client's last known sync timestamp. When present and `force` is false,
    /// the save is rejected if the server's `created_at` is more recent
    /// (another writer moved the row forward). Omit on a first save.
    #[serde(default)]
    pub last_sync: Option<chrono::DateTime<chrono::Utc>>,
    /// Skip the conflict check and unconditionally overwrite the server
    /// copy. Use after the client has resolved the conflict locally.
    #[serde(default)]
    pub force: bool,
    /// Delete-only: target the legacy workspace-level row (`email IS NULL`)
    /// rather than the authed user's row. An upsert ignores it (always writes
    /// the user's own row). Lets the review page discard a legacy draft, which
    /// the email-scoped delete otherwise can't reach.
    #[serde(default)]
    pub legacy: bool,
    /// Upsert-only override for the stored `created_at`. Normal saves omit it
    /// and the row is stamped `now()`; the localStorage→DB migration passes the
    /// draft's original write time (or epoch 0 when unknown) so migrated drafts
    /// keep their age instead of all resurfacing to the top as freshly created.
    #[serde(default)]
    pub created_at: Option<chrono::DateTime<chrono::Utc>>,
}

#[derive(Serialize, Debug)]
#[serde(rename_all = "lowercase")]
pub enum SaveDraftStatus {
    Saved,
    Conflict,
}

#[derive(Serialize, Debug)]
pub struct SaveDraftResponse {
    pub status: SaveDraftStatus,
    /// On `saved`: when the change was applied (client remembers it as the
    /// next `last_sync`). On `conflict`: the existing row's `created_at`.
    pub current_timestamp: chrono::DateTime<chrono::Utc>,
    /// `saved` only: where the write landed. Differs from the URL path when the item
    /// had moved away from it; the editor follows it there. Absent when a delete found
    /// nothing to remove and the caller cannot read the path it moved to.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
}

/// The version a draft forked from, as the editors write it into `draft.value`.
/// Each kind names it differently and only one is ever set.
#[derive(Deserialize)]
struct DraftBaseVersion {
    /// Scripts: hex-encoded script hash.
    #[serde(default)]
    parent_hash: Option<String>,
    /// Flows: `flow_version.id`.
    #[serde(default)]
    version_id: Option<i64>,
    /// Apps / raw apps: `app_version.id`.
    #[serde(default)]
    parent_version: Option<i64>,
}

impl DraftBaseVersion {
    /// The base as the `draft.base` column stores it: one opaque text id whatever
    /// the kind, so a reader compares it to the head without knowing the kind's
    /// own field name or type.
    fn as_text(&self, kind: UserDraftItemKind) -> Option<String> {
        use UserDraftItemKind::*;
        match kind {
            Script => self.parent_hash.clone(),
            Flow => self.version_id.map(|v| v.to_string()),
            _ => self.parent_version.map(|v| v.to_string()),
        }
    }
}

/// The version this draft forked from, or `None` when it has none — a kind
/// that keeps no lineage, a malformed payload, or a draft that was never forked
/// from a deploy. Pure: no queries.
fn draft_lineage(kind: UserDraftItemKind, value: &str) -> Option<DraftBaseVersion> {
    use UserDraftItemKind::*;
    if !matches!(kind, Script | Flow | App | RawApp) {
        return None;
    }
    let base = serde_json::from_str::<DraftBaseVersion>(value).ok()?;
    let has_base = match kind {
        Script => base
            .parent_hash
            .as_deref()
            .and_then(|h| windmill_common::scripts::to_i64(h).ok())
            .is_some(),
        Flow => base.version_id.is_some(),
        _ => base.parent_version.is_some(),
    };
    has_base.then_some(base)
}

/// A role that composes but does not author in full is held to the composition-only rules on
/// its drafts as on its deploys. `value` is the draft text as stored or about to be.
async fn validate_composed_draft(
    authed: &ApiAuthed,
    db: &DB,
    user_db: &UserDB,
    w_id: &str,
    kind: UserDraftItemKind,
    path: &str,
    value: &str,
) -> Result<()> {
    let caps = windmill_common::roles::caller_capabilities(db, w_id, authed).await?;
    if caps.flows == AuthorLevel::Compose && kind == UserDraftItemKind::Flow {
        #[derive(Deserialize)]
        struct FlowDraft {
            #[serde(default)]
            value: FlowValue,
            schema: Option<Box<serde_json::value::RawValue>>,
            tag: Option<String>,
        }
        // The text as stored, NULs stripped: a stripped NUL can rename a key into one this
        // check reads.
        let draft: FlowDraft = serde_json::from_str(&strip_json_nul(value))
            .map_err(|e| Error::BadRequest(format!("Invalid flow draft: {e}")))?;
        validate_operator_flow(
            &draft.value,
            &draft.tag,
            draft.schema.as_deref().map(|s| s.get()),
            authed,
            db,
            user_db,
            w_id,
        )
        .await?;
    }

    // An agent draft is held to the rules of its deploy, as a flow draft is: a developer who
    // tests it in the agent editor runs its tools as themselves.
    if caps.flows != AuthorLevel::Full && kind == UserDraftItemKind::Resource {
        #[derive(Deserialize)]
        struct ResourceDraft {
            #[serde(default)]
            args: serde_json::Value,
            resource_type: Option<String>,
        }
        let draft: ResourceDraft = serde_json::from_str(&strip_json_nul(value))
            .map_err(|e| Error::BadRequest(format!("Invalid resource draft: {e}")))?;
        // Whatever type the draft names, deploying it over a deployed agent keeps the row's type.
        let is_agent = draft.resource_type.as_deref() == Some("ai_agent")
            || sqlx::query_scalar!(
                "SELECT EXISTS(SELECT 1 FROM resource WHERE workspace_id = $1 AND path = $2 AND resource_type = 'ai_agent')",
                w_id,
                path,
            )
            .fetch_one(db)
            .await?
            .unwrap_or(false);
        if is_agent {
            let hub = windmill_api_auth::composed::resolve_agent_hub_naming(
                &draft.args,
                authed,
                db,
                w_id,
            )
            .await?;
            let mut tx = user_db.clone().begin(authed).await?;
            windmill_api_auth::composed::validate_operator_agent(
                &draft.args,
                authed,
                db,
                &mut tx,
                w_id,
                &hub,
            )
            .await?;
            tx.commit().await?;
        }
    }

    // A raw-app draft carries the app value and its policy side by side.
    if caps.apps == AuthorLevel::Compose && kind == UserDraftItemKind::RawApp {
        let stripped = strip_json_nul(value);
        let draft: serde_json::Value = serde_json::from_str(&stripped)
            .map_err(|e| Error::BadRequest(format!("Invalid app draft: {e}")))?;
        let mut policy = draft
            .get("policy")
            .filter(|p| !p.is_null())
            .map(|p| serde_json::from_value::<crate::apps::Policy>(p.clone()))
            .transpose()
            .map_err(|e| Error::BadRequest(format!("Invalid app draft policy: {e}")))?;
        let raw = serde_json::value::RawValue::from_string(stripped.into_owned())
            .map_err(|e| Error::BadRequest(format!("Invalid app draft: {e}")))?;
        crate::apps::validate_operator_composed_app(
            authed,
            db,
            user_db,
            w_id,
            crate::apps::BuilderAppWrite::Draft,
            true,
            Some(&raw),
            policy.as_mut(),
        )
        .await?;
    }
    Ok(())
}

/// A draft is its owner's working copy, which their editors load as their own, so a job someone
/// else started that runs as the owner does not write one.
async fn refuse_draft_write_from_others_job(db: &DB, authed: &ApiAuthed, w_id: &str) -> Result<()> {
    if crate::apps::job_started_by_other(db, authed, w_id)
        .await?
        .is_some()
    {
        return Err(Error::PermissionDenied(
            "A job started by another user cannot write your drafts. Save drafts from the \
             editor, or deploy the item from the job instead."
                .to_string(),
        ));
    }
    Ok(())
}

/// Apply the current user's draft: non-null `value` upserts, `null` (or
/// omitted) deletes. Either way, when the existing row is newer than
/// `last_sync` (and `force` is false) the op is skipped and the response is
/// `status = conflict` + the server's current timestamp.
///
/// A save addressed to a path its item moved away from lands where the move took
/// the drafts (`draft_move`), unless the caller still has a draft of their own at
/// that path. The response names where it landed.
async fn update_draft(
    authed: ApiAuthed,
    Extension(db): Extension<DB>,
    Extension(user_db): Extension<UserDB>,
    Path((w_id, kind, path)): Path<(String, UserDraftItemKind, windmill_common::utils::StripPath)>,
    Json(req): Json<SaveDraftRequest>,
) -> Result<Json<SaveDraftResponse>> {
    let email = &authed.email;
    let url_path = path.to_path();
    check_scopes(&authed, || format!("drafts:write:{url_path}"))?;
    // Saving a draft requires write permission on the underlying path. Deleting
    // (discarding) one's OWN draft does not: the email-scoped row belongs to the
    // authed user, so they can always discard it even after losing write access
    // to the underlying item (e.g. a draft-only item whose folder perms changed).
    // The DELETE below is scoped to `email = authed.email`, so it can only ever
    // touch the caller's own row. Legacy (NULL-email) rows aren't owned by anyone
    // — they keep the write gate.
    let is_own_discard = req.value.is_none() && !req.legacy;
    // `legacy` targets the workspace-level row and is delete-only: an upsert writes the
    // caller's own row whatever it says. Every read of that rule goes through this.
    let legacy_delete = req.value.is_none() && req.legacy;
    if req.value.is_some() {
        refuse_draft_write_from_others_job(&db, &authed, &w_id).await?;
    }

    // Whose row this write is for: the caller's, or the workspace-level one on a legacy
    // DELETE (`legacy` is delete-only, so an upsert is the caller's own row either way).
    // It picks both the record that applies — an item's move (`email IS NULL`) covers the
    // legacy row too, since the same rename carried it — and the draft whose presence
    // means this path is still the write's own.
    let owner: Option<&str> = (!legacy_delete).then_some(email.as_str());
    // The caller's own draft-only move outranks the move of the deployed item. Only the
    // kinds whose value carries a deploy target are ever recorded as moved, so for the
    // rest this would be a guaranteed-empty query on the autosave hot path.
    let moved_to = match kind.typed_path_field() {
        None => None,
        Some(_) => {
            sqlx::query_scalar!(
                r#"SELECT m.new_path FROM draft_move m
           WHERE m.workspace_id = $1 AND m.typ = $2 AND m.old_path = $3
             AND (m.email IS NULL OR m.email = $4)
             AND NOT EXISTS (
                 SELECT 1 FROM draft d
                 WHERE d.workspace_id = $1 AND d.typ = $2 AND d.path = $3
                   AND d.email IS NOT DISTINCT FROM $4
             )
           ORDER BY m.email IS NULL
           LIMIT 1"#,
                &w_id,
                kind as UserDraftItemKind,
                url_path,
                owner,
            )
            .fetch_optional(&db)
            .await?
        }
    };
    let path: &str = moved_to.as_deref().unwrap_or(url_path);

    // Everything past here writes, so the gate applies from here on. Answered
    // without the path when the item moved: it may have gone somewhere the caller
    // cannot see.
    if !is_own_discard {
        match require_can_write_path(&authed, &db, &user_db, &w_id, kind, path).await {
            // Naming the move is for whoever was editing the item: it tells them why a
            // save they were already making stopped landing. Someone who cannot read the
            // path they addressed gets the plain denial, or the wording itself would
            // answer whether an item was moved away from a path they only guessed at.
            Err(Error::NotAuthorized(e)) if moved_to.is_some() => {
                return Err(Error::NotAuthorized(
                    match require_can_read_path(&authed, Some(&db), &user_db, &w_id, kind, url_path)
                        .await
                    {
                        Ok(()) => {
                            "this draft's item was moved to a path you cannot write".to_string()
                        }
                        Err(_) => e,
                    },
                ));
            }
            other => other?,
        }
    }

    if let Some(value) = &req.value {
        validate_composed_draft(&authed, &db, &user_db, &w_id, kind, path, value.0.get()).await?;
    }

    let applied = if let Some(value) = &req.value {
        // Secret variable values must never sit in `draft.value` in plaintext
        // (see `encrypt_secret_variable_value`).
        let serialized = if kind == UserDraftItemKind::Variable {
            encrypt_secret_variable_value(&db, &w_id, value.0.get()).await?
        } else {
            serde_json::to_string(value).unwrap()
        };
        // `draft.value` is a `json` column, so a U+0000 (NUL) would persist as an
        // escape and later make any `->>`/`to_jsonb` extraction raise `22P05`.
        // Strip it here so a NUL never reaches the column.
        let serialized = strip_json_nul(&serialized);
        // `base` is derived here from the value's per-kind field rather than sent
        // by the client, so every writer (editors, chat, CLI) fills it the same way.
        // Read from the sanitized text, which is what the value column gets: a NUL in the
        // lineage field otherwise costs the draft its base (the hash no longer parses),
        // leaving a draft that reads as up to date whatever the head is.
        let base = draft_lineage(kind, serialized.as_ref()).and_then(|l| l.as_text(kind));
        // Upsert. The conflict check rides on the DO UPDATE WHERE clause —
        // when the row is newer than `last_sync`, RETURNING yields nothing.
        // `created_at` defaults to `now()` but the migration overrides it ($8)
        // so a migrated draft keeps its original age instead of jumping to top.
        //
        // A moved save ($10) carries the path keys its editor had before the move.
        // One naming the path it addressed ($11) follows to where it landed; a draft
        // already there keeps the keys the move gave it. A pre-sanitizer NUL escape
        // in that draft makes `to_jsonb` raise, so it takes the incoming keys.
        sqlx::query!(
            r#"INSERT INTO draft (workspace_id, email, path, typ, value, created_at, base)
               VALUES ($1, $2, $3::text, $4,
                       CASE WHEN $10::bool
                            THEN to_json($5::text::jsonb || jsonb_strip_nulls(jsonb_build_object(
                                'path', CASE WHEN $5::text::jsonb -> 'path' = to_jsonb($11::text)
                                             THEN to_jsonb($3::text) END,
                                'draft_path', CASE WHEN $5::text::jsonb -> 'draft_path' = to_jsonb($11::text)
                                                   THEN to_jsonb($3::text) END)))
                            ELSE $5::text::json
                       END,
                       COALESCE($8::timestamptz, now()), $9)
               ON CONFLICT (workspace_id, path, typ, email) WHERE email IS NOT NULL
               DO UPDATE SET value = CASE
                                 WHEN NOT $10::bool
                                   OR position(chr(92) || 'u0000' in replace(draft.value::text, chr(92) || chr(92), '')) > 0
                                     THEN EXCLUDED.value
                                 ELSE to_json((to_jsonb(EXCLUDED.value) - 'path' - 'draft_path')
                                     || jsonb_strip_nulls(jsonb_build_object(
                                         'path', to_jsonb(draft.value) -> 'path',
                                         'draft_path', to_jsonb(draft.value) -> 'draft_path')))
                             END,
                             created_at = EXCLUDED.created_at,
                             base = EXCLUDED.base
               WHERE $7::bool = true
                  OR $6::timestamptz IS NULL
                  OR draft.created_at <= $6::timestamptz
               RETURNING path, created_at"#,
            &w_id,
            email,
            path,
            kind as UserDraftItemKind,
            serialized.as_ref(),
            req.last_sync,
            req.force,
            req.created_at,
            base.as_deref(),
            moved_to.is_some(),
            url_path,
        )
        .fetch_optional(&db)
        .await?
        .map(|r| (r.created_at, Some(r.path)))
    } else {
        // Delete, same conflict rule in the WHERE clause. Returns NULL when
        // the row was too new (conflict) OR already absent (idempotent) —
        // disambiguated below. `legacy` ($7) retargets to the NULL-email row.
        sqlx::query_scalar!(
            r#"DELETE FROM draft
               WHERE workspace_id = $1
                 AND email IS NOT DISTINCT FROM (CASE WHEN $7::bool THEN NULL::text ELSE $2 END)
                 AND path = $3
                 AND typ = $4
                 AND ($6::bool = true
                      OR $5::timestamptz IS NULL
                      OR created_at <= $5::timestamptz)
               RETURNING now() as "now!""#,
            &w_id,
            email,
            path,
            kind as UserDraftItemKind,
            req.last_sync,
            req.force,
            legacy_delete,
        )
        .fetch_optional(&db)
        .await?
        // Named for the same reason an upsert is: the editor that discarded is still on
        // the path the item left, and reloading there would land on nothing.
        .map(|ts| (ts, moved_to.clone()))
    };

    if let Some((ts, path)) = applied {
        return Ok(Json(SaveDraftResponse {
            status: SaveDraftStatus::Saved,
            current_timestamp: ts,
            path,
        }));
    }

    // No row affected: either the row was newer than `last_sync` (conflict),
    // or it was a delete with no row present (idempotent ok). Distinguished
    // by re-reading.
    let existing = sqlx::query_scalar!(
        r#"SELECT created_at FROM draft
           WHERE workspace_id = $1
             AND email IS NOT DISTINCT FROM (CASE WHEN $5::bool THEN NULL::text ELSE $2 END)
             AND path = $3 AND typ = $4"#,
        &w_id,
        email,
        path,
        kind as UserDraftItemKind,
        legacy_delete,
    )
    .fetch_optional(&db)
    .await?;

    match existing {
        Some(ts) => Ok(Json(SaveDraftResponse {
            status: SaveDraftStatus::Conflict,
            current_timestamp: ts,
            path: None,
        })),
        // Delete + nothing-was-there ⇒ report success with server's NOW().
        None => {
            let now = sqlx::query_scalar!(r#"SELECT now() as "now!""#)
                .fetch_one(&db)
                .await?;
            // A retry of a routed discard whose answer was lost lands here: the row is
            // gone but the editor is still on the path the item left, so it needs the
            // destination as much as the first attempt did. Unlike the arm above there is
            // no deleted row proving the caller ever held that draft, and an own discard
            // is not gated, so this names a path to someone who may have none of it: the
            // read gate, which is what keeps a path from being disclosed elsewhere in this
            // module. Without it, discarding at a guessed path reads `draft_move`.
            let disclosed = match moved_to {
                Some(dest) => {
                    match require_can_read_path(&authed, Some(&db), &user_db, &w_id, kind, &dest)
                        .await
                    {
                        Ok(()) => Some(dest),
                        Err(Error::NotFound(_))
                        | Err(Error::NotAuthorized(_))
                        | Err(Error::BadRequest(_)) => None,
                        Err(e) => return Err(e),
                    }
                }
                None => None,
            };
            Ok(Json(SaveDraftResponse {
                status: SaveDraftStatus::Saved,
                current_timestamp: now,
                path: disclosed,
            }))
        }
    }
}

#[derive(Deserialize)]
pub struct MoveDraftRequest {
    pub new_path: String,
    /// Also restate the draft's summary, so the same drawer that renames a
    /// deployed item can retitle a draft-only one.
    #[serde(default)]
    pub summary: Option<String>,
}

/// Relocate the authed user's own DRAFT-ONLY item. Such an item is nothing but
/// its draft row, so moving it is a rewrite of that row's path plus both path
/// keys inside its value — there is no deployed row, schedule or trigger to
/// cascade to.
///
/// The owner's own open editor follows: its next save, still addressed to the old
/// path, lands at the new one through the move record, and it is told where.
///
/// Scoped to the caller's own row on purpose: two users can each have a draft
/// at the same never-deployed path, and those are two separate items.
///
/// A DEPLOYED item must move through its own deploy endpoint instead, which
/// cascades everything that references the path and carries every draft along.
async fn move_draft(
    authed: ApiAuthed,
    Extension(db): Extension<DB>,
    Extension(user_db): Extension<UserDB>,
    Path((w_id, kind, path)): Path<(String, UserDraftItemKind, windmill_common::utils::StripPath)>,
    Json(req): Json<MoveDraftRequest>,
) -> Result<String> {
    let path = path.to_path();
    let new_path = req.new_path.as_str();
    check_scopes(&authed, || format!("drafts:write:{path}"))?;
    check_scopes(&authed, || format!("drafts:write:{new_path}"))?;
    refuse_draft_write_from_others_job(&db, &authed, &w_id).await?;
    // Only the full-page editor kinds, which is exactly the set that has a typed
    // path to rewrite. Reading the movable set off the same mapping the rewrite
    // uses keeps them from drifting apart: a resource, a variable or a trigger
    // keeps its deploy target in `value.path` with no editor to stage a rename,
    // so moving one would leave the real target naming the old location and the
    // next deploy would recreate it where it came from.
    let (Some(typed_field), Some(mirror_field)) =
        (kind.typed_path_field(), kind.mirror_path_field())
    else {
        return Err(Error::BadRequest(format!(
            "moving a {kind:?} draft is not supported — only scripts, flows and apps"
        )));
    };
    // Validate before authorizing: `require_can_write_path` is not a format check
    // (an admin returns immediately, and a user returns early inside their own
    // namespace), so without this a malformed path is stored as-is, and an over-long
    // or NUL-bearing one reaches Postgres as a raw server error. The source is a URL
    // segment and arrives decoded, so it needs the same check as the destination.
    check_proper_path(path)?;
    check_proper_path(new_path)?;
    // A summary-only edit is a legitimate use of this endpoint: the drawer edits
    // both fields, and for a draft-only script the path it posts back is the row
    // path unchanged (`list_scripts` only reports `draft_path` when it differs).
    // Returning early on the path alone would drop the new summary silently.
    if new_path == path && req.summary.is_none() {
        return Ok("unchanged".to_string());
    }
    require_can_write_path(&authed, &db, &user_db, &w_id, kind, path).await?;
    if new_path != path {
        require_can_write_path(&authed, &db, &user_db, &w_id, kind, new_path).await?;
    }

    if let Some(table) = kind.deployed_table() {
        // `table` is from the closed `deployed_table()` enum, never user input.
        // Archived and soft-deleted rows keep sitting at their path — a script
        // move archives its parent in place — so an existence check that counted
        // them would refuse a move away from, or into, a path nothing occupies.
        // `create_script_internal` resolves its own path clashes the same way.
        let archived_filter = if table == "script" {
            " AND NOT archived AND NOT deleted"
        } else {
            ""
        };
        let query = format!(
            "SELECT 1 FROM {table} WHERE path = $1 AND workspace_id = $2{archived_filter} LIMIT 1"
        );
        let mut tx = user_db.clone().begin(&authed).await?;
        let deployed_at_old = sqlx::query_scalar::<_, i32>(&query)
            .bind(path)
            .bind(&w_id)
            .fetch_optional(&mut *tx)
            .await?;
        let deployed_at_new = sqlx::query_scalar::<_, i32>(&query)
            .bind(new_path)
            .bind(&w_id)
            .fetch_optional(&mut *tx)
            .await?;
        tx.commit().await?;
        if deployed_at_old.is_some() {
            return Err(Error::BadRequest(format!(
                "'{path}' is deployed — move it from its editor so schedules and triggers follow"
            )));
        }
        if deployed_at_new.is_some() {
            return Err(Error::BadRequest(format!(
                "'{new_path}' already has a deployed item — moving there would turn this into a draft on top of it"
            )));
        }
    }

    // A NUL in the summary reaches Postgres as a raw byte and fails the statement with
    // an encoding error, so it is dropped here the way `strip_json_nul` drops one from a
    // draft value. `json` cannot store it either.
    let summary = req.summary.as_ref().map(|s| s.replace('\0', ""));

    // A classic app and a raw app share the `app` table, so a draft of either kind
    // occupies the destination for both: deploying there deletes the caller's drafts
    // of both kinds, taking the item that lost the collision with it.
    let collision_typs: Vec<&str> = match kind {
        UserDraftItemKind::App | UserDraftItemKind::RawApp => vec![
            UserDraftItemKind::App.as_str(),
            UserDraftItemKind::RawApp.as_str(),
        ],
        _ => vec![kind.as_str()],
    };

    // One transaction with the move record, so a save addressed to the old path
    // never sees the row gone without knowing where it went.
    let mut tx = db.begin().await?;
    let moved = sqlx::query_scalar!(
        r#"UPDATE draft
           SET path = $3,
               -- Both path keys, not just the typed one: the editors mirror the
               -- typed path into the other while it differs from the row's path,
               -- and the loaders prefer the mirror — left naming the old location
               -- it un-does this move on the next save. `create_missing = false`
               -- on both, so a draft carrying only one keeps only one.
               value = to_json(
                   jsonb_set(
                       jsonb_set(
                           CASE WHEN $7::text IS NULL THEN to_jsonb(value)
                                ELSE jsonb_set(to_jsonb(value), ARRAY['summary'], to_jsonb($7::text))
                           END,
                           ARRAY[$5::text], to_jsonb($3::text), false
                       ),
                       ARRAY[$8::text], to_jsonb($3::text), false
                   )
               )
           WHERE workspace_id = $1
             AND path = $2
             AND typ = $4
             AND email = $6
             -- A pre-sanitizer NUL escape makes `to_jsonb` raise 22P05. Excluded
             -- here so the statement can't 500; reported below instead. Unlike the
             -- passive carry, rewriting the value IS this operation, so skipping it
             -- silently would move the row and leave its typed path stale.
             AND position(chr(92) || 'u0000' in replace(value::text, chr(92) || chr(92), '')) = 0
             -- Skipped on a summary-only edit, where the "target" row is this
             -- row and the guard would refuse the update against itself.
             AND ($2 = $3 OR NOT EXISTS (
                 SELECT 1 FROM draft o
                 WHERE o.workspace_id = $1 AND o.path = $3 AND o.typ::text = ANY($9::text[])
                   -- Of this kind only the caller's own row and the legacy one collide:
                   -- teammates' drafts of one item share its path by design, but a deploy
                   -- there wipes those two together, so a second would discard edits the
                   -- caller never saw. The other app kind is a different item on the same
                   -- deployed path, so it collides whoever owns it.
                   AND (o.typ <> $4 OR o.email = $6 OR o.email IS NULL)
             ))
           RETURNING id"#,
        &w_id,
        path,
        new_path,
        kind as UserDraftItemKind,
        typed_field,
        &authed.email,
        summary,
        mirror_field,
        &collision_typs as &[&str],
    )
    .fetch_optional(&mut *tx)
    .await?;
    if moved.is_some() && new_path != path {
        windmill_common::user_drafts::record_draft_move(
            &mut tx,
            &w_id,
            &[kind],
            path,
            new_path,
            Some(&authed.email),
        )
        .await?;
    }
    tx.commit().await?;

    if moved.is_none() {
        let row = sqlx::query!(
            r#"SELECT
                 -- The guard's own predicate, ordered own row, then legacy, then another
                 -- user's other-kind row: each needs a different remedy, and a bare
                 -- LIMIT 1 would name an arbitrary one.
                 (SELECT typ::text FROM draft WHERE workspace_id = $1 AND path = $3
                  AND typ::text = ANY($6::text[])
                  AND (typ <> $2 OR email = $4 OR email IS NULL)
                  ORDER BY CASE WHEN email = $4 THEN 0 WHEN email IS NULL THEN 1 ELSE 2 END
                  LIMIT 1) as "at_target",
                 EXISTS(SELECT 1 FROM draft WHERE workspace_id = $1 AND path = $3
                        AND typ::text = ANY($6::text[]) AND email = $4) as "at_target_own!",
                 EXISTS(SELECT 1 FROM draft WHERE workspace_id = $1 AND path = $3
                        AND typ::text = ANY($6::text[]) AND email IS NULL) as "at_target_legacy!",
                 EXISTS(SELECT 1 FROM draft WHERE workspace_id = $1 AND path = $5
                        AND typ = $2 AND email = $4
                        AND position(chr(92) || 'u0000' in replace(value::text, chr(92) || chr(92), '')) > 0
                       ) as "poisoned!",
                 EXISTS(SELECT 1 FROM draft WHERE workspace_id = $1 AND path = $5
                        AND typ = $2 AND email IS NULL) as "legacy!" "#,
            &w_id,
            kind as UserDraftItemKind,
            new_path,
            &authed.email,
            path,
            &collision_typs as &[&str],
        )
        .fetch_one(&db)
        .await?;
        return Err(Error::BadRequest(if row.poisoned {
            // This endpoint also serves a summary-only edit, so name the operation
            // the caller actually asked for rather than always saying "moved".
            let attempted = if new_path == path { "updated" } else { "moved" };
            format!(
                "'{path}' contains a NUL character and predates the sanitizer, so it cannot be \
                 {attempted}. Reopen it, re-save to rewrite it cleanly, then retry."
            )
        } else if row.legacy {
            // The home list surfaces the legacy draft as a draft-only row owned by nobody,
            // so this is reachable from the row menu. It can be discarded (a write-gated
            // legacy delete) or claimed by an admin, but never moved.
            format!(
                "'{path}' is a legacy workspace draft with no owner, so it cannot be moved. \
                 A workspace admin can claim or discard it on the Review & deploy drafts page."
            )
        } else if let Some(occupant) = row.at_target.filter(|_| new_path != path) {
            // Naming the kind matters for the app pair: a classic-app draft refusing a
            // raw-app move is invisible in the raw-app list the caller is looking at.
            let occupant = occupant.replace('_', " ");
            if row.at_target_own {
                format!("You already have a draft at '{new_path}' ({occupant})")
            } else if row.at_target_legacy {
                // An ownerless row the caller cannot clear themselves, so send them to
                // the one place it can be resolved rather than to "discard your draft".
                format!(
                    "A legacy workspace draft with no owner is already at '{new_path}' \
                     ({occupant}). A workspace admin can claim or discard it on the Review & \
                     deploy drafts page."
                )
            } else {
                // The other app kind, owned by someone else: one deployed path cannot hold
                // both, so this is the other item's path, not a teammate's copy of this one.
                format!(
                    "'{new_path}' holds another user's {occupant} draft, and an app and a raw \
                     app cannot share a path. Pick another path, or ask them to move or \
                     discard theirs."
                )
            }
        } else {
            format!("You have no draft at '{path}'")
        }));
    }

    if new_path == path {
        return Ok(format!("updated draft {path}"));
    }
    Ok(format!("moved draft {path} to {new_path}"))
}

#[derive(Deserialize, Serialize, Clone)]
pub struct DraftItemRef {
    pub kind: UserDraftItemKind,
    pub path: String,
}

#[derive(Deserialize)]
pub struct TransferDraftsRequest {
    /// A workspace of this one's family (the same root: its forks, its parent, siblings) to copy
    /// the drafts into. Omitted, the call only removes them here (`remove_from_source`).
    #[serde(default)]
    pub target_workspace: Option<String>,
    pub items: Vec<DraftItemRef>,
    #[serde(default)]
    pub remove_from_source: bool,
    /// Overwrite the caller's own drafts of `items` already in the target instead of
    /// reporting them as conflicts. For a fork created moments ago, whose only such rows are
    /// the fork clone's copies of the very drafts being moved: a save made after the clone
    /// must reach the fork before its parent's copy is removed.
    #[serde(default)]
    pub replace_existing: bool,
}

#[derive(Serialize)]
pub struct TransferDraftsResponse {
    pub copied: Vec<DraftItemRef>,
    pub removed: Vec<DraftItemRef>,
    /// Items the caller already has a draft of in the target. When non-empty nothing was
    /// written: the caller resolves them first rather than have one side silently win.
    pub conflicts: Vec<DraftItemRef>,
}

/// Copy the caller's own drafts of `items` into another workspace of this one's family and/or
/// remove them here, in one transaction, so a session moving to a fork never leaves its work in
/// both places or in neither.
///
/// Only the caller's rows are touched (never a teammate's or the legacy NULL-email one), so
/// removing needs no write right here, as with discarding one's own draft. Copying needs it
/// in the target.
async fn transfer_drafts(
    authed: ApiAuthed,
    tokened: crate::auth::Tokened,
    windmill_common::client_ip::ClientIp(client_ip): windmill_common::client_ip::ClientIp,
    Extension(auth_cache): Extension<std::sync::Arc<crate::auth::AuthCache>>,
    Extension(db): Extension<DB>,
    Extension(user_db): Extension<UserDB>,
    Path(w_id): Path<String>,
    Json(req): Json<TransferDraftsRequest>,
) -> Result<Json<TransferDraftsResponse>> {
    for item in &req.items {
        check_scopes(&authed, || format!("drafts:write:{}", item.path))?;
    }
    let items: Vec<(UserDraftItemKind, String)> =
        req.items.iter().map(|i| (i.kind, i.path.clone())).collect();
    let kinds: Vec<&str> = items.iter().map(|(k, _)| k.as_str()).collect();
    let paths: Vec<&str> = items.iter().map(|(_, p)| p.as_str()).collect();
    let to_refs = |rows: Vec<(UserDraftItemKind, String)>| -> Vec<DraftItemRef> {
        rows.into_iter()
            .map(|(kind, path)| DraftItemRef { kind, path })
            .collect()
    };

    let mut target_authed = None;
    if let Some(target) = req.target_workspace.as_deref() {
        // Same root, reached through `parent_workspace_id`. The copy keeps what the target can
        // resolve (script lineage it has, members it has) and repairs the rest, so any workspace
        // of the family can take the drafts, not only a direct fork.
        let same_family = target != w_id
            && sqlx::query_scalar!(
                r#"WITH RECURSIVE up(id, parent, start, depth) AS (
                       SELECT id, parent_workspace_id, id, 0 FROM workspace
                       WHERE id IN ($1, $2) AND deleted = false
                       UNION ALL
                       SELECT w.id, w.parent_workspace_id, up.start, up.depth + 1
                       FROM workspace w JOIN up ON w.id = up.parent
                       WHERE up.depth < 64
                   )
                   SELECT (SELECT id FROM up WHERE start = $1 AND parent IS NULL)
                        = (SELECT id FROM up WHERE start = $2 AND parent IS NULL) AS "same""#,
                target,
                &w_id,
            )
            .fetch_one(&db)
            .await?
            .unwrap_or(false);
        if !same_family {
            return Err(Error::BadRequest(format!(
                "{target} is not in the same workspace family as {w_id}"
            )));
        }
        // Authentication checked the token against `w_id` only. Re-resolving it against the
        // target refuses a token bound to `w_id`, whatever its kind (an external JWT has no
        // `token` row), and gives the rights a request to the target would carry: a JWT's
        // own claims, not the database's. A job token stays refused even where its claims
        // list both workspaces.
        let authed_there = auth_cache
            .get_authed(Some(target.to_string()), &tokened.token, client_ip)
            .await
            .filter(|a| a.job_id.is_none())
            .ok_or_else(|| Error::PermissionDenied(format!("this token cannot act on {target}")))?;
        // Secret variable drafts hold values encrypted with the source workspace's key.
        if items.iter().any(|(k, _)| *k == UserDraftItemKind::Variable)
            && windmill_common::variables::get_workspace_key(&w_id, &db).await?
                != windmill_common::variables::get_workspace_key(target, &db).await?
        {
            return Err(Error::BadRequest(format!(
                "{target} has a different encryption key than {w_id}, so variable drafts cannot be copied to it"
            )));
        }
        let is_member = sqlx::query_scalar!(
            "SELECT EXISTS(SELECT 1 FROM usr WHERE workspace_id = $1 AND email = $2 AND disabled = false)",
            target,
            &authed.email,
        )
        .fetch_one(&db)
        .await?
        .unwrap_or(false);
        if !is_member && !authed_there.is_admin {
            return Err(Error::PermissionDenied(format!("not a member of {target}")));
        }
        for (kind, path) in &items {
            require_can_write_path(&authed_there, &db, &user_db, target, *kind, path).await?;
        }
        target_authed = Some(authed_there);
    }

    let mut tx = db.begin().await?;
    // Holds off a concurrent save of these rows, so the version removed below is the one copied.
    // A requested key with no row takes no lock and a draft saved there meanwhile skips the
    // checks below, so everything after this works on the locked keys only.
    let source_rows = sqlx::query!(
        r#"SELECT typ AS "typ: UserDraftItemKind", path, value::text AS "value!" FROM draft
           WHERE workspace_id = $1 AND email = $2
             AND (typ::text, path) IN (SELECT * FROM unnest($3::text[], $4::text[]))
           FOR UPDATE"#,
        &w_id,
        &authed.email,
        &kinds as &[&str],
        &paths as &[&str],
    )
    .fetch_all(&mut *tx)
    .await?;
    let locked: Vec<(UserDraftItemKind, String)> = source_rows
        .iter()
        .map(|r| (r.typ, r.path.clone()))
        .collect();
    let locked_kinds: Vec<&str> = locked.iter().map(|(k, _)| k.as_str()).collect();
    let locked_paths: Vec<&str> = locked.iter().map(|(_, p)| p.as_str()).collect();
    let mut copied = vec![];
    if let (Some(target), Some(target_authed)) =
        (req.target_workspace.as_deref(), target_authed.as_ref())
    {
        // The copy is a save in the target, so a role that only composes there is held to the
        // rules a direct save would apply. Checked on the locked rows, the ones copied.
        for row in &source_rows {
            validate_composed_draft(
                target_authed,
                &db,
                &user_db,
                target,
                row.typ,
                &row.path,
                &row.value,
            )
            .await?;
        }
        // A pipeline node deploys with its `script.hash` as `parent_hash`, refused where that
        // version does not exist, and repointing it would deploy over the target's newer one.
        let stale_pipelines = sqlx::query_scalar!(
            r#"SELECT DISTINCT d.path FROM draft d,
                   jsonb_array_elements(CASE WHEN jsonb_typeof(d.value::jsonb->'drafts') = 'array'
                                             THEN d.value::jsonb->'drafts' ELSE '[]' END) node
               WHERE d.workspace_id = $1 AND d.email = $2 AND d.typ = 'data_pipeline'
                 AND d.path = ANY($3::text[])
                 AND CASE WHEN (node->1->'script'->>'hash' ~ '^[0-9a-f]{16}$') IS NOT TRUE THEN false
                          ELSE NOT EXISTS (SELECT 1 FROM script sc WHERE sc.workspace_id = $4::text
                                   AND sc.hash = ('x' || (node->1->'script'->>'hash'))::bit(64)::bigint)
                     END
               ORDER BY d.path"#,
            &w_id,
            &authed.email,
            &locked
                .iter()
                .filter(|(k, _)| *k == UserDraftItemKind::DataPipeline)
                .map(|(_, p)| p.clone())
                .collect::<Vec<_>>(),
            target,
        )
        .fetch_all(&mut *tx)
        .await?;
        if !stale_pipelines.is_empty() {
            return Err(Error::BadRequest(format!(
                "{target} lacks a script version these pipeline drafts are based on, so Deploy all would fail there: {}. Deploy them before moving, or pick a workspace that has those versions.",
                stale_pipelines.join(", ")
            )));
        }
        if req.replace_existing {
            sqlx::query!(
                "DELETE FROM draft
                 WHERE workspace_id = $1 AND email = $2
                   AND (typ::text, path) IN (SELECT * FROM unnest($3::text[], $4::text[]))",
                target,
                &authed.email,
                &locked_kinds as &[&str],
                &locked_paths as &[&str],
            )
            .execute(&mut *tx)
            .await?;
        }
        let conflicts = sqlx::query!(
            r#"SELECT typ AS "typ: UserDraftItemKind", path FROM draft
               WHERE workspace_id = $1 AND email = $2
                 AND (typ::text, path) IN (SELECT * FROM unnest($3::text[], $4::text[]))
               FOR UPDATE"#,
            target,
            &authed.email,
            &locked_kinds as &[&str],
            &locked_paths as &[&str],
        )
        .fetch_all(&mut *tx)
        .await?;
        if !conflicts.is_empty() {
            return Ok(Json(TransferDraftsResponse {
                copied: vec![],
                removed: vec![],
                conflicts: to_refs(conflicts.into_iter().map(|r| (r.typ, r.path)).collect()),
            }));
        }
        copied = windmill_common::user_drafts::copy_drafts_to_workspace(
            &mut *tx,
            &w_id,
            target,
            &authed.email,
            Some(&locked),
        )
        .await?;
        // A save that created one of these rows after the check above was skipped by the copy.
        // Returning drops the transaction, so as with any conflict nothing is written.
        let raced: Vec<_> = locked
            .iter()
            .filter(|item| !copied.contains(item))
            .cloned()
            .collect();
        if !raced.is_empty() {
            return Ok(Json(TransferDraftsResponse {
                copied: vec![],
                removed: vec![],
                conflicts: to_refs(raced),
            }));
        }
        // A copied app policy or trigger may name someone who is not a member of the fork, as a
        // fork's own clone may; fork creation re-points those at the user, and so does this.
        windmill_api_workspaces::workspaces::repoint_unresolvable_draft_identities(
            &mut tx,
            target,
            target_authed,
            Some(&copied),
        )
        .await?;
    }

    let mut removed = vec![];
    if req.remove_from_source {
        removed = sqlx::query!(
            r#"DELETE FROM draft
               WHERE workspace_id = $1 AND email = $2
                 AND (typ::text, path) IN (SELECT * FROM unnest($3::text[], $4::text[]))
               RETURNING typ AS "typ: UserDraftItemKind", path"#,
            &w_id,
            &authed.email,
            &locked_kinds as &[&str],
            &locked_paths as &[&str],
        )
        .fetch_all(&mut *tx)
        .await?
        .into_iter()
        .map(|r| (r.typ, r.path))
        .collect();
    }
    tx.commit().await?;

    Ok(Json(TransferDraftsResponse {
        copied: to_refs(copied),
        removed: to_refs(removed),
        conflicts: vec![],
    }))
}

#[derive(Deserialize, Debug)]
#[serde(rename_all = "snake_case")]
pub enum MigrateLegacyDraftAction {
    /// Discard the legacy row entirely.
    Delete,
    /// Move the legacy row's content onto the authed admin's own row, then
    /// drop the legacy row — so it becomes a normal per-user draft.
    AssignToSelf,
}

#[derive(Deserialize, Debug)]
pub struct MigrateLegacyDraftRequest {
    pub action: MigrateLegacyDraftAction,
}

/// Resolve a LEGACY (workspace-level, `email IS NULL`) draft. These predate the
/// per-user drafts migration and have no owner, so only workspace admins (and
/// superadmins, which carry `is_admin` in a workspace) may delete one or claim
/// it as their own.
async fn migrate_legacy_draft(
    authed: ApiAuthed,
    Extension(db): Extension<DB>,
    Path((w_id, kind, path)): Path<(String, UserDraftItemKind, windmill_common::utils::StripPath)>,
    Json(req): Json<MigrateLegacyDraftRequest>,
) -> Result<String> {
    if !authed.is_admin {
        return Err(Error::NotAuthorized(
            "only workspace admins can migrate legacy drafts".to_string(),
        ));
    }
    let path = path.to_path();
    check_scopes(&authed, || format!("drafts:write:{path}"))?;
    match req.action {
        MigrateLegacyDraftAction::Delete => {
            sqlx::query!(
                r#"DELETE FROM draft
                   WHERE workspace_id = $1 AND path = $2 AND typ = $3 AND email IS NULL"#,
                &w_id,
                path,
                kind as UserDraftItemKind,
            )
            .execute(&db)
            .await?;
            Ok(format!("Deleted legacy draft at {path}"))
        }
        MigrateLegacyDraftAction::AssignToSelf => {
            refuse_draft_write_from_others_job(&db, &authed, &w_id).await?;
            // Take ownership: move the legacy value onto the admin's own row
            // (replacing any existing own draft) and drop the legacy row, in one
            // statement. `ON CONFLICT` matches the partial unique index that
            // covers `email IS NOT NULL`.
            let moved = sqlx::query_scalar!(
                r#"WITH legacy AS (
                       DELETE FROM draft
                       WHERE workspace_id = $1 AND path = $2 AND typ = $3 AND email IS NULL
                       RETURNING value, base
                   )
                   INSERT INTO draft (workspace_id, email, path, typ, value, created_at, base)
                   SELECT $1, $4, $2, $3, value, now(), base FROM legacy
                   ON CONFLICT (workspace_id, path, typ, email) WHERE email IS NOT NULL
                   DO UPDATE SET value = EXCLUDED.value, created_at = now(), base = EXCLUDED.base
                   RETURNING 1 as "one!""#,
                &w_id,
                path,
                kind as UserDraftItemKind,
                &authed.email,
            )
            .fetch_optional(&db)
            .await?;
            if moved.is_none() {
                return Err(Error::NotFound(format!("no legacy draft at {path}")));
            }
            Ok(format!("Assigned legacy draft at {path} to you"))
        }
    }
}

#[derive(Deserialize, Debug)]
pub struct DeleteDraftForUserQuery {
    /// Workspace username of the draft owner. Absent: every draft at the path,
    /// the legacy ownerless one and the caller's own included.
    pub username: Option<String>,
}

/// Delete ANOTHER user's draft at a path, or every draft there, for workspace
/// admins (and superadmins, which carry `is_admin` in a workspace). Covers the
/// kinds whose authors are visible to others (`shares_drafts_across_users`); the
/// owner is named by workspace username, as on `/drafts/get`.
async fn delete_draft_for_user(
    authed: ApiAuthed,
    Extension(db): Extension<DB>,
    Path((w_id, kind, path)): Path<(String, UserDraftItemKind, windmill_common::utils::StripPath)>,
    Query(query): Query<DeleteDraftForUserQuery>,
) -> Result<String> {
    require_admin(authed.is_admin, &authed.username)?;
    if !kind.shares_drafts_across_users() {
        return Err(Error::NotFound(
            "drafts for this item kind are private to their owner".to_string(),
        ));
    }
    let path = path.to_path();
    check_scopes(&authed, || format!("drafts:write:{path}"))?;
    let username = query.username.as_deref();
    let owner_email = match username {
        Some(username) => Some(
            resolve_username_to_email(&w_id, username, &db)
                .await?
                .ok_or_else(|| {
                    Error::NotFound(format!("no user with username {username} in workspace"))
                })?,
        ),
        None => None,
    };

    let mut tx = db.begin().await?;
    let deleted = sqlx::query_scalar!(
        r#"DELETE FROM draft
           WHERE workspace_id = $1 AND path = $2 AND typ = $3
             AND ($4::text IS NULL OR email = $4)
           RETURNING 1 as "one!""#,
        &w_id,
        path,
        kind as UserDraftItemKind,
        owner_email.as_deref(),
    )
    .fetch_all(&mut *tx)
    .await?
    .len();
    if deleted == 0 {
        return Err(Error::NotFound(match username {
            Some(username) => format!("no draft for {username} at {path}"),
            None => format!("no draft at {path}"),
        }));
    }
    audit_log(
        &mut *tx,
        &authed,
        "drafts.delete_for_user",
        ActionKind::Delete,
        &w_id,
        Some(path),
        Some(
            [
                ("kind", kind.as_str()),
                ("username", username.unwrap_or("*")),
            ]
            .into(),
        ),
    )
    .await?;
    tx.commit().await?;
    Ok(match username {
        Some(username) => format!("Deleted {username}'s draft at {path}"),
        None => format!("Deleted {deleted} draft(s) at {path}"),
    })
}

/// For variable-kind drafts with `variable.is_secret == true`, encrypt
/// `variable.value` with the workspace crypt key and mark it
/// `$encrypted:<base64>` so the secret never persists in plaintext at rest.
/// Already-marked values pass through untouched. Unexpected/malformed shapes
/// pass through unchanged — the draft store is schema-less by design.
async fn encrypt_secret_variable_value(db: &DB, w_id: &str, raw: &str) -> Result<String> {
    let Ok(mut v) = serde_json::from_str::<serde_json::Value>(raw) else {
        return Ok(raw.to_string());
    };
    let is_secret = v
        .get("variable")
        .and_then(|x| x.get("is_secret"))
        .and_then(|x| x.as_bool())
        .unwrap_or(false);
    if is_secret {
        if let Some(serde_json::Value::String(s)) =
            v.get_mut("variable").and_then(|x| x.get_mut("value"))
        {
            if !s.is_empty() && !s.starts_with(ENCRYPTED_DRAFT_PREFIX) {
                let mc = build_crypt(db, w_id).await?;
                *s = format!("{ENCRYPTED_DRAFT_PREFIX}{}", encrypt(&mc, s));
            }
        }
    }
    Ok(v.to_string())
}

#[derive(Deserialize, Debug)]
pub struct GetDraftQuery {
    /// Workspace username of the draft owner. Omit to fetch the legacy
    /// NULL-email row, if any. Resolved to an email server-side — emails are
    /// not part of the public draft API.
    pub username: Option<String>,
}

#[derive(Serialize, Debug)]
pub struct DraftForUser {
    pub value: sqlx::types::Json<Box<serde_json::value::RawValue>>,
    pub created_at: chrono::DateTime<chrono::Utc>,
}

/// Fetch a specific user's (or the legacy NULL row's) draft content at a path.
/// Backs the "other users' drafts" banner in editors. The owner is identified
/// by workspace username so emails never reach the client.
async fn get_draft_for_user(
    authed: ApiAuthed,
    Extension(db): Extension<DB>,
    Extension(user_db): Extension<UserDB>,
    Path((w_id, kind, path)): Path<(String, UserDraftItemKind, windmill_common::utils::StripPath)>,
    axum::extract::Query(query): axum::extract::Query<GetDraftQuery>,
) -> Result<Json<DraftForUser>> {
    let path = path.to_path();
    check_scopes(&authed, || format!("drafts:read:{path}"))?;
    // Drawer kinds keep drafts private to their owner (see
    // `shares_drafts_across_users`) — also what blocks reading another user's
    // secret-variable `$encrypted:` ciphertext.
    if !kind.shares_drafts_across_users() {
        return Err(Error::NotFound(
            "drafts for this item kind are private to their owner".to_string(),
        ));
    }
    require_can_read_path(&authed, Some(&db), &user_db, &w_id, kind, path).await?;

    // Username -> email, scoped to the workspace. None signals "fetch the
    // legacy NULL-email row" (distinct from a username with no draft, which
    // 404s below). Resolution falls back to the instance `password` table so a
    // superadmin's draft (they are not a `usr` member of the workspace, and
    // their username is their instance-derived one) still resolves.
    let owner_email: Option<String> = if let Some(username) = &query.username {
        match resolve_username_to_email(&w_id, username, &db).await? {
            Some(e) => Some(e),
            None => {
                return Err(Error::NotFound(format!(
                    "no user with username {username} in workspace"
                )))
            }
        }
    } else {
        None
    };

    let row = sqlx::query_as!(
        DraftForUser,
        r#"SELECT value as "value!: sqlx::types::Json<Box<serde_json::value::RawValue>>", created_at
           FROM draft
           WHERE workspace_id = $1
             AND path = $2
             AND typ = $3
             AND email IS NOT DISTINCT FROM $4"#,
        &w_id,
        path,
        kind as UserDraftItemKind,
        owner_email,
    )
    .fetch_optional(&db)
    .await?;

    row.map(Json).ok_or_else(|| {
        Error::NotFound(format!(
            "no draft for {} at {path}",
            query.username.as_deref().unwrap_or("<legacy>")
        ))
    })
}

/// Fetch the AUTHED user's OWN draft at a path, for any kind — including
/// private kinds (`shares_drafts_across_users() == false`). Backs editors with
/// no deployed-item GET to overlay a draft onto: the `data_pipeline` bundle is
/// keyed at a folder path with no runnable to hang `get_draft` on, so it loads
/// its in-flight state from here. Returns `null` (200) when the user has no
/// draft there, so a fresh pipeline isn't a 404. Secret-variable values come
/// back `$encrypted:`-prefixed, same as `get_draft_for_user` — variable editors
/// use their own overlay GET, not this route.
async fn get_own_draft(
    authed: ApiAuthed,
    Extension(db): Extension<DB>,
    Extension(user_db): Extension<UserDB>,
    Path((w_id, kind, path)): Path<(String, UserDraftItemKind, windmill_common::utils::StripPath)>,
) -> Result<Json<Option<DraftForUser>>> {
    let path = path.to_path();
    check_scopes(&authed, || format!("drafts:read:{path}"))?;
    require_can_read_path(&authed, Some(&db), &user_db, &w_id, kind, path).await?;
    let row = sqlx::query_as!(
        DraftForUser,
        r#"SELECT value as "value!: sqlx::types::Json<Box<serde_json::value::RawValue>>", created_at
           FROM draft
           WHERE workspace_id = $1 AND path = $2 AND typ = $3 AND email = $4"#,
        &w_id,
        path,
        kind as UserDraftItemKind,
        &authed.email,
    )
    .fetch_optional(&db)
    .await?;
    Ok(Json(row))
}

/// The deployed table RLS resolves item-level `extra_perms` against.
/// Delegates to `UserDraftItemKind::deployed_table()` (the shared single
/// source); `None` kinds fall through to the path-only access check.
fn table_for_kind(kind: UserDraftItemKind) -> Option<&'static str> {
    kind.deployed_table()
}

/// Resolves to `Ok(())` if `authed` may SAVE a draft at `path`. Operators are
/// rejected, except for a kind they could deploy (`operator_can_draft`). Two layers:
///   1. Claim-based namespace rules (admin, own `u/`, member `g/`, writable
///      `f/`) — mirror what RLS reads from the same JWT claims, and are the
///      ENTIRE check for draft-only paths (no deployed row for RLS to use).
///   2. An RLS write-probe on the deployed row (`SELECT ... FOR UPDATE`) for
///      what the path can't answer, above all item-level extra_perms grants.
pub(crate) async fn require_can_write_path(
    authed: &ApiAuthed,
    db: &DB,
    user_db: &UserDB,
    w_id: &str,
    kind: UserDraftItemKind,
    path: &str,
) -> Result<()> {
    if authed.is_admin {
        return Ok(());
    }
    // Operators WRITE drafts only of a kind they could deploy: resources and variables always,
    // flows and full-code apps under their builder right, schedules and triggers under the manage
    // rights. The kind has to be checked, or one right would open drafts of kinds it says nothing
    // about. Read access is deliberately asymmetric: `require_can_read_path` has no operator block,
    // so an operator can still READ a draft they can read via `/drafts/get`, mirroring their read
    // access to deployed content. Intended.
    if !operator_can_draft(db, w_id, authed, kind).await? {
        return Err(Error::PermissionDenied(format!(
            "your role cannot save {} drafts in this workspace",
            kind.as_str()
        )));
    }
    // Cheap claim-based namespace checks first: they evaluate the same JWT
    // claims RLS reads, so the outcome matches the policies while sparing the
    // autosave hot path a DB round-trip. They are also the ENTIRE check for
    // draft-only paths (no deployed row for RLS) — without them any member
    // could plant a draft in another user's `u/` namespace, surfaced to every
    // reader of the path. `require_owner_of_path` covers admin / `u/{own}` /
    // folder owner; group membership and the folder WRITE bit are layered on.
    if windmill_api_auth::require_owner_of_path(authed, path).is_ok() {
        return Ok(());
    }
    let parts: Vec<&str> = path.splitn(3, '/').collect();
    if parts.len() >= 3 {
        match parts[0] {
            "g" if authed.groups.iter().any(|g| g == parts[1]) => return Ok(()),
            "f" => {
                let folder = parts[1];
                let has_write = |a: &ApiAuthed| {
                    a.folders
                        .iter()
                        .any(|(name, write, owner)| name == folder && (*write || *owner))
                };
                if has_write(authed) {
                    return Ok(());
                }
                let refreshed = with_current_folders(authed.clone(), w_id, db).await?;
                if has_write(&refreshed) {
                    return Ok(());
                }
            }
            _ => {}
        }
    }
    // Defer to RLS for what the path can't answer (item-level extra_perms
    // grants). Postgres applies UPDATE policies to rows locked via `SELECT
    // ... FOR UPDATE`, so a returned row means the canonical write policies
    // would let this user UPDATE it — no rule re-implemented here. Draft-only
    // paths have no row, so the namespace rules above were the whole check.
    if let Some(table) = kind.deployed_table() {
        // `table` is from the closed enum, never user input. LIMIT 1 keeps the
        // probe to one row lock — `script` has a row per version at the path,
        // and locking the whole history would serialize against deploys.
        let query = format!(
            "SELECT 1 FROM {table} WHERE path = $1 AND workspace_id = $2 LIMIT 1 FOR UPDATE"
        );
        let mut tx = user_db.clone().begin(authed).await?;
        let row = sqlx::query_scalar::<_, i32>(&query)
            .bind(path)
            .bind(w_id)
            .fetch_optional(&mut *tx)
            .await?;
        tx.commit().await?;
        if row.is_some() {
            return Ok(());
        }
    }
    // A path without a recognized namespace prefix (u/, f/, g/) can never be
    // writable — no namespace rule and no deployed row can apply — so report it
    // as malformed rather than as a plain permission denial.
    if !(path.starts_with("u/") || path.starts_with("f/") || path.starts_with("g/")) {
        return Err(Error::BadRequest(format!(
            "Invalid path '{path}': a valid path starts with 'u/<user>/', 'f/<folder>/' or 'g/<group>/'"
        )));
    }
    Err(Error::NotAuthorized(format!(
        "You don't have write permission on '{path}'. It must be in your own 'u/{}/' namespace, or in a folder ('f/<folder>/') or group ('g/<group>/') you can write to.",
        authed.username
    )))
}

/// `authed` with its folder set re-read, for a folder created since the identity was cached.
/// Its groups are kept, not re-read: they can be narrower than the stored memberships (an
/// external IdP token carries only the managed groups it names), and folders reached through a
/// stored group the identity does not hold must stay out.
async fn with_current_folders(authed: ApiAuthed, w_id: &str, db: &DB) -> Result<ApiAuthed> {
    let folders =
        windmill_common::auth::get_folders_for_user(w_id, &authed.username, &authed.groups, db)
            .await?;
    Ok(ApiAuthed { folders, ..authed })
}

/// Resolves to `Ok(())` if `authed` can read at `path`. Three layers:
///   1. admin → always.
///   2. Path-prefix match against own `u/{username}`, a group in `authed.groups`, or any
///      folder in `authed.folders` (the precomputed read set, with groups + direct
///      grants already factored in).
///   3. RLS-aware `SELECT 1` against the backing table — covers item-level
///      extra_perms grants that bypass folder/owner checks.
/// Both "not readable" and "doesn't exist" return 404 — don't leak existence.
///
/// Operators are deliberately NOT rejected here (unlike
/// `require_can_write_path`): read-only users keep their read access to
/// deployed content, so an operator can view a collaborator's draft for the
/// cross-user kinds they can already read, while never writing one. Drawer
/// kinds never reach this (`get_draft_for_user` rejects them up front).
///
/// `refresh_from` re-reads the folder set when `path`'s folder is missing from it; a caller
/// checking many paths passes `None` after refreshing `authed` once itself.
pub(crate) async fn require_can_read_path(
    authed: &ApiAuthed,
    refresh_from: Option<&DB>,
    user_db: &UserDB,
    w_id: &str,
    kind: UserDraftItemKind,
    path: &str,
) -> Result<()> {
    if authed.is_admin {
        return Ok(());
    }
    let parts: Vec<&str> = path.splitn(3, '/').collect();
    if parts.len() >= 2 {
        match parts[0] {
            "u" if parts[1] == authed.username => return Ok(()),
            // As `require_can_write_path` and the `see_member` RLS policy read it: a
            // draft-only `g/` path has no row for the probe below to fall back on, so
            // without this a member cannot see a draft their group owns.
            "g" if authed.groups.iter().any(|g| g == parts[1]) => return Ok(()),
            "f" => {
                let folder = parts[1];
                let can_read = |a: &ApiAuthed| a.folders.iter().any(|(name, _, _)| name == folder);
                if can_read(authed) {
                    return Ok(());
                }
                // As `require_can_write_path` does: a folder created since the identity was
                // cached has no deployed row for the probe below, so only a refresh finds it.
                if let Some(db) = refresh_from {
                    let refreshed = with_current_folders(authed.clone(), w_id, db).await?;
                    if can_read(&refreshed) {
                        return Ok(());
                    }
                }
            }
            _ => {}
        }
    }
    if let Some(table) = table_for_kind(kind) {
        let mut tx = user_db.clone().begin(authed).await?;
        let query = format!("SELECT 1 FROM {table} WHERE path = $1 AND workspace_id = $2 LIMIT 1");
        let row = sqlx::query_scalar::<_, i32>(&query)
            .bind(path)
            .bind(w_id)
            .fetch_optional(&mut *tx)
            .await?;
        tx.commit().await?;
        if row.is_some() {
            return Ok(());
        }
    }
    Err(Error::NotFound(format!("no draft visible at {path}")))
}
