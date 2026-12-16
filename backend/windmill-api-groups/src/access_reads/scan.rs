/*
 * Author: Ruben Fiszel
 * Copyright: Windmill Labs, Inc 2026
 * This file and its contents are licensed under the AGPLv3 License.
 * Please see the included NOTICE for copyright information and
 * LICENSE-AGPL for a copy of the license.
 */

//! What one item reads, from its content alone. Nothing here reads the database, so a version's
//! [`Node`] is the same for every caller who can read that version.

use std::collections::{BTreeMap, HashMap};

use serde::Deserialize;
use serde_json::{value::RawValue, Value};
use windmill_api_scripts::body_parse::{
    asset_parser::{AssetKind, ParseAssetsOutput},
    item_reference::{
        scan_input_transform, scan_sdk_calls, ItemKind, ItemReference, ReferenceAccess,
    },
    parse_app_file, parse_body,
};
use windmill_common::{
    apps::{traverse_app_inline_scripts, ExecutionMode},
    flows::{
        overlay_tool_inputs, AgentTool, FlowModule, FlowModuleValue, FlowValue, InputTransform,
        ToolValue,
    },
    runnable_ref::RunnableRef,
    scripts::ScriptLang,
};

use super::{Access, RunsAs};

/// Code past this size is scanned lexically: its AST would cost memory in proportion.
const MAX_PARSED: usize = 1 << 20;

/// The inputs a linking step binds onto an agent's tools, by tool id then input key.
type ToolInputs = HashMap<String, HashMap<String, InputTransform>>;

#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub(super) enum NodeKey {
    /// The scanned item.
    Root,
    /// A script called by path runs its latest deployed version, unless the step pins a hash.
    Script {
        path: String,
        hash: Option<i64>,
    },
    Flow(String),
    Resource(String),
    /// An `ai_agent` resource, whose tools run like a flow's steps once the linking step's
    /// `tool_inputs` (as JSON with sorted keys) are bound onto them.
    Agent {
        path: String,
        tool_inputs: Option<String>,
    },
}

impl NodeKey {
    pub(super) fn path(&self) -> &str {
        match self {
            NodeKey::Root => "",
            NodeKey::Script { path, .. }
            | NodeKey::Flow(path)
            | NodeKey::Resource(path)
            | NodeKey::Agent { path, .. } => path,
        }
    }
}

/// What one item reads itself, and the items it reaches.
#[derive(Default, Debug)]
pub(super) struct Node {
    pub(super) refs: Vec<LocalRef>,
    pub(super) edges: Vec<Edge>,
    /// The parts of it the scan could not read.
    pub(super) errors: Vec<String>,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum Who {
    /// Whoever runs this node.
    Node,
    /// Whoever opens the app, in every execution mode.
    Viewer,
    /// Whoever runs the target of `edges[i]`: a path step's static inputs are resolved by the
    /// step's own job.
    Edge(usize),
}

#[derive(Debug)]
pub(super) enum Target {
    Item { kind: ItemKind, path: String, access: Access },
    Asset { kind: AssetKind, path: String },
}

#[derive(Debug)]
pub(super) struct LocalRef {
    pub(super) target: Target,
    pub(super) who: Who,
    pub(super) source: String,
}

#[derive(Debug)]
pub(super) struct Edge {
    pub(super) target: NodeKey,
    /// A flow step, an AI tool, an SDK run and a task run as their target's own `on_behalf_of`
    /// when it has one. An app runnable runs as the app whatever its target says.
    pub(super) keep_obo: bool,
    pub(super) who: Who,
}

impl Node {
    fn add(&mut self, target: Target, who: Who, source: &str) {
        self.refs
            .push(LocalRef { target, who, source: source.to_string() });
    }

    fn reference(&mut self, reference: ItemReference, who: Who, source: &str) {
        let ItemReference { kind, path, access } = reference;
        let access = match access {
            ReferenceAccess::Read => {
                // Its `$res:` and `$var:` links are resolved as whoever reads it.
                if kind == ItemKind::Resource {
                    self.edges.push(Edge {
                        target: NodeKey::Resource(path.clone()),
                        keep_obo: false,
                        who,
                    });
                }
                Access::Read
            }
            ReferenceAccess::Write => Access::Write,
            ReferenceAccess::Run | ReferenceAccess::Task => {
                let target = match kind {
                    ItemKind::Script => NodeKey::Script { path: path.clone(), hash: None },
                    ItemKind::Flow => NodeKey::Flow(path.clone()),
                    ItemKind::Resource | ItemKind::Variable => return,
                };
                self.edges.push(Edge { target, keep_obo: true, who });
                // A task is dispatched by the job itself and takes no read on its target.
                if access == ReferenceAccess::Task {
                    return;
                }
                Access::Run
            }
        };
        self.add(Target::Item { kind, path, access }, who, source);
    }

