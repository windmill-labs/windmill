/*
 * Author: Ruben Fiszel
 * Copyright: Windmill Labs, Inc 2022
 * This file and its contents are licensed under the AGPLv3 License.
 * Please see the included NOTICE for copyright information and
 * LICENSE-AGPL for a copy of the license.
 */
// use deno_core::{serde_v8, v8, JsRuntime, RuntimeOptions};
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use swc_ecma_visit::{noop_visit_type, Visit, VisitWith};
use windmill_parser::{
    json_to_typ, to_snake_case, Arg, MainArgSignature, ObjectProperty, ObjectType, OneOfVariant,
    Typ,
};

use swc_common::comments::{Comment, CommentKind, Comments, SingleThreadedComments};
use swc_common::{sync::Lrc, FileName, SourceMap, SourceMapper, Span, Spanned};
use swc_ecma_ast::{
    ArrayLit, AssignPat, BigInt, BindingIdent, Bool, Decl, ExportDecl, Expr, ExprOrSpread, Ident,
    IdentName, KeyValueProp, Lit, MemberExpr, MemberProp, ModuleDecl, ModuleItem, Number,
    ObjectLit, ObjectPat, Param, Pat, Prop, PropName, PropOrSpread, Stmt, Str, TsArrayType,
    TsEntityName, TsInterfaceDecl, TsKeywordType, TsKeywordTypeKind, TsLit, TsLitType,
    TsOptionalType, TsParenthesizedType, TsPropertySignature, TsType, TsTypeAliasDecl, TsTypeAnn,
    TsTypeElement, TsTypeLit, TsTypeRef, TsUnionOrIntersectionType, TsUnionType, UnaryExpr,
    UnaryOp,
};
use swc_ecma_parser::{lexer::Lexer, EsSyntax, Parser, StringInput, Syntax, TsSyntax};

use regex::Regex;
#[cfg(target_arch = "wasm32")]
use wasm_bindgen::prelude::*;

struct ImportsFinder {
    imports: HashSet<String>,
    skip_type_only: bool,
}

impl ImportsFinder {
    fn process_raw(&mut self, raw: Option<String>) {
        if let Some(ref s) = raw {
            let s = s.to_string();
            if s.starts_with("'") && s.ends_with("'") {
                self.imports.insert(s[1..s.len() - 1].to_string());
            } else if s.starts_with("\"") && s.ends_with("\"") {
                self.imports.insert(s[1..s.len() - 1].to_string());
            }
        }
    }
}

impl Visit for ImportsFinder {
    noop_visit_type!();

    fn visit_import_decl(&mut self, n: &swc_ecma_ast::ImportDecl) {
        if self.skip_type_only {
            if n.type_only {
                return;
            }
            if n.specifiers.len() > 0 {
                let mut is_type_only = true;

                for specifier in n.specifiers.iter() {
                    match specifier {
                        swc_ecma_ast::ImportSpecifier::Named(
                            swc_ecma_ast::ImportNamedSpecifier { is_type_only, .. },
                        ) if *is_type_only => (),
                        _ => {
                            is_type_only = false;
                            break;
                        }
                    }
                }
                if is_type_only {
                    return;
                }
            }
        }
        self.process_raw(n.src.raw.as_ref().map(|x| x.to_string()));
    }

    fn visit_export_all(&mut self, node: &swc_ecma_ast::ExportAll) {
        if self.skip_type_only && node.type_only {
            return;
        }

        self.process_raw(node.src.raw.as_ref().map(|x| x.to_string()));
    }
    fn visit_named_export(&mut self, node: &swc_ecma_ast::NamedExport) {
        if node.src.is_none() {
            return;
        }
        if self.skip_type_only {
            if node.type_only {
                return;
            }
            if node.specifiers.len() > 0 {
                let mut is_type_only = true;
                for specifier in node.specifiers.iter() {
                    match specifier {
                        swc_ecma_ast::ExportSpecifier::Named(
                            swc_ecma_ast::ExportNamedSpecifier { is_type_only, .. },
                        ) if *is_type_only => (),
                        _ => {
                            is_type_only = false;
                            break;
                        }
                    }
                }
                if is_type_only {
                    return;
                }
            }
        }

        self.process_raw(
            node.src
                .as_ref()
                .unwrap()
                .raw
                .as_ref()
                .map(|x| x.to_string()),
        );
    }
}

/// Parse TypeScript/JavaScript code and extract all import paths as raw strings.
///
/// Returns import paths exactly as written in the code (e.g., `"./module"`, `"../utils"`, `"lodash"`).
/// Does not resolve relative paths to absolute Windmill paths.
///
/// See also: [`parse_relative_imports`] for resolved absolute paths.
pub fn parse_expr_for_imports(code: &str, skip_type_only: bool) -> anyhow::Result<Vec<String>> {
    windmill_parser::with_parser_stack(code, || parse_expr_for_imports_inner(code, skip_type_only))
        .map_err(anyhow::Error::msg)?
}

fn parse_expr_for_imports_inner(code: &str, skip_type_only: bool) -> anyhow::Result<Vec<String>> {
    let cm: Lrc<SourceMap> = Default::default();
    let fm = cm.new_source_file(
        FileName::Custom("main.d.ts".into()).into(),
        code.to_string(),
    );
    let mut tss = TsSyntax::default();
    tss.disallow_ambiguous_jsx_like;
    tss.tsx = true;
    tss.no_early_errors = true;
    let lexer = Lexer::new(
        Syntax::Typescript(tss),
        // EsVersion defaults to es5
        Default::default(),
        StringInput::from(&*fm),
        None,
    );

    let mut parser = Parser::new_from(lexer);

    let mut err_s = "".to_string();
    for e in parser.take_errors() {
        err_s += &e.into_kind().msg().to_string();
    }

    let expr = parser.parse_module().map_err(|e| {
        anyhow::anyhow!("Error while parsing code, it is invalid TypeScript: {err_s}, {e:?}")
    })?;

    let mut visitor = ImportsFinder { imports: HashSet::new(), skip_type_only };
    visitor.visit_module(&expr);

    let mut imports: Vec<_> = visitor.imports.into_iter().collect();
    imports.sort();
    Ok(imports)
}

/// Parse TypeScript/JavaScript code and extract relative imports resolved to absolute Windmill paths.
///
/// Takes the script's Windmill path (e.g., `"f/folder/script"`) and resolves relative imports
/// like `"./module"` or `"../utils"` to absolute paths like `"f/folder/module"` or `"f/utils"`.
///
/// Only returns relative imports (those starting with `./`, `../`, or `/`).
/// External package imports (e.g., `"lodash"`) are filtered out.
///
/// See also: [`parse_expr_for_imports`] for raw import strings without resolution.
///
/// # Arguments
/// * `code` - The TypeScript/JavaScript source code
/// * `path` - The Windmill path of the script (e.g., `"f/folder/script"`)
///
/// # Returns
/// A sorted, deduplicated list of resolved absolute Windmill paths.
///
/// # Examples
/// ```ignore
/// // Script at "f/folder/script" with: import { x } from "../utils"
/// // Returns: ["f/utils"]
/// ```
pub fn parse_relative_imports(code: &str, path: &str) -> anyhow::Result<Vec<String>> {
    resolve_relative_imports(code, path, false)
}

