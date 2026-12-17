//! One function per parser entry point. Each has an async form, which never blocks a runtime
//! thread on a helper, and a `_blocking` form for synchronous callers.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use windmill_parser::asset_parser::{AssetKind, ParseAssetsOutput, ParseAssetsResult};
use windmill_parser::MainArgSignature;
use yaml_rust::Yaml;

use crate::config::config;
use crate::ops::{execute, rebuild_error, ParseOp, ParseOutput};
use std::future::Future;

use crate::{pool, OwnedCtx, ParseCtx};

/// Owns everything it needs, so the future is `Send + 'static` whatever the caller borrowed.
async fn dispatch(
    ctx: OwnedCtx,
    op: ParseOp,
    deadline: Option<Instant>,
) -> anyhow::Result<ParseOutput> {
    if !pool::isolated() {
        return execute(op).map_err(rebuild_error);
    }
    tokio::task::spawn_blocking(move || dispatch_blocking(&ctx.borrow(), op, deadline))
        .await
        .map_err(|e| anyhow::anyhow!("the parse did not complete: {e}"))?
}

fn dispatch_blocking(
    ctx: &ParseCtx<'_>,
    op: ParseOp,
    deadline: Option<Instant>,
) -> anyhow::Result<ParseOutput> {
    if !pool::isolated() {
        return execute(op).map_err(rebuild_error);
    }
    // A synchronous caller on a runtime thread hands that thread's other tasks to the rest of
    // the runtime while it waits, rather than holding them for up to the parse timeout.
    let call = || pool::call(op, ctx, deadline, pool::CallOpts::default());
    let answer = match tokio::runtime::Handle::try_current() {
        Ok(h) if h.runtime_flavor() == tokio::runtime::RuntimeFlavor::MultiThread => {
            tokio::task::block_in_place(call)
        }
        _ => call(),
    };
    answer_of(answer)
}

fn answer_of(answer: Result<crate::protocol::Response, pool::Failure>) -> anyhow::Result<ParseOutput> {
    match answer {
        Ok(Ok(out)) => Ok(out),
        Ok(Err(chain)) => Err(rebuild_error(chain)),
        Err(failure) => Err(anyhow::Error::new(ParseStopped {
            message: failure.message(config()),
            transient: failure.is_transient(),
            time_limit: matches!(
                failure,
                pool::Failure::Timeout(_) | pool::Failure::Remembered(_)
            ),
            size_limit: matches!(
                failure,
                pool::Failure::RequestTooLarge(_) | pool::Failure::ResponseTooLarge(_)
            ),
        })),
    }
}

/// Runs the operation registered as `name` on `input` in a helper process, stopped past
/// `limit`, answering what it asks for with `host`. Blocks; call it off the async runtime's
/// threads. Only with helper processes ([`is_isolated`](crate::is_isolated)).
pub fn call_extension_blocking(
    ctx: &ParseCtx<'_>,
    name: &str,
    input: String,
    limit: Duration,
    host: &mut (dyn FnMut(&str, &str) -> String + Send),
) -> anyhow::Result<String> {
    if !pool::isolated() {
        anyhow::bail!("{name} runs only in helper processes, which are not enabled");
    }
    let op = ParseOp::Extension { name: name.to_string(), input };
    let opts = pool::CallOpts { limit: Some(limit), host: Some(host) };
    text(answer_of(pool::call(op, ctx, None, opts))?)
}

/// The parse was stopped before the parser answered: it ran over a limit, its process died, or
/// no process was free. Distinct from the parser refusing the source, which callers may
/// tolerate where this must fail the request.
#[derive(Debug)]
pub struct ParseStopped {
    message: String,
    transient: bool,
    time_limit: bool,
    size_limit: bool,
}

impl ParseStopped {
    /// Whether the same source may parse when tried again (the pool was busy, or the request's
    /// budget ran out), as opposed to a stop this source causes every time.
    pub fn is_transient(&self) -> bool {
        self.transient
    }

    /// Whether the operation itself ran past its wall-clock limit (now, or a short while ago
    /// for the same input), as opposed to waiting, a crash or its caller's budget.
    pub fn is_time_limit(&self) -> bool {
        self.time_limit
    }

