//! Authorizing what a restricted role composes: the references a value-only walk
//! (`check_flow_is_composition_only`) collects, checked against the caller's own permissions,
//! and the Hub paths a trigger or schedule save names.

use sqlx::{Postgres, Transaction};
use windmill_common::{
    error::{self, Error},
    flows::FlowValue,
    jobs::{check_can_name_runnables, HubNaming, RunOrigin},
    roles::AuthorLevel,
    runnable_ref::RunnableRef,
    workspaces::{check_operator_can_build, BuilderKind},
    DB,
};

use crate::{get_scope_tags, is_super_admin_authed, ApiAuthed};

/// The run-time rule for naming a Hub path, applied to those a builder saves. A refusal names the
/// path it is about.
pub async fn check_builder_can_name_hub(
    runnables: &[RunnableRef],
    authed: &ApiAuthed,
    db: &DB,
    w_id: &str,
) -> error::Result<()> {
    let origin = RunOrigin::NamedBy(authed.to_authed_ref());
    check_can_name_runnables(&origin, runnables, db, w_id)
        .await
        .map_err(|(runnable, e)| name_refused_path(runnable, e))
}

fn name_refused_path(runnable: Option<&RunnableRef>, e: Error) -> Error {
    match (runnable, e) {
        (Some(runnable), Error::PermissionDenied(msg)) => {
            Error::PermissionDenied(format!("{}: {msg}", runnable.path()))
        }
        (_, e) => e,
    }
}

/// [`HubNaming`] for the Hub paths a builder's save may name, resolved before its transaction.
pub async fn resolve_hub_naming(
    runnables: &[RunnableRef],
    authed: &ApiAuthed,
    db: &DB,
    w_id: &str,
) -> error::Result<HubNaming> {
    HubNaming::resolve(
        &RunOrigin::NamedBy(authed.to_authed_ref()),
        runnables,
        db,
        w_id,
    )
    .await
}

/// Refuses `new` if it holds a path that `old` does not and that the caller may not name. A trigger
/// or schedule save is checked on the paths it changes only, so a member can still edit one that
/// already runs a Hub path they may not name; nothing is checked at fire. `old` must be the row locked by the
/// save, or a concurrent edit could slip a removed Hub path back in as unchanged. `hub` is
/// resolved for `new`.
pub fn check_new_hub_paths(
    hub: &HubNaming,
    new: &[RunnableRef],
    old: &[RunnableRef],
) -> error::Result<()> {
    let added: Vec<_> = new.iter().filter(|r| !old.contains(r)).cloned().collect();
    hub.check(&added)
        .map_err(|(runnable, e)| name_refused_path(runnable, e))
}

/// [`HubNaming`] for the Hub steps of `value`, resolved before the transaction that authorizes it.
pub async fn resolve_flow_hub_naming(
    value: &FlowValue,
    authed: &ApiAuthed,
    db: &DB,
    w_id: &str,
) -> error::Result<HubNaming> {
    // A flow that is not a composition is refused inside the transaction.
    let runnables = windmill_common::flows::check_flow_is_composition_only(value)
        .map(|refs| refs.hub_runnables)
        .unwrap_or_default();
    resolve_hub_naming(&runnables, authed, db, w_id).await
}

/// [`HubNaming`] for the tools of an `ai_agent` value, resolved before the transaction that writes it.
pub async fn resolve_agent_hub_naming(
    value: &serde_json::Value,
    authed: &ApiAuthed,
    db: &DB,
    w_id: &str,
) -> error::Result<HubNaming> {
    match agent_flow(value) {
        Ok(flow) => resolve_flow_hub_naming(&flow, authed, db, w_id).await,
        Err(_) => Ok(HubNaming::ANY),
    }
}

fn agent_flow(value: &serde_json::Value) -> error::Result<FlowValue> {
    let tools = value
        .get("tools")
        .cloned()
        .unwrap_or_else(|| serde_json::json!([]));
    serde_json::from_value(serde_json::json!({"modules": [{
        "id": "agent",
        "value": {"type": "aiagent", "input_transforms": {}, "tools": tools}
    }]}))
    .map_err(|e| Error::BadRequest(format!("Invalid agent tools: {e}")))
}

