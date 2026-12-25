use std::borrow::Cow;
use std::collections::{BTreeMap, HashMap};
use std::fs::{create_dir_all, remove_dir_all};

#[cfg(feature = "python")]
use crate::ansible_executor::{get_git_repos_lock, AnsibleDependencyLocks};
use async_recursion::async_recursion;
use itertools::Itertools;
use serde_json::value::RawValue;
use serde_json::{from_value, json, Value};
use sha2::Digest;
use sqlx::types::Json;
use uuid::Uuid;
use windmill_common::assets::{
    clear_static_asset_usage, insert_static_asset_usage, AssetUsageKind,
};
use windmill_common::error::Error;
use windmill_common::error::Result;
use windmill_common::flows::{FlowModule, FlowModuleValue, FlowNodeId};
use windmill_common::jobs::JobKind;
use windmill_common::min_version::MIN_VERSION_SUPPORTS_DEBOUNCING_V2;
use windmill_common::scripts::{
    deploy_relocked_version, fetch_script_for_update, hash_script, ScriptHash, ScriptModule,
};
#[cfg(feature = "python")]
use windmill_common::worker::PythonAnnotations;
use windmill_common::worker::{to_raw_value, to_raw_value_owned, write_file, Connection};
use windmill_common::workspace_dependencies::{
    RawWorkspaceDependencies, WorkspaceDependenciesPrefetched,
};
use windmill_dep_map::scoped_dependency_map::{DependencyDependent, ScopedDependencyMap};
use windmill_dep_map::trigger_dependents::{
    relock_deployer, trigger_dependents_to_recompute_dependencies, RELOCK_ALL_APP_COMPONENTS,
    RELOCK_REFUSED_ARG,
};
#[cfg(feature = "python")]
use windmill_parser_yaml::AnsibleRequirements;

use windmill_common::{
    apps::{raw_app_runnables_map, AppScriptId, RAW_APP_RUNNABLES},
    cache::{self, RawData},
    error,
    flows::{add_virtual_items_if_necessary, FlowValue},
    scripts::ScriptLang,
    DB,
};
use windmill_dep_map::lock_hash::record_lock_hashes;
use windmill_dep_map::raw_app_runnables::RawAppRunnables;
pub use windmill_dep_map::{
    extract_referenced_paths, extract_relative_imports, process_relative_imports,
    refresh_dependency_map,
};
use windmill_git_sync::{
    handle_deployment_metadata, tally_deployed_object_changes, DeployedObject,
};
use windmill_queue::{
    append_logs, CanceledBy, MiniPulledJob, WMDEBUG_FORCE_NO_LEGACY_DEBOUNCING_COMPAT,
};

// TODO: To be removed in future versions
lazy_static::lazy_static! {
    static ref WMDEBUG_NO_HASH_CHANGE_ON_DJ: bool = std::env::var("WMDEBUG_NO_HASH_CHANGE_ON_DJ").is_ok();
    static ref WMDEBUG_NO_NEW_FLOW_VERSION_ON_DJ: bool = std::env::var("WMDEBUG_NO_NEW_FLOW_VERSION_ON_DJ").is_ok();
    static ref WMDEBUG_NO_NEW_APP_VERSION_ON_DJ: bool = std::env::var("WMDEBUG_NO_NEW_APP_VERSION_ON_DJ").is_ok();
    static ref WMDEBUG_NO_COMPONENTS_TO_RELOCK: bool = std::env::var("WMDEBUG_NO_COMPONENTS_TO_RELOCK").is_ok();
    static ref WMDEBUG_NO_RELOCK_SKIP_OPTIMIZATION: bool = std::env::var("WMDEBUG_NO_RELOCK_SKIP_OPTIMIZATION").is_ok();
}

use crate::common::{MaybeLock, OccupancyMetrics};
use crate::csharp_executor::generate_nuget_lockfile;

#[cfg(feature = "java")]
use crate::java_executor;

#[cfg(feature = "rlang")]
use crate::r_executor;
#[cfg(feature = "ruby")]
use crate::ruby_executor;

#[cfg(feature = "php")]
use crate::php_executor::{composer_install, parse_php_imports};
#[cfg(feature = "python")]
use crate::python_executor::{create_dependencies_dir, handle_python_reqs, uv_pip_compile};
#[cfg(feature = "rust")]
use crate::rust_executor::generate_cargo_lockfile;
use crate::{
    bun_executor::gen_bun_lockfile, deno_executor::generate_deno_lock,
    go_executor::install_go_dependencies,
};

/// Queue a build of the just-deployed script's binary when the instance opts into it.
///
/// It gets its own job rather than running inline: a release build takes minutes and the
/// deploy must not block on it, and the configured tag lets the build land on a pool that
/// has the toolchain and, since the cache key is per OS/arch, the platform the runtime
/// workers use. Deploys that supply their own lock never reach a dependency job at all and
/// queue theirs from `create_script_internal` instead.
async fn maybe_queue_binary_prebuild(
    db: &DB,
    job: &MiniPulledJob,
    hash: ScriptHash,
    lock: &str,
) -> Result<()> {
    let (Some(path), Some(lang)) = (job.runnable_path.clone(), job.script_lang) else {
        return Ok(());
    };
    let Some(prebuild) =
        windmill_queue::binary_prebuild::binary_prebuild_job(db, &path, hash, lang, Some(lock))
            .await?
    else {
        return Ok(());
    };

    let (uuid, tx) = windmill_queue::push(
        db,
        windmill_queue::PushIsolationLevel::IsolatedRoot(db.clone()),
        &job.workspace_id,
        prebuild.payload,
        windmill_queue::PushArgs { args: &prebuild.args, extra: None },
        &job.created_by,
        &job.permissioned_as_email,
        job.permissioned_as.clone(),
        Some("auto.build.binary.on.deploy"),
        None,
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
        None,
        false,
        None,
        None,
        None,
        None,
    )
    .await?;
    tx.commit().await?;
    tracing::info!("pushed auto-build binary job {uuid} for {path}");
    Ok(())
}

/// Compile the already-deployed version of a script and push the artifact to the shared
/// binary cache, so the first run of it does not pay the compile.
async fn handle_build_binary_job(
    job: &MiniPulledJob,
    script_data: &cache::ScriptData,
    mem_peak: &mut i32,
    canceled_by: &mut Option<CanceledBy>,
    job_dir: &str,
    db: &DB,
    worker_name: &str,
    base_internal_url: &str,
    occupancy_metrics: &mut OccupancyMetrics,
) -> Result<Box<RawValue>> {
    let lang = job
        .script_lang
        .ok_or_else(|| Error::internal_err("Job language required for build jobs".to_owned()))?;
    // A deploy of these languages always writes a lock, and the run path derives both the
    // cache key and the build profile from it, so there is nothing sound to build without
    // one — the artifact would land under a key no run looks up.
    let Some(lock) = script_data.lock.as_deref().filter(|l| !l.is_empty()) else {
        return Ok(to_raw_value_owned(
            json!({ "status": "skipped", "reason": "script has no lockfile" }),
        ));
    };
    // The instance is configured for one (the push checks the setting), but this worker's
    // build may lack the object-store features, in which case the artifact would never
    // leave its disk. Say so rather than producing a green job that shared nothing.
    if !crate::global_cache::object_store_available().await {
        return Ok(to_raw_value_owned(json!({
            "status": "skipped",
            "reason": "this worker cannot reach an object store, so the binary \
                       would not be shared with other workers",
        })));
    }
    // A multi-file script compiles against its companion modules, so the build dir has to
    // hold what a run's would. Same call, same `base_dir` (only Python takes one), so the
    // compiler sees the layout it sees at run time.
    if let Some(modules) = script_data.modules.as_ref() {
        crate::worker::write_module_files(job_dir, modules, None, Some(lang)).await?;
    }

    let conn = Connection::from(db.clone());
    let code = &script_data.code;

    let logs = match lang {
        ScriptLang::Rust => {
            #[cfg(not(feature = "rust"))]
            return Err(Error::internal_err(
                "Rust requires the rust feature to be enabled".to_string(),
            ));

            #[cfg(feature = "rust")]
            crate::rust_executor::prebuild_rust_binary(
                job,
                code,
                lock,
                mem_peak,
                canceled_by,
                job_dir,
                &conn,
                worker_name,
                base_internal_url,
                occupancy_metrics,
                script_data.modules.as_ref(),
            )
            .await?
        }
        ScriptLang::Go => {
            crate::go_executor::prebuild_go_binary(
                job,
                code,
                lock,
                mem_peak,
                canceled_by,
                job_dir,
                &conn,
                worker_name,
                base_internal_url,
                occupancy_metrics,
                script_data.modules.as_ref(),
            )
            .await?
        }
        ScriptLang::CSharp => {
            #[cfg(not(feature = "csharp"))]
            return Err(Error::internal_err(
                "C# requires the csharp feature to be enabled".to_string(),
            ));

            #[cfg(feature = "csharp")]
            crate::csharp_executor::prebuild_csharp_binary(
                job,
                code,
                lock,
                mem_peak,
                canceled_by,
                job_dir,
                &conn,
                worker_name,
                base_internal_url,
                occupancy_metrics,
                script_data.modules.as_ref(),
            )
            .await?
        }
        _ => {
            return Ok(to_raw_value_owned(json!({
                "status": "skipped",
                "reason": format!("{} binaries are not cached in object storage", lang.as_str()),
            })))
        }
    };

    Ok(match logs {
        Some(logs) => {
            append_logs(&job.id, &job.workspace_id, &logs, &conn).await;
            to_raw_value_owned(json!({ "status": "Binary built and cached" }))
        }
        None => {
            to_raw_value_owned(json!({ "status": "skipped", "reason": "binary already in cache" }))
        }
    })
}

