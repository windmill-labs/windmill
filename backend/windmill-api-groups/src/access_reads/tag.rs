/*
 * Author: Ruben Fiszel
 * Copyright: Windmill Labs, Inc 2026
 * This file and its contents are licensed under the AGPLv3 License.
 * Please see the included NOTICE for copyright information and
 * LICENSE-AGPL for a copy of the license.
 */

//! Who performs each read: a change to who a flow step, an app runnable or a task runs as must
//! be mirrored here (`docs/access-reads.md`).

use std::collections::{BTreeMap, BTreeSet, HashSet};

use windmill_api_scripts::body_parse::{asset_parser::AssetKind, item_reference::ItemKind};

use super::{
    graph::{Fetched, Graph, MAX_DEPTH, MAX_NODES},
    scan::{NodeKey, Target, Who},
    Access, OtherAsset, Reader, Reference,
};

pub(super) struct Tagged {
    pub(super) references: Vec<Reference>,
    pub(super) others: Vec<OtherAsset>,
    pub(super) errors: Vec<String>,
}

fn performer(who: Who, reader: &Reader, runners: &[Reader]) -> Reader {
    match who {
        Who::Node => reader.clone(),
        Who::Viewer => Reader::Viewer,
        Who::Edge(i) => runners.get(i).cloned().unwrap_or_else(|| reader.clone()),
    }
}

/// Credits every read in `graph` to whoever performs it, starting from the root's runner.
pub(super) fn tag(graph: &Graph) -> Tagged {
    // Keyed by access too, so each source keeps what it does: the access view says which step
    // reads an item and which one writes it.
    let mut references: BTreeMap<(ItemKind, String, Reader, Access), BTreeSet<String>> =
        BTreeMap::new();
    let mut others: BTreeMap<(AssetKind, String, Reader), BTreeSet<String>> = BTreeMap::new();
    let (mut unreadable, mut too_deep, mut over_budget) =
        (BTreeSet::new(), BTreeSet::new(), BTreeSet::new());
    let mut node_errors = BTreeSet::new();
    let mut seen = HashSet::new();
    let mut stack = vec![(&NodeKey::Root, Reader::Root)];
    while let Some((key, reader)) = stack.pop() {
        if !seen.insert((key, reader.clone())) {
            continue;
        }
        let node = match graph.get(key) {
            Some(Fetched::Node { node, .. }) => node,
            Some(Fetched::TooDeep) => {
                too_deep.insert(key.path());
                continue;
            }
            Some(Fetched::OverBudget) => {
                over_budget.insert(key.path());
                continue;
            }
            Some(Fetched::Unreadable) | None => {
                unreadable.insert(key.path());
                continue;
            }
        };
        node_errors.extend(node.errors.iter());
        // Who runs each edge's target: its own account when the edge keeps it, else whoever
        // performs the edge.
        let mut runners: Vec<Reader> = Vec::with_capacity(node.edges.len());
        for edge in &node.edges {
            let by = performer(edge.who, &reader, &runners);
            let target = graph.resolve(&edge.target);
            let runner = match graph.get(target) {
                Some(Fetched::Node { on_behalf_of: Some(principal), .. }) if edge.keep_obo => {
                    Reader::Account { principal: principal.clone() }
                }
                _ => by,
            };
            stack.push((target, runner.clone()));
            runners.push(runner);
        }
        for local in &node.refs {
            let by = performer(local.who, &reader, &runners);
            match &local.target {
                Target::Item { kind, path, access } => {
                    references
                        .entry((*kind, path.clone(), by, *access))
                        .or_default()
                        .insert(local.source.clone());
                }
                Target::Asset { kind, path } => {
                    others
                        .entry((*kind, path.clone(), by))
                        .or_default()
                        .insert(local.source.clone());
                }
            }
        }
    }

    let mut errors: Vec<String> = node_errors.into_iter().cloned().collect();
    errors.extend(
        unreadable
            .iter()
            .map(|path| format!("{path}: not found or not readable")),
    );
    if !too_deep.is_empty() {
        let paths: Vec<&str> = too_deep.into_iter().collect();
        errors.push(format!(
            "Not followed past {MAX_DEPTH} levels: {}",
            paths.join(", ")
        ));
    }
    if !over_budget.is_empty() {
        errors.push(format!(
            "Stopped after reading {MAX_NODES} items: what {} more read is not listed",
            over_budget.len()
        ));
    }
    Tagged {
        references: references
            .into_iter()
            .map(|((kind, path, reader, access), sources)| Reference {
                kind,
                path,
                access,
                reader,
                sources: sources.into_iter().collect(),
                performer: None,
                held: None,
            })
            .collect(),
        others: others
            .into_iter()
            .map(|((kind, path, reader), sources)| OtherAsset {
                kind,
                path,
                reader,
                sources: sources.into_iter().collect(),
            })
            .collect(),
        errors,
    }
}

