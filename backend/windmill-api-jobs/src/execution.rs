/*
 * Author: Windmill Labs, Inc
 * Copyright: Windmill Labs, Inc 2024
 * This file and its contents are licensed under the AGPLv3 License.
 * Please see the included NOTICE for copyright information and
 * LICENSE-AGPL for a copy of the license.
 */

//! Job execution primitives: push, cancel, tag/license checks, wait-for-result.

use axum::{
    response::{IntoResponse, Response},
    Json,
};
use base64::Engine as _;
use http::{HeaderMap, HeaderName, HeaderValue};
use hyper::StatusCode;
use serde::Deserialize;
use serde_json::value::RawValue;
use std::collections::{HashMap, HashSet};
use std::str::FromStr;
use std::sync::Arc;
use tokio::sync::RwLock;
use uuid::Uuid;
use windmill_api_auth::{check_scopes, get_scope_tags, is_effectively_unscoped, ApiAuthed};
use windmill_audit::{
    audit_oss::{audit_log_many, AuditAuthorable},
    ActionKind,
};
use windmill_common::{
    db::{DbWithOptAuthed, UserDB, UserDbWithAuthed},
    error::{self, Error},
    flow_conversations::{
        add_message_to_conversation_tx, message_attachments, MessageExtras, MessageType,
    },
    flows::Retry,
    get_latest_flow_version_info_for_path,
    jobs::{
        check_tag_available_for_workspace_internal, format_result, normalize_nul_in_args,
        script_path_to_payload, ChosenBy, JobPayload, OnBehalfOf, ENTRYPOINT_OVERRIDE,
        PS_DEBUG_ARG, PS_VERBOSE_ARG, RESERVED_CONTROL_ARGS,
    },
    runnable_ref::RunnableRef,
    scripts::get_full_hub_script_by_path,
    triggers::TriggerMetadata,
    users::username_to_permissioned_as,
    utils::{StripPath, HTTP_CLIENT},
    variables::{
        build_crypt_with_key_suffix, encrypt, omit_untrusted_interpolation,
        untrusted_arg_interpolates, UNRESOLVED_RESOURCE,
    },
    worker::to_raw_value,
    FlowVersionInfo, DB,
};
use windmill_queue::{
    asset_dispatch::SKIP_ASSET_DISPATCH_ARG, cancel_job, check_tag_available_for_push,
    get_result_and_success_by_id_from_flow, parse_result_object, push, tag_reads_args, PushArgs,
    PushArgsOwned, PushIsolationLevel,
};

use crate::types::RunJobQuery;

// ---------------------------------------------------------------------------
// Tag / license checks
// ---------------------------------------------------------------------------

/// `args` must be the ones the job is pushed with, see [`windmill_queue::check_tag_available_for_push`].
pub async fn check_tag_available_for_workspace(
    db: &DB,
    w_id: &str,
    tag: &Option<String>,
    args: &PushArgs<'_>,
    authed: &ApiAuthed,
) -> error::Result<()> {
    if let Some(tag) = tag.as_deref().filter(|t| !t.is_empty()) {
        let tags = get_scope_tags(authed);
        // Job-aware: a WM_TOKEN running as a superadmin must not unlock restricted tags.
        let is_super_admin = windmill_api_auth::is_super_admin_authed(db, authed).await?;
        check_tag_available_for_push(db, w_id, tag, args, is_super_admin, tags).await
    } else {
        Ok(())
    }
}

/// [`check_tag_available_for_workspace`] for a tag filled in from values nothing can check yet,
/// such as a flow's preprocessor output: only an entry spelled exactly like it admits it.
pub async fn check_tag_as_written_available_for_workspace(
    db: &DB,
    w_id: &str,
    tag: &Option<String>,
    authed: &ApiAuthed,
) -> error::Result<()> {
    if let Some(tag) = tag.as_deref().filter(|t| !t.is_empty()) {
        let tags = get_scope_tags(authed);
        // Job-aware: a WM_TOKEN running as a superadmin must not unlock restricted tags.
        let is_super_admin = windmill_api_auth::is_super_admin_authed(db, authed).await?;
        check_tag_available_for_workspace_internal(
            db,
            w_id,
            tag,
            None,
            std::future::ready(w_id.to_string()),
            is_super_admin,
            tags,
        )
        .await
    } else {
        Ok(())
    }
}

/// Clears a `parent_job` / `root_job` the caller cannot claim. They identify the pushed job
/// (`WM_FLOW_JOB_ID`, `WM_ROOT_FLOW_JOB_ID`, the OIDC token's flow path), so only a job's own
/// `WM_TOKEN` may name that job or its ancestors, and a workspace admin any job of the workspace.
/// Cleared rather than refused: the SDKs send them from inside a job whatever token they hold.
pub async fn drop_unclaimable_run_lineage(
    db: &DB,
    w_id: &str,
    run_query: &mut RunJobQuery,
    authed: &ApiAuthed,
) -> error::Result<()> {
    let referenced: Vec<Uuid> = [run_query.parent_job, run_query.root_job]
        .into_iter()
        .flatten()
        .collect();
    let unclaimable = unclaimable_run_lineage(db, w_id, referenced, authed).await?;
    for field in [&mut run_query.parent_job, &mut run_query.root_job] {
        if field.is_some_and(|id| unclaimable.contains(&id)) {
            tracing::warn!(
                "ignoring parent_job/root_job {field:?} that {} cannot claim in {w_id}",
                authed.username
            );
            *field = None;
        }
    }
    Ok(())
}

/// Applies the run's `retry` policy by handing `push` a one-step-flow request, which it
/// materializes as a native retryable `Script`.
pub fn with_run_retry(
    run_query: &RunJobQuery,
    payload: JobPayload,
    args: &PushArgs<'_>,
    tag: &Option<String>,
) -> error::Result<JobPayload> {
    let Some(retry) = run_query.retry.as_deref() else {
        return Ok(payload);
    };
    // Retry attempts are always pushed visible to the owner, which would leak a private run.
    if run_query.invisible_to_owner.unwrap_or(false) {
        return Err(Error::BadRequest(
            "retry cannot be combined with invisible_to_owner".to_string(),
        ));
    }
    let retry: Retry = serde_json::from_str(retry)
        .map_err(|e| Error::BadRequest(format!("invalid retry policy: {e}")))?;
    let JobPayload::ScriptHash {
        hash,
        path,
        cache_ttl,
        cache_ignore_s3_path,
        language,
        priority,
        apply_preprocessor,
        debouncing_settings,
        concurrency_settings,
        ..
    } = payload
    else {
        return Err(Error::BadRequest(
            "retry is only supported for workspace scripts".to_string(),
        ));
    };
    // A failed attempt keeps its raw args and the retry re-push skips the preprocessor, so
    // every retry would call `main` with un-preprocessed input.
    if apply_preprocessor {
        return Err(Error::BadRequest(
            "retry is not supported for a script with a preprocessor unless skip_preprocessor is set"
                .to_string(),
        ));
    }
    Ok(JobPayload::SingleStepFlow {
        path,
        hash: Some(hash),
        flow_version: None,
        language: Some(language),
        args: HashMap::from(args),
        retry: Some(retry),
        error_handler_path: None,
        error_handler_args: None,
        skip_handler: None,
        cache_ttl,
        cache_ignore_s3_path,
        priority,
        tag_override: tag.clone(),
        trigger_path: None,
        apply_preprocessor,
        concurrency_settings,
        debouncing_settings,
    })
}

/// The jobs of `referenced` that `authed` cannot claim as its own run lineage: anything but the
/// token's own job and that job's `parent_job`, `root_job` and `flow_innermost_root_job`, or for
/// a workspace admin anything outside the workspace. A restricted job token never gets the admin
/// latitude: its flow-run routes trust this lineage (`job_in_same_flow_run`), so a claimed
/// unrelated run would escape its scopes.
pub async fn unclaimable_run_lineage(
    db: &DB,
    w_id: &str,
    mut referenced: Vec<Uuid>,
    authed: &ApiAuthed,
) -> error::Result<Vec<Uuid>> {
    referenced.sort();
    referenced.dedup();
    if let Some(token_job) = authed.job_id {
        referenced.retain(|id| *id != token_job);
        if !referenced.is_empty() {
            if let Some(lineage) = sqlx::query!(
                "SELECT parent_job, root_job, flow_innermost_root_job FROM v2_job
                WHERE id = $1 AND workspace_id = $2",
                token_job,
                w_id
            )
            .fetch_optional(db)
            .await?
            {
                let ancestors = [
                    lineage.parent_job,
                    lineage.root_job,
                    lineage.flow_innermost_root_job,
                ];
                referenced.retain(|id| !ancestors.contains(&Some(*id)));
            }
        }
    }
    if referenced.is_empty() {
        return Ok(referenced);
    }
    let restricted_job_token = authed.job_id.is_some() && authed.scopes.is_some();
    let in_workspace = if authed.is_admin && !restricted_job_token {
        sqlx::query_scalar!(
            "SELECT id FROM v2_job WHERE id = ANY($1) AND workspace_id = $2",
            &referenced,
            w_id,
        )
        .fetch_all(db)
        .await?
    } else {
        vec![]
    };
    referenced.retain(|id| !in_workspace.contains(id));
    Ok(referenced)
}

/// The runnable whose schema says which inputs take a resource, and of which type.
#[derive(Clone)]
pub enum RunSchema {
    Script(i64),
    Flow(i64),
    /// A Hub script, by its `hub/<id>/...` path. It has no deployment, so no deployed settings.
    Hub(String),
}

impl RunSchema {
    pub fn of(payload: &JobPayload) -> Option<Self> {
        match payload {
            JobPayload::ScriptHash { hash, .. } => Some(Self::Script(hash.0)),
            JobPayload::ScriptHub { path, .. } => Some(Self::Hub(path.clone())),
            _ => None,
        }
    }
}

/// The args of a run started through a `/jobs/run*` route, with the references the worker would
/// resolve omitted when it would resolve them with more than the caller holds: the run executes
/// as an `on_behalf_of` identity other than the caller's, or the caller is
/// [`restricted_caller`]. The references the caller can read are resolved here instead, as the
/// caller and within its scopes, and passed encrypted. A restricted caller also gets a plain
/// `$res:` in an input the schema declares as a resource of the type it names. An argument the
/// caller may not resolve this way is omitted.
pub async fn caller_run_args(
    db: &DB,
    user_db: &UserDB,
    authed: &ApiAuthed,
    w_id: &str,
    run_as: Option<&OnBehalfOf>,
    schema: Option<RunSchema>,
    run_query: &mut RunJobQuery,
    args: PushArgsOwned,
) -> error::Result<PushArgsOwned> {
    if run_query.dynamic_select {
        require_declared_dynamic_select(db, w_id, schema.as_ref(), &args).await?;
    }
    let restricted = restricted_caller(authed);
    if restricted {
        refuse_restricted_run_query(run_query)?;
    }
    if let Some(schema) = schema.as_ref() {
        deployed_visibility(db, w_id, authed, schema, run_as, run_query).await?;
    }
    if !omits_references(authed, run_as) {
        return Ok(args);
    }
    // A result cached by a run that executes as the runnable's identity is that identity's.
    run_query.cache_ttl = None;
    run_query.cache_ignore_s3_path = None;
    let mut args = args;
    drop_reserved_run_args(
        db,
        w_id,
        schema.as_ref(),
        restricted,
        run_query.dynamic_select,
        &mut args,
    )
    .await?;
    let PushArgsOwned { mut args, extra } = args;
    let mut resolved = vec![];
    // The worker decrypts with the key of the job's root, which is this job's own id only when
    // it is pushed without a parent.
    if run_query.parent_job.is_none() && run_query.root_job.is_none() {
        // An `mcp:all` token reads everything its user can, which the walker's scope check does
        // not know. A scoped token and a job token keep the scopes that bound what they may read.
        let caller = if restricted || authed.job_id.is_some() {
            authed.clone()
        } else {
            ApiAuthed { scopes: None, ..authed.clone() }
        };
        let db_with_authed =
            DbWithOptAuthed::from_authed(&caller, db.clone(), Some(user_db.clone()));
        let types = match schema {
            Some(schema)
                if restricted && args.values().any(|v| v.get().starts_with("\"$res:")) =>
            {
                resource_inputs(db, w_id, &schema).await?
            }
            _ => HashMap::new(),
        };
        let job_id = run_query.job_id.unwrap_or_else(|| ulid::Ulid::new().into());
        let picked: Vec<String> = args
            .iter()
            .filter(|(_, v)| untrusted_arg_interpolates(v.get()))
            .map(|(k, _)| k.clone())
            .collect();
        for k in picked {
            let typed = types.get(&k).and_then(|rt| {
                let path = serde_json::from_str::<String>(args[&k].get()).ok()?;
                Some((path.strip_prefix("$res:")?.to_string(), rt))
            });
            let value = match typed {
                Some((path, rt)) => {
                    resource_for_job(db, user_db, authed, w_id, &path, Some(rt), job_id).await
                }
                None => async {
                    let value = serde_json::from_str(args[&k].get())
                        .map_err(|e| Error::BadRequest(e.to_string()))?;
                    let value = windmill_store::resources::transform_json_value(
                        &db_with_authed,
                        w_id,
                        value,
                        &None,
                        None,
                        0,
                    )
                    .await?;
                    encrypted_for_job(db, w_id, job_id, &value).await
                }
                .await,
            };
            match value {
                Ok(value) => {
                    args.remove(&k);
                    resolved.push((k, value));
                }
                Err(
                    Error::NotFound(_)
                    | Error::NotAuthorized(_)
                    | Error::PermissionDenied(_)
                    | Error::RequireAdmin(_)
                    | Error::BadRequest(_),
                ) => (),
                Err(e) => return Err(e),
            }
        }
        if !resolved.is_empty() {
            run_query.job_id = Some(job_id);
        }
    }
    let mut args = PushArgsOwned { args, extra }.omit_untrusted_interpolation();
    args.args.extend(resolved);
    Ok(args)
}

