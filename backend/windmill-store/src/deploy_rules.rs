/*
 * Author: Windmill Labs, Inc
 * Copyright: Windmill Labs, Inc 2026
 * This file and its contents are licensed under the AGPLv3 License.
 * Please see the included NOTICE for copyright information and
 * LICENSE-AGPL for a copy of the license.
 */

use windmill_api_auth::ApiAuthed;
use windmill_audit::audit_oss::AuditAuthorable;
use windmill_common::{
    db::DB,
    error::{Error, Result},
    job_provenance::job_provenance,
    jobs::JobKind,
    workspaces::{check_deploy_rules, RuleCheckResult},
};

/// Deploy rules for the writes the SDKs' `setResource`, `setState` and `setVariable` make.
///
/// A job that runs deployed code, it and every job above it, passes even where the rules block
/// its identity: that code reached the workspace through the deploy path, and the data it keeps in
/// a resource or variable is runtime state, not configuration. A preview, or anything under one,
/// is held to the rules, or the lock would be one preview away from every resource it guards.
///
/// Returns whether the write passed only as such a job: the caller must then keep it to a value,
/// never the item's configuration.
pub(crate) async fn check_runtime_write_deploy_rules(
    authed: &ApiAuthed,
    w_id: &str,
    db: &DB,
) -> Result<bool> {
    let RuleCheckResult::Blocked(msg) = check_deploy_rules(
        w_id,
        AuditAuthorable::username(authed),
        &authed.groups,
        authed.is_admin,
        db,
    )
    .await?
    else {
        return Ok(false);
    };
    if let Some(job_id) = authed.job_id {
        // Provenance counts hub code as stored, but a hub script run on its own was never
        // deployed here: anyone may pick one that writes the path and value it is given.
        if job_provenance(db, &job_id, w_id).await?.is_some_and(|p| {
            p.deployed
                && p.root_kind != JobKind::Script_Hub
                && !p
                    .root_path
                    .as_deref()
                    .is_some_and(|r| r.starts_with("hub/"))
        }) {
            return Ok(true);
        }
    }
    Err(Error::PermissionDenied(msg))
}
