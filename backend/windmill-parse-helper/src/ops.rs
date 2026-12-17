//! What a helper process can be asked to parse, and what it answers. Every variant names one
//! parser entry point with its arguments; [`execute`] calls it, in the helper process or, when
//! parsing is not isolated, in the caller's.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};
use windmill_parser::asset_parser::{AssetKind, ParseAssetsOutput, ParseAssetsResult};
use windmill_parser::MainArgSignature;

use crate::wire::{Signature, YamlDocuments};

#[derive(Serialize, Deserialize, Debug)]
#[serde(tag = "op", rename_all = "snake_case")]
pub(crate) enum ParseOp {
    TsSignature {
        code: String,
        skip_dflt: bool,
        skip_params: bool,
        entrypoint: Option<String>,
    },
    TsImports {
        code: String,
        skip_type_only: bool,
    },
    TsRuntimeRelativeImports {
        code: String,
        path: String,
    },
    TsRemovePinnedImports {
        code: String,
    },
    TsRemovePinnedImportSpecifiers {
        code: String,
    },
    TsAssets {
        code: String,
    },
    PySignature {
        code: String,
        entrypoint: Option<String>,
        skip_params: bool,
    },
    PyAssets {
        code: String,
    },
    PyImports {
        code: String,
        path: String,
    },
    GoSignature {
        code: String,
    },
    GoImports {
        code: String,
    },
    SqlAssets {
        code: String,
    },
    SqlSdkAssets {
        kind: AssetKind,
        asset_name: String,
        schema: Option<String>,
        sql: String,
    },
    SqlIsSingleExpression {
        expr: String,
    },
    SqlIsSingleFunctionCall {
        expr: String,
    },
    SqlMeasureMayAggregate {
        expr: String,
    },
    SqlExprColumnIdents {
        expr: String,
    },
    AnsibleSignature {
        code: String,
    },
    AnsibleRequirements {
        code: String,
    },
    AnsibleAssets {
        code: String,
    },
    AddVersionsToRequirementsYaml {
        input: String,
        role_versions: HashMap<String, String>,
        collection_versions: HashMap<String, String>,
    },
    YamlDocuments {
        code: String,
    },
    DbtSignature {
        code: String,
    },
    DbtDescriptor {
        code: String,
    },
    DbtArgSchema {
        code: String,
    },
    PhpSignature {
        code: String,
        entrypoint: Option<String>,
    },
    RustSignature {
        code: String,
    },
    RustManifest {
        code: String,
    },
    NuSignature {
        code: String,
    },
    JavaSignature {
        code: String,
    },
    CsharpSignature {
        code: String,
    },
    RSignature {
        code: String,
    },
    RRequirements {
        code: String,
    },
    RSourceImports {
        code: String,
        script_path: String,
    },
    RComments {
        code: String,
    },
    RubySignature {
        code: String,
    },
    RubyRequirements {
        code: String,
    },
    YamlToJson {
        code: String,
        /// Reads tagged values as their value and skips keys that are not strings, instead of
        /// refusing the document, as a `serde_yml::Value` reader sees it.
        #[serde(default)]
        lenient: bool,
    },
    TsTranspile {
        code: String,
    },
    /// An operation registered by another crate with [`crate::register_extension`].
    Extension {
        name: String,
        input: String,
    },
}