#[tracing::instrument(level = "trace", skip_all)]
pub async fn handle_dependency_job(
    job: &MiniPulledJob,
    preview_data: Option<&RawData>,
    mem_peak: &mut i32,
    canceled_by: &mut Option<CanceledBy>,
    job_dir: &str,
    db: &DB,
    worker_name: &str,
    worker_dir: &str,
    base_internal_url: &str,
    token: &str,
    occupancy_metrics: &mut OccupancyMetrics,
    raw_workspace_dependencies_o: Option<RawWorkspaceDependencies>,
    deployment_tallied: &mut bool,
) -> error::Result<Box<RawValue>> {
    // Processing a dependency job - these jobs handle lockfile generation and dependency updates
    // for scripts, flows, and apps when their dependencies or imported scripts change
    tracing::debug!(
        "Processing dependency job for path: {:?}",
        job.runnable_path()
    );
    let script_path = job.runnable_path();
    let w_id = &job.workspace_id;

    let triggered_by_relative_import = job
        .args
        .as_ref()
        .map(|x| x.get("triggered_by_relative_import").is_some())
        .unwrap_or_default();

    // A build pass reads the same script data but writes none of the deploy state below,
    // including the `lock_error_logs` stamp on a fetch failure: the version it builds is
    // already deployed and healthy, and a transient read error is not a broken lock.
    let is_build_job =
        windmill_queue::binary_prebuild::is_build_binary_job(job.args.as_ref().map(|x| &x.0));
    if is_build_job {
        // Claimed before anything that can fail: the deploy that queued this job already
        // tallied its version, so the caller's failure fallback must not tally it again on
        // any path out of here, including the fetch below.
        *deployment_tallied = true;
    }

    // A relative-import relock deploys nothing until `commit_relock` says so, while the
    // caller's fallback tally assumes a failed dependency job left a deployed version behind.
    // Claim the tally here; the failure path hands it back once it has minted the version
    // that carries the error.
    if triggered_by_relative_import {
        *deployment_tallied = true;
    }

    // A relative-import relock locks the path's live version as of now, not the hash captured
    // when the job was pushed: a deploy can land during the debounce delay, after which that
    // hash names an archived version. What it generates is committed against the live version
    // re-read under a row lock, so a deploy landing mid-generation is caught there too.
    let target_hash = if triggered_by_relative_import {
        let head = live_head(db, w_id, script_path).await?;
        if head.is_codebase {
            // The fan-out skips codebase importers (see `trigger_dependents`), but a codebase
            // deploy can land after this relock was queued.
            let log_msg = "\nCodebase script: its bundle carries its imports, no relock needed";
            append_logs(&job.id, w_id, log_msg, &db.into()).await;
            return Ok(to_raw_value_owned(
                json!({ "status": "Skipped: codebase script, no relock needed" }),
            ));
        }
        if job.runnable_id != Some(ScriptHash(head.hash)) {
            requeue_for_newer_version(db, &job, script_dependent(script_path)).await?;
            return Ok(to_raw_value_owned(
                json!({ "status": NEWER_VERSION_REQUEUED }),
            ));
        }
        Some(ScriptHash(head.hash))
    } else {
        job.runnable_id
    };

    // `JobKind::Dependencies` job store either:
    // - A saved script `hash` in the `script_hash` column.
    // - Preview raw lock and code in the `queue` or `job` table.
    let script_data = &match target_hash {
        // Read straight from the database: the cache pins a version's data under its hash for
        // as long as this worker lives, and the live version may still be waiting on its own
        // dependency job's lock, which lands in place. A run resolving to it on this worker
        // would then get no lock from the cache at all.
        Some(hash) if triggered_by_relative_import => {
            let raw = cache::script::fetch_script_from_db(db, hash, std::panic::Location::caller())
                .await?;
            Cow::Owned(std::sync::Arc::new(cache::ScriptData {
                lock: raw.lock,
                code: raw.content,
                modules: raw.modules,
            }))
        }
        Some(hash) => match cache::script::fetch(&Connection::from(db.clone()), hash).await {
            Ok(d) => Cow::Owned(d.0),
            Err(e) => {
                // The live version of a relative-import relock is what runs resolve to, and
                // `lock_error_logs` on it takes it out of resolution; the job carries the
                // error instead, since it deployed nothing.
                if !is_build_job && !triggered_by_relative_import {
                    let logs2 = sqlx::query_scalar!(
                        "SELECT logs FROM job_logs WHERE job_id = $1 AND workspace_id = $2",
                        &job.id,
                        &job.workspace_id
                    )
                    .fetch_optional(db)
                    .await?
                    .flatten()
                    .unwrap_or_else(|| "no logs".to_string());
                    sqlx::query!(
                        "UPDATE script SET lock_error_logs = $1 WHERE hash = $2 AND workspace_id = $3",
                        &format!("{logs2}\n{e}"),
                        &job.runnable_id.unwrap_or(ScriptHash(0)).0,
                        &job.workspace_id
                    )
                    .execute(db)
                    .await?;
                }
                return Err(Error::ExecutionErr(format!(
                    "Error creating schema validator: {e}"
                )));
            }
        },
        _ => match preview_data {
            Some(RawData::Script(data)) => Cow::Borrowed(data),
            _ => return Err(Error::internal_err("expected script hash")),
        },
    };

    if is_build_job {
        return handle_build_binary_job(
            job,
            script_data,
            mem_peak,
            canceled_by,
            job_dir,
            db,
            worker_name,
            base_internal_url,
            occupancy_metrics,
        )
        .await;
    }

    // Extract temp_script_refs from job args (path -> hash mapping for temp storage)
    let temp_script_refs: Option<HashMap<String, String>> = job
        .args
        .as_ref()
        .and_then(|x| x.get("temp_script_refs"))
        .and_then(|v| serde_json::from_str(v.get()).ok());

    let content = match refused_relock(&job) {
        Some(reason) => Err(Error::ExecutionErr(reason)),
        None => {
            capture_dependency_job(
                &job.id,
                job.script_lang.as_ref().map(|v| Ok(v)).unwrap_or_else(|| {
                    Err(Error::internal_err(
                        "Job Language required for dependency jobs".to_owned(),
                    ))
                })?,
                &script_data.code,
                mem_peak,
                canceled_by,
                job_dir,
                db,
                worker_name,
                &job.workspace_id,
                worker_dir,
                base_internal_url,
                token,
                script_path,
                script_data.modules.as_ref(),
                occupancy_metrics,
                &raw_workspace_dependencies_o,
                None,
                triggered_by_relative_import,
                script_path,
                None,
                "script",
                &temp_script_refs,
            )
            .await
        }
    };

    let (deployment_message, parent_path) =
        get_deployment_msg_and_parent_path_from_args(job.args.clone());

    match content {
        Ok(content) => {
            let Some(current_hash) = target_hash else {
                // it a one-off raw script dependency job, no need to update the db
                return Ok(to_raw_value_owned(
                    json!({ "status": "Successful lock file generation", "lock": content }),
                ));
            };

            // Generate lockfiles for module files (if any).
            //
            // Not for dbt: a dbt script's modules are its dbt project, not
            // helper code with dependencies of its own. The parent lock above
            // already ran `dbt deps` and `dbt parse` over the whole project,
            // which is the one dependency pass it has. Locking each file
            // separately would re-materialise the bundle and re-invoke dbt once
            // per file, so a project of N files pays N project-sized passes and
            // a large one times the deploy out.
            let per_module_locks = job.script_lang != Some(ScriptLang::Dbt);
            let updated_modules =
                if let Some(modules) = script_data.modules.as_ref().filter(|_| per_module_locks) {
                    let mut updated = modules.clone();
                    for (module_path, module) in updated.iter_mut() {
                        if module.content.is_empty() {
                            continue;
                        }
                        match capture_dependency_job(
                            &job.id,
                            &module.language,
                            &module.content,
                            mem_peak,
                            canceled_by,
                            job_dir,
                            db,
                            worker_name,
                            &job.workspace_id,
                            worker_dir,
                            base_internal_url,
                            token,
                            script_path,
                            script_data.modules.as_ref(),
                            occupancy_metrics,
                            &raw_workspace_dependencies_o,
                            module.lock.as_deref(),
                            // A module that was never locked has nothing a skip could hand
                            // back; the path's lock is the parent script's, not its own.
                            triggered_by_relative_import && module.lock.is_some(),
                            script_path,
                            None,
                            "script",
                            &None,
                        )
                        .await
                        {
                            Ok(lock) => {
                                module.lock = Some(lock);
                            }
                            Err(e) => {
                                tracing::warn!(
                                    "Failed to generate lockfile for module {module_path}: {e}"
                                );
                            }
                        }
                    }
                    Some(updated)
                } else {
                    None
                };

            let deployed_hash = if triggered_by_relative_import {
                match commit_relock(
                    db,
                    w_id,
                    script_path,
                    current_hash,
                    Some(&content),
                    updated_modules.as_ref(),
                    None,
                    deployment_message.clone(),
                )
                .await?
                {
                    RelockOutcome::Deployed(hash) => hash,
                    RelockOutcome::Unchanged => {
                        let log_msg = "\nLock unchanged: no new version deployed";
                        tracing::info!(workspace_id = %w_id, job_id = %job.id, "{log_msg}");
                        append_logs(&job.id, w_id, log_msg, &db.into()).await;
                        // The imports may have moved even though the result did not, and the
                        // map is what this importer's next skip check reads.
                        refresh_dependency_map(
                            db,
                            w_id,
                            script_path,
                            &parent_path,
                            &script_data.code,
                            &job.script_lang,
                        )
                        .await?;
                        return Ok(to_raw_value_owned(
                            json!({ "status": "Lock unchanged, no new version deployed", "lock": content }),
                        ));
                    }
                    RelockOutcome::Superseded(head) => {
                        let log_msg = format!(
                            "\nVersion {head} was deployed while this lock was generated; discarding it and queueing a relock of that version"
                        );
                        tracing::info!(workspace_id = %w_id, job_id = %job.id, "{log_msg}");
                        append_logs(&job.id, w_id, log_msg, &db.into()).await;
                        requeue_relock(
                            db,
                            job,
                            script_dependent(script_path),
                            deployment_message,
                            parent_path,
                        )
                        .await?;
                        return Ok(to_raw_value_owned(
                            json!({ "status": "Lock generation superseded by a newer version", "lock": content }),
                        ));
                    }
                }
            } else {
                // We do not create new row for this update
                // That means we can keep current hash and just update lock
                // Also store lockfile hash for dependency change detection
                let lockfile_hash = windmill_common::scripts::hash_script(&content);
                let updated_modules_json = updated_modules
                    .as_ref()
                    .and_then(|m| serde_json::to_value(m).ok());
                sqlx::query!(
                    "WITH update_lock AS (
                        UPDATE script SET lock = $1, modules = COALESCE($6, modules) WHERE hash = $2 AND workspace_id = $3
                    )
                    INSERT INTO lock_hash (workspace_id, path, lockfile_hash)
                    VALUES ($3, $4, $5)
                    ON CONFLICT (workspace_id, path) DO UPDATE SET lockfile_hash = $5",
                    &content,
                    &current_hash.0,
                    w_id,
                    script_path,
                    &lockfile_hash,
                    updated_modules_json
                )
                .execute(db)
                .await?;

                // `lock` has been updated; invalidate the cache.
                // Since only worker that ran this Dependency Job has the cache
                // we do not need to think about invalidating cache for other workers.
                cache::script::invalidate(current_hash);
                current_hash
            };
            // The version only became runnable now, so this process still resolves the path to
            // the one before it. Only the runnable-hash cache: the import-side caches ignore the
            // lock, so evicting this process' half of that pair here would key a bundle by a
            // hash whose content cache has not caught up.
            windmill_common::invalidate_deployed_script_hash_cache(w_id, script_path);

            if restart_perpetual_runs_from_args(job.args.as_ref()) {
                windmill_queue::restart_perpetual_runs_on_new_version(
                    db,
                    w_id,
                    script_path,
                    &job.created_by,
                )
                .await;
            }

            if let Err(e) = handle_deployment_metadata(
                &job.permissioned_as_email,
                &job.created_by,
                &db,
                &w_id,
                DeployedObject::Script {
                    hash: deployed_hash,
                    path: script_path.to_string(),
                    parent_path: parent_path.clone(),
                },
                deployment_message.clone(),
                false,
                // As the flow and app dependency handlers do — it names the rename
                // in the git-sync commit. The tally ignores it off a request task.
                parent_path.as_deref(),
            )
            .await
            {
                tracing::error!(%e, "error handling deployment metadata");
            }
            // The tally is part of what `handle_deployment_metadata` does; anything
            // that fails below must not make the caller record it a second time.
            *deployment_tallied = true;

            process_relative_imports(
                db,
                Some(job.id),
                job.args.as_ref(),
                &job.workspace_id,
                script_path,
                parent_path,
                deployment_message,
                &script_data.code,
                &job.script_lang,
                &job.permissioned_as_email,
                &job.created_by,
                &job.permissioned_as,
            )
            .await?;

            // Trigger CI tests for items that reference this script
            tracing::debug!(
                "CI test trigger: checking for tests referencing script {}",
                script_path
            );
            if !arg_is_true(job.args.as_ref(), "skip_ci_tests") {
                let db2 = db.clone();
                let w_id2 = w_id.to_string();
                let script_path2 = script_path.to_string();
                tokio::spawn(async move {
                    if let Err(e) = windmill_dep_map::ci_tests::trigger_ci_tests_after_lock(
                        &db2,
                        &w_id2,
                        &script_path2,
                        triggered_by_relative_import,
                    )
                    .await
                    {
                        tracing::error!(%e, "error triggering CI tests after script lock generation");
                    }
                });
            }

            if let Err(e) = maybe_queue_binary_prebuild(db, job, deployed_hash, &content).await {
                tracing::error!(%e, "error queueing the auto-build binary job for {script_path}");
            }

            Ok(to_raw_value_owned(
                json!({ "status": "Successful lock file generation", "lock": content }),
            ))
        }
        Err(error) => {
            let logs2 = sqlx::query_scalar!(
                "SELECT logs FROM job_logs WHERE job_id = $1 AND workspace_id = $2",
                &job.id,
                &job.workspace_id
            )
            .fetch_optional(db)
            .await?
            .flatten()
            .unwrap_or_else(|| "no logs".to_string());
            let error_logs = format!("{logs2}\n{error}");
            if let (true, Some(hash)) = (triggered_by_relative_import, target_hash) {
                // The same shape a failed deploy leaves: a version without a lock that carries
                // the error, so it shows on the script while runs keep resolving to the last
                // version that has one. Only that version is the caller's fallback to tally;
                // one that landed meanwhile owns its own lock, and a commit that failed left
                // nothing.
                match commit_relock(
                    db,
                    w_id,
                    script_path,
                    hash,
                    None,
                    None,
                    Some(&error_logs),
                    deployment_message.clone(),
                )
                .await
                {
                    Ok(RelockOutcome::Deployed(_)) => *deployment_tallied = false,
                    Ok(RelockOutcome::Superseded(_)) => {
                        if let Err(e) = requeue_relock(
                            db,
                            job,
                            script_dependent(script_path),
                            deployment_message,
                            parent_path,
                        )
                        .await
                        {
                            tracing::error!(%e, "error queueing a relock of {script_path}")
                        }
                    }
                    Ok(RelockOutcome::Unchanged) => {}
                    Err(e) => {
                        tracing::error!(%e, "error recording the failed relock of {script_path}")
                    }
                }
            } else {
                sqlx::query!(
                    "UPDATE script SET lock_error_logs = $1 WHERE hash = $2 AND workspace_id = $3",
                    &error_logs,
                    &job.runnable_id.unwrap_or(ScriptHash(0)).0,
                    &job.workspace_id
                )
                .execute(db)
                .await?;
            }
            Err(Error::ExecutionErr(format!(
                "Error locking file: {error}\n\nlogs:\n{}",
                remove_ansi_codes(&logs2)
            )))?
        }
    }
}

struct LiveHead {
    hash: i64,
    is_codebase: bool,
}

/// The version of `script_path` that runs resolve to, which is what a relative-import relock
/// locks. `NotFound` when the path holds none, which a job pushed for a path since archived or
/// deleted reports as its own failure.
async fn live_head(db: &DB, w_id: &str, script_path: &str) -> error::Result<LiveHead> {
    sqlx::query_as!(
        LiveHead,
        "SELECT hash, codebase IS NOT NULL AS \"is_codebase!\" FROM script WHERE path = $1 AND workspace_id = $2 AND deleted = false AND archived = false ORDER BY created_at DESC LIMIT 1",
        script_path,
        w_id
    )
    .fetch_optional(db)
    .await?
    .ok_or_else(|| {
        Error::NotFound(format!(
            "Non-archived script with path '{script_path}' not found"
        ))
    })
}

enum RelockOutcome {
    /// A new version carrying the result is the live one.
    Deployed(ScriptHash),
    /// The live version already holds this lock and these module locks; nothing was written.
    Unchanged,
    /// The live version is no longer the one the lock was generated for; nothing was written.
    Superseded(ScriptHash),
}

/// Commits what a relative-import relock produced against the path's live version, read under
/// a row lock so relocks of one path serialize on it.
///
/// A result equal to the live version's lock and module locks writes nothing: the importer's
/// dependencies did not move, and a new version would deploy byte-identical content and then
/// walk its own importers for nothing. A `lock` of `None` is a failed generation and always
/// deploys, as the version that carries the error.
async fn commit_relock(
    db: &DB,
    w_id: &str,
    script_path: &str,
    generated_for: ScriptHash,
    lock: Option<&str>,
    modules: Option<&HashMap<String, ScriptModule>>,
    lock_error_logs: Option<&str>,
    deployment_message: Option<String>,
) -> error::Result<RelockOutcome> {
    let mut tx = db.begin().await?;
    let mut head = None;
    for _ in 0..4 {
        head = fetch_script_for_update(script_path, w_id, &mut *tx).await?;
        if head.is_some() {
            break;
        }
        // Having waited on the live version's row lock, the statement re-checked that row
        // once the holder committed, found it archived, and returned nothing: the successor
        // the holder inserted is not in the statement's snapshot. A fresh statement sees it,
        // unless yet another writer got there first, so this goes around a few times before
        // concluding the path holds no live version.
    }
    let Some(head) = head else {
        return Err(Error::NotFound(format!(
            "Non-archived script with path '{script_path}' not found"
        )));
    };
    if head.hash != generated_for {
        // A deploy landed while the lock was generated. It carried its own lock or queued its
        // own dependency job, and this lock describes content that is no longer live.
        return Ok(RelockOutcome::Superseded(head.hash));
    }
    let lock_hash_entry = lock.map(|lock| (script_path.to_string(), hash_script(lock)));
    if let Some(lock) = lock {
        let modules_unchanged = modules.map_or(true, |m| head.modules.as_ref() == Some(m));
        if head.lock.as_deref() == Some(lock) && modules_unchanged {
            // The hash row is still written, and under the same row lock: a version deployed
            // before lock hashes were recorded has none, so its importers cannot skip until
            // it does, and a deploy that takes the lock next must not have the hash it records
            // overwritten by this one.
            record_lock_hashes(&mut tx, w_id, lock_hash_entry.as_slice()).await?;
            tx.commit().await?;
            return Ok(RelockOutcome::Unchanged);
        }
    }
    let new_hash = deploy_relocked_version(
        &mut tx,
        head,
        deployment_message,
        lock,
        modules,
        lock_error_logs,
    )
    .await?;
    record_lock_hashes(&mut tx, w_id, lock_hash_entry.as_slice()).await?;
    tx.commit().await?;
    Ok(RelockOutcome::Deployed(ScriptHash(new_hash)))
}

/// Queues another relative-import relock of `dependent`, through the same push the fan-out
/// uses. The version live now was deployed while a lock was generated for its predecessor;
/// when that deploy was a sibling relock it queued nothing for this path, and a deploy of an
/// edited app carries the locks of the version it was edited from, so the result just
/// discarded may have been the only one generated against the current imports.
async fn requeue_relock(
    db: &DB,
    job: &MiniPulledJob,
    dependent: DependencyDependent,
    deployment_message: Option<String>,
    parent_path: Option<String>,
) -> error::Result<()> {
    let already_visited = job
        .args
        .as_ref()
        .and_then(|x| x.get("already_visited"))
        .and_then(|v| serde_json::from_str::<Vec<String>>(v.get()).ok())
        .unwrap_or_default();
    let (created_by, email, permissioned_as) = relock_deployer(job.args.as_ref().map(|x| &x.0))
        .unwrap_or_else(|| {
            (
                job.created_by.clone(),
                job.permissioned_as_email.clone(),
                job.permissioned_as.clone(),
            )
        });
    trigger_dependents_to_recompute_dependencies(
        &job.workspace_id,
        vec![dependent],
        deployment_message,
        parent_path,
        &email,
        &created_by,
        &permissioned_as,
        db,
        already_visited,
        arg_is_true(job.args.as_ref(), "skip_ci_tests"),
    )
    .await
}

const NEWER_VERSION_REQUEUED: &str = "Skipped: a newer version was deployed, relock requeued";

/// A relative-import relock runs as the identity its queued version calls for, which a version
/// deployed since may not, so it is queued again for that version rather than run on it.
async fn requeue_for_newer_version(
    db: &DB,
    job: &MiniPulledJob,
    dependent: DependencyDependent,
) -> error::Result<()> {
    let (deployment_message, parent_path) =
        get_deployment_msg_and_parent_path_from_args(job.args.clone());
    requeue_relock(db, job, dependent, deployment_message, parent_path).await
}