/// `validate_operator_composed_flow` on a transaction the caller already holds, so a write that
/// has one open does not wait on a second connection. It must have been begun as the caller
/// (`UserDB::begin`): its row-level security is the check. `hub` is [`resolve_flow_hub_naming`]'s.
pub async fn authorize_composed_flow(
    value: &FlowValue,
    flow_tag: &Option<String>,
    authed: &ApiAuthed,
    db: &DB,
    tx: &mut Transaction<'_, Postgres>,
    w_id: &str,
    hub: &HubNaming,
) -> error::Result<()> {
    let mut refs = windmill_common::flows::check_flow_is_composition_only(value)?;
    hub.check(&refs.hub_runnables)
        .map_err(|(runnable, e)| name_refused_path(runnable, e))?;

    // A builder links only an agent it can read, and binds only the tool inputs it leaves open.
    for agent in &refs.agents {
        let path = &agent.path;
        let value = sqlx::query_scalar!(
            "SELECT value AS \"value: sqlx::types::Json<serde_json::Value>\"
                 FROM resource WHERE workspace_id = $1 AND path = $2 AND resource_type = 'ai_agent'",
            w_id,
            path,
        )
        .fetch_optional(&mut **tx)
        .await?
        .ok_or_else(|| {
            Error::PermissionDenied(format!(
                "Agent {path} does not exist or is not readable by you"
            ))
        })?;
        if agent.bound_inputs.is_empty() {
            continue;
        }
        let tools: Vec<windmill_common::flows::AgentTool> = value
            .and_then(|v| v.0.get("tools").cloned())
            .map(serde_json::from_value)
            .transpose()
            .map_err(|e| Error::BadRequest(format!("Invalid tools in agent {path}: {e}")))?
            .unwrap_or_default();
        windmill_common::flows::check_bound_agent_inputs_are_open(
            path,
            &tools,
            &agent.bound_inputs,
        )?;
    }

    // A tag is how a step picks the worker group it runs on: unauthorized, a builder could route
    // a job onto a privileged one.
    refs.tags.extend(flow_tag.clone().filter(|t| !t.is_empty()));
    if !refs.tags.is_empty() {
        // Job-aware: a WM_TOKEN running as a superadmin must not unlock restricted tags.
        let is_super_admin = is_super_admin_authed(db, authed).await?;
        for tag in &refs.tags {
            windmill_common::jobs::check_tag_available_for_workspace_internal(
                db,
                w_id,
                tag,
                None,
                std::future::ready(w_id.to_string()),
                is_super_admin,
                get_scope_tags(authed),
            )
            .await?;
        }
    }

    if refs.runnables.is_empty() && refs.pinned_scripts.is_empty() {
        return Ok(());
    }
    // A flow can step through the same script thirty times; this runs on every write, preview and
    // dependency job.
    refs.runnables.sort();
    refs.runnables.dedup();
    refs.pinned_scripts
        .sort_by_key(|(path, hash)| (path.clone(), hash.0));
    refs.pinned_scripts
        .dedup_by_key(|(path, hash)| (path.clone(), hash.0));
    require_runnables_readable(tx, w_id, &refs.runnables, &refs.pinned_scripts).await
}

/// What any author of a flow, or a preview of one, must pass for the runnables it names that `old`,
/// the value it replaces, did not (see [`require_named_runnables_run_as_runner`]). A path kept from
/// `old` is not checked again, so a flow stays editable by someone who cannot read every step of it.
pub async fn authorize_named_runnables(
    value: &FlowValue,
    old: Option<&FlowValue>,
    authed: &ApiAuthed,
    db: &DB,
    user_db: &windmill_common::db::UserDB,
    w_id: &str,
) -> error::Result<()> {
    let Some(refs) = newly_named(value, old, authed)? else {
        return Ok(());
    };
    let mut tx = user_db.clone().begin(authed).await?;
    require_named_runnables_run_as_runner(
        db,
        &mut tx,
        authed,
        w_id,
        &refs.runnables,
        &refs.pinned_scripts,
        &|is_flow, path| {
            windmill_common::flows::step_naming(value, is_flow, path)
                .map(|id| format!("Step `{id}`: "))
        },
    )
    .await?;
    tx.commit().await?;
    Ok(())
}