/// [`parse_relative_imports`] without type-only imports, which are erased before the code runs.
pub fn parse_runtime_relative_imports(code: &str, path: &str) -> anyhow::Result<Vec<String>> {
    resolve_relative_imports(code, path, true)
}

fn resolve_relative_imports(
    code: &str,
    path: &str,
    skip_type_only: bool,
) -> anyhow::Result<Vec<String>> {
    let imports = parse_expr_for_imports(code, skip_type_only)?;
    let script_dir = path.rsplit_once('/').map(|(dir, _)| dir).unwrap_or("");

    let mut resolved: Vec<String> = imports
        .into_iter()
        .filter(|imp| is_relative_import(imp))
        .map(|imp| {
            // Remove .ts extension if present
            let imp = imp.strip_suffix(".ts").unwrap_or(&imp);

            if imp.starts_with("/") {
                // Absolute path (e.g., /f/folder/script) - remove leading slash
                imp[1..].to_string()
            } else {
                // Relative path (e.g., ./script or ../folder/script)
                let combined = format!("{}/{}", script_dir, imp);
                normalize_path(&combined)
            }
        })
        .collect();

    resolved.sort();
    resolved.dedup();
    Ok(resolved)
}

/// Check if an import path is a relative import (starts with `./`, `../`, or `/`)
fn is_relative_import(import_path: &str) -> bool {
    import_path.starts_with("./") || import_path.starts_with("../") || import_path.starts_with("/")
}

/// Normalize a path by resolving `.` and `..` components
fn normalize_path(input_path: &str) -> String {
    let parts: Vec<&str> = input_path.split('/').filter(|p| !p.is_empty()).collect();
    let mut result: Vec<&str> = Vec::new();

    for part in parts {
        if part == "." {
            continue;
        } else if part == ".." {
            if !result.is_empty() {
                result.pop();
            }
        } else {
            result.push(part);
        }
    }

    result.join("/")
}

struct OutputFinder {
    idents: HashSet<(String, String)>,
}

impl Visit for OutputFinder {
    noop_visit_type!();

    fn visit_member_expr(&mut self, m: &MemberExpr) {
        m.obj.visit_with(self);
        if let MemberProp::Computed(c) = &m.prop {
            c.visit_with(self);
        }
        match m {
            MemberExpr { obj, prop: MemberProp::Ident(IdentName { sym, .. }), .. } => {
                match *obj.to_owned() {
                    Expr::Ident(Ident { sym: sym_i, .. }) => {
                        self.idents.insert((sym_i.to_string(), sym.to_string()));
                    }
                    _ => (),
                }
            }
            _ => (),
        }
    }
}

pub fn parse_expr_for_ids(code: &str) -> anyhow::Result<Vec<(String, String)>> {
    windmill_parser::with_parser_stack(code, || parse_expr_for_ids_inner(code))
        .map_err(anyhow::Error::msg)?
}

fn parse_expr_for_ids_inner(code: &str) -> anyhow::Result<Vec<(String, String)>> {
    let cm: Lrc<SourceMap> = Default::default();
    let fm = cm.new_source_file(FileName::Custom("main.ts".into()).into(), code.to_string());
    let lexer = Lexer::new(
        // We want to parse ecmascript
        Syntax::Es(EsSyntax { jsx: false, ..Default::default() }),
        // EsVersion defaults to es5
        Default::default(),
        StringInput::from(&*fm),
        None,
    );

    let mut parser = Parser::new_from(lexer);

    let mut err_s = "".to_string();
    for e in parser.take_errors() {
        err_s += &e.into_kind().msg().to_string();
    }

    let expr = parser.parse_module().map_err(|e| {
        anyhow::anyhow!("Error while parsing code, it is invalid TypeScript: {err_s}, {e:?}")
    })?;

    let mut visitor = OutputFinder { idents: HashSet::new() };
    visitor.visit_module(&expr);

    Ok(visitor.idents.into_iter().collect())
}

#[derive(Debug)]
pub enum TypeDecl {
    Interface(TsInterfaceDecl),
    Alias(TsTypeAliasDecl),
}

/// skip_params is a micro optimization for when we just want to find the main
/// function without parsing all the params.
pub fn parse_deno_signature(
    code: &str,
    skip_dflt: bool,
    skip_params: bool,
    entrypoint_override: Option<String>,
) -> anyhow::Result<MainArgSignature> {
    windmill_parser::with_parser_stack(code, || {
        let mut sig =
            parse_deno_signature_inner(code, skip_dflt, skip_params, entrypoint_override)?;
        for arg in &mut sig.args {
            windmill_parser::truncate_typ_depth(&mut arg.typ, windmill_parser::MAX_TYP_DEPTH);
        }
        Ok(sig)
    })
    .map_err(anyhow::Error::msg)?
}