fn script_dependent(script_path: &str) -> DependencyDependent {
    DependencyDependent {
        importer_path: script_path.to_string(),
        importer_kind: "script".to_string(),
        importer_node_ids: None,
    }
}

/// The version an app is served from, which is the one a relative-import relock rewrites.
async fn published_app_version(db: &DB, w_id: &str, app_path: &str) -> error::Result<Option<i64>> {
    Ok(sqlx::query_scalar!(
        "SELECT versions[array_upper(versions, 1)] FROM app WHERE path = $1 AND workspace_id = $2",
        app_path,
        w_id
    )
    .fetch_optional(db)
    .await?
    .flatten())
}

/// The dependency-map node id of every inline script of an app version's `value`.
fn app_component_ids(value: &Value) -> error::Result<Vec<String>> {
    let mut ids = vec![];
    windmill_common::apps::traverse_app_inline_scripts(value, None, &mut |_, id| {
        ids.push(id.unwrap_or_default());
        Ok(())
    })?;
    ids.sort();
    ids.dedup();
    Ok(ids)
}

/// A raw app's runnables are recorded in the dependency map under their name in `runnables`.
/// Versions deployed before that recorded every runnable under the empty node id, so a relock
/// asking for that id relocks each of them.
fn expand_legacy_raw_app_components(
    components_to_relock: Option<Vec<String>>,
    value: &Value,
) -> Option<Vec<String>> {
    let mut components = components_to_relock?;
    if let Some(i) = components.iter().position(String::is_empty) {
        components.swap_remove(i);
        if let Some(Value::Object(runnables)) = value.get(RAW_APP_RUNNABLES) {
            components.extend(runnables.keys().cloned());
        }
    }
    Some(components)
}

fn remove_ansi_codes(s: &str) -> String {
    lazy_static::lazy_static! {
        static ref ANSI_REGEX: regex::Regex = regex::Regex::new(r"\x1b\[[0-9;]*[a-zA-Z]").unwrap();
    }
    ANSI_REGEX.replace_all(s, "").to_string()
}

/// Why a relock was queued without an identity to run as, see [`RELOCK_REFUSED_ARG`].
fn refused_relock(job: &MiniPulledJob) -> Option<String> {
    let reason = job.args.as_ref()?.get(RELOCK_REFUSED_ARG)?;
    serde_json::from_str(reason.get()).ok()
}

pub async fn handle_flow_dependency_job(
    job: MiniPulledJob,
    preview_data: Option<&RawData>,
    mem_peak: &mut i32,
    canceled_by: &mut Option<CanceledBy>,
    job_dir: &str,
    db: &sqlx::Pool<sqlx::Postgres>,
    worker_name: &str,
    worker_dir: &str,
    base_internal_url: &str,
    token: &str,
    occupancy_metrics: &mut OccupancyMetrics,
    raw_workspace_dependencies_o: Option<RawWorkspaceDependencies>,
    deployment_tallied: &mut bool,
) -> error::Result<Box<serde_json::value::RawValue>> {
    tracing::debug!("Processing flow dependency job");
    tracing::trace!("Job details: {:?}", &job);
    tracing::trace!("Preview data: {:?}", &preview_data);
    let job_path = job.runnable_path.clone().ok_or_else(|| {
        error::Error::internal_err(
            "Cannot resolve flow dependencies for flow without path".to_string(),
        )
    })?;

    let skip_flow_update = job
        .args
        .as_ref()
        .map(|x| {
            x.get("skip_flow_update")
                .map(|v| serde_json::from_str::<bool>(v.get()).ok())
                .flatten()
        })
        .flatten()
        .unwrap_or(false);

    let triggered_by_relative_import = job
        .args
        .as_ref()
        .map(|x| x.get("triggered_by_relative_import").is_some())
        .unwrap_or_default();

    // Extract temp_script_refs from job args (path -> hash mapping for temp storage)
    let temp_script_refs: Option<HashMap<String, String>> = job
        .args
        .as_ref()
        .and_then(|x| x.get("temp_script_refs"))
        .and_then(|v| serde_json::from_str(v.get()).ok());

    let version = if skip_flow_update {
        None
    } else {
        Some(
            job.runnable_id
                .clone()
                .ok_or_else(|| {
                    Error::internal_err(
                        "Flow Dependency requires script hash (flow version)".to_owned(),
                    )
                })?
                .0,
        )
    };

    tracing::trace!("Job details: {:?}", &job);
    let (deployment_message, parent_path) =
        get_deployment_msg_and_parent_path_from_args(job.args.clone());

    let nodes_to_relock = job
        .args
        .as_ref()
        .map(|x| {
            x.get("nodes_to_relock")
                .map(|v| serde_json::from_str::<Vec<String>>(v.get()).ok())
                .flatten()
        })
        .flatten();

    tracing::debug!("Nodes to relock: {:?}", &nodes_to_relock);
    let raw_deps = job
        .args
        .as_ref()
        .map(|x| {
            x.get("raw_deps")
                .map(|v| serde_json::from_str::<HashMap<String, String>>(v.get()).ok())
                .flatten()
        })
        .flatten();

    // `JobKind::FlowDependencies` job store either:
    // - A saved flow version `id` in the `script_hash` column.
    // - Preview raw flow in the `queue` or `job` table.
    let (mut flow, mut extras) = match job.runnable_id {
        Some(ScriptHash(id)) => {
            let flow = cache::flow::fetch_version(db, &job.workspace_id, id).await?;
            (flow.value().clone(), flow.extras())
        }
        _ => match preview_data {
            Some(RawData::Flow(data)) => (data.value().clone(), data.extras()),
            _ => return Err(Error::internal_err("expected script hash")),
        },
    };

    // When triggered by a relative import (e.g. a dependent script was updated),
    // the flow may have been updated between job creation and execution: a newer
    // version is relocked by a job of its own. Otherwise read the current flow value
    // from the flow table to avoid overwriting it with a stale one.
    let version = if triggered_by_relative_import && !skip_flow_update {
        // One statement, so the value read is the latest version's: a deploy writes both in one
        // transaction, and the relock runs as the identity its queued version calls for.
        let current = sqlx::query!(
            "SELECT value AS \"value!: Json<Box<RawValue>>\",
                (SELECT id FROM flow_version WHERE path = $1 AND workspace_id = $2
                 ORDER BY created_at DESC LIMIT 1) AS latest_version
             FROM flow WHERE path = $1 AND workspace_id = $2",
            job_path,
            job.workspace_id
        )
        .fetch_optional(db)
        .await?;

        if let Some((raw_flow_value, Some(latest_version))) =
            current.map(|r| (r.value, r.latest_version))
        {
            if version != Some(latest_version) {
                let dependent = DependencyDependent {
                    importer_path: job_path.clone(),
                    importer_kind: "flow".to_string(),
                    importer_node_ids: nodes_to_relock.clone(),
                };
                requeue_for_newer_version(db, &job, dependent).await?;
                return Ok(to_raw_value_owned(
                    json!({ "status": NEWER_VERSION_REQUEUED }),
                ));
            }
            // The flow table rather than the version cache: it holds the locks a concurrent
            // FlowDependencies job from a direct flow update may have computed.
            let flow_data = cache::FlowData::from_raw(raw_flow_value.0)?;
            flow = flow_data.value().clone();
            extras = flow_data.extras();

            Some(latest_version)
        } else {
            version
        }
    } else {
        version
    };
    if let Some(reason) = refused_relock(&job) {
        sqlx::query!(
            "UPDATE flow SET lock_error_logs = $1 WHERE path = $2 AND workspace_id = $3",
            &reason,
            &job_path,
            &job.workspace_id
        )
        .execute(db)
        .await?;
        return Err(Error::ExecutionErr(reason));
    }

    // Phase 1: short tx that clears stale rows + snapshots dep_map. Committed
    // before phase 2 so subprocesses don't hold row locks. Outer timeout fails
    // fast if the connection stalls, before the 60 s zombie-no-ping cascade.
    let mut dependency_map = match tokio::time::timeout(
        std::time::Duration::from_secs(15),
        async {
            let mut tx = db.begin().await?;

            let mut dependency_map = ScopedDependencyMap::fetch_maybe_rearranged(
                &job.workspace_id,
                &job_path,
                "flow",
                &parent_path,
                &mut *tx,
            )
            .await?;

            // Direct saves: dissolve now so a partial phase 2 doesn't leave
            // orphan dep_map rows. Relative-import jobs MUST defer to phase 3
            // because `try_skip_relock` reads `imported_lockfile_hash` during
            // phase 2.
            if !triggered_by_relative_import {
                dependency_map.dissolve_in_place(&mut tx).await?;
            }

            if !skip_flow_update {
                sqlx::query!(
                    "DELETE FROM workspace_runnable_dependencies WHERE flow_path = $1 AND workspace_id = $2",
                    job_path,
                    job.workspace_id
                )
                .execute(&mut *tx)
                .await?;
            }

            clear_static_asset_usage(&mut *tx, &job.workspace_id, &job_path, AssetUsageKind::Flow)
                .await?;

            tx.commit().await?;
            Ok::<_, Error>(dependency_map)
        },
    )
    .await
    {
        Ok(Ok(d)) => d,
        Ok(Err(e)) => return Err(e),
        Err(_) => {
            let msg = "flow-dependency phase 1 (cleanup tx) exceeded 15s — the DB \
                connection likely stalled. Re-saving the flow will retrigger the \
                dep job."
                .to_string();
            // Surface the error on the flow viewer's "Deployment failed"
            // banner; own timeout since the connection that just stalled is
            // probably the same one we'd reuse here.
            let _ = tokio::time::timeout(
                std::time::Duration::from_secs(5),
                sqlx::query!(
                    "UPDATE flow SET lock_error_logs = $1 WHERE path = $2 AND workspace_id = $3",
                    &msg,
                    &job_path,
                    &job.workspace_id,
                )
                .execute(db),
            )
            .await;
            return Err(Error::ExecutionErr(msg));
        }
    };

    // Phase 2: no tx. Per-module writes inside `lock_modules` are auto-commits.
    let modified_ids;
    let errors;
    (flow, modified_ids, errors) = lock_flow_value(
        flow,
        &job,
        mem_peak,
        canceled_by,
        job_dir,
        db,
        worker_name,
        worker_dir,
        &job_path,
        base_internal_url,
        token,
        &nodes_to_relock,
        occupancy_metrics,
        skip_flow_update,
        &raw_deps,
        &mut dependency_map,
        &raw_workspace_dependencies_o,
        triggered_by_relative_import,
        &temp_script_refs,
    )
    .await?;

    if !errors.is_empty() {
        let error_message = errors
            .iter()
            .map(|e| format!("{}: {}", e.id, e.error))
            .collect::<Vec<String>>()
            .join("\n");
        let logs2 = sqlx::query_scalar!(
            "SELECT logs FROM job_logs WHERE job_id = $1 AND workspace_id = $2",
            &job.id,
            &job.workspace_id
        )
        .fetch_optional(db)
        .await?
        .flatten()
        .unwrap_or_else(|| "no logs".to_string());

        sqlx::query!(
            "UPDATE flow SET lock_error_logs = $1 WHERE path = $2 AND workspace_id = $3",
            &format!("{logs2}\n{error_message}"),
            &job.runnable_path(),
            &job.workspace_id
        )
        .execute(db)
        .await?;

        return Err(Error::ExecutionErr(format!(
            "Error locking flow modules:\n{}\n\nlogs:\n{}",
            error_message,
            remove_ansi_codes(&logs2)
        )));
    } else {
        sqlx::query!(
            "UPDATE flow SET lock_error_logs = NULL WHERE path = $1 AND workspace_id = $2",
            &job.runnable_path(),
            &job.workspace_id
        )
        .execute(db)
        .await?;
    }

    let new_flow_value = Json(extras.reattach(&flow)?);

    // Re-check cancellation to ensure we don't accidentally override a flow.
    if sqlx::query_scalar!(
        "SELECT canceled_by IS NOT NULL AS \"canceled!\" FROM v2_job_queue WHERE id = $1",
        job.id
    )
    .fetch_optional(db)
    .await
    .map(|v| Some(true) == v)
    .unwrap_or_else(|err| {
        tracing::error!(%job.id, %err, "error checking cancellation for job {0}: {err}", job.id);
        false
    }) {
        // Skip phase 3. Phase 1's deletes are committed; flow is left with no
        // deps and the previous `flow.value`. Self-healing on next dep job.
        tally_unfinished_dependency_deploy(db, &job, deployment_tallied).await;
        return Ok(to_raw_value_owned(json!({
            "status": "Flow lock generation was canceled",
        })));
    }

    if !skip_flow_update {
        let version = version.ok_or_else(|| {
            Error::internal_err("Flow Dependency requires script hash (flow version)".to_owned())
        })?;

        // Phase 3: short tx for the final apply. Outer timeout matches phase 1.
        enum Phase3 {
            Skipped(Box<RawValue>),
            Done,
        }
        let phase3 = tokio::time::timeout(std::time::Duration::from_secs(30), async {
            let mut tx = db.begin().await?;

            // Counterpart to phase 1's conditional dissolve.
            if triggered_by_relative_import {
                dependency_map.dissolve_in_place(&mut tx).await?;
            }

            // Phase 1/2 are no longer serialised by row locks, so two
            // concurrent dep jobs for the same flow path can race. Skip the
            // write if a newer flow_version landed while we were in phase 2.
            let current_latest = sqlx::query_scalar!(
                "SELECT id FROM flow_version WHERE path = $1 AND workspace_id = $2 ORDER BY created_at DESC LIMIT 1",
                job_path,
                job.workspace_id
            )
            .fetch_optional(&mut *tx)
            .await?;

            if current_latest != Some(version) {
                tracing::info!(
                    "Flow version changed during dependency locking ({} -> {:?}), skipping update to avoid overwriting newer version",
                    version,
                    current_latest
                );
                tx.commit().await?;
                return Ok::<_, Error>(Phase3::Skipped(to_raw_value_owned(json!({
                    "status": "Skipped: newer flow version exists",
                    "modified_ids": modified_ids,
                }))));
            }

            sqlx::query!(
                "UPDATE flow SET value = $1 WHERE path = $2 AND workspace_id = $3",
                &new_flow_value as &Json<Box<RawValue>>,
                job_path,
                job.workspace_id
            )
            .execute(&mut *tx)
            .await?;
            sqlx::query!(
                "UPDATE flow_version SET value = $1 WHERE id = $2",
                &new_flow_value as &Json<Box<RawValue>>,
                version
            )
            .execute(&mut *tx)
            .await?;

            // Compute a lite version of the flow value (`RawScript` => `FlowScript`).
            let mut value_lite = flow.clone();

            tx = reduce_flow(
                tx,
                &mut value_lite.modules,
                &job_path,
                &job.workspace_id,
                flow.failure_module.as_ref(),
                flow.same_worker,
                flow.preserve_step_tags,
            )
            .await?;

            let value_lite_with_extras = Json(extras.reattach(&value_lite)?);
            sqlx::query!(
                "INSERT INTO flow_version_lite (id, value) VALUES ($1, $2)
                 ON CONFLICT (id) DO UPDATE SET value = EXCLUDED.value",
                version,
                &value_lite_with_extras as &Json<Box<RawValue>>,
            )
            .execute(&mut *tx)
            .await?;

            // NOTE: Temporary solution.
            // Ideally we do this for every job regardless whether it was triggered by relative import or by creation/update of the flow.
            if triggered_by_relative_import {
                // Making new version viewable as the current one.
                // This will also trigger `flow_versions_append_trigger` (check _flow_versions_update_notify.up.sql)
                // which will invalidate cache for the latest flow versions for all workers.
                // Only append if this version isn't already the last element in the array.
                // This prevents duplicates when update_flow already appended this version.
                sqlx::query!("UPDATE flow SET versions = array_append(versions, $1) WHERE path = $2 AND workspace_id = $3 AND (versions[array_upper(versions, 1)] IS DISTINCT FROM $1)",
                    version,
                    &job_path,
                    &job.workspace_id,
                ).execute(&mut *tx).await?;
                tracing::debug!("Marked flow version as latest");
                tracing::debug!("Flow version: {}", version);
            }

            tx.commit().await?;
            Ok::<_, Error>(Phase3::Done)
        })
        .await;

        let phase3 = match phase3 {
            Ok(Ok(p)) => p,
            Ok(Err(e)) => return Err(e),
            Err(_) => {
                let msg = "flow-dependency phase 3 (apply tx) exceeded 30s — the DB \
                    connection likely stalled. Re-saving the flow will retrigger \
                    the dep job."
                    .to_string();
                let _ = tokio::time::timeout(
                    std::time::Duration::from_secs(5),
                    sqlx::query!(
                        "UPDATE flow SET lock_error_logs = $1 WHERE path = $2 AND workspace_id = $3",
                        &msg,
                        &job_path,
                        &job.workspace_id,
                    )
                    .execute(db),
                )
                .await;
                return Err(Error::ExecutionErr(msg));
            }
        };

        if let Phase3::Skipped(rv) = phase3 {
            return Ok(rv);
        }

        if let Err(e) = handle_deployment_metadata(
            &job.permissioned_as_email,
            &job.created_by,
            &db,
            &job.workspace_id,
            DeployedObject::Flow { path: job_path, parent_path: parent_path.clone(), version },
            deployment_message,
            false,
            parent_path.as_deref(),
        )
        .await
        {
            tracing::error!(%e, "error handling deployment metadata");
        }
        *deployment_tallied = true;
    }

    Ok(to_raw_value_owned(json!({
        "status": "Successful lock file generation",
        "modified_ids": modified_ids,
        "updated_flow_value": new_flow_value,
    })))
}

