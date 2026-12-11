/*
 * Author: Ruben Fiszel
 * Copyright: Windmill Labs, Inc 2022
 * This file and its contents are licensed under the AGPLv3 License.
 * Please see the included NOTICE for copyright information and
 * LICENSE-AGPL for a copy of the license.
 */

use axum::{
    extract::{Extension, Path},
    routing::{get, post},
    Json, Router,
};
use hyper::StatusCode;
use serde::{Deserialize, Serialize};
use windmill_api_auth::{check_scopes, ApiAuthed};
use windmill_audit::{audit_oss::audit_log, ActionKind};
use windmill_common::{
    db::DB,
    error::{Error, JsonResult, Result},
};

/// Mirrors the `LabelColor` enum in `openapi.yaml`, from which
/// `frontend/src/lib/components/labels/labelColors.ts` is generated. Kept as a
/// list rather than an enum so an unknown value coming back from an older row is
/// a rejected write, not a failed deserialization of the whole row.
const PALETTE: [&str; 10] = [
    "yellow", "blue", "green", "purple", "pink", "orange", "red", "cyan", "lime", "gray",
];

/// The columns are TEXT so the registry never caps what a label may be called, but
/// a write still has to be bounded: the handlers run on the privileged pool, and
/// every row they accept is returned to every member by `labels/list`. Well above
/// the 50 characters the label input allows.
const MAX_NAME_LEN: usize = 255;

pub fn workspaced_service() -> Router {
    Router::new()
        .route("/list", get(list_workspace_labels))
        .route("/update", post(update_label))
        .route("/list_groups", get(list_label_groups))
        .route("/create_group", post(create_label_group))
        .route("/update_group", post(update_label_group))
        .route("/delete_group", post(delete_label_group))
}

#[derive(Serialize)]
pub struct Label {
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub group: Option<String>,
}

#[derive(Serialize)]
pub struct LabelGroup {
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
}

/// Every label the workspace knows about: the ones actually in use on an item,
/// plus the ones that only exist in `label_settings` because someone coloured or
/// grouped them and then removed the last item carrying them. Keeping those means
/// a colour survives the label falling out of use, and it is what lets labels that
/// live only on jobs or triggers — neither of which is in the union below — be
/// coloured at all.
async fn list_workspace_labels(
    Extension(db): Extension<DB>,
    Path(w_id): Path<String>,
) -> JsonResult<Vec<Label>> {
    let labels = sqlx::query_as!(
        Label,
        "SELECT t.name AS \"name!\", ls.color AS \"color?\", ls.group_name AS \"group?\" FROM (
            SELECT DISTINCT unnest(labels) as name FROM (
                SELECT labels FROM script WHERE workspace_id = $1 AND labels IS NOT NULL
                UNION ALL SELECT labels FROM flow WHERE workspace_id = $1 AND labels IS NOT NULL
                UNION ALL SELECT labels FROM resource WHERE workspace_id = $1 AND labels IS NOT NULL
                UNION ALL SELECT labels FROM variable WHERE workspace_id = $1 AND labels IS NOT NULL
                UNION ALL SELECT labels FROM schedule WHERE workspace_id = $1 AND labels IS NOT NULL
                UNION ALL SELECT labels FROM app WHERE workspace_id = $1 AND labels IS NOT NULL
                UNION ALL SELECT labels FROM folder WHERE workspace_id = $1 AND labels IS NOT NULL
            ) u
            UNION
            SELECT name FROM label_settings WHERE workspace_id = $1
        ) t
        LEFT JOIN label_settings ls ON ls.workspace_id = $1 AND ls.name = t.name
        ORDER BY 1",
        &w_id
    )
    .fetch_all(&db)
    .await?;
    Ok(Json(labels))
}

async fn list_label_groups(
    Extension(db): Extension<DB>,
    Path(w_id): Path<String>,
) -> JsonResult<Vec<LabelGroup>> {
    let groups = sqlx::query_as!(
        LabelGroup,
        "SELECT name, color FROM label_group WHERE workspace_id = $1 ORDER BY name",
        &w_id
    )
    .fetch_all(&db)
    .await?;
    Ok(Json(groups))
}

/// Colouring or grouping a label is deliberately as unprivileged as creating one:
/// labels appear the moment anyone types a new one into an item, so gating them
/// behind admin would leave a label anyone can make and only an admin can finish.
/// Groups follow the labels they hold. Operators are the exception — they write
/// nothing.
fn require_label_writer(authed: &ApiAuthed) -> Result<()> {
    if authed.is_operator {
        return Err(Error::PermissionDenied(
            "Operators cannot edit labels".to_string(),
        ));
    }
    check_scopes(authed, || "labels:write".to_string())
}

