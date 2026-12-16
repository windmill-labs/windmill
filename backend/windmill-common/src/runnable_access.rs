//! What a job must pass to start a runnable that its own code picks while it runs (a
//! workflow-as-code task): what its identity would pass to start the same runnable through the
//! run API. Paths written in a definition are checked when the definition is saved or previewed
//! instead (`windmill_api_auth::composed::authorize_named_runnables`). A job that embeds another
//! script's text in its own run is held to reading it the same way.

use crate::{
    db::{Authed, UserDB},
    error::{Error, Result},
    jobs::{check_can_name_runnables, RunOrigin},
    roles::caller_capabilities,
    runnable_ref::RunnableRef,
    scopes::ScopeDefinition,
    DB,
};

/// A runnable a job asks to start. `hash` is the script version the run resolved, when it did:
/// each version carries its own grants, so that version is the one checked.
pub struct StartTarget {
    pub runnable: RunnableRef,
    pub hash: Option<i64>,
}

/// Refuses the first of `targets` that `starter`, the identity of the job asking (never the
/// on-behalf-of identity of a target), could not start through the run API: its role must allow
/// running, `token_scopes` (the job's `job_token_scopes`) must grant
/// `jobs:run:<scripts|flows>:<path>`, a Hub path must be one its role may name, and a workspace
/// path must be readable by it. Reads in one transaction, whatever the number of targets. A
/// refusal about one target comes with its index.
pub async fn check_can_start(
    db: &DB,
    w_id: &str,
    starter: &Authed,
    token_scopes: Option<&[String]>,
    targets: &[StartTarget],
) -> std::result::Result<(), (Option<usize>, Error)> {
    let any = |e: Error| (None, e);
    if targets.is_empty() {
        return Ok(());
    }
    let who = &starter.email;
    if !caller_capabilities(db, w_id, starter)
        .await
        .map_err(any)?
        .run
    {
        return Err(any(Error::PermissionDenied(format!(
            "{who} cannot start other scripts or flows: their role cannot run scripts, flows or \
             AI agents in this workspace"
        ))));
    }
    for (i, target) in targets.iter().enumerate() {
        let path = target.runnable.path();
        let kind = if target.runnable.is_flow() {
            "flows"
        } else {
            "scripts"
        };
        let required = format!("jobs:run:{kind}:{path}");
        if !scopes_grant(token_scopes, &required).map_err(any)? {
            return Err((
                Some(i),
                Error::PermissionDenied(format!(
                    "{} {path} cannot be started by this job: its token does not grant {required}",
                    noun(&target.runnable)
                )),
            ));
        }
    }
    let refs: Vec<RunnableRef> = targets.iter().map(|t| t.runnable.clone()).collect();
    check_can_name_runnables(
        &RunOrigin::NamedBy(starter.to_authed_ref()),
        &refs,
        db,
        w_id,
    )
    .await
    .map_err(|(runnable, e)| {
        let i = runnable.and_then(|r| refs.iter().position(|x| std::ptr::eq(x, r)));
        match (runnable, e) {
            (Some(r), Error::PermissionDenied(msg)) => {
                (i, Error::PermissionDenied(format!("{}: {msg}", r.path())))
            }
            (_, e) => (i, e),
        }
    })?;

    let in_workspace: Vec<(usize, &StartTarget)> = targets
        .iter()
        .enumerate()
        .filter(|(_, t)| !t.runnable.path().starts_with("hub/"))
        .collect();
    if in_workspace.is_empty() {
        return Ok(());
    }
    // Resolved before the transaction opens, so the check never holds two pool connections.
    let mut hashes = Vec::with_capacity(in_workspace.len());
    for (_, t) in &in_workspace {
        hashes.push(match (t.runnable.is_flow(), t.hash) {
            (true, _) => None,
            (false, Some(hash)) => Some(hash),
            (false, None) => crate::get_latest_script_hash(db, t.runnable.path(), w_id)
                .await
                .map_err(any)?,
        });
    }
    let script_hashes: Vec<i64> = hashes.iter().flatten().copied().collect();
    let flow_paths: Vec<&str> = in_workspace
        .iter()
        .filter(|(_, t)| t.runnable.is_flow())
        .map(|(_, t)| t.runnable.path())
        .collect();
    let mut tx = UserDB::new(db.clone())
        .begin(starter)
        .await
        .map_err(|e| any(e.into()))?;
    // One statement for every target of the dispatch, read under the starter's row policies.
    let (readable_scripts, readable_flows): (Option<Vec<i64>>, Option<Vec<String>>) =
        sqlx::query_as(
            "SELECT (SELECT array_agg(hash) FROM script WHERE workspace_id = $1 AND hash = ANY($2)),
                    (SELECT array_agg(path) FROM flow WHERE workspace_id = $1 AND path = ANY($3))",
        )
        .bind(w_id)
        .bind(&script_hashes)
        .bind(&flow_paths)
        .fetch_one(&mut *tx)
        .await
        .map_err(|e| any(e.into()))?;
    tx.rollback().await.map_err(|e| any(e.into()))?;
    let (readable_scripts, readable_flows) = (
        readable_scripts.unwrap_or_default(),
        readable_flows.unwrap_or_default(),
    );
    for ((i, t), hash) in in_workspace.into_iter().zip(hashes) {
        let readable = if t.runnable.is_flow() {
            readable_flows.iter().any(|p| p == t.runnable.path())
        } else {
            hash.is_some_and(|h| readable_scripts.contains(&h))
        };
        if !readable {
            return Err((Some(i), not_readable(&t.runnable, who)));
        }
    }
    Ok(())
}