/// Set by a deploy someone made of a perpetual script, and by nothing else: a relock this path
/// gets because an imported script changed leaves the runs of the version it replaces alone.
fn restart_perpetual_runs_from_args(args: Option<&Json<HashMap<String, Box<RawValue>>>>) -> bool {
    arg_is_true(args, "restart_perpetual_runs")
}

fn arg_is_true(args: Option<&Json<HashMap<String, Box<RawValue>>>>, name: &str) -> bool {
    args.and_then(|args| args.0.get(name))
        .and_then(|value| serde_json::from_str::<bool>(value.get()).ok())
        .unwrap_or(false)
}

fn get_deployment_msg_and_parent_path_from_args(
    args: Option<Json<HashMap<String, Box<RawValue>>>>,
) -> (Option<String>, Option<String>) {
    let args_map = args.map(|json_hashmap| json_hashmap.0);
    let deployment_message = args_map
        .clone()
        .map(|hashmap| {
            hashmap
                .get("deployment_message")
                .map(|map_value| serde_json::from_str::<String>(map_value.get()).ok())
                .flatten()
        })
        .flatten();
    let parent_path = args_map
        .clone()
        .map(|hashmap| {
            hashmap
                .get("parent_path")
                .map(|map_value| serde_json::from_str::<String>(map_value.get()).ok())
                .flatten()
        })
        .flatten();
    (deployment_message, parent_path)
}

/// Record the fork/parent change tally for a dependency job that did not reach its
/// success path.
///
/// The new script/flow/app version is committed before the dependency job is even
/// pushed, so a failed or cancelled lock generation still leaves a deployed item in
/// the workspace. The tally otherwise only runs from `handle_deployment_metadata` on
/// the success path, and nothing ever re-scans `workspace_diff` — so without this the
/// change stays invisible in the fork's "Compare & Deploy" list forever, with no way
/// to surface it short of redeploying the item.
///
/// Sets `tallied` so the caller does not tally the same deploy twice: the tally
/// increments `ahead`, and a dependency handler can fail *after* having reached
/// `handle_deployment_metadata`.
pub(crate) async fn tally_unfinished_dependency_deploy(
    db: &DB,
    job: &MiniPulledJob,
    tallied: &mut bool,
) {
    if *tallied {
        return;
    }
    *tallied = true;

    // `runnable_id` is what distinguishes a deploy from a one-off preview lock job,
    // which has nothing saved to tally.
    let (Some(path), Some(version)) = (job.runnable_path.clone(), job.runnable_id.map(|h| h.0))
    else {
        return;
    };
    let (_, parent_path) = get_deployment_msg_and_parent_path_from_args(job.args.clone());
    let renamed_from = parent_path.clone();

    let obj = match job.kind {
        JobKind::Dependencies => {
            DeployedObject::Script { hash: ScriptHash(version), path, parent_path }
        }
        JobKind::FlowDependencies => DeployedObject::Flow { path, parent_path, version },
        JobKind::AppDependencies => {
            // `raw_app` decides the diff kind ("app" vs "raw_app"), so it has to be
            // read back rather than guessed — a wrong kind writes a row nothing reads.
            let raw_app = match sqlx::query_scalar!(
                "SELECT raw_app FROM app_version WHERE id = $1",
                version
            )
            .fetch_optional(db)
            .await
            {
                Ok(v) => v.unwrap_or(false),
                Err(e) => {
                    tracing::error!(%e, "could not read app_version {version} to tally fork changes");
                    return;
                }
            };
            if raw_app {
                DeployedObject::RawApp { path, version, parent_path }
            } else {
                DeployedObject::App { path, version, parent_path }
            }
        }
        _ => return,
    };

    if let Err(e) =
        tally_deployed_object_changes(&job.workspace_id, &obj, db, renamed_from.as_deref(), None)
            .await
    {
        tracing::error!(%e, "error tallying fork changes for unfinished dependency job {}", job.id);
    }
}

struct LockModuleError {
    id: String,
    error: Error,
}

// No wrapping tx — `lock_modules` auto-commits per-module writes so subprocesses
// don't hold row locks. Atomicity isn't needed; dep jobs are idempotent on retry.
async fn lock_flow_value(
    mut flow: FlowValue,
    job: &MiniPulledJob,
    mem_peak: &mut i32,
    canceled_by: &mut Option<CanceledBy>,
    job_dir: &str,
    db: &sqlx::Pool<sqlx::Postgres>,
    worker_name: &str,
    worker_dir: &str,
    job_path: &str,
    base_internal_url: &str,
    token: &str,
    locks_to_reload: &Option<Vec<String>>,
    occupancy_metrics: &mut OccupancyMetrics,
    skip_flow_update: bool,
    raw_deps: &Option<HashMap<String, String>>,
    dependency_map: &mut ScopedDependencyMap,
    raw_workspace_dependencies_o: &Option<RawWorkspaceDependencies>,
    triggered_by_relative_import: bool,
    temp_script_refs: &Option<HashMap<String, String>>,
) -> Result<(FlowValue, Vec<String>, Vec<LockModuleError>)> {
    let mut all_modified_ids = Vec::new();
    let mut all_errors = Vec::new();

    // Process main modules
    let (updated_modules, modules_modified_ids, modules_errors) = lock_modules(
        flow.modules,
        job,
        mem_peak,
        canceled_by,
        job_dir,
        db,
        worker_name,
        worker_dir,
        job_path,
        base_internal_url,
        token,
        locks_to_reload,
        occupancy_metrics,
        skip_flow_update,
        &raw_deps,
        dependency_map,
        &raw_workspace_dependencies_o,
        triggered_by_relative_import,
        temp_script_refs,
    )
    .await?;

    flow.modules = updated_modules;
    all_modified_ids.extend(modules_modified_ids);
    all_errors.extend(modules_errors);

    // Process failure_module if it exists
    if let Some(failure_module) = flow.failure_module {
        let (updated_failure_modules, failure_modified_ids, failure_errors) = lock_modules(
            vec![*failure_module],
            job,
            mem_peak,
            canceled_by,
            job_dir,
            db,
            worker_name,
            worker_dir,
            job_path,
            base_internal_url,
            token,
            locks_to_reload,
            occupancy_metrics,
            skip_flow_update,
            &raw_deps,
            dependency_map,
            &raw_workspace_dependencies_o,
            triggered_by_relative_import,
            temp_script_refs,
        )
        .await?;

        all_modified_ids.extend(failure_modified_ids);
        all_errors.extend(failure_errors);

        flow.failure_module = updated_failure_modules.into_iter().next().map(Box::new);
    }

    // Process preprocessor_module if it exists
    if let Some(preprocessor_module) = flow.preprocessor_module {
        let (updated_preprocessor_modules, preprocessor_modified_ids, preprocessor_errors) =
            lock_modules(
                vec![*preprocessor_module],
                job,
                mem_peak,
                canceled_by,
                job_dir,
                db,
                worker_name,
                worker_dir,
                job_path,
                base_internal_url,
                token,
                locks_to_reload,
                occupancy_metrics,
                skip_flow_update,
                &raw_deps,
                dependency_map,
                raw_workspace_dependencies_o,
                triggered_by_relative_import,
                temp_script_refs,
            )
            .await?;

        all_modified_ids.extend(preprocessor_modified_ids);
        all_errors.extend(preprocessor_errors);

        flow.preprocessor_module = updated_preprocessor_modules
            .into_iter()
            .next()
            .map(Box::new);
    }

    Ok((flow, all_modified_ids, all_errors))
}

