use std::collections::HashMap;

use chrono::{Duration, Utc};
use itertools::Itertools;
use serde_json::value::RawValue;
use windmill_common::error;
use windmill_common::jobs::JobPayload;
use windmill_common::runnable_settings::DebouncingSettings;
use windmill_common::scripts::ScriptHash;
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

pub async fn trigger_dependents_to_recompute_dependencies(
    w_id: &str,
    importers: Vec<DependencyDependent>,
    deployment_message: Option<String>,
    parent_path: Option<String>,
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
        // Each relock runs as whoever deployed the importer's latest version, as its own lock
        // did: it processes that author's code, not the code of the import that triggered it.
        let (job_payload, author) = match importer_kind.as_str() {
            "script" => match sqlx::query!(
                "SELECT hash, created_by, codebase IS NOT NULL AS \"is_codebase!\" FROM script WHERE path = $1 AND workspace_id = $2 AND deleted = false AND archived = false ORDER BY created_at DESC LIMIT 1",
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
                        row.created_by,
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
                "SELECT id, created_by FROM flow_version WHERE path = $1 AND workspace_id = $2 ORDER BY created_at DESC LIMIT 1",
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
                        row.created_by,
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
                "SELECT app_version.id, app_version.created_by FROM app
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
                        row.created_by,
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

        let Some(email) =
            windmill_common::users::resolve_username_to_email(w_id, &author, &mut *tx).await?
        else {
            tracing::warn!(
                "not relocking {importer_path}: its author {author} is no longer a member of {w_id}"
            );
            continue;
        };

        tracing::debug!("Pushing dependency job for: {}", importer_path);
        let (job_uuid, new_tx) = windmill_queue::push(
            db,
            PushIsolationLevel::Transaction(tx),
            &w_id,
            job_payload,
            windmill_queue::PushArgs { args: &args, extra: None },
            &author,
            &email,
            format!("u/{author}"),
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