fn check_color(color: &str) -> Result<()> {
    if PALETTE.contains(&color) {
        Ok(())
    } else {
        Err(Error::BadRequest(format!(
            "Unknown label color '{}', expected one of: {}",
            color,
            PALETTE.join(", ")
        )))
    }
}

fn check_name_length(kind: &str, name: &str) -> Result<()> {
    if name.trim().is_empty() {
        return Err(Error::BadRequest(format!("{} name cannot be empty", kind)));
    }
    if name.chars().count() > MAX_NAME_LEN {
        return Err(Error::BadRequest(format!(
            "{} name cannot exceed {} characters",
            kind, MAX_NAME_LEN
        )));
    }
    Ok(())
}

#[derive(Deserialize)]
pub struct UpdateLabel {
    pub name: String,
    /// Absent keeps the colour; `null` clears it.
    #[serde(
        default,
        deserialize_with = "windmill_common::more_serde::double_option"
    )]
    pub color: Option<Option<String>>,
    /// Absent keeps the group; `null` takes the label out of its group.
    #[serde(
        default,
        deserialize_with = "windmill_common::more_serde::double_option"
    )]
    pub group: Option<Option<String>>,
}

async fn update_label(
    authed: ApiAuthed,
    Extension(db): Extension<DB>,
    Path(w_id): Path<String>,
    Json(nl): Json<UpdateLabel>,
) -> Result<String> {
    require_label_writer(&authed)?;

    // The name keys a label that already exists verbatim in some `labels text[]`,
    // which stores whatever was typed. Trimming here would colour a *different*
    // label — `" release "` would write a row for `"release"` — so the raw name is
    // the key and the trim only answers whether it is blank.
    let name = nl.name.as_str();
    check_name_length("Label", name)?;
    if let Some(Some(color)) = &nl.color {
        check_color(color)?;
    }

    let mut tx = db.begin().await?;
    let current = sqlx::query!(
        "SELECT color, group_name FROM label_settings
         WHERE workspace_id = $1 AND name = $2 FOR UPDATE",
        &w_id,
        name
    )
    .fetch_optional(&mut *tx)
    .await?;
    let (current_color, current_group) = current
        .map(|r| (r.color, r.group_name))
        .unwrap_or((None, None));
    let color = nl.color.unwrap_or(current_color);
    let group = nl.group.unwrap_or(current_group);

    if let Some(group) = group.as_deref() {
        let exists = sqlx::query_scalar!(
            "SELECT EXISTS (SELECT 1 FROM label_group WHERE workspace_id = $1 AND name = $2)",
            &w_id,
            group
        )
        .fetch_one(&mut *tx)
        .await?
        .unwrap_or(false);
        if !exists {
            return Err(Error::BadRequest(format!(
                "Unknown label group '{}'",
                group
            )));
        }
    }

    if color.is_none() && group.is_none() {
        sqlx::query!(
            "DELETE FROM label_settings WHERE workspace_id = $1 AND name = $2",
            &w_id,
            name
        )
        .execute(&mut *tx)
        .await?;
    } else {
        sqlx::query!(
            "INSERT INTO label_settings (workspace_id, name, color, group_name)
             VALUES ($1, $2, $3, $4)
             ON CONFLICT (workspace_id, name)
             DO UPDATE SET color = EXCLUDED.color, group_name = EXCLUDED.group_name",
            &w_id,
            name,
            color.as_deref(),
            group.as_deref()
        )
        .execute(&mut *tx)
        .await?;
    }

    audit_log(
        &mut *tx,
        &authed,
        "labels.update",
        ActionKind::Update,
        &w_id,
        Some(name),
        Some(
            [
                ("color", color.as_deref().unwrap_or("none")),
                ("group", group.as_deref().unwrap_or("none")),
            ]
            .into(),
        ),
    )
    .await?;
    tx.commit().await?;

    Ok(format!("Updated label {}", name))
}

#[derive(Deserialize)]
pub struct CreateLabelGroup {
    pub name: String,
    pub color: Option<String>,
}

