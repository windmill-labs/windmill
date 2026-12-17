use std::collections::HashMap;

use anyhow::anyhow;
use serde::{Deserialize, Serialize};
use serde_json::json;
use windmill_parser::{Arg, MainArgSignature, ObjectProperty, ObjectType, Typ};
use yaml_rust::{Yaml, YamlEmitter, YamlLoader};

pub mod asset_parser;
pub use asset_parser::parse_assets;

pub mod dbt;
pub use dbt::{
    dbt_arg_schema, default_command as default_dbt_command, parse_dbt_descriptor, parse_dbt_sig,
    DbtDescriptor, DbtEngine, DbtTestBehavior, DBT_COMMANDS, DBT_COMMAND_ARG, DBT_COMMAND_LABEL,
    DBT_DEFAULT_WAREHOUSE,
};

/// Nodes that aliases may always add to a document set. `yaml_rust` deep-copies the
/// anchored node on every alias, so anchors that reference earlier anchors grow the
/// loaded tree exponentially in the number of nesting levels.
pub const MAX_ALIAS_EXPANDED_NODES: usize = 100_000;
/// Beyond [`MAX_ALIAS_EXPANDED_NODES`], aliases may add this many times the nodes written
/// in the document: heavy but linear reuse (a dereferenced OpenAPI spec expands about 6
/// times) loads, while nested anchors that double at each level do not.
pub const MAX_ALIAS_EXPANSION_RATIO: usize = 10;
pub const MAX_ALIAS_EXPANDED_NODES_ENV: &str = "YAML_MAX_ALIAS_EXPANDED_NODES";

fn max_alias_expanded_nodes() -> usize {
    static LIMIT: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
    *LIMIT.get_or_init(|| {
        std::env::var(MAX_ALIAS_EXPANDED_NODES_ENV)
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(MAX_ALIAS_EXPANDED_NODES)
    })
}

/// Deepest nesting of sequences and mappings a loaded document may have, aliases expanded.
/// Dropping, emitting and walking a `Yaml` tree recurse once per level on the caller's
/// thread, so this keeps every tree a loader hands out within a few hundred kilobytes of
/// stack. Ansible playbooks and requirement files nest well under 30 levels.
pub const MAX_NESTING: usize = 256;
pub const MAX_NESTING_ENV: &str = "YAML_MAX_NESTING";

fn max_nesting() -> usize {
    static LIMIT: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
    *LIMIT.get_or_init(|| {
        std::env::var(MAX_NESTING_ENV)
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(MAX_NESTING)
    })
}

/// Loads every document of `source` with `yaml_rust`, refusing input whose aliases
/// would add more than [`MAX_ALIAS_EXPANDED_NODES`] nodes (or the value of
/// [`MAX_ALIAS_EXPANDED_NODES_ENV`]) and more than [`MAX_ALIAS_EXPANSION_RATIO`] times the
/// nodes the document writes out, or that nests deeper than [`MAX_NESTING`]. Use it instead
/// of `YamlLoader::load_from_str` for any text a user supplies.
pub fn load_yaml_documents(source: &str) -> anyhow::Result<Vec<Yaml>> {
    check_alias_expansion(source, max_alias_expanded_nodes(), max_nesting())?;
    YamlLoader::load_from_str(source).map_err(|e| anyhow!("{e}"))
}

/// Walks the event stream without building the tree and counts the nodes each alias
/// would copy, stopping as soon as the total exceeds both `budget` and
/// [`MAX_ALIAS_EXPANSION_RATIO`] times the nodes seen so far. An anchor precedes its
/// aliases, so the nodes an alias copies have always been seen already.
fn check_alias_expansion(source: &str, budget: usize, max_nesting: usize) -> anyhow::Result<()> {
    use yaml_rust::parser::{Event, Parser};

    // Node count and height of every anchored node, by anchor id.
    let mut anchor_sizes: HashMap<usize, (usize, usize)> = HashMap::new();
    // Open sequences and mappings: (nodes so far, anchor id, height so far).
    let mut open: Vec<(usize, usize, usize)> = Vec::new();
    let mut alias_nodes: usize = 0;
    let mut written_nodes: usize = 0;
    let mut parser = Parser::new(source.chars());

    loop {
        let (event, _) = parser.next().map_err(|e| anyhow!("{e}"))?;
        let closed = match event {
            Event::StreamEnd => return Ok(()),
            Event::SequenceStart(aid) | Event::MappingStart(aid) => {
                written_nodes += 1;
                open.push((1, aid, 1));
                None
            }
            Event::SequenceEnd | Event::MappingEnd => open.pop(),
            Event::Scalar(_, _, aid, _) => {
                written_nodes += 1;
                Some((1, aid, 0))
            }
            Event::Alias(id) => {
                let (size, height) = anchor_sizes.get(&id).copied().unwrap_or((1, 0));
                alias_nodes = alias_nodes.saturating_add(size);
                let limit = budget.max(written_nodes.saturating_mul(MAX_ALIAS_EXPANSION_RATIO));
                if alias_nodes > limit {
                    return Err(anyhow!(
                        "YAML aliases expand to more than {limit} nodes, the larger of \
                         {budget} and {MAX_ALIAS_EXPANSION_RATIO} times the {written_nodes} \
                         nodes written so far: anchors that reference other anchors grow \
                         exponentially. Write the repeated content out, or use anchors that do \
                         not reference other anchors (an instance administrator can raise this \
                         limit)."
                    ));
                }
                Some((size, 0, height))
            }
            _ => None,
        };
        let Some((size, aid, height)) = closed else {
            if open.len() > max_nesting {
                return Err(nesting_error(max_nesting));
            }
            continue;
        };
        if open.len() + height > max_nesting {
            return Err(nesting_error(max_nesting));
        }
        if aid > 0 {
            anchor_sizes.insert(aid, (size, height));
        }
        if let Some(parent) = open.last_mut() {
            parent.0 = parent.0.saturating_add(size);
            parent.2 = parent.2.max(height + 1);
        }
    }
}

fn nesting_error(max_nesting: usize) -> anyhow::Error {
    anyhow!(
        "YAML nests sequences and mappings more than {max_nesting} levels deep, aliases \
         included. Flatten the document (an instance administrator can raise this limit)."
    )
}

