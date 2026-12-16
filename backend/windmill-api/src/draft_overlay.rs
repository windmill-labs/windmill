/*
 * Author: Ruben Fiszel
 * Copyright: Windmill Labs, Inc 2026
 * This file and its contents are licensed under the AGPLv3 License.
 * Please see the included NOTICE for copyright information and
 * LICENSE-AGPL for a copy of the license.
 */

//! A test run that uses the caller's own script drafts in place of the deployed scripts it
//! names: a flow step or app runnable naming a workspace script, and the relative imports of the
//! code the run executes. Only a preview that asks (`use_drafts`) gets it, and only drafts the
//! caller could read through `/drafts/get_own` ever stand in.

use std::collections::{BTreeSet, HashMap, HashSet};

use serde::Deserialize;
use serde_json::{json, Value};
use windmill_common::{
    db::UserDB,
    error::{to_anyhow, Result},
    flows::FlowValue,
    jobs::RawCode,
    runnable_settings::ConcurrencySettingsWithCustom,
    scripts::ScriptLang,
    user_drafts::UserDraftItemKind,
};

use crate::db::{ApiAuthed, DB};
use crate::utils::check_scopes;

/// Bounds the relative-import walk, which a cycle cannot extend but a huge import graph could.
const MAX_IMPORT_WALK: usize = 500;

#[derive(Deserialize, Clone)]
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

/// Neither a codebase bundle nor the extra files of a multi-file script reach an inline step,
/// so such a script keeps running as deployed.
fn single_file(codebase: &Option<String>, modules: &Option<Value>) -> bool {
    codebase.is_none()
        && modules.as_ref().map_or(true, |m| {
            m.is_null() || m.as_object().is_some_and(|m| m.is_empty())
        })
}

/// Code the run executes, read for the relative imports it makes.
pub(crate) struct Seed {
    pub path: String,
    pub content: String,
    pub language: ScriptLang,
}

pub(crate) struct DraftOverlay<'a> {
    authed: &'a ApiAuthed,
    db: &'a DB,
    user_db: &'a UserDB,
    w_id: &'a str,
    /// Uploads imported drafts for the worker to load; a dry run only names them.
    store: bool,
    own: HashMap<String, Value>,
    checked: HashMap<String, Option<ScriptDraft>>,
    /// Script paths whose draft the run uses.
    pub used: BTreeSet<String>,
}

impl<'a> DraftOverlay<'a> {
    pub async fn load(
        authed: &'a ApiAuthed,
        db: &'a DB,
        user_db: &'a UserDB,
        w_id: &'a str,
        store: bool,
    ) -> Result<Self> {
        let own = sqlx::query!(
            r#"SELECT path, value as "value!: sqlx::types::Json<Value>"
               FROM draft WHERE workspace_id = $1 AND email = $2 AND typ = 'script'"#,
            w_id,
            &authed.email,
        )
        .fetch_all(db)
        .await?
        .into_iter()
        .map(|r| (r.path, r.value.0))
        .collect();
        Ok(Self {
            authed,
            db,
            user_db,
            w_id,
            store,
            own,
            checked: HashMap::new(),
            used: BTreeSet::new(),
        })
    }

    async fn draft(&mut self, path: &str) -> Result<Option<ScriptDraft>> {
        if let Some(d) = self.checked.get(path) {
            return Ok(d.clone());
        }
        let draft = match self.own.get(path) {
            Some(value)
                if check_scopes(self.authed, || format!("drafts:read:{path}")).is_ok()
                    && crate::drafts::require_can_read_path(
                        self.authed,
                        Some(self.db),
                        self.user_db,
                        self.w_id,
                        UserDraftItemKind::Script,
                        path,
                    )
                    .await
                    .is_ok() =>
            {
                serde_json::from_value::<ScriptDraft>(value.clone())
                    .ok()
                    .filter(|d| single_file(&d.codebase, &d.modules))
            }
            _ => None,
        };
        self.checked.insert(path.to_string(), draft.clone());
        Ok(draft)
    }