    /// Whether the input or the answer was refused for its size: the same input is refused
    /// every time.
    pub fn is_size_limit(&self) -> bool {
        self.size_limit
    }
}

impl std::fmt::Display for ParseStopped {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for ParseStopped {}

/// Whether `e` is a [`ParseStopped`].
pub fn is_stopped(e: &anyhow::Error) -> bool {
    e.downcast_ref::<ParseStopped>().is_some()
}

/// The time all the parses made for one request may take together, waiting for a helper
/// included. A parse still running when it is spent is stopped, and every later one fails at
/// once, so a request that parses many member-written fragments holds helpers for this long at
/// most.
#[derive(Clone, Copy, Debug)]
pub struct Budget {
    deadline: Instant,
    total: Duration,
}

impl Budget {
    pub fn new(total: Duration) -> Self {
        Budget { deadline: Instant::now() + total, total }
    }

    pub fn total(&self) -> Duration {
        self.total
    }

    pub fn is_spent(&self) -> bool {
        Instant::now() >= self.deadline
    }
}

fn unexpected(out: ParseOutput) -> anyhow::Error {
    anyhow::anyhow!("unexpected answer from the parser process: {out:?}")
}

fn signature(out: ParseOutput) -> anyhow::Result<MainArgSignature> {
    match out {
        ParseOutput::Signature(s) => Ok(s.into()),
        o => Err(unexpected(o)),
    }
}

fn strings(out: ParseOutput) -> anyhow::Result<Vec<String>> {
    match out {
        ParseOutput::Strings(s) => Ok(s),
        o => Err(unexpected(o)),
    }
}

fn text(out: ParseOutput) -> anyhow::Result<String> {
    match out {
        ParseOutput::Text(s) => Ok(s),
        o => Err(unexpected(o)),
    }
}

fn text_pair(out: ParseOutput) -> anyhow::Result<(String, String)> {
    match out {
        ParseOutput::TextPair(a, b) => Ok((a, b)),
        o => Err(unexpected(o)),
    }
}

fn boolean(out: ParseOutput) -> anyhow::Result<bool> {
    match out {
        ParseOutput::Bool(b) => Ok(b),
        o => Err(unexpected(o)),
    }
}

fn assets(out: ParseOutput) -> anyhow::Result<ParseAssetsOutput> {
    match out {
        ParseOutput::Assets(a) => Ok(a),
        o => Err(unexpected(o)),
    }
}

fn asset_results(out: ParseOutput) -> anyhow::Result<Option<Vec<ParseAssetsResult>>> {
    match out {
        ParseOutput::AssetResults(a) => Ok(a),
        o => Err(unexpected(o)),
    }
}

/// Defines `$name` (async) and `$blocking` for one entry point: `$op` builds the request from
/// the arguments, `$conv` reads the answer.
macro_rules! entry {
    ($(#[$doc:meta])* $name:ident, $blocking:ident ($($arg:ident : $ty:ty),* $(,)?) -> $ret:ty = $op:expr, $conv:expr) => {
        $(#[$doc])*
        pub fn $name(
            ctx: &ParseCtx<'_>,
            $($arg: $ty),*
        ) -> impl Future<Output = anyhow::Result<$ret>> + Send + 'static {
            let answer = dispatch(ctx.owned(), $op, None);
            async move { $conv(answer.await?) }
        }
        $(#[$doc])*
        pub fn $blocking(ctx: &ParseCtx<'_>, $($arg: $ty),*) -> anyhow::Result<$ret> {
            $conv(dispatch_blocking(ctx, $op, None)?)
        }
    };
}

entry!(
    /// `windmill_parser_ts::parse_deno_signature`.
    ts_signature, ts_signature_blocking(
        code: &str,
        skip_dflt: bool,
        skip_params: bool,
        entrypoint: Option<String>,
    ) -> MainArgSignature = ParseOp::TsSignature {
        code: code.to_string(),
        skip_dflt,
        skip_params,
        entrypoint,
    },
    signature
);

entry!(
    /// `windmill_parser_ts::parse_expr_for_imports`.
    ts_imports, ts_imports_blocking(code: &str, skip_type_only: bool) -> Vec<String> =
        ParseOp::TsImports { code: code.to_string(), skip_type_only },
    strings
);

entry!(
    /// `windmill_parser_ts::parse_runtime_relative_imports`.
    ts_runtime_relative_imports, ts_runtime_relative_imports_blocking(code: &str, path: &str)
        -> Vec<String> =
        ParseOp::TsRuntimeRelativeImports { code: code.to_string(), path: path.to_string() },
    strings
);

entry!(
    /// `windmill_parser_ts::remove_pinned_imports`.
    ts_remove_pinned_imports, ts_remove_pinned_imports_blocking(code: &str) -> String =
        ParseOp::TsRemovePinnedImports { code: code.to_string() },
    text
);

entry!(
    /// `windmill_parser_ts::remove_pinned_import_specifiers`.
    ts_remove_pinned_import_specifiers, ts_remove_pinned_import_specifiers_blocking(code: &str)
        -> String = ParseOp::TsRemovePinnedImportSpecifiers { code: code.to_string() },
    text
);

entry!(
    /// `windmill_parser_ts_asset::parse_assets`.
    ts_assets, ts_assets_blocking(code: &str) -> ParseAssetsOutput =
        ParseOp::TsAssets { code: code.to_string() },
    assets
);

entry!(
    /// `windmill_parser_py::parse_python_signature`.
    py_signature, py_signature_blocking(
        code: &str,
        entrypoint: Option<String>,
        skip_params: bool,
    ) -> MainArgSignature = ParseOp::PySignature {
        code: code.to_string(),
        entrypoint,
        skip_params,
    },
    signature
);

entry!(
    /// `windmill_parser_py_asset::parse_assets`.
    py_assets, py_assets_blocking(code: &str) -> ParseAssetsOutput =
        ParseOp::PyAssets { code: code.to_string() },
    assets
);

#[cfg(feature = "python")]
entry!(
    /// `windmill_parser_py::imports::parse_code_for_imports`.
    py_imports, py_imports_blocking(code: &str, path: &str)
        -> Vec<windmill_parser_py::imports::NImport> =
        ParseOp::PyImports { code: code.to_string(), path: path.to_string() },
    |out| match out {
        ParseOutput::PyImports(i) => Ok(i),
        o => Err(unexpected(o)),
    }
);

/// `windmill_parser_py::imports::parse_relative_imports`.
#[cfg(feature = "python")]
pub fn py_relative_imports(
    ctx: &ParseCtx<'_>,
    code: &str,
    path: &str,
) -> impl Future<Output = anyhow::Result<Vec<String>>> + Send + 'static {
    let imports = py_imports(ctx, code, path);
    async move { Ok(relative_only(imports.await?)) }
}

/// `windmill_parser_py::imports::parse_relative_imports`.
#[cfg(feature = "python")]
pub fn py_relative_imports_blocking(
    ctx: &ParseCtx<'_>,
    code: &str,
    path: &str,
) -> anyhow::Result<Vec<String>> {
    Ok(relative_only(py_imports_blocking(ctx, code, path)?))
}

#[cfg(feature = "python")]
fn relative_only(imports: Vec<windmill_parser_py::imports::NImport>) -> Vec<String> {
    imports
        .into_iter()
        .filter_map(|i| match i {
            windmill_parser_py::imports::NImport::Relative(p) => Some(p),
            _ => None,
        })
        .collect()
}

entry!(
    /// `windmill_parser_go::parse_go_sig`.
    go_signature, go_signature_blocking(code: &str) -> MainArgSignature =
        ParseOp::GoSignature { code: code.to_string() },
    signature
);

entry!(
    /// `windmill_parser_go::parse_go_imports`.
    go_imports, go_imports_blocking(code: &str) -> Vec<String> =
        ParseOp::GoImports { code: code.to_string() },
    strings
);

entry!(
    /// `windmill_parser_sql_asset::parse_assets`.
    sql_assets, sql_assets_blocking(code: &str) -> ParseAssetsOutput =
        ParseOp::SqlAssets { code: code.to_string() },
    assets
);

entry!(
    /// `windmill_parser_sql_asset::parse_wmill_sdk_sql_assets`.
    sql_sdk_assets, sql_sdk_assets_blocking(
        kind: AssetKind,
        asset_name: &str,
        schema: Option<&str>,
        sql: &str,
    ) -> Option<Vec<ParseAssetsResult>> = ParseOp::SqlSdkAssets {
        kind,
        asset_name: asset_name.to_string(),
        schema: schema.map(str::to_string),
        sql: sql.to_string(),
    },
    asset_results
);

/// Defines a best-effort SQL expression check: `$fallback` when the expression cannot be parsed,
/// whether the parser refused it or its helper was stopped, as the parser itself answers for an
/// expression over its limits. `$within` runs the check against a request's [`Budget`] and
/// returns a stopped parse as an error instead of the fallback, so a request that checks many
/// expressions can report that it stopped.
macro_rules! sql_check {
    ($(#[$doc:meta])* $name:ident, $blocking:ident, $within:ident, $variant:ident, $ret:ty, $conv:expr, $fallback:expr) => {
        $(#[$doc])*
        pub fn $name(ctx: &ParseCtx<'_>, expr: &str) -> impl Future<Output = $ret> + Send + 'static {
            let answer = dispatch(ctx.owned(), ParseOp::$variant { expr: expr.to_string() }, None);
            async move {
                match answer.await {
                    Ok(out) => $conv(out).unwrap_or($fallback),
                    Err(_) => $fallback,
                }
            }
        }
        $(#[$doc])*
        pub fn $blocking(ctx: &ParseCtx<'_>, expr: &str) -> $ret {
            match dispatch_blocking(ctx, ParseOp::$variant { expr: expr.to_string() }, None) {
                Ok(out) => $conv(out).unwrap_or($fallback),
                Err(_) => $fallback,
            }
        }
        $(#[$doc])*
        pub fn $within(
            ctx: &ParseCtx<'_>,
            budget: &Budget,
            expr: &str,
        ) -> impl Future<Output = anyhow::Result<$ret>> + Send + 'static {
            let answer = dispatch(
                ctx.owned(),
                ParseOp::$variant { expr: expr.to_string() },
                Some(budget.deadline),
            );
            async move {
                match answer.await {
                    Ok(out) => Ok($conv(out).unwrap_or($fallback)),
                    Err(e) if is_stopped(&e) => Err(e),
                    Err(_) => Ok($fallback),
                }
            }
        }
    };
}

sql_check!(
    /// `windmill_parser_sql_asset::is_single_sql_expression`.
    sql_is_single_expression,
    sql_is_single_expression_blocking,
    sql_is_single_expression_within,
    SqlIsSingleExpression,
    bool,
    boolean,
    false
);
sql_check!(
    /// `windmill_parser_sql_asset::is_single_function_call`.
    sql_is_single_function_call,
    sql_is_single_function_call_blocking,
    sql_is_single_function_call_within,
    SqlIsSingleFunctionCall,
    bool,
    boolean,
    false
);
sql_check!(
    /// `windmill_parser_sql_asset::measure_expr_may_aggregate`.
    sql_measure_may_aggregate,
    sql_measure_may_aggregate_blocking,
    sql_measure_may_aggregate_within,
    SqlMeasureMayAggregate,
    bool,
    boolean,
    true
);
sql_check!(
    /// `windmill_parser_sql_asset::extract_expr_column_idents`.
    sql_expr_column_idents,
    sql_expr_column_idents_blocking,
    sql_expr_column_idents_within,
    SqlExprColumnIdents,
    Vec<String>,
    strings,
    Vec::new()
);

/// [`sql_assets`] against a request's [`Budget`].
pub fn sql_assets_within(
    ctx: &ParseCtx<'_>,
    budget: &Budget,
    code: &str,
) -> impl Future<Output = anyhow::Result<ParseAssetsOutput>> + Send + 'static {
    let answer = dispatch(
        ctx.owned(),
        ParseOp::SqlAssets { code: code.to_string() },
        Some(budget.deadline),
    );
    async move { assets(answer.await?) }
}

fn json(out: ParseOutput) -> anyhow::Result<serde_json::Value> {
    match out {
        ParseOutput::Json(v) => Ok(v),
        o => Err(unexpected(o)),
    }
}

entry!(
    /// `serde_yml::from_str::<serde_json::Value>`: YAML written by a member, loaded where its
    /// aliases and nesting cannot exhaust the caller's memory.
    yaml_to_json, yaml_to_json_blocking(code: &str) -> serde_json::Value =
        ParseOp::YamlToJson { code: code.to_string(), lenient: false },
    json
);

entry!(
    /// [`yaml_to_json`] reading what a `serde_yml::Value` reader would: a tagged value as its
    /// value, and only the keys that are strings.
    yaml_to_json_lenient, yaml_to_json_lenient_blocking(code: &str) -> serde_json::Value =
        ParseOp::YamlToJson { code: code.to_string(), lenient: true },
    json
);

entry!(
    /// TypeScript transpiled to JavaScript with `deno_ast`, as the native runtime runs it.
    /// Needs the `nativets` feature.
    ts_transpile, ts_transpile_blocking(code: &str) -> String =
        ParseOp::TsTranspile { code: code.to_string() },
    text
);

entry!(
    /// `windmill_parser_yaml::parse_ansible_sig`.
    ansible_signature, ansible_signature_blocking(code: &str) -> MainArgSignature =
        ParseOp::AnsibleSignature { code: code.to_string() },
    signature
);

entry!(
    /// `windmill_parser_yaml::parse_ansible_reqs`.
    ansible_requirements, ansible_requirements_blocking(code: &str)
        -> (String, Option<windmill_parser_yaml::AnsibleRequirements>, String) =
        ParseOp::AnsibleRequirements { code: code.to_string() },
    |out| match out {
        ParseOutput::AnsibleRequirements(logs, reqs, playbook) => Ok((logs, reqs, playbook)),
        o => Err(unexpected(o)),
    }
);

entry!(
    /// `windmill_parser_yaml::parse_assets`.
    ansible_assets, ansible_assets_blocking(code: &str) -> ParseAssetsOutput =
        ParseOp::AnsibleAssets { code: code.to_string() },
    assets
);

entry!(
    /// `windmill_parser_yaml::add_versions_to_requirements_yaml`.
    add_versions_to_requirements_yaml, add_versions_to_requirements_yaml_blocking(
        input: &str,
        role_versions: &HashMap<String, String>,
        collection_versions: &HashMap<String, String>,
    ) -> (String, String) = ParseOp::AddVersionsToRequirementsYaml {
        input: input.to_string(),
        role_versions: role_versions.clone(),
        collection_versions: collection_versions.clone(),
    },
    text_pair
);

entry!(
    /// `windmill_parser_yaml::load_yaml_documents`.
    yaml_documents, yaml_documents_blocking(code: &str) -> Vec<Yaml> =
        ParseOp::YamlDocuments { code: code.to_string() },
    |out| match out {
        ParseOutput::YamlDocuments(d) => d.into_docs(),
        o => Err(unexpected(o)),
    }
);

entry!(
    /// `windmill_parser_yaml::parse_dbt_sig`.
    dbt_signature, dbt_signature_blocking(code: &str) -> MainArgSignature =
        ParseOp::DbtSignature { code: code.to_string() },
    signature
);

entry!(
    /// `windmill_parser_yaml::parse_dbt_descriptor`.
    dbt_descriptor, dbt_descriptor_blocking(code: &str)
        -> windmill_parser_yaml::dbt::DbtDescriptor =
        ParseOp::DbtDescriptor { code: code.to_string() },
    |out| match out {
        ParseOutput::DbtDescriptor(d) => Ok(d),
        o => Err(unexpected(o)),
    }
);

entry!(
    /// `windmill_parser_yaml::dbt_arg_schema`.
    dbt_arg_schema, dbt_arg_schema_blocking(code: &str) -> serde_json::Value =
        ParseOp::DbtArgSchema { code: code.to_string() },
    |out| match out {
        ParseOutput::Json(v) => Ok(v),
        o => Err(unexpected(o)),
    }
);

entry!(
    /// `windmill_parser_php::parse_php_signature`.
    php_signature, php_signature_blocking(code: &str, entrypoint: Option<String>)
        -> MainArgSignature = ParseOp::PhpSignature { code: code.to_string(), entrypoint },
    signature
);

entry!(
    /// `windmill_parser_rust::parse_rust_signature`.
    rust_signature, rust_signature_blocking(code: &str) -> MainArgSignature =
        ParseOp::RustSignature { code: code.to_string() },
    signature
);

entry!(
    /// `windmill_parser_rust::parse_rust_deps_into_manifest`.
    rust_manifest, rust_manifest_blocking(code: &str) -> String =
        ParseOp::RustManifest { code: code.to_string() },
    text
);

entry!(
    /// `windmill_parser_nu::parse_nu_signature`.
    nu_signature, nu_signature_blocking(code: &str) -> MainArgSignature =
        ParseOp::NuSignature { code: code.to_string() },
    signature
);

#[cfg(feature = "java")]
entry!(
    /// `windmill_parser_java::parse_java_sig_meta`.
    java_signature, java_signature_blocking(code: &str)
        -> windmill_parser_java::JavaMainSigMeta =
        ParseOp::JavaSignature { code: code.to_string() },
    |out| match out {
        ParseOutput::JavaSignature { is_public, returns_void, class_name, main_sig } => {
            Ok(windmill_parser_java::JavaMainSigMeta {
                is_public,
                returns_void,
                class_name,
                main_sig: main_sig.into(),
            })
        }
        o => Err(unexpected(o)),
    }
);

#[cfg(feature = "csharp")]
entry!(
    /// `windmill_parser_csharp::parse_csharp_sig_meta`.
    csharp_signature, csharp_signature_blocking(code: &str)
        -> windmill_parser_csharp::CsharpMainSigMeta =
        ParseOp::CsharpSignature { code: code.to_string() },
    |out| match out {
        ParseOutput::CsharpSignature { is_async, is_public, returns_void, class_name, main_sig } => {
            Ok(windmill_parser_csharp::CsharpMainSigMeta {
                is_async,
                is_public,
                returns_void,
                class_name,
                main_sig: main_sig.into(),
            })
        }
        o => Err(unexpected(o)),
    }
);

entry!(
    /// `windmill_parser_r::parse_r_signature`.
    r_signature, r_signature_blocking(code: &str) -> MainArgSignature =
        ParseOp::RSignature { code: code.to_string() },
    signature
);

entry!(
    /// `windmill_parser_r::parse_r_requirements`.
    r_requirements, r_requirements_blocking(code: &str) -> String =
        ParseOp::RRequirements { code: code.to_string() },
    text
);

#[cfg(feature = "rlang")]
entry!(
    /// `windmill_parser_r::parse_r_source_imports`.
    r_source_imports, r_source_imports_blocking(code: &str, script_path: &str)
        -> Vec<windmill_parser_r::RSourceImport> = ParseOp::RSourceImports {
        code: code.to_string(),
        script_path: script_path.to_string(),
    },
    |out| match out {
        ParseOutput::RSourceImports(i) => Ok(i),
        o => Err(unexpected(o)),
    }
);

entry!(
    /// `windmill_parser_r::parse_r_comments`.
    r_comments, r_comments_blocking(code: &str) -> Vec<String> =
        ParseOp::RComments { code: code.to_string() },
    strings
);

entry!(
    /// `windmill_parser_ruby::parse_ruby_signature`.
    ruby_signature, ruby_signature_blocking(code: &str) -> MainArgSignature =
        ParseOp::RubySignature { code: code.to_string() },
    signature
);

entry!(
    /// `windmill_parser_ruby::parse_ruby_requirements`.
    ruby_requirements, ruby_requirements_blocking(code: &str) -> String =
        ParseOp::RubyRequirements { code: code.to_string() },
    text
);
