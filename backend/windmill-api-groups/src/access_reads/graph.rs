/*
 * Author: Ruben Fiszel
 * Copyright: Windmill Labs, Inc 2026
 * This file and its contents are licensed under the AGPLv3 License.
 * Please see the included NOTICE for copyright information and
 * LICENSE-AGPL for a copy of the license.
 */

//! Reads everything a scanned item reaches, under the caller's RLS and scopes.
//!
//! What a script, flow or app version reads depends on its content alone, so it is cached by
//! version: a repeat scan reads which versions are current, and parses only the ones no scan has
//! read yet. A resource has no version and is read each time.

use std::{
    collections::{BTreeMap, HashMap},
    sync::{Arc, LazyLock},
};

use quick_cache::{sync::Cache, Weighter};
use serde_json::Value;
use windmill_api_auth::{check_scopes, ApiAuthed};
use windmill_common::{
    db::UserDB,
    error::{Error, Result},
    scripts::ScriptLang,
};

use super::{
    scan::{
        agent_node, app_node, app_runs_as, flow_node, item_runs_as, resource_node, script_node,
        Node, NodeKey,
    },
    RootKind, RunsAs,
};

/// How many steps, SDK runs and agents deep the scan follows. A resource link adds no level.
pub(super) const MAX_DEPTH: usize = 4;
/// How many items the scan reads besides the scanned one.
pub(super) const MAX_NODES: usize = 500;

static ROOT: NodeKey = NodeKey::Root;

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
enum Version {
    /// A script's hash.
    Script(i64),
    /// A `flow_version` id.
    Flow(i64),
    /// An `app_version` id.
    App(i64),
}

/// The workspace, the item's path (which labels what it reads) and its version.
type CacheKey = (String, String, Version);

#[derive(Clone)]
struct ReadsWeight;

impl Weighter<CacheKey, Arc<Node>> for ReadsWeight {
    fn weight(&self, _: &CacheKey, node: &Arc<Node>) -> u64 {
        (1 + node.refs.len() + node.edges.len() + node.errors.len()) as u64
    }
}

/// Single-sharded: quick_cache splits the weight budget across shards and refuses an entry
/// heavier than one shard's share, which would leave the largest flows uncached.
static READS: LazyLock<Cache<CacheKey, Arc<Node>, ReadsWeight>> = LazyLock::new(|| {
    let options = quick_cache::OptionsBuilder::new()
        .shards(1)
        .estimated_items_capacity(10_000)
        .weight_capacity(200_000)
        .build()
        .expect("every cache option is set");
    Cache::with_options(options, ReadsWeight, Default::default(), Default::default())
});

fn cache_key(w_id: &str, path: &str, version: Version) -> CacheKey {
    (w_id.to_string(), path.to_string(), version)
}

pub(super) enum Fetched {
    Node { node: Arc<Node>, on_behalf_of: Option<String> },
    Unreadable,
    TooDeep,
    OverBudget,
}

/// What the scanned item reaches, by key.
pub(super) struct Graph {
    pub(super) nodes: HashMap<NodeKey, Fetched>,
    /// The scanned item's own key, when it is saved: a reference back to it reaches the root,
    /// which may be unsaved content.
    pub(super) root_path: Option<NodeKey>,
}

impl Graph {
    pub(super) fn resolve<'a>(&self, key: &'a NodeKey) -> &'a NodeKey {
        if self.root_path.as_ref() == Some(key) {
            &ROOT
        } else {
            key
        }
    }

    pub(super) fn get(&self, key: &NodeKey) -> Option<&Fetched> {
        self.nodes.get(self.resolve(key))
    }

    fn queue(&self, node: &Node, depth: usize, pending: &mut Vec<(NodeKey, usize)>) {
        for edge in &node.edges {
            let depth = match edge.target {
                NodeKey::Resource(_) => depth,
                _ => depth + 1,
            };
            pending.push((self.resolve(&edge.target).clone(), depth));
        }
    }
}

struct ScriptHead {
    path: String,
    hash: i64,
    on_behalf_of: Option<String>,
}

struct FlowHead {
    path: String,
    on_behalf_of: Option<String>,
    version: Option<i64>,
}

struct ResourceRow {
    path: String,
    value: Option<Value>,
}

struct ScriptBody {
    hash: i64,
    path: String,
    language: ScriptLang,
    content: String,
    schema: Option<Value>,
    modules: Option<Value>,
}

struct FlowBody {
    id: i64,
    value: String,
    schema: Option<Value>,
}