    /// The inline code a step or runnable naming the script at `path` runs instead, under the
    /// script's path: its draft, or the deployed script when its imports reach a draft, since
    /// only an inline (preview) job resolves imports through the drafts.
    pub async fn script_code(&mut self, path: &str) -> Result<Option<RawCode>> {
        if let Some(d) = self.draft(path).await? {
            self.used.insert(path.to_string());
            let concurrency = ConcurrencySettingsWithCustom {
                custom_concurrency_key: d.concurrency_key,
                concurrent_limit: d.concurrent_limit,
                concurrency_time_window_s: d.concurrency_time_window_s,
                ..Default::default()
            };
            return Ok(Some(inline_code(
                path,
                d.content,
                d.language,
                d.tag,
                concurrency,
            )));
        }
        // The job carries the code it runs inline, so it is read only as the caller could read
        // it: under their token's scopes and through their own row access.
        if check_scopes(self.authed, || format!("scripts:read:{path}")).is_err() {
            return Ok(None);
        }
        let mut tx = self.user_db.clone().begin(self.authed).await?;
        let deployed = sqlx::query!(
            r#"SELECT content, language as "language: ScriptLang", tag, concurrent_limit,
                      concurrency_time_window_s, concurrency_key, codebase, modules,
                      runnable_settings_handle
               FROM script
               WHERE workspace_id = $1 AND path = $2 AND archived = false AND deleted = false
               ORDER BY created_at DESC LIMIT 1"#,
            self.w_id,
            path,
        )
        .fetch_optional(&mut *tx)
        .await?;
        tx.commit().await?;
        let Some(d) = deployed.filter(|d| single_file(&d.codebase, &d.modules)) else {
            return Ok(None);
        };
        let seed =
            Seed { path: path.to_string(), content: d.content.clone(), language: d.language };
        if self.import_refs(vec![seed]).await?.is_empty() {
            return Ok(None);
        }
        // A script deployed with runnable settings keeps its concurrency there, not in columns.
        let concurrency = match d.runnable_settings_handle {
            Some(handle) => windmill_common::runnable_settings::prefetch_cached_from_handle(
                Some(handle),
                self.db,
            )
            .await?
            .1
            .into(),
            None => ConcurrencySettingsWithCustom {
                custom_concurrency_key: d.concurrency_key,
                concurrent_limit: d.concurrent_limit,
                concurrency_time_window_s: d.concurrency_time_window_s,
                ..Default::default()
            },
        };
        Ok(Some(inline_code(
            path,
            d.content,
            d.language,
            d.tag,
            concurrency,
        )))
    }

    /// Rewrites every unpinned workspace-script step `script_code` resolves into an inline step,
    /// and returns the code the flow runs inline, for `import_refs`.
    pub async fn overlay_flow(
        &mut self,
        flow: &mut FlowValue,
        flow_path: Option<&str>,
    ) -> Result<Vec<Seed>> {
        let mut value = serde_json::to_value(&*flow)?;
        let mut steps = Vec::new();
        let anchor = flow_path.unwrap_or_default();
        for key in ["modules", "failure_module", "preprocessor_module"] {
            collect_steps(&value[key], format!("/{key}"), anchor, &mut steps);
        }
        let mut seeds = Vec::new();
        let mut inlined = false;
        for (step, run_path) in steps {
            let Some(step) = value.pointer_mut(&step) else {
                continue;
            };
            match step["type"].as_str() {
                Some("rawscript") => {
                    let path = step["path"]
                        .as_str()
                        .map(str::to_string)
                        .unwrap_or(run_path);
                    if let (Some(content), Ok(language)) = (
                        step["content"].as_str(),
                        serde_json::from_value::<ScriptLang>(step["language"].clone()),
                    ) {
                        seeds.push(Seed { path, content: content.to_string(), language });
                    }
                }
                Some("script") => {
                    let Some(path) = step["path"].as_str().map(str::to_string) else {
                        continue;
                    };
                    // A pinned hash names one version on purpose; a step that takes the flow
                    // input directly has no inline counterpart, so it keeps the deployed script.
                    if path.starts_with("hub/")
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
                        .or_else(|| code.tag.clone().map(Value::from));
                    let c = code.concurrency_settings;
                    obj.remove("hash");
                    obj.remove("pass_flow_input_directly");
                    obj.insert("type".into(), json!("rawscript"));
                    obj.insert("content".into(), json!(code.content));
                    obj.insert("language".into(), json!(code.language));
                    obj.insert("path".into(), json!(path));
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
                    seeds.push(Seed { path, content: code.content, language: code.language });
                }
                _ => {}
            }
        }
        if inlined {
            *flow = serde_json::from_value(value)?;
        }
        Ok(seeds)
    }