// TODO: Maybe use [FlowValue::traverse_leafs]
// IMPORTANT: If updating this function, make sure you also update [FlowValue::traverse_leafs]
//
// No tx: each per-module DB write auto-commits so `capture_dependency_job`
// runs without row locks held.
async fn lock_modules(
    modules: Vec<FlowModule>,
    job: &MiniPulledJob,
    mem_peak: &mut i32,
    canceled_by: &mut Option<CanceledBy>,
    job_dir: &str,
    db: &sqlx::Pool<sqlx::Postgres>,
    worker_name: &str,
    worker_dir: &str,
    job_path: &str,
    base_internal_url: &str,
    token: &str,
    locks_to_reload: &Option<Vec<String>>,
    occupancy_metrics: &mut OccupancyMetrics,
    skip_flow_update: bool,
    raw_deps: &Option<HashMap<String, String>>,
    dependency_map: &mut ScopedDependencyMap,
    raw_workspace_dependencies_o: &Option<RawWorkspaceDependencies>,
    triggered_by_relative_import: bool,
    temp_script_refs: &Option<HashMap<String, String>>,
) -> Result<(Vec<FlowModule>, Vec<String>, Vec<LockModuleError>)> {
    let mut new_flow_modules = Vec::new();
    let mut modified_ids = Vec::new();
    let mut errors = Vec::new();
    for mut e in modules.into_iter() {
        let FlowModuleValue::RawScript {
            lock,
            path,
            content,
            mut language,
            input_transforms,
            tag,
            is_trigger,
            assets,
            concurrency_settings,
        } = e.get_value()?
        else {
            let mut nmodified_ids = Vec::new();
            let mut nerrors = Vec::new();
            match e.get_value()? {
                FlowModuleValue::ForloopFlow {
                    iterator,
                    modules,
                    modules_node,
                    skip_failures,
                    parallel,
                    parallelism,
                    squash,
                    iteration_label,
                    failure_threshold,
                } => {
                    let nmodules;
                    (nmodules, nmodified_ids, nerrors) = Box::pin(lock_modules(
                        modules,
                        job,
                        mem_peak,
                        canceled_by,
                        job_dir,
                        db,
                        worker_name,
                        worker_dir,
                        job_path,
                        base_internal_url,
                        token,
                        locks_to_reload,
                        occupancy_metrics,
                        skip_flow_update,
                        &raw_deps,
                        dependency_map,
                        &raw_workspace_dependencies_o,
                        triggered_by_relative_import,
                        temp_script_refs,
                    ))
                    .await?;
                    e.value = FlowModuleValue::ForloopFlow {
                        iterator,
                        modules: nmodules,
                        modules_node,
                        skip_failures,
                        parallel,
                        parallelism,
                        squash,
                        iteration_label,
                        failure_threshold,
                    }
                    .into()
                }
                FlowModuleValue::BranchAll { branches, parallel, parallelism } => {
                    let mut nbranches = vec![];
                    for mut b in branches {
                        let nmodules;
                        let inner_modified_ids;
                        let inner_errors;
                        (nmodules, inner_modified_ids, inner_errors) = Box::pin(lock_modules(
                            b.modules,
                            job,
                            mem_peak,
                            canceled_by,
                            job_dir,
                            db,
                            worker_name,
                            worker_dir,
                            job_path,
                            base_internal_url,
                            token,
                            locks_to_reload,
                            occupancy_metrics,
                            skip_flow_update,
                            &raw_deps,
                            dependency_map,
                            raw_workspace_dependencies_o,
                            triggered_by_relative_import,
                            temp_script_refs,
                        ))
                        .await?;
                        nmodified_ids.extend(inner_modified_ids);
                        errors.extend(inner_errors);
                        b.modules = nmodules;
                        nbranches.push(b)
                    }
                    e.value =
                        FlowModuleValue::BranchAll { branches: nbranches, parallel, parallelism }
                            .into()
                }
                FlowModuleValue::WhileloopFlow {
                    modules,
                    modules_node,
                    skip_failures,
                    squash,
                    max_iterations,
                    max_duration_secs,
                    failure_threshold,
                } => {
                    let nmodules;
                    (nmodules, nmodified_ids, nerrors) = Box::pin(lock_modules(
                        modules,
                        job,
                        mem_peak,
                        canceled_by,
                        job_dir,
                        db,
                        worker_name,
                        worker_dir,
                        job_path,
                        base_internal_url,
                        token,
                        locks_to_reload,
                        occupancy_metrics,
                        skip_flow_update,
                        &raw_deps,
                        dependency_map,
                        raw_workspace_dependencies_o,
                        triggered_by_relative_import,
                        temp_script_refs,
                    ))
                    .await?;
                    e.value = FlowModuleValue::WhileloopFlow {
                        modules: nmodules,
                        modules_node,
                        skip_failures,
                        squash,
                        max_iterations,
                        max_duration_secs,
                        failure_threshold,
                    }
                    .into()
                }
                FlowModuleValue::TryCatch {
                    try_modules,
                    try_node,
                    catch,
                    catch_node,
                    catch_if,
                } => {
                    let mut locked = vec![];
                    for modules in [try_modules, catch] {
                        let (nmodules, inner_modified_ids, inner_errors) = Box::pin(lock_modules(
                            modules,
                            job,
                            mem_peak,
                            canceled_by,
                            job_dir,
                            db,
                            worker_name,
                            worker_dir,
                            job_path,
                            base_internal_url,
                            token,
                            locks_to_reload,
                            occupancy_metrics,
                            skip_flow_update,
                            &raw_deps,
                            dependency_map,
                            raw_workspace_dependencies_o,
                            triggered_by_relative_import,
                            temp_script_refs,
                        ))
                        .await?;
                        nmodified_ids.extend(inner_modified_ids);
                        errors.extend(inner_errors);
                        locked.push(nmodules);
                    }
                    let catch = locked.pop().unwrap_or_default();
                    let try_modules = locked.pop().unwrap_or_default();
                    e.value = FlowModuleValue::TryCatch {
                        try_modules,
                        try_node,
                        catch,
                        catch_node,
                        catch_if,
                    }
                    .into();
                }
                FlowModuleValue::BranchOne { branches, default, default_node } => {
                    let mut nbranches = vec![];
                    for mut b in branches {
                        let nmodules;
                        let inner_modified_ids;
                        let inner_errors;
                        (nmodules, inner_modified_ids, inner_errors) = Box::pin(lock_modules(
                            b.modules,
                            job,
                            mem_peak,
                            canceled_by,
                            job_dir,
                            db,
                            worker_name,
                            worker_dir,
                            job_path,
                            base_internal_url,
                            token,
                            locks_to_reload,
                            occupancy_metrics,
                            skip_flow_update,
                            &raw_deps,
                            dependency_map,
                            raw_workspace_dependencies_o,
                            triggered_by_relative_import,
                            temp_script_refs,
                        ))
                        .await?;
                        nmodified_ids.extend(inner_modified_ids);
                        errors.extend(inner_errors);
                        b.modules = nmodules;
                        nbranches.push(b)
                    }
                    let ndefault;
                    let ninner_errors;
                    let ninner_modified_ids;
                    (ndefault, ninner_modified_ids, ninner_errors) = Box::pin(lock_modules(
                        default,
                        job,
                        mem_peak,
                        canceled_by,
                        job_dir,
                        db,
                        worker_name,
                        worker_dir,
                        job_path,
                        base_internal_url,
                        token,
                        locks_to_reload,
                        occupancy_metrics,
                        skip_flow_update,
                        &raw_deps,
                        dependency_map,
                        raw_workspace_dependencies_o,
                        triggered_by_relative_import,
                        temp_script_refs,
                    ))
                    .await?;
                    errors.extend(ninner_errors);
                    nmodified_ids.extend(ninner_modified_ids);
                    e.value = FlowModuleValue::BranchOne {
                        branches: nbranches,
                        default: ndefault,
                        default_node,
                    }
                    .into();
                }
                FlowModuleValue::Script { path, hash, .. }
                    if !path.starts_with("hub/") && !skip_flow_update =>
                {
                    sqlx::query!(
                        "INSERT INTO workspace_runnable_dependencies (flow_path, runnable_path, script_hash, runnable_is_flow, workspace_id) VALUES ($1, $2, $3, FALSE, $4) ON CONFLICT DO NOTHING",
                        job_path,
                        path,
                        hash.map(|h| h.0),
                        job.workspace_id
                    )
                    .execute(db)
                    .await?;
                }
                FlowModuleValue::Flow { path, .. } if !skip_flow_update => {
                    sqlx::query!(
                        "INSERT INTO workspace_runnable_dependencies (flow_path, runnable_path, runnable_is_flow, workspace_id) VALUES ($1, $2, TRUE, $3) ON CONFLICT DO NOTHING",
                        job_path,
                        path,
                        job.workspace_id,
                    )
                    .execute(db)
                    .await?;
                }
                FlowModuleValue::AIAgent {
                    input_transforms,
                    mut tools,
                    tag,
                    omit_output_from_conversation,
                    agent,
                    tool_inputs,
                } => {
                    if let Some(agent_path) = agent.as_deref().filter(|_| !skip_flow_update) {
                        sqlx::query!(
                            "INSERT INTO workspace_runnable_dependencies (flow_path, runnable_path, runnable_is_flow, runnable_is_agent, workspace_id) VALUES ($1, $2, FALSE, TRUE, $3) ON CONFLICT DO NOTHING",
                            job_path,
                            agent_path,
                            job.workspace_id,
                        )
                        .execute(db)
                        .await?;
                    }

                    // Extract FlowModules from tools and track their original indices
                    // MCP tools don't need locking, so we filter them out
                    let mut flow_modules = Vec::new();
                    let mut flow_module_indices = Vec::new();

                    for (idx, tool) in tools.iter().enumerate() {
                        if let Some(flow_module) = Option::<FlowModule>::from(tool) {
                            // Convert AgentTool -> FlowModule for locking
                            flow_modules.push(flow_module);
                            flow_module_indices.push(idx);
                        }
                    }

                    // Lock only the FlowModule-type tools
                    let locked_flow_modules;
                    (locked_flow_modules, nmodified_ids, nerrors) = Box::pin(lock_modules(
                        flow_modules,
                        job,
                        mem_peak,
                        canceled_by,
                        job_dir,
                        db,
                        worker_name,
                        worker_dir,
                        job_path,
                        base_internal_url,
                        token,
                        locks_to_reload,
                        occupancy_metrics,
                        skip_flow_update,
                        &raw_deps,
                        dependency_map,
                        raw_workspace_dependencies_o,
                        triggered_by_relative_import,
                        temp_script_refs,
                    ))
                    .await?;

                    let mut locked_iter = locked_flow_modules.into_iter();
                    for idx in flow_module_indices {
                        let locked = locked_iter.next().ok_or_else(|| {
                            Error::internal_err("locked tool module should exist".to_string())
                        })?;
                        tools[idx].update_from_module(locked);
                    }

                    e.value = FlowModuleValue::AIAgent {
                        input_transforms,
                        tools,
                        tag,
                        omit_output_from_conversation,
                        agent,
                        tool_inputs,
                    }
                    .into();
                }
                _ => (),
            };
            modified_ids.extend(nmodified_ids);
            errors.extend(nerrors);
            new_flow_modules.push(e);
            continue;
        };

        for asset in assets.iter().flatten() {
            insert_static_asset_usage(db, &job.workspace_id, asset, job_path, AssetUsageKind::Flow)
                .await?;
        }

        let get_references = || {
            let dep_path = path.clone().unwrap_or_else(|| job_path.to_string());
            extract_referenced_paths(&content, &format!("{dep_path}/flow"), Some(language))
        };

        if let Some(locks_to_reload) = locks_to_reload {
            if !locks_to_reload.contains(&e.id) {
                dependency_map
                    .patch_via_pool(get_references(), &e.id, db)
                    .await?;
                new_flow_modules.push(e);
                continue;
            }
        } else {
            if lock.as_ref().is_some_and(|x| !x.trim().is_empty()) {
                if skip_creating_new_lock(&language, &content)
                    && (MIN_VERSION_SUPPORTS_DEBOUNCING_V2.met().await
                        || *WMDEBUG_FORCE_NO_LEGACY_DEBOUNCING_COMPAT)
                {
                    dependency_map
                        .patch_via_pool(get_references(), &e.id, db)
                        .await?;

                    new_flow_modules.push(e);
                    continue;
                }
            }
        }

        modified_ids.push(e.id.clone());

        remove_dir_all(job_dir).map_err(|e| {
            Error::ExecutionErr(format!("Error removing job dir for flow step lock: {e}"))
        })?;
        create_dir_all(job_dir).map_err(|e| {
            Error::ExecutionErr(format!("Error creating job dir for flow step lock: {e}"))
        })?;

        // If we have local lockfiles (and they are enabled) we will replace script content with lockfile and tell hander that it is raw_deps job
        let (content_for_capture, raw_deps) = raw_deps
            .as_ref()
            .and_then(|llfs| llfs.get(language.as_str()))
            .map(|lock| (lock.to_owned(), true))
            .unwrap_or((content.clone(), false));

        let new_lock = capture_dependency_job(
            &job.id,
            &language,
            &content_for_capture,
            mem_peak,
            canceled_by,
            job_dir,
            db,
            worker_name,
            &job.workspace_id,
            worker_dir,
            base_internal_url,
            token,
            &format!(
                "{}/flow",
                &path.clone().unwrap_or_else(|| job_path.to_string())
            ),
            // An inline flow step has no module bundle of its own.
            None,
            occupancy_metrics,
            raw_workspace_dependencies_o,
            lock.as_deref(),
            triggered_by_relative_import,
            job_path,
            Some(&e.id),
            "flow",
            &temp_script_refs,
        )
        .await;
        //
        let lock = match new_lock {
            Ok(new_lock) => {
                if !raw_deps && !skip_flow_update {
                    let relative_imports = get_references();
                    dependency_map
                        .patch_via_pool(relative_imports, &e.id, db)
                        .await?;
                }
                if language == ScriptLang::Bun || language == ScriptLang::Bunnative {
                    let anns = windmill_common::worker::TypeScriptAnnotations::parse(&content);
                    if anns.native && language == ScriptLang::Bun {
                        language = ScriptLang::Bunnative;
                    } else if !anns.native && language == ScriptLang::Bunnative {
                        language = ScriptLang::Bun;
                    };
                }

                Some(new_lock)
            }
            Err(error) => {
                // TODO: Record flow raw script error lock logs
                errors.push(LockModuleError { id: e.id.clone(), error });
                None
            }
        };

        e.value = windmill_common::worker::to_raw_value(&FlowModuleValue::RawScript {
            lock,
            path,
            input_transforms,
            content,
            language,
            tag,
            is_trigger,
            assets,
            concurrency_settings,
        });
        new_flow_modules.push(e);

        continue;
    }

    Ok((new_flow_modules, modified_ids, errors))
}

/// Parse relative imports in script and call db to get each scripts' hash.
async fn relative_imports_bytes<'a>(
    e: impl sqlx::Executor<'a, Database = sqlx::Postgres>,
    code: Option<&String>,
    path: &str,
    language: Option<ScriptLang>,
) -> Result<Vec<u8>> {
    Ok(
        if let Some(imports) = extract_relative_imports(
            code.map(|s| s.as_str()).unwrap_or_default(),
            path,
            &language,
        ) {
            sqlx::query_scalar::<_, i64>(
                "SELECT hash FROM script WHERE path = ANY($1) AND archived = false",
            )
            .bind(imports)
            .fetch_all(e)
            .await?
            .iter()
            .flat_map(|h| h.to_le_bytes())
            .collect_vec()
        } else {
            vec![]
        },
    )
}

async fn insert_flow_node<'c>(
    mut tx: sqlx::Transaction<'c, sqlx::Postgres>,
    path: &str,
    workspace_id: &str,
    code: Option<&String>,
    lock: Option<&String>,
    flow: Option<&Json<Box<RawValue>>>,
    language: Option<ScriptLang>,
) -> Result<(sqlx::Transaction<'c, sqlx::Postgres>, FlowNodeId)> {
    let hash = {
        let mut hasher = sha2::Sha256::new();
        hasher.update(code.unwrap_or(&Default::default()));
        hasher.update(lock.unwrap_or(&Default::default()));
        hasher.update(flow.unwrap_or(&Default::default()).get());
        if !*WMDEBUG_NO_NEW_FLOW_VERSION_ON_DJ {
            // We also want to take into account hashes of relative imports.
            hasher.update(
                relative_imports_bytes(&mut *tx, code, &format!("{path}/flow"), language).await?,
            );
        }
        format!("{:x}", hasher.finalize())
    };

    // Insert the flow node if it doesn't exist.
    let id = sqlx::query_scalar!(
        r#"
        INSERT INTO flow_node (path, workspace_id, hash_v2, lock, code, flow)
        VALUES ($1, $2, $3, $4, $5, $6)
        ON CONFLICT (path, workspace_id, hash_v2) DO UPDATE SET path = EXCLUDED.path -- trivial update to return the id
        RETURNING id
        "#,
        path,
        workspace_id,
        hash,
        lock,
        code,
        flow as Option<&Json<Box<RawValue>>>
    )
    .fetch_one(&mut *tx)
    .await?;
    Ok((tx, FlowNodeId(id)))
}

async fn insert_app_script(
    db: &sqlx::Pool<sqlx::Postgres>,
    path: &str,
    app: i64,
    code: String,
    lock: Option<String>,
    language: Option<ScriptLang>,
    modules: Option<BTreeMap<String, ScriptModule>>,
) -> Result<AppScriptId> {
    let code_sha256 = format!("{:x}", sha2::Sha256::digest(&code));
    let modules = modules.map(|m| serde_json::to_value(m)).transpose()?;
    let hash = {
        let mut hasher = sha2::Sha256::new();
        hasher.update(app.to_le_bytes());
        hasher.update(&code_sha256);
        hasher.update(lock.as_ref().unwrap_or(&Default::default()));
        // We also want to take into account hashes of relative imports.
        if !*WMDEBUG_NO_NEW_APP_VERSION_ON_DJ {
            hasher.update(
                relative_imports_bytes(db, Some(&code), &format!("{path}/app"), language).await?,
            );
        }
        // Only when present, so a runnable without modules keeps the id it already had.
        if let Some(modules) = modules.as_ref() {
            hasher.update(modules.to_string());
        }
        format!("{:x}", hasher.finalize())
    };

    // Insert the app script if it doesn't exist.
    sqlx::query_scalar!(
        r#"
        INSERT INTO app_script (app, hash, lock, code, code_sha256, modules)
        VALUES ($1, $2, $3, $4, $5, $6)
        ON CONFLICT (hash) DO UPDATE SET app = EXCLUDED.app -- trivial update to return the id
        RETURNING id
        "#,
        app,
        hash,
        lock,
        code,
        code_sha256,
        modules
    )
    .fetch_one(db)
    .await
    .map(AppScriptId)
    .map_err(Into::into)
}

async fn insert_flow_modules<'c>(
    mut tx: sqlx::Transaction<'c, sqlx::Postgres>,
    path: &str,
    workspace_id: &str,
    failure_module: Option<&Box<FlowModule>>,
    same_worker: bool,
    preserve_step_tags: bool,
    modules: &mut Vec<FlowModule>,
    modules_node: &mut Option<FlowNodeId>,
) -> Result<sqlx::Transaction<'c, sqlx::Postgres>> {
    tx = Box::pin(reduce_flow(
        tx,
        modules,
        path,
        workspace_id,
        failure_module,
        same_worker,
        preserve_step_tags,
    ))
    .await?;
    if modules.is_empty() || crate::worker_flow::is_simple_modules(modules, failure_module) {
        return Ok(tx);
    }
    let id;
    (tx, id) = insert_flow_node(
        tx,
        path,
        workspace_id,
        None,
        None,
        Some(&Json(to_raw_value(&FlowValue {
            modules: std::mem::take(modules),
            failure_module: failure_module.cloned(),
            same_worker,
            preserve_step_tags,
            ..Default::default()
        }))),
        None,
    )
    .await?;
    *modules_node = Some(id);
    Ok(tx)
}