/// The runnables `value` names that `old` does not, or `None` when there is nothing to check.
fn newly_named(
    value: &FlowValue,
    old: Option<&FlowValue>,
    authed: &ApiAuthed,
) -> error::Result<Option<windmill_common::flows::ComposedFlowRefs>> {
    if authed.is_admin {
        return Ok(None);
    }
    let mut refs = windmill_common::flows::flow_named_runnables(value)?;
    if let Some(old) = old.and_then(|o| windmill_common::flows::flow_named_runnables(o).ok()) {
        refs.runnables.retain(|r| !old.runnables.contains(r));
        refs.pinned_scripts
            .retain(|p| !old.pinned_scripts.contains(p));
    }
    if refs.runnables.is_empty() && refs.pinned_scripts.is_empty() {
        return Ok(None);
    }
    refs.runnables.sort();
    refs.runnables.dedup();
    Ok(Some(refs))
}

/// [`authorize_named_runnables`] for the tools of an `ai_agent` value, on the write's own
/// transaction, begun as the caller. `old` is the value it replaces.
pub async fn authorize_agent_named_runnables(
    value: &serde_json::Value,
    old: Option<&serde_json::Value>,
    authed: &ApiAuthed,
    db: &DB,
    tx: &mut Transaction<'_, Postgres>,
    w_id: &str,
) -> error::Result<()> {
    let Ok(flow) = agent_flow(value) else {
        return Ok(());
    };
    let old = old.and_then(|o| agent_flow(o).ok());
    let Some(refs) = newly_named(&flow, old.as_ref(), authed)? else {
        return Ok(());
    };
    require_named_runnables_run_as_runner(
        db,
        tx,
        authed,
        w_id,
        &refs.runnables,
        &refs.pinned_scripts,
        &|is_flow, path| {
            Some(
                match windmill_common::flows::step_naming(&flow, is_flow, path) {
                    Some(id) => format!("Agent tool `{id}`: "),
                    None => "Agent tool: ".to_string(),
                },
            )
        },
    )
    .await
}

/// [`require_named_runnables_run_as_runner`] for the workspace runnables a schedule or trigger save
/// names that the row it replaces (`old`) does not, on a transaction begun as the caller.
pub async fn authorize_new_runnables(
    db: &DB,
    tx: &mut Transaction<'_, Postgres>,
    authed: &ApiAuthed,
    w_id: &str,
    new: &[RunnableRef],
    old: &[RunnableRef],
    named_at: &str,
) -> error::Result<()> {
    if authed.is_admin {
        return Ok(());
    }
    let mut named: Vec<(bool, String)> = new
        .iter()
        .filter(|r| !r.path().starts_with("hub/") && !old.contains(r))
        .map(|r| (r.is_flow(), r.path().to_string()))
        .collect();
    named.sort();
    named.dedup();
    require_named_runnables_run_as_runner(db, tx, authed, w_id, &named, &[], &|_, _| {
        Some(named_at.to_string())
    })
    .await
}

