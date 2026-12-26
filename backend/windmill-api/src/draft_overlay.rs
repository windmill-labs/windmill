/*
 * Author: Ruben Fiszel
 * Copyright: Windmill Labs, Inc 2026
 * This file and its contents are licensed under the AGPLv3 License.
 * Please see the included NOTICE for copyright information and
 * LICENSE-AGPL for a copy of the license.
 */

//! A test run that runs the caller's own drafts in place of the deployed items it names: the
//! scripts its flow steps or app runnables name, and the AI agents its steps link. Only a preview
//! that asks (`use_drafts`) gets it, and only drafts the caller could read through
//! `/drafts/get_own` ever stand in.

use std::collections::{BTreeSet, HashMap};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use windmill_common::{
    db::UserDB,
    error::Result,
    flows::{normalize_agent_ref, FlowValue},
    jobs::RawCode,
    runnable_settings::ConcurrencySettingsWithCustom,
    scripts::ScriptLang,
    user_drafts::UserDraftItemKind,
};

use crate::db::{ApiAuthed, DB};
use crate::utils::check_scopes;

#[derive(Deserialize)]
struct ScriptDraft {
    content: String,
    language: ScriptLang,
    #[serde(default)]
    tag: Option<String>,
    #[serde(default)]
    concurrent_limit: Option<i32>,
    #[serde(default)]
    concurrency_time_window_s: Option<i32>,
    #[serde(default)]
    concurrency_key: Option<String>,
    #[serde(default)]
    codebase: Option<String>,
    #[serde(default)]
    modules: Option<Value>,
}

/// A draft a run uses in place of the deployed item.
#[derive(Serialize, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct LinkedDraft {
    /// `script` or `agent`.
    pub kind: &'static str,
    pub path: String,
}

pub(crate) struct DraftOverlay<'a> {
    authed: &'a ApiAuthed,
    db: &'a DB,
    user_db: &'a UserDB,
    w_id: &'a str,
    pub used: BTreeSet<LinkedDraft>,
}

impl<'a> DraftOverlay<'a> {
    pub fn new(authed: &'a ApiAuthed, db: &'a DB, user_db: &'a UserDB, w_id: &'a str) -> Self {
        Self { authed, db, user_db, w_id, used: BTreeSet::new() }
    }

    /// The caller's own draft of `kind` at `path`, when they could read it.
    async fn own_draft(&self, kind: UserDraftItemKind, path: &str) -> Result<Option<Value>> {
        let Some(value) = sqlx::query_scalar!(
            r#"SELECT value as "value!: sqlx::types::Json<Value>" FROM draft
               WHERE workspace_id = $1 AND email = $2 AND typ::text = $3 AND path = $4"#,
            self.w_id,
            &self.authed.email,
            kind.as_str(),
            path,
        )
        .fetch_optional(self.db)
        .await?
        else {
            return Ok(None);
        };
        let readable = check_scopes(self.authed, || format!("drafts:read:{path}")).is_ok()
            && crate::drafts::require_can_read_path(
                self.authed,
                Some(self.db),
                self.user_db,
                self.w_id,
                kind,
                path,
            )
            .await
            .is_ok();
        Ok(readable.then_some(value.0))
    }

    /// The caller's draft of the script at `path` as the inline code to run in its place.
    pub async fn script_code(&mut self, path: &str) -> Result<Option<RawCode>> {
        let Some(value) = self.own_draft(UserDraftItemKind::Script, path).await? else {
            return Ok(None);
        };
        let Ok(d) = serde_json::from_value::<ScriptDraft>(value) else {
            return Ok(None);
        };
        // An inline step carries neither a codebase bundle nor a multi-file script's extra files.
        let multi_file = d
            .modules
            .as_ref()
            .is_some_and(|m| m.as_object().is_some_and(|m| !m.is_empty()));
        if d.codebase.is_some() || multi_file {
            return Ok(None);
        }
        self.used
            .insert(LinkedDraft { kind: "script", path: path.to_string() });
        Ok(Some(RawCode {
            content: d.content,
            path: Some(path.to_string()),
            language: d.language,
            tag: d.tag.filter(|t| !t.is_empty()),
            concurrency_settings: ConcurrencySettingsWithCustom {
                custom_concurrency_key: d.concurrency_key,
                concurrent_limit: d.concurrent_limit,
                concurrency_time_window_s: d.concurrency_time_window_s,
                ..Default::default()
            },
            ..Default::default()
        }))
    }