fn parse_deno_signature_inner(
    code: &str,
    skip_dflt: bool,
    skip_params: bool,
    entrypoint_override: Option<String>,
) -> anyhow::Result<MainArgSignature> {
    type_budget::reset();
    let cm: Lrc<SourceMap> = Default::default();
    let fm = cm.new_source_file(FileName::Custom("main.ts".into()).into(), code.to_string());
    let comments = SingleThreadedComments::default();
    let lexer = Lexer::new(
        // We want to parse ecmascript
        Syntax::Typescript(TsSyntax::default()),
        // EsVersion defaults to es5
        Default::default(),
        StringInput::from(&*fm),
        // Comments only feed the JSDoc descriptions of a schema. Callers that skip
        // defaults run on every job and never build one, so they skip collecting them.
        (!skip_dflt).then_some(&comments),
    );

    let mut parser = Parser::new_from(lexer);

    let mut err_s = "".to_string();
    for e in parser.take_errors() {
        err_s += &e.into_kind().msg().to_string();
    }

    let mut has_preprocessor = false;
    let mut param_docs = HashMap::new();
    let mut entrypoint_params = None;
    let mut is_wac = false;

    let ast = parser
        .parse_module()
        .map_err(|e| {
            anyhow::anyhow!("Error while parsing code, it is invalid TypeScript: {err_s}, {e:?}")
        })?
        .body;

    let entrypoint_function = entrypoint_override.as_deref().unwrap_or("main");

    let mut symbol_table: HashMap<String, TypeDecl> = HashMap::new();

    for item in ast {
        let item_lo = item.span_lo();
        // Check for named exports (e.g., export { preprocessor } from "./other")
        if let ModuleItem::ModuleDecl(ModuleDecl::ExportNamed(named_export)) = &item {
            if !has_preprocessor {
                for specifier in &named_export.specifiers {
                    if let swc_ecma_ast::ExportSpecifier::Named(spec) = specifier {
                        let export_name = match &spec.exported {
                            Some(swc_ecma_ast::ModuleExportName::Ident(ident)) => {
                                ident.sym.as_ref()
                            }
                            Some(swc_ecma_ast::ModuleExportName::Str(s)) => s.value.as_ref(),
                            None => match &spec.orig {
                                swc_ecma_ast::ModuleExportName::Ident(ident) => ident.sym.as_ref(),
                                swc_ecma_ast::ModuleExportName::Str(s) => s.value.as_ref(),
                            },
                        };
                        if export_name == "preprocessor" {
                            has_preprocessor = true;
                            break;
                        }
                    }
                }
            }
        }

        // export default workflow(async (...) => { ... })
        if entrypoint_params.is_none() {
            if let ModuleItem::ModuleDecl(ModuleDecl::ExportDefaultExpr(export_default)) = &item {
                if let Some(params) = extract_workflow_params(&export_default.expr) {
                    entrypoint_params = Some(params);
                    is_wac = true;
                }
            }
        }

        if let ModuleItem::ModuleDecl(ModuleDecl::ExportDecl(ExportDecl { decl, .. }))
        | ModuleItem::Stmt(Stmt::Decl(decl)) = item
        {
            match decl {
                Decl::TsInterface(mut iface) => match symbol_table.get_mut(iface.id.sym.as_str()) {
                    Some(TypeDecl::Interface(interface)) => {
                        interface.body.body.append(&mut iface.body.body);
                    }
                    None => {
                        symbol_table.insert(
                            to_snake_case(iface.id.sym.as_str()),
                            TypeDecl::Interface(*iface),
                        );
                    }
                    _ => {}
                },
                Decl::TsTypeAlias(alias) => {
                    symbol_table.insert(
                        to_snake_case(alias.id.sym.as_str()),
                        TypeDecl::Alias(*alias),
                    );
                }
                Decl::Fn(fn_decl) => {
                    let name = fn_decl.ident.sym.to_string();
                    if name == "preprocessor" {
                        has_preprocessor = true;
                    }
                    if name == entrypoint_function {
                        entrypoint_params = Some(fn_decl.function.params.clone());
                        param_docs = jsdoc_params(comments.get_leading(item_lo));
                    }
                }
                Decl::Var(var_decl) if entrypoint_params.is_none() => {
                    for decl in &var_decl.decls {
                        if let Some(name) = &decl.name.as_ident() {
                            if name.sym.as_ref() == entrypoint_function {
                                if let Some(init) = &decl.init {
                                    if let Some(params) = extract_workflow_params(init) {
                                        entrypoint_params = Some(params);
                                        is_wac = true;
                                    }
                                }
                            }
                        }
                    }
                }
                _ => {}
            }
        }
    }

    let mut c: u16 = 0;

    let auto_kind = if is_wac {
        Some("wac".to_string())
    } else if entrypoint_params.is_none() {
        if code.contains("workflow(") && code.contains("task(") && code.contains("windmill-client")
        {
            Some("wac".to_string())
        } else {
            Some("lib".to_string())
        }
    } else {
        None
    };
    let mut type_resolver = HashMap::new();
    let r = MainArgSignature {
        star_args: false,
        star_kwargs: false,
        args: if skip_params {
            vec![]
        } else {
            entrypoint_params
                .map(|param| {
                    param
                        .into_iter()
                        .map(|param| {
                            let mut arg = parse_param(
                                &symbol_table,
                                &mut type_resolver,
                                param,
                                &cm,
                                skip_dflt,
                                &mut c,
                            )?;
                            // Like Python's docstring `Args:`, the description travels as `otyp`.
                            arg.otyp = arg.otyp.or_else(|| param_docs.remove(&arg.name));
                            Ok(arg)
                        })
                        .collect::<anyhow::Result<Vec<Arg>>>()
                })
                .transpose()?
                .unwrap_or_else(|| vec![])
        },
        auto_kind,
        has_preprocessor: Some(has_preprocessor),
        ..Default::default()
    };
    Ok(r)
}

/// `@param {type} name - text` lines of the entrypoint's JSDoc block, by parameter name.
/// A description continues on the next lines until a blank line or another tag. One with
/// both `[` and `|` is left out: as `otyp` it would read as a `T | T[]` union marker.
fn jsdoc_params(comments: Option<Vec<Comment>>) -> HashMap<String, String> {
    let jsdoc = comments.and_then(|c| {
        c.into_iter()
            .rfind(|c| c.kind == CommentKind::Block && c.text.starts_with('*'))
    });
    let (mut docs, mut last) = (HashMap::new(), None);
    for line in jsdoc.iter().flat_map(|c| c.text.lines()) {
        let line = line.trim().trim_start_matches('*').trim();
        if let Some(cap) = JSDOC_PARAM.captures(line) {
            docs.insert(cap[1].to_string(), cap[2].to_string());
            last = Some(cap[1].to_string());
        } else if line.is_empty() || line.starts_with('@') {
            last = None;
        } else if let Some(doc) = last.as_ref().and_then(|n| docs.get_mut(n)) {
            *doc = format!("{doc} {line}").trim_start().to_string();
        }
    }
    docs.retain(|_, d| !d.is_empty() && !(d.contains('[') && d.contains('|')));
    docs
}

/// Extract params from `workflow(async (...) => { ... })` or `workflow(async function(...) { ... })`
fn extract_workflow_params(expr: &Expr) -> Option<Vec<Param>> {
    if let Expr::Call(call) = expr {
        if let swc_ecma_ast::Callee::Expr(callee) = &call.callee {
            if let Expr::Ident(ident) = callee.as_ref() {
                if ident.sym.as_ref() == "workflow" {
                    if let Some(first_arg) = call.args.first() {
                        match first_arg.expr.as_ref() {
                            Expr::Arrow(arrow) if arrow.is_async => {
                                return Some(
                                    arrow
                                        .params
                                        .iter()
                                        .map(|pat| Param {
                                            span: pat.span(),
                                            decorators: vec![],
                                            pat: pat.clone(),
                                        })
                                        .collect(),
                                );
                            }
                            Expr::Fn(fn_expr) if fn_expr.function.is_async => {
                                return Some(fn_expr.function.params.clone());
                            }
                            Expr::Paren(p) => {
                                return extract_workflow_params_from_inner(&p.expr);
                            }
                            _ => {}
                        }
                    }
                }
            }
        }
    }
    None
}

/// Helper for parenthesized expressions inside workflow()
fn extract_workflow_params_from_inner(expr: &Expr) -> Option<Vec<Param>> {
    match expr {
        Expr::Arrow(arrow) if arrow.is_async => Some(
            arrow
                .params
                .iter()
                .map(|pat| Param { span: pat.span(), decorators: vec![], pat: pat.clone() })
                .collect(),
        ),
        Expr::Fn(fn_expr) if fn_expr.function.is_async => Some(fn_expr.function.params.clone()),
        Expr::Paren(p) => extract_workflow_params_from_inner(&p.expr),
        _ => None,
    }
}

