//! Creating and deleting a fork, for MCP clients only. Every tool there takes the workspace it
//! acts in, so an agent works in the fork it created by passing its id. The chat's tools act in
//! its session's one workspace, which a session forks on its own, so the chat is not offered them.

#[cfg(feature = "mcp")]
use serde_json::json;
use serde_json::{Map, Value};

use super::{array, enc, js_str, opt_str_arg, str_arg, Ctx, SessionAccess, ToolResult};
use windmill_common::workspaces::WM_FORK_PREFIX;

pub(crate) const TOOLS: &[&str] = &["create_fork", "delete_fork"];

/// How long `create_fork` waits for a fork created in the background, then tells the model it is
/// still being created. Kept under the 60s after which the MCP SDKs' clients give up on a call by
/// default, or that answer would never reach them.
const CREATION_WAIT: std::time::Duration = std::time::Duration::from_secs(45);

pub(super) async fn call(ctx: &Ctx<'_>, name: &str, args: &Value) -> ToolResult {
    if ctx.access != SessionAccess::Full {
        return Err(format!(
            "{name} creates or deletes a workspace, and in workspace {} this session can only read{}.",
            ctx.w_id,
            match ctx.access {
                SessionAccess::ReadAndRun => " and run deployed scripts and flows",
                _ => "",
            }
        ));
    }
    match name {
        "create_fork" => create_fork(ctx, args).await,
        "delete_fork" => delete_fork(ctx).await,
        _ => unreachable!("{name} is not a fork tool"),
    }
}

/// The fork's workspace id: the API requires the `wm-fork-` prefix, which a model told to pick
/// a short name tends to leave out. Held to the ids the session's tools can call into: the API
/// also takes a `.`, which would leave a fork no tool could then reach or delete.
fn fork_workspace_id(id: &str) -> Result<String, String> {
    let id = if id.starts_with(WM_FORK_PREFIX) {
        id.to_string()
    } else {
        format!("{WM_FORK_PREFIX}{id}")
    };
    if id.len() == WM_FORK_PREFIX.len() || !super::is_plain_workspace_id(&id) {
        return Err(format!(
            "\"{id}\" is not a usable fork id: use letters, digits, '-' and '_' only."
        ));
    }
    Ok(id)
}

/// The fork's git branch first, as the fork page and the CLI do: it is validated against the
/// same rules, so a refused fork leaves no branch, and once it exists the fork's deploys are
/// pushed to it.
async fn create_fork(ctx: &Ctx<'_>, args: &Value) -> ToolResult {
    let fork_id = fork_workspace_id(str_arg(args, "fork_id")?)?;
    let name = opt_str_arg(args, "name")
        .filter(|n| !n.trim().is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| fork_id[WM_FORK_PREFIX.len()..].to_string());
    let mut body = Map::new();
    body.insert("id".into(), fork_id.clone().into());
    body.insert("name".into(), name.into());
    if let Some(color) = opt_str_arg(args, "color") {
        body.insert("color".into(), color.into());
    }
    let body = Value::Object(body);
    let branch_jobs = ctx
        .post(
            &ctx.ws("workspaces/create_workspace_fork_branch"),
            body.clone(),
        )
        .await?;
    let started = ctx
        .post(&ctx.ws("workspaces/create_fork?background=true"), body)
        .await?;
    let started = js_str(&started);
    let warnings = match started.strip_prefix("Created forked workspace") {
        // A server without background forks answers once the fork exists.
        Some(rest) => rest.lines().skip(1).map(str::to_string).collect(),
        None => match wait_for_creation(ctx, &started).await? {
            Some(warnings) => warnings,
            None => {
                return Ok(format!(
                    "Fork \"{fork_id}\" of \"{}\" is still being created. Call list_workspaces in a minute: it is ready once it is listed.",
                    ctx.w_id
                ))
            }
        },
    };
    let mut out = Map::new();
    out.insert("workspace_id".into(), fork_id.clone().into());
    out.insert("parent_workspace_id".into(), ctx.w_id.into());
    let mut message = format!(
        "Created fork \"{fork_id}\" of \"{}\". Pass workspace_id \"{fork_id}\" to work in it: deploying there changes only the fork. A connection bound to one workspace does not reach the fork; list_workspaces lists what this one reaches.",
        ctx.w_id
    );
    if !array(Some(&branch_jobs)).is_empty() {
        message.push_str(" Git sync is creating the fork's branch, where what is deployed in the fork is pushed, ready for a pull request.");
    }
    message
        .push_str(" The compare page reviews the fork's changes and deploys them to the parent.");
    out.insert("message".into(), message.into());
    let base = ctx.base_url();
    out.insert(
        "url".into(),
        format!("{base}/?workspace={}", enc(&fork_id)).into(),
    );
    out.insert(
        "compare_url".into(),
        format!(
            "{base}/forks/compare?workspace_id={0}&workspace={0}",
            enc(&fork_id)
        )
        .into(),
    );
    if !warnings.is_empty() {
        out.insert("warnings".into(), warnings.into());
    }
    Ok(Value::Object(out).to_string())
}