/// One round's rows: which version of each item is current, and the content of the versions
/// the cache does not hold.
struct Round {
    latest: Vec<ScriptHead>,
    pinned: Vec<ScriptHead>,
    flows: Vec<FlowHead>,
    resources: Vec<ResourceRow>,
    script_bodies: Vec<ScriptBody>,
    flow_bodies: Vec<FlowBody>,
    cached: HashMap<Version, Arc<Node>>,
}

pub(super) fn join_error(e: tokio::task::JoinError) -> Error {
    Error::internal_err(format!("reading what an item reads failed: {e}"))
}

/// Fetches `keys` under the caller's RLS and scopes, in one transaction, and parses them.
async fn fetch_round(
    authed: &ApiAuthed,
    user_db: &UserDB,
    w_id: &str,
    keys: Vec<NodeKey>,
) -> Result<HashMap<NodeKey, Fetched>> {
    let mut fetched = HashMap::new();
    let (mut paths, mut hashes, mut flows, mut resources) = (vec![], vec![], vec![], vec![]);
    let mut wanted = vec![];
    for key in keys {
        let scope = match &key {
            NodeKey::Root => continue,
            NodeKey::Script { path, .. } => format!("scripts:read:{path}"),
            NodeKey::Flow(path) => format!("flows:read:{path}"),
            NodeKey::Resource(path) | NodeKey::Agent { path, .. } => {
                format!("resources:read:{path}")
            }
        };
        if check_scopes(authed, || scope).is_err() {
            fetched.insert(key, Fetched::Unreadable);
            continue;
        }
        match &key {
            NodeKey::Script { path, hash: None } => paths.push(path.clone()),
            NodeKey::Script { hash: Some(hash), .. } => hashes.push(*hash),
            NodeKey::Flow(path) => flows.push(path.clone()),
            NodeKey::Resource(path) | NodeKey::Agent { path, .. } => resources.push(path.clone()),
            NodeKey::Root => {}
        }
        wanted.push(key);
    }
    if wanted.is_empty() {
        return Ok(fetched);
    }

    let mut tx = user_db.clone().begin(authed).await?;
    let latest = if paths.is_empty() {
        vec![]
    } else {
        // The version a run by path starts: the newest with a lock, as
        // `get_latest_deployed_script_hash` picks it, else the newest.
        sqlx::query_as!(
            ScriptHead,
            r#"SELECT DISTINCT ON (path) path AS "path!", hash AS "hash!",
                on_behalf_of AS "on_behalf_of?"
            FROM script
            WHERE workspace_id = $1 AND path = ANY($2) AND deleted = false
            ORDER BY path, (lock IS NOT NULL AND lock_error_logs IS NULL) DESC, created_at DESC"#,
            w_id,
            &paths[..],
        )
        .fetch_all(&mut *tx)
        .await?
    };
    let pinned = if hashes.is_empty() {
        vec![]
    } else {
        sqlx::query_as!(
            ScriptHead,
            r#"SELECT path AS "path!", hash AS "hash!", on_behalf_of AS "on_behalf_of?"
            FROM script
            WHERE workspace_id = $1 AND hash = ANY($2) AND deleted = false"#,
            w_id,
            &hashes[..],
        )
        .fetch_all(&mut *tx)
        .await?
    };
    let flows = if flows.is_empty() {
        vec![]
    } else {
        sqlx::query_as!(
            FlowHead,
            r#"SELECT path AS "path!", on_behalf_of AS "on_behalf_of?",
                versions[array_upper(versions, 1)] AS "version?"
            FROM flow
            WHERE workspace_id = $1 AND path = ANY($2)"#,
            w_id,
            &flows[..],
        )
        .fetch_all(&mut *tx)
        .await?
    };
    let resources = if resources.is_empty() {
        vec![]
    } else {
        sqlx::query_as!(
            ResourceRow,
            r#"SELECT path AS "path!", value AS "value?"
            FROM resource
            WHERE workspace_id = $1 AND path = ANY($2)"#,
            w_id,
            &resources[..],
        )
        .fetch_all(&mut *tx)
        .await?
    };

    let mut cached = HashMap::new();
    let (mut new_scripts, mut new_flows) = (vec![], vec![]);
    for head in latest.iter().chain(&pinned) {
        let version = Version::Script(head.hash);
        match READS.get(&cache_key(w_id, &head.path, version)) {
            Some(node) => {
                cached.insert(version, node);
            }
            None => new_scripts.push(head.hash),
        }
    }
    for head in &flows {
        let Some(id) = head.version else { continue };
        let version = Version::Flow(id);
        match READS.get(&cache_key(w_id, &head.path, version)) {
            Some(node) => {
                cached.insert(version, node);
            }
            None => new_flows.push(id),
        }
    }
    new_scripts.sort_unstable();
    new_scripts.dedup();
    let script_bodies = if new_scripts.is_empty() {
        vec![]
    } else {
        sqlx::query_as!(
            ScriptBody,
            r#"SELECT hash AS "hash!", path AS "path!", language AS "language!: ScriptLang",
                content AS "content!", schema AS "schema?", modules AS "modules?"
            FROM script
            WHERE workspace_id = $1 AND hash = ANY($2)"#,
            w_id,
            &new_scripts[..],
        )
        .fetch_all(&mut *tx)
        .await?
    };
    let flow_bodies = if new_flows.is_empty() {
        vec![]
    } else {
        // As text, which parses straight into the typed flow.
        sqlx::query_as!(
            FlowBody,
            r#"SELECT id AS "id!", value::text AS "value!", schema AS "schema?"
            FROM flow_version
            WHERE workspace_id = $1 AND id = ANY($2)"#,
            w_id,
            &new_flows[..],
        )
        .fetch_all(&mut *tx)
        .await?
    };
    tx.commit().await?;

    let round = Round { latest, pinned, flows, resources, script_bodies, flow_bodies, cached };
    let w_id = w_id.to_string();
    let built = tokio::task::spawn_blocking(move || build_round(&w_id, wanted, round))
        .await
        .map_err(join_error)?;
    fetched.extend(built);
    Ok(fetched)
}