    /// A linked `ai_agent` resource: the step reads it, and its tools run with `tool_inputs`.
    fn agent(&mut self, reference: &str, tool_inputs: &ToolInputs, who: Who, source: &str) {
        let Some(agent) = ItemReference::of(ItemKind::Resource, ReferenceAccess::Read, reference)
        else {
            return;
        };
        let tool_inputs = (!tool_inputs.is_empty()).then(|| sorted_json(tool_inputs));
        self.edges.push(Edge {
            target: NodeKey::Agent { path: agent.path.clone(), tool_inputs },
            keep_obo: false,
            who,
        });
        self.add(
            Target::Item { kind: ItemKind::Resource, path: agent.path, access: Access::Read },
            who,
            source,
        );
    }

    fn code(&mut self, language: Option<ScriptLang>, content: &str, who: Who, source: &str) {
        let output = match language {
            Some(language) if content.len() <= MAX_PARSED => parse_body(&language, content).output,
            _ => ParseAssetsOutput { references: scan_sdk_calls(content), ..Default::default() },
        };
        self.parsed(output, who, source);
    }

    fn parsed(&mut self, output: ParseAssetsOutput, who: Who, source: &str) {
        for reference in output.references {
            self.reference(reference, who, source);
        }
        for asset in output.assets {
            // A resource asset's access type is what the code does to the data behind it.
            // Reaching that data takes read on the resource either way.
            let resource = (asset.kind == AssetKind::Resource)
                .then(|| ItemReference::of(ItemKind::Resource, ReferenceAccess::Read, &asset.path))
                .flatten();
            match resource {
                Some(reference) => self.reference(reference, who, source),
                None => self.add(
                    Target::Asset { kind: asset.kind, path: asset.path },
                    who,
                    source,
                ),
            }
        }
    }

    /// The links in `value`, which the job that receives it resolves before it runs.
    fn links(&mut self, value: &Value, who: Who, source: &str) {
        match value {
            Value::String(s) => {
                if let Some(reference) = json_link(s) {
                    self.reference(reference, who, source);
                }
            }
            Value::Array(values) => {
                for v in values {
                    self.links(v, who, source);
                }
            }
            Value::Object(o) => {
                for v in o.values() {
                    self.links(v, who, source);
                }
            }
            _ => {}
        }
    }

    fn raw_links(&mut self, value: &RawValue, who: Who, source: &str) {
        // Every link starts with `$`: most values have none and are not worth parsing.
        if value.get().contains('$') {
            if let Ok(value) = serde_json::from_str::<Value>(value.get()) {
                self.links(&value, who, source);
            }
        }
    }

    /// An expression the flow runner evaluates, whose `variable('…')` and `resource('…')` calls
    /// read as the flow's runner.
    fn expr(&mut self, expr: &str, source: &str) {
        for reference in scan_input_transform(expr) {
            self.reference(reference, Who::Node, source);
        }
    }

    /// A static value is resolved by the job that receives it, an expression by the flow runner.
    fn transform(&mut self, transform: &InputTransform, static_who: Who, source: &str) {
        match transform {
            InputTransform::Static { value } => self.raw_links(value, static_who, source),
            InputTransform::Javascript { expr } => self.expr(expr, source),
            InputTransform::Ai => {}
        }
    }

    fn inputs(&mut self, inputs: &HashMap<String, InputTransform>, static_who: Who, source: &str) {
        for transform in inputs.values() {
            self.transform(transform, static_who, source);
        }
    }

    /// A step's script or flow, which runs as its own account when it has one. Returns who
    /// resolves the step's static inputs: the target's job.
    fn runnable(&mut self, is_flow: bool, path: &str, hash: Option<i64>) -> Who {
        match runnable_target(is_flow, path, hash) {
            Some(target) => {
                self.edges
                    .push(Edge { target, keep_obo: true, who: Who::Node });
                Who::Edge(self.edges.len() - 1)
            }
            None => Who::Node,
        }
    }