/// The warnings of a completed creation, `None` when it is still running at the deadline.
async fn wait_for_creation(
    ctx: &Ctx<'_>,
    creation_id: &str,
) -> Result<Option<Vec<String>>, String> {
    if !creation_id
        .chars()
        .all(|c| c.is_ascii_hexdigit() || c == '-')
    {
        return Err(format!(
            "unexpected answer creating the fork: {creation_id}"
        ));
    }
    let deadline = tokio::time::Instant::now() + CREATION_WAIT;
    loop {
        let status = ctx
            .get(&ctx.ws(&format!("workspaces/fork_creation_status/{creation_id}")))
            .await?;
        match status.get("status").and_then(Value::as_str) {
            Some("completed") => {
                return Ok(Some(
                    array(status.get("warnings")).iter().map(js_str).collect(),
                ))
            }
            Some("failed") => {
                return Err(status
                    .get("error")
                    .map(js_str)
                    .unwrap_or_else(|| "Creating the fork failed".to_string()))
            }
            _ if tokio::time::Instant::now() >= deadline => return Ok(None),
            _ => tokio::time::sleep(std::time::Duration::from_secs(1)).await,
        }
    }
}

/// Deletes the workspace the call is in, which must be a fork. A dev workspace is left out: it is
/// a lasting environment, and deleting it unlocks its parent. Its id may carry the fork prefix, so
/// only its own flag tells it apart.
async fn delete_fork(ctx: &Ctx<'_>) -> ToolResult {
    if !ctx.w_id.starts_with(WM_FORK_PREFIX) {
        return Err(format!(
            "\"{}\" is not a fork: delete_fork deletes only a workspace whose id starts with \"{WM_FORK_PREFIX}\". Pass the fork's id as workspace_id.",
            ctx.w_id
        ));
    }
    let mine = ctx.get("/workspaces/users").await?;
    let this = array(mine.get("workspaces"))
        .iter()
        .find(|w| w.get("id").and_then(Value::as_str) == Some(ctx.w_id));
    match this {
        Some(w) if w.get("is_dev_workspace") == Some(&Value::Bool(false)) => {}
        Some(_) => {
            return Err(format!(
                "\"{}\" is a dev workspace, not a temporary fork: delete it from Windmill if it is meant to go.",
                ctx.w_id
            ))
        }
        None => {
            return Err(format!(
                "\"{}\" is not one of your workspaces: delete it from Windmill if it is meant to go.",
                ctx.w_id
            ))
        }
    }
    let answer = ctx
        .delete(&format!(
            "/workspaces/delete/{}?only_delete_forks=true",
            ctx.w_id
        ))
        .await?;
    let answer = js_str(&answer);
    if answer.contains("continues in the background") {
        return Ok(answer);
    }
    Ok(format!(
        "Deleted fork \"{}\".{}",
        ctx.w_id,
        if answer.trim().is_empty() {
            String::new()
        } else {
            format!("\n{answer}")
        }
    ))
}

/// Each tool as `(name, description, input schema)`.
#[cfg(feature = "mcp")]
pub(crate) fn definitions() -> [(&'static str, &'static str, Value); 2] {
    [
        (
            "create_fork",
            "Fork the workspace: create a copy of it (scripts, flows, apps, resources, variables and settings; triggers and schedules are copied disabled) to make changes in without touching it, then review the fork's changes and deploy them to it, or open a pull request where git sync is set up. Pass the workspace to fork as workspace_id. Then work in the fork by passing the returned workspace_id to the other tools. Data tables are shared with the parent, not copied.",
            json!({
                "type": "object",
                "properties": {
                    "fork_id": {
                        "type": "string",
                        "description": "A short id for the fork, such as 'add-billing-flow': letters, digits, '-' and '_'. The fork's workspace id is it prefixed with 'wm-fork-', at most 50 characters in all."
                    },
                    "name": { "type": "string", "description": "The fork's display name. Defaults to fork_id." },
                    "color": { "type": "string", "description": "The fork's color in Windmill, as a hex code such as '#3b82f6'." }
                },
                "required": ["fork_id"],
                "additionalProperties": false
            }),
        ),
        (
            "delete_fork",
            "Delete a fork and everything in it, for good. Pass the fork itself as workspace_id. Only the fork's owner or a superadmin can delete it. Deploy or merge what should be kept first.",
            json!({
                "type": "object",
                "properties": {},
                "additionalProperties": false
            }),
        ),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_fork_id_gets_the_prefix_once_and_stays_reachable() {
        assert_eq!(fork_workspace_id("billing").unwrap(), "wm-fork-billing");
        assert_eq!(
            fork_workspace_id("wm-fork-billing").unwrap(),
            "wm-fork-billing"
        );
        for refused in ["billing.v2", "", "wm-fork-", "a/b"] {
            assert!(fork_workspace_id(refused).is_err(), "{refused}");
        }
    }
}