fn build_round(w_id: &str, wanted: Vec<NodeKey>, round: Round) -> Vec<(NodeKey, Fetched)> {
    let Round { latest, pinned, flows, resources, script_bodies, flow_bodies, mut cached } = round;
    for body in script_bodies {
        let node = Arc::new(script_node(
            &body.path,
            Some(body.language),
            &body.content,
            body.modules.as_ref(),
            body.schema.as_ref(),
        ));
        let version = Version::Script(body.hash);
        READS.insert(cache_key(w_id, &body.path, version), node.clone());
        cached.insert(version, node);
    }
    // Labelled by the flow's current path, which keys the cache.
    let flow_paths: HashMap<i64, &str> = flows
        .iter()
        .filter_map(|f| Some((f.version?, f.path.as_str())))
        .collect();
    for body in flow_bodies {
        let Some(path) = flow_paths.get(&body.id) else {
            continue;
        };
        let node = Arc::new(flow_node(path, &body.value, body.schema.as_ref()));
        let version = Version::Flow(body.id);
        READS.insert(cache_key(w_id, path, version), node.clone());
        cached.insert(version, node);
    }

    let latest: HashMap<&str, &ScriptHead> = latest.iter().map(|s| (s.path.as_str(), s)).collect();
    let pinned: HashMap<i64, &ScriptHead> = pinned.iter().map(|s| (s.hash, s)).collect();
    let flows: HashMap<&str, &FlowHead> = flows.iter().map(|f| (f.path.as_str(), f)).collect();
    let resources: HashMap<&str, &ResourceRow> =
        resources.iter().map(|r| (r.path.as_str(), r)).collect();
    let versioned = |version: Version, on_behalf_of: &Option<String>| {
        cached
            .get(&version)
            .map(|node| Fetched::Node { node: node.clone(), on_behalf_of: on_behalf_of.clone() })
    };
    let unversioned = |node: Node| Fetched::Node { node: Arc::new(node), on_behalf_of: None };
    wanted
        .into_iter()
        .map(|key| {
            let fetched = match &key {
                NodeKey::Script { path, hash: None } => latest
                    .get(path.as_str())
                    .and_then(|s| versioned(Version::Script(s.hash), &s.on_behalf_of)),
                // A hash of another path is no version of this one.
                NodeKey::Script { path, hash: Some(hash) } => pinned
                    .get(hash)
                    .filter(|s| &s.path == path)
                    .and_then(|s| versioned(Version::Script(s.hash), &s.on_behalf_of)),
                NodeKey::Flow(path) => flows
                    .get(path.as_str())
                    .and_then(|f| versioned(Version::Flow(f.version?), &f.on_behalf_of)),
                NodeKey::Resource(path) => resources
                    .get(path.as_str())
                    .map(|r| unversioned(resource_node(&r.path, r.value.as_ref()))),
                NodeKey::Agent { path, tool_inputs } => resources.get(path.as_str()).map(|r| {
                    unversioned(agent_node(
                        &r.path,
                        r.value.as_ref(),
                        tool_inputs.as_deref(),
                    ))
                }),
                NodeKey::Root => None,
            };
            (key, fetched.unwrap_or(Fetched::Unreadable))
        })
        .collect()
}