/// Reserved run args that only raise how much a PowerShell script logs, kept for every caller.
/// `_wm_ps_error_action` is not one: it replaces the script's `Stop`, so a failing command no
/// longer ends the run.
const OUTPUT_PREFERENCE_ARGS: [&str; 2] = [PS_VERBOSE_ARG, PS_DEBUG_ARG];

/// The run's reserved control args (`RESERVED_CONTROL_ARGS`) dropped, or with `refuse` (a
/// [`restricted_caller`]) refused along with the asset-dispatch opt-out. An entrypoint override
/// naming a dynamic-select function the script's schema declares is kept: the run form calls it
/// to list an input's options. Any other one is refused with `refuse`, and with
/// `entrypoint_required`, since the run would otherwise call `main`.
async fn drop_reserved_run_args(
    db: &DB,
    w_id: &str,
    schema: Option<&RunSchema>,
    refuse: bool,
    entrypoint_required: bool,
    args: &mut PushArgsOwned,
) -> error::Result<()> {
    normalize_nul_in_args(&mut args.args);
    if let Some(extra) = args.extra.as_mut() {
        normalize_nul_in_args(extra);
    }
    let entrypoint = args.args.remove(ENTRYPOINT_OVERRIDE);
    let kept: Vec<_> = OUTPUT_PREFERENCE_ARGS
        .iter()
        .filter_map(|k| Some((k.to_string(), args.args.remove(*k)?)))
        .collect();
    if refuse {
        let set = [Some(&args.args), args.extra.as_ref()]
            .into_iter()
            .flatten()
            .find_map(|map| {
                RESERVED_CONTROL_ARGS
                    .iter()
                    .chain([&SKIP_ASSET_DISPATCH_ARG])
                    .find(|k| map.contains_key(**k))
            });
        if let Some(k) = set {
            return Err(Error::BadRequest(format!(
                "a token scoped to specific runnables cannot set the `{k}` argument"
            )));
        }
    }
    args.sanitize_untrusted();
    args.args.extend(kept);
    let Some(entrypoint) = entrypoint else {
        return Ok(());
    };
    let name = serde_json::from_str::<String>(entrypoint.get()).ok();
    let declared = match (name, schema) {
        (Some(name), Some(schema @ RunSchema::Script(_))) => {
            dynamic_select_functions(db, w_id, schema)
                .await?
                .contains(&name)
        }
        _ => false,
    };
    if declared {
        args.args
            .insert(ENTRYPOINT_OVERRIDE.to_string(), entrypoint);
    } else if refuse || entrypoint_required {
        return Err(Error::BadRequest(format!(
            "`{ENTRYPOINT_OVERRIDE}` can only name a dynamic-select function the script's \
             deployed schema declares (an input of type `DynSelect_<name>`) when the run \
             executes as the script's owner or comes from a token scoped to specific runnables"
        )));
    }
    Ok(())
}

/// The identity a run is pushed with, which its job token is minted from. A dynamic select runs
/// the runnable's code as the caller to list an input's options, often as a form loads, so it
/// gets the caller's identity without admin rights. `extra_scopes`, when the code is not the
/// caller's own, confine it ([`windmill_common::scopes::confined_extra_scopes`]); a caller
/// already holding some keeps its own, which nothing may widen.
pub fn job_authed(
    authed: &ApiAuthed,
    dynamic_select: bool,
    extra_scopes: Option<Vec<String>>,
) -> windmill_common::db::Authed {
    let mut job_authed: windmill_common::db::Authed = authed.clone().into();
    if dynamic_select {
        job_authed.is_admin = false;
    }
    if let Some(extra_scopes) = extra_scopes {
        job_authed.extra_scopes.get_or_insert(extra_scopes);
    }
    job_authed.drop_confined_authority();
    job_authed
}

/// The dynamic-select functions the runnable's schema declares; see
/// [`declared_dynamic_select_functions`].
async fn dynamic_select_functions(
    db: &DB,
    w_id: &str,
    schema: &RunSchema,
) -> error::Result<HashSet<String>> {
    Ok(match runnable_schema(db, w_id, schema).await? {
        Some(schema) => declared_dynamic_select_functions(&schema),
        None => HashSet::new(),
    })
}

/// Refuses a dynamic-select run whose `_ENTRYPOINT_OVERRIDE` is missing or names a function the
/// version being run does not declare: the route lists an input's options, nothing else.
async fn require_declared_dynamic_select(
    db: &DB,
    w_id: &str,
    schema: Option<&RunSchema>,
    args: &PushArgsOwned,
) -> error::Result<()> {
    let name = args
        .args
        .get(ENTRYPOINT_OVERRIDE)
        .and_then(|v| serde_json::from_str::<String>(v.get()).ok());
    let declared = match (name.as_deref(), schema) {
        (Some(name), Some(schema)) => dynamic_select_functions(db, w_id, schema)
            .await?
            .contains(name),
        _ => false,
    };
    if !declared {
        return Err(Error::BadRequest(format!(
            "`{}` is not a dynamic-select function of this script: the function must be named by \
             an input of its deployed schema (`format: dynselect-<name>` or \
             `dynmultiselect-<name>`)",
            name.unwrap_or_default()
        )));
    }
    Ok(())
}

/// The dynamic-select functions `schema` declares (`format: dynselect-<name>` or
/// `dynmultiselect-<name>`), at any depth: a property of an object input can be one.
pub fn declared_dynamic_select_functions(schema: &serde_json::Value) -> HashSet<String> {
    // Only schema nodes are walked: a `format` inside a `default` or `examples` value is data
    // the deployer wrote, not a declared input, and must not name an entrypoint.
    fn walk(node: &serde_json::Value, out: &mut HashSet<String>) {
        let Some(node) = node.as_object() else {
            return;
        };
        if let Some(name) = node.get("format").and_then(|f| f.as_str()).and_then(|f| {
            f.strip_prefix("dynselect-")
                .or_else(|| f.strip_prefix("dynmultiselect-"))
        }) {
            out.insert(name.to_string());
        }
        if let Some(props) = node.get("properties").and_then(|p| p.as_object()) {
            props.values().for_each(|p| walk(p, out));
        }
        if let Some(items) = node.get("items") {
            walk(items, out);
        }
        for k in ["oneOf", "anyOf", "allOf"] {
            if let Some(variants) = node.get(k).and_then(|v| v.as_array()) {
                variants.iter().for_each(|v| walk(v, out));
            }
        }
    }
    let mut out = HashSet::new();
    walk(schema, &mut out);
    out
}

/// A path-scoped token runs the runnable on the worker group and cache policy it was deployed
/// with, and cannot park the run as a suspended trigger's.
fn refuse_restricted_run_query(run_query: &RunJobQuery) -> error::Result<()> {
    let set = [
        ("tag", run_query.tag.is_some()),
        ("cache_ttl", run_query.cache_ttl.is_some()),
        (
            "cache_ignore_s3_path",
            run_query.cache_ignore_s3_path.is_some(),
        ),
        ("suspended_mode", run_query.suspended_mode == Some(true)),
    ];
    match set.into_iter().find(|(_, set)| *set) {
        Some((field, _)) => Err(Error::BadRequest(format!(
            "a token scoped to specific runnables cannot set `{field}`"
        ))),
        None => Ok(()),
    }
}

/// Whether runs of the deployed runnable are visible to their runner only (its
/// `visible_to_runner_only`). Read from the flow, not its version, for a flow. `None` for a
/// Hub script, which has no deployment.
async fn runner_only(db: &DB, w_id: &str, schema: &RunSchema) -> error::Result<Option<bool>> {
    let runner_only = match schema {
        RunSchema::Hub(_) => return Ok(None),
        RunSchema::Script(hash) => sqlx::query_scalar!(
            "SELECT visible_to_runner_only FROM script WHERE hash = $1 AND workspace_id = $2",
            hash,
            w_id
        )
        .fetch_optional(db)
        .await?
        .flatten(),
        RunSchema::Flow(version) => sqlx::query_scalar!(
            "SELECT flow.visible_to_runner_only FROM flow_version
             JOIN flow ON flow.workspace_id = flow_version.workspace_id
                AND flow.path = flow_version.path
             WHERE flow_version.id = $1 AND flow_version.workspace_id = $2",
            version,
            w_id
        )
        .fetch_optional(db)
        .await?
        .flatten(),
    };
    Ok(Some(runner_only.unwrap_or(false)))
}

/// [`runner_only`] of the flow at `path`, read without the caller's permissions: the caller
/// MUST have checked that it may run that flow.
pub async fn flow_runner_only(db: &DB, w_id: &str, path: &str) -> error::Result<bool> {
    let runner_only: Option<Option<bool>> = sqlx::query_scalar(
        "SELECT visible_to_runner_only FROM flow WHERE path = $1 AND workspace_id = $2",
    )
    .bind(path)
    .bind(w_id)
    .fetch_optional(db)
    .await?;
    Ok(runner_only.flatten().unwrap_or(false))
}

/// Sets the run's `invisible_to_owner` from the deployment: a run of a runnable deployed visible
/// to its runner only is hidden from its owner whatever the caller sent. Otherwise a caller the
/// run executes as may still hide it, but a run executing as the runnable's on-behalf-of identity
/// (`as_other`) is that identity's, so the caller's choice is ignored. A [`restricted_caller`]
/// asking for anything but the deployed visibility is refused.
pub fn apply_deployed_visibility(
    authed: &ApiAuthed,
    runner_only: bool,
    as_other: bool,
    run_query: &mut RunJobQuery,
) -> error::Result<()> {
    let requested = run_query.invisible_to_owner;
    if requested.is_some_and(|v| v != runner_only) && restricted_caller(authed) {
        return Err(Error::BadRequest(format!(
            "a token scoped to specific runnables cannot set `invisible_to_owner`: runs of this \
             runnable are {} its owner",
            if runner_only {
                "invisible to"
            } else {
                "visible to"
            }
        )));
    }
    let hidden_by_caller = !as_other && requested.unwrap_or(false);
    run_query.invisible_to_owner = Some(runner_only || hidden_by_caller);
    Ok(())
}