pub fn parse_ansible_sig(inner_content: &str) -> anyhow::Result<MainArgSignature> {
    let docs =
        load_yaml_documents(inner_content).map_err(|e| anyhow!("Failed to parse yaml: {}", e))?;

    let mut delegating_to_git_repo = false;
    if let Some(Yaml::Hash(doc)) = docs.first() {
        if let Some(v) = doc.get(&Yaml::String("delegate_to_git_repo".to_string())) {
            delegating_to_git_repo = extract_delegate_to_git_repo_details(v).is_some();
        }
    }

    if docs.len() < 2 && !delegating_to_git_repo {
        return Ok(MainArgSignature {
            star_args: false,
            star_kwargs: false,
            args: vec![],
            auto_kind: None,
            has_preprocessor: None,
            ..Default::default()
        });
    }

    let mut args = vec![];
    if let Some(Yaml::Hash(doc)) = docs.first() {
        for (key, value) in doc {
            match key {
                Yaml::String(key) if key == "extra_vars" => {
                    if let Yaml::Hash(v) = &value {
                        for (key, arg) in v {
                            if let Yaml::String(arg_name) = key {
                                // if not then it is a static resource or var, so skip
                                // it will be fetched by the worker
                                if let ArgTyp::Typ(typ) = parse_ansible_arg_typ(arg) {
                                    let default = get_default_for_typ(&arg);
                                    args.push(Arg {
                                        name: arg_name.to_string(),
                                        otyp: None,
                                        typ,
                                        has_default: default.is_some(),
                                        default,
                                        oidx: None,
                                        otyp_inferred: false,
                                    })
                                }
                            }
                        }
                    }
                }
                Yaml::String(key) if key == "inventory" => {
                    for inv in parse_inventories(value)? {
                        if inv.pinned_resource.is_some() {
                            continue;
                        }
                        args.push(Arg {
                            name: inv.name,
                            otyp: None,
                            typ: Typ::Resource(inv.resource_type.unwrap_or("Unknown".to_string())),
                            has_default: inv.default.is_some(),
                            default: inv.default.map(|v| json!(format!("$res:{}", v))),
                            oidx: None,
                            otyp_inferred: false,
                        });
                    }
                }
                Yaml::String(key) if key == "additional_inventories" => {
                    for inv in parse_additional_inventories(value)? {
                        if let PreexistingAnsibleInventory::PassedInArgs(i) = inv {
                            args.push(Arg {
                                name: i.name,
                                otyp: None,
                                typ: Typ::List(Box::new(Typ::Str(i.options))),
                                has_default: false,
                                default: None,
                                oidx: None,
                                otyp_inferred: false,
                            });
                        }
                    }
                }
                _ => (),
            }
        }
    }
    Ok(MainArgSignature {
        star_args: false,
        star_kwargs: false,
        args,
        auto_kind: None,
        has_preprocessor: None,
        ..Default::default()
    })
}

fn get_default_for_typ(arg: &Yaml) -> Option<serde_json::Value> {
    if let Yaml::Hash(arg) = arg {
        if let Some(def) = arg.get(&Yaml::String("default".to_string())) {
            if let Some(Yaml::String(typ)) = arg.get(&Yaml::String("type".to_string())) {
                if let Yaml::String(path) = def {
                    if typ.as_str() == "windmill_resource" {
                        return Some(serde_json::Value::String(format!("$res:{}", path)));
                    }
                }
            }
            return Some(yaml_to_json(def));
        }
    }
    None
}

enum ArgTyp {
    Typ(Typ),
    StaticVar(String),
    StaticResource(String),
}

fn parse_ansible_arg_typ(arg: &Yaml) -> ArgTyp {
    if let Yaml::Hash(a) = arg {
        if let Some(Yaml::String(typ)) = a.get(&Yaml::String("type".to_string())) {
            if typ.as_str() == "windmill_variable" {
                if let Some(Yaml::String(variable_path)) =
                    a.get(&Yaml::String("variable".to_string()))
                {
                    return ArgTyp::StaticVar(variable_path.to_string());
                }
            }
            if typ.as_str() == "windmill_resource" {
                if let Some(Yaml::String(resource_path)) =
                    a.get(&Yaml::String("resource".to_string()))
                {
                    return ArgTyp::StaticResource(resource_path.to_string());
                }
            }
        }
    }
    ArgTyp::Typ(parse_ansible_typ(arg))
}

fn parse_ansible_typ(arg: &Yaml) -> Typ {
    if let Yaml::Hash(arg) = arg {
        if let Some(Yaml::String(typ)) = arg.get(&Yaml::String("type".to_string())) {
            match typ.as_ref() {
                "boolean" => Typ::Bool,
                "integer" => Typ::Int,
                "number" => Typ::Float,
                "string" => {
                    if let Some(Yaml::String(fmt)) = arg.get(&Yaml::String("format".to_string())) {
                        match fmt.as_ref() {
                            "date-time" | "datetime" => Typ::Datetime,
                            "email" => Typ::Email,
                            _ => Typ::Str(None),
                        }
                    } else {
                        Typ::Str(None)
                    }
                }
                "object" => {
                    if let Some(Yaml::Hash(props)) =
                        arg.get(&Yaml::String("properties".to_string()))
                    {
                        let mut prop_vec = vec![];
                        for (key, value) in props {
                            if let Yaml::String(key) = key {
                                prop_vec.push(ObjectProperty {
                                    key: key.clone(),
                                    typ: Box::new(parse_ansible_typ(value)),
                                })
                            }
                        }
                        Typ::Object(ObjectType::new(None, Some(prop_vec)))
                    } else {
                        Typ::Object(ObjectType::new(None, Some(vec![])))
                    }
                }
                "array" => {
                    if let Some(items) = arg.get(&Yaml::String("items".to_string())) {
                        Typ::List(Box::new(parse_ansible_typ(items)))
                    } else {
                        Typ::List(Box::new(Typ::Unknown))
                    }
                }
                "windmill_resource" => {
                    if let Some(Yaml::String(res_name)) =
                        arg.get(&Yaml::String("resource_type".to_string()))
                    {
                        Typ::Resource(res_name.clone())
                    } else {
                        Typ::Resource("".to_string())
                    }
                }
                _ => Typ::Unknown,
            }
        } else {
            Typ::Unknown
        }
    } else {
        Typ::Unknown
    }
}

/// `Option<()>` as a boolean: serde writes `Some(())` and `None` both as `null`.
mod opt_unit {
    use serde::{Deserialize, Deserializer, Serializer};

