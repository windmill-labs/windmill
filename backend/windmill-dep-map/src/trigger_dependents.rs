use std::collections::HashMap;

use chrono::{Duration, Utc};
use itertools::Itertools;
use serde_json::value::RawValue;
use windmill_common::auth::{fetch_authed_from_permissioned_as, is_writer_of_path};
use windmill_common::db::Authed;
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

/// Identities resolved during one fan-out, which many importers by the same few authors share.
/// Dropped with the fan-out, so a membership change is seen by the next deploy.
#[derive(Default)]
struct ResolvedIdentities {
    /// (principal, supplied email) to (username, email) when the principal is still active.
    principals: HashMap<(String, String), Option<(String, String)>>,
    trigger: Option<Option<Authed>>,
}

/// (username, email) of `principal` if it still names an active member, group or superadmin.
async fn active_principal(
    db: &sqlx::Pool<sqlx::Postgres>,
    w_id: &str,
    principal: &str,
    email: &str,
) -> error::Result<Option<(String, String)>> {
    let email = if email.is_empty() {
        get_email_from_permissioned_as(principal, w_id, db).await?
    } else {
        email.to_string()
    };
    let authed = match fetch_authed_from_permissioned_as(principal, &email, w_id, db).await {
        Ok(authed) => authed,
        Err(error::Error::NotFound(_)) => return Ok(None),
        Err(e) => return Err(e),
    };
    // A `u/` principal resolves only as an enabled member or a superadmin; the other
    // forms resolve whatever they name, so check they still name someone.
    let active = match principal.split_once('/') {
        Some(("u", _)) => true,
        Some(("g", group)) => group_exists(w_id, group, db).await?,
        _ => authed.is_admin,
    };
    Ok(active.then(|| (authed.username, authed.email)))
}

/// The identity a relock of `path` runs as, as (`created_by`, email, `permissioned_as`). A relock
/// processes the importer's code: an app's relocks run as its `on_behalf_of`, the identity its
/// runnables already run as (its version's author can be whoever started a deploying job, not the
/// identity the deploy ran as); anything else's as its author. Failing those: `trigger`, the
/// identity whose deploy queued the relock, if it may deploy `path` itself. `None` when none fits.
async fn relock_identity(
    db: &sqlx::Pool<sqlx::Postgres>,
    w_id: &str,
    path: &str,
    owner: ImporterOwner,
    trigger: &(String, String, String),
    resolved: &mut ResolvedIdentities,
) -> error::Result<Option<(String, String, String)>> {
    // The author's email is looked up on a miss, as it is not stored with the version.
    let author = (username_to_permissioned_as(&owner.author), String::new());
    for key in owner.runs_as.into_iter().chain(std::iter::once(author)) {
        let identity = match resolved.principals.get(&key) {
            Some(identity) => identity.clone(),
            None => {
                let identity = active_principal(db, w_id, &key.0, &key.1).await?;
                resolved.principals.insert(key.clone(), identity.clone());
                identity
            }
        };
        if let Some((username, email)) = identity {
            return Ok(Some((username, email, key.0)));
        }
    }
    if resolved.trigger.is_none() {
        let (_, trigger_email, trigger_principal) = trigger;
        resolved.trigger = Some(
            match fetch_authed_from_permissioned_as(trigger_principal, trigger_email, w_id, db)
                .await
            {
                Ok(authed) => Some(authed),
                Err(error::Error::NotFound(_)) => None,
                Err(e) => return Err(e),
            },
        );
    }
    Ok(resolved
        .trigger
        .as_ref()
        .and_then(Option::as_ref)
        .filter(|authed| is_writer_of_path(*authed, path, owner.extra_perms.as_ref()))
        .map(|_| trigger.clone()))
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
    let mut resolved = ResolvedIdentities::default();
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
                    // The push would be refused, and a failed push ends this loop: skip it so
                    // the importers after it still relock.
                    let refused = match info.language {
                        windmill_common::scripts::ScriptLang::Deno => {
                            windmill_common::worker::check_deno_enabled(w_id).err()
                        }
                        windmill_common::scripts::ScriptLang::Ansible => {
                            windmill_common::worker::check_ansible_enabled().err()
                        }
                        _ => None,
                    };
                    if let Some(e) = refused {
                        tracing::warn!("not relocking {importer_path} in {w_id}: {e}");
                        continue;
                    }
                    tag =windmill_common::scripts::dependency_job_tag(info.tag, &info.language);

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
            match relock_identity(db, w_id, importer_path, owner, &trigger, &mut resolved).await? {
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

        // A script's tag may have been stored before its workspace lost the use of it: the relock
        // then fails where a failed relock shows, on the default dependency tag.
        let tag = match tag {
            Some(t) if windmill_common::worker::DEPENDENCY_JOB_TAG.load().is_none() => {
                let checked = windmill_queue::check_tag_reserved_for_push(
                    db,
                    w_id,
                    windmill_queue::routed_tag(&job_payload, Some(&t), None),
                    &windmill_queue::PushArgs { args: &args, extra: None },
                    windmill_common::auth::run_identity_lifts_tag_restrictions(&relock_email),
                )
                .await;
                match checked {
                    Ok(()) => Some(t),
                    Err(e) => {
                        args.entry(RELOCK_REFUSED_ARG.to_string())
                            .or_insert_with(|| {
                                to_raw_value(&format!("{importer_path} was not relocked: {e}"))
                            });
                        None
                    }
                }
            }
            t => t,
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