/// Refuses the first of `scripts` (a path and the version read) whose text a job embeds in its
/// own run that `reader`, the job's identity, could not read through the API: `token_scopes`
/// must grant `scripts:read:<path>` and the version must be readable under its row policies.
pub async fn check_can_read_scripts(
    db: &DB,
    w_id: &str,
    reader: &Authed,
    token_scopes: Option<&[String]>,
    scripts: &[(&str, i64)],
) -> Result<()> {
    if scripts.is_empty() {
        return Ok(());
    }
    let who = &reader.email;
    let refused = |path: &str| {
        Error::PermissionDenied(format!(
            "Script {path} does not exist or is not readable by {who}: give {who} read access to \
             it to use it from this job"
        ))
    };
    for (path, _) in scripts {
        if !scopes_grant(token_scopes, &format!("scripts:read:{path}"))? {
            return Err(refused(path));
        }
    }
    let hashes: Vec<i64> = scripts.iter().map(|(_, h)| *h).collect();
    let mut tx = UserDB::new(db.clone()).begin(reader).await?;
    let readable: Option<Vec<i64>> = sqlx::query_scalar(
        "SELECT array_agg(hash) FROM script WHERE workspace_id = $1 AND hash = ANY($2)",
    )
    .bind(w_id)
    .bind(&hashes)
    .fetch_one(&mut *tx)
    .await?;
    tx.rollback().await?;
    let readable = readable.unwrap_or_default();
    match scripts.iter().find(|(_, h)| !readable.contains(h)) {
        Some((path, _)) => Err(refused(path)),
        None => Ok(()),
    }
}

/// The refusal for a target that is missing or not readable by `who`. One message for both: telling
/// them apart would reveal that a path `who` cannot read exists.
pub fn not_readable(runnable: &RunnableRef, who: &str) -> Error {
    Error::PermissionDenied(format!(
        "{} {} does not exist or is not readable by {who}: give {who} read access to it to start \
         it from this job",
        noun(runnable),
        runnable.path()
    ))
}

fn noun(runnable: &RunnableRef) -> &'static str {
    if runnable.is_flow() {
        "Flow"
    } else {
        "Script"
    }
}

/// Whether the job token scopes `scopes` grant `required`, as `check_scopes` decides it for a
/// request: no scope other than tag filters means an unrestricted token.
fn scopes_grant(scopes: Option<&[String]>, required: &str) -> Result<bool> {
    let restrictions: Vec<&String> = scopes
        .into_iter()
        .flatten()
        .filter(|s| !s.starts_with("if_jobs:filter_tags:"))
        .collect();
    if restrictions.is_empty() {
        return Ok(true);
    }
    let required = ScopeDefinition::from_required_scope_string(required)?;
    Ok(restrictions
        .into_iter()
        .any(|s| ScopeDefinition::from_scope_string(s).is_ok_and(|scope| scope.grants(&required))))
}