fn parse_param(
    symbol_table: &HashMap<String, TypeDecl>,
    type_resolver: &mut HashMap<String, (Typ, bool)>,
    param: Param,
    cm: &Lrc<SourceMap>,
    skip_dflt: bool,
    counter: &mut u16,
) -> anyhow::Result<Arg> {
    let r = match param.pat {
        Pat::Ident(ident) => {
            let (name, typ, nullable) = binding_ident_to_arg(symbol_table, type_resolver, &ident);
            let otyp = ident
                .type_ann
                .as_ref()
                .and_then(|ta| detect_union_array_otyp(&ta.type_ann));
            Ok(Arg {
                otyp,
                name,
                typ,
                default: None,
                has_default: ident.id.optional || nullable,
                oidx: None,
                otyp_inferred: false,
            })
        }
        // Pat::Object(ObjectPat { ... }) = todo!()
        Pat::Assign(AssignPat { left, right, .. }) => {
            let (name, mut typ, _nullable, otyp) = match *left {
                Pat::Ident(ident) => {
                    let otyp = ident
                        .type_ann
                        .as_ref()
                        .and_then(|ta| detect_union_array_otyp(&ta.type_ann));
                    let (name, typ, nullable) =
                        binding_ident_to_arg(symbol_table, type_resolver, &ident);
                    (name, typ, nullable, otyp)
                }
                Pat::Object(ObjectPat { type_ann, .. }) => {
                    let (typ, nullable) = eval_type_ann(symbol_table, type_resolver, &type_ann);
                    *counter += 1;
                    let name = format!("anon{}", counter);
                    (name, typ, nullable, None)
                }
                _ => {
                    return Err(anyhow::anyhow!(
                        "parameter syntax unsupported: `{}`: {:#?}",
                        cm.span_to_snippet(left.span())
                            .unwrap_or_else(|_| cm.span_to_string(left.span())),
                        *left
                    ))
                }
            };

            let literal = match &*right {
                Expr::Object(_) | Expr::Array(_) if !skip_dflt => literal_json(&right),
                _ => None,
            };
            // Types an untyped object default that is not a plain literal (`{ a: x }`).
            let literal_shape = match &*right {
                Expr::Object(_) => Some(Typ::Object(ObjectType::new(None, None))),
                _ => None,
            };
            let dflt = if skip_dflt {
                None
            } else {
                match *right {
                    Expr::Lit(Lit::Str(Str { value, .. })) => {
                        Some(Value::String(value.to_string()))
                    }
                    Expr::Lit(Lit::Num(Number { value, .. }))
                        if (value == (value as u64) as f64) =>
                    {
                        Some(serde_json::json!(value as u64))
                    }
                    Expr::Lit(Lit::Num(Number { value, .. })) => Some(serde_json::json!(value)),
                    Expr::Lit(Lit::BigInt(BigInt { value, .. })) => Some(serde_json::json!(value)),
                    Expr::Lit(Lit::Bool(Bool { value, .. })) => Some(Value::Bool(value)),
                    Expr::Object(ObjectLit { span, .. }) | Expr::Array(ArrayLit { span, .. }) => {
                        literal.or_else(|| eval_span(span, cm))
                    }
                    _ => None,
                }
            };

            if typ == Typ::Unknown {
                match &dflt {
                    Some(d) => typ = json_to_typ(d, false),
                    None if !skip_dflt => typ = literal_shape.unwrap_or(Typ::Unknown),
                    None => {}
                }
            }
            Ok(Arg {
                otyp,
                name,
                typ,
                default: dflt,
                has_default: true,
                oidx: None,
                otyp_inferred: false,
            })
        }
        Pat::Object(ObjectPat { type_ann, .. }) => {
            let (typ, nullable) = eval_type_ann(symbol_table, type_resolver, &type_ann);
            *counter += 1;
            let name = format!("anon{}", counter);
            Ok(Arg {
                otyp: None,
                name,
                typ,
                default: None,
                has_default: nullable,
                oidx: None,
                otyp_inferred: false,
            })
        }
        _ => Err(anyhow::anyhow!(
            "parameter syntax unsupported: `{}`: {:#?}",
            cm.span_to_snippet(param.span())
                .unwrap_or_else(|_| cm.span_to_string(param.span())),
            param.pat
        )),
    };
    r
}

/// A default written as a plain literal, read off the AST: `['a']` and `{ a: 1 }` are
/// not JSON, and outside wasm nothing can evaluate them (see `eval_sync`).
fn literal_json(expr: &Expr) -> Option<Value> {
    literal_json_at(expr, windmill_parser::MAX_TYP_DEPTH)
}

fn literal_json_at(expr: &Expr, depth_left: usize) -> Option<Value> {
    let depth_left = depth_left.checked_sub(1)?;
    let num = |v: f64| {
        if v.fract() == 0.0 && v.abs() < 9007199254740992.0 {
            Some(serde_json::json!(v as i64))
        } else {
            serde_json::Number::from_f64(v).map(Value::Number)
        }
    };
    match expr {
        Expr::Lit(Lit::Str(s)) => Some(Value::String(s.value.to_string())),
        Expr::Lit(Lit::Num(n)) => num(n.value),
        Expr::Lit(Lit::Bool(b)) => Some(Value::Bool(b.value)),
        Expr::Lit(Lit::Null(_)) => Some(Value::Null),
        Expr::Unary(UnaryExpr { op: UnaryOp::Minus, arg, .. }) => match &**arg {
            Expr::Lit(Lit::Num(n)) => num(-n.value),
            _ => None,
        },
        Expr::Paren(p) => literal_json_at(&p.expr, depth_left),
        Expr::Array(a) => a
            .elems
            .iter()
            .map(|e| match e {
                Some(ExprOrSpread { spread: None, expr }) => literal_json_at(expr, depth_left),
                _ => None,
            })
            .collect::<Option<Vec<_>>>()
            .map(Value::Array),
        Expr::Object(o) => o
            .props
            .iter()
            .map(|p| match p {
                PropOrSpread::Prop(p) => match &**p {
                    Prop::KeyValue(KeyValueProp { key, value }) => {
                        let key = match key {
                            PropName::Ident(i) => i.sym.to_string(),
                            PropName::Str(s) => s.value.to_string(),
                            PropName::Num(n) => n.value.to_string(),
                            _ => return None,
                        };
                        Some((key, literal_json_at(value, depth_left)?))
                    }
                    _ => None,
                },
                _ => None,
            })
            .collect::<Option<serde_json::Map<_, _>>>()
            .map(Value::Object),
        _ => None,
    }
}

fn eval_span(span: Span, cm: &Lrc<SourceMap>) -> Option<Value> {
    let expr = cm
        .span_to_snippet(span)
        .ok()
        .map(|x| serde_json::from_str(&x).map_err(|_| x));

    match expr {
        Some(Ok(x)) => Some(x),
        Some(Err(x)) => eval_sync(&x).ok(),
        None => None,
    }
}

