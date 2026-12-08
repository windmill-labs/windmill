use std::collections::HashMap;

use chrono::{Duration, Utc};
use itertools::Itertools;
use serde_json::value::RawValue;
use windmill_common::auth::{fetch_authed_from_permissioned_as, is_writer_of_path};
use windmill_common::error;
use windmill_common::jobs::JobPayload;
use windmill_common::runnable_settings::DebouncingSettings;
use windmill_common::scripts::ScriptHash;
use windmill_common::users::{
    get_email_from_permissioned_as, group_exists, username_to_permissioned_as,
};
use windmill_common::worker::to_raw_value;
use windmill_queue::PushIsolationLevel;

use crate::scoped_dependency_map::{DependencyDependent, ScopedDependencyMap};

/// A `components_to_relock` entry asking an app relock to relock every component of the version
/// it runs on. It travels in the list itself so that debouncing, which concatenates the lists of
/// the relocks it merges, cannot drop it.
pub const RELOCK_ALL_APP_COMPONENTS: &str = "*";

lazy_static::lazy_static! {
    static ref DEPENDENCY_JOB_DEBOUNCE_DELAY: usize = std::env::var("DEPENDENCY_JOB_DEBOUNCE_DELAY").ok().and_then(|flag| flag.parse().ok()).unwrap_or(
        if cfg!(test) { 15 } else { 5 }
    );
}

/// Set on a relock no identity may run: the dependency job fails with its message without reading
/// the importer.
pub const RELOCK_REFUSED_ARG: &str = "relock_refused";

/// The (`created_by`, email, `permissioned_as`) whose deploy started a chain of relocks. Relocks
/// of importers further down the chain run as their own authors, so the fallback in
/// [`relock_identity`] reads the deployer from here rather than from the relock job.
pub const RELOCK_DEPLOYER_ARG: &str = "relock_deployer";

pub fn relock_deployer(
    args: Option<&HashMap<String, Box<RawValue>>>,
) -> Option<(String, String, String)> {
    serde_json::from_str(args?.get(RELOCK_DEPLOYER_ARG)?.get()).ok()
}

/// Who deployed an importer, and what decides who else may relock it.
struct ImporterOwner {
    /// `created_by` of its latest version.
    author: String,
    extra_perms: Option<serde_json::Value>,
    /// An app's `on_behalf_of` principal and email, which offboarding keeps current.
    runs_as: Option<(String, String)>,
}

/// The identity a relock of `path` runs as, as (`created_by`, email, `permissioned_as`). A relock
/// processes the importer's code, so it runs as its author, as its first lock did. When the author
/// is gone or disabled: an app's `on_behalf_of`, else `trigger`, the identity whose deploy queued
/// the relock, if it may deploy `path` itself. `None` when none of them fits.
async fn relock_identity(
    db: &sqlx::Pool<sqlx::Postgres>,
    w_id: &str,
    path: &str,
    owner: ImporterOwner,
    trigger: &(String, String, String),
) -> error::Result<Option<(String, String, String)>> {
    let author = username_to_permissioned_as(&owner.author);
    let author_email = get_email_from_permissioned_as(&author, w_id, db).await?;
    for (principal, email) in std::iter::once((author, author_email)).chain(owner.runs_as) {
        let authed = match fetch_authed_from_permissioned_as(&principal, &email, w_id, db).await {
            Ok(authed) => authed,
            Err(error::Error::NotFound(_)) => continue,
            Err(e) => return Err(e),
        };
        // A `u/` principal resolves only as an enabled member or a superadmin; the other
        // forms resolve whatever they name, so check they still name someone.
        let active = match principal.split_once('/') {
            Some(("u", _)) => true,
            Some(("g", group)) => group_exists(w_id, group, db).await?,
            _ => authed.is_admin,
        };
        if active {
            return Ok(Some((authed.username, authed.email, principal)));
        }
    }
    let (_, trigger_email, trigger_principal) = trigger;
    match fetch_authed_from_permissioned_as(trigger_principal, trigger_email, w_id, db).await {
        Ok(authed) if is_writer_of_path(&authed, path, owner.extra_perms.as_ref()) => {
            Ok(Some(trigger.clone()))
        }
        Ok(_) | Err(error::Error::NotFound(_)) => Ok(None),
        Err(e) => Err(e),
    }
}