async fn create_label_group(
    authed: ApiAuthed,
    Extension(db): Extension<DB>,
    Path(w_id): Path<String>,
    Json(ng): Json<CreateLabelGroup>,
) -> Result<(StatusCode, String)> {
    require_label_writer(&authed)?;
    // Unlike a label name, a group name exists nowhere else yet, so it is trimmed.
    let name = ng.name.trim();
    check_name_length("Group", name)?;
    if let Some(color) = ng.color.as_deref() {
        check_color(color)?;
    }

    let mut tx = db.begin().await?;
    let created = sqlx::query_scalar!(
        "INSERT INTO label_group (workspace_id, name, color) VALUES ($1, $2, $3)
         ON CONFLICT (workspace_id, name) DO NOTHING
         RETURNING name",
        &w_id,
        name,
        ng.color.as_deref()
    )
    .fetch_optional(&mut *tx)
    .await?;
    if created.is_none() {
        return Err(Error::BadRequest(format!(
            "A label group named '{}' already exists",
            name
        )));
    }

    audit_log(
        &mut *tx,
        &authed,
        "labels.create_group",
        ActionKind::Create,
        &w_id,
        Some(name),
        Some([("color", ng.color.as_deref().unwrap_or("none"))].into()),
    )
    .await?;
    tx.commit().await?;

    Ok((StatusCode::CREATED, format!("Created label group {}", name)))
}

#[derive(Deserialize)]
pub struct UpdateLabelGroup {
    pub name: String,
    pub new_name: Option<String>,
    /// Absent keeps the colour; `null` clears it.
    #[serde(
        default,
        deserialize_with = "windmill_common::more_serde::double_option"
    )]
    pub color: Option<Option<String>>,
}

async fn update_label_group(
    authed: ApiAuthed,
    Extension(db): Extension<DB>,
    Path(w_id): Path<String>,
    Json(ug): Json<UpdateLabelGroup>,
) -> Result<String> {
    require_label_writer(&authed)?;
    let name = ug.name.as_str();
    let new_name = ug.new_name.as_deref().map(str::trim).unwrap_or(name);
    check_name_length("Group", new_name)?;
    if let Some(Some(color)) = &ug.color {
        check_color(color)?;
    }

    let mut tx = db.begin().await?;
    let current_color = sqlx::query_scalar!(
        "SELECT color FROM label_group WHERE workspace_id = $1 AND name = $2 FOR UPDATE",
        &w_id,
        name
    )
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(|| Error::NotFound(format!("Label group '{}' not found", name)))?;
    let color = ug.color.unwrap_or(current_color);

    if new_name != name {
        let taken = sqlx::query_scalar!(
            "SELECT EXISTS (SELECT 1 FROM label_group WHERE workspace_id = $1 AND name = $2)",
            &w_id,
            new_name
        )
        .fetch_one(&mut *tx)
        .await?
        .unwrap_or(false);
        if taken {
            return Err(Error::BadRequest(format!(
                "A label group named '{}' already exists",
                new_name
            )));
        }
    }

    // The foreign key cascades a rename to the labels of the group.
    sqlx::query!(
        "UPDATE label_group SET name = $3, color = $4 WHERE workspace_id = $1 AND name = $2",
        &w_id,
        name,
        new_name,
        color.as_deref()
    )
    .execute(&mut *tx)
    .await?;

    audit_log(
        &mut *tx,
        &authed,
        "labels.update_group",
        ActionKind::Update,
        &w_id,
        Some(name),
        Some(
            [
                ("new_name", new_name),
                ("color", color.as_deref().unwrap_or("none")),
            ]
            .into(),
        ),
    )
    .await?;
    tx.commit().await?;

    Ok(format!("Updated label group {}", new_name))
}

#[derive(Deserialize)]
pub struct DeleteLabelGroup {
    pub name: String,
}

/// The labels of a deleted group stay, ungrouped, with their own colours.
async fn delete_label_group(
    authed: ApiAuthed,
    Extension(db): Extension<DB>,
    Path(w_id): Path<String>,
    Json(dg): Json<DeleteLabelGroup>,
) -> Result<String> {
    require_label_writer(&authed)?;
    let name = dg.name.as_str();

    let mut tx = db.begin().await?;
    // A row that only held the group has nothing left; ungrouping it in place
    // would break the check that every row carries a colour or a group.
    sqlx::query!(
        "DELETE FROM label_settings
         WHERE workspace_id = $1 AND group_name = $2 AND color IS NULL",
        &w_id,
        name
    )
    .execute(&mut *tx)
    .await?;
    sqlx::query!(
        "UPDATE label_settings SET group_name = NULL WHERE workspace_id = $1 AND group_name = $2",
        &w_id,
        name
    )
    .execute(&mut *tx)
    .await?;
    let deleted = sqlx::query!(
        "DELETE FROM label_group WHERE workspace_id = $1 AND name = $2",
        &w_id,
        name
    )
    .execute(&mut *tx)
    .await?
    .rows_affected();
    if deleted == 0 {
        return Err(Error::NotFound(format!("Label group '{}' not found", name)));
    }

    audit_log(
        &mut *tx,
        &authed,
        "labels.delete_group",
        ActionKind::Delete,
        &w_id,
        Some(name),
        None,
    )
    .await?;
    tx.commit().await?;

    Ok(format!("Deleted label group {}", name))
}