    /// A step, with the settings the flow runner evaluates around it. Its `mock` is not read:
    /// the mocked value stands in for the step's result and is never resolved.
    fn module(&mut self, item: &str, module: &FlowModule) {
        let source = labelled(item, module.summary.as_deref(), &module.id);
        let exprs = [
            module.stop_after_if.as_ref().map(|s| &s.expr),
            module.stop_after_all_iters_if.as_ref().map(|s| &s.expr),
            module.skip_if.as_ref().map(|s| &s.expr),
            module
                .retry
                .as_ref()
                .and_then(|r| r.retry_if.as_ref())
                .map(|r| &r.expr),
        ];
        for expr in exprs.into_iter().flatten() {
            self.expr(expr, &source);
        }
        let transforms = [
            module.sleep.as_ref(),
            module.timeout.as_ref(),
            module
                .suspend
                .as_ref()
                .and_then(|s| s.user_groups_required.as_ref()),
        ];
        for transform in transforms.into_iter().flatten() {
            self.transform(transform, Who::Node, &source);
        }
        match module.get_value() {
            Ok(value) => self.step(item, &source, &value),
            Err(e) => self.errors.push(format!("{source}: not read: {e}")),
        }
    }

    fn step(&mut self, item: &str, source: &str, value: &FlowModuleValue) {
        match value {
            FlowModuleValue::Script { input_transforms, path, hash, .. } => {
                let static_who = self.runnable(false, path, hash.map(|h| h.0));
                self.inputs(input_transforms, static_who, source);
            }
            FlowModuleValue::Flow { input_transforms, path, .. } => {
                let static_who = self.runnable(true, path, None);
                self.inputs(input_transforms, static_who, source);
            }
            FlowModuleValue::RawScript { input_transforms, content, language, .. } => {
                self.code(Some(*language), content, Who::Node, source);
                self.inputs(input_transforms, Who::Node, source);
            }
            FlowModuleValue::FlowScript { input_transforms, .. } => {
                self.errors.push(format!(
                    "{source}: its code is stored outside the flow and was not read"
                ));
                self.inputs(input_transforms, Who::Node, source);
            }
            FlowModuleValue::ForloopFlow {
                iterator,
                modules,
                modules_node,
                parallelism,
                iteration_label,
                failure_threshold,
                ..
            } => {
                let transforms = [
                    Some(iterator),
                    parallelism.as_ref(),
                    iteration_label.as_ref(),
                    failure_threshold.as_ref(),
                ];
                for transform in transforms.into_iter().flatten() {
                    self.transform(transform, Who::Node, source);
                }
                self.steps(item, source, modules, modules_node.is_some());
            }
            FlowModuleValue::WhileloopFlow { modules, modules_node, failure_threshold, .. } => {
                if let Some(transform) = failure_threshold {
                    self.transform(transform, Who::Node, source);
                }
                self.steps(item, source, modules, modules_node.is_some());
            }
            FlowModuleValue::BranchOne { branches, default, default_node } => {
                for branch in branches {
                    self.expr(&branch.expr, source);
                    self.steps(item, source, &branch.modules, branch.modules_node.is_some());
                }
                self.steps(item, source, default, default_node.is_some());
            }
            FlowModuleValue::BranchAll { branches, parallelism, .. } => {
                if let Some(transform) = parallelism {
                    self.transform(transform, Who::Node, source);
                }
                for branch in branches {
                    self.steps(item, source, &branch.modules, branch.modules_node.is_some());
                }
            }
            FlowModuleValue::Identity => {}
            FlowModuleValue::AIAgent { input_transforms, tools, agent, tool_inputs, .. } => {
                self.inputs(input_transforms, Who::Node, source);
                match agent {
                    // Its tools, and the rest of its config, come from the resource at run time.
                    Some(agent) => self.agent(agent, tool_inputs, Who::Node, source),
                    None => {
                        let mut tools = tools.clone();
                        overlay_tool_inputs(&mut tools, tool_inputs);
                        self.tools(item, &tools);
                    }
                }
            }
            FlowModuleValue::AIDecision { input_transforms, .. } => {
                self.inputs(input_transforms, Who::Node, source)
            }
        }
    }

    /// A loop's or a branch's steps, and whether they are stored outside the flow, where the
    /// scan does not read them.
    fn steps(&mut self, item: &str, source: &str, modules: &[FlowModule], stored: bool) {
        if stored {
            self.errors.push(format!(
                "{source}: its steps are stored outside the flow and were not read"
            ));
        }
        for module in modules {
            self.module(item, module);
        }
    }