impl ParseOp {
    pub(crate) fn name(&self) -> &'static str {
        match self {
            ParseOp::TsSignature { .. } => "ts_signature",
            ParseOp::TsImports { .. } => "ts_imports",
            ParseOp::TsRuntimeRelativeImports { .. } => "ts_runtime_relative_imports",
            ParseOp::TsRemovePinnedImports { .. } => "ts_remove_pinned_imports",
            ParseOp::TsRemovePinnedImportSpecifiers { .. } => "ts_remove_pinned_import_specifiers",
            ParseOp::TsAssets { .. } => "ts_assets",
            ParseOp::PySignature { .. } => "py_signature",
            ParseOp::PyAssets { .. } => "py_assets",
            ParseOp::PyImports { .. } => "py_imports",
            ParseOp::GoSignature { .. } => "go_signature",
            ParseOp::GoImports { .. } => "go_imports",
            ParseOp::SqlAssets { .. } => "sql_assets",
            ParseOp::SqlSdkAssets { .. } => "sql_sdk_assets",
            ParseOp::SqlIsSingleExpression { .. } => "sql_is_single_expression",
            ParseOp::SqlIsSingleFunctionCall { .. } => "sql_is_single_function_call",
            ParseOp::SqlMeasureMayAggregate { .. } => "sql_measure_may_aggregate",
            ParseOp::SqlExprColumnIdents { .. } => "sql_expr_column_idents",
            ParseOp::AnsibleSignature { .. } => "ansible_signature",
            ParseOp::AnsibleRequirements { .. } => "ansible_requirements",
            ParseOp::AnsibleAssets { .. } => "ansible_assets",
            ParseOp::AddVersionsToRequirementsYaml { .. } => "add_versions_to_requirements_yaml",
            ParseOp::YamlDocuments { .. } => "yaml_documents",
            ParseOp::DbtSignature { .. } => "dbt_signature",
            ParseOp::DbtDescriptor { .. } => "dbt_descriptor",
            ParseOp::DbtArgSchema { .. } => "dbt_arg_schema",
            ParseOp::PhpSignature { .. } => "php_signature",
            ParseOp::RustSignature { .. } => "rust_signature",
            ParseOp::RustManifest { .. } => "rust_manifest",
            ParseOp::NuSignature { .. } => "nu_signature",
            ParseOp::JavaSignature { .. } => "java_signature",
            ParseOp::CsharpSignature { .. } => "csharp_signature",
            ParseOp::RSignature { .. } => "r_signature",
            ParseOp::RRequirements { .. } => "r_requirements",
            ParseOp::RSourceImports { .. } => "r_source_imports",
            ParseOp::RComments { .. } => "r_comments",
            ParseOp::RubySignature { .. } => "ruby_signature",
            ParseOp::RubyRequirements { .. } => "ruby_requirements",
            ParseOp::YamlToJson { .. } => "yaml_to_json",
            ParseOp::TsTranspile { .. } => "ts_transpile",
            ParseOp::Extension { .. } => "extension",
        }
    }

    /// Bytes of member text the request carries, for logs.
    pub(crate) fn input_len(&self) -> usize {
        match self {
            ParseOp::TsSignature { code, .. }
            | ParseOp::TsImports { code, .. }
            | ParseOp::TsRuntimeRelativeImports { code, .. }
            | ParseOp::TsRemovePinnedImports { code }
            | ParseOp::TsRemovePinnedImportSpecifiers { code }
            | ParseOp::TsAssets { code }
            | ParseOp::PySignature { code, .. }
            | ParseOp::PyAssets { code }
            | ParseOp::PyImports { code, .. }
            | ParseOp::GoSignature { code }
            | ParseOp::GoImports { code }
            | ParseOp::SqlAssets { code }
            | ParseOp::AnsibleSignature { code }
            | ParseOp::AnsibleRequirements { code }
            | ParseOp::AnsibleAssets { code }
            | ParseOp::YamlDocuments { code }
            | ParseOp::DbtSignature { code }
            | ParseOp::DbtDescriptor { code }
            | ParseOp::DbtArgSchema { code }
            | ParseOp::PhpSignature { code, .. }
            | ParseOp::RustSignature { code }
            | ParseOp::RustManifest { code }
            | ParseOp::NuSignature { code }
            | ParseOp::JavaSignature { code }
            | ParseOp::CsharpSignature { code }
            | ParseOp::RSignature { code }
            | ParseOp::RRequirements { code }
            | ParseOp::RSourceImports { code, .. }
            | ParseOp::RComments { code }
            | ParseOp::RubySignature { code }
            | ParseOp::RubyRequirements { code }
            | ParseOp::YamlToJson { code, .. }
            | ParseOp::TsTranspile { code } => code.len(),
            ParseOp::Extension { input, .. } => input.len(),
            ParseOp::SqlSdkAssets { sql, .. } => sql.len(),
            ParseOp::SqlIsSingleExpression { expr }
            | ParseOp::SqlIsSingleFunctionCall { expr }
            | ParseOp::SqlMeasureMayAggregate { expr }
            | ParseOp::SqlExprColumnIdents { expr } => expr.len(),
            ParseOp::AddVersionsToRequirementsYaml { input, .. } => input.len(),
        }
    }
}