pub async fn trigger_dependents_to_recompute_dependencies(
    w_id: &str,
    importers: Vec<DependencyDependent>,
    deployment_message: Option<String>,
    parent_path: Option<String>,
    email: &str,
    created_by: &str,
    permissioned_as: &str,
    db: &sqlx::Pool<sqlx::Postgres>,
    already_visited: Vec<String>,
    skip_ci_tests: bool,
) -> error::Result<()> {
    tracing::debug!(
        "Triggering dependents to recompute dependencies: {}",
        importers.iter().map(|dd| &dd.importer_path).join(",")
    );
    for DependencyDependent { importer_path, importer_kind, importer_node_ids } in importers.iter()
    {
        tracing::trace!("Processing dependency: {:?}", importer_path);
        if already_visited.contains(importer_path) {
            tracing::trace!("Skipping already visited dependency");
            continue;
        }

        let mut tx = db.clone().begin().await?;
        let mut args: HashMap<String, Box<RawValue>> = HashMap::new();
        if let Some(ref dm) = deployment_message {
            args.insert("deployment_message".to_string(), to_raw_value(&dm));
        }
        if let Some(ref p_path) = parent_path {
            args.insert("common_dependency_path".to_string(), to_raw_value(&p_path));
        }

        args.insert(
            "already_visited".to_string(),
            to_raw_value(&already_visited),
        );

        args.insert(
            "triggered_by_relative_import".to_string(),
            to_raw_value(&true),
        );
        if skip_ci_tests {
            args.insert("skip_ci_tests".to_string(), to_raw_value(&true));
        }

        let mut debouncing_settings = DebouncingSettings {
            debounce_key: Some(format!("{w_id}:{importer_path}:{importer_kind}:dependency")),
            debounce_delay_s: Some(5),
            ..Default::default()
        };

        let mut tag = None;
        let (job_payload, owner) = match importer_kind.as_str() {
            "script" => match sqlx::query!(
                "SELECT hash, created_by, extra_perms, codebase IS NOT NULL AS \"is_codebase!\" FROM script WHERE path = $1 AND workspace_id = $2 AND deleted = false AND archived = false ORDER BY created_at DESC LIMIT 1",
                importer_path,
                w_id
            )
            .fetch_optional(&mut *tx)
            .await?
            {
                Some(row) if row.is_codebase => {
                    // A codebase bundle carries its imports and only the CLI can rebuild it, so
                    // a relock would deploy a version with no bundle and every run would fail.
                    // Its importer rows are left alone: deleting them here, unserialized with
                    // deploys, can drop the rows of a plain version deployed meanwhile.
                    continue;
                }
                Some(row) => {
                    let hash = row.hash;
                    tracing::debug!("newest hash for {} is: {hash}", importer_path);

                    let info =
                        windmill_common::get_script_info_for_hash(None, db, w_id, hash).await?;
                    tag = windmill_common::scripts::dependency_job_tag(info.tag, &info.language);

                    (
                        JobPayload::Dependencies {
                            path: importer_path.clone(),
                            hash: ScriptHash(hash),
                            language: info.language,
                            dedicated_worker: info.dedicated_worker,
                            debouncing_settings,
                        },
                        ImporterOwner { author: row.created_by, extra_perms: Some(row.extra_perms), runs_as: None },
                    )
                }
                None => {
                    ScopedDependencyMap::clear_map_for_item(
                        importer_path,
                        w_id,
                        "script",
                        tx,
                        &None,
                    )
                    .await
                    .commit()
                    .await?;
                    continue;
                }
            },

            "flow" => match sqlx::query!(
                "SELECT flow_version.id, flow_version.created_by, flow.extra_perms FROM flow_version
                 JOIN flow ON flow.path = flow_version.path AND flow.workspace_id = flow_version.workspace_id
                 WHERE flow_version.path = $1 AND flow_version.workspace_id = $2
                 ORDER BY flow_version.created_at DESC LIMIT 1",
                importer_path,
                w_id
            )
            .fetch_optional(&mut *tx)
            .await?
            {
                Some(row) => {
                    tracing::debug!("Handling flow dependency update for: {}", importer_path);

                    args.insert(
                        "nodes_to_relock".to_string(),
                        to_raw_value(&importer_node_ids),
                    );

                    debouncing_settings.debounce_args_to_accumulate = Some(vec!["nodes_to_relock".into()]);

                    (
                        JobPayload::FlowDependencies {
                            path: importer_path.clone(),
                            version: row.id,
                            dedicated_worker: None,
                            debouncing_settings,
                        },
                        ImporterOwner { author: row.created_by, extra_perms: Some(row.extra_perms), runs_as: None },
                    )
                }
                None => {
                    ScopedDependencyMap::clear_map_for_item(importer_path, w_id, "flow", tx, &None)
                        .await
                        .commit()
                        .await?;
                    continue;
                }
            },

            "app" => match sqlx::query!(
                "SELECT app_version.id, app_version.created_by, app.extra_perms,
                    app.policy->>'on_behalf_of' AS on_behalf_of, app.policy->>'on_behalf_of_email' AS on_behalf_of_email
                 FROM app
                 JOIN app_version ON app_version.id = app.versions[array_upper(app.versions, 1)]
                 WHERE app.path = $1 AND app.workspace_id = $2",
                importer_path,
                w_id
            )
            .fetch_optional(&mut *tx)
            .await?
            {
                Some(row) => {
                    tracing::debug!("Handling app dependency update for: {}", importer_path);

                    args.insert(
                        "components_to_relock".to_string(),
                        to_raw_value(importer_node_ids),
                    );

                    debouncing_settings.debounce_args_to_accumulate = Some(vec!["components_to_relock".into()]);

                    (
                        JobPayload::AppDependencies { path: importer_path.clone(), version: row.id, debouncing_settings },
                        ImporterOwner {
                            author: row.created_by,
                            extra_perms: Some(row.extra_perms),
                            runs_as: row.on_behalf_of.zip(row.on_behalf_of_email),
                        },
                    )
                }
                None => {
                    ScopedDependencyMap::clear_map_for_item(importer_path, w_id, "app", tx, &None)
                        .await
                        .commit()
                        .await?;
                    continue;
                }
            },

            _ => {
                tracing::error!(
                    "unexpected importer kind: {kind:?} for path {path}",
                    kind = importer_kind,
                    path = importer_path
                );
                continue;
            }
        };

        let trigger = (
            created_by.to_string(),
            email.to_string(),
            permissioned_as.to_string(),
        );
        args.insert(RELOCK_DEPLOYER_ARG.to_string(), to_raw_value(&trigger));
        let (relock_created_by, relock_email, relock_permissioned_as) =
            match relock_identity(db, w_id, importer_path, owner, &trigger).await? {
                Some(identity) => identity,
                None => {
                    // Pushed anyway so the refusal shows where a failed relock does: the job
                    // fails before it reads the importer.
                    args.insert(
                        RELOCK_REFUSED_ARG.to_string(),
                        to_raw_value(&format!(
                            "{importer_path} was not relocked: whoever deployed its latest version \
                             is no longer an active member, and {created_by} cannot deploy it. \
                             Redeploy it to update its lock."
                        )),
                    );
                    trigger
                }
            };

        tracing::debug!("Pushing dependency job for: {}", importer_path);
        let (job_uuid, new_tx) = windmill_queue::push(
            db,
            PushIsolationLevel::Transaction(tx),
            &w_id,
            job_payload,
            windmill_queue::PushArgs { args: &args, extra: None },
            &relock_created_by,
            &relock_email,
            relock_permissioned_as,
            Some("trigger.dependents.to.recompute.dependencies"),
            None,
            Some(Utc::now() + Duration::seconds(*DEPENDENCY_JOB_DEBOUNCE_DELAY as i64)),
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
            None,
            false,
            None,
            None,
            None,
            None,
        )
        .await?;

        tracing::info!(
            "pushed dependency job due to common python path: {job_uuid} for path {path}",
            path = importer_path,
        );
        new_tx.commit().await?;
    }
    Ok(())
}