fn eval_type_ann(
    symbol_table: &HashMap<String, TypeDecl>,
    type_resolver: &mut HashMap<String, (Typ, bool)>,
    type_ann: &Option<Box<TsTypeAnn>>,
) -> (Typ, bool) {
    return type_ann
        .as_ref()
        .map(|x| tstype_to_typ(symbol_table, type_resolver, &*x.type_ann, true))
        .unwrap_or((Typ::Unknown, false));
}
fn binding_ident_to_arg(
    symbol_table: &HashMap<String, TypeDecl>,
    type_resolver: &mut HashMap<String, (Typ, bool)>,
    BindingIdent { id, type_ann }: &BindingIdent,
) -> (String, Typ, bool) {
    let (typ, nullable) = eval_type_ann(symbol_table, type_resolver, type_ann);
    (id.sym.to_string(), typ, nullable)
}

lazy_static::lazy_static! {
     static ref JSDOC_PARAM: Regex = Regex::new(r"^@param\s+(?:\{.*?\}\s*)?\[?([\w$]+)(?:=[^\]]*)?\]?(?:\s+|$)(?:-\s+)?(.*)").unwrap();
     static ref IMPORTS_VERSION: Regex = Regex::new(r"^((?:\@[^\/\@]+\/[^\/\@]+)|(?:[^\/\@]+))(?:\@(?:[^\/]+))?(.*)$").unwrap();

}

pub fn remove_pinned_imports(code: &str) -> anyhow::Result<String> {
    let mut imports = parse_expr_for_imports(code, false)?;
    imports.sort_by_key(|f| 0 - (f.len() as i32));
    let mut content = code.to_string();
    for import in imports {
        let to_c = IMPORTS_VERSION.captures(&import);
        if let Some(to) = to_c.and_then(|x| {
            x.get(1).map(|y| {
                format!(
                    "{}{}",
                    y.as_str(),
                    x.get(2).map(|z| z.as_str()).unwrap_or("")
                )
            })
        }) {
            content = content.replace(&import, &to);
        }
    }
    Ok(content)
}

/// Spans of the string literals naming a loaded module: `import`/`export … from` sources and the
/// argument of a dynamic `import()`. A `require()` call is left out: `require` is an ordinary
/// binding a script can shadow, so its argument is not known to be a module.
struct ImportSpecifierSpans(Vec<Span>);

impl Visit for ImportSpecifierSpans {
    noop_visit_type!();

    fn visit_import_decl(&mut self, n: &swc_ecma_ast::ImportDecl) {
        self.0.push(n.src.span);
    }

    fn visit_export_all(&mut self, n: &swc_ecma_ast::ExportAll) {
        self.0.push(n.src.span);
    }

    fn visit_named_export(&mut self, n: &swc_ecma_ast::NamedExport) {
        if let Some(src) = &n.src {
            self.0.push(src.span);
        }
    }

    fn visit_call_expr(&mut self, n: &swc_ecma_ast::CallExpr) {
        if let (swc_ecma_ast::Callee::Import(_), Some(arg)) = (&n.callee, n.args.first()) {
            if let (None, Expr::Lit(Lit::Str(s))) = (arg.spread, &*arg.expr) {
                self.0.push(s.span);
            }
        }
        n.visit_children_with(self);
    }
}

/// Drops the `@version` from each pinned module specifier (`pkg@1.2.3/sub` -> `pkg/sub`),
/// rewriting only the specifier literals. Unlike [`remove_pinned_imports`], the same text
/// elsewhere, such as a string the script returns, stays as written.
pub fn remove_pinned_import_specifiers(code: &str) -> anyhow::Result<String> {
    windmill_parser::with_parser_stack(code, || remove_pinned_import_specifiers_inner(code))
        .map_err(anyhow::Error::msg)?
}

fn remove_pinned_import_specifiers_inner(code: &str) -> anyhow::Result<String> {
    let cm: Lrc<SourceMap> = Default::default();
    let fm = cm.new_source_file(
        FileName::Custom("main.d.ts".into()).into(),
        code.to_string(),
    );
    let mut tss = TsSyntax::default();
    tss.tsx = true;
    tss.no_early_errors = true;
    let lexer = Lexer::new(
        Syntax::Typescript(tss),
        Default::default(),
        StringInput::from(&*fm),
        None,
    );
    let module = Parser::new_from(lexer).parse_module().map_err(|e| {
        anyhow::anyhow!("Error while parsing code, it is invalid TypeScript: {e:?}")
    })?;
    let mut specifiers = ImportSpecifierSpans(vec![]);
    specifiers.visit_module(&module);
    specifiers.0.sort_by_key(|s| s.lo);

    // Spans index the parsed source, which the source map stripped of any UTF-8 BOM.
    let bom = if code.starts_with('\u{feff}') {
        '\u{feff}'.len_utf8()
    } else {
        0
    };
    let offset =
        |pos: swc_common::BytePos| pos.0.checked_sub(fm.start_pos.0).map(|o| bom + o as usize);
    let mut content = String::with_capacity(code.len());
    let mut copied = 0;
    for span in specifiers.0 {
        // A span covers the literal's quotes. One that does not land on a matching pair is left
        // as written rather than risk rewriting the wrong bytes.
        let (Some(open), Some(close)) = (
            offset(span.lo),
            offset(span.hi).and_then(|e| e.checked_sub(1)),
        ) else {
            continue;
        };
        let quote = code.as_bytes().get(open);
        if open >= close
            || open < copied
            || !matches!(quote, Some(b'"' | b'\''))
            || code.as_bytes().get(close) != quote
        {
            continue;
        }
        let Some(specifier) = code.get(open + 1..close) else {
            continue;
        };
        let unpinned = IMPORTS_VERSION.captures(specifier).and_then(|x| {
            x.get(1)
                .map(|y| format!("{}{}", y.as_str(), x.get(2).map_or("", |z| z.as_str())))
        });
        if let Some(unpinned) = unpinned.filter(|u| u != specifier) {
            content.push_str(&code[copied..open + 1]);
            content.push_str(&unpinned);
            copied = close;
        }
    }
    content.push_str(&code[copied..]);
    Ok(content)
}

/// Bounds on turning a signature's types into a schema. Each reference to a declared type is
/// expanded in place, so types that each reference the next one several times grow
/// exponentially with the source, and a chain of distinct types nests as deep as it is long.
mod type_budget {
    use std::cell::Cell;
    use windmill_parser::{ObjectType, Typ};

    const MAX_NODES: usize = 100_000;
    pub const MAX_DEPTH: usize = 64;

    thread_local! {
        static NODES_LEFT: Cell<usize> = const { Cell::new(MAX_NODES) };
        static DEPTH: Cell<usize> = const { Cell::new(0) };
    }

    pub fn reset() {
        NODES_LEFT.with(|n| n.set(MAX_NODES));
        DEPTH.with(|d| d.set(0));
    }

    /// Takes `n` nodes from the budget; false, taking nothing, once fewer are left.
    pub fn take(n: usize) -> bool {
        NODES_LEFT.with(|left| match left.get().checked_sub(n) {
            Some(rest) => {
                left.set(rest);
                true
            }
            None => false,
        })
    }

    /// Takes the nodes of a copy of `typ` from the budget.
    pub fn take_copy_of(typ: &Typ) -> bool {
        let left = NODES_LEFT.with(Cell::get);
        let size = size_up_to(typ, left.saturating_add(1));
        size <= left && take(size)
    }