#[derive(Serialize, Deserialize, Debug)]
#[serde(tag = "out", content = "value", rename_all = "snake_case")]
pub(crate) enum ParseOutput {
    Signature(Signature),
    Strings(Vec<String>),
    Text(String),
    TextPair(String, String),
    Bool(bool),
    Assets(ParseAssetsOutput),
    AssetResults(Option<Vec<ParseAssetsResult>>),
    #[cfg(feature = "python")]
    PyImports(Vec<windmill_parser_py::imports::NImport>),
    #[cfg(feature = "rlang")]
    RSourceImports(Vec<windmill_parser_r::RSourceImport>),
    AnsibleRequirements(
        String,
        Option<windmill_parser_yaml::AnsibleRequirements>,
        String,
    ),
    YamlDocuments(YamlDocuments),
    DbtDescriptor(windmill_parser_yaml::dbt::DbtDescriptor),
    Json(serde_json::Value),
    #[cfg(feature = "java")]
    JavaSignature {
        is_public: bool,
        returns_void: bool,
        class_name: Option<String>,
        main_sig: Signature,
    },
    #[cfg(feature = "csharp")]
    CsharpSignature {
        is_async: bool,
        is_public: bool,
        returns_void: bool,
        class_name: Option<String>,
        main_sig: Signature,
    },
}

/// The chain of an error, outermost context first, so that the caller can rebuild an error that
/// displays as the original did.
pub(crate) type ErrorChain = Vec<String>;

pub(crate) fn error_chain(e: &anyhow::Error) -> ErrorChain {
    e.chain().map(|c| c.to_string()).collect()
}

pub(crate) fn rebuild_error(chain: ErrorChain) -> anyhow::Error {
    let mut it = chain.into_iter().rev();
    let mut err = anyhow::Error::msg(it.next().unwrap_or_default());
    for ctx in it {
        err = err.context(ctx);
    }
    err
}

fn sig(r: anyhow::Result<MainArgSignature>) -> anyhow::Result<ParseOutput> {
    r.map(|s| ParseOutput::Signature(Signature::from(s)))
}

#[cfg(not(all(
    feature = "python",
    feature = "php",
    feature = "rust",
    feature = "nu",
    feature = "java",
    feature = "csharp",
    feature = "ruby",
    feature = "rlang"
)))]
fn not_built(language: &str) -> anyhow::Result<ParseOutput> {
    Err(anyhow::anyhow!(
        "{language} is not supported by this build (missing the `{language}` feature)"
    ))
}