async fn deployed_visibility(
    db: &DB,
    w_id: &str,
    authed: &ApiAuthed,
    schema: &RunSchema,
    run_as: Option<&OnBehalfOf>,
    run_query: &mut RunJobQuery,
) -> error::Result<()> {
    let Some(runner_only) = runner_only(db, w_id, schema).await? else {
        return Ok(());
    };
    apply_deployed_visibility(
        authed,
        runner_only,
        omits_references(authed, run_as),
        run_query,
    )
}

/// The top-level inputs of `schema` declared as a resource (`format: resource-<type>`), by type.
async fn resource_inputs(
    db: &DB,
    w_id: &str,
    schema: &RunSchema,
) -> error::Result<HashMap<String, String>> {
    Ok(input_formats(db, w_id, schema)
        .await?
        .into_iter()
        .filter_map(|(k, format)| Some((k, format.strip_prefix("resource-")?.to_string())))
        .collect())
}

/// The resources a dynamic select of the runnable may read beyond its folder: the `$res:<path>`
/// value of each input `schema` declares as a resource of a type, when that resource exists
/// with that type. The run form sends only the values the viewer picked.
pub async fn picked_resources(
    db: &DB,
    w_id: &str,
    schema: Option<&RunSchema>,
    args: &HashMap<String, Box<RawValue>>,
) -> error::Result<PickedResources> {
    let Some(schema) = schema else {
        return Ok(PickedResources::default());
    };
    if !args.values().any(|v| v.get().starts_with("\"$res:")) {
        return Ok(PickedResources::default());
    }
    let types = resource_inputs(db, w_id, schema).await?;
    resources_of_type(db, w_id, &types, args).await
}

#[derive(Default)]
pub struct PickedResources {
    pub resources: Vec<String>,
    /// The `$var:` paths the picked resources' values reference.
    pub variables: Vec<String>,
}

/// The `$res:<path>` values of `args` whose input `types` names a resource type, of that type.
pub async fn resources_of_type(
    db: &DB,
    w_id: &str,
    types: &HashMap<String, String>,
    args: &HashMap<String, Box<RawValue>>,
) -> error::Result<PickedResources> {
    fn referenced_variables(v: &serde_json::Value, out: &mut Vec<String>) {
        match v {
            serde_json::Value::String(s) => {
                if let Some(p) = s.strip_prefix("$var:") {
                    out.push(p.to_string());
                }
            }
            serde_json::Value::Array(a) => a.iter().for_each(|v| referenced_variables(v, out)),
            serde_json::Value::Object(o) => o.values().for_each(|v| referenced_variables(v, out)),
            _ => {}
        }
    }
    let mut out = PickedResources::default();
    for (k, rt) in types {
        let Some(path) = args
            .get(k)
            .and_then(|v| serde_json::from_str::<String>(v.get()).ok())
            .and_then(|s| s.strip_prefix("$res:").map(str::to_string))
        else {
            continue;
        };
        let actual: Option<(String, Option<serde_json::Value>)> = sqlx::query_as(
            "SELECT resource_type, value FROM resource WHERE workspace_id = $1 AND path = $2",
        )
        .bind(w_id)
        .bind(&path)
        .fetch_optional(db)
        .await?;
        if let Some((_, value)) = actual.filter(|(t, _)| t == rt) {
            if let Some(value) = &value {
                referenced_variables(value, &mut out.variables);
            }
            out.resources.push(path);
        }
    }
    Ok(out)
}

/// The inputs of a JSON `schema` declared as a resource (`format: resource-<type>`), by type.
pub fn schema_resource_inputs(schema: &serde_json::Value) -> HashMap<String, String> {
    schema
        .get("properties")
        .and_then(|p| p.as_object())
        .into_iter()
        .flatten()
        .filter_map(|(k, p)| {
            let rt = p.get("format")?.as_str()?.strip_prefix("resource-")?;
            Some((k.clone(), rt.to_string()))
        })
        .collect()
}

/// The `format` of each top-level input of `schema` that has one.
async fn input_formats(
    db: &DB,
    w_id: &str,
    schema: &RunSchema,
) -> error::Result<HashMap<String, String>> {
    let schema = runnable_schema(db, w_id, schema).await?;
    Ok(schema
        .as_ref()
        .and_then(|s| s.get("properties")?.as_object())
        .into_iter()
        .flatten()
        .filter_map(|(k, p)| Some((k.clone(), p.get("format")?.as_str()?.to_string())))
        .collect())
}

/// The JSON schema of the runnable's inputs: the deployed one, or a Hub script's own.
async fn runnable_schema(
    db: &DB,
    w_id: &str,
    schema: &RunSchema,
) -> error::Result<Option<serde_json::Value>> {
    Ok(match schema {
        RunSchema::Script(hash) => sqlx::query_scalar!(
            "SELECT schema::jsonb FROM script WHERE hash = $1 AND workspace_id = $2",
            hash,
            w_id
        )
        .fetch_optional(db)
        .await?
        .flatten(),
        RunSchema::Flow(version) => sqlx::query_scalar!(
            "SELECT schema::jsonb FROM flow_version WHERE id = $1 AND workspace_id = $2",
            version,
            w_id
        )
        .fetch_optional(db)
        .await?
        .flatten(),
        RunSchema::Hub(path) => {
            let script =
                get_full_hub_script_by_path(StripPath(path.clone()), &HTTP_CLIENT, Some(db))
                    .await?;
            Some(serde_json::from_str(script.schema.get())?)
        }
    })
}

/// Resource `path` as `authed` reads it, as an `$encrypted:` arg only the job whose root is
/// `job_id` can decrypt, so the stored args never hold its value. With `resource_type`, the
/// resource must be of that type.
pub async fn resource_for_job(
    db: &DB,
    user_db: &UserDB,
    authed: &ApiAuthed,
    w_id: &str,
    path: &str,
    resource_type: Option<&str>,
    job_id: Uuid,
) -> error::Result<Box<RawValue>> {
    if let Some(resource_type) = resource_type {
        let mut tx = user_db.clone().begin(authed).await?;
        let actual = sqlx::query_scalar!(
            "SELECT resource_type FROM resource WHERE path = $1 AND workspace_id = $2",
            path,
            w_id
        )
        .fetch_optional(&mut *tx)
        .await?;
        tx.commit().await?;
        if actual.as_deref() != Some(resource_type) {
            return Err(Error::BadRequest(format!(
                "Resource {path} is not a {resource_type} resource you can read"
            )));
        }
    }
    let db_with_authed = DbWithOptAuthed::from_authed(authed, db.clone(), Some(user_db.clone()));
    let value = windmill_store::resources::get_resource_value_interpolated_internal(
        &db_with_authed,
        w_id,
        path,
        None,
        None,
        false,
    )
    .await?
    .ok_or_else(|| Error::BadRequest(format!("Resource {path} not found or not allowed")))?;
    encrypted_for_job(db, w_id, job_id, &value).await
}

/// `value` as an `$encrypted:` arg only the job whose root is `job_id` can decrypt. Reference
/// text inside it is omitted: a flow step could move it into an argument the worker resolves.
async fn encrypted_for_job(
    db: &DB,
    w_id: &str,
    job_id: Uuid,
    value: &serde_json::Value,
) -> error::Result<Box<RawValue>> {
    let value = omit_untrusted_interpolation(
        HashMap::from([(String::new(), to_raw_value(value))]),
        UNRESOLVED_RESOURCE,
    )
    .remove("")
    .ok_or_else(|| Error::internal_err("an encrypted argument was dropped"))?;
    let mc = build_crypt_with_key_suffix(db, w_id, &job_id.to_string()).await?;
    let encrypted = encrypt(&mc, value.get());
    Ok(to_raw_value(&format!("$encrypted:{encrypted}")))
}

/// Whether a run's args lose their references, by the rule of [`caller_run_args`].
pub fn omits_references(authed: &ApiAuthed, run_as: Option<&OnBehalfOf>) -> bool {
    run_as.is_some_and(|o| o.permissioned_as != username_to_permissioned_as(&authed.username))
        || restricted_caller(authed)
}

/// The run query of a `/jobs/run*` request, refused when it sets a field its caller may not
/// (see [`refuse_restricted_run_query`]). Applied where the handler first reads the query.
pub fn caller_run_query(authed: &ApiAuthed, run_query: RunJobQuery) -> error::Result<RunJobQuery> {
    if restricted_caller(authed) {
        refuse_restricted_run_query(&run_query)?;
    }
    Ok(run_query)
}

/// Whether `authed` is a token restricted by scopes the job it starts does not inherit, so the
/// references in its args must not resolve with its owner's full rights.
pub fn restricted_caller(authed: &ApiAuthed) -> bool {
    let scopes = authed.scopes.as_deref();
    authed.job_id.is_none()
        && !is_effectively_unscoped(scopes)
        && !scopes.is_some_and(|s| s.iter().any(|s| s == "mcp:all"))
}

/// Whether `authed` may run only the runnables its `jobs:run:<kind>[:<path>]` scopes name, as a
/// webhook token does: a [`restricted_caller`] holding such a scope and no bare `jobs:run`. A
/// raw app's frontend SDK token carries a bare `jobs:run`, so it is not one.
pub fn runs_only_named_runnables(authed: &ApiAuthed) -> bool {
    use windmill_api_auth::scopes::{ScopeAction, ScopeDefinition, ScopeDomain};
    if !restricted_caller(authed) {
        return false;
    }
    let mut named = false;
    for scope in authed.scopes.as_deref().unwrap_or_default() {
        let Ok(scope) = ScopeDefinition::from_scope_string(scope) else {
            continue;
        };
        if ScopeDomain::from_str(&scope.domain) != Some(ScopeDomain::Jobs)
            || ScopeAction::from_str(&scope.action) != Some(ScopeAction::Run)
        {
            continue;
        }
        if scope.kind.is_none() && scope.resource.is_none() {
            return false;
        }
        named = true;
    }
    named
}

/// `WM_END_USER_EMAIL` of a run started through a `/jobs/run*` route. `WM_EMAIL` names the
/// runnable's `on_behalf_of` identity when it has one, so this is the only place the caller's
/// address reaches the job. A job's own `WM_TOKEN` passes on the end user of that job, and a run
/// a trigger fired has no end user.
pub async fn run_end_user_email(
    db: &DB,
    w_id: &str,
    authed: &ApiAuthed,
    trigger: Option<&TriggerMetadata>,
) -> error::Result<Option<String>> {
    if trigger.is_some() {
        return Ok(None);
    }
    match authed.job_id {
        Some(job_id) => Ok(windmill_common::auth::get_job_perms(db, &job_id, w_id)
            .await?
            .and_then(|p| p.end_user_email)),
        None => Ok(Some(authed.email.clone())),
    }
}

/// [`run_end_user_email`] of an inline run of the caller's own code, and whether its data table
/// connections are made as that end user: they are when the calling job's are, since the code is
/// that job's own.
pub async fn run_inline_preview_end_user(
    db: &DB,
    w_id: &str,
    authed: &ApiAuthed,
) -> error::Result<(Option<String>, bool)> {
    match authed.job_id {
        Some(job_id) => Ok(windmill_common::auth::get_job_perms(db, &job_id, w_id)
            .await?
            .map_or((None, false), |p| (p.end_user_email, p.viewer_data_access))),
        None => Ok((Some(authed.email.clone()), false)),
    }
}