    pub fn serialize<S: Serializer>(v: &Option<()>, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_bool(v.is_some())
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Option<()>, D::Error> {
        Ok(bool::deserialize(d)?.then_some(()))
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AnsiblePlaybookOptions {
    // There are a lot more options
    // TODO: Add the options as customers require them
    // Add it here and then on the executors cmd_options
    pub verbosity: Option<String>,
    pub forks: Option<i64>,
    pub timeout: Option<i64>,
    #[serde(with = "opt_unit")]
    pub flush_cache: Option<()>,
    #[serde(with = "opt_unit")]
    pub force_handlers: Option<()>,
    pub limit: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum ResourceOrVariablePath {
    Resource(String),
    Variable(String),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FileResource {
    pub resource_path: ResourceOrVariablePath,
    pub target_path: String,
    pub mode: Option<u32>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AnsibleInventory {
    pub default: Option<String>,
    pub name: String,
    resource_type: Option<String>,
    pub pinned_resource: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum PreexistingAnsibleInventory {
    Static(String),
    PassedInArgs(InventoryFilenameListDefinition),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InventoryFilenameListDefinition {
    pub options: Option<Vec<String>>,
    pub name: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GitRepo {
    pub url: String,
    pub commit: Option<String>,
    pub branch: Option<String>,
    pub target_path: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DelegateToGitRepoDetails {
    pub resource: String,
    pub playbook: Option<String>,
    pub commit: Option<String>,
    pub inventories_location: Option<String>,
    pub vars_location: Option<String>,
    /// Path (relative to the cloned repo root) of an `ansible.cfg` to use as the
    /// effective config for the run. When set, Windmill points `ANSIBLE_CONFIG` at
    /// it so the repo's own settings (roles paths, inventory plugins, callbacks…)
    /// apply, and only injects the settings that depend on runtime state it alone
    /// controls (temp/home dirs, vault password) on top.
    pub ansible_cfg: Option<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub install_requirements: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AnsibleRequirements {
    pub python_reqs: Vec<String>,
    pub roles_and_collections: Option<String>,
    pub file_resources: Vec<FileResource>,
    pub inventories: Vec<AnsibleInventory>,
    pub additional_inventories: Vec<PreexistingAnsibleInventory>,
    pub vars: Vec<(String, String)>,
    pub resources: Vec<(String, String)>,
    pub options: AnsiblePlaybookOptions,
    pub vault_password: Option<String>,
    pub vault_id: Vec<String>,
    pub git_repos: Vec<GitRepo>,
    pub git_ssh_identity: Vec<String>,
    pub delegate_to_git_repo: Option<DelegateToGitRepoDetails>,
}

impl Default for AnsibleRequirements {
    fn default() -> Self {
        Self {
            python_reqs: vec![],
            roles_and_collections: None,
            file_resources: vec![],
            inventories: vec![],
            additional_inventories: vec![],
            vars: vec![],
            resources: vec![],
            options: AnsiblePlaybookOptions {
                verbosity: None,
                forks: None,
                timeout: None,
                flush_cache: None,
                force_handlers: None,
                limit: None,
            },
            vault_password: None,
            vault_id: vec![],
            git_repos: vec![],
            git_ssh_identity: vec![],
            delegate_to_git_repo: None,
        }
    }
}

fn parse_additional_inventories(
    inventory_yaml: &Yaml,
) -> anyhow::Result<Vec<PreexistingAnsibleInventory>> {
    if let Yaml::Array(arr) = inventory_yaml {
        let mut ret = vec![];
        let mut count = -1;
        for inv in arr {
            if let Yaml::String(inv_name) = inv {
                ret.push(PreexistingAnsibleInventory::Static(inv_name.clone()));
            } else if let Yaml::Hash(inv) = inv {
                if let Some(options) = inv.get(&Yaml::String("options".to_string())) {
                    let options = match options {
                        Yaml::Null => None,
                        Yaml::Array(elements) => Some(
                            elements
                                .iter()
                                .filter_map(|s| s.as_str().map(|s| s.to_string()))
                                .collect(),
                        ),
                        _ => continue,
                    };

                    let name = inv
                        .get(&Yaml::String("name".to_string()))
                        .and_then(|v| v.as_str())
                        .map(|s| s.to_string())
                        .unwrap_or_else(|| {
                            count += 1;
                            if count == 0 {
                                "Additional inventories".to_string()
                            } else {
                                format!("Additional inventories ({count})")
                            }
                        });

                    ret.push(PreexistingAnsibleInventory::PassedInArgs(
                        InventoryFilenameListDefinition { options, name },
                    ))
                }
            }
        }
        return Ok(ret);
    }
    return Err(anyhow!("Invalid inventory definition"));
}

fn parse_inventories(inventory_yaml: &Yaml) -> anyhow::Result<Vec<AnsibleInventory>> {
    if let Yaml::Array(arr) = inventory_yaml {
        let mut ret = vec![];
        for (i, inv) in arr.iter().enumerate() {
            if let Yaml::Hash(inv) = inv {
                let resource_type = inv
                    .get(&Yaml::String("resource_type".to_string()))
                    .and_then(|v| v.as_str())
                    .map(|s| s.to_string());

                let windmill_path = inv
                    .get(&Yaml::String("default".to_string()))
                    .and_then(|v| v.as_str())
                    .map(|s| s.to_string());

                let name = if i == 0 {
                    "inventory.ini".to_string()
                } else {
                    format!("inventory-{}.ini", i)
                };

                let name = inv
                    .get(&Yaml::String("name".to_string()))
                    .and_then(|v| v.as_str())
                    .unwrap_or(name.as_str())
                    .to_string();
                validate_file_path_chars(&name, "inventory `name`")?;

                let pin = inv
                    .get(&Yaml::String("resource".to_string()))
                    .and_then(|v| v.as_str())
                    .map(|s| s.to_string());

                ret.push(AnsibleInventory {
                    default: windmill_path,
                    name,
                    resource_type,
                    pinned_resource: pin,
                });
            }
        }
        return Ok(ret);
    }
    return Err(anyhow!("Invalid inventory definition"));
}

#[derive(Debug, Clone, Serialize)]
pub struct DelegateWithSSHAuth {
    delegate_to_git_repo_details: Option<DelegateToGitRepoDetails>,
    git_ssh_identity: Vec<String>,
}

pub fn parse_delegate_to_git_repo(inner_content: &str) -> anyhow::Result<DelegateWithSSHAuth> {
    let docs =
        load_yaml_documents(inner_content).map_err(|e| anyhow!("Failed to parse yaml: {}", e))?;

    let mut git_ssh_identity: Vec<String> = vec![];

    if let Some(Yaml::Hash(doc)) = docs.first() {
        if let Some(v) = doc.get(&Yaml::String("git_ssh_identity".to_string())) {
            let _ = extract_ssh_identity(&v, &mut git_ssh_identity);
        }
        if let Some(v) = doc.get(&Yaml::String("delegate_to_git_repo".to_string())) {
            return Ok(DelegateWithSSHAuth {
                delegate_to_git_repo_details: extract_delegate_to_git_repo_details(v),
                git_ssh_identity,
            });
        }
    }

    Ok(DelegateWithSSHAuth { delegate_to_git_repo_details: None, git_ssh_identity })
}

/// Each `vault_id` entry is interpolated verbatim into the generated `ansible.cfg`
/// (`vault_identity_list = <a>,<b>,...`). A newline or other config-meaningful
/// character would let a script inject arbitrary `[defaults]` directives (e.g.
/// `library`, `action_plugins`) and execute attacker-controlled code on the worker,
/// and a `,` would smuggle in an extra entry. Restrict entries to the `label@source`
/// charset so neither is possible.
pub fn validate_vault_id(value: &str) -> anyhow::Result<()> {
    let is_valid = !value.is_empty()
        && value
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-' | '/' | '@'));
    if !is_valid {
        return Err(anyhow!(
            "Invalid vault_id `{value}`: expected `label@filename` using only letters, digits and the characters `.`, `_`, `-`, `/`, `@`"
        ));
    }
    Ok(())
}

/// File `target`s and inventory `name`s become paths in the job dir and in the sandbox
/// profile's mount entries, so they are kept to characters that need no quoting there.
fn validate_file_path_chars(value: &str, field: &str) -> anyhow::Result<()> {
    if value.is_empty() {
        return Err(anyhow!("The {field} must not be empty"));
    }
    if let Some(c) = value
        .chars()
        .find(|c| c.is_control() || matches!(c, '"' | '\'' | '\\'))
    {
        return Err(anyhow!(
            "Invalid {field} {value:?}: quotes, backslashes and control characters are not allowed (found {c:?})"
        ));
    }
    Ok(())
}

/// Job-dir entries the sandboxed install steps write into (galaxy's install roots, its
/// staging dirs, the jails' disk-backed `/tmp`). The run sandbox mounts file targets from
/// the job dir after those steps, so a target is kept out of them.
const INSTALL_DIRS: &[&str] = &["roles", "ansible_collections", "jail_tmp"];
const INSTALL_DIR_PREFIX: &str = ".wm-";

/// The install dir that `path`, relative to the job dir, lies in, if any.
pub fn install_dir_of(path: &str) -> Option<String> {
    let mut parts: Vec<&str> = vec![];
    for part in path.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            p => parts.push(p),
        }
    }
    parts
        .first()
        .filter(|first| INSTALL_DIRS.contains(*first) || first.starts_with(INSTALL_DIR_PREFIX))
        .map(|first| first.to_string())
}

/// A file `target` or inventory `name` the worker writes in the job dir and binds into the
/// run sandbox, so it must stay out of the install dirs. Without the sandbox the playbook
/// reads the job dir directly, and a target there (a local role under `roles/`) is the
/// user's own; the worker applies this check only where the run is sandboxed.
pub fn check_file_target_install_dir(value: &str, field: &str) -> anyhow::Result<()> {
    if let Some(dir) = install_dir_of(value) {
        return Err(anyhow!(
            "Invalid {field} {value:?}: `{dir}/` is reserved for the roles and collections install, place the file outside it"
        ));
    }
    Ok(())
}

pub fn parse_ansible_reqs(
    inner_content: &str,
) -> anyhow::Result<(String, Option<AnsibleRequirements>, String)> {
    let mut logs = String::new();
    let docs =
        load_yaml_documents(inner_content).map_err(|e| anyhow!("Failed to parse yaml: {}", e))?;

    let mut ret = AnsibleRequirements::default();

    if let Some(Yaml::Hash(doc)) = docs.first() {
        if let Some(v) = doc.get(&Yaml::String("delegate_to_git_repo".to_string())) {
            ret.delegate_to_git_repo = extract_delegate_to_git_repo_details(v);
        }
    }

    if ret.delegate_to_git_repo.is_none() && docs.len() < 2 {
        return Ok((logs, None, inner_content.to_string()));
    }

    if let Some(Yaml::Hash(doc)) = docs.first() {
        for (key, value) in doc {
            match key {
                Yaml::String(key) if key == "dependencies" => {
                    if let Yaml::Hash(deps) = value {
                        if let Some(galaxy_requirements) =
                            deps.get(&Yaml::String("galaxy".to_string()))
                        {
                            let mut out_str = String::new();
                            let mut emitter = YamlEmitter::new(&mut out_str);
                            emitter.dump(galaxy_requirements)?;
                            ret.roles_and_collections = Some(out_str);
                        }
                        if let Some(Yaml::Array(py_reqs)) =
                            deps.get(&Yaml::String("python".to_string()))
                        {
                            ret.python_reqs = py_reqs
                                .iter()
                                .map(|d| d.as_str().map(|s| s.to_string()))
                                .filter_map(|x| x)
                                .collect();
                        }
                    }
                }
                Yaml::String(key) if key == "files" || key == "file_resources" => {
                    if let Yaml::Array(file_resources) = value {
                        let resources: anyhow::Result<Vec<FileResource>> =
                            file_resources.iter().map(parse_file_resource).collect();
                        ret.file_resources.append(&mut resources?);
                    }
                }
                Yaml::String(key) if key == "extra_vars" => {
                    if let Yaml::Hash(v) = &value {
                        for (key, arg) in v {
                            if let Yaml::String(arg_name) = key {
                                match parse_ansible_arg_typ(arg) {
                                    ArgTyp::StaticVar(p) => {
                                        ret.vars
                                            .push((arg_name.to_string(), format!("$var:{}", p)));
                                    }
                                    ArgTyp::StaticResource(p) => {
                                        ret.resources
                                            .push((arg_name.to_string(), format!("$res:{}", p)));
                                    }
                                    ArgTyp::Typ(_) => (),
                                }
                            }
                        }
                    }
                }
                Yaml::String(key) if key == "inventory" => {
                    ret.inventories.extend(parse_inventories(value)?);
                }
                Yaml::String(key) if key == "additional_inventories" => {
                    ret.additional_inventories
                        .extend(parse_additional_inventories(value)?);
                }
                Yaml::String(key) if key == "vault_password" => {
                    let Yaml::String(filename) = value else {
                        return Err(anyhow!(
                            "Vault Password File expects a String containing the file name"
                        ));
                    };
                    ret.vault_password = Some(filename.to_string());
                }
                Yaml::String(key) if key == "vault_id" => {
                    let Yaml::Array(filenames) = value else {
                        return Err(anyhow!("Vault ID field expects an array of strings in the format: `label@filename`"));
                    };

                    for f in filenames {
                        let Yaml::String(filename) = f else {
                            return Err(anyhow!("The elements of the vault_id field should be strings in the format: `label@filename`"));
                        };
                        validate_vault_id(filename)?;
                        ret.vault_id.push(filename.to_string());
                    }
                }
                Yaml::String(key) if key == "options" => {
                    if let Yaml::Array(opts) = &value {
                        ret.options = parse_ansible_options(opts);
                    }
                }
                Yaml::String(key) if key == "git_repos" => {
                    let Yaml::Array(repos) = &value else {
                        return Err(anyhow!("git_repos field expects an array of repos"));
                    };

                    for r in repos {
                        ret.git_repos.push(
                            parse_git_repo(r)
                                .map_err(|e| anyhow!("Failed to parse git repo: {e}"))?,
                        );
                    }
                }
                Yaml::String(key) if key == "git_ssh_identity" => {
                    extract_ssh_identity(&value, &mut ret.git_ssh_identity)?;
                }
                Yaml::String(key) if key == "delegate_to_git_repo" => {} // Skip this because it was already parsed before
                Yaml::String(key) => logs.push_str(&format!("\nUnknown field `{}`. Ignoring", key)),
                _ => (),
            }
        }
    }

    let mut out_str = String::new();
    let mut emitter = YamlEmitter::new(&mut out_str);

    for i in 1..docs.len() {
        emitter.dump(&docs[i])?;
    }
    Ok((logs, Some(ret), out_str))
}

fn extract_ssh_identity(value: &Yaml, ret: &mut Vec<String>) -> anyhow::Result<()> {
    let Yaml::Array(indentities) = value else {
        return Err(anyhow!(
            "git_ssh_identity expects an array of windmill variables (or secrets) containing ssh IDs"
        ));
    };

    for r in indentities {
        let Yaml::String(file_name) = r else {
            return Err(anyhow!(
                "Git ssh identity file must be a string path to a Windmill variable/secret"
            ));
        };

        ret.push(file_name.clone());
    }
    Ok(())
}

fn extract_delegate_to_git_repo_details(value: &Yaml) -> Option<DelegateToGitRepoDetails> {
    if let Yaml::Hash(v) = value {
        if let Some(resource) = v
            .get(&Yaml::String("resource".to_string()))
            .and_then(|s| s.as_str())
            .map(|s| s.to_string())
        {
            let playbook = v
                .get(&Yaml::String("playbook".to_string()))
                .and_then(|s| s.as_str())
                .map(|s| s.to_string());
            let commit = v
                .get(&Yaml::String("commit".to_string()))
                .and_then(|s| s.as_str())
                .map(|s| s.to_string());
            let inventories_location = v
                .get(&Yaml::String("inventories_location".to_string()))
                .and_then(|s| s.as_str())
                .map(|s| s.to_string());
            let vars_location = v
                .get(&Yaml::String("vars_location".to_string()))
                .and_then(|s| s.as_str())
                .map(|s| s.to_string());
            let ansible_cfg = v
                .get(&Yaml::String("ansible_cfg".to_string()))
                .and_then(|s| s.as_str())
                .map(|s| s.to_string());
            let install_requirements = v
                .get(&Yaml::String("install_requirements".to_string()))
                .and_then(|s| s.as_bool())
                .unwrap_or(false);

            return Some(DelegateToGitRepoDetails {
                resource,
                playbook,
                commit,
                inventories_location,
                vars_location,
                ansible_cfg,
                install_requirements,
            });
        }
    }
    return None;
}

/// A clone `target` must name a plain subdirectory of the job directory. Reject an empty or
/// `.`-only target (which would resolve to the job directory itself) and any `.git` path
/// component (any case), which would give the cloned subtree the shape of a git directory. The
/// worker re-checks this before each clone, so parsing and execution agree on what is allowed.
fn validate_git_repo_target(target: &str) -> anyhow::Result<()> {
    let trimmed = target.trim();
    if trimmed.is_empty() {
        return Err(anyhow!("git repo `target` must not be empty"));
    }
    let mut has_normal = false;
    for component in std::path::Path::new(trimmed).components() {
        if let std::path::Component::Normal(c) = component {
            has_normal = true;
            if c.to_string_lossy().eq_ignore_ascii_case(".git") {
                return Err(anyhow!(
                    "git repo `target` `{target}` must not contain a `.git` path component"
                ));
            }
        }
    }
    if !has_normal {
        return Err(anyhow!(
            "git repo `target` `{target}` must name a subdirectory of the job directory"
        ));
    }
    Ok(())
}

fn parse_git_repo(r: &Yaml) -> anyhow::Result<GitRepo> {
    let Yaml::Hash(repo) = r else {
        return Err(anyhow!("Should be a Map"));
    };

    let url = repo
        .get(&Yaml::String("url".to_string()))
        .and_then(|v| v.as_str())
        .map(|s| s.to_string())
        .ok_or(anyhow!("Expected `url` field"))?;

    let target_path = repo
        .get(&Yaml::String("target".to_string()))
        .and_then(|v| v.as_str())
        .map(|s| s.to_string())
        .ok_or(anyhow!(
            "Expected `target` field (target directory for cloning the repo)"
        ))?;
    validate_git_repo_target(&target_path)?;

    let branch = repo
        .get(&Yaml::String("branch".to_string()))
        .and_then(|v| v.as_str())
        .map(|s| s.to_string());

    let commit = repo
        .get(&Yaml::String("commit".to_string()))
        .and_then(|v| v.as_str())
        .map(|s| s.to_string());

    Ok(GitRepo { url, commit, branch, target_path })
}

fn parse_ansible_options(opts: &Vec<Yaml>) -> AnsiblePlaybookOptions {
    let mut ret = AnsiblePlaybookOptions {
        verbosity: None,
        forks: None,
        timeout: None,
        flush_cache: None,
        force_handlers: None,
        limit: None,
    };
    for opt in opts {
        if let Yaml::String(o) = opt {
            match o.as_str() {
                "flush_cache" => {
                    ret.flush_cache = Some(());
                }
                "force_handlers" => {
                    ret.force_handlers = Some(());
                }
                s if count_consecutive_vs(s) > 0 => {
                    ret.verbosity = Some("v".repeat(count_consecutive_vs(s).min(6)));
                }
                _ => (),
            }
        }
        if let Yaml::Hash(m) = opt {
            if let Some((Yaml::String(name), value)) = m.iter().last() {
                match name.as_str() {
                    "forks" => {
                        if let Yaml::Integer(count) = value {
                            ret.forks = Some(*count);
                        }
                    }
                    "timeout" => {
                        if let Yaml::Integer(timeout) = value {
                            ret.timeout = Some(*timeout);
                        }
                    }
                    "verbosity" => {
                        if let Yaml::String(verbosity) = value {
                            let c = count_consecutive_vs(verbosity);
                            if c > 0 && c <= 6 {
                                ret.verbosity = Some("v".repeat(c.min(6)));
                            }
                        }
                    }
                    "limit" => {
                        if let Yaml::String(limit) = value {
                            if !limit.is_empty() {
                                ret.limit = Some(limit.clone());
                            }
                        }
                    }
                    _ => (),
                }
            }
        }
    }

    ret
}

fn count_consecutive_vs(s: &str) -> usize {
    let mut max_count = 0;
    let mut current_count = 0;

    for c in s.chars() {
        if c == 'v' {
            current_count += 1;
            if current_count == 6 {
                return 6; // Stop early if we reach 6
            }
        } else {
            current_count = 0; // Reset count if the character is not 'v'
        }
        max_count = max_count.max(current_count);
    }

    max_count
}

fn parse_file_resource(yaml: &Yaml) -> anyhow::Result<FileResource> {
    if let Yaml::Hash(f) = yaml {
        let target_path = f
            .get(&Yaml::String("target".to_string()))
            .and_then(|x| x.as_str())
            .map(|x| x.to_string())
            .ok_or(anyhow!(
                "No `target` provided for the file. Please input a target path (only relative paths are allowed) where the ansible playbook can read this file.",
            ))?;
        validate_file_path_chars(&target_path, "file `target`")?;

        let mut mode = None;
        if let Some(u) = f.get(&Yaml::String("mode".to_string())) {
            let mode_val: u32 = match u {
                Yaml::Integer(u) => {
                    u.clone().try_into().map_err(|e| {
                        anyhow!(
                            "Invalid value for `mode` permissions property on targeted file to: {}, err: {e}",
                            target_path
                        )
                    })?
                }
                Yaml::String(s) => {
                    let val = if s.starts_with("0b") {
                        u32::from_str_radix(&s[2..], 2)
                    } else if s.starts_with("0o") {
                        u32::from_str_radix(&s[2..], 8)
                    } else if s.starts_with("0") {
                        u32::from_str_radix(&s[1..], 8)
                    } else {
                        u32::from_str_radix(s, 8)
                    };

                    val.map_err(|e| anyhow!("Error parsing permission mode value {s}: {e}"))?
                }
                _ => {
                    return Err(anyhow!("Invalid field in `mode`, expected integer like 0o644"));
                }
            };
            if mode_val <= 0o777 {
                mode = Some(mode_val);
            } else {
                return Err(anyhow!("The provided value for `mode` is too big. Make sure that you are using the octal prefix (0o), e.g. `mode: 0o644`"));
            }
        }

        if let Some(Yaml::String(resource_path)) = f.get(&Yaml::String("resource".to_string())) {
            return Ok(FileResource {
                resource_path: ResourceOrVariablePath::Resource(resource_path.clone()),
                target_path,
                mode,
            });
        }
        if let Some(Yaml::String(resource_path)) = f.get(&Yaml::String("variable".to_string())) {
            return Ok(FileResource {
                resource_path: ResourceOrVariablePath::Variable(resource_path.clone()),
                target_path,
                mode,
            });
        }
        return Err(anyhow!(
            "Files should have a `resource` or `variable` field that will be the contents of the local text file"
        ));
    }
    return Err(anyhow!("Invalid file resource: Should be a dictionary."));
}

fn yaml_to_json(yaml: &Yaml) -> serde_json::Value {
    match yaml {
        Yaml::Array(arr) => {
            let json_array: Vec<serde_json::Value> = arr.into_iter().map(yaml_to_json).collect();
            serde_json::Value::Array(json_array)
        }
        Yaml::Hash(hash) => {
            let json_object = hash
                .into_iter()
                .map(|(k, v)| {
                    let key = match k {
                        Yaml::String(s) => s.clone(),
                        _ => k.as_str().unwrap_or("").to_string(),
                    };
                    (key, yaml_to_json(v))
                })
                .collect();
            serde_json::Value::Object(json_object)
        }
        Yaml::String(s) => serde_json::Value::String(s.to_string()),
        Yaml::Integer(i) => serde_json::Value::Number(i.clone().into()),
        Yaml::Real(r) => serde_json::Value::Number(r.parse().unwrap_or(0.into())),
        Yaml::Boolean(b) => serde_json::Value::Bool(*b),
        Yaml::Null => serde_json::Value::Null,
        _ => serde_json::Value::Null,
    }
}

fn update_versions(
    section: &str,
    yaml: &mut Yaml,
    versions: &HashMap<String, String>,
) -> anyhow::Result<String> {
    let mut logs = String::new();

    let Yaml::Hash(ref mut m) = yaml else {
        return Err(anyhow!("{section} dependency should be a map"));
    };

    if let Some(Yaml::Array(elements)) = m.get_mut(&Yaml::String(section.to_string())) {
        for el in elements {
            let Yaml::Hash(ref mut h) = el else {
                return Err(anyhow!("{section} dependency element should be a map"));
            };

            if let Some(name) = h
                .get(&Yaml::String("name".to_string()))
                .and_then(|n| n.as_str())
            {
                if let Some(version) = versions.get(name) {
                    h.insert(
                        Yaml::String("version".to_string()),
                        Yaml::String(version.to_string()),
                    );
                } else {
                    logs.push_str(&format!("WARNING: {section} dependency `{name}` has no locked version, using the latest or system installed version.\n"));
                }
            } else {
                return Err(anyhow!(
                    "{section} dependency element: missing or invalid `name` field"
                ));
            }
        }
    }

    Ok(logs)
}

pub fn add_versions_to_requirements_yaml(
    input: &str,
    role_versions: &HashMap<String, String>,
    collection_versions: &HashMap<String, String>,
) -> anyhow::Result<(String, String)> {
    let mut docs = load_yaml_documents(input).map_err(|e| anyhow!("YAML parse error: {}", e))?;
    let doc = docs
        .first_mut()
        .ok_or_else(|| anyhow!("YAML parse error: empty document"))?;

    let mut logs = String::new();

    logs.push_str(
        &update_versions("roles", doc, role_versions)
            .map_err(|e| anyhow!("Error updating role versions: {e}"))?,
    );
    logs.push_str(
        &update_versions("collections", doc, collection_versions)
            .map_err(|e| anyhow!("Error updating collection versions: {e}"))?,
    );

    if !logs.is_empty() {
        logs.push_str("WARNING: You might want to try adding manual versions for these, otherwise there could be breaking changes on deployed scripts\n");
    }

    let mut out_str = String::new();
    {
        let mut emitter = YamlEmitter::new(&mut out_str);
        emitter
            .dump(doc)
            .map_err(|e| anyhow!("YAML emit error: {}", e))?;
    }

    Ok((out_str, logs))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nested_doubling_anchors_are_refused() {
        let mut doc = String::from("a0: &a0 [x, x]\n");
        for i in 1..30 {
            doc.push_str(&format!("a{i}: &a{i} [*a{}, *a{}]\n", i - 1, i - 1));
        }
        let script = format!("---\n{doc}---\n- hosts: all\n");
        let start = std::time::Instant::now();
        let err = parse_ansible_sig(&script).unwrap_err().to_string();
        assert!(err.contains("aliases expand"), "{err}");
        assert!(load_yaml_documents(&doc).is_err());
        assert!(start.elapsed() < std::time::Duration::from_secs(1));
    }

    #[test]
    fn nesting_is_counted_with_aliases_expanded() {
        let nested = |levels: usize| format!("{}x\n", "- ".repeat(levels));
        assert!(load_yaml_documents(&nested(MAX_NESTING)).is_ok());
        let err = load_yaml_documents(&nested(MAX_NESTING + 1)).unwrap_err();
        assert!(err.to_string().contains("more than 256 levels"), "{err}");

        let half = MAX_NESTING / 2;
        let anchored = |outer: usize| {
            format!(
                "a: &deep\n  {}x\nb:\n  {}*deep\n",
                "- ".repeat(half),
                "- ".repeat(outer)
            )
        };
        assert!(load_yaml_documents(&anchored(1)).is_ok());
        let err = load_yaml_documents(&anchored(half)).unwrap_err();
        assert!(err.to_string().contains("levels deep"), "{err}");
    }

    #[test]
    fn one_anchor_reused_by_many_entries_loads() {
        let fields: Vec<String> = (0..20).map(|i| format!("f{i}: v")).collect();
        let mut doc = format!("base: &base {{{}}}\n", fields.join(", "));
        for i in 0..4000 {
            doc.push_str(&format!("e{i}: {{name: n{i}, spec: *base}}\n"));
        }
        let docs = load_yaml_documents(&doc).unwrap();
        assert_eq!(docs[0]["e3999"]["spec"]["f19"].as_str(), Some("v"));
    }

    #[test]
    fn aliases_in_a_playbook_load_as_expanded() {
        let with_aliases = r#"
extra_vars:
  region: &region
    type: string
    default: eu-west-1
  backup_region: *region
  ports: &ports
    type: array
    default: [80, 443]
  admin_ports: *ports
---
- hosts: all
  vars: &common
    user: deploy
  tasks:
    - debug: { msg: "{{ region }}" }
- hosts: db
  vars: *common
"#;
        let expanded = r#"
extra_vars:
  region:
    type: string
    default: eu-west-1
  backup_region:
    type: string
    default: eu-west-1
  ports:
    type: array
    default: [80, 443]
  admin_ports:
    type: array
    default: [80, 443]
---
- hosts: all
  vars:
    user: deploy
  tasks:
    - debug: { msg: "{{ region }}" }
- hosts: db
  vars:
    user: deploy
"#;
        assert_eq!(
            load_yaml_documents(with_aliases).unwrap(),
            YamlLoader::load_from_str(expanded).unwrap()
        );
        let sig = parse_ansible_sig(with_aliases).unwrap();
        assert_eq!(sig.args.len(), 4);
        assert_eq!(
            format!("{:?}", sig),
            format!("{:?}", parse_ansible_sig(expanded).unwrap())
        );
    }

    #[test]
    fn file_target_and_inventory_name_with_quotes_are_rejected() {
        let script = |section: &str| format!("---\n{section}\n---\n- hosts: all\n");
        for section in [
            "files:\n  - variable: u/a/b\n    target: 'a\"b'",
            "files:\n  - variable: u/a/b\n    target: \"a\\nb\"",
            "files:\n  - variable: u/a/b\n    target: 'a\\b'",
            "inventory:\n  - name: \"inv'.ini\"",
        ] {
            assert!(parse_ansible_reqs(&script(section)).is_err(), "{section}");
        }
        for section in [
            "files:\n  - variable: u/a/b\n    target: conf/app settings.ini",
            "inventory:\n  - name: hosts/prod.ini",
        ] {
            assert!(parse_ansible_reqs(&script(section)).is_ok(), "{section}");
        }
    }

    #[test]
    fn file_target_in_an_install_dir_is_rejected() {
        let script = |section: &str| format!("---\n{section}\n---\n- hosts: all\n");
        for target in [
            "roles/x",
            "./roles/x/vars/main.yml",
            "a/../ansible_collections/ns/c/f",
            "ansible_collections",
            "jail_tmp/f",
            ".wm-galaxy-1/f",
        ] {
            assert!(
                check_file_target_install_dir(target, "target").is_err(),
                "{target}"
            );
            // Refused only where the run is sandboxed, which the parser does not know.
            let files = format!("files:\n  - variable: u/a/b\n    target: {target}");
            assert!(parse_ansible_reqs(&script(&files)).is_ok(), "{target}");
        }
        for target in [
            "roles.yml",
            "my_roles/x",
            "conf/roles/x",
            "ansible_collections.ini",
        ] {
            assert!(
                check_file_target_install_dir(target, "target").is_ok(),
                "{target}"
            );
        }
    }

    #[test]
    fn git_repo_target_must_be_a_plain_subdirectory() {
        for target in [
            ".git",
            "a/.git",
            "a/.GIT/b",
            "sub/.git/hooks",
            "",
            ".",
            "./",
        ] {
            assert!(validate_git_repo_target(target).is_err(), "{target:?}");
        }
        for target in ["repo", "a/b", "my.gitignore", ".github/x", "a/gitdir"] {
            assert!(validate_git_repo_target(target).is_ok(), "{target:?}");
        }
        let script = |target: &str| {
            format!("---\ngit_repos:\n  - url: https://example.com/r.git\n    target: '{target}'\n---\n- hosts: all\n")
        };
        assert!(parse_ansible_reqs(&script(".git")).is_err());
        assert!(parse_ansible_reqs(&script("repo")).is_ok());
    }

    #[test]
    fn test_parse_ansible_assets() {
        let p = r#"
---
inventory:
  - resource_type: ansible_inventory
    # You can pin an inventory to this script by hardcoding the resource path:
    # resource: u/user/your_resource
# - name: hcloud.yml
#   resource_type: dynamic_inventory

additional_inventories:
  - options: ["a", "b", "c"]

options:
  - verbosity: vvv

delegate_to_git_repo:
  resource: u/admin/git_reportino
  playbook: ./playbooks/playbook.yml
  commit: 7sh7dh73h7dhd299d91hd1hdh3d3hygh4372


# File resources will be written in the relative `target` location before
# running the playbook
files:
  - resource: u/user/fabulous_jinja_template
    target:  ./config_template.j2
  - variable: u/user/ssh_key
    target:  ./ssh_key
    mode: '0600'

# Define the arguments of the windmill script
extra_vars:
  world_qualifier:
    type: string

# If using Ansible Vault:
# vault_password: u/user/ansible_vault_password

dependencies:
  galaxy:
    collections:
      - name: community.general
      - name: community.vmware
    roles:
  python:
    - jmespath
---
- name: Echo
  hosts: 127.0.0.1
  connection: local
  vars:
    my_result:
      a: 2
      b: true
      c: "Hello"

  tasks:
  - name: Print debug message
    debug:
      msg: "Hello, {{world_qualifier}} world!"
  - name: Write variable my_result to result.json
    delegate_to: localhost
    copy:
      content: "{{ my_result | to_json }}"
      dest: result.json
"#;
        let a = parse_assets(p).unwrap().assets;
        println!("The resulting assets are: {}", a.len());

        let a = parse_ansible_reqs(p).unwrap();
        println!("The resulting reqs are: {:#?}", a);

        let a = parse_ansible_sig(p).unwrap();
        println!("The resulting sig is: {:#?}", a);

        let a = parse_delegate_to_git_repo(p).unwrap();
        println!("The resulting delegate_to_kit_repo is: {:#?}", a);
    }

    #[test]
    fn test_parse_options_limit() {
        let p = r#"
---
options:
  - vv
  - limit: webservers:!db1.example.com
  - forks: 5
---
- name: Test
  hosts: all
"#;
        let (_, reqs, _) = parse_ansible_reqs(p).unwrap();
        let opts = reqs.unwrap().options;
        assert_eq!(opts.limit.as_deref(), Some("webservers:!db1.example.com"));
        assert_eq!(opts.verbosity.as_deref(), Some("vv"));
        assert_eq!(opts.forks, Some(5));
    }

    #[test]
    fn test_parse_install_requirements_default_false() {
        let p = r#"
---
delegate_to_git_repo:
  resource: u/admin/repo
  playbook: site.yml
---
- name: Test
  hosts: all
"#;
        let (_, reqs, _) = parse_ansible_reqs(p).unwrap();
        let d = reqs.unwrap().delegate_to_git_repo.unwrap();
        assert!(!d.install_requirements);
        assert_eq!(d.playbook.as_deref(), Some("site.yml"));
    }

    #[test]
    fn test_parse_delegate_ansible_cfg() {
        let p = r#"
---
delegate_to_git_repo:
  resource: u/admin/repo
  playbook: site.yml
  ansible_cfg: config/ansible.cfg
---
- name: Test
  hosts: all
"#;
        let (_, reqs, _) = parse_ansible_reqs(p).unwrap();
        let d = reqs.unwrap().delegate_to_git_repo.unwrap();
        assert_eq!(d.ansible_cfg.as_deref(), Some("config/ansible.cfg"));
    }

    #[test]
    fn test_parse_delegate_ansible_cfg_absent() {
        let p = r#"
---
delegate_to_git_repo:
  resource: u/admin/repo
  playbook: site.yml
---
- name: Test
  hosts: all
"#;
        let (_, reqs, _) = parse_ansible_reqs(p).unwrap();
        let d = reqs.unwrap().delegate_to_git_repo.unwrap();
        assert_eq!(d.ansible_cfg, None);
    }

    #[test]
    fn test_parse_install_requirements_true() {
        let p = r#"
---
delegate_to_git_repo:
  resource: u/admin/repo
  playbook: "{{ playbook_name }}"
  inventories_location: "inventories/{{ env }}"
  install_requirements: true
---
- name: Test
  hosts: all
"#;
        let (_, reqs, _) = parse_ansible_reqs(p).unwrap();
        let d = reqs.unwrap().delegate_to_git_repo.unwrap();
        assert!(d.install_requirements);
        assert_eq!(d.playbook.as_deref(), Some("{{ playbook_name }}"));
        assert_eq!(
            d.inventories_location.as_deref(),
            Some("inventories/{{ env }}")
        );
    }

    #[test]
    fn test_parse_vault_id_valid() {
        let p = r#"
---
vault_id:
  - dev@vault_pass_dev.txt
  - prod@./secrets/prod-pass
---
- name: Test
  hosts: all
"#;
        let (_, reqs, _) = parse_ansible_reqs(p).unwrap();
        assert_eq!(
            reqs.unwrap().vault_id,
            vec![
                "dev@vault_pass_dev.txt".to_string(),
                "prod@./secrets/prod-pass".to_string()
            ]
        );
    }

    #[test]
    fn test_parse_vault_id_rejects_newline_injection() {
        let p = "---\nvault_id:\n  - \"default@/tmp/wm/x\\nlibrary = /tmp/wm/evil_modules\"\n---\n- name: Test\n  hosts: all\n";
        assert!(parse_ansible_reqs(p).is_err());
    }

    #[test]
    fn test_parse_vault_id_rejects_comma() {
        let p = r#"
---
vault_id:
  - "a@b,c@d"
---
- name: Test
  hosts: all
"#;
        assert!(parse_ansible_reqs(p).is_err());
    }

    #[test]
    fn test_validate_vault_id() {
        assert!(validate_vault_id("default@/tmp/wm/pass").is_ok());
        assert!(validate_vault_id("dev@pass.txt").is_ok());
        assert!(validate_vault_id("").is_err());
        assert!(validate_vault_id("a@b\nlibrary = /evil").is_err());
        assert!(validate_vault_id("a@b,c@d").is_err());
        assert!(validate_vault_id("a@b c").is_err());
        assert!(validate_vault_id("a@b=c").is_err());
    }
}
