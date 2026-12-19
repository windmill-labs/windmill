//! A viewer's approval of a deployed version whose code runs as them without their pressing Run:
//! a form's dynamic select functions as it loads (`jobs.rs`), and a Viewer-mode app's runnables as
//! it opens and as it is used (`apps.rs`). See `docs/dynamic-select-approval.md` and
//! `docs/viewer-mode-app-approval.md`.
//!
//! Both are kept in `dynamic_select_approval`, one row per user and runnable (`runnable_kind` is
//! `script`, `flow` or `app`): approving a newer version replaces the older one.

use windmill_common::error::{Error, Result};

use crate::db::{ApiAuthed, DB};

pub(crate) const APP_KIND: &str = "app";

/// Whether `viewer_email` must approve a version deployed as `deployed_by` at `deployed_at` before
/// its code runs as them in `w_id`. Not when they deployed it, nor when a current admin of the
/// workspace did. The deployer is the enabled account that held `deployed_by` when the version was
/// deployed: a username given to someone else since never matches, nor does the stamp of a version
/// a job deployed for another user, which no account holds. Admin status is read now, so the
/// versions of a demoted deployer ask again.
///
/// The admin exemption holds because this code runs as a job, with a token bound to the
/// workspace, and a workspace admin can already do in that workspace anything such a job can. It
/// covers code run as a job in the workspace only: code rendered in the viewer's page acts with
/// their browser session, which reaches every workspace they belong to, so the render trust
/// prompt (`version_trust` in `apps.rs`) asks about an admin's versions too.
///
/// A viewer with no account in the workspace is not asked either: they hold an external JWT whose
/// issuer chose what to embed (as `viewer_gets_unsandboxed_render` takes it), or are a superadmin.
/// An external JWT carrying a member's email is that member, and is asked.
pub(crate) async fn needs_approval(
    db: &DB,
    w_id: &str,
    viewer_email: &str,
    deployed_by: &str,
    deployed_at: chrono::DateTime<chrono::Utc>,
) -> Result<bool> {
    let exempt: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM usr WHERE workspace_id = $1 AND username = $2
                AND NOT disabled AND created_at <= $3 AND (email = $4 OR is_admin))
            OR NOT EXISTS(SELECT 1 FROM usr WHERE workspace_id = $1 AND email = $4)",
    )
    .bind(w_id)
    .bind(deployed_by)
    .bind(deployed_at)
    .bind(viewer_email)
    .fetch_one(db)
    .await?;
    Ok(!exempt)
}

/// Whether `email` approved `version` of `path` (and, for an app, the settings it had then).
pub(crate) async fn is_approved(
    db: &DB,
    w_id: &str,
    email: &str,
    kind: &str,
    path: &str,
    version: i64,
    settings_digest: Option<i64>,
) -> Result<bool> {
    Ok(sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM dynamic_select_approval WHERE workspace_id = $1
            AND email = $2 AND runnable_kind = $3 AND runnable_path = $4 AND version = $5
            AND settings_digest IS NOT DISTINCT FROM $6)",
    )
    .bind(w_id)
    .bind(email)
    .bind(kind)
    .bind(path)
    .bind(version)
    .bind(settings_digest)
    .fetch_one(db)
    .await?)
}

/// What `email` approved last for `path`, whichever version it is.
pub(crate) struct Approval {
    pub version: i64,
    pub settings_digest: Option<i64>,
    /// For an app: `script/<path>` or `flow/<path>` to the version approved of each runnable its
    /// policy names by path.
    pub runnable_versions: std::collections::BTreeMap<String, i64>,
}

pub(crate) async fn approved_version(
    db: &DB,
    w_id: &str,
    email: &str,
    kind: &str,
    path: &str,
) -> Result<Option<Approval>> {
    let row: Option<(
        i64,
        Option<i64>,
        Option<sqlx::types::Json<std::collections::BTreeMap<String, i64>>>,
    )> = sqlx::query_as(
        "SELECT version, settings_digest, runnable_versions FROM dynamic_select_approval
                WHERE workspace_id = $1 AND email = $2 AND runnable_kind = $3
                AND runnable_path = $4",
    )
    .bind(w_id)
    .bind(email)
    .bind(kind)
    .bind(path)
    .fetch_optional(db)
    .await?;
    Ok(
        row.map(|(version, settings_digest, runnable_versions)| Approval {
            version,
            settings_digest,
            runnable_versions: runnable_versions.map(|j| j.0).unwrap_or_default(),
        }),
    )
}

/// Only a sign-in session, or the external JWT a page was opened with (`token`, the request's own
/// credential), records an approval. Code running as the viewer holds a job token, an app's embed
/// or SDK token, or any token one of those mints through `users/tokens/create`: none is a session,
/// a session comes only from signing in and renews only from one, and an external JWT only from
/// its issuer.
pub(crate) fn require_interactive(authed: &ApiAuthed, token: Option<&str>) -> Result<()> {
    let ext_jwt = token.is_some_and(|t| t.starts_with("jwt_ext_"));
    if !(authed.is_session_token || ext_jwt) || authed.job_id.is_some() {
        return Err(Error::PermissionDenied(
            "Approve this from Windmill while signed in: an API token cannot approve code to run \
             as you"
                .to_string(),
        ));
    }
    Ok(())
}

pub(crate) async fn record(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    w_id: &str,
    email: &str,
    kind: &str,
    path: &str,
    version: i64,
    settings_digest: Option<i64>,
    runnable_versions: Option<&std::collections::BTreeMap<String, i64>>,
) -> Result<()> {
    sqlx::query(
        "INSERT INTO dynamic_select_approval
           (workspace_id, email, runnable_kind, runnable_path, version, settings_digest,
            runnable_versions)
         VALUES ($1, $2, $3, $4, $5, $6, $7)
         ON CONFLICT (workspace_id, email, runnable_kind, runnable_path)
         DO UPDATE SET version = EXCLUDED.version, settings_digest = EXCLUDED.settings_digest,
           runnable_versions = EXCLUDED.runnable_versions, approved_at = now()",
    )
    .bind(w_id)
    .bind(email)
    .bind(kind)
    .bind(path)
    .bind(version)
    .bind(settings_digest)
    .bind(runnable_versions.map(sqlx::types::Json))
    .execute(&mut **tx)
    .await?;
    Ok(())
}