    fn size_up_to(typ: &Typ, limit: usize) -> usize {
        let mut size = 0;
        let mut stack = vec![typ];
        while let Some(typ) = stack.pop() {
            size += 1;
            if size >= limit {
                return limit;
            }
            match typ {
                Typ::List(inner) => stack.push(inner),
                Typ::Object(ObjectType { props: Some(props), .. }) => {
                    stack.extend(props.iter().map(|p| p.typ.as_ref()))
                }
                Typ::OneOf(variants) => stack.extend(
                    variants
                        .iter()
                        .flat_map(|v| v.properties.iter().map(|p| p.typ.as_ref())),
                ),
                _ => {}
            }
        }
        size
    }

    /// One level of nesting, held until dropped.
    pub struct Level(());

    pub fn enter() -> Option<Level> {
        DEPTH.with(|depth| {
            (depth.get() < MAX_DEPTH).then(|| {
                depth.set(depth.get() + 1);
                Level(())
            })
        })
    }

    impl Drop for Level {
        fn drop(&mut self) {
            DEPTH.with(|depth| depth.set(depth.get() - 1));
        }
    }
}

fn resolve_type_ref(type_resolver: &HashMap<String, (Typ, bool)>, typ: &mut Typ) {
    let mut visited = std::collections::HashSet::new();
    resolve_type_ref_with_visited(type_resolver, typ, &mut visited);
}

fn resolve_type_ref_with_visited(
    type_resolver: &HashMap<String, (Typ, bool)>,
    typ: &mut Typ,
    visited: &mut std::collections::HashSet<String>,
) {
    if visited.len() >= type_budget::MAX_DEPTH {
        return;
    }
    match typ {
        Typ::Object(ObjectType { props: Some(obj), .. }) => {
            for property in obj.iter_mut() {
                resolve_type_ref_with_visited(type_resolver, &mut property.typ, visited);
            }
        }
        Typ::List(list) => resolve_type_ref_with_visited(type_resolver, list, visited),
        Typ::Object(ObjectType { name: Some(name), props: None }) => {
            if visited.contains(name) {
                return;
            }
            let maybe_resolved_type = type_resolver
                .get(name)
                .filter(|rs_typ| type_budget::take_copy_of(&rs_typ.0))
                .map(|rs_typ| {
                    let mut typ = rs_typ.0.clone();
                    visited.insert(name.clone());
                    resolve_type_ref_with_visited(type_resolver, &mut typ, visited);
                    visited.remove(name);
                    typ
                })
                .unwrap_or(Typ::Object(ObjectType::new(Some(name.to_owned()), None)));

            *typ = maybe_resolved_type;
        }
        _ => {}
    }
}

fn resolve_interface(
    iface: &TsInterfaceDecl,
    symbol_table: &HashMap<String, TypeDecl>,
    type_resolver: &mut HashMap<String, (Typ, bool)>,
) -> Vec<ObjectProperty> {
    let mut properties = vec![];
    let Some(_level) = type_budget::enter().filter(|_| type_budget::take(1)) else {
        return properties;
    };

    for ext in &iface.extends {
        // If the current interface extends other interfaces,
        // retrieve their properties first and add them to the current interface's object definition.
        if let Expr::Ident(Ident { sym, .. }) = &*ext.expr {
            if let Some(TypeDecl::Interface(parent_iface)) =
                symbol_table.get(&to_snake_case(sym.as_str()))
            {
                properties.extend(resolve_interface(parent_iface, symbol_table, type_resolver));
            }
        }
    }

    for member in &iface.body.body {
        if let TsTypeElement::TsPropertySignature(sig) = member {
            if let Expr::Ident(Ident { sym, .. }) = &*sig.key {
                let typ = sig
                    .type_ann
                    .as_ref()
                    .map(|ta| {
                        Box::new(tstype_to_typ(symbol_table, type_resolver, &ta.type_ann, false).0)
                    })
                    .unwrap_or(Box::new(Typ::Unknown));

                properties.push(ObjectProperty { key: sym.to_string(), typ });
            }
        }
    }

    properties
}

fn resolve_type_alias(
    alias: &TsTypeAliasDecl,
    symbol_table: &HashMap<String, TypeDecl>,
    type_resolver: &mut HashMap<String, (Typ, bool)>,
    top_level_call: bool,
) -> (Typ, bool) {
    tstype_to_typ(symbol_table, type_resolver, &alias.type_ann, top_level_call)
}

fn resolve_ts_interface_and_type_alias(
    type_name: &str,
    symbol_table: &HashMap<String, TypeDecl>,
    type_resolver: &mut HashMap<String, (Typ, bool)>,
    top_level_call: bool,
) -> Option<(Typ, bool)> {
    let Some(type_declaration) = symbol_table.get(type_name) else {
        return None;
    };

    if let Some(resolved_type) = type_resolver.get(type_name) {
        if type_budget::take_copy_of(&resolved_type.0) {
            return Some(resolved_type.to_owned());
        }
        return Some((
            Typ::Object(ObjectType::new(Some(type_name.to_owned()), None)),
            false,
        ));
    }

    type_resolver.insert(
        type_name.to_owned(),
        (
            Typ::Object(ObjectType::new(Some(type_name.to_owned()), None)),
            false,
        ),
    );

    let mut resolved_type = match type_declaration {
        TypeDecl::Alias(alias) => {
            resolve_type_alias(alias, symbol_table, type_resolver, top_level_call)
        }
        TypeDecl::Interface(iface) => (
            Typ::Object(ObjectType::new(
                Some(to_snake_case(&type_name)),
                Some(resolve_interface(iface, symbol_table, type_resolver)),
            )),
            false,
        ),
    };

    fn update_name(typ: &mut Typ, type_name: &str) {
        match typ {
            // OBJECT TYPES:
            // Normally, when you declare something like:
            //     type Postgresql = object
            // it will initially resolve to:
            //     Typ::Object(ObjectType { name: None, .. })
            //
            // If the object has no name (name == None), we assign `type_name`
            // so it becomes:
            //     Typ::Object(ObjectType { name: Some("postgresql"), .. })
            Typ::Object(ObjectType { name, .. }) if name.is_none() => {
                *name = Some(type_name.to_owned());
            }

            // RESOURCE TYPES:
            // In some cases, when a type alias points to something unresolved:
            //     type Postgresql = Foo
            // might initially resolve to:
            //     Typ::Resource("Foo")
            //
            // This ensures backwards compatibility by updating that resource
            // name to the alias name, so it becomes:
            //     Typ::Resource("postgresql")
            Typ::Resource(name) if name != type_name => {
                *name = type_name.to_owned();
            }

            // LIST TYPES:
            // For lists, e.g. `type PostgresqlList = [object]`,
            // we recursively call `update_name` on the inner type,
            // so the same renaming logic applies inside the list.
            Typ::List(list) => {
                update_name(list, type_name);
            }
            _ => {}
        }
    }

    update_name(&mut resolved_type.0, type_name);

    type_resolver.insert(type_name.to_owned(), resolved_type.clone());

    // `top_level_call` indicates whether the current invocation of the function
    // is at the topmost level (e.g., the immediate parameters of the main function).
    // When true:
    // - Type references within object properties (e.g., nested interfaces) are recursively resolved
    //   up to a default depth to inline and fully materialize their structure.
    if top_level_call {
        resolve_type_ref(type_resolver, &mut resolved_type.0);
    }

    Some(resolved_type)
}