    fn tools(&mut self, item: &str, tools: &[AgentTool]) {
        for tool in tools {
            let source = labelled(item, tool.summary.as_deref(), &tool.id);
            match &tool.value {
                ToolValue::FlowModule(value) => self.step(item, &source, value),
                ToolValue::Mcp(mcp) => {
                    if let Some(reference) = ItemReference::of(
                        ItemKind::Resource,
                        ReferenceAccess::Read,
                        &mcp.resource_path,
                    ) {
                        self.reference(reference, Who::Node, &source);
                    }
                }
                ToolValue::Websearch(_) | ToolValue::Question(_) => {}
            }
        }
    }

    /// Runnables by path, agents and links anywhere in an app's value, which has no typed form
    /// here. Inline code is read through `traverse_app_inline_scripts`.
    fn app_value(&mut self, item: &str, value: &Value, source: &str) {
        match value {
            Value::String(s) => {
                if let Some(reference) = json_link(s) {
                    self.reference(reference, Who::Node, source);
                }
            }
            Value::Array(values) => {
                for v in values {
                    self.app_value(item, v, source);
                }
            }
            Value::Object(o) => {
                let str_of = |key: &str| o.get(key).and_then(Value::as_str);
                let named = ["summary", "name", "id"]
                    .iter()
                    .find_map(|key| str_of(key).filter(|name| !name.is_empty()))
                    .map(|name| format!("{item} › {name}"));
                let source = named.as_deref().unwrap_or(source);
                match (str_of("runType"), str_of("path")) {
                    (Some(kind @ ("script" | "flow")), Some(path)) => {
                        if let Some(target) = runnable_target(kind == "flow", path, None) {
                            self.edges
                                .push(Edge { target, keep_obo: false, who: Who::Node });
                        }
                    }
                    (Some("agent"), Some(path)) => {
                        self.agent(path, &ToolInputs::new(), Who::Node, source)
                    }
                    _ => {}
                }
                let code = o.contains_key("language");
                for (key, v) in o {
                    if !(code && key == "content") {
                        self.app_value(item, v, source);
                    }
                }
            }
            _ => {}
        }
    }
}

/// `item › step`, by the step's summary or else its id.
fn labelled(item: &str, summary: Option<&str>, id: &str) -> String {
    match summary.filter(|s| !s.is_empty()).unwrap_or(id) {
        "" => item.to_string(),
        name => format!("{item} › {name}"),
    }
}

/// Read through serde, which names every language: `ScriptLang`'s `FromStr` has no `duckdb`.
pub(super) fn script_lang(name: &str) -> Option<ScriptLang> {
    serde_json::from_value(Value::String(name.to_string())).ok()
}

/// What `transform_json_value` resolves in a job's arguments. `res://` and `var://` are SDK
/// syntax, which no JSON value is resolved from.
fn json_link(s: &str) -> Option<ItemReference> {
    ["$res:", "$var:", "$jsonvar:"]
        .iter()
        .any(|prefix| s.starts_with(prefix))
        .then(|| ItemReference::of_prefixed(s))
        .flatten()
}

/// What a flow step or an app runnable runs, with its path parsed as the runtime parses it.
/// `None` for a Hub runnable, which reads nothing in the workspace. A path the parser refuses
/// stays as written, so the step shows as unreadable rather than vanishing.
fn runnable_target(is_flow: bool, path: &str, hash: Option<i64>) -> Option<NodeKey> {
    let path = RunnableRef::from_path(path, is_flow)
        .map_or_else(|_| path.to_string(), |runnable| runnable.path().to_string());
    if path.starts_with("hub/") {
        return None;
    }
    Some(if is_flow {
        NodeKey::Flow(path)
    } else {
        NodeKey::Script { path, hash }
    })
}

/// The bound inputs as JSON with sorted keys, so equal bindings make one [`NodeKey`].
fn sorted_json(tool_inputs: &ToolInputs) -> String {
    let sorted: BTreeMap<_, BTreeMap<_, _>> = tool_inputs
        .iter()
        .map(|(tool, inputs)| (tool, inputs.iter().collect()))
        .collect();
    serde_json::to_string(&sorted).unwrap_or_default()
}

pub(super) fn script_node(
    item: &str,
    language: Option<ScriptLang>,
    content: &str,
    modules: Option<&Value>,
    schema: Option<&Value>,
) -> Node {
    let mut node = Node::default();
    node.code(language, content, Who::Node, item);
    // The script's other files, which its job runs too.
    for (name, module) in modules.and_then(Value::as_object).into_iter().flatten() {
        if let Some(content) = module.get("content").and_then(Value::as_str) {
            let language = module
                .get("language")
                .and_then(Value::as_str)
                .and_then(script_lang);
            node.code(language, content, Who::Node, &format!("{item} › {name}"));
        }
    }
    if let Some(schema) = schema {
        node.links(schema, Who::Node, item);
    }
    node
}

/// What a flow reads: every module a run can execute (its steps, loop and branch bodies, AI
/// tools, failure and preprocessor modules), what the flow runner evaluates around them, and
/// its `flow_env`, which the runner resolves.
pub(super) fn flow_node(item: &str, value: &str, schema: Option<&Value>) -> Node {
    let mut node = Node::default();
    match serde_json::from_str::<FlowValue>(value) {
        Ok(flow) => {
            let modules = flow
                .modules
                .iter()
                .chain(flow.failure_module.as_deref())
                .chain(flow.preprocessor_module.as_deref());
            for module in modules {
                node.module(item, module);
            }
            if let Some(expr) = &flow.skip_expr {
                node.expr(expr, item);
            }
            for value in flow.flow_env.iter().flat_map(HashMap::values) {
                node.raw_links(value, Who::Node, item);
            }
        }
        Err(e) => node.errors.push(format!("{item}: not read: {e}")),
    }
    if let Some(schema) = schema {
        node.links(schema, Who::Node, item);
    }
    node
}

/// What an app reads: its inline scripts, the runnables it calls by path, the links in its
/// value, and a full-code app's frontend files, which call the API with the viewer's session.
pub(super) fn app_node(item: &str, value: &Value) -> Node {
    let mut node = Node::default();
    let inline = traverse_app_inline_scripts(value, None, &mut |script, id| {
        let source = labelled(item, None, id.as_deref().unwrap_or_default());
        node.code(script.language, &script.content, Who::Node, &source);
        Ok(())
    });
    if let Err(e) = inline {
        node.errors
            .push(format!("{item}: its inline scripts were not all read: {e}"));
    }
    let Value::Object(o) = value else {
        return node;
    };
    for (key, v) in o {
        match (key.as_str(), v) {
            ("files", Value::Object(files)) => {
                for (name, content) in files {
                    let Some(output) = content.as_str().and_then(|c| parse_app_file(name, c))
                    else {
                        continue;
                    };
                    node.parsed(output, Who::Viewer, &format!("{item} › {name}"));
                }
            }
            _ => node.app_value(item, v, item),
        }
    }
    node
}

pub(super) fn resource_node(item: &str, value: Option<&Value>) -> Node {
    let mut node = Node::default();
    if let Some(value) = value {
        node.links(value, Who::Node, item);
    }
    node
}

/// What a linked `ai_agent` resource reads when a step runs it: its tools, with the step's
/// `tool_inputs` bound as the worker binds them, and the links in the rest of its config,
/// which the step's job resolves.
pub(super) fn agent_node(item: &str, value: Option<&Value>, tool_inputs: Option<&str>) -> Node {
    let mut node = Node::default();
    let Some(Value::Object(config)) = value else {
        return node;
    };
    let mut tools = vec![];
    for (key, v) in config {
        if key != "tools" {
            node.links(v, Who::Node, item);
            continue;
        }
        // One by one, so a tool the scan cannot read hides none of the others.
        for tool in v.as_array().into_iter().flatten() {
            match AgentTool::deserialize(tool) {
                Ok(tool) => tools.push(tool),
                Err(e) => {
                    let id = tool.get("id").and_then(Value::as_str).unwrap_or_default();
                    let source = labelled(item, None, id);
                    node.errors.push(format!("{source}: not read: {e}"));
                }
            }
        }
    }
    let bound: ToolInputs = tool_inputs
        .and_then(|t| serde_json::from_str(t).ok())
        .unwrap_or_default();
    overlay_tool_inputs(&mut tools, &bound);
    node.tools(item, &tools);
    node
}

pub(super) fn item_runs_as(on_behalf_of: Option<String>) -> RunsAs {
    match on_behalf_of {
        Some(principal) => RunsAs::Account { principal: Some(principal) },
        None => RunsAs::Caller,
    }
}

/// Every runnable of an app runs as its policy's `on_behalf_of`, except in `viewer` mode. The
/// mode is read with the runtime's enum, so an unstated one is publisher.
pub(super) fn app_runs_as(policy: Option<&Value>) -> RunsAs {
    let field = |key: &str| policy.and_then(|p| p.get(key));
    let mode = field("execution_mode")
        .and_then(|mode| ExecutionMode::deserialize(mode).ok())
        .unwrap_or_default();
    match mode {
        ExecutionMode::Viewer => RunsAs::Caller,
        ExecutionMode::Publisher | ExecutionMode::Guest | ExecutionMode::Anonymous => {
            RunsAs::Account {
                principal: field("on_behalf_of")
                    .and_then(Value::as_str)
                    .map(str::to_string),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn script(path: &str) -> NodeKey {
        NodeKey::Script { path: path.to_string(), hash: None }
    }

    fn reads(node: &Node) -> Vec<(&str, Who)> {
        node.refs
            .iter()
            .filter_map(|r| match &r.target {
                Target::Item { path, .. } => Some((path.as_str(), r.who)),
                Target::Asset { .. } => None,
            })
            .collect()
    }

    #[test]
    fn steps_and_runnables_name_their_target_as_the_runtime_parses_it() {
        let targets = |node: Node| node.edges.into_iter().map(|e| e.target).collect::<Vec<_>>();
        let flow = serde_json::json!({"modules": [
            {"id": "a", "value": {"type": "script", "path": "/f/x/bot"}},
            {"id": "b", "value": {"type": "script", "path": "/hub/1/x"}},
        ]});
        assert_eq!(
            targets(flow_node("f/x/flow", &flow.to_string(), None)),
            vec![script("f/x/bot")]
        );
        let app = serde_json::json!({"runnables": [
            {"runType": "flow", "path": "/f/x/sub"},
            {"runType": "script", "path": "hub/1/x"},
        ]});
        assert_eq!(
            targets(app_node("f/x/app", &app)),
            vec![NodeKey::Flow("f/x/sub".to_string())]
        );
    }

    #[test]
    fn a_flow_reads_what_its_runner_evaluates_and_not_its_mocks() {
        let js = |expr: &str| serde_json::json!({"type": "javascript", "expr": expr});
        let flow = serde_json::json!({
            "modules": [
                {"id": "a", "value": {"type": "identity"},
                 "skip_if": {"expr": "variable('f/x/skip')"},
                 "mock": {"enabled": true, "return_value": {"db": "$res:f/x/mocked"}}},
                {"id": "b", "value": {"type": "forloopflow", "parallel": false,
                    "iterator": js("variable('f/x/items')"),
                    "modules": [{"id": "c", "value": {"type": "script", "path": "f/x/bot",
                        "input_transforms": {"db": {"type": "static", "value": "$res:f/x/db"}}}}]}},
            ],
            "failure_module": {"id": "failure", "value": {"type": "rawscript",
                "language": "deno", "content": "export function main() {}",
                "input_transforms": {"token": js("variable('f/x/alert')")}}},
            "flow_env": {"KEY": "$var:f/x/env"},
        });
        let node = flow_node("f/x/flow", &flow.to_string(), None);
        let mut got = reads(&node);
        got.sort_by_key(|(path, _)| *path);
        assert_eq!(
            got,
            vec![
                ("f/x/alert", Who::Node),
                ("f/x/db", Who::Edge(0)),
                ("f/x/env", Who::Node),
                ("f/x/items", Who::Node),
                ("f/x/skip", Who::Node),
            ]
        );
        assert!(node.errors.is_empty(), "{:?}", node.errors);
    }

    #[test]
    fn a_linked_agents_bound_tool_input_is_read_by_the_tool() {
        let flow = serde_json::json!({"modules": [{"id": "a", "value": {
            "type": "aiagent", "agent": "$res:f/x/agent", "input_transforms": {}, "tools": [],
            "tool_inputs": {"t": {"cred": {"type": "static", "value": "$res:f/x/secret"}}}}}]});
        let host = flow_node("f/x/flow", &flow.to_string(), None);
        assert!(reads(&host).iter().all(|(path, _)| *path != "f/x/secret"));
        let [Edge { target: NodeKey::Agent { tool_inputs, .. }, .. }] = &host.edges[..] else {
            panic!("expected one agent edge, got {:?}", host.edges);
        };

        let agent = serde_json::json!({"tools": [{"id": "t", "value": {
            "tool_type": "flowmodule", "type": "script", "path": "f/x/bot_tool",
            "input_transforms": {}}}]});
        let node = agent_node("f/x/agent", Some(&agent), tool_inputs.as_deref());
        assert_eq!(reads(&node), vec![("f/x/secret", Who::Edge(0))]);
    }
}