    /// Script path -> temp hash for every draft the seeds reach through relative imports,
    /// following deployed scripts too, since a deployed module can import a drafted one.
    pub async fn import_refs(&mut self, mut queue: Vec<Seed>) -> Result<HashMap<String, String>> {
        let mut refs = HashMap::new();
        // A seed is walked once, but is still imported as its draft: a drafted flow step can be
        // another step's import.
        let mut seen: HashSet<String> = queue.iter().map(|s| s.path.clone()).collect();
        while let Some(seed) = queue.pop() {
            // Deno resolves imports through its import map, which reads no temp refs.
            if seed.language == ScriptLang::Deno {
                continue;
            }
            let imports = tokio::task::spawn_blocking(move || {
                windmill_dep_map::extract_relative_imports(
                    &seed.content,
                    &seed.path,
                    &Some(seed.language),
                )
            })
            .await
            .map_err(to_anyhow)?
            .unwrap_or_default();
            for path in imports {
                if refs.contains_key(&path) || seen.len() >= MAX_IMPORT_WALK {
                    continue;
                }
                let first = seen.insert(path.clone());
                if let Some(d) = self.draft(&path).await? {
                    let hash = if self.store {
                        windmill_common::cache::raw_script_temp::store(
                            self.db, self.w_id, &d.content,
                        )
                        .await?
                    } else {
                        windmill_common::cache::raw_script_temp::compute_hash(
                            self.w_id, &d.content,
                        )
                    };
                    refs.insert(path.clone(), hash);
                    self.used.insert(path.clone());
                    if first {
                        queue.push(Seed { path, content: d.content, language: d.language });
                    }
                } else if !first {
                    continue;
                } else if let Some(r) = sqlx::query!(
                    r#"SELECT content, language as "language: ScriptLang" FROM script
                       WHERE workspace_id = $1 AND path = $2 AND archived = false AND deleted = false
                       ORDER BY created_at DESC LIMIT 1"#,
                    self.w_id,
                    &path,
                )
                .fetch_optional(self.db)
                .await?
                {
                    queue.push(Seed { path, content: r.content, language: r.language });
                }
            }
        }
        Ok(refs)
    }
}

fn inline_code(
    path: &str,
    content: String,
    language: ScriptLang,
    tag: Option<String>,
    concurrency_settings: ConcurrencySettingsWithCustom,
) -> RawCode {
    RawCode {
        content,
        path: Some(path.to_string()),
        language,
        tag: tag.filter(|t| !t.is_empty()),
        concurrency_settings,
        ..Default::default()
    }
}

/// Adds the drafts' refs to the ones the caller sent, which win: they name local content the
/// caller chose for this very run.
pub(crate) fn merge_refs(
    client: &mut Option<HashMap<String, String>>,
    drafts: HashMap<String, String>,
) {
    if drafts.is_empty() {
        return;
    }
    let refs = client.get_or_insert_with(HashMap::new);
    for (path, hash) in drafts {
        refs.entry(path).or_insert(hash);
    }
}

/// JSON pointers of the steps under `node` (a module list or one module), each with the path a
/// worker runs an inline step under when it names none, `<flow path>/<step id>`.
fn collect_steps(node: &Value, ptr: String, anchor: &str, out: &mut Vec<(String, String)>) {
    match node {
        Value::Array(items) => {
            for (i, item) in items.iter().enumerate() {
                collect_steps(item, format!("{ptr}/{i}"), anchor, out);
            }
        }
        Value::Object(module) => {
            let id = module.get("id").and_then(Value::as_str).unwrap_or_default();
            let Some(value) = module.get("value") else {
                return;
            };
            let vptr = format!("{ptr}/value");
            out.push((vptr.clone(), format!("{anchor}/{id}")));
            for key in ["modules", "default"] {
                collect_steps(&value[key], format!("{vptr}/{key}"), anchor, out);
            }
            for (i, b) in value["branches"]
                .as_array()
                .into_iter()
                .flatten()
                .enumerate()
            {
                let bptr = format!("{vptr}/branches/{i}/modules");
                collect_steps(&b["modules"], bptr, anchor, out);
            }
            // An agent's tools are modules too, run under `<flow path>/tools/<tool id>`.
            let tools_anchor = format!("{anchor}/tools");
            collect_steps(&value["tools"], format!("{vptr}/tools"), &tools_anchor, out);
        }
        _ => {}
    }
}