fn tstype_to_typ(
    symbol_table: &HashMap<String, TypeDecl>,
    type_resolver: &mut HashMap<String, (Typ, bool)>,
    ts_type: &TsType,
    top_level_call: bool,
) -> (Typ, bool) {
    let Some(_level) = type_budget::enter().filter(|_| type_budget::take(1)) else {
        return (Typ::Unknown, false);
    };
    match ts_type {
        TsType::TsKeywordType(t) => (
            match t.kind {
                TsKeywordTypeKind::TsObjectKeyword => {
                    Typ::Object(ObjectType::new(None, Some(vec![])))
                }
                TsKeywordTypeKind::TsBooleanKeyword => Typ::Bool,
                TsKeywordTypeKind::TsBigIntKeyword => Typ::Int,
                TsKeywordTypeKind::TsNumberKeyword => Typ::Float,
                TsKeywordTypeKind::TsStringKeyword => Typ::Str(None),
                _ => Typ::Unknown,
            },
            false,
        ),
        TsType::TsTypeLit(TsTypeLit { members, .. }) => {
            let properties = members
                .into_iter()
                .filter_map(|x| match x {
                    TsTypeElement::TsPropertySignature(TsPropertySignature {
                        key,
                        type_ann,
                        ..
                    }) => match (*key.to_owned(), type_ann) {
                        (Expr::Ident(Ident { sym, .. }), type_ann) => Some(ObjectProperty {
                            key: sym.to_string(),
                            typ: type_ann
                                .as_ref()
                                .map(|typ| {
                                    Box::new(
                                        tstype_to_typ(
                                            symbol_table,
                                            type_resolver,
                                            &*typ.type_ann,
                                            top_level_call,
                                        )
                                        .0,
                                    )
                                })
                                .unwrap_or(Box::new(Typ::Unknown)),
                        }),
                        _ => None,
                    },
                    _ => None,
                })
                .collect();
            (Typ::Object(ObjectType::new(None, Some(properties))), false)
        }
        TsType::TsParenthesizedType(TsParenthesizedType { type_ann, .. }) => {
            tstype_to_typ(symbol_table, type_resolver, type_ann, top_level_call)
        }
        // TODO: we can do better here and extract the inner type of array
        TsType::TsArrayType(TsArrayType { elem_type, .. }) => (
            Typ::List(Box::new(
                tstype_to_typ(symbol_table, type_resolver, &**elem_type, top_level_call).0,
            )),
            false,
        ),
        TsType::TsLitType(TsLitType { lit: TsLit::Str(Str { value, .. }), .. }) => {
            (Typ::Str(Some(vec![value.to_string()])), false)
        }
        TsType::TsOptionalType(TsOptionalType { type_ann, .. }) => (
            tstype_to_typ(symbol_table, type_resolver, type_ann, top_level_call).0,
            true,
        ),
        TsType::TsUnionOrIntersectionType(TsUnionOrIntersectionType::TsUnionType(
            TsUnionType { types, .. },
        )) => {
            let (is_undefined_option, undefined_position) = if types.len() == 2 {
                (true, find_undefined(types))
            } else if types.into_iter().all(|x| {
                x.as_ts_lit_type().is_some_and(|y| y.lit.as_str().is_some())
                    || x.as_ts_keyword_type().is_some_and(|y| {
                        y.kind == TsKeywordTypeKind::TsUndefinedKeyword
                            || y.kind == TsKeywordTypeKind::TsStringKeyword
                            || y.kind == TsKeywordTypeKind::TsNullKeyword
                    })
            }) {
                (false, find_undefined(types))
            } else {
                (false, None)
            };

            if is_undefined_option && undefined_position.is_some() {
                let other_p = if undefined_position.unwrap() == 0 {
                    1
                } else {
                    0
                };
                (
                    tstype_to_typ(symbol_table, type_resolver, &types[other_p], top_level_call).0,
                    true,
                )
            } else {
                if types.len() > 1 {
                    let one_of_values: Vec<OneOfVariant> = types
                        .into_iter()
                        .map_while(|t| {
                            parse_one_of_type(symbol_table, type_resolver, t, top_level_call)
                        })
                        .collect();

                    if one_of_values.len() == types.len() {
                        return (Typ::OneOf(one_of_values), false);
                    }
                }

                let literals = types
                    .into_iter()
                    .filter(|x| match ***x {
                        TsType::TsKeywordType(TsKeywordType { kind, .. }) => {
                            kind != TsKeywordTypeKind::TsStringKeyword
                                && kind != TsKeywordTypeKind::TsUndefinedKeyword
                                && kind != TsKeywordTypeKind::TsNullKeyword
                        }
                        _ => true,
                    })
                    .map(|x| match &**x {
                        TsType::TsLitType(TsLitType {
                            lit: TsLit::Str(Str { value, .. }), ..
                        }) => Some(value.to_string()),
                        _ => None,
                    })
                    .collect::<Vec<_>>();
                if literals.iter().find(|x| x.is_none()).is_some() {
                    (Typ::Unknown, false)
                } else {
                    (
                        Typ::Str(Some(literals.into_iter().filter_map(|x| x).collect())),
                        undefined_position.is_some(),
                    )
                }
            }
        }
        TsType::TsTypeRef(TsTypeRef { type_name, type_params, .. }) => {
            let sym = match type_name {
                TsEntityName::Ident(Ident { sym, .. }) => sym,
                TsEntityName::TsQualifiedName(p) => &*p.right.sym,
            };

            match sym.to_string().as_str() {
                "Resource" => (
                    Typ::Resource(
                        type_params
                            .as_ref()
                            .and_then(|x| {
                                x.params.get(0).and_then(|y| {
                                    y.as_ts_lit_type().and_then(|z| {
                                        z.lit.as_str().map(|a| a.to_owned().value.to_string())
                                    })
                                })
                            })
                            .unwrap_or_else(|| "unknown".to_string()),
                    ),
                    false,
                ),
                "Date" => (Typ::Datetime, false),
                "Base64" => (Typ::Bytes, false),
                "Email" => (Typ::Email, false),
                "Sql" => (Typ::Sql, false),
                symbol @ _ if symbol.starts_with("DynSelect_") => (
                    Typ::DynSelect(symbol.strip_prefix("DynSelect_").unwrap().to_string()),
                    false,
                ),
                symbol @ _ if symbol.starts_with("DynMultiselect_") => (
                    Typ::DynMultiselect(
                        symbol.strip_prefix("DynMultiselect_").unwrap().to_string(),
                    ),
                    false,
                ),
                symbol @ _ => {
                    let symbol = to_snake_case(symbol);
                    resolve_ts_interface_and_type_alias(
                        &symbol,
                        symbol_table,
                        type_resolver,
                        top_level_call,
                    )
                    .unwrap_or_else(|| (Typ::Resource(symbol), false))
                }
            }
        }
        _ => (Typ::Unknown, false),
    }
}