async fn reduce_flow<'c>(
    mut tx: sqlx::Transaction<'c, sqlx::Postgres>,
    modules: &mut Vec<FlowModule>,
    path: &str,
    workspace_id: &str,
    failure_module: Option<&Box<FlowModule>>,
    same_worker: bool,
    preserve_step_tags: bool,
) -> Result<sqlx::Transaction<'c, sqlx::Postgres>> {
    use FlowModuleValue::*;
    for module in &mut *modules {
        let mut val =
            serde_json::from_str::<FlowModuleValue>(module.value.get()).map_err(|err| {
                Error::internal_err(format!(
                    "reduce_flow: Failed to parse flow module value: {}",
                    err
                ))
            })?;
        match &mut val {
            RawScript { .. } => {
                // In order to avoid an unnecessary `.clone()` of `val`, take ownership of it's content
                // using `std::mem::replace`.
                let RawScript {
                    lock,
                    content,
                    language,
                    input_transforms,
                    tag,
                    is_trigger,
                    assets,
                    concurrency_settings,
                    ..
                } = std::mem::replace(&mut val, Identity)
                else {
                    unreachable!()
                };
                let id;
                (tx, id) = insert_flow_node(
                    tx,
                    path,
                    workspace_id,
                    Some(&content),
                    lock.as_ref(),
                    None,
                    Some(language),
                )
                .await?;

                val = FlowScript {
                    input_transforms,
                    id,
                    tag,
                    language,
                    is_trigger,
                    assets,
                    concurrency_settings,
                };
            }
            ForloopFlow { modules, modules_node, .. }
            | WhileloopFlow { modules, modules_node, .. } => {
                tx = insert_flow_modules(
                    tx,
                    path,
                    workspace_id,
                    failure_module,
                    same_worker,
                    preserve_step_tags,
                    modules,
                    modules_node,
                )
                .await?;
            }
            TryCatch { try_modules, try_node, catch, catch_node, .. } => {
                for (modules, node) in [(try_modules, try_node), (catch, catch_node)] {
                    // Without the failure module, as the worker starts a preview's.
                    tx = insert_flow_modules(
                        tx,
                        path,
                        workspace_id,
                        None,
                        same_worker,
                        preserve_step_tags,
                        modules,
                        node,
                    )
                    .await?;
                }
            }
            BranchOne { branches, default, default_node, .. } => {
                for branch in branches.iter_mut() {
                    tx = insert_flow_modules(
                        tx,
                        path,
                        workspace_id,
                        failure_module,
                        same_worker,
                        preserve_step_tags,
                        &mut branch.modules,
                        &mut branch.modules_node,
                    )
                    .await?;
                }
                tx = insert_flow_modules(
                    tx,
                    path,
                    workspace_id,
                    failure_module,
                    same_worker,
                    preserve_step_tags,
                    default,
                    default_node,
                )
                .await?;
            }
            BranchAll { branches, .. } => {
                for branch in branches.iter_mut() {
                    tx = insert_flow_modules(
                        tx,
                        path,
                        workspace_id,
                        failure_module,
                        same_worker,
                        preserve_step_tags,
                        &mut branch.modules,
                        &mut branch.modules_node,
                    )
                    .await?;
                }
            }
            _ => {}
        }
        module.value = to_raw_value(&val);
    }
    add_virtual_items_if_necessary(&mut *modules);
    Ok(tx)
}

async fn reduce_app(
    db: &sqlx::Pool<sqlx::Postgres>,
    path: &str,
    value: &mut Value,
    app: i64,
    raw_app_runnables: &RawAppRunnables,
) -> Result<()> {
    match value {
        Value::Object(object) => {
            if let Some(Value::Object(script)) = object.get_mut("inlineScript") {
                let language = script.get("language").cloned();
                if language == Some(Value::String("frontend".to_owned())) {
                    return Ok(());
                }
                // replace `content` with an empty string:
                let Some(Value::String(code)) = script.get_mut("content").map(std::mem::take)
                else {
                    return Err(error::Error::internal_err(
                        "Missing `content` in inlineScript".to_string(),
                    ));
                };
                // remove `lock`:
                let lock = script.remove("lock").and_then(|x| match x {
                    Value::String(s) => Some(s),
                    _ => None,
                });
                let language: Option<ScriptLang> = language.and_then(|v| from_value(v).ok());
                let modules = language.and_then(|l| raw_app_runnables.modules_of(path, &code, l));
                let id = insert_app_script(db, path, app, code, lock, language, modules).await?;
                // insert the `id` into the `script` object:
                script.insert("id".to_string(), json!(id.0));
            } else {
                for (_, value) in object {
                    Box::pin(reduce_app(db, path, value, app, raw_app_runnables)).await?;
                }
            }
        }
        Value::Array(array) => {
            for value in array {
                Box::pin(reduce_app(db, path, value, app, raw_app_runnables)).await?;
            }
        }
        _ => {}
    }
    Ok(())
}

fn skip_creating_new_lock(language: &ScriptLang, content: &str) -> bool {
    if language == &ScriptLang::Bun || language == &ScriptLang::Bunnative {
        let anns = windmill_common::worker::TypeScriptAnnotations::parse(&content);
        if anns.native && language == &ScriptLang::Bun {
            return false;
        } else if !anns.native && language == &ScriptLang::Bunnative {
            return false;
        };
    }
    true
}

// TODO: Use transaction?
// TODO: Use abstracted traverse function.
//
// IMPORTANT: If updating this function, make sure you also update [traverse_app_inline_scripts]
#[async_recursion]
async fn lock_modules_app(
    value: Value,
    job: &MiniPulledJob,
    mem_peak: &mut i32,
    canceled_by: &mut Option<CanceledBy>,
    job_dir: &str,
    db: &sqlx::Pool<sqlx::Postgres>,
    worker_name: &str,
    worker_dir: &str,
    job_path: &str,
    base_internal_url: &str,
    token: &str,
    occupancy_metrics: &mut OccupancyMetrics,
    locks_to_reload: &Option<Vec<String>>,
    // Represents the closest container id
    container_id: Option<String>,
    dependency_map: &mut ScopedDependencyMap,
    raw_workspace_dependencies_o: &Option<RawWorkspaceDependencies>,
    triggered_by_relative_import: bool,
    temp_script_refs: &Option<HashMap<String, String>>,
    raw_app_runnables: &RawAppRunnables,
) -> Result<Value> {
    match value {
        Value::Object(mut m) => {
            if let (Some(Value::String(ref run_type)), Some(path), Some("runnableByPath")) = (
                m.get("runType"),
                m.get("path").and_then(|s| s.as_str()),
                m.get("type").and_then(|s| s.as_str()),
            ) {
                // No script_hash because apps don't supports script version locks yet
                sqlx::query!(
                    "INSERT INTO workspace_runnable_dependencies (app_path, runnable_path, runnable_is_flow, workspace_id) VALUES ($1, $2, $3, $4) ON CONFLICT DO NOTHING",
                    job_path,
                    path,
                    run_type == "flow",
                    job.workspace_id
                )
                .execute(db)
                .await?;
            }
            if m.contains_key("inlineScript") {
                let v = m.get_mut("inlineScript").unwrap();
                if let Some(v) = v.as_object_mut() {
                    if v.contains_key("content") && v.contains_key("language") {
                        if let Ok(language) =
                            serde_json::from_value::<ScriptLang>(v.get("language").unwrap().clone())
                        {
                            let content = v
                                .get("content")
                                .unwrap()
                                .as_str()
                                .unwrap_or_default()
                                .to_string();
                            let mut logs = "".to_string();

                            let referenced_paths =
                                raw_app_runnables.referenced_paths(job_path, &content, language);
                            // The lock covers what the imported runnables import, and nothing
                            // records whether one of them changed, so it is never reused.
                            let modules =
                                raw_app_runnables.modules_of(job_path, &content, language);
                            let modules = modules.map(|m| m.into_iter().collect::<HashMap<_, _>>());

                            if let Some((l, id)) = locks_to_reload
                                .as_ref()
                                .zip(container_id.as_ref())
                                .filter(|_| modules.is_none())
                                // TODO: Remove fallback
                                .and_then(|e| {
                                    if *WMDEBUG_NO_COMPONENTS_TO_RELOCK {
                                        None
                                    } else {
                                        Some(e)
                                    }
                                })
                            {
                                if !l.contains(id) {
                                    dependency_map
                                        .patch(
                                            referenced_paths.clone(),
                                            container_id.unwrap_or_default(),
                                            db.begin().await?,
                                        )
                                        .await?
                                        .commit()
                                        .await?;
                                    return Ok(Value::Object(m.clone()));
                                }
                            } else if modules.is_none()
                                && v.get("lock")
                                    .and_then(|x| x.as_str())
                                    .is_some_and(|s| !s.trim().is_empty())
                            {
                                if skip_creating_new_lock(&language, &content)
                                    && (MIN_VERSION_SUPPORTS_DEBOUNCING_V2.met().await
                                        || *WMDEBUG_FORCE_NO_LEGACY_DEBOUNCING_COMPAT)
                                {
                                    dependency_map
                                        .patch(
                                            referenced_paths.clone(),
                                            container_id.unwrap_or_default(),
                                            db.begin().await?,
                                        )
                                        .await?
                                        .commit()
                                        .await?;

                                    logs.push_str(
                                        "Found already locked inline script. Skipping lock...\n",
                                    );
                                    return Ok(Value::Object(m.clone()));
                                }
                            }
                            let existing_lock = v.get("lock").and_then(|x| x.as_str());
                            let new_lock = capture_dependency_job(
                                &job.id,
                                &language,
                                &content,
                                mem_peak,
                                canceled_by,
                                job_dir,
                                db,
                                worker_name,
                                &job.workspace_id,
                                worker_dir,
                                base_internal_url,
                                token,
                                &format!("{}/app", job.runnable_path()),
                                modules.as_ref(),
                                occupancy_metrics,
                                &None,
                                existing_lock,
                                triggered_by_relative_import,
                                &job.runnable_path(),
                                container_id.as_deref(),
                                "app",
                                temp_script_refs,
                            )
                            .await;
                            match new_lock {
                                Ok(new_lock) => {
                                    append_logs(&job.id, &job.workspace_id, logs, &db.into()).await;

                                    dependency_map
                                        .patch(
                                            referenced_paths.clone(),
                                            container_id.unwrap_or_default(),
                                            db.begin().await?,
                                        )
                                        .await?
                                        .commit()
                                        .await?;

                                    let anns =
                                        windmill_common::worker::TypeScriptAnnotations::parse(
                                            &content,
                                        );
                                    let nlang = if anns.native && language == ScriptLang::Bun {
                                        Some(ScriptLang::Bunnative)
                                    } else if !anns.native && language == ScriptLang::Bunnative {
                                        Some(ScriptLang::Bun)
                                    } else {
                                        None
                                    };
                                    if let Some(nlang) = nlang {
                                        v.insert(
                                            "language".to_string(),
                                            serde_json::Value::String(nlang.as_str().to_string()),
                                        );
                                    }
                                    v.insert(
                                        "lock".to_string(),
                                        serde_json::Value::String(new_lock),
                                    );
                                    return Ok(Value::Object(m.clone()));
                                }
                                Err(e) => {
                                    tracing::warn!(
                                        language = ?language,
                                        error = ?e,
                                        logs = ?logs,
                                        "Failed to generate flow lock for inline script"
                                    );
                                    ()
                                }
                            }
                        }
                    }
                }
            }
            for (a, b) in m.clone().into_iter() {
                if let Some(runnables) = raw_app_runnables_map(&a, &b, container_id.as_ref()) {
                    let mut locked = serde_json::Map::new();
                    for (id, runnable) in runnables {
                        let runnable = lock_modules_app(
                            runnable.clone(),
                            job,
                            mem_peak,
                            canceled_by,
                            job_dir,
                            db,
                            worker_name,
                            worker_dir,
                            job_path,
                            base_internal_url,
                            token,
                            occupancy_metrics,
                            locks_to_reload,
                            Some(id.clone()),
                            dependency_map,
                            raw_workspace_dependencies_o,
                            triggered_by_relative_import,
                            temp_script_refs,
                            raw_app_runnables,
                        )
                        .await?;
                        locked.insert(id.clone(), runnable);
                    }
                    m.insert(a, Value::Object(locked));
                    continue;
                }
                m.insert(
                    a.clone(),
                    lock_modules_app(
                        b,
                        job,
                        mem_peak,
                        canceled_by,
                        job_dir,
                        db,
                        worker_name,
                        worker_dir,
                        job_path,
                        base_internal_url,
                        token,
                        occupancy_metrics,
                        locks_to_reload,
                        m.get("id")
                            .and_then(Value::as_str)
                            .map(str::to_owned)
                            .or(container_id.clone()),
                        dependency_map,
                        raw_workspace_dependencies_o,
                        triggered_by_relative_import,
                        temp_script_refs,
                        raw_app_runnables,
                    )
                    .await?,
                );
            }
            Ok(Value::Object(m))
        }
        Value::Array(a) => {
            let mut nv = vec![];
            for b in a.clone().into_iter() {
                nv.push(
                    lock_modules_app(
                        b,
                        job,
                        mem_peak,
                        canceled_by,
                        job_dir,
                        db,
                        worker_name,
                        worker_dir,
                        job_path,
                        base_internal_url,
                        token,
                        occupancy_metrics,
                        locks_to_reload,
                        container_id.clone(),
                        dependency_map,
                        raw_workspace_dependencies_o,
                        triggered_by_relative_import,
                        temp_script_refs,
                        raw_app_runnables,
                    )
                    .await?,
                );
            }
            Ok(Value::Array(nv))
        }
        a @ _ => Ok(a),
    }
}

