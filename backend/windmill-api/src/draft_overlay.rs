/*
 * Author: Ruben Fiszel
 * Copyright: Windmill Labs, Inc 2026
 * This file and its contents are licensed under the AGPLv3 License.
 * Please see the included NOTICE for copyright information and
 * LICENSE-AGPL for a copy of the license.
 */

//! A test run that runs the caller's own script drafts in place of the deployed scripts its flow
//! steps or app runnables name. Only a preview that asks (`use_drafts`) gets it, and only drafts
//! the caller could read through `/drafts/get_own` ever stand in.

use std::collections::BTreeSet;

use serde::Deserialize;
use serde_json::{json, Value};
use windmill_common::{
    db::UserDB, error::Result, flows::FlowValue, jobs::RawCode,
    runnable_settings::ConcurrencySettingsWithCustom, scripts::ScriptLang,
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

pub(crate) struct DraftOverlay<'a> {
    authed: &'a ApiAuthed,
    db: &'a DB,
    user_db: &'a UserDB,
    w_id: &'a str,
    /// Script paths whose draft the run uses.
    pub used: BTreeSet<String>,
}

impl<'a> DraftOverlay<'a> {
    pub fn new(authed: &'a ApiAuthed, db: &'a DB, user_db: &'a UserDB, w_id: &'a str) -> Self {
        Self { authed, db, user_db, w_id, used: BTreeSet::new() }
    }

    /// The caller's draft of the script at `path` as the inline code to run in its place.
    pub async fn script_code(&mut self, path: &str) -> Result<Option<RawCode>> {
        let Some(value) = sqlx::query_scalar!(
            r#"SELECT value as "value!: sqlx::types::Json<Value>" FROM draft
               WHERE workspace_id = $1 AND email = $2 AND typ = 'script' AND path = $3"#,
            self.w_id,
            &self.authed.email,
            path,
        )
        .fetch_optional(self.db)
        .await?
        else {
            return Ok(None);
        };
        if check_scopes(self.authed, || format!("drafts:read:{path}")).is_err()
            || crate::drafts::require_can_read_path(
                self.authed,
                Some(self.db),
                self.user_db,
                self.w_id,
                UserDraftItemKind::Script,
                path,
            )
            .await
            .is_err()
        {
            return Ok(None);
        }
        let Ok(d) = serde_json::from_value::<ScriptDraft>(value.0) else {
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
        self.used.insert(path.to_string());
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

    /// Rewrites every unpinned workspace-script step that has a draft into an inline step
    /// running the draft under the script's path.
    pub async fn overlay_flow(&mut self, flow: &mut FlowValue) -> Result<()> {
        let mut value = serde_json::to_value(&*flow)?;
        let mut steps = Vec::new();
        for key in ["modules", "failure_module", "preprocessor_module"] {
            collect_steps(&value[key], format!("/{key}"), &mut steps);
        }
        let mut inlined = false;
        for ptr in steps {
            let Some(step) = value.pointer_mut(&ptr) else {
                continue;
            };
            let Some(path) = step["path"].as_str().map(str::to_string) else {
                continue;
            };
            // A pinned hash names one version on purpose; a step that takes the flow input
            // directly has no inline counterpart, so it keeps the deployed script.
            if step["type"] != json!("script")
                || path.starts_with("hub/")
                || !step["hash"].is_null()
                || step["pass_flow_input_directly"] == json!(true)
            {
                continue;
            }
            let Some(code) = self.script_code(&path).await? else {
                continue;
            };
            let obj = step.as_object_mut().expect("a step is an object");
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
            inlined = true;
        }
        if inlined {
            *flow = serde_json::from_value(value)?;
        }
        Ok(())
    }
}

/// JSON pointers of the step values under `node`, a module list or one module.
fn collect_steps(node: &Value, ptr: String, out: &mut Vec<String>) {
    match node {
        Value::Array(items) => {
            for (i, item) in items.iter().enumerate() {
                collect_steps(item, format!("{ptr}/{i}"), out);
            }
        }
        Value::Object(module) => {
            let Some(value) = module.get("value") else {
                return;
            };
            let vptr = format!("{ptr}/value");
            // Only a script step runs the script's preprocessor; an inline one would skip it.
            if module.get("apply_preprocessor") != Some(&Value::Bool(true)) {
                out.push(vptr.clone());
            }
            for key in ["modules", "default", "tools"] {
                collect_steps(&value[key], format!("{vptr}/{key}"), out);
            }
            for (i, b) in value["branches"]
                .as_array()
                .into_iter()
                .flatten()
                .enumerate()
            {
                collect_steps(&b["modules"], format!("{vptr}/branches/{i}/modules"), out);
            }
        }
        _ => {}
    }
}