fn parse_one_of_type(
    symbol_table: &HashMap<String, TypeDecl>,
    type_resolver: &mut HashMap<String, (Typ, bool)>,
    x: &Box<TsType>,
    top_level_call: bool,
) -> Option<OneOfVariant> {
    match &**x {
        TsType::TsTypeLit(TsTypeLit { members, .. }) => {
            let label = one_of_label(members)?;
            let properties =
                one_of_properties(symbol_table, type_resolver, members, top_level_call);
            Some(OneOfVariant { label, properties })
        }
        TsType::TsTypeRef(TsTypeRef { type_name, .. }) => {
            let label = type_name.as_ident()?.sym.to_string();
            match label.as_str() {
                symbol
                    if ["Resource", "Date", "Base64", "Email", "Sql"]
                        .iter()
                        .any(|s| *s == symbol)
                        || symbol.starts_with("DynSelect_")
                        || symbol.starts_with("DynMultiselect_") =>
                {
                    return None
                }
                symbol @ _ => {
                    let Typ::Object(ObjectType { props: Some(properties), .. }) =
                        resolve_ts_interface_and_type_alias(
                            symbol,
                            symbol_table,
                            type_resolver,
                            top_level_call,
                        )
                        .unwrap_or_else(|| (Typ::Resource(to_snake_case(symbol)), false))
                        .0
                    else {
                        return None;
                    };

                    Some(OneOfVariant { label, properties })
                }
            }
        }
        _ => None,
    }
}

fn one_of_label(members: &Vec<TsTypeElement>) -> Option<String> {
    members.iter().find_map(|y| {
        let TsTypeElement::TsPropertySignature(TsPropertySignature { key, type_ann, .. }) = y
        else {
            return None;
        };

        let Expr::Ident(Ident { sym, .. }) = &**key else {
            return None;
        };
        if sym != "label" && sym != "kind" {
            return None;
        }

        let Some(type_ann) = type_ann.as_ref() else {
            return None;
        };
        let TsType::TsLitType(TsLitType { lit: TsLit::Str(Str { value, .. }), .. }) =
            &*type_ann.type_ann
        else {
            return None;
        };

        Some(value.to_string())
    })
}

fn one_of_properties(
    symbol_table: &HashMap<String, TypeDecl>,
    type_resolver: &mut HashMap<String, (Typ, bool)>,
    members: &Vec<TsTypeElement>,
    top_level_call: bool,
) -> Vec<ObjectProperty> {
    members
        .iter()
        .filter_map(|x| {
            let TsTypeElement::TsPropertySignature(TsPropertySignature { key, type_ann, .. }) = x
            else {
                return None;
            };

            let Expr::Ident(Ident { sym, .. }) = *key.to_owned() else {
                return None;
            };
            let typ = type_ann
                .as_ref()
                .map(|typ| {
                    tstype_to_typ(symbol_table, type_resolver, &*typ.type_ann, top_level_call).0
                })
                .unwrap_or(Typ::Unknown);

            Some(ObjectProperty { key: sym.to_string(), typ: Box::new(typ) })
        })
        .collect()
}

fn ts_type_to_string(ts_type: &TsType) -> Option<String> {
    match ts_type {
        TsType::TsKeywordType(t) => Some(
            match t.kind {
                TsKeywordTypeKind::TsStringKeyword => "string",
                TsKeywordTypeKind::TsNumberKeyword => "number",
                TsKeywordTypeKind::TsBooleanKeyword => "boolean",
                TsKeywordTypeKind::TsObjectKeyword => "object",
                TsKeywordTypeKind::TsBigIntKeyword => "bigint",
                TsKeywordTypeKind::TsAnyKeyword => "any",
                _ => return None,
            }
            .to_string(),
        ),
        TsType::TsTypeRef(TsTypeRef { type_name, .. }) => match type_name {
            TsEntityName::Ident(Ident { sym, .. }) => Some(sym.to_string()),
            _ => None,
        },
        _ => None,
    }
}

fn get_array_elem_type(ts_type: &TsType) -> Option<&TsType> {
    match ts_type {
        TsType::TsArrayType(TsArrayType { elem_type, .. }) => Some(elem_type),
        _ => None,
    }
}

/// Detects union types of the form `T | T[]` or `T[] | T` and returns
/// the original type string (e.g. "string | string[]").
fn detect_union_array_otyp(ts_type: &TsType) -> Option<String> {
    let TsType::TsUnionOrIntersectionType(TsUnionOrIntersectionType::TsUnionType(TsUnionType {
        types,
        ..
    })) = ts_type
    else {
        return None;
    };

    if types.len() != 2 {
        return None;
    }

    // Check pattern: T | T[]
    if let (Some(scalar_name), Some(array_elem)) =
        (ts_type_to_string(&types[0]), get_array_elem_type(&types[1]))
    {
        if let Some(elem_name) = ts_type_to_string(array_elem) {
            if scalar_name == elem_name {
                return Some(format!("{} | {}[]", scalar_name, elem_name));
            }
        }
    }

    // Check pattern: T[] | T
    if let (Some(array_elem), Some(scalar_name)) =
        (get_array_elem_type(&types[0]), ts_type_to_string(&types[1]))
    {
        if let Some(elem_name) = ts_type_to_string(array_elem) {
            if scalar_name == elem_name {
                return Some(format!("{}[] | {}", elem_name, scalar_name));
            }
        }
    }

    None
}

fn find_undefined(types: &Vec<Box<TsType>>) -> Option<usize> {
    types.into_iter().position(|x| match **x {
        TsType::TsKeywordType(TsKeywordType { kind, .. }) => {
            kind == TsKeywordTypeKind::TsUndefinedKeyword
                || kind == TsKeywordTypeKind::TsNullKeyword
        }
        _ => false,
    })
}

#[cfg(target_arch = "wasm32")]
#[wasm_bindgen]
extern "C" {
    pub fn eval(s: &str) -> JsValue;
    pub fn alert(s: &str);
    #[wasm_bindgen(js_namespace = console)]
    fn log(s: &str);

}

#[cfg(target_arch = "wasm32")]
pub fn eval_sync(code: &str) -> Result<serde_json::Value, String> {
    serde_wasm_bindgen::from_value(eval(format!("let x = {}; x", code).as_str()))
        .map_err(|err| format!("Cannot deserialize value: {:?}", err))
}

#[cfg(not(target_arch = "wasm32"))]
pub fn eval_sync(_code: &str) -> Result<serde_json::Value, String> {
    // The server parses signatures with defaults too: a default that is not JSON
    // (`{ a: 1 }`, `['x']`) is then left out rather than failing the parse.
    Err("evaluating a JavaScript default needs the wasm build".to_string())
}