/// Runs the parser `op` names.
pub(crate) fn execute(op: ParseOp) -> Result<ParseOutput, ErrorChain> {
    use ParseOp::*;
    let r: anyhow::Result<ParseOutput> = match op {
        TsSignature { code, skip_dflt, skip_params, entrypoint } => sig(
            windmill_parser_ts::parse_deno_signature(&code, skip_dflt, skip_params, entrypoint),
        ),
        TsImports { code, skip_type_only } => {
            windmill_parser_ts::parse_expr_for_imports(&code, skip_type_only)
                .map(ParseOutput::Strings)
        }
        TsRuntimeRelativeImports { code, path } => {
            windmill_parser_ts::parse_runtime_relative_imports(&code, &path)
                .map(ParseOutput::Strings)
        }
        TsRemovePinnedImports { code } => {
            windmill_parser_ts::remove_pinned_imports(&code).map(ParseOutput::Text)
        }
        TsRemovePinnedImportSpecifiers { code } => {
            windmill_parser_ts::remove_pinned_import_specifiers(&code).map(ParseOutput::Text)
        }
        TsAssets { code } => windmill_parser_ts_asset::parse_assets(&code).map(ParseOutput::Assets),
        #[cfg(feature = "python")]
        PySignature { code, entrypoint, skip_params } => sig(
            windmill_parser_py::parse_python_signature(&code, entrypoint, skip_params),
        ),
        #[cfg(feature = "python")]
        PyAssets { code } => windmill_parser_py_asset::parse_assets(&code).map(ParseOutput::Assets),
        #[cfg(feature = "python")]
        PyImports { code, path } => {
            windmill_parser_py::imports::parse_code_for_imports(&code, &path)
                .map(ParseOutput::PyImports)
        }
        #[cfg(not(feature = "python"))]
        PySignature { .. } | PyAssets { .. } | PyImports { .. } => not_built("python"),
        GoSignature { code } => sig(windmill_parser_go::parse_go_sig(&code)),
        GoImports { code } => windmill_parser_go::parse_go_imports(&code).map(ParseOutput::Strings),
        SqlAssets { code } => {
            windmill_parser_sql_asset::parse_assets(&code).map(ParseOutput::Assets)
        }
        SqlSdkAssets { kind, asset_name, schema, sql } => {
            windmill_parser_sql_asset::parse_wmill_sdk_sql_assets(
                kind,
                &asset_name,
                schema.as_deref(),
                &sql,
            )
            .map(ParseOutput::AssetResults)
        }
        SqlIsSingleExpression { expr } => Ok(ParseOutput::Bool(
            windmill_parser_sql_asset::is_single_sql_expression(&expr),
        )),
        SqlIsSingleFunctionCall { expr } => Ok(ParseOutput::Bool(
            windmill_parser_sql_asset::is_single_function_call(&expr),
        )),
        SqlMeasureMayAggregate { expr } => Ok(ParseOutput::Bool(
            windmill_parser_sql_asset::measure_expr_may_aggregate(&expr),
        )),
        SqlExprColumnIdents { expr } => Ok(ParseOutput::Strings(
            windmill_parser_sql_asset::extract_expr_column_idents(&expr),
        )),
        AnsibleSignature { code } => sig(windmill_parser_yaml::parse_ansible_sig(&code)),
        AnsibleRequirements { code } => windmill_parser_yaml::parse_ansible_reqs(&code)
            .map(|(logs, reqs, playbook)| ParseOutput::AnsibleRequirements(logs, reqs, playbook)),
        AnsibleAssets { code } => {
            windmill_parser_yaml::parse_assets(&code).map(ParseOutput::Assets)
        }
        AddVersionsToRequirementsYaml { input, role_versions, collection_versions } => {
            windmill_parser_yaml::add_versions_to_requirements_yaml(
                &input,
                &role_versions,
                &collection_versions,
            )
            .map(|(a, b)| ParseOutput::TextPair(a, b))
        }
        YamlDocuments { code } => windmill_parser_yaml::load_yaml_documents(&code)
            .map(|docs| ParseOutput::YamlDocuments(crate::wire::YamlDocuments::from_docs(&docs))),
        DbtSignature { code } => sig(windmill_parser_yaml::parse_dbt_sig(&code)),
        DbtDescriptor { code } => {
            windmill_parser_yaml::parse_dbt_descriptor(&code).map(ParseOutput::DbtDescriptor)
        }
        DbtArgSchema { code } => windmill_parser_yaml::dbt_arg_schema(&code).map(ParseOutput::Json),
        #[cfg(feature = "php")]
        PhpSignature { code, entrypoint } => {
            sig(windmill_parser_php::parse_php_signature(&code, entrypoint))
        }
        #[cfg(not(feature = "php"))]
        PhpSignature { .. } => not_built("php"),
        #[cfg(feature = "rust")]
        RustSignature { code } => sig(windmill_parser_rust::parse_rust_signature(&code)),
        #[cfg(feature = "rust")]
        RustManifest { code } => {
            windmill_parser_rust::parse_rust_deps_into_manifest(&code).map(ParseOutput::Text)
        }
        #[cfg(not(feature = "rust"))]
        RustSignature { .. } | RustManifest { .. } => not_built("rust"),
        #[cfg(feature = "nu")]
        NuSignature { code } => sig(windmill_parser_nu::parse_nu_signature(&code)),
        #[cfg(not(feature = "nu"))]
        NuSignature { .. } => not_built("nu"),
        #[cfg(feature = "java")]
        JavaSignature { code } => {
            windmill_parser_java::parse_java_sig_meta(&code).map(|m| ParseOutput::JavaSignature {
                is_public: m.is_public,
                returns_void: m.returns_void,
                class_name: m.class_name,
                main_sig: Signature::from(m.main_sig),
            })
        }
        #[cfg(not(feature = "java"))]
        JavaSignature { .. } => not_built("java"),
        #[cfg(feature = "csharp")]
        CsharpSignature { code } => windmill_parser_csharp::parse_csharp_sig_meta(&code).map(|m| {
            ParseOutput::CsharpSignature {
                is_async: m.is_async,
                is_public: m.is_public,
                returns_void: m.returns_void,
                class_name: m.class_name,
                main_sig: Signature::from(m.main_sig),
            }
        }),
        #[cfg(not(feature = "csharp"))]
        CsharpSignature { .. } => not_built("csharp"),
        #[cfg(feature = "rlang")]
        RSignature { code } => sig(windmill_parser_r::parse_r_signature(&code)),
        #[cfg(feature = "rlang")]
        RRequirements { code } => {
            windmill_parser_r::parse_r_requirements(&code).map(ParseOutput::Text)
        }
        #[cfg(feature = "rlang")]
        RSourceImports { code, script_path } => {
            windmill_parser_r::parse_r_source_imports(&code, &script_path)
                .map(ParseOutput::RSourceImports)
        }
        #[cfg(feature = "rlang")]
        RComments { code } => windmill_parser_r::parse_r_comments(&code).map(ParseOutput::Strings),
        #[cfg(not(feature = "rlang"))]
        RSignature { .. } | RRequirements { .. } | RSourceImports { .. } | RComments { .. } => {
            not_built("rlang")
        }
        #[cfg(feature = "ruby")]
        RubySignature { code } => sig(windmill_parser_ruby::parse_ruby_signature(&code)),
        #[cfg(feature = "ruby")]
        RubyRequirements { code } => {
            windmill_parser_ruby::parse_ruby_requirements(&code).map(ParseOutput::Text)
        }
        #[cfg(not(feature = "ruby"))]
        RubySignature { .. } | RubyRequirements { .. } => not_built("ruby"),
        YamlToJson { code, lenient: false } => serde_yml::from_str::<serde_json::Value>(&code)
            .map(ParseOutput::Json)
            .map_err(anyhow::Error::from),
        YamlToJson { code, lenient: true } => serde_yml::from_str::<serde_yml::Value>(&code)
            .map(|v| ParseOutput::Json(yaml_as_json(v)))
            .map_err(anyhow::Error::from),
        #[cfg(feature = "nativets")]
        TsTranspile { code } => crate::transpile::transpile_ts(code).map(ParseOutput::Text),
        #[cfg(not(feature = "nativets"))]
        TsTranspile { .. } => Err(anyhow::anyhow!(
            "TypeScript transpiling is not supported by this build (missing the `deno_core` \
             feature)"
        )),
        Extension { name, input } => match crate::extension(&name) {
            Some(run) => run(&input)
                .map(ParseOutput::Text)
                .map_err(anyhow::Error::msg),
            None => Err(anyhow::anyhow!("no operation named {name:?} in this process")),
        },
    };
    r.map_err(|e| error_chain(&e))
}

fn yaml_as_json(v: serde_yml::Value) -> serde_json::Value {
    use serde_yml::Value as Y;
    match v {
        Y::Null => serde_json::Value::Null,
        Y::Bool(b) => b.into(),
        Y::Number(n) => serde_json::to_value(n).unwrap_or(serde_json::Value::Null),
        Y::String(s) => s.into(),
        Y::Sequence(items) => items.into_iter().map(yaml_as_json).collect(),
        Y::Mapping(m) => m
            .into_iter()
            .filter_map(|(k, v)| match k {
                Y::String(k) => Some((k, yaml_as_json(v))),
                _ => None,
            })
            .collect::<serde_json::Map<_, _>>()
            .into(),
        Y::Tagged(t) => yaml_as_json(t.value),
    }
}