    /// Runs the caller's drafts in the flow: each linked agent with a draft becomes the
    /// standalone step its draft would run as, then each unpinned workspace-script step with a
    /// draft becomes an inline step running it under the script's path. Agents go first, since a
    /// draft's tools can name scripts.
    /// `scripts` is false for a builder who composes without code: it has no script drafts to
    /// run, while an agent's draft is configuration the composition check still sees inline.
    pub async fn overlay_flow(&mut self, flow: &mut FlowValue, scripts: bool) -> Result<()> {
        let mut value = serde_json::to_value(&*flow)?;
        let mut changed = self.overlay_agents(&mut value).await?;
        if scripts {
            changed |= self.overlay_scripts(&mut value).await?;
        }
        if changed {
            *flow = serde_json::from_value(value)?;
        }
        Ok(())
    }

    async fn overlay_agents(&mut self, flow: &mut Value) -> Result<bool> {
        let mut paths = BTreeSet::new();
        for_each_step(flow, &mut |module| {
            if module["value"]["type"] == "aiagent" {
                if let Some(agent) = module["value"]["agent"].as_str().filter(|a| !a.is_empty()) {
                    paths.insert(normalize_agent_ref(agent).to_string());
                }
            }
            true
        });
        let mut drafts = HashMap::new();
        for path in paths {
            let Some(draft) = self.own_draft(UserDraftItemKind::Resource, &path).await? else {
                continue;
            };
            // A link can name any resource: only an agent's draft may stand in, or a draft of,
            // say, a database resource would inline its credentials into the job. A draft records
            // its type only when nothing is deployed at its path.
            let resource_type = match draft.get("resource_type").and_then(Value::as_str) {
                Some(t) => Some(t.to_string()),
                None => {
                    sqlx::query_scalar!(
                        "SELECT resource_type FROM resource WHERE workspace_id = $1 AND path = $2",
                        self.w_id,
                        &path,
                    )
                    .fetch_optional(self.db)
                    .await?
                }
            };
            if resource_type.as_deref() == Some("ai_agent") {
                drafts.insert(
                    path,
                    draft.get("args").cloned().unwrap_or_else(|| json!({})),
                );
            }
        }
        if drafts.is_empty() {
            return Ok(false);
        }
        // A link among the tools a draft replaces is gone, so only swapped links count as used.
        let swapped = inline_agents(flow, &drafts);
        let changed = !swapped.is_empty();
        self.used.extend(
            swapped
                .into_iter()
                .map(|path| LinkedDraft { kind: "agent", path }),
        );
        Ok(changed)
    }