/// The saved item and who it runs as.
pub(super) async fn fetch_root(
    authed: &ApiAuthed,
    user_db: &UserDB,
    w_id: &str,
    kind: RootKind,
    path: &str,
) -> Result<(Arc<Node>, RunsAs)> {
    check_scopes(authed, || format!("{}s:read:{path}", kind.as_str()))?;
    let not_found = || Error::NotFound(format!("{} {path} not found", kind.as_str()));
    let key = match kind {
        RootKind::Script => NodeKey::Script { path: path.to_string(), hash: None },
        RootKind::Flow => NodeKey::Flow(path.to_string()),
        RootKind::App => {
            let mut tx = user_db.clone().begin(authed).await?;
            let app = sqlx::query!(
                r#"SELECT policy AS "policy!", versions[array_upper(versions, 1)] AS "version?"
                FROM app
                WHERE workspace_id = $1 AND path = $2"#,
                w_id,
                path,
            )
            .fetch_optional(&mut *tx)
            .await?
            .ok_or_else(not_found)?;
            let runs_as = app_runs_as(Some(&app.policy));
            let version = app.version.ok_or_else(not_found)?;
            let key = cache_key(w_id, path, Version::App(version));
            if let Some(node) = READS.get(&key) {
                tx.commit().await?;
                return Ok((node, runs_as));
            }
            let value = sqlx::query_scalar!(
                r#"SELECT value AS "value!" FROM app_version WHERE id = $1"#,
                version,
            )
            .fetch_optional(&mut *tx)
            .await?
            .ok_or_else(not_found)?;
            tx.commit().await?;
            let item = path.to_string();
            let node = tokio::task::spawn_blocking(move || app_node(&item, &value))
                .await
                .map_err(join_error)?;
            let node = Arc::new(node);
            READS.insert(key, node.clone());
            return Ok((node, runs_as));
        }
    };
    match fetch_round(authed, user_db, w_id, vec![key.clone()])
        .await?
        .remove(&key)
    {
        Some(Fetched::Node { node, on_behalf_of }) => Ok((node, item_runs_as(on_behalf_of))),
        _ => Err(not_found()),
    }
}

/// Reads everything the root reaches, one level per transaction.
pub(super) async fn fetch_graph(
    authed: &ApiAuthed,
    user_db: &UserDB,
    w_id: &str,
    root: Arc<Node>,
    runs_as: &RunsAs,
    root_path: Option<NodeKey>,
) -> Result<Graph> {
    let mut graph = Graph { nodes: HashMap::new(), root_path };
    let mut pending = vec![];
    graph.queue(&root, 0, &mut pending);
    // A step that runs the scanned item again runs it as its own account, as any step does.
    let on_behalf_of = match runs_as {
        RunsAs::Account { principal } => principal.clone(),
        RunsAs::Caller => None,
    };
    graph
        .nodes
        .insert(NodeKey::Root, Fetched::Node { node: root, on_behalf_of });
    let mut read = 0;
    while !pending.is_empty() {
        let mut batch: BTreeMap<NodeKey, usize> = BTreeMap::new();
        for (key, depth) in pending.drain(..) {
            if !graph.nodes.contains_key(&key) {
                let least = batch.entry(key).or_insert(depth);
                *least = (*least).min(depth);
            }
        }
        let mut wanted = vec![];
        for (key, depth) in batch {
            if depth > MAX_DEPTH {
                graph.nodes.insert(key, Fetched::TooDeep);
            } else if read >= MAX_NODES {
                graph.nodes.insert(key, Fetched::OverBudget);
            } else {
                read += 1;
                wanted.push((key, depth));
            }
        }
        if wanted.is_empty() {
            break;
        }
        let keys = wanted.iter().map(|(key, _)| key.clone()).collect();
        let mut fetched = fetch_round(authed, user_db, w_id, keys).await?;
        for (key, depth) in wanted {
            let node = fetched.remove(&key).unwrap_or(Fetched::Unreadable);
            if let Fetched::Node { node, .. } = &node {
                graph.queue(node, depth, &mut pending);
            }
            graph.nodes.insert(key, node);
        }
    }
    Ok(graph)
}
