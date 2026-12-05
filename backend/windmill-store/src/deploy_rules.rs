/*
 * Author: Windmill Labs, Inc
 * Copyright: Windmill Labs, Inc 2026
 * This file and its contents are licensed under the AGPLv3 License.
 * Please see the included NOTICE for copyright information and
 * LICENSE-AGPL for a copy of the license.
 */

use uuid::Uuid;
use windmill_api_auth::ApiAuthed;
use windmill_audit::audit_oss::AuditAuthorable;
use windmill_common::{
    db::DB,
    error::{Error, Result},
    jobs::JobKind,
    workspaces::{check_deploy_rules, RuleCheckResult},
};

/// Deploy rules for the writes the SDKs' `setResource`, `setState` and `setVariable` make.
///
/// A job whose root runs a deployed script, flow or app passes even where the rules block its
/// identity: that code reached the workspace through the deploy path, and the data it keeps in a
/// resource or variable is runtime state, not configuration. The root is what decides, not the
/// job itself: an inline step a deployed flow stores in its value runs as a `preview` job, and a
/// deployed script started from a flow preview is still one-off code choosing the value. A preview or hub script run on its
/// own is held to the rules, or the lock would be one preview away from every resource it guards.
pub(crate) async fn check_runtime_write_deploy_rules(
    authed: &ApiAuthed,
    w_id: &str,
    db: &DB,
) -> Result<()> {
    let RuleCheckResult::Blocked(msg) = check_deploy_rules(
        w_id,
        AuditAuthorable::username(authed),
        &authed.groups,
        authed.is_admin,
        db,
    )
    .await?
    else {
        return Ok(());
    };
    if let Some(job_id) = authed.job_id {
        if job_root_is_deployed(db, w_id, job_id).await? {
            return Ok(());
        }
    }
    Err(Error::PermissionDenied(msg))
}

async fn job_root_is_deployed(db: &DB, w_id: &str, job_id: Uuid) -> Result<bool> {
    let root_kind = sqlx::query_scalar!(
        r#"WITH RECURSIVE chain AS (
               SELECT id, parent_job, kind FROM v2_job WHERE id = $1 AND workspace_id = $2
               UNION ALL
               SELECT p.id, p.parent_job, p.kind FROM v2_job p JOIN chain c ON p.id = c.parent_job
           )
           SELECT kind AS "kind!: JobKind" FROM chain WHERE parent_job IS NULL"#,
        job_id,
        w_id
    )
    .fetch_optional(db)
    .await?;
    Ok(matches!(
        root_kind,
        Some(JobKind::Script | JobKind::Flow | JobKind::SingleStepFlow | JobKind::AppScript)
    ))
}