    async fn overlay_scripts(&mut self, flow: &mut Value) -> Result<bool> {
        let mut paths = BTreeSet::new();
        for_each_step(flow, &mut |module| {
            if let Some(path) = swappable_script(module) {
                paths.insert(path.to_string());
            }
            true
        });
        let mut drafts = HashMap::new();
        for path in paths {
            if let Some(code) = self.script_code(&path).await? {
                drafts.insert(path, code);
            }
        }
        if drafts.is_empty() {
            return Ok(false);
        }
        for_each_step(flow, &mut |module| {
            let Some(code) = swappable_script(module)
                .and_then(|p| drafts.get(p))
                .cloned()
            else {
                return true;
            };
            let obj = module["value"]
                .as_object_mut()
                .expect("a step is an object");
            let tag = obj
                .remove("tag_override")
                .filter(|t| t.as_str().is_some_and(|t| !t.is_empty()))
                .or_else(|| code.tag.map(Value::from));
            let c = code.concurrency_settings;
            obj.remove("hash");
            obj.remove("pass_flow_input_directly");
            obj.insert("type".into(), json!("rawscript"));
            obj.insert("content".into(), json!(code.content));
            obj.insert("language".into(), json!(code.language));
            obj.insert("tag".into(), tag.unwrap_or(Value::Null));
            obj.insert(
                "custom_concurrency_key".into(),
                json!(c.custom_concurrency_key),
            );
            obj.insert("concurrent_limit".into(), json!(c.concurrent_limit));
            obj.insert(
                "concurrency_time_window_s".into(),
                json!(c.concurrency_time_window_s),
            );
            true
        });
        Ok(true)
    }
}

/// Run the agents a caller sends (path to the agent's arguments, as its resource holds them) in
/// place of those the flow links: the CLI's local agent files. What a caller sends is its own,
/// so no read check applies, and the inline steps it makes go through the preview's checks.
pub(crate) fn overlay_agent_configs(
    flow: &mut FlowValue,
    configs: &HashMap<String, Value>,
) -> Result<()> {
    let mut value = serde_json::to_value(&*flow)?;
    if !inline_agents(&mut value, configs).is_empty() {
        *flow = serde_json::from_value(value)?;
    }
    Ok(())
}

/// Swap every link of the flow to an agent in `configs` for that configuration, and return the
/// paths swapped. A swapped agent's own tools keep their links: two agents linking each other
/// would otherwise expand without end. The flow editor's `inlineAgentDrafts` swaps only the
/// flow's links too.
fn inline_agents(flow: &mut Value, configs: &HashMap<String, Value>) -> Vec<String> {
    let mut swapped = Vec::new();
    for_each_step(flow, &mut |module| {
        let path = module["value"]["agent"]
            .as_str()
            .map(|a| normalize_agent_ref(a).to_string());
        let inlined = crate::ai_session_tools::runs::inline_one_agent_draft(module, configs);
        swapped.extend(path.filter(|_| inlined));
        !inlined
    });
    swapped
}

/// The script a step names when its draft may stand in. A pinned hash names one version on
/// purpose; a step that takes the flow input directly, or runs the script's preprocessor, has no
/// inline counterpart, so it keeps the deployed script.
fn swappable_script(module: &Value) -> Option<&str> {
    let step = &module["value"];
    let path = step["path"].as_str()?;
    (step["type"] == "script"
        && !path.starts_with("hub/")
        && step["hash"].is_null()
        && step["pass_flow_input_directly"] != json!(true)
        && module["apply_preprocessor"] != json!(true))
    .then_some(path)
}

/// Calls `f` on every module of the flow, at any depth, then walks into what the module contains
/// when `f` returns true.
fn for_each_step(flow: &mut Value, f: &mut impl FnMut(&mut Value) -> bool) {
    for key in ["modules", "failure_module", "preprocessor_module"] {
        walk(flow.get_mut(key), f);
    }
}

// `get_mut`, not indexing: `IndexMut` would insert a null field into every step it looks in.
fn walk(node: Option<&mut Value>, f: &mut impl FnMut(&mut Value) -> bool) {
    let Some(node) = node else { return };
    if let Some(items) = node.as_array_mut() {
        return items.iter_mut().for_each(|item| walk(Some(item), f));
    }
    if node.get("value").is_none() {
        return;
    }
    if !f(node) {
        return;
    }
    let Some(value) = node.get_mut("value") else {
        return;
    };
    for key in ["modules", "default", "try", "catch", "tools"] {
        walk(value.get_mut(key), f);
    }
    for b in value
        .get_mut("branches")
        .and_then(Value::as_array_mut)
        .into_iter()
        .flatten()
    {
        walk(b.get_mut("modules"), f);
    }
}