pub async fn handle_app_dependency_job(
    job: MiniPulledJob,
    mem_peak: &mut i32,
    canceled_by: &mut Option<CanceledBy>,
    job_dir: &str,
    db: &sqlx::Pool<sqlx::Postgres>,
    worker_name: &str,
    worker_dir: &str,
    base_internal_url: &str,
    token: &str,
    occupancy_metrics: &mut OccupancyMetrics,
    raw_workspace_dependencies_o: Option<RawWorkspaceDependencies>,
    deployment_tallied: &mut bool,
) -> error::Result<()> {
    let job_path = job.runnable_path.clone().ok_or_else(|| {
        error::Error::internal_err(
            "Cannot resolve app dependencies for app without path".to_string(),
        )
    })?;

    let id = job
        .runnable_id
        .clone()
        .ok_or_else(|| Error::internal_err("App Dependency requires script hash".to_owned()))?
        .0;

    let components_to_relock = job
        .args
        .as_ref()
        .map(|x| {
            x.get("components_to_relock")
                .map(|v| serde_json::from_str::<Vec<String>>(v.get()).ok())
                .flatten()
        })
        .flatten();

    let triggered_by_relative_import = job
        .args
        .as_ref()
        .map(|x| x.get("triggered_by_relative_import").is_some())
        .unwrap_or_default();

    // Extract temp_script_refs from job args (path -> hash mapping for temp storage)
    let temp_script_refs: Option<HashMap<String, String>> = job
        .args
        .as_ref()
        .and_then(|x| x.get("temp_script_refs"))
        .and_then(|v| serde_json::from_str(v.get()).ok());

    // A relative-import relock rewrites the published version in place and deploys no new one,
    // and that version was tallied by the deploy that published it.
    if triggered_by_relative_import {
        *deployment_tallied = true;
    }

    if triggered_by_relative_import {
        match published_app_version(db, &job.workspace_id, &job_path).await? {
            Some(published) if published != id => {
                // The components were picked in the queued version; the published one may name
                // them differently.
                let dependent = DependencyDependent {
                    importer_path: job_path.clone(),
                    importer_kind: "app".to_string(),
                    importer_node_ids: Some(vec![RELOCK_ALL_APP_COMPONENTS.to_string()]),
                };
                requeue_for_newer_version(db, &job, dependent).await?;
                return Ok(());
            }
            _ => {}
        }
    }
    if let Some(reason) = refused_relock(&job) {
        return Err(Error::ExecutionErr(reason));
    }

    sqlx::query!(
        "DELETE FROM workspace_runnable_dependencies WHERE app_path = $1 AND workspace_id = $2",
        job_path,
        job.workspace_id
    )
    .execute(db)
    .await?;

    // `app_version.id` is one instance-wide sequence and an imported job row carries whatever
    // `runnable_id` it was given: only a version of an app of the job's workspace is relocked.
    // Every write below goes through the `id` and `app_id` of this row.
    let record = sqlx::query!(
        "SELECT av.app_id, av.value, av.raw_app FROM app_version av JOIN app a ON a.id = av.app_id
         WHERE av.id = $1 AND a.workspace_id = $2",
        id,
        &job.workspace_id
    )
    .fetch_optional(db)
    .await?
    .map(|record| (record.app_id, record.value, record.raw_app));

    let (_, parent_path) = get_deployment_msg_and_parent_path_from_args(job.args.clone());

    let mut dependency_map = ScopedDependencyMap::fetch_maybe_rearranged(
        &job.workspace_id,
        &job_path,
        "app",
        &parent_path,
        db,
    )
    .await?;

    // TODO: Use transaction for entire segment?
    if let Some((app_id, value, is_raw_app)) = record {
        // Every selection that can outlive its version is resolved here, against the value
        // this job writes.
        let relock_all = components_to_relock
            .as_ref()
            .is_some_and(|c| c.iter().any(|c| c == RELOCK_ALL_APP_COMPONENTS));
        let components_to_relock = if relock_all {
            Some(app_component_ids(&value)?)
        } else if is_raw_app {
            expand_legacy_raw_app_components(components_to_relock, &value)
        } else {
            components_to_relock
        };
        let read_value = value.clone();
        let raw_app_runnables = if is_raw_app {
            RawAppRunnables::from_value(&job_path, &value)
        } else {
            RawAppRunnables::default()
        };
        let value = lock_modules_app(
            value,
            &job,
            mem_peak,
            canceled_by,
            job_dir,
            db,
            worker_name,
            worker_dir,
            &job_path,
            base_internal_url,
            token,
            occupancy_metrics,
            &components_to_relock,
            None,
            &mut dependency_map,
            &raw_workspace_dependencies_o,
            // A relock of every component regenerates every lock: the imported lock hashes a
            // skip compares are stamped even by a deploy that kept its editor's stale lock.
            triggered_by_relative_import && !relock_all,
            &temp_script_refs,
            &raw_app_runnables,
        )
        .await?;

        // TODO: Dissolve in the end?
        dependency_map
            .dissolve(db.begin().await?)
            .await
            .commit()
            .await?;

        // Compute a lite version of the app value (w/ `inlineScript.{lock,code}`).
        let mut value_lite = value.clone();
        reduce_app(db, &job_path, &mut value_lite, app_id, &raw_app_runnables).await?;
        if let Value::Object(object) = &mut value_lite {
            object.insert("version".to_string(), json!(id));
            object.remove("files");
        }
        // Re-check cancelation to ensure we don't accidentially override an app.
        if sqlx::query_scalar!(
            "SELECT canceled_by IS NOT NULL AS \"canceled!\" FROM v2_job_queue WHERE id = $1",
            job.id
        )
        .fetch_optional(db)
        .await
        .map(|v| Some(true) == v)
        .unwrap_or_else(|err| {
            tracing::error!(%job.id, %err, "error checking cancelation for job {0}: {err}", job.id);
            false
        }) {
            tally_unfinished_dependency_deploy(db, &job, deployment_tallied).await;
            return Ok(());
        }

        let (deployment_message, parent_path) =
            get_deployment_msg_and_parent_path_from_args(job.args.clone());

        let mut tx = db.begin().await?;
        // Only the published version is relocked: a raw app's bundle is stored under the
        // version id it was deployed with, so serving any other version 404s its bundle.
        // The row lock orders this against a deploy appending a newer version.
        let superseded = triggered_by_relative_import
            && sqlx::query_scalar!(
                "SELECT versions[array_upper(versions, 1)] FROM app WHERE path = $1 AND workspace_id = $2 FOR NO KEY UPDATE",
                &job_path,
                &job.workspace_id
            )
            .fetch_optional(&mut *tx)
            .await?
            .flatten()
                != Some(id);
        // Every relock of the app, and the dependency job of the deploy that published it,
        // write this one row: overwriting a write made since it was read would drop its locks.
        let current = sqlx::query_scalar!(
            "SELECT value FROM app_version WHERE id = $1 FOR NO KEY UPDATE",
            id
        )
        .fetch_optional(&mut *tx)
        .await?;
        if superseded || current.as_ref() != Some(&read_value) {
            drop(tx);
            let log_msg = format!(
                "\nApp version {id} was rewritten or superseded while its locks were generated; discarding them and queueing a relock of the published version"
            );
            tracing::info!(workspace_id = %job.workspace_id, job_id = %job.id, "{log_msg}");
            append_logs(&job.id, &job.workspace_id, log_msg, &db.into()).await;
            tally_unfinished_dependency_deploy(db, &job, deployment_tallied).await;
            if current.is_some() {
                // The version published when the queued relock runs may name its components
                // differently than this one, and carry its editor's stale locks.
                let dependent = DependencyDependent {
                    importer_path: job_path,
                    importer_kind: "app".to_string(),
                    importer_node_ids: Some(vec![RELOCK_ALL_APP_COMPONENTS.to_string()]),
                };
                requeue_relock(db, &job, dependent, deployment_message, parent_path).await?;
            }
            return Ok(());
        }
        sqlx::query!("UPDATE app_version SET value = $1 WHERE id = $2", value, id,)
            .execute(&mut *tx)
            .await?;
        sqlx::query!(
            "INSERT INTO app_version_lite (id, value) VALUES ($1, $2)
             ON CONFLICT (id) DO UPDATE SET value = EXCLUDED.value",
            id,
            sqlx::types::Json(to_raw_value(&value_lite)) as sqlx::types::Json<Box<RawValue>>,
        )
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;

        let deployed_object = if is_raw_app {
            DeployedObject::RawApp { path: job_path, version: id, parent_path: parent_path.clone() }
        } else {
            DeployedObject::App { path: job_path, version: id, parent_path: parent_path.clone() }
        };

        if let Err(e) = handle_deployment_metadata(
            &job.permissioned_as_email,
            &job.created_by,
            &db,
            &job.workspace_id,
            deployed_object,
            deployment_message,
            false,
            parent_path.as_deref(),
        )
        .await
        {
            tracing::error!(%e, "error handling deployment metadata");
        }
        *deployment_tallied = true;

        // tx = PushIsolationLevel::Transaction(new_tx);
        // tx = handle_deployment_metadata(
        //     tx,
        //     &authed,
        //     &db,
        //     &w_id,
        //     DeployedObject::App { path: app.path.clone(), version: v_id },
        //     app.deployment_message,
        // )
        // .await?;

        // match tx {
        //     PushIsolationLevel::Transaction(tx) => tx.commit().await?,
        //     _ => {
        //         return Err(Error::internal_err(
        //             "Expected a transaction here".to_string(),
        //         ));
        //     }
        // }

        Ok(())
    } else {
        Ok(())
    }
}

// async fn upload_raw_app(
//     app_value: &RawAppValue,
//     job: &QueuedJob,
//     mem_peak: &mut i32,
//     canceled_by: &mut Option<CanceledBy>,
//     job_dir: &str,
//     db: &sqlx::Pool<sqlx::Postgres>,
//     worker_name: &str,
//     occupancy_metrics: &mut Option<&mut OccupancyMetrics>,
//     version: i64,
// ) -> Result<()> {
//     let mut entrypoint = "index.ts";
//     for file in app_value.files.iter() {
//         if file.0 == "/index.tsx" {
//             entrypoint = "index.tsx";
//         } else if file.0 == "/index.js" {
//             entrypoint = "index.js";
//         }
//         write_file(&job_dir, file.0, &file.1)?;
//     }
//     let common_bun_proc_envs: HashMap<String, String> = get_common_bun_proc_envs(None).await;

//     install_bun_lockfile(
//         mem_peak,
//         canceled_by,
//         &job.id,
//         &job.workspace_id,
//         Some(db),
//         job_dir,
//         worker_name,
//         common_bun_proc_envs,
//         false,
//         occupancy_metrics,
//     )
//     .await?;
//     let mut cmd = tokio::process::Command::new("esbuild");
//     let mut args = "--bundle --minify --outdir=dist/"
//         .split(' ')
//         .collect::<Vec<_>>();
//     args.push(entrypoint);
//     cmd.current_dir(job_dir)
//         .env_clear()
//         .args(args)
//         .stdout(Stdio::piped())
//         .stderr(Stdio::piped());
//     let child = start_child_process(cmd, "esbuild", false).await?;

//     crate::handle_child::handle_child(
//         &job.id,
//         db,
//         mem_peak,
//         canceled_by,
//         child,
//         false,
//         worker_name,
//         &job.workspace_id,
//         "esbuild",
//         Some(30),
//         false,
//         occupancy_metrics,
//     )
//     .await?;
//     let output_dir = format!("{}/dist", job_dir);
//     let target_dir = format!("/home/rfiszel/wmill/{}/{}", job.workspace_id, version);

//     tokio::fs::create_dir_all(&target_dir).await?;

//     tracing::info!("Copying files from {} to {}", output_dir, target_dir);

//     let index_ts = format!("{}/index.js", output_dir);
//     let index_css = format!("{}/index.css", output_dir);

//     if tokio::fs::metadata(&index_ts).await.is_ok() {
//         tokio::fs::copy(&index_ts, format!("{}/index.js", target_dir)).await?;
//     }

//     if tokio::fs::metadata(&index_css).await.is_ok() {
//         tokio::fs::copy(&index_css, format!("{}/index.css", target_dir)).await?;
//     }
//     // let file_path = format!("/home/rfiszel/wmill/{}/{}", job.workspace_id, version);

//     Ok(())
// }

#[cfg(feature = "python")]
async fn python_dep(
    reqs: String,
    job_id: &Uuid,
    mem_peak: &mut i32,
    canceled_by: &mut Option<CanceledBy>,
    job_dir: &str,
    db: &sqlx::Pool<sqlx::Postgres>,
    worker_name: &str,
    w_id: &str,
    worker_dir: &str,
    occupancy_metrics: &mut Option<&mut OccupancyMetrics>,
    py_version: crate::PyV,
    annotations: PythonAnnotations,
) -> std::result::Result<String, Error> {
    use windmill_common::worker::split_python_requirements;

    create_dependencies_dir(job_dir).await;

    let req: std::result::Result<String, Error> = uv_pip_compile(
        job_id,
        &reqs,
        mem_peak,
        canceled_by,
        job_dir,
        &db.into(),
        worker_name,
        w_id,
        occupancy_metrics,
        py_version.clone(),
        annotations.no_cache,
    )
    .await;
    // install the dependencies to pre-fill the cache
    if let Ok(req) = req.as_ref() {
        let r = handle_python_reqs(
            split_python_requirements(req),
            job_id,
            w_id,
            mem_peak,
            canceled_by,
            &Connection::Sql(db.clone()),
            worker_name,
            job_dir,
            worker_dir,
            occupancy_metrics,
            py_version,
            None,
        )
        .await;

        if let Err(e) = r {
            tracing::error!(
                "Failed to install python dependencies to prefill the cache: {:?} \n",
                e
            );
        }
    }
    req
}

#[cfg(feature = "python")]
async fn ansible_dep(
    reqs: AnsibleRequirements,
    job_id: &Uuid,
    mem_peak: &mut i32,
    canceled_by: &mut Option<CanceledBy>,
    job_dir: &str,
    db: &sqlx::Pool<sqlx::Postgres>,
    worker_name: &str,
    w_id: &str,
    worker_dir: &str,
    occupancy_metrics: &mut OccupancyMetrics,
    token: &str,
    base_internal_url: &str,
) -> std::result::Result<String, Error> {
    use crate::ansible_executor::{
        create_ansible_cfg, get_collection_locks, get_git_ssh_cmd, get_role_locks,
        install_galaxy_collections,
    };
    use windmill_common::client::AuthedClient;

    let py_version = match crate::ansible_executor::ansible_python_version().await {
        Some(v) => v,
        None => {
            let v = crate::PyV::gravitational_version(job_id, w_id, Some(db.clone().into())).await;
            if !reqs.python_reqs.is_empty() {
                append_logs(
                    job_id,
                    w_id,
                    format!(
                        "WARN: could not read the python version of ansible-playbook here, \
                         the python dependencies are locked for python {}. If ansible runs on \
                         another version, run dependency jobs on a worker with ansible.\n",
                        *v
                    ),
                    &Connection::Sql(db.clone()),
                )
                .await;
            }
            v
        }
    };

    let python_lockfile = python_dep(
        reqs.python_reqs.join("\n").to_string(),
        job_id,
        mem_peak,
        canceled_by,
        job_dir,
        db,
        worker_name,
        w_id,
        worker_dir,
        &mut Some(occupancy_metrics),
        py_version,
        PythonAnnotations::default(),
    )
    .await?;

    let conn = &Connection::Sql(db.clone());

    let authed_client = AuthedClient::new(
        base_internal_url.to_string(),
        w_id.to_string(),
        token.to_string(),
        None,
    );

    let git_ssh_cmd = get_git_ssh_cmd(&reqs, job_dir, &authed_client).await?;

    let git_repos = get_git_repos_lock(
        &reqs.git_repos,
        job_dir,
        job_id,
        worker_name,
        conn,
        mem_peak,
        canceled_by,
        w_id,
        occupancy_metrics,
        &git_ssh_cmd,
    )
    .await?;

    let ansible_lockfile;

    create_ansible_cfg(Some(&reqs), job_dir, false, job_id)?;

    if let Some(collections) = reqs.roles_and_collections.as_ref() {
        install_galaxy_collections(
            collections,
            job_dir,
            job_id,
            worker_name,
            w_id,
            mem_peak,
            canceled_by,
            conn,
            occupancy_metrics,
            &git_ssh_cmd,
        )
        .await?;

        let (collection_versions, logs1) = get_collection_locks(job_dir).await?;

        let (role_versions, logs2) = if collections.contains("roles:") {
            get_role_locks(job_dir).await?
        } else {
            (HashMap::new(), String::new())
        };

        let (reqs_yaml, logs3) = windmill_parse_helper::add_versions_to_requirements_yaml_blocking(
            &windmill_parse_helper::ParseCtx::NONE,
            &collections,
            &role_versions,
            &collection_versions,
        )?;

        let logs = format!("\n{logs1}\n{logs2}\n{logs3}\n");

        append_logs(job_id, w_id, &logs, conn).await;

        ansible_lockfile = AnsibleDependencyLocks {
            python_lockfile,
            git_repos,
            collections_and_roles: reqs_yaml,
            collections_and_roles_logs: logs,
        };
    } else {
        ansible_lockfile = AnsibleDependencyLocks {
            python_lockfile,
            git_repos,
            collections_and_roles: String::new(),
            collections_and_roles_logs: String::new(),
        };
    }

    serde_json::to_string(&ansible_lockfile).map_err(|e| e.into())
}