#[cfg(feature = "enterprise")]
pub async fn check_license_key_valid() -> error::Result<()> {
    use windmill_common::ee_oss::LICENSE_KEY_VALID;

    let valid = LICENSE_KEY_VALID.load(std::sync::atomic::Ordering::Relaxed);
    if !valid {
        return Err(error::Error::BadRequest(
            "License key is not valid. Go to your superadmin settings to update your license key."
                .to_string(),
        ));
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Cancel jobs
// ---------------------------------------------------------------------------

pub async fn cancel_jobs(
    jobs: Vec<Uuid>,
    db: &DB,
    author: &(impl AuditAuthorable + Sync),
    w_id: &str,
    force_cancel: bool,
) -> error::JsonResult<Vec<Uuid>> {
    let username = author.username();
    let mut uuids = vec![];
    // A job that completed before its turn is reported back like the others but was not
    // cancelled, so it gets no audit entry.
    let mut audited = vec![];
    tracing::info!("Cancelling jobs: {:?}", jobs);
    let mut tx = db.begin().await?;
    let trivial_jobs =  sqlx::query!("INSERT INTO v2_job_completed AS cj
                   ( workspace_id
                   , id
                   , duration_ms
                   , result
                   , canceled_by
                   , canceled_reason
                   , flow_status
                   , status
                   , worker
                )
                SELECT  q.workspace_id
                   , q.id
                   , 0
                   , $4
                   , $1
                   , 'cancel all'
                   , (SELECT flow_status FROM v2_job_status WHERE id = q.id)
                   , 'canceled'::job_status
                   , worker
        FROM v2_job_queue q
            JOIN v2_job USING (id)
        WHERE q.id = any($2) AND running = false AND parent_job IS NULL AND q.workspace_id = $3 AND trigger_kind IS DISTINCT FROM 'schedule'
            FOR UPDATE SKIP LOCKED
        ON CONFLICT (id) DO NOTHING RETURNING id AS \"id!\"", username, &jobs, w_id, serde_json::json!({"error": { "message": format!("Job canceled: cancel all by {username}"), "name": "Canceled", "reason": "cancel all", "canceler": username}}))
        .fetch_all(&mut *tx)
        .await?.into_iter().map(|x| x.id).collect::<Vec<Uuid>>();

    sqlx::query!(
        "DELETE FROM v2_job_queue WHERE id = any($1) AND workspace_id = $2",
        &trivial_jobs,
        w_id
    )
    .execute(&mut *tx)
    .await?;
    // These jobs leave the queue without having run: their concurrency keys go, so that none
    // stays first in its key's line, and none counts as a run in a time window.
    sqlx::query!(
        "DELETE FROM concurrency_key WHERE job_id = any($1) AND ended_at IS NULL",
        &trivial_jobs,
    )
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;

    for job_id in jobs.into_iter() {
        if trivial_jobs.contains(&job_id) {
            continue;
        }
        match tokio::time::timeout(tokio::time::Duration::from_secs(5), async move {
            let tx = db.begin().await?;
            let (tx, cancelled) = cancel_job(
                username,
                None,
                job_id.clone(),
                w_id,
                tx,
                db,
                force_cancel,
                false,
            )
            .await?;
            tx.commit().await?;
            Ok::<_, anyhow::Error>(cancelled)
        })
        .await
        {
            Ok(result) => match result {
                Ok(cancelled) => {
                    uuids.push(job_id);
                    audited.extend(cancelled);
                }
                Err(e) => {
                    tracing::error!("Failed to cancel job {:?}: {:?}", job_id, e);
                }
            },
            Err(_) => {
                tracing::error!(
                    "Timeout while trying to cancel job {:?} after 5 seconds",
                    job_id
                );
            }
        }
    }

    audited.extend(trivial_jobs.iter().copied());
    uuids.extend(trivial_jobs);

    // The cancels are committed by now: failing here would report them as not done.
    if let Err(e) = audit_log_many(
        db,
        author,
        if force_cancel {
            "jobs.force_cancel"
        } else {
            "jobs.cancel"
        },
        ActionKind::Delete,
        w_id,
        &audited.iter().map(|id| id.to_string()).collect::<Vec<_>>(),
    )
    .await
    {
        tracing::error!("Failed to write audit entries for cancelled jobs in {w_id}: {e:#}");
    }

    Ok(Json(uuids))
}

// ---------------------------------------------------------------------------
// Wait-for-result infrastructure
// ---------------------------------------------------------------------------

struct Guard {
    done: bool,
    id: Uuid,
    w_id: String,
    db: DB,
    username: String,
}

impl Drop for Guard {
    fn drop(&mut self) {
        if !&self.done {
            let id = self.id;
            let w_id = self.w_id.clone();
            let db = self.db.clone();
            let username = self.username.clone();

            tracing::info!("http connection broke, marking job {id} as canceled");
            tokio::spawn(async move {
                let cancel_f = async {
                    let tx = db.begin().await?;
                    let (tx, _) = cancel_job(
                        &username,
                        Some("http connection broke".to_string()),
                        id,
                        &w_id,
                        tx,
                        &db,
                        false,
                        false,
                    )
                    .await?;
                    tx.commit().await?;
                    Ok::<_, anyhow::Error>(())
                };

                if let Err(e) = cancel_f.await {
                    tracing::error!(
                        "Error marking job as canceled after http connection broke: {e}"
                    );
                }
            });
        }
    }
}

lazy_static::lazy_static! {
    pub static ref TIMEOUT_WAIT_RESULT: Arc<RwLock<Option<u64>>> = Arc::new(RwLock::new(
        std::env::var("TIMEOUT_WAIT_RESULT")
            .ok()
            .and_then(|x| x.parse::<u64>().ok())
    ));

    pub static ref QUEUE_LIMIT_WAIT_RESULT: Option<i64> = std::env::var("QUEUE_LIMIT_WAIT_RESULT")
        .ok()
        .and_then(|x| x.parse().ok());

    pub static ref WAIT_RESULT_FAST_POLL_INTERVAL_MS: u64 = std::env::var("WAIT_RESULT_FAST_POLL_INTERVAL_MS")
        .ok()
        .and_then(|x| x.parse().ok())
        .unwrap_or(50);

    pub static ref WAIT_RESULT_FAST_POLL_DURATION_SECS: u16 = std::env::var("WAIT_RESULT_FAST_POLL_DURATION_SECS")
        .ok()
        .and_then(|x| x.parse().ok())
        .unwrap_or(2);

    pub static ref WAIT_RESULT_SLOW_POLL_INTERVAL_MS: u64 = std::env::var("WAIT_RESULT_SLOW_POLL_INTERVAL_MS")
        .ok()
        .and_then(|x| x.parse().ok())
        .unwrap_or(200);
}

#[derive(Deserialize)]
pub struct WindmillCompositeResult {
    #[serde(alias = "wm_status_code")]
    windmill_status_code: Option<u16>,
    #[serde(alias = "wm_content_type")]
    windmill_content_type: Option<String>,
    #[serde(alias = "wm_headers")]
    windmill_headers: Option<HashMap<String, String>>,
    #[serde(alias = "wm_content_transfer_encoding")]
    windmill_content_transfer_encoding: Option<String>,
    result: Option<Box<RawValue>>,
}

const DEADLOCK_CHECK_INTERVAL: std::time::Duration = std::time::Duration::from_secs(5);

pub async fn run_wait_result_internal(
    db: &DB,
    uuid: Uuid,
    w_id: &str,
    node_id_for_empty_return: Option<String>,
    has_failure_module: bool,
    username: &str,
) -> error::Result<(Box<RawValue>, bool)> {
    let mut result = None;
    let mut success = false;
    let timeout = TIMEOUT_WAIT_RESULT.read().await.clone().unwrap_or(600);
    let timeout_ms = if timeout <= 0 {
        2000
    } else {
        (timeout * 1000) as u64
    };

    let mut g = Guard {
        done: false,
        id: uuid,
        w_id: w_id.to_string(),
        db: db.clone(),
        username: username.to_string(),
    };

    let fast_poll_duration = *WAIT_RESULT_FAST_POLL_DURATION_SECS as u64 * 1000;
    let mut accumulated_delay = 0 as u64;
    // Once we observe the early_return node failed with a failure_module configured,
    // its result is final — no need to re-query it on every poll.
    let mut early_return_failed_and_suppressed = false;
    let mut last_deadlock_check = std::time::Instant::now();

    loop {
        if let Some(node_id_for_empty_return) = node_id_for_empty_return
            .as_ref()
            .filter(|_| !early_return_failed_and_suppressed)
        {
            let result_and_success = get_result_and_success_by_id_from_flow(
                &db,
                w_id,
                &uuid,
                node_id_for_empty_return,
                None,
            )
            .await
            .ok();
            if let Some((r, s)) = result_and_success {
                // When the early_return node failed but the flow has a failure_module,
                // the error handler will run and may recover. Skip this result and let
                // the loop fall through to the completed flow result below, which is
                // the failure_module's output.
                if has_failure_module && !s {
                    early_return_failed_and_suppressed = true;
                } else {
                    result = Some(r);
                    success = s;
                }
            }
        }

        if result.is_none() {
            let row = sqlx::query!(
                "
                    SELECT
                        result AS \"result: sqlx::types::Json<Box<RawValue>>\",
                        result_columns,
                        status IN ('success', 'skipped') AS \"success!\"
                    FROM
                        v2_job_completed
                    WHERE
                        id = $1 AND
                        workspace_id = $2
                    ",
                uuid,
                &w_id
            )
            .fetch_optional(db)
            .await?;
            if let Some(mut raw_result) = row {
                format_result(
                    raw_result.result_columns.as_ref(),
                    raw_result.result.as_mut(),
                );
                result = raw_result.result.map(|x| x.0);
                success = raw_result.success;
            }
        }

        if result.is_some() {
            break;
        }

        if last_deadlock_check.elapsed() >= DEADLOCK_CHECK_INTERVAL {
            last_deadlock_check = std::time::Instant::now();
            match windmill_common::tag_deadlock::fail_fast_waiting_parent(db, uuid, None).await {
                Ok(Some(e)) => return Err(e),
                Ok(None) => (),
                Err(e) => tracing::warn!("same-tag deadlock check for job {uuid} failed: {e}"),
            }
        }

        let delay = if accumulated_delay <= fast_poll_duration {
            *WAIT_RESULT_FAST_POLL_INTERVAL_MS
        } else {
            *WAIT_RESULT_SLOW_POLL_INTERVAL_MS
        };
        accumulated_delay += delay;
        if accumulated_delay > timeout_ms {
            break;
        };
        tokio::time::sleep(core::time::Duration::from_millis(delay)).await;
    }

    if let Some(result) = result {
        g.done = true;
        Ok((result, success))
    } else {
        Err(Error::ExecutionErr(format!("timeout after {}s", timeout)))
    }
}

/// Content types a workspace without a paid plan may serve on Windmill Cloud: data, never a
/// document a browser renders as a page (HTML, SVG, XML, PDF, JS, ...).
const PLAIN_CONTENT_TYPES: [&str; 9] = [
    "application/json",
    "application/x-ndjson",
    "text/plain",
    "text/csv",
    "text/calendar",
    "image/png",
    "image/jpeg",
    "image/gif",
    "image/webp",
];

/// `windmill_headers` a workspace without a paid plan may not set on Windmill Cloud. Each turns
/// our domain into something other than a data API: a redirect, a file download, a native login
/// prompt, or a cookie or cleared site data on it. `Content-Type` is checked by value instead:
/// set there it overrides the JSON body's own.
const PAID_ONLY_HEADERS: [&str; 6] = [
    "location",
    "refresh",
    "content-disposition",
    "www-authenticate",
    "set-cookie",
    "clear-site-data",
];

fn content_type_allowed(ct: &str) -> bool {
    // A browser reads a comma-separated Content-Type as a list and uses its last valid type,
    // so `text/plain, text/html` renders as HTML.
    if ct.contains(',') {
        return false;
    }
    let media_type = ct.split(';').next().unwrap_or("").trim();
    PLAIN_CONTENT_TYPES
        .iter()
        .any(|t| t.eq_ignore_ascii_case(media_type))
}

fn content_type_hint(ct: &str) -> String {
    let ct = ct.to_ascii_lowercase();
    if ct.contains(',') {
        "Set a single content type.".to_string()
    } else if ct.contains("svg") {
        "Render the image as image/png instead.".to_string()
    } else {
        format!(
            "Allowed content types are {}.",
            PLAIN_CONTENT_TYPES.join(", ")
        )
    }
}

/// Why serving this composite result would make our domain serve a web page, a redirect or one
/// of [`PAID_ONLY_HEADERS`], which a free cloud workspace may not do, with how to fix it.
/// `None` when it serves data only.
fn paid_plan_refusal(
    status_code: Option<u16>,
    content_type: Option<&str>,
    headers: Option<&HashMap<String, String>>,
) -> Option<String> {
    if let Some(c) = status_code.filter(|c| (300..400).contains(c)) {
        return Some(format!(
            "windmill_status_code {c} is a redirect. Return the URL in the result instead."
        ));
    }
    if let Some(ct) = content_type.filter(|ct| !content_type_allowed(ct)) {
        return Some(format!(
            "windmill_content_type \"{ct}\" is not allowed. {}",
            content_type_hint(ct)
        ));
    }
    for (k, v) in headers.into_iter().flatten() {
        let name = k.trim();
        if name.eq_ignore_ascii_case("content-type") {
            if !content_type_allowed(v) {
                return Some(format!(
                    "windmill_headers \"{k}: {v}\" is not allowed. {}",
                    content_type_hint(v)
                ));
            }
        } else if PAID_ONLY_HEADERS
            .iter()
            .any(|n| n.eq_ignore_ascii_case(name))
        {
            let hint = if ["location", "refresh"]
                .iter()
                .any(|n| n.eq_ignore_ascii_case(name))
            {
                " Return the URL in the result instead."
            } else {
                ""
            };
            return Some(format!("windmill_headers \"{k}\" is not allowed.{hint}"));
        }
    }
    None
}

/// [`result_to_response`] for a response served over HTTP, with the workspace's plan applied.
/// The plan is looked up only for a result that needs it, so a plan lookup failure never
/// holds up an ordinary response. Callers must already have authorized the request for `w_id`
/// and the job that produced `result`.
pub async fn result_to_http_response(
    db: &DB,
    w_id: &str,
    result: Box<RawValue>,
    success: bool,
) -> error::Result<Response> {
    let composite_result = parse_result_object::<WindmillCompositeResult>(result.get());
    let needs_plan = composite_result.as_ref().is_some_and(|c| {
        paid_plan_refusal(
            c.windmill_status_code,
            c.windmill_content_type.as_deref(),
            c.windmill_headers.as_ref(),
        )
        .is_some()
    });
    let rich_responses_allowed =
        !needs_plan || windmill_common::workspaces::paid_features_allowed(db, w_id).await?;
    composite_to_response(composite_result, result, success, rich_responses_allowed)
}

/// Shapes a job result into a response. `rich_responses_allowed: false` refuses a result that
/// [`paid_plan_refusal`] refuses; HTTP callers get it from [`result_to_http_response`].
pub fn result_to_response(
    result: Box<RawValue>,
    success: bool,
    rich_responses_allowed: bool,
) -> error::Result<Response> {
    let composite_result = parse_result_object::<WindmillCompositeResult>(result.get());
    composite_to_response(composite_result, result, success, rich_responses_allowed)
}

fn composite_to_response(
    composite_result: Option<WindmillCompositeResult>,
    result: Box<RawValue>,
    success: bool,
    rich_responses_allowed: bool,
) -> error::Result<Response> {
    match composite_result {
        Some(WindmillCompositeResult {
            windmill_status_code,
            windmill_content_type,
            windmill_headers,
            windmill_content_transfer_encoding,
            result: result_value,
        }) => {
            if !rich_responses_allowed {
                if let Some(reason) = paid_plan_refusal(
                    windmill_status_code,
                    windmill_content_type.as_deref(),
                    windmill_headers.as_ref(),
                ) {
                    return Err(Error::BadRequest(format!(
                        "The job ran, but its response was refused: {reason} Web pages, \
                         redirects and some response headers require a paid plan on Windmill \
                         Cloud: upgrade this workspace in Workspace Settings > Premium plans."
                    )));
                }
            }
            if windmill_content_type.is_none()
                && windmill_status_code.is_none()
                && windmill_headers.is_none()
                && windmill_content_transfer_encoding.is_none()
            {
                return Ok((
                    if success {
                        StatusCode::OK
                    } else {
                        StatusCode::UNPROCESSABLE_ENTITY
                    },
                    Json(result),
                )
                    .into_response());
            }

            let status_code_or_default = windmill_status_code
                .map(|val| match StatusCode::from_u16(val) {
                    Ok(sc) => Ok(sc),
                    Err(_) => Err(Error::ExecutionErr("Invalid status code".to_string())),
                })
                .unwrap_or_else(|| {
                    if !success {
                        Ok(StatusCode::UNPROCESSABLE_ENTITY)
                    } else if result_value.is_some() {
                        Ok(StatusCode::OK)
                    } else {
                        Ok(StatusCode::NO_CONTENT)
                    }
                })?;

            let mut headers = HeaderMap::new();

            // A reverse proxy consumes hop-by-hop headers instead of forwarding them and
            // drops every header named by `Connection`, so a script could use one to strip
            // the sandbox headers this function adds before they reach the browser.
            const HOP_BY_HOP_HEADERS: [&str; 9] = [
                "connection",
                "keep-alive",
                "proxy-authenticate",
                "proxy-authorization",
                "proxy-connection",
                "te",
                "trailer",
                "transfer-encoding",
                "upgrade",
            ];

            if let Some(windmill_headers) = windmill_headers {
                for (k, v) in windmill_headers {
                    let k = HeaderName::from_str(k.as_str()).map_err(|err| {
                        Error::internal_err(format!("Invalid header name {k}: {err}"))
                    })?;
                    if HOP_BY_HOP_HEADERS.contains(&k.as_str()) {
                        return Err(Error::ExecutionErr(format!(
                            "windmill_headers cannot set the hop-by-hop header \"{k}\""
                        )));
                    }
                    let v = HeaderValue::from_str(v.as_str()).map_err(|err| {
                        Error::internal_err(format!("Invalid header value {v}: {err}"))
                    })?;
                    headers.insert(k, v);
                }
            }

            // The script controls the content type and body, and run_wait_result and sync
            // HTTP routes are reachable by top-level GET navigation with the session cookie:
            // sandbox the document into an opaque origin so HTML can never run with the
            // viewer's session. Inserted after `wm_headers` so a script cannot override it.
            headers.insert(
                http::header::X_CONTENT_TYPE_OPTIONS,
                HeaderValue::from_static("nosniff"),
            );
            headers.insert(
                http::header::CONTENT_SECURITY_POLICY,
                HeaderValue::from_static(
                    "sandbox allow-scripts allow-forms allow-popups \
                     allow-popups-to-escape-sandbox allow-downloads allow-modals",
                ),
            );

            if let Some(content_type) = windmill_content_type {
                let serialized_json_result = result_value
                    .map(|val| val.get().to_owned())
                    .unwrap_or_else(String::new);
                let parsed_string =
                    serde_json::from_str::<String>(serialized_json_result.as_str()).ok();
                let result_is_json_string = parsed_string.is_some();
                let serialized_result = parsed_string.unwrap_or(serialized_json_result);
                headers.insert(
                    http::header::CONTENT_TYPE,
                    HeaderValue::from_str(content_type.as_str()).map_err(|err| {
                        Error::internal_err(format!("Invalid content type {content_type}: {err}"))
                    })?,
                );
                // Invalid base64 is a hard error, never a silent fallback to the encoded text.
                match windmill_content_transfer_encoding.as_deref() {
                    Some("base64") => {
                        // Only a JSON string carries base64; a number/bool/null/array/object
                        // must not have its raw JSON text decoded into arbitrary bytes.
                        if !result_is_json_string {
                            return Err(Error::ExecutionErr(
                                "windmill_content_transfer_encoding \"base64\" requires result \
                                 to be a base64-encoded string"
                                    .to_string(),
                            ));
                        }
                        let decoded = base64::engine::general_purpose::STANDARD
                            .decode(serialized_result.as_bytes())
                            .map_err(|err| {
                                Error::ExecutionErr(format!(
                                    "windmill_content_transfer_encoding is \"base64\" but the \
                                     result is not valid base64: {err}"
                                ))
                            })?;
                        return Ok((status_code_or_default, headers, decoded).into_response());
                    }
                    Some(other) => {
                        return Err(Error::ExecutionErr(format!(
                            "Unsupported windmill_content_transfer_encoding \"{other}\" \
                             (only \"base64\" is supported)"
                        )));
                    }
                    None => {}
                }
                return Ok((status_code_or_default, headers, serialized_result).into_response());
            }
            if windmill_content_transfer_encoding.is_some() {
                return Err(Error::ExecutionErr(
                    "windmill_content_transfer_encoding requires windmill_content_type to be set"
                        .to_string(),
                ));
            }
            if let Some(result_value) = result_value {
                return Ok((status_code_or_default, headers, Json(result_value)).into_response());
            } else {
                Ok((status_code_or_default, headers).into_response())
            }
        }
        _ => Ok((
            if success {
                StatusCode::OK
            } else {
                StatusCode::UNPROCESSABLE_ENTITY
            },
            Json(result),
        )
            .into_response()),
    }
}

pub async fn run_wait_result(
    db: &DB,
    uuid: Uuid,
    w_id: &str,
    node_id_for_empty_return: Option<String>,
    has_failure_module: bool,
    username: &str,
) -> error::Result<Response> {
    let (result, success) = run_wait_result_internal(
        db,
        uuid,
        w_id,
        node_id_for_empty_return,
        has_failure_module,
        username,
    )
    .await?;

    result_to_http_response(db, w_id, result, success).await
}

// ---------------------------------------------------------------------------
// Delete job metadata
// ---------------------------------------------------------------------------

pub async fn delete_job_metadata_after_use(db: &DB, job_uuid: Uuid) -> Result<(), Error> {
    sqlx::query!(
        "UPDATE v2_job SET args = '{}'::jsonb WHERE id = $1",
        job_uuid,
    )
    .execute(db)
    .await?;
    sqlx::query!(
        "UPDATE v2_job_completed SET result = '{}'::jsonb WHERE id = $1",
        job_uuid,
    )
    .execute(db)
    .await?;
    sqlx::query!(
        "UPDATE job_logs SET logs = '##DELETED##' WHERE job_id = $1",
        job_uuid,
    )
    .execute(db)
    .await?;
    Ok(())
}

pub use windmill_common::jobs::resolve_delete_after_secs;
pub use windmill_common::jobs::schedule_job_deletion;

/// Handle deletion or scheduling for a completed job.
pub async fn handle_delete_after_completion(
    db: &DB,
    job_uuid: Uuid,
    w_id: &str,
    delete_after_use: Option<bool>,
    delete_after_secs: Option<i32>,
) -> Result<(), Error> {
    match resolve_delete_after_secs(delete_after_use, delete_after_secs) {
        Some(0) => delete_job_metadata_after_use(db, job_uuid).await?,
        Some(secs) => schedule_job_deletion(db, job_uuid, w_id, secs).await?,
        None => {}
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Queue limit check
// ---------------------------------------------------------------------------

pub async fn check_queue_too_long(db: &DB, queue_limit: Option<i64>) -> error::Result<()> {
    if let Some(limit) = queue_limit {
        let count = sqlx::query_scalar!(
                "SELECT COUNT(*) FROM v2_job_queue q WHERE q.canceled_by IS NULL AND (q.scheduled_for <= now()
            OR (q.suspend_until IS NOT NULL
                AND (q.suspend <= 0 OR q.suspend_until <= now())))",
            )
            .fetch_one(db)
            .await?
            .unwrap_or(0);

        if count > queue_limit.unwrap() {
            return Err(Error::internal_err(format!(
                "Number of queued job is too high: {count} > {limit}"
            )));
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Flow run helpers
// ---------------------------------------------------------------------------

/// Record the run's memory id, and make the run the one turn that holds it: a run started with a
/// memory id a still-queued run holds is refused with a 409, so two turns never write the same
/// memory over each other. A holder whose agent parked hands the turn over instead. For a chat flow, call it after `handle_chat_conversation_messages`,
/// whose refusal names the running turn the way the chat follows it.
pub async fn set_flow_memory_id(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    w_id: &str,
    job_id: Uuid,
    memory_id: Uuid,
) -> error::Result<()> {
    if let Some(refused) = claim_memory_turn(tx, w_id, memory_id, job_id).await? {
        let error = if refused.parked {
            "another run with this memory_id is waiting, but has steps after its AI agent, so it \
             cannot hand its conversation over. Wait for it, or pass `take_over=true` to stop it \
             and run this one instead."
        } else {
            "another run with this memory_id is still running. Wait for it, or pass \
             `take_over=true` to stop it and run this one instead."
        };
        return Err(Error::Generic(
            StatusCode::CONFLICT,
            serde_json::json!({ "error": error, "running_turn": { "job_id": refused.holder } })
                .to_string(),
        ));
    }
    sqlx::query!(
        "UPDATE v2_job_status
         SET flow_status = jsonb_set(
             flow_status,
             '{memory_id}',
             to_jsonb($2::uuid)
         )
         WHERE id = $1",
        job_id,
        memory_id
    )
    .execute(&mut **tx)
    .await?;
    Ok(())
}

/// A claim refused: the queued run that holds the memory id, and whether its agent is parked
/// where the run cannot hand its conversation over.
struct RefusedClaim {
    holder: Uuid,
    parked: bool,
}

/// Make `job_id` the holder of the memory id, or return the queued run that holds it and cannot
/// hand it over.
///
/// Lock, then look, in separate statements: under read committed, a statement that waited on a
/// row lock still evaluates its subqueries with the snapshot it started with, so a single upsert
/// checking the queue would miss the holder that committed while it waited.
async fn claim_memory_turn(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    w_id: &str,
    memory_id: Uuid,
    job_id: Uuid,
) -> error::Result<Option<RefusedClaim>> {
    // A claim the monitor deletes while this waits on it is gone, not held: insert again.
    for _ in 0..3 {
        let inserted = sqlx::query_scalar!(
            "INSERT INTO ai_memory_turn (workspace_id, memory_id, job_id) VALUES ($1, $2, $3)
             ON CONFLICT (workspace_id, memory_id) DO NOTHING RETURNING job_id",
            w_id,
            memory_id,
            job_id
        )
        .fetch_optional(&mut **tx)
        .await?;
        if inserted.is_some() {
            return Ok(None);
        }
        let claim = sqlx::query!(
            "SELECT job_id, handed_jobs FROM ai_memory_turn
             WHERE workspace_id = $1 AND memory_id = $2 FOR UPDATE",
            w_id,
            memory_id
        )
        .fetch_optional(&mut **tx)
        .await?;
        let Some((holder, unadopted)) = claim.map(|c| (c.job_id, c.handed_jobs)) else {
            continue;
        };
        let queued = sqlx::query_scalar!(
            r#"SELECT EXISTS (SELECT 1 FROM v2_job_queue WHERE id = $1) AS "queued!""#,
            holder
        )
        .fetch_one(&mut **tx)
        .await?;
        let handed_jobs = if queued {
            match hand_over_parked_turn(tx, holder).await? {
                Some(jobs) => Some(jobs),
                None => {
                    let parked = sqlx::query_scalar!(
                        r#"SELECT EXISTS (SELECT 1 FROM ai_agent_checkpoint c
                             JOIN v2_job_queue q ON q.id = c.job_id JOIN v2_job j ON j.id = c.job_id
                             WHERE (j.parent_job = $1 OR j.root_job = $1)
                               AND q.suspend > 0 AND q.suspend_until IS NOT NULL) AS "parked!""#,
                        holder
                    )
                    .fetch_one(&mut **tx)
                    .await?;
                    return Ok(Some(RefusedClaim { holder, parked }));
                }
            }
        } else {
            // Jobs handed to the ended run and never adopted: cancelled, as the monitor does
            // for a claim it deletes, rather than dropped with the row.
            if let Some(unadopted) = &unadopted {
                windmill_common::flow_conversations::cancel_unadopted_handed_jobs(
                    &mut **tx, unadopted,
                )
                .await?;
            }
            None
        };
        sqlx::query!(
            "UPDATE ai_memory_turn SET job_id = $3, handed_jobs = $4
             WHERE workspace_id = $1 AND memory_id = $2",
            w_id,
            memory_id,
            job_id,
            handed_jobs
        )
        .execute(&mut **tx)
        .await?;
        return Ok(None);
    }
    Err(Error::internal_err(format!(
        "Could not claim memory id {memory_id}: its claim kept being released"
    )))
}

/// A run whose agent parked has given its answer or waits on a person, so a new turn continues
/// the conversation rather than being refused. The parked agent is woken to end with what it has,
/// any open approval or question dropped, and its background jobs are returned by flow step id
/// for the new run's agent to adopt. `None` when there is no such agent.
///
/// Only an agent that is the run's last top-level step, where the run is at: after it the run
/// ends, so nothing of it can write the memory or the chat beside the new turn. A step after it,
/// or one in a parallel branch, would. `refuse_running_turn` holds the same condition.
///
/// Zeroing `suspend` under the row lock is what keeps the monitor's wake and an answer from
/// resuming the old turn as well: both only act on a row still parked.
async fn hand_over_parked_turn(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    holder: Uuid,
) -> error::Result<Option<serde_json::Value>> {
    let parked = sqlx::query!(
        r#"UPDATE v2_job_queue q SET suspend = 0
         FROM ai_agent_checkpoint c, v2_job j, v2_job_status s
         WHERE c.job_id = q.id AND j.id = q.id AND j.parent_job = $1 AND s.id = $1
           AND (s.flow_status->>'step')::int = jsonb_array_length(s.flow_status->'modules') - 1
           AND s.flow_status->'modules'->-1->>'job' = q.id::text
           AND q.suspend > 0 AND q.suspend_until IS NOT NULL
         RETURNING q.id, j.flow_step_id, c.checkpoint->'background' AS "background""#,
        holder
    )
    .fetch_all(&mut **tx)
    .await?;
    if parked.is_empty() {
        return Ok(None);
    }
    let ids: Vec<Uuid> = parked.iter().map(|p| p.id).collect();
    sqlx::query!(
        "UPDATE ai_agent_checkpoint
         SET checkpoint = jsonb_set(checkpoint, '{handed_over}', 'true'), waiting_on = '{}'
         WHERE job_id = ANY($1)",
        &ids
    )
    .execute(&mut **tx)
    .await?;
    let jobs = parked
        .into_iter()
        .filter_map(|p| Some((p.flow_step_id?, p.background?)))
        .collect::<serde_json::Map<_, _>>();
    Ok(Some(serde_json::Value::Object(jobs)))
}

/// How long `take_over_memory_turn` waits for the stopped run to leave the queue: an agent step's
/// cancel grace period, plus the time its worker takes to notice the cancel.
const TAKE_OVER_WAIT: std::time::Duration = std::time::Duration::from_secs(40);

/// With `take_over`, stop the run that holds the memory id so this one can claim it: cancel it,
/// then wait for it to leave the queue, which its agents spend saving what they have to memory.
/// Only who started that run, or an admin, can stop it, and a restricted token only with an
/// unconfined `jobs:cancel` grant: the memory id is not confined to the flow being run.
pub async fn take_over_memory_turn(
    db: &DB,
    authed: &ApiAuthed,
    w_id: &str,
    flow_path: &str,
    run_query: &RunJobQuery,
) -> error::Result<()> {
    if !run_query.take_over.unwrap_or(false) {
        return Ok(());
    }
    let Some(memory_id) = run_query.memory_key(w_id, flow_path) else {
        return Err(Error::BadRequest("take_over needs a memory_id".to_string()));
    };
    let scopes = authed.scopes.as_deref();
    if scopes.is_some()
        && !(windmill_api_auth::scopes::has_job_cancel_grant(scopes)
            && windmill_api_auth::scopes::job_cancel_path_confinement(scopes).is_none())
    {
        return Err(Error::NotAuthorized(
            "take_over needs a token that can cancel any job (`jobs:cancel`)".to_string(),
        ));
    }
    let holder = sqlx::query!(
        "SELECT t.job_id, j.created_by, j.tag FROM ai_memory_turn t
         JOIN v2_job_queue q ON q.id = t.job_id
         JOIN v2_job j ON j.id = t.job_id
         WHERE t.workspace_id = $1 AND t.memory_id = $2",
        w_id,
        memory_id
    )
    .fetch_optional(db)
    .await?;
    let Some((job_id, created_by, tag)) = holder.map(|h| (h.job_id, h.created_by, h.tag)) else {
        return Ok(());
    };
    // A token confined to tags reads, and so cancels, only jobs on them.
    if get_scope_tags(authed).is_some_and(|tags| !tags.contains(&tag.as_str())) {
        return Err(Error::NotAuthorized(format!(
            "the running turn is on tag {tag}, which this token cannot reach"
        )));
    }
    if created_by != authed.username && !authed.is_admin {
        return Err(Error::NotAuthorized(
            "only who started the running turn, or an admin, can take it over".to_string(),
        ));
    }
    let (tx, _) = windmill_queue::cancel_job(
        &authed.username,
        Some("taken over by a new run".to_string()),
        job_id,
        w_id,
        db.begin().await?,
        db,
        false,
        false,
    )
    .await?;
    tx.commit().await?;
    windmill_audit::audit_oss::audit_log(
        db,
        authed,
        "jobs.cancel",
        ActionKind::Delete,
        w_id,
        Some(&job_id.to_string()),
        None,
    )
    .await?;

    let deadline = std::time::Instant::now() + TAKE_OVER_WAIT;
    loop {
        let queued = sqlx::query_scalar!(
            r#"SELECT EXISTS (SELECT 1 FROM v2_job_queue WHERE id = $1) AS "queued!""#,
            job_id
        )
        .fetch_one(db)
        .await?;
        if !queued {
            return Ok(());
        }
        if std::time::Instant::now() > deadline {
            return Err(Error::Generic(
                StatusCode::CONFLICT,
                serde_json::json!({
                    "error": "the running turn was cancelled but has not stopped yet; retry shortly",
                    "running_turn": { "job_id": job_id },
                })
                .to_string(),
            ));
        }
        tokio::time::sleep(std::time::Duration::from_millis(250)).await;
    }
}

pub async fn handle_chat_conversation_messages(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    authed: &ApiAuthed,
    w_id: &str,
    flow_path: &str,
    run_query: &RunJobQuery,
    user_message_raw: Option<&Box<serde_json::value::RawValue>>,
    job_id: Uuid,
    is_test: bool,
    // The run's args, for the files the message carried.
    args: &HashMap<String, Box<serde_json::value::RawValue>>,
) -> error::Result<()> {
    file_chat_turn(
        tx,
        &authed.username,
        authed.is_admin,
        w_id,
        flow_path,
        run_query,
        user_message_raw,
        job_id,
        is_test,
        args,
    )
    .await
}

/// [`handle_chat_conversation_messages`] for a conversation owned by `owner`, which need not be a
/// user: an anonymous app visitor's is owned by `ANONYMOUS_CONVERSATION_OWNER`.
pub async fn file_chat_turn(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    owner: &str,
    is_admin: bool,
    w_id: &str,
    flow_path: &str,
    run_query: &RunJobQuery,
    user_message_raw: Option<&Box<serde_json::value::RawValue>>,
    job_id: Uuid,
    is_test: bool,
    args: &HashMap<String, Box<serde_json::value::RawValue>>,
) -> error::Result<()> {
    // Names the query parameter rather than the field: it is not a flow argument, and
    // supplying it as one is the first thing tried on reading `memory_id is required`.
    let memory_id = run_query.memory_key(w_id, flow_path).ok_or_else(|| {
        windmill_common::error::Error::BadRequest(
            "memory_id is required for chat-enabled flows. Pass it as the `memory_id` query \
             parameter, not as a flow argument: it names the conversation the turn belongs to, \
             so a fresh UUID starts one and reusing a UUID continues it."
                .to_string(),
        )
    })?;

    let user_message_raw = user_message_raw.ok_or_else(|| {
        windmill_common::error::Error::BadRequest(
            "user_message argument is required for chat-enabled flows".to_string(),
        )
    })?;

    let user_message: String = serde_json::from_str(user_message_raw.get()).map_err(|e| {
        windmill_common::error::Error::BadRequest(format!(
            "Failed to deserialize user_message: {}",
            e
        ))
    })?;

    windmill_common::flow_conversations::get_or_create_conversation_with_id(
        tx,
        w_id,
        flow_path,
        owner,
        is_admin,
        &user_message,
        memory_id,
        is_test,
    )
    .await?;

    // The run this message started. The row keeps the files the message carried as
    // references; its args are the only record of every other flow input, and nothing
    // written later points at them: an assistant row holds the AI agent step's job.
    add_message_to_conversation_tx(
        tx,
        memory_id,
        Some(job_id),
        job_id,
        &user_message,
        MessageType::User,
        None,
        true,
        Some(&MessageExtras { attachments: message_attachments(args), ..Default::default() }),
    )
    .await?;

    Ok(())
}

pub async fn run_flow<'c>(
    authed: &ApiAuthed,
    db: &DB,
    tx_o: Option<sqlx::Transaction<'c, sqlx::Postgres>>,
    user_db: UserDB,
    w_id: &str,
    flow_path: &str,
    flow_version_info: FlowVersionInfo,
    run_query: RunJobQuery,
    args: PushArgsOwned,
    trigger: Option<TriggerMetadata>,
) -> error::Result<(
    Uuid,
    Option<String>,
    bool,
    Option<sqlx::Transaction<'c, sqlx::Postgres>>,
)> {
    let mut run_query = run_query;
    drop_unclaimable_run_lineage(db, w_id, &mut run_query, authed).await?;
    take_over_memory_turn(db, authed, w_id, flow_path, &run_query).await?;
    let on_behalf_of = flow_version_info.on_behalf_of(w_id, &db).await?;
    let args = caller_run_args(
        db,
        &user_db,
        authed,
        w_id,
        on_behalf_of.as_ref().filter(|_| tx_o.is_none()),
        Some(RunSchema::Flow(flow_version_info.version)),
        &mut run_query,
        args,
    )
    .await?;
    let FlowVersionInfo {
        version,
        tag,
        dedicated_worker,
        has_preprocessor,
        has_failure_module,
        chat_input_enabled,
        early_return,
        labels,
        job_token_scopes,
        ..
    } = flow_version_info;

    let flow_tag = tag;
    let tag = run_query.tag.clone().or(flow_tag.clone());
    let push_args = PushArgs { args: &args.args, extra: args.extra };
    let apply_preprocessor =
        !run_query.skip_preprocessor.unwrap_or(false) && has_preprocessor.unwrap_or(false);

    if !apply_preprocessor || run_query.tag.is_some() {
        check_tag_available_for_workspace(&db, &w_id, &tag, &push_args, &authed).await?;
    }
    // `push` drops the tag of a flow whose preprocessor runs, and the worker then puts the flow on
    // its own tag filled in from the preprocessor's output, after this caller's identity is gone.
    // So that tag is the one to check, and an `$args[...]` in it is judged as written.
    if apply_preprocessor {
        if flow_tag.as_deref().is_some_and(tag_reads_args) {
            check_tag_as_written_available_for_workspace(&db, &w_id, &flow_tag, &authed).await?;
        } else {
            check_tag_available_for_workspace(&db, &w_id, &flow_tag, &push_args, &authed).await?;
        }
    }
    let scheduled_for = run_query.get_scheduled_for(&db).await?;

    let return_tx = tx_o.is_some();

    let (email, permissioned_as, push_authed, tx) = if let Some(tx) = tx_o {
        (
            &authed.email,
            username_to_permissioned_as(&authed.username),
            Some(authed.clone().into()),
            PushIsolationLevel::Transaction(tx),
        )
    } else if let Some(obo) = on_behalf_of.as_ref() {
        (
            &obo.email,
            obo.permissioned_as.clone(),
            authed.mcp_client.is_some().then(|| authed.clone().into()),
            PushIsolationLevel::IsolatedRoot(db.clone()),
        )
    } else {
        (
            &authed.email,
            username_to_permissioned_as(&authed.username),
            Some(authed.clone().into()),
            PushIsolationLevel::Isolated(user_db.clone(), authed.clone().into()),
        )
    };

    let end_user_email = run_end_user_email(db, w_id, authed, trigger.as_ref()).await?;
    let scope_ceiling = windmill_api_auth::caller_scope_ceiling(db, authed).await?;
    let (uuid, mut tx) = push(
        &db,
        tx,
        &w_id,
        JobPayload::Flow {
            path: flow_path.to_string(),
            dedicated_worker,
            version,
            apply_preprocessor,
            labels,
            job_token_scopes,
        },
        push_args,
        authed.display_username(),
        email,
        permissioned_as,
        authed.token_prefix.as_deref(),
        authed.username_override.as_deref(),
        scheduled_for,
        None,
        run_query.parent_job,
        None,
        run_query.root_job,
        run_query.job_id,
        false,
        false,
        None,
        !run_query.invisible_to_owner.unwrap_or(false),
        tag,
        None,
        None,
        None,
        push_authed.as_ref(),
        false,
        end_user_email,
        authed.trigger_or_fallback(trigger),
        run_query.suspended_mode,
        scope_ceiling.as_ref(),
    )
    .await?;

    // Handle conversation messages for chat-enabled flows
    if chat_input_enabled.unwrap_or(false) {
        handle_chat_conversation_messages(
            &mut tx,
            &authed,
            &w_id,
            &flow_path.to_string(),
            &run_query,
            args.args.get("user_message"),
            uuid,
            false,
            &args.args,
        )
        .await?;
    }

    // Set memory_id if provided (for agent memory)
    if let Some(memory_id) = run_query.memory_key(w_id, flow_path) {
        set_flow_memory_id(&mut tx, w_id, uuid, memory_id).await?;
    }

    // If we were given a transaction, return it; otherwise commit it
    if return_tx {
        Ok((
            uuid,
            early_return,
            has_failure_module.unwrap_or(false),
            Some(tx),
        ))
    } else {
        tx.commit().await?;
        Ok((
            uuid,
            early_return,
            has_failure_module.unwrap_or(false),
            None,
        ))
    }
}

pub async fn run_flow_and_wait_result(
    authed: &ApiAuthed,
    db: &DB,
    user_db: UserDB,
    w_id: &str,
    flow_path: &str,
    flow_version_info: FlowVersionInfo,
    run_query: RunJobQuery,
    args: PushArgsOwned,
    trigger: Option<TriggerMetadata>,
) -> error::Result<(Box<RawValue>, bool)> {
    let (uuid, early_return, has_failure_module, _) = run_flow(
        authed,
        db,
        None,
        user_db,
        w_id,
        flow_path,
        flow_version_info,
        run_query,
        args,
        trigger,
    )
    .await?;

    run_wait_result_internal(
        &db,
        uuid,
        w_id,
        early_return,
        has_failure_module,
        &authed.username,
    )
    .await
}

// ---------------------------------------------------------------------------
// Push job by path
// ---------------------------------------------------------------------------

pub async fn push_flow_job_by_path_into_queue<'c>(
    authed: ApiAuthed,
    db: DB,
    tx_o: Option<sqlx::Transaction<'c, sqlx::Postgres>>,
    user_db: UserDB,
    w_id: String,
    flow: &RunnableRef,
    run_query: RunJobQuery,
    args: PushArgsOwned,
    trigger: Option<TriggerMetadata>,
) -> error::Result<(
    Uuid,
    Option<String>,
    bool,
    Option<sqlx::Transaction<'c, sqlx::Postgres>>,
)> {
    #[cfg(feature = "enterprise")]
    check_license_key_valid().await?;

    let flow_path = flow.path();
    check_scopes(&authed, || format!("jobs:run:flows:{flow_path}"))?;

    let userdb_authed = UserDbWithAuthed { db: user_db.clone(), authed: &authed.to_authed_ref() };

    let flow_version_info =
        get_latest_flow_version_info_for_path(Some(userdb_authed), &db, &w_id, &flow_path, true)
            .await?;

    run_flow(
        &authed,
        &db,
        tx_o,
        user_db,
        &w_id,
        flow_path,
        flow_version_info,
        run_query,
        args,
        trigger,
    )
    .await
}

pub async fn push_script_job_by_path_into_queue<'c>(
    authed: ApiAuthed,
    chosen_by: ChosenBy,
    db: DB,
    tx_o: Option<sqlx::Transaction<'c, sqlx::Postgres>>,
    user_db: UserDB,
    w_id: String,
    script: &RunnableRef,
    run_query: RunJobQuery,
    args: PushArgsOwned,
    trigger: Option<TriggerMetadata>,
) -> error::Result<(
    Uuid,
    Option<i32>,
    Option<sqlx::Transaction<'c, sqlx::Postgres>>,
)> {
    #[cfg(feature = "enterprise")]
    check_license_key_valid().await?;

    let script_path = script.path();
    check_scopes(&authed, || format!("jobs:run:scripts:{script_path}"))?;
    let mut run_query = run_query;
    drop_unclaimable_run_lineage(&db, &w_id, &mut run_query, &authed).await?;

    let userdb_authed = UserDbWithAuthed { db: user_db.clone(), authed: &authed.to_authed_ref() };
    let (job_payload, tag, delete_after_use, delete_after_secs, timeout, on_behalf_of) =
        script_path_to_payload(
            script,
            chosen_by.origin(authed.to_authed_ref()),
            Some(userdb_authed),
            db.clone(),
            &w_id,
            run_query.skip_preprocessor,
        )
        .await?;
    let resolved_delete_secs = resolve_delete_after_secs(delete_after_use, delete_after_secs);
    let scheduled_for = run_query.get_scheduled_for(&db).await?;

    let schema = RunSchema::of(&job_payload);
    let args = caller_run_args(
        &db,
        &user_db,
        &authed,
        &w_id,
        on_behalf_of.as_ref().filter(|_| tx_o.is_none()),
        schema.clone(),
        &mut run_query,
        args,
    )
    .await?;
    let tag = run_query.tag.clone().or(tag);
    let push_args = PushArgs { args: &args.args, extra: args.extra };
    check_tag_available_for_workspace(&db, &w_id, &tag, &push_args, &authed).await?;
    let job_payload = with_run_retry(&run_query, job_payload, &push_args, &tag)?;

    let return_tx = tx_o.is_some();
    let dynamic_select_extra_scopes = if run_query.dynamic_select {
        let picked = picked_resources(&db, &w_id, schema.as_ref(), &args.args).await?;
        Some(windmill_common::scopes::confined_extra_scopes(
            Some(script_path),
            picked.resources,
            picked.variables,
        ))
    } else {
        None
    };

    let (email, permissioned_as, push_authed, tx) = if let Some(tx) = tx_o {
        (
            authed.email.as_str(),
            username_to_permissioned_as(&authed.username),
            Some(job_authed(
                &authed,
                run_query.dynamic_select,
                dynamic_select_extra_scopes.clone(),
            )),
            PushIsolationLevel::Transaction(tx),
        )
    } else if let Some(on_behalf_of) = on_behalf_of.as_ref() {
        (
            on_behalf_of.email.as_str(),
            on_behalf_of.permissioned_as.clone(),
            authed.mcp_client.is_some().then(|| authed.clone().into()),
            PushIsolationLevel::IsolatedRoot(db.clone()),
        )
    } else {
        (
            authed.email.as_str(),
            username_to_permissioned_as(&authed.username),
            Some(job_authed(
                &authed,
                run_query.dynamic_select,
                dynamic_select_extra_scopes.clone(),
            )),
            PushIsolationLevel::Isolated(user_db, authed.clone().into()),
        )
    };

    let end_user_email = run_end_user_email(&db, &w_id, &authed, trigger.as_ref()).await?;
    let scope_ceiling = windmill_api_auth::caller_scope_ceiling(&db, &authed).await?;
    let (uuid, tx) = push(
        &db,
        tx,
        &w_id,
        job_payload,
        push_args,
        authed.display_username(),
        email,
        permissioned_as,
        authed.token_prefix.as_deref(),
        authed.username_override.as_deref(),
        scheduled_for,
        None,
        run_query.parent_job,
        None,
        run_query.root_job,
        run_query.job_id,
        false,
        false,
        None,
        !run_query.invisible_to_owner.unwrap_or(false),
        tag,
        timeout,
        None,
        // If the job has a parent job, set priority to 2 as it may be ran synchronously and block a current worker until being executed. Flow steps have a priority of 1 so this is higher.
        if run_query.parent_job.is_some() || run_query.root_job.is_some() {
            Some(2)
        } else {
            None
        },
        push_authed.as_ref(),
        false,
        end_user_email,
        authed.trigger_or_fallback(trigger),
        run_query.suspended_mode,
        scope_ceiling.as_ref(),
    )
    .await?;

    // If we were given a transaction, return it; otherwise commit it
    if return_tx {
        Ok((uuid, resolved_delete_secs, Some(tx)))
    } else {
        tx.commit().await?;
        Ok((uuid, resolved_delete_secs, None))
    }
}

#[cfg(test)]
mod result_to_response_tests {
    use super::*;

    fn raw(json: &str) -> Box<RawValue> {
        serde_json::from_str(json).expect("valid json")
    }

    async fn body_bytes(resp: Response) -> Vec<u8> {
        axum::body::to_bytes(resp.into_body(), usize::MAX)
            .await
            .expect("read body")
            .to_vec()
    }

    #[tokio::test]
    async fn base64_result_is_decoded_to_raw_bytes() {
        // 0x00 0x01 0x02 0xFF is not valid UTF-8, so it can only survive as bytes.
        let bytes = vec![0u8, 1, 2, 255];
        let b64 = base64::engine::general_purpose::STANDARD.encode(&bytes);
        let resp = result_to_response(
            raw(&format!(
                r#"{{"wm_content_type":"application/pdf","wm_content_transfer_encoding":"base64","result":"{b64}"}}"#
            )),
            true,
            true,
        )
        .expect("response");

        assert_eq!(resp.status(), StatusCode::OK);
        assert_eq!(
            resp.headers().get(http::header::CONTENT_TYPE).unwrap(),
            "application/pdf"
        );
        assert_eq!(body_bytes(resp).await, bytes);
    }

    #[tokio::test]
    async fn invalid_base64_is_a_hard_error() {
        let res = result_to_response(
            raw(
                r#"{"wm_content_type":"application/pdf","wm_content_transfer_encoding":"base64","result":"not valid base64!!"}"#,
            ),
            true,
            true,
        );
        assert!(res.is_err(), "invalid base64 must not silently fall back");
    }

    #[tokio::test]
    async fn base64_mode_rejects_non_string_results() {
        // A number/bool whose raw JSON text happens to be valid base64 (right length,
        // base64 alphabet) must not be decoded into bytes — it must be a hard error.
        for result in ["12345678", "true", "null", "[1,2,3]"] {
            let res = result_to_response(
                raw(&format!(
                    r#"{{"wm_content_type":"application/octet-stream","wm_content_transfer_encoding":"base64","result":{result}}}"#
                )),
                true,
                true,
            );
            assert!(
                res.is_err(),
                "base64 mode must reject non-string result: {result}"
            );
        }
    }

    #[tokio::test]
    async fn unsupported_transfer_encoding_is_rejected() {
        let res = result_to_response(
            raw(
                r#"{"wm_content_type":"text/plain","wm_content_transfer_encoding":"gzip","result":"x"}"#,
            ),
            true,
            true,
        );
        assert!(res.is_err());
    }

    #[tokio::test]
    async fn transfer_encoding_without_content_type_is_rejected() {
        let res = result_to_response(
            raw(r#"{"wm_content_transfer_encoding":"base64","result":"aGk="}"#),
            true,
            true,
        );
        assert!(res.is_err());
    }

    #[tokio::test]
    async fn string_result_is_still_served_verbatim() {
        // Regression: without a transfer encoding, a string result is sent as-is
        // (quotes stripped), not base64-decoded.
        let resp = result_to_response(
            raw(r#"{"wm_content_type":"text/html","result":"<h1>hi</h1>"}"#),
            true,
            true,
        )
        .expect("response");

        assert_eq!(
            resp.headers().get(http::header::CONTENT_TYPE).unwrap(),
            "text/html"
        );
        assert_sandboxed(resp.headers());
        assert_eq!(body_bytes(resp).await, b"<h1>hi</h1>");
    }

    fn assert_sandboxed(headers: &HeaderMap) {
        assert_eq!(
            headers.get(http::header::X_CONTENT_TYPE_OPTIONS).unwrap(),
            "nosniff"
        );
        let csp = headers
            .get(http::header::CONTENT_SECURITY_POLICY)
            .expect("content-security-policy")
            .to_str()
            .unwrap();
        assert!(csp.starts_with("sandbox "), "csp: {csp}");
        assert!(!csp.contains("allow-same-origin"), "csp: {csp}");
    }

    #[tokio::test]
    async fn custom_headers_cannot_override_sandbox() {
        // wm_headers is script-controlled: a content-type set there replaces the JSON
        // one even without wm_content_type, and the sandbox headers must survive an
        // attempt to override them.
        let resp = result_to_response(
            raw(
                r#"{"wm_headers":{"content-type":"text/html","content-security-policy":"default-src *","x-content-type-options":"none"},"result":"<h1>hi</h1>"}"#,
            ),
            true,
            true,
        )
        .expect("response");

        assert_eq!(
            resp.headers().get(http::header::CONTENT_TYPE).unwrap(),
            "text/html"
        );
        assert_sandboxed(resp.headers());
    }

    #[tokio::test]
    async fn hop_by_hop_custom_headers_are_rejected() {
        // A proxy drops every header named by `Connection`, which would strip the
        // sandbox headers on the way to the browser.
        for name in ["connection", "Connection", "transfer-encoding", "upgrade"] {
            let res = result_to_response(
                raw(&format!(
                    r#"{{"wm_content_type":"text/html","wm_headers":{{"{name}":"content-security-policy, x-content-type-options"}},"result":"<h1>hi</h1>"}}"#
                )),
                true,
                true,
            );
            assert!(res.is_err(), "hop-by-hop header must be rejected: {name}");
        }
    }

    #[tokio::test]
    async fn array_result_is_not_a_composite_response() {
        let json = r#"[201,"text/html",null,null,"<h1>hi</h1>"]"#;
        let resp = result_to_response(raw(json), true, true).expect("response");

        assert_eq!(resp.status(), StatusCode::OK);
        assert_eq!(body_bytes(resp).await, json.as_bytes());
    }

    #[tokio::test]
    async fn pages_and_redirects_need_a_paid_plan() {
        let refused = [
            r#"{"wm_content_type":"text/html","result":"<h1>hi</h1>"}"#,
            r#"{"wm_content_type":"TEXT/HTML; charset=utf-8","result":"<h1>hi</h1>"}"#,
            r#"{"wm_content_type":"image/svg+xml","result":"<svg/>"}"#,
            r#"{"wm_content_type":"application/pdf","result":"x"}"#,
            r#"{"wm_status_code":302,"result":null}"#,
            r#"{"wm_status_code":308,"result":null}"#,
            r#"{"wm_headers":{"Location":"https://example.com"},"result":null}"#,
            r#"{"wm_headers":{"refresh":"0;url=https://example.com"},"result":null}"#,
            r#"{"wm_headers":{"Content-Type":"text/html"},"result":"<h1>hi</h1>"}"#,
            r#"{"wm_content_type":"text/plain","wm_headers":{"Content-Disposition":"attachment; filename=\"x.exe\""},"result":"x"}"#,
            r#"{"wm_status_code":401,"wm_headers":{"WWW-Authenticate":"Basic realm=\"login\""}}"#,
            r#"{"wm_content_type":"text/plain; charset=utf-8, text/html","result":"<h1>hi</h1>"}"#,
            r#"{"wm_headers":{"set-cookie":"token=x; Path=/"},"result":{"a":1}}"#,
            r#"{"wm_headers":{"content-type":"image/svg+xml"},"result":"<svg/>"}"#,
            r#"{"wm_headers":{"Clear-Site-Data":"\"cookies\""},"result":{"a":1}}"#,
        ];
        for json in refused {
            let res = result_to_response(raw(json), true, false);
            assert!(
                matches!(res, Err(Error::BadRequest(_))),
                "must be refused: {json}"
            );
            assert!(
                result_to_response(raw(json), true, true).is_ok(),
                "paid: {json}"
            );
        }

        let allowed = [
            r#"{"a":1}"#,
            r#"{"wm_content_type":"application/json","result":{"a":1}}"#,
            r#"{"wm_content_type":"text/plain; charset=utf-8","result":"hi"}"#,
            r#"{"wm_content_type":"image/png","wm_content_transfer_encoding":"base64","result":"aGk="}"#,
            r#"{"wm_status_code":201,"wm_headers":{"x-custom":"1"},"result":{"a":1}}"#,
            r#"{"wm_status_code":400,"result":"bad"}"#,
            r#"{"wm_headers":{"content-type":"image/gif"},"result":"R0lGODlh"}"#,
        ];
        for json in allowed {
            assert!(
                result_to_response(raw(json), true, false).is_ok(),
                "must be allowed: {json}"
            );
        }

        let Err(Error::BadRequest(msg)) = result_to_response(
            raw(r#"{"wm_headers":{"content-type":"image/svg+xml"},"result":"<svg/>"}"#),
            true,
            false,
        ) else {
            panic!("svg must be refused");
        };
        assert!(
            msg.contains("\"content-type: image/svg+xml\"") && msg.contains("image/png"),
            "error must name the refused key and value and suggest a fix: {msg}"
        );
    }
}

#[cfg(test)]
mod caller_run_args_tests {
    use super::*;

    fn resolves(authed: &ApiAuthed, run_as: Option<&str>) -> bool {
        let run_as = run_as.map(|p| OnBehalfOf { email: String::new(), permissioned_as: p.into() });
        !omits_references(authed, run_as.as_ref())
    }

    #[test]
    fn omits_only_for_another_identity_or_a_scoped_token() {
        let alice = ApiAuthed { username: "alice".into(), ..Default::default() };
        assert!(resolves(&alice, None));
        assert!(resolves(&alice, Some("u/alice")));
        assert!(!resolves(&alice, Some("u/bob")));

        let scoped = ApiAuthed {
            username: "alice".into(),
            scopes: Some(vec!["jobs:run:scripts:u/alice/s".into()]),
            ..Default::default()
        };
        assert!(!resolves(&scoped, None));
        let tag_filter_only =
            ApiAuthed { scopes: Some(vec!["if_jobs:filter_tags:t".into()]), ..scoped.clone() };
        assert!(resolves(&tag_filter_only, None));
        let mcp_all = ApiAuthed { scopes: Some(vec!["mcp:all".into()]), ..scoped.clone() };
        assert!(resolves(&mcp_all, None));
        assert!(!resolves(&mcp_all, Some("u/bob")));
        let mcp_selection =
            ApiAuthed { scopes: Some(vec!["mcp:scripts:u/alice/s".into()]), ..scoped.clone() };
        assert!(!resolves(&mcp_selection, None));
        let job = ApiAuthed { job_id: Some(Uuid::nil()), ..scoped };
        assert!(resolves(&job, None));
    }
}
