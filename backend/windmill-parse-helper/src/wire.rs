//! Shapes that carry a parser's result across the process boundary exactly.

use serde::{Deserialize, Serialize};
use windmill_parser::MainArgSignature;
use yaml_rust::yaml::{Array, Hash};
use yaml_rust::Yaml;

/// A signature as JSON, plus which arguments default to `null`: `Arg::default` serializes
/// `Some(Value::Null)` and `None` alike, and the two mean different things to its readers.
#[derive(Serialize, Deserialize, Debug)]
pub(crate) struct Signature {
    sig: MainArgSignature,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    null_defaults: Vec<usize>,
}

impl From<MainArgSignature> for Signature {
    fn from(sig: MainArgSignature) -> Self {
        let null_defaults = sig
            .args
            .iter()
            .enumerate()
            .filter(|(_, a)| matches!(a.default, Some(serde_json::Value::Null)))
            .map(|(i, _)| i)
            .collect();
        Signature { sig, null_defaults }
    }
}

impl From<Signature> for MainArgSignature {
    fn from(w: Signature) -> Self {
        let mut sig = w.sig;
        for i in w.null_defaults {
            if let Some(arg) = sig.args.get_mut(i) {
                arg.default = Some(serde_json::Value::Null);
            }
        }
        sig
    }
}

/// YAML documents as a flat list of nodes, children before their parent, so that neither side
/// recurses once per nesting level to carry them.
#[derive(Serialize, Deserialize, Debug)]
pub(crate) struct YamlDocuments {
    nodes: Vec<YamlNode>,
    roots: Vec<usize>,
}

#[derive(Serialize, Deserialize, Debug)]
enum YamlNode {
    Real(String),
    Integer(i64),
    String(String),
    Boolean(bool),
    Array(Vec<usize>),
    Hash(Vec<(usize, usize)>),
    Alias(usize),
    Null,
    BadValue,
}

impl YamlDocuments {
    pub(crate) fn from_docs(docs: &[Yaml]) -> Self {
        let mut nodes = Vec::new();
        let roots = docs.iter().map(|d| push_node(d, &mut nodes)).collect();
        YamlDocuments { nodes, roots }
    }

    pub(crate) fn into_docs(self) -> anyhow::Result<Vec<Yaml>> {
        let mut built: Vec<Option<Yaml>> = Vec::with_capacity(self.nodes.len());
        let take = |built: &mut Vec<Option<Yaml>>, i: usize| -> anyhow::Result<Yaml> {
            built
                .get_mut(i)
                .and_then(Option::take)
                .ok_or_else(|| anyhow::anyhow!("malformed yaml documents from the parser process"))
        };
        for node in self.nodes {
            let y = match node {
                YamlNode::Real(s) => Yaml::Real(s),
                YamlNode::Integer(i) => Yaml::Integer(i),
                YamlNode::String(s) => Yaml::String(s),
                YamlNode::Boolean(b) => Yaml::Boolean(b),
                YamlNode::Array(items) => {
                    let mut a = Array::with_capacity(items.len());
                    for i in items {
                        a.push(take(&mut built, i)?);
                    }
                    Yaml::Array(a)
                }
                YamlNode::Hash(entries) => {
                    let mut h = Hash::new();
                    for (k, v) in entries {
                        let k = take(&mut built, k)?;
                        let v = take(&mut built, v)?;
                        h.insert(k, v);
                    }
                    Yaml::Hash(h)
                }
                YamlNode::Alias(a) => Yaml::Alias(a),
                YamlNode::Null => Yaml::Null,
                YamlNode::BadValue => Yaml::BadValue,
            };
            built.push(Some(y));
        }
        self.roots
            .into_iter()
            .map(|i| take(&mut built, i))
            .collect()
    }
}

/// Appends `doc` and everything under it to `nodes` in post-order, with an explicit stack.
fn push_node(doc: &Yaml, nodes: &mut Vec<YamlNode>) -> usize {
    enum Step<'a> {
        Enter(&'a Yaml),
        Exit(&'a Yaml, usize),
    }
    let mut stack = vec![Step::Enter(doc)];
    // Indices of finished nodes, consumed by their parent in order.
    let mut done: Vec<usize> = Vec::new();
    while let Some(step) = stack.pop() {
        match step {
            Step::Enter(y) => match y {
                Yaml::Array(items) => {
                    stack.push(Step::Exit(y, done.len()));
                    for item in items.iter().rev() {
                        stack.push(Step::Enter(item));
                    }
                }
                Yaml::Hash(h) => {
                    stack.push(Step::Exit(y, done.len()));
                    for (k, v) in h.iter().rev() {
                        stack.push(Step::Enter(v));
                        stack.push(Step::Enter(k));
                    }
                }
                leaf => {
                    nodes.push(match leaf {
                        Yaml::Real(s) => YamlNode::Real(s.clone()),
                        Yaml::Integer(i) => YamlNode::Integer(*i),
                        Yaml::String(s) => YamlNode::String(s.clone()),
                        Yaml::Boolean(b) => YamlNode::Boolean(*b),
                        Yaml::Alias(a) => YamlNode::Alias(*a),
                        Yaml::Null => YamlNode::Null,
                        _ => YamlNode::BadValue,
                    });
                    done.push(nodes.len() - 1);
                }
            },
            Step::Exit(y, start) => {
                let children = done.split_off(start);
                nodes.push(match y {
                    Yaml::Array(_) => YamlNode::Array(children),
                    _ => YamlNode::Hash(children.chunks(2).map(|kv| (kv[0], kv[1])).collect()),
                });
                done.push(nodes.len() - 1);
            }
        }
    }
    done.pop().unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn yaml_documents_round_trip() {
        let src = "a: [1, 2.5, x, {b: null, c: true}]\n---\n- &k v\n- *k\n- {[1]: 2}\n";
        let docs = yaml_rust::YamlLoader::load_from_str(src).unwrap();
        let back = YamlDocuments::from_docs(&docs).into_docs().unwrap();
        assert_eq!(docs, back);
    }
}