#[cfg(test)]
mod tests {
    use std::{collections::HashMap, sync::Arc};

    use super::*;
    use crate::access_reads::scan::{Edge, LocalRef, Node};

    fn item(kind: ItemKind, path: &str, access: Access, who: Who) -> LocalRef {
        LocalRef {
            target: Target::Item { kind, path: path.to_string(), access },
            who,
            source: path.to_string(),
        }
    }

    fn node(on_behalf_of: Option<&str>, refs: Vec<LocalRef>, edges: Vec<Edge>) -> Fetched {
        Fetched::Node {
            node: Arc::new(Node { refs, edges, errors: vec![] }),
            on_behalf_of: on_behalf_of.map(str::to_string),
        }
    }

    fn script(path: &str) -> NodeKey {
        NodeKey::Script { path: path.to_string(), hash: None }
    }

    fn edge(target: NodeKey, keep_obo: bool) -> Edge {
        Edge { target, keep_obo, who: Who::Node }
    }

    fn account(principal: &str) -> Reader {
        Reader::Account { principal: principal.to_string() }
    }

    #[test]
    fn tag_credits_each_read_to_whoever_performs_it() {
        use Access::*;
        use ItemKind::*;
        let nodes = HashMap::from([
            (
                NodeKey::Root,
                node(
                    None,
                    vec![
                        item(Variable, "f/x/front", Read, Who::Viewer),
                        // A static input of the step at `edges[0]`.
                        item(Resource, "f/x/input", Read, Who::Edge(0)),
                        item(Script, "f/x/runner", Run, Who::Node),
                    ],
                    vec![
                        // A flow step keeps the account its target runs as, an app runnable
                        // drops it.
                        edge(script("f/x/bot"), true),
                        edge(script("f/x/bot"), false),
                        edge(script("f/x/runner"), true),
                        edge(script("f/x/hidden"), true),
                        // The scanned item's own path is the root.
                        edge(script("f/x/self"), true),
                    ],
                ),
            ),
            (
                script("f/x/bot"),
                node(
                    Some("u/bot"),
                    vec![
                        item(Variable, "f/x/token", Read, Who::Node),
                        item(Resource, "f/x/state", Read, Who::Node),
                        item(Resource, "f/x/state", Write, Who::Node),
                    ],
                    vec![],
                ),
            ),
            (
                script("f/x/runner"),
                node(
                    Some("u/runner"),
                    vec![item(Variable, "f/x/runner_var", Read, Who::Node)],
                    vec![],
                ),
            ),
            (script("f/x/hidden"), Fetched::Unreadable),
        ]);
        let graph = Graph { nodes, root_path: Some(script("f/x/self")) };
        let tagged = tag(&graph);
        let got: Vec<_> = tagged
            .references
            .iter()
            .map(|r| (r.kind, r.path.as_str(), r.access, r.reader.clone()))
            .collect();
        assert_eq!(
            got,
            vec![
                (Resource, "f/x/input", Read, account("u/bot")),
                (Resource, "f/x/state", Read, Reader::Root),
                (Resource, "f/x/state", Write, Reader::Root),
                (Resource, "f/x/state", Read, account("u/bot")),
                (Resource, "f/x/state", Write, account("u/bot")),
                (Variable, "f/x/front", Read, Reader::Viewer),
                (Variable, "f/x/runner_var", Read, account("u/runner")),
                (Variable, "f/x/token", Read, Reader::Root),
                (Variable, "f/x/token", Read, account("u/bot")),
                (Script, "f/x/runner", Run, Reader::Root),
            ]
        );
        assert_eq!(tagged.errors, vec!["f/x/hidden: not found or not readable"]);
    }
}