/// A runnable a definition names starts as its own `on_behalf_of` identity when it has one, or else
/// as whoever runs the definition. Only the first can reach beyond the runner's own access, so a
/// non-admin naming a runnable they cannot read is refused only when it, or a step of a flow it
/// names, runs as someone other than them. A path with nothing there yet is not refused.
pub async fn require_named_runnables_run_as_runner(
    db: &DB,
    tx: &mut Transaction<'_, Postgres>,
    authed: &ApiAuthed,
    w_id: &str,
    runnables: &[(bool, String)],
    pinned_scripts: &[(String, windmill_common::scripts::ScriptHash)],
    named_at: &(dyn Fn(bool, &str) -> Option<String> + Sync),
) -> error::Result<()> {
    #[derive(Clone, PartialEq, Eq, Hash)]
    enum Target {
        Path(bool, String),
        Pinned(String, i64),
    }
    let tops = runnables
        .iter()
        .map(|(is_flow, path)| Target::Path(*is_flow, path.clone()))
        .chain(
            pinned_scripts
                .iter()
                .map(|(path, hash)| Target::Pinned(path.clone(), hash.0)),
        );
    // `on_behalf_of` is the identity a runnable starts as; rows from before it existed carry only
    // the email.
    const RUNS_AS_OTHER: &str = "COALESCE(on_behalf_of <> $3, on_behalf_of_email <> $4, false)";
    let me = format!("u/{}", authed.username);
    for top in tops {
        let mut queue = vec![top.clone()];
        let mut seen = std::collections::HashSet::new();
        let mut refused = false;
        let mut via_step = false;
        while let Some(target) = queue.pop() {
            if !seen.insert(target.clone()) {
                continue;
            }
            let readable = match &target {
                Target::Path(true, path) => sqlx::query_scalar!(
                    "SELECT EXISTS(SELECT 1 FROM flow WHERE workspace_id = $1 AND path = $2)",
                    w_id,
                    path,
                )
                .fetch_one(&mut **tx)
                .await?,
                Target::Path(false, path) => sqlx::query_scalar!(
                    "SELECT EXISTS(SELECT 1 FROM script WHERE workspace_id = $1 AND path = $2
                     AND NOT deleted)",
                    w_id,
                    path,
                )
                .fetch_one(&mut **tx)
                .await?,
                Target::Pinned(path, hash) => sqlx::query_scalar!(
                    "SELECT EXISTS(SELECT 1 FROM script WHERE workspace_id = $1 AND path = $2 AND hash = $3)",
                    w_id,
                    path,
                    hash,
                )
                .fetch_one(&mut **tx)
                .await?,
            }
            .unwrap_or(false);
            if readable {
                continue;
            }
            // Read past the caller's row-level security: the caller cannot see these rows.
            match &target {
                Target::Path(false, path) => {
                    refused = sqlx::query_scalar::<_, bool>(&format!(
                        "SELECT {RUNS_AS_OTHER} FROM script WHERE workspace_id = $1 AND path = $2
                         AND NOT deleted ORDER BY created_at DESC LIMIT 1"
                    ))
                    .bind(w_id)
                    .bind(path)
                    .bind(&me)
                    .bind(&authed.email)
                    .fetch_optional(db)
                    .await?
                    .unwrap_or(false);
                }
                Target::Pinned(_, hash) => {
                    refused = sqlx::query_scalar::<_, bool>(&format!(
                        "SELECT {RUNS_AS_OTHER} FROM script WHERE workspace_id = $1 AND hash = $2"
                    ))
                    .bind(w_id)
                    .bind(hash)
                    .bind(&me)
                    .bind(&authed.email)
                    .fetch_optional(db)
                    .await?
                    .unwrap_or(false);
                }
                Target::Path(true, path) => {
                    let row = sqlx::query_as::<
                        _,
                        (
                            bool,
                            Option<sqlx::types::Json<Box<serde_json::value::RawValue>>>,
                        ),
                    >(&format!(
                        "SELECT {RUNS_AS_OTHER}, flow_version.value FROM flow
                         LEFT JOIN flow_version
                           ON flow_version.id = flow.versions[array_upper(flow.versions, 1)]
                         WHERE flow.workspace_id = $1 AND flow.path = $2"
                    ))
                    .bind(w_id)
                    .bind(path)
                    .bind(&me)
                    .bind(&authed.email)
                    .fetch_optional(db)
                    .await?;
                    let Some((runs_as_other, value)) = row else {
                        continue;
                    };
                    refused = runs_as_other;
                    let steps = value
                        .and_then(|v| serde_json::from_str::<FlowValue>(v.0.get()).ok())
                        .and_then(|v| windmill_common::flows::flow_named_runnables(&v).ok());
                    if let Some(steps) = steps {
                        queue.extend(
                            steps
                                .runnables
                                .into_iter()
                                .map(|(is_flow, path)| Target::Path(is_flow, path)),
                        );
                        queue.extend(
                            steps
                                .pinned_scripts
                                .into_iter()
                                .map(|(path, hash)| Target::Pinned(path, hash.0)),
                        );
                    }
                }
            }
            if refused {
                via_step = target != top;
                break;
            }
        }
        if refused {
            let (is_flow, path) = match &top {
                Target::Path(is_flow, path) => (*is_flow, path.as_str()),
                Target::Pinned(path, _) => (false, path.as_str()),
            };
            let named = match &top {
                Target::Pinned(path, hash) => format!(
                    "Version {} of script {path}",
                    windmill_common::scripts::ScriptHash(*hash)
                ),
                _ => format!("{} {path}", if is_flow { "Flow" } else { "Script" }),
            };
            return Err(Error::PermissionDenied(format!(
                "{}{named} {} and is not readable by you: ask for read access to it, or have \
                 someone who can read it make this change",
                named_at(is_flow, path).unwrap_or_default(),
                if via_step {
                    "runs a step as another user"
                } else {
                    "runs as another user"
                }
            )));
        }
    }
    Ok(())
}