/// Checks if we can skip relocking because imported lockfiles haven't changed.
/// Returns Ok(Some(lock)) if we can skip, Ok(None) if we should relock.
async fn try_skip_relock(
    db: &sqlx::Pool<sqlx::Postgres>,
    w_id: &str,
    base_path: &str,
    step_id: Option<&str>,
    runnable_type: &str,
    existing_lock: Option<&str>,
) -> error::Result<Option<String>> {
    tracing::debug!(
        workspace_id = %w_id,
        base_path = %base_path,
        step_id = ?step_id,
        runnable_type = %runnable_type,
        has_existing_lock = existing_lock.is_some(),
        "try_skip_relock: checking if we can skip"
    );

    // Check that ALL imports have matching hashes and at least one import exists
    // Returns true only if: count > 0 AND all hashes match
    // Returns false if: no imports OR any hash mismatch
    let all_imports_unchanged = sqlx::query_scalar!(
        "SELECT
            COUNT(*) > 0
            AND BOOL_AND(
                CASE
                    -- For dependencies/: use IS NOT DISTINCT FROM (NULL = NULL is true for legacy)
                    -- And the reason for this, is that for every script we also add dependency on default workspace dependencies by default
                    -- that default/unnamed workspace dependencies may not exist, but we still do this.
                    -- it is needed for windmill to know what to redeploy when default workspace dependencies are being added

                    -- naturally for non-existant entries we have no hash of it
                    -- so if we compared hash with '=' (instead of IS NOT DISTINCT FROM), it would give false on NULL = NULL,
                    -- which would mean that this entire query returns false, which means relock skip cannot happen

                    -- The solution is to say if both: referenced and current hash are NULLs we treat it as true, so it becomes no longer a blocker from skip.
                    --
                    -- It is backed up by the fact that server is responsible for deploying new workspace dependencies
                    -- so if one was to deploy a new wdeps, server would assign it new hash, and this expression would be invalid and would not approve skip
                    WHEN dm.imported_path LIKE 'dependencies/%'
                    THEN dm.imported_lockfile_hash IS NOT DISTINCT FROM lh.lockfile_hash

                    -- For scripts: use = with COALESCE (NULL = NULL becomes false)
                    -- unlike w deps, we can't do IS NOT DISTINCT FROM here
                    -- the reason is that scripts deployments are issued by other workers instead of the server
                    -- which would mean that there is no guarantee that new d job will also write it's lock's hash to the `lock_hash`
                    -- which could lead to false positives
                    ELSE COALESCE(dm.imported_lockfile_hash = lh.lockfile_hash, false)
                END
            )
        FROM dependency_map dm
        LEFT JOIN lock_hash lh
            ON lh.workspace_id = dm.workspace_id
            AND lh.path = dm.imported_path
        WHERE dm.workspace_id = $1
            AND dm.importer_path = $2
            AND dm.importer_node_id = $3",
        w_id,
        base_path,
        step_id.unwrap_or("")
    )
    .fetch_one(db)
    .await?
    .unwrap_or(false);

    tracing::debug!(
        workspace_id = %w_id,
        base_path = %base_path,
        all_imports_unchanged = all_imports_unchanged,
        "try_skip_relock: query result"
    );

    if !all_imports_unchanged {
        return Ok(None);
    }

    // Fetch existing lock based on runnable type
    let lock = match (runnable_type, existing_lock) {
        // A script's module asks with the script's own type and hands over the lock it last
        // deployed with. The path's lock below is the parent script's, and a module given
        // that loses whatever it resolves on its own.
        ("script", Some(module_lock)) => Some(module_lock.to_string()),
        ("script", None) => sqlx::query_scalar!(
            "SELECT lock FROM script WHERE path = $1 AND workspace_id = $2 AND lock IS NOT NULL
             AND deleted = false ORDER BY created_at DESC LIMIT 1",
            base_path,
            w_id
        )
        .fetch_optional(db)
        .await?
        .flatten(),

        ("flow" | "app", existing_lock) => existing_lock.map(|s| s.to_string()),
        _ => None,
    };

    tracing::debug!(
        workspace_id = %w_id,
        base_path = %base_path,
        lock_found = lock.is_some(),
        "try_skip_relock: lock fetch result"
    );

    Ok(lock)
}

/// Captures dependencies for a script and generates a lockfile.
async fn capture_dependency_job(
    job_id: &Uuid,
    job_language: &ScriptLang,
    job_raw_code: &str,
    mem_peak: &mut i32,
    canceled_by: &mut Option<CanceledBy>,
    job_dir: &str,
    db: &sqlx::Pool<sqlx::Postgres>,
    worker_name: &str,
    w_id: &str,
    #[allow(unused_variables)] worker_dir: &str,
    base_internal_url: &str,
    token: &str,
    script_path: &str,
    // A dbt script's project rides in its modules; the dbt dependency job
    // materialises them itself, having no generic module-writing step.
    modules: Option<&std::collections::HashMap<String, windmill_common::scripts::ScriptModule>>,
    occupancy_metrics: &mut OccupancyMetrics,
    raw_workspace_dependencies_o: &Option<RawWorkspaceDependencies>,
    existing_lock: Option<&str>,
    triggered_by_relative_import: bool,
    // The base path of the runnable (script/flow/app) without suffixes.
    //   Used for dependency_map lookups. For flows/apps, this is the flow/app path,
    //   not the `script_path` which may have `/flow` or `/app` appended.
    base_path: &str,
    step_id: Option<&str>,
    runnable_type: &str, // "script", "flow", or "app"
    // Map of script path -> content hash for resolving imports from temp storage (CLI).
    temp_script_refs: &Option<HashMap<String, String>>,
) -> error::Result<String> {
    // Before the requirements are parsed or `git`/`ansible-galaxy` is started, for scripts,
    // flow steps and app inline scripts alike.
    if *job_language == ScriptLang::Ansible {
        windmill_common::worker::check_ansible_enabled()?;
    }
    // Check if we can skip relocking:
    // - Must be triggered by relative import
    // - Debug flag must not be set
    if triggered_by_relative_import && !*WMDEBUG_NO_RELOCK_SKIP_OPTIMIZATION {
        match try_skip_relock(db, w_id, base_path, step_id, runnable_type, existing_lock).await {
            Ok(Some(lock)) => {
                let log_msg = match step_id {
                    Some(id) => format!(
                        "\nSkipping relock for step '{}' - imported lockfiles unchanged",
                        id
                    ),
                    None => "\nSkipping relock - imported lockfiles unchanged".to_string(),
                };

                tracing::info!(workspace_id = %w_id, job_id = %job_id, "{log_msg}");
                append_logs(job_id, w_id, log_msg, &db.into()).await;
                return Ok(lock);
            }
            Ok(None) => {} // Continue to relock
            Err(e) => {
                tracing::error!(workspace_id = %w_id, job_id = %job_id, "Failed to check skip relock: {e}");
            }
        }
    }

    let log_msg = match step_id {
        Some(id) => format!("\nRelocking script for step '{}'", id),
        None => "\nRelocking script".to_string(),
    };

    tracing::info!(workspace_id = %w_id, job_id = %job_id, "{log_msg}");
    append_logs(job_id, w_id, log_msg, &db.into()).await;

    let workspace_dependencies = WorkspaceDependenciesPrefetched::extract(
        job_raw_code,
        *job_language,
        w_id,
        raw_workspace_dependencies_o,
        script_path,
        db.into(),
    )
    .await?;

    let lock = match job_language {
        ScriptLang::Python3 => {
            #[cfg(not(feature = "python"))]
            return Err(Error::internal_err(
                "Python requires the python feature to be enabled".to_string(),
            ));
            #[cfg(feature = "python")]
            {
                let annotations = PythonAnnotations::parse(job_raw_code);

                let (pyv, reqs) = {
                    let (mut version_specifiers, mut locked_v) = (vec![], None);
                    let reqs = windmill_parser_py_imports::parse_python_imports(
                        job_raw_code,
                        w_id,
                        script_path,
                        &db,
                        &mut version_specifiers,
                        &mut locked_v,
                        raw_workspace_dependencies_o,
                        temp_script_refs,
                        windmill_parser_py_imports::module_sources(script_path, modules).as_ref(),
                    )
                    .await?
                    .0
                    .join("\n");

                    // Resolve python version
                    // It is based on version specifiers
                    let pyv = if let Some(v) = locked_v {
                        v.into()
                    } else {
                        crate::PyV::resolve(
                            version_specifiers,
                            job_id,
                            w_id,
                            annotations.py_select_latest,
                            Some(db.clone().into()),
                            None,
                            None,
                        )
                        .await?
                    };

                    (pyv, reqs)
                };

                python_dep(
                    reqs,
                    job_id,
                    mem_peak,
                    canceled_by,
                    job_dir,
                    db,
                    worker_name,
                    w_id,
                    worker_dir,
                    &mut Some(occupancy_metrics),
                    pyv,
                    annotations,
                )
                .await?
            }
        }
        ScriptLang::Ansible => {
            #[cfg(not(feature = "python"))]
            return Err(Error::internal_err(
                "Ansible requires the python feature to be enabled".to_string(),
            ));

            #[cfg(feature = "python")]
            {
                let (_logs, reqs, _) = windmill_parse_helper::ansible_requirements_blocking(
                    &windmill_parse_helper::ParseCtx::NONE,
                    job_raw_code,
                )?;

                ansible_dep(
                    reqs.unwrap_or_default(),
                    job_id,
                    mem_peak,
                    canceled_by,
                    job_dir,
                    db,
                    worker_name,
                    w_id,
                    worker_dir,
                    occupancy_metrics,
                    token,
                    base_internal_url,
                )
                .await?
            }
        }
        ScriptLang::Dbt => {
            crate::dbt_executor::dbt_dep(
                job_raw_code,
                modules,
                job_id,
                mem_peak,
                canceled_by,
                job_dir,
                db,
                worker_name,
                w_id,
                script_path,
                occupancy_metrics,
                token,
                base_internal_url,
            )
            .await?
        }
        ScriptLang::Go => {
            install_go_dependencies(
                job_id,
                job_raw_code,
                MaybeLock::Unresolved { workspace_dependencies: workspace_dependencies.clone() },
                mem_peak,
                canceled_by,
                job_dir,
                &db.into(),
                false,
                false,
                false,
                worker_name,
                w_id,
                occupancy_metrics,
            )
            .await?
        }
        ScriptLang::Deno => {
            generate_deno_lock(
                job_id,
                job_raw_code,
                mem_peak,
                canceled_by,
                job_dir,
                Some(&db.into()),
                w_id,
                worker_name,
                base_internal_url,
                &mut Some(occupancy_metrics),
            )
            .await?
        }
        ScriptLang::Bun | ScriptLang::Bunnative => {
            let wd_exist = workspace_dependencies.get_bun()?.is_some();
            // TODO: move inside gen_bun_lockfile
            if !wd_exist {
                write_file(job_dir, "main.ts", job_raw_code)?;
                // The lock has to cover what the modules import, and the loader resolves a
                // relative import against these files before asking for a deployed script.
                if let Some(modules) = modules {
                    crate::worker::write_module_files(job_dir, modules, None, Some(*job_language))
                        .await?;
                }
            }
            if let Some(lock) = gen_bun_lockfile(
                mem_peak,
                canceled_by,
                job_id,
                w_id,
                Some(&db.into()),
                token,
                script_path,
                job_dir,
                base_internal_url,
                worker_name,
                true,
                &workspace_dependencies,
                windmill_common::worker::TypeScriptAnnotations::parse(job_raw_code).npm,
                &mut Some(occupancy_metrics),
                temp_script_refs,
                false,
                &[],
            )
            .await?
            {
                // A runnable with modules bundles on its first run instead: a multi-file
                // script's per-module lock pass also lands here, once per module, and would
                // prebundle each module as if it were an entrypoint no run ever asks for.
                if !wd_exist && modules.map_or(true, |m| m.is_empty()) {
                    crate::bun_executor::prebundle_bun_script(
                        job_raw_code,
                        &lock,
                        script_path,
                        job_id,
                        w_id,
                        Some(&db),
                        &job_dir,
                        base_internal_url,
                        worker_name,
                        &token,
                        &mut Some(occupancy_metrics),
                        temp_script_refs,
                        modules,
                    )
                    .await?;
                }

                lock
            } else {
                Default::default()
            }
        }
        ScriptLang::Php => {
            #[cfg(not(feature = "php"))]
            return Err(Error::internal_err(
                "PHP requires the php feature to be enabled".to_string(),
            ));

            #[cfg(feature = "php")]
            {
                let composer_content = if let Some(c) = workspace_dependencies.get_php()? {
                    c
                } else {
                    match parse_php_imports(job_raw_code)? {
                        Some(reqs) => reqs,
                        None => return Ok("".to_string()),
                    }
                };

                composer_install(
                    mem_peak,
                    canceled_by,
                    job_id,
                    w_id,
                    &Connection::Sql(db.clone()),
                    job_dir,
                    worker_name,
                    composer_content,
                    None,
                    occupancy_metrics,
                )
                .await?
            }
        }
        ScriptLang::Rust => {
            #[cfg(not(feature = "rust"))]
            return Err(Error::internal_err(
                "Rust requires the rust feature to be enabled".to_string(),
            ));

            #[cfg(feature = "rust")]
            let lockfile = generate_cargo_lockfile(
                job_id,
                job_raw_code,
                mem_peak,
                canceled_by,
                job_dir,
                &Connection::Sql(db.clone()),
                worker_name,
                w_id,
                occupancy_metrics,
            )
            .await?;

            #[cfg(feature = "rust")]
            lockfile
        }
        ScriptLang::CSharp => {
            generate_nuget_lockfile(
                job_id,
                job_raw_code,
                mem_peak,
                canceled_by,
                job_dir,
                &Connection::Sql(db.clone()),
                worker_name,
                w_id,
                occupancy_metrics,
            )
            .await?
        }
        #[cfg(feature = "java")]
        ScriptLang::Java => {
            java_executor::resolve(
                job_id,
                job_raw_code,
                job_dir,
                &Connection::Sql(db.clone()),
                w_id,
            )
            .await?
        }
        #[cfg(feature = "ruby")]
        ScriptLang::Ruby => {
            ruby_executor::resolve(
                job_id,
                job_raw_code,
                mem_peak,
                canceled_by,
                job_dir,
                &Connection::Sql(db.clone()),
                worker_name,
                w_id,
            )
            .await?
        }
        #[cfg(feature = "rlang")]
        ScriptLang::Rlang => {
            let client = windmill_common::client::AuthedClient::new(
                base_internal_url.to_string(),
                w_id.to_string(),
                token.to_string(),
                None,
            );
            let imports = r_executor::source_imports(
                job_raw_code,
                script_path,
                &client,
                temp_script_refs.as_ref(),
            )
            .await?;
            for (path, _, reason) in &imports.missing {
                append_logs(
                    job_id,
                    w_id,
                    format!("\nsource() of {path}: {reason}. Its packages are not locked\n"),
                    &Connection::Sql(db.clone()),
                )
                .await;
            }
            let deps_code = r_executor::with_source_imports(job_raw_code, &imports.scripts);
            match workspace_dependencies.get_r()? {
                Some(lock) => {
                    r_executor::check_workspace_lock(
                        job_id,
                        w_id,
                        &deps_code,
                        &lock,
                        &Connection::Sql(db.clone()),
                    )
                    .await?;
                    lock
                }
                None => {
                    let runtime = r_executor::RRuntime::detect().await?;
                    if let Some(mismatch) = runtime.mismatch(job_raw_code) {
                        // The lock is still resolved here, where the deploy runs: its versions may
                        // not install on the requested R unless dependency jobs run on that worker
                        // group.
                        append_logs(
                            job_id,
                            w_id,
                            format!("\n{mismatch}: locking under this worker's R\n"),
                            &Connection::Sql(db.clone()),
                        )
                        .await;
                    }
                    r_executor::resolve(
                        job_id,
                        &deps_code,
                        mem_peak,
                        canceled_by,
                        job_dir,
                        &Connection::Sql(db.clone()),
                        worker_name,
                        w_id,
                        false,
                        &runtime,
                    )
                    .await?
                }
            }
        }
        ScriptLang::Powershell => workspace_dependencies.get_powershell()?.unwrap_or_default(),
        // for related places search: ADD_NEW_LANG
        _ => "".to_owned(),
    };

    let mut lines = vec![];
    add_lock_header(&mut lines, workspace_dependencies, *job_language, w_id, db).await?;
    Ok(if lines.is_empty() {
        lock
    } else {
        format!("{}\n{lock}", lines.join("\n"))
    })
}

async fn add_lock_header(
    lines: &mut Vec<String>,
    wd: WorkspaceDependenciesPrefetched,
    _language: ScriptLang,
    _workspace_id: &str,
    _db: &sqlx::Pool<sqlx::Postgres>,
) -> error::Result<()> {
    if let Some(header) = wd.to_lock_header().await {
        lines.push(header);
    }

    Ok(())
}