/// Refuses a workspace runnable, or a version-pinned script, that the session of `tx` cannot read.
/// `tx` must have been begun as the caller (`UserDB::begin`): its row-level security is the check.
///
/// The worker resolves a step's path with the root DB handle and runs it as that runnable's
/// `on_behalf_of`, so naming an unreadable path would run code the caller cannot see, as someone
/// else.
pub async fn require_runnables_readable(
    tx: &mut Transaction<'_, Postgres>,
    w_id: &str,
    runnables: &[(bool, String)],
    pinned_scripts: &[(String, windmill_common::scripts::ScriptHash)],
) -> error::Result<()> {
    for (is_flow, path) in runnables {
        let readable = if *is_flow {
            sqlx::query_scalar!(
                "SELECT EXISTS(SELECT 1 FROM flow WHERE workspace_id = $1 AND path = $2)",
                w_id,
                path,
            )
        } else {
            sqlx::query_scalar!(
                "SELECT EXISTS(SELECT 1 FROM script WHERE workspace_id = $1 AND path = $2
                     AND NOT deleted)",
                w_id,
                path,
            )
        }
        .fetch_one(&mut **tx)
        .await?
        .unwrap_or(false);
        if !readable {
            return Err(Error::PermissionDenied(format!(
                "{} {path} does not exist or is not readable by you",
                if *is_flow { "Flow" } else { "Script" }
            )));
        }
    }
    // A pinned step is dispatched by its hash alone, ignoring the path beside it, so a readable
    // path paired with another script's hash would still run that other script.
    for (path, hash) in pinned_scripts {
        let exists = sqlx::query_scalar!(
            "SELECT EXISTS(SELECT 1 FROM script WHERE workspace_id = $1 AND path = $2 AND hash = $3)",
            w_id,
            path,
            hash.0,
        )
        .fetch_one(&mut **tx)
        .await?
        .unwrap_or(false);
        if !exists {
            return Err(Error::PermissionDenied(format!(
                "Version {hash} is not a readable version of {path}"
            )));
        }
    }
    Ok(())
}

/// [`require_runnables_readable`] for the scripts and flows the tools of an `ai_agent` value name,
/// for a caller about to run that value inlined. What a named flow or linked agent goes on to run
/// is not walked.
pub async fn require_agent_tools_readable(
    value: &serde_json::Value,
    authed: &ApiAuthed,
    tx: &mut Transaction<'_, Postgres>,
    w_id: &str,
) -> error::Result<()> {
    if authed.is_admin {
        return Ok(());
    }
    let refs = windmill_common::flows::flow_named_runnables(&agent_flow(value)?)?;
    require_runnables_readable(tx, w_id, &refs.runnables, &refs.pinned_scripts).await
}

/// What a restricted role must pass to store an `ai_agent` resource, deployed or as a draft. Its
/// tools run in the agent's own runs and in every flow step linking it, so it is held to the rules
/// of a composed flow, under the same capability. `tx` is the write's own, begun as the caller, and
/// `hub` is [`resolve_agent_hub_naming`]'s.
pub async fn validate_operator_agent(
    value: &serde_json::Value,
    authed: &ApiAuthed,
    db: &DB,
    tx: &mut Transaction<'_, Postgres>,
    w_id: &str,
    hub: &HubNaming,
) -> error::Result<()> {
    if check_operator_can_build(db, w_id, authed, BuilderKind::Flows, "write AI agents").await?
        == AuthorLevel::Full
    {
        return Ok(());
    }
    let flow = agent_flow(value)?;
    authorize_composed_flow(&flow, &None, authed, db, tx, w_id, hub)
        .await
        .map_err(|e| match e {
            Error::PermissionDenied(msg) => {
                Error::PermissionDenied(msg.replace("edit this flow", "edit this agent"))
            }
            e => e,
        })
}
