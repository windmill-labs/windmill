/*
 * Author: Ruben Fiszel
 * Copyright: Windmill Labs, Inc 2022
 * This file and its contents are licensed under the AGPLv3 License.
 * Please see the included NOTICE for copyright information and
 * LICENSE-AGPL for a copy of the license.
 */

use std::collections::HashMap;

use itertools::Itertools;

use serde_json::json;
use windmill_parser::{json_to_typ, Arg, MainArgSignature, ObjectType, Typ};

use ruff_python_ast::{
    Expr, ExprAttribute, ExprDict, ExprList, ExprName, Number, Parameters, Stmt, StmtAssign,
    StmtClassDef, StmtFunctionDef,
};
use ruff_python_parser::parse_module;

pub mod imports;
mod imports_mapping;
pub mod pydantic_parser;

const FUNCTION_CALL: &str = "<function call>";

/// Get the simple type name from an expression (e.g. `str`, `int`).
fn simple_type_name(e: &Expr) -> Option<&str> {
    match e {
        Expr::Name(ExprName { id, .. }) => Some(id.as_ref()),
        _ => None,
    }
}

/// If `e` is `list[T]` or `List[T]`, return the inner expression `T`.
fn list_elem_expr(e: &Expr) -> Option<&Expr> {
    match e {
        Expr::Subscript(x) => match x.value.as_ref() {
            Expr::Name(ExprName { id, .. }) if id == "list" || id == "List" => {
                Some(x.slice.as_ref())
            }
            _ => None,
        },
        _ => None,
    }
}

/// Detect `T | list[T]` or `list[T] | T` union patterns.
/// Returns the original type string (e.g. "str | list[str]") for use as `otyp`.
fn detect_py_union_array_otyp(e: &Expr) -> Option<String> {
    let Expr::BinOp(x) = e else { return None };
    // T | list[T]
    if let (Some(scalar), Some(elem)) = (simple_type_name(&x.left), list_elem_expr(&x.right)) {
        if let Some(elem_name) = simple_type_name(elem) {
            if scalar == elem_name {
                return Some(format!("{} | list[{}]", scalar, elem_name));
            }
        }
    }
    // list[T] | T
    if let (Some(elem), Some(scalar)) = (list_elem_expr(&x.left), simple_type_name(&x.right)) {
        if let Some(elem_name) = simple_type_name(elem) {
            if scalar == elem_name {
                return Some(format!("list[{}] | {}", elem_name, scalar));
            }
        }
    }
    None
}

/// Cheap string-based check to see if code might contain Pydantic models or dataclasses.
/// Returns true if we should do full AST parsing for type detection, false otherwise.
/// This avoids expensive parsing for the common case where scripts don't use these features.
fn should_parse_for_models(code: &str) -> bool {
    code.contains("BaseModel")
        || code.contains("from pydantic")
        || code.contains("import pydantic")
        || code.contains("@dataclass")
        || code.contains("from dataclasses")
        || code.contains("import dataclasses")
}

/// What follows `def <name>` or `async def <name>` on a line opening that function's
/// parameters or type parameters.
fn strip_def<'a>(line: &'a str, name: &str) -> Option<&'a str> {
    let rest = line
        .strip_prefix("async def ")
        .or_else(|| line.strip_prefix("def "))?
        .strip_prefix(name)?;
    (rest.starts_with('(') || rest.starts_with('[')).then_some(rest)
}

fn filter_non_main(code: &str, main_name: &str) -> String {
    let mut filtered_code = String::new();
    let mut code_iter = code.split("\n");
    let mut remaining: String = String::new();
    while let Some(line) = code_iter.next() {
        if let Some(rest) = strip_def(line, main_name) {
            filtered_code += &line[..line.len() - rest.len()];
            remaining += rest;
            remaining += "\n";
            remaining += &code_iter.join("\n");
            break;
        }
    }
    if filtered_code.is_empty() {
        return String::new();
    }
    let mut chars = remaining.chars();

    // PEP 695 type parameters, `def main[T](x: T)`, sit between the name and the parameters.
    if remaining.starts_with('[') {
        let mut open_brackets = 0;
        for c in chars.by_ref() {
            if c == '[' {
                open_brackets += 1;
            } else if c == ']' {
                open_brackets -= 1;
            }
            filtered_code.push(c);
            if open_brackets == 0 {
                break;
            }
        }
    }
    if chars.next() != Some('(') {
        return String::new();
    }
    filtered_code.push('(');
    let mut open_parens = 1;

    while let Some(c) = chars.next() {
        if c == '(' {
            open_parens += 1;
        } else if c == ')' {
            open_parens -= 1;
        }
        filtered_code.push(c);
        if open_parens == 0 {
            break;
        }
    }

    filtered_code.push_str(": return");
    return filtered_code;
}

/// Data extracted from parsing the Python code
struct CodeMetadata {
    enums: HashMap<String, EnumInfo>,
    descriptions: HashMap<String, String>,
}

/// Information about an Enum class
struct EnumInfo {
    values: Vec<String>,
    members: HashMap<String, String>,
}

fn has_enum_keyword(code: &str) -> bool {
    code.contains("Enum")
}

/// Extract only class and function definitions from code (prepass filtering)
fn filter_relevant_statements(code: &str) -> String {
    let mut result = Vec::new();
    let mut lines = code.lines().peekable();

    while let Some(line) = lines.next() {
        let trimmed = line.trim_start();

        if trimmed.starts_with("class ")
            || trimmed.starts_with("def ")
            || trimmed.starts_with("async def ")
        {
            result.push(line);
            let base_indent = line.len() - trimmed.len();

            while let Some(&next_line) = lines.peek() {
                let next_trimmed = next_line.trim_start();
                let next_indent = next_line.len() - next_trimmed.len();

                if next_trimmed.is_empty() || next_indent > base_indent {
                    result.push(lines.next().unwrap());
                } else {
                    break;
                }
            }
        }
    }

    result.join("\n")
}

/// Extract Enum definitions and docstring descriptions lazily.
/// Only parses AST if relevant keywords are present.
fn extract_code_metadata(code: &str, main_name: &str) -> CodeMetadata {
    let mut enums = HashMap::new();
    let mut descriptions = HashMap::new();

    let has_enum = has_enum_keyword(code);
    let has_docstring = code.contains("Args:");

    if !has_enum && !has_docstring {
        return CodeMetadata { enums, descriptions };
    }

    let filtered_code = filter_relevant_statements(code);

    // The line-based prefilter cuts a block at a column-0 line inside a multiline
    // string (e.g. SQL in a triple-quoted literal), so fall back to the full source.
    let ast = match parse_module(&filtered_code).or_else(|_| parse_module(code)) {
        Ok(parsed) => parsed.into_suite(),
        Err(_) => return CodeMetadata { enums, descriptions },
    };

    for stmt in ast {
        match stmt {
            Stmt::ClassDef(class_def) if has_enum => {
                let is_enum = class_def.bases().iter().any(|base| {
                    matches!(base, Expr::Name(ExprName { id, .. })
                        if id == "Enum" || id == "IntEnum" || id == "StrEnum"
                        || id == "Flag" || id == "IntFlag")
                });

                if is_enum {
                    let mut values = Vec::new();
                    let mut members = HashMap::new();

                    let StmtClassDef { name, body, .. } = class_def;
                    for item in body {
                        if let Stmt::Assign(StmtAssign { targets, value, .. }) = item {
                            if let Some(Expr::Name(ExprName { id: target_name, .. })) =
                                targets.first()
                            {
                                if !target_name.starts_with('_') {
                                    if let Expr::StringLiteral(val) = value.as_ref() {
                                        let val = val.value.to_str();
                                        values.push(val.to_string());
                                        members.insert(target_name.to_string(), val.to_string());
                                    }
                                }
                            }
                        }
                    }

                    if !values.is_empty() {
                        enums.insert(name.to_string(), EnumInfo { values, members });
                    }
                }
            }
            Stmt::FunctionDef(StmtFunctionDef { name: func_name, body, .. })
                if has_docstring && func_name.as_str() == main_name =>
            {
                if let Some(Stmt::Expr(expr_stmt)) = body.first() {
                    if let Expr::StringLiteral(docstring) = expr_stmt.value.as_ref() {
                        descriptions = parse_docstring_args(docstring.value.to_str());
                    }
                }
            }
            _ => {}
        }
    }

    CodeMetadata { enums, descriptions }
}

/// Parse docstring Args: section (format: "param_name (type): Description")
fn parse_docstring_args(docstring: &str) -> HashMap<String, String> {
    let mut descriptions = HashMap::new();
    let mut in_args_section = false;
    let mut base_indent: Option<usize> = None;

    for line in docstring.lines() {
        let trimmed = line.trim();

        if trimmed == "Args:" {
            in_args_section = true;
            base_indent = None;
            continue;
        }

        if in_args_section {
            if trimmed.is_empty() {
                continue;
            }

            let indent = line.len() - line.trim_start().len();

            if base_indent.is_none() && !trimmed.is_empty() {
                base_indent = Some(indent);
            }

            if let Some(base) = base_indent {
                if indent < base && trimmed.ends_with(':') {
                    break;
                }
            }

            if let Some(colon_pos) = trimmed.find(':') {
                let before_colon = &trimmed[..colon_pos];
                let description = trimmed[colon_pos + 1..].trim();

                if let Some(paren_pos) = before_colon.find('(') {
                    let param_name = before_colon[..paren_pos].trim();
                    descriptions.insert(param_name.to_string(), description.to_string());
                } else {
                    descriptions.insert(before_colon.trim().to_string(), description.to_string());
                }
            }
        }
    }

    descriptions
}

/// A line that reads as the definition of `main_name` can also sit inside a string, a docstring
/// showing an example for instance. When several lines do, only the parsed module tells which
/// one is the function.
fn main_params_among_lookalikes(code: &str, main_name: &str) -> Option<Parameters> {
    code.split('\n')
        .filter(|line| strip_def(line, main_name).is_some())
        .nth(1)?;
    parse_module(code)
        .ok()?
        .into_suite()
        .into_iter()
        .find_map(|x| match x {
            Stmt::FunctionDef(StmtFunctionDef { name, parameters, .. })
                if name.as_str() == main_name =>
            {
                Some(*parameters)
            }
            _ => None,
        })
}

/// skip_params is a micro optimization for when we just want to find the main
/// function without parsing all the params.
pub fn parse_python_signature(
    code: &str,
    override_main: Option<String>,
    skip_params: bool,
) -> anyhow::Result<MainArgSignature> {
    windmill_parser::with_parser_stack(code, || {
        parse_python_signature_inner(code, override_main, skip_params)
    })
    .map_err(anyhow::Error::msg)?
}

fn parse_python_signature_inner(
    code: &str,
    override_main: Option<String>,
    skip_params: bool,
) -> anyhow::Result<MainArgSignature> {
    let main_name = override_main.unwrap_or("main".to_string());

    let has_preprocessor = !filter_non_main(code, "preprocessor").is_empty();

    // Optimization: Parse code only once
    // - If models detected: parse full code, extract main from it, keep AST for type detection
    // - If no models: parse only the filtered main function
    let (params, module) = if should_parse_for_models(code) {
        // Parse full code once for both Pydantic detection and signature extraction
        let ast = parse_module(code)
            .map_err(|e| anyhow::anyhow!("Error parsing code: {}", e.to_string()))?
            .into_suite();

        // Extract main function from full AST
        let params = ast.iter().find_map(|x| match x {
            Stmt::FunctionDef(StmtFunctionDef { name, parameters, .. })
                if name.as_str() == main_name =>
            {
                Some(parameters.as_ref().clone())
            }
            _ => None,
        });

        // Keep AST for Pydantic/dataclass detection
        (params, Some(ast))
    } else if let Some(params) = main_params_among_lookalikes(code, &main_name) {
        (Some(params), None)
    } else {
        // No models detected - parse only the filtered main function
        let filtered_code = filter_non_main(code, &main_name);
        if filtered_code.is_empty() {
            (None, None)
        } else {
            let ast = parse_module(&filtered_code)
                .map_err(|e| anyhow::anyhow!("Error parsing code: {}", e.to_string()))?
                .into_suite();

            let params = ast.into_iter().find_map(|x| match x {
                Stmt::FunctionDef(StmtFunctionDef { name, parameters, .. })
                    if name.as_str() == main_name =>
                {
                    Some(*parameters)
                }
                _ => None,
            });

            (params, None)
        }
    };

    // Mirror the runtime detector `is_wac_v2_py` in `windmill-worker/src/wac_executor.rs`:
    // a wmill import + an `@workflow` decorator is sufficient. `@task` is optional —
    // a workflow that only uses inline `step()` calls still goes through the WAC runner,
    // and labelling it as `wac` here is what aligns the editor badge with execution.
    let is_wac_v2 = (code.contains("@workflow") || code.contains("workflow("))
        && (code.contains("import wmill") || code.contains("from wmill"));

    // Check if main function was found
    if params.is_none() {
        return Ok(MainArgSignature {
            star_args: false,
            star_kwargs: false,
            args: vec![],
            auto_kind: if is_wac_v2 {
                Some("wac".to_string())
            } else {
                Some("lib".to_string())
            },
            has_preprocessor: Some(has_preprocessor),
            ..Default::default()
        });
    }

    if !skip_params && params.is_some() {
        let params = params.unwrap();
        // Two-pass approach for lazy metadata extraction:
        // Pass 1: Parse types without enum info to determine if metadata is needed
        // Pass 2: Re-parse unknown types with metadata only if necessary
        // This ensures zero overhead for scripts without enums/docstrings

        let empty_enums = HashMap::new();
        let scope = module.as_deref().map(pydantic_parser::ModelScope::new);
        let module_ref = scope.as_ref();
        let args_first_pass: Vec<_> = params
            .args
            .iter()
            .enumerate()
            .map(|(i, x)| {
                let arg_name = x.parameter.name.to_string();
                let (typ, has_default) = x
                    .parameter
                    .annotation
                    .as_deref()
                    .map_or((Typ::Unknown, false), |e| {
                        parse_expr(e, &empty_enums, module_ref, 0)
                    });
                (i, arg_name, typ, has_default)
            })
            .collect();

        // Determine if we need to extract metadata from the code
        let has_potential_enums = args_first_pass
            .iter()
            .any(|(_, _, typ, _)| matches!(typ, Typ::Resource(_)));

        let metadata = if has_potential_enums || code.contains("Args:") {
            extract_code_metadata(code, &main_name)
        } else {
            CodeMetadata { enums: HashMap::new(), descriptions: HashMap::new() }
        };

        // Build final args, re-parsing Resource types as enums if metadata was extracted
        Ok(MainArgSignature {
            star_args: params.vararg.is_some(),
            star_kwargs: params.kwarg.is_some(),
            args: args_first_pass
                .into_iter()
                .map(|(i, arg_name, mut typ, mut has_default)| {
                    if matches!(typ, Typ::Resource(_)) && !metadata.enums.is_empty() {
                        if let Some(annotation) = params.args[i].parameter.annotation.as_deref() {
                            (typ, has_default) =
                                parse_expr(annotation, &metadata.enums, module_ref, 0);
                        }
                    }

                    let default = params.args[i]
                        .default
                        .as_deref()
                        .and_then(|expr| to_value(expr, &metadata.enums, 0));

                    let should_get_type_from_default = match &typ {
                        Typ::Unknown => true,
                        // if the type is a list of unknowns, we should get the type from the default
                        Typ::List(inner) => matches!(inner.as_ref(), Typ::Unknown),
                        _ => false,
                    };

                    if should_get_type_from_default
                        && default.is_some()
                        && default != Some(json!(FUNCTION_CALL))
                    {
                        typ = json_to_typ(default.as_ref().unwrap(), false);
                    }

                    // if the type is still a list of unknowns after checking the default, we set it to a list of strings to not break past behavior
                    match typ {
                        Typ::List(inner) if matches!(inner.as_ref(), Typ::Unknown) => {
                            typ = Typ::List(Box::new(Typ::Str(None)));
                        }
                        _ => {}
                    }

                    // Detect T | list[T] union types and set otyp for
                    // debounce accumulation support. Falls back to docstring
                    // description if no union array pattern is found.
                    let union_otyp = params.args[i]
                        .parameter
                        .annotation
                        .as_deref()
                        .and_then(detect_py_union_array_otyp);

                    Arg {
                        otyp: union_otyp.or_else(|| {
                            metadata.descriptions.get(&arg_name).map(|d| d.to_string())
                        }),
                        name: arg_name,
                        typ,
                        has_default: has_default || default.is_some(),
                        default,
                        oidx: None,
                        otyp_inferred: false,
                    }
                })
                .collect(),
            auto_kind: if is_wac_v2 {
                Some("wac".to_string())
            } else {
                None
            },
            has_preprocessor: Some(has_preprocessor),
            ..Default::default()
        })
    } else {
        Ok(MainArgSignature {
            star_args: false,
            star_kwargs: false,
            args: vec![],
            auto_kind: if is_wac_v2 {
                Some("wac".to_string())
            } else if params.is_none() {
                Some("lib".to_string())
            } else {
                None
            },
            has_preprocessor: Some(has_preprocessor),
            ..Default::default()
        })
    }
}

/// Deepest nesting of an annotation or a default value turned into a schema. The schema is
/// serialized and parsed again downstream, by code that recurses per level and refuses JSON
/// nested more than 128 levels deep.
const MAX_SCHEMA_DEPTH: usize = pydantic_parser::MAX_RECURSION_DEPTH;

fn parse_expr(
    e: &Expr,
    enums: &HashMap<String, EnumInfo>,
    module: Option<&pydantic_parser::ModelScope>,
    depth: usize,
) -> (Typ, bool) {
    if depth > MAX_SCHEMA_DEPTH {
        return (Typ::Unknown, false);
    }
    match e {
        Expr::Name(ExprName { id, .. }) => (parse_typ(id.as_ref(), enums, module, depth), false),
        Expr::Attribute(x) => {
            if let Some(name) = x.value.as_name_expr() {
                match name.id.as_str() {
                    "wmill" => (parse_typ(x.attr.as_str(), enums, module, depth), false),
                    "datetime" => {
                        let full_name = format!("datetime.{}", x.attr.as_str());
                        (parse_typ(&full_name, enums, module, depth), false)
                    }
                    _ => (Typ::Unknown, false),
                }
            } else {
                (Typ::Unknown, false)
            }
        }
        Expr::BinOp(x) => {
            if x.right.is_none_literal_expr() {
                (parse_expr(&x.left, enums, module, depth + 1).0, true)
            } else if detect_py_union_array_otyp(e).is_some() {
                // T | list[T] — parsed type is Unknown; otyp is set separately
                (Typ::Unknown, false)
            } else {
                (Typ::Unknown, false)
            }
        }
        Expr::Subscript(x) => match x.value.as_ref() {
            Expr::Name(ExprName { id, .. }) => match id.as_str() {
                "Literal" => {
                    let values = match x.slice.as_ref() {
                        Expr::Tuple(elts) => {
                            let v: Vec<String> = elts
                                .elts
                                .iter()
                                .map(|x| match x {
                                    Expr::StringLiteral(s) => Some(s.value.to_str().to_string()),
                                    _ => None,
                                })
                                .filter_map(|x| x)
                                .collect();
                            if v.is_empty() {
                                None
                            } else {
                                Some(v)
                            }
                        }
                        _ => None,
                    };
                    (Typ::Str(values), false)
                }
                "List" | "list" => (
                    Typ::List(Box::new(parse_expr(&x.slice, enums, module, depth + 1).0)),
                    false,
                ),
                "Optional" => (parse_expr(&x.slice, enums, module, depth + 1).0, true),
                _ => (Typ::Unknown, false),
            },
            _ => (Typ::Unknown, false),
        },
        _ => (Typ::Unknown, false),
    }
}

fn parse_typ(
    id: &str,
    enums: &HashMap<String, EnumInfo>,
    module: Option<&pydantic_parser::ModelScope>,
    depth: usize,
) -> Typ {
    if let Some(enum_info) = enums.get(id) {
        return Typ::Str(Some(enum_info.values.clone()));
    }

    match id {
        "str" => Typ::Str(None),
        "float" => Typ::Float,
        "int" => Typ::Int,
        "bool" => Typ::Bool,
        "dict" => Typ::Object(ObjectType::new(None, Some(vec![]))),
        "list" => Typ::List(Box::new(Typ::Unknown)),
        "bytes" => Typ::Bytes,
        "datetime" => Typ::Datetime,
        "datetime.datetime" => Typ::Datetime,
        "date" => Typ::Date,
        "datetime.date" => Typ::Date,
        "Sql" | "sql" => Typ::Sql,
        x @ _ if x.starts_with("DynSelect_") => {
            Typ::DynSelect(x.strip_prefix("DynSelect_").unwrap().to_string())
        }
        x @ _ if x.starts_with("DynMultiselect_") => {
            Typ::DynMultiselect(x.strip_prefix("DynMultiselect_").unwrap().to_string())
        }
        _ => {
            // Check if it's a Pydantic model or dataclass
            if let Some(module) = module {
                if let Some(object_type) = module.detect_model_type(id, depth) {
                    return Typ::Object(object_type);
                }
            }

            // Fallback to Resource if not a model
            Typ::Resource(map_resource_name(id))
        }
    }
}

fn map_resource_name(x: &str) -> String {
    match x {
        "S3Object" => "s3_object".to_string(),
        _ => x.to_string(),
    }
}

fn to_value(
    et: &Expr,
    enums: &HashMap<String, EnumInfo>,
    depth: usize,
) -> Option<serde_json::Value> {
    if depth > MAX_SCHEMA_DEPTH {
        return None;
    }
    match et {
        Expr::NoneLiteral(_) => Some(json!(null)),
        Expr::BooleanLiteral(b) => Some(json!(b.value)),
        Expr::StringLiteral(s) => Some(json!(s.value.to_str())),
        Expr::BytesLiteral(b) => Some(json!(b.value.bytes().collect::<Vec<u8>>())),
        Expr::NumberLiteral(n) => Some(match &n.value {
            Number::Int(i) => {
                serde_json::from_str(&i.to_string()).unwrap_or(json!("invalid number"))
            }
            Number::Float(f) => json!(f),
            Number::Complex { real, imag } => json!([real, imag]),
        }),
        Expr::EllipsisLiteral(_) => Some(json!("...")),
        Expr::Dict(ExprDict { items, .. }) => {
            let v = items
                .iter()
                .map(|item| {
                    let key = item
                        .key
                        .as_ref()
                        .map(|e| to_value(e, enums, depth + 1))
                        .flatten()
                        .and_then(|x| match x {
                            serde_json::Value::String(s) => Some(s),
                            _ => None,
                        })
                        .unwrap_or_else(|| "no_key".to_string());
                    (key, to_value(&item.value, enums, depth + 1))
                })
                .collect::<HashMap<String, _>>();
            Some(json!(v))
        }
        Expr::List(ExprList { elts, .. }) => {
            let v = elts
                .into_iter()
                .map(|x| to_value(&x, enums, depth + 1))
                .collect::<Vec<_>>();
            Some(json!(v))
        }
        Expr::Attribute(ExprAttribute { value, attr, .. }) => {
            // Handle Enum.MEMBER: returns enum value ("red") not member name ("RED")
            if let Expr::Name(ExprName { id: enum_name, .. }) = value.as_ref() {
                if let Some(enum_info) = enums.get(enum_name.as_str()) {
                    if let Some(enum_value) = enum_info.members.get(attr.as_str()) {
                        return Some(json!(enum_value));
                    }
                }
                Some(json!(attr.as_str()))
            } else {
                None
            }
        }
        Expr::Call { .. } => Some(json!(FUNCTION_CALL)),
        _ => None,
    }
}

#[cfg(test)]
mod tests {

    use serde_json::json;

    use super::*;

    #[test]
    fn test_parse_python_sig() -> anyhow::Result<()> {
        let code = "

import os

def main(test1: str, name: datetime.datetime = datetime.now(), byte: bytes = bytes(1), f = \"wewe\", g = 21, h = [1,2], i = True):

	print(f\"Hello World and a warm welcome especially to {name}\")
	print(\"The env variable at `all/pretty_secret`: \", os.environ.get(\"ALL_PRETTY_SECRET\"))
	return {\"len\": len(name), \"splitted\": name.split() }

";
        //println!("{}", serde_json::to_string()?);
        assert_eq!(
            parse_python_signature(code, None, false)?,
            MainArgSignature {
                star_args: false,
                star_kwargs: false,
                args: vec![
                    Arg {
                        otyp: None,
                        name: "test1".to_string(),
                        typ: Typ::Str(None),
                        default: None,
                        has_default: false,
                        oidx: None,
                        otyp_inferred: false,
                    },
                    Arg {
                        otyp: None,
                        name: "name".to_string(),
                        typ: Typ::Datetime,
                        default: Some(json!("<function call>")),
                        has_default: true,
                        oidx: None,
                        otyp_inferred: false,
                    },
                    Arg {
                        otyp: None,
                        name: "byte".to_string(),
                        typ: Typ::Bytes,
                        default: Some(json!("<function call>")),
                        has_default: true,
                        oidx: None,
                        otyp_inferred: false,
                    },
                    Arg {
                        otyp: None,
                        name: "f".to_string(),
                        typ: Typ::Str(None),
                        default: Some(json!("wewe")),
                        has_default: true,
                        oidx: None,
                        otyp_inferred: false,
                    },
                    Arg {
                        otyp: None,
                        name: "g".to_string(),
                        typ: Typ::Int,
                        default: Some(json!(21)),
                        has_default: true,
                        oidx: None,
                        otyp_inferred: false,
                    },
                    Arg {
                        otyp: None,
                        name: "h".to_string(),
                        typ: Typ::List(Box::new(Typ::Int)),
                        default: Some(json!([1, 2])),
                        has_default: true,
                        oidx: None,
                        otyp_inferred: false,
                    },
                    Arg {
                        otyp: None,
                        name: "i".to_string(),
                        typ: Typ::Bool,
                        default: Some(json!(true)),
                        has_default: true,
                        oidx: None,
                        otyp_inferred: false,
                    },
                ],
                auto_kind: None,
                has_preprocessor: Some(false),
                ..Default::default()
            }
        );

        Ok(())
    }

    #[test]
    fn test_parse_python_sig_2() -> anyhow::Result<()> {
        let code = "

import os

postgresql = dict
def main(test1: str,
    name: datetime.datetime = datetime.now(),
    byte: bytes = bytes(1),
    resource: postgresql = \"$res:g/all/resource\"):

	print(f\"Hello World and a warm welcome especially to {name}\")
	print(\"The env variable at `all/pretty_secret`: \", os.environ.get(\"ALL_PRETTY_SECRET\"))
	return {\"len\": len(name), \"splitted\": name.split() }

";
        //println!("{}", serde_json::to_string()?);
        assert_eq!(
            parse_python_signature(code, None, false)?,
            MainArgSignature {
                star_args: false,
                star_kwargs: false,
                args: vec![
                    Arg {
                        otyp: None,
                        name: "test1".to_string(),
                        typ: Typ::Str(None),
                        default: None,
                        has_default: false,
                        oidx: None,
                        otyp_inferred: false,
                    },
                    Arg {
                        otyp: None,
                        name: "name".to_string(),
                        typ: Typ::Datetime,
                        default: Some(json!("<function call>")),
                        has_default: true,
                        oidx: None,
                        otyp_inferred: false,
                    },
                    Arg {
                        otyp: None,
                        name: "byte".to_string(),
                        typ: Typ::Bytes,
                        default: Some(json!("<function call>")),
                        has_default: true,
                        oidx: None,
                        otyp_inferred: false,
                    },
                    Arg {
                        otyp: None,
                        name: "resource".to_string(),
                        typ: Typ::Resource("postgresql".to_string()),
                        default: Some(json!("$res:g/all/resource")),
                        has_default: true,
                        oidx: None,
                        otyp_inferred: false,
                    }
                ],
                auto_kind: None,
                has_preprocessor: Some(false),
                ..Default::default()
            }
        );

        Ok(())
    }

    #[test]
    fn test_parse_python_sig_3() -> anyhow::Result<()> {
        let code = "

import os

def main(test1: str,
    s3o: wmill.S3Object,
    name = \"test\",
    byte: bytes = bytes(1)): return

";
        //println!("{}", serde_json::to_string()?);
        assert_eq!(
            parse_python_signature(code, None, false)?,
            MainArgSignature {
                star_args: false,
                star_kwargs: false,
                args: vec![
                    Arg {
                        otyp: None,
                        name: "test1".to_string(),
                        typ: Typ::Str(None),
                        default: None,
                        has_default: false,
                        oidx: None,
                        otyp_inferred: false,
                    },
                    Arg {
                        otyp: None,
                        name: "s3o".to_string(),
                        typ: Typ::Resource("s3_object".to_string()),
                        default: None,
                        has_default: false,
                        oidx: None,
                        otyp_inferred: false,
                    },
                    Arg {
                        otyp: None,
                        name: "name".to_string(),
                        typ: Typ::Str(None),
                        default: Some(json!("test")),
                        has_default: true,
                        oidx: None,
                        otyp_inferred: false,
                    },
                    Arg {
                        otyp: None,
                        name: "byte".to_string(),
                        typ: Typ::Bytes,
                        default: Some(json!("<function call>")),
                        has_default: true,
                        oidx: None,
                        otyp_inferred: false,
                    }
                ],
                auto_kind: None,
                has_preprocessor: Some(false),
                ..Default::default()
            }
        );

        Ok(())
    }

    #[test]
    fn test_parse_python_sig_4() -> anyhow::Result<()> {
        let code = r#"

import os

def main(test1: Literal["foo", "bar"], test2: List[Literal["foo", "bar"]]): return

"#;
        //println!("{}", serde_json::to_string()?);
        assert_eq!(
            parse_python_signature(code, None, false)?,
            MainArgSignature {
                star_args: false,
                star_kwargs: false,
                args: vec![
                    Arg {
                        otyp: None,
                        name: "test1".to_string(),
                        typ: Typ::Str(Some(vec!["foo".to_string(), "bar".to_string()])),
                        default: None,
                        has_default: false,
                        oidx: None,
                        otyp_inferred: false,
                    },
                    Arg {
                        otyp: None,
                        name: "test2".to_string(),
                        typ: Typ::List(Box::new(Typ::Str(Some(vec![
                            "foo".to_string(),
                            "bar".to_string()
                        ])))),
                        default: None,
                        has_default: false,
                        oidx: None,
                        otyp_inferred: false,
                    }
                ],
                auto_kind: None,
                has_preprocessor: Some(false),
                ..Default::default()
            }
        );

        Ok(())
    }

    #[test]
    fn test_parse_python_sig_5() -> anyhow::Result<()> {
        let code = r#"

import os

def main(test1: DynSelect_foo): return

"#;
        //println!("{}", serde_json::to_string()?);
        assert_eq!(
            parse_python_signature(code, None, false)?,
            MainArgSignature {
                star_args: false,
                star_kwargs: false,
                args: vec![Arg {
                    otyp: None,
                    name: "test1".to_string(),
                    typ: Typ::DynSelect("foo".to_string()),
                    default: None,
                    has_default: false,
                    oidx: None,
                    otyp_inferred: false,
                }],
                auto_kind: None,
                has_preprocessor: Some(false),
                ..Default::default()
            }
        );

        Ok(())
    }

    #[test]
    fn test_parse_python_sig_6() -> anyhow::Result<()> {
        let code = r#"

import os

def hello(): return

"#;
        //println!("{}", serde_json::to_string()?);
        assert_eq!(
            parse_python_signature(code, None, false)?,
            MainArgSignature {
                star_args: false,
                star_kwargs: false,
                args: vec![],
                auto_kind: Some("lib".to_string()),
                has_preprocessor: Some(false),
                ..Default::default()
            }
        );

        Ok(())
    }

    #[test]
    fn test_parse_python_sig_7() -> anyhow::Result<()> {
        let code = r#"

import os

def preprocessor(): return

def main(): return



"#;
        //println!("{}", serde_json::to_string()?);
        assert_eq!(
            parse_python_signature(code, None, false)?,
            MainArgSignature {
                star_args: false,
                star_kwargs: false,
                args: vec![],
                auto_kind: None,
                has_preprocessor: Some(true),
                ..Default::default()
            }
        );

        Ok(())
    }

    #[test]
    fn test_parse_python_sig_trailing_comment_on_def_line() -> anyhow::Result<()> {
        let code = r#"
def main(  # comment
    test1: str,
    test2: int,
): return
"#;
        assert_eq!(
            parse_python_signature(code, None, false)?,
            MainArgSignature {
                star_args: false,
                star_kwargs: false,
                args: vec![
                    Arg {
                        otyp: None,
                        name: "test1".to_string(),
                        typ: Typ::Str(None),
                        default: None,
                        has_default: false,
                        oidx: None,
                        otyp_inferred: false,
                    },
                    Arg {
                        otyp: None,
                        name: "test2".to_string(),
                        typ: Typ::Int,
                        default: None,
                        has_default: false,
                        oidx: None,
                        otyp_inferred: false,
                    }
                ],
                auto_kind: None,
                has_preprocessor: Some(false),
                ..Default::default()
            }
        );

        Ok(())
    }

    #[test]
    fn test_parse_python_wac_step_only() -> anyhow::Result<()> {
        // A WAC script that uses inline step() instead of @task should still be
        // detected as auto_kind = "wac" — the runtime path treats @task as
        // optional, and the editor badge needs to match.
        let code = r#"
from wmill import workflow, step

@workflow
async def main(x: str):
    return await step("k", lambda: x.upper())
"#;
        let sig = parse_python_signature(code, None, false)?;
        assert_eq!(sig.auto_kind, Some("wac".to_string()));
        Ok(())
    }

    #[test]
    fn test_parse_python_wac_main_decorator() -> anyhow::Result<()> {
        // Reproducer for issue #8945: a workflow-as-code script using the
        // standard `@workflow async def main(...)` template must be detected
        // as auto_kind = "wac", not None.
        let code = r#"
from wmill import task, workflow

@task()
async def process(x: str) -> str:
    return x

@workflow
async def main(x: str):
    return await process(x)
"#;
        let sig = parse_python_signature(code, None, false)?;
        assert_eq!(sig.auto_kind, Some("wac".to_string()));
        Ok(())
    }

    #[test]
    fn test_parse_python_sig_8() -> anyhow::Result<()> {
        let code = r#"
from typing import List
def main(a: list, e: List[int], b: list = [1,2,3,4], c = [1,2,3,4], d = ["a", "b"]): return
"#;
        println!(
            "{}",
            serde_json::to_string(&parse_python_signature(code, None, false)?)?
        );
        assert_eq!(
            parse_python_signature(code, None, false)?,
            MainArgSignature {
                star_args: false,
                star_kwargs: false,
                args: vec![
                    Arg {
                        otyp: None,
                        name: "a".to_string(),
                        typ: Typ::List(Box::new(Typ::Str(None))),
                        default: None,
                        has_default: false,
                        oidx: None,
                        otyp_inferred: false,
                    },
                    Arg {
                        otyp: None,
                        name: "e".to_string(),
                        typ: Typ::List(Box::new(Typ::Int)),
                        default: None,
                        has_default: false,
                        oidx: None,
                        otyp_inferred: false,
                    },
                    Arg {
                        otyp: None,
                        name: "b".to_string(),
                        typ: Typ::List(Box::new(Typ::Int)),
                        default: Some(json!([1, 2, 3, 4])),
                        has_default: true,
                        oidx: None,
                        otyp_inferred: false,
                    },
                    Arg {
                        otyp: None,
                        name: "c".to_string(),
                        typ: Typ::List(Box::new(Typ::Int)),
                        default: Some(json!([1, 2, 3, 4])),
                        has_default: true,
                        oidx: None,
                        otyp_inferred: false,
                    },
                    Arg {
                        otyp: None,
                        name: "d".to_string(),
                        typ: Typ::List(Box::new(Typ::Str(None))),
                        default: Some(json!(["a", "b"])),
                        has_default: true,
                        oidx: None,
                        otyp_inferred: false,
                    }
                ],
                auto_kind: None,
                has_preprocessor: Some(false),
                ..Default::default()
            }
        );

        Ok(())
    }

    #[test]
    fn test_parse_python_sig_9() -> anyhow::Result<()> {
        let code = r#"
from typing import Optional
def main(a: str, b: Optional[str], c: str | None): return
"#;
        println!(
            "{}",
            serde_json::to_string(&parse_python_signature(code, None, false)?)?
        );
        assert_eq!(
            parse_python_signature(code, None, false)?,
            MainArgSignature {
                star_args: false,
                star_kwargs: false,
                args: vec![
                    Arg {
                        otyp: None,
                        name: "a".to_string(),
                        typ: Typ::Str(None),
                        default: None,
                        has_default: false,
                        oidx: None,
                        otyp_inferred: false,
                    },
                    Arg {
                        otyp: None,
                        name: "b".to_string(),
                        typ: Typ::Str(None),
                        default: None,
                        has_default: true,
                        oidx: None,
                        otyp_inferred: false,
                    },
                    Arg {
                        otyp: None,
                        name: "c".to_string(),
                        typ: Typ::Str(None),
                        default: None,
                        has_default: true,
                        oidx: None,
                        otyp_inferred: false,
                    },
                ],
                auto_kind: None,
                has_preprocessor: Some(false),
                ..Default::default()
            }
        );

        Ok(())
    }

    #[test]
    fn test_parse_python_union_array_type() -> anyhow::Result<()> {
        let code = r#"
def main(items: str | list[str], numbers: list[int] | int, plain: str):
    pass
"#;
        let result = parse_python_signature(code, None, false)?;
        assert_eq!(result.args.len(), 3);

        // str | list[str] → otyp set, typ Unknown
        assert_eq!(result.args[0].name, "items");
        assert_eq!(result.args[0].otyp, Some("str | list[str]".to_string()));
        assert_eq!(result.args[0].typ, Typ::Unknown);

        // list[int] | int → otyp set, typ Unknown
        assert_eq!(result.args[1].name, "numbers");
        assert_eq!(result.args[1].otyp, Some("list[int] | int".to_string()));
        assert_eq!(result.args[1].typ, Typ::Unknown);

        // plain str → no otyp
        assert_eq!(result.args[2].name, "plain");
        assert_eq!(result.args[2].otyp, None);
        assert_eq!(result.args[2].typ, Typ::Str(None));

        Ok(())
    }

    #[test]
    fn test_parse_python_sig_enum() -> anyhow::Result<()> {
        let code = r#"
from enum import Enum

class Color(str, Enum):
    RED = 'red'
    GREEN = 'green'
    BLUE = 'blue'

def main(color: Color = Color.RED):
    """
    Test enum parsing

    Args:
        color (Color): Color selection from Color enum
    """
    return {"color": color}
"#;
        let result = parse_python_signature(code, None, false)?;
        assert_eq!(result.args.len(), 1);
        assert_eq!(result.args[0].name, "color");
        assert_eq!(
            result.args[0].typ,
            Typ::Str(Some(vec![
                "red".to_string(),
                "green".to_string(),
                "blue".to_string()
            ]))
        );
        assert_eq!(result.args[0].default, Some(json!("red")));
        assert_eq!(
            result.args[0].otyp,
            Some("Color selection from Color enum".to_string())
        );
        Ok(())
    }

    #[test]
    fn test_parse_python_sig_type_params() -> anyhow::Result<()> {
        for code in [
            "def main[T](x: str, y: int = 3):\n    return x\n",
            "async def main[T: (int, str), *Ts](x: str, y: int = 3):\n    return x\n",
            // parsed whole rather than pre-filtered down to `main`
            "from dataclasses import dataclass\n\ndef main[T](x: str, y: int = 3):\n    return x\n",
        ] {
            let result = parse_python_signature(code, None, false)?;
            assert_eq!(result.auto_kind, None, "{code}");
            assert_eq!(
                result
                    .args
                    .iter()
                    .map(|a| (a.name.as_str(), &a.typ, &a.default))
                    .collect::<Vec<_>>(),
                vec![
                    ("x", &Typ::Str(None), &None),
                    ("y", &Typ::Int, &Some(json!(3)))
                ],
                "{code}"
            );
        }
        Ok(())
    }

    // A script with a model class is parsed whole, so syntax anywhere in it reaches the parser.
    #[test]
    fn test_parse_python_sig_recent_syntax() -> anyhow::Result<()> {
        let code = r#"
from dataclasses import dataclass
lazy import requests
lazy from pandas import DataFrame

type Alias = list[int]

@dataclass
class Point:
    x: int

try:
    import a
except ImportError, ValueError:
    pass

D = {"a": 1}
L = [[1], [2]]
PEP701 = f"{D["a"]} {'\n'.join(["x"])}"
PEP798 = [*a for a in L]

def main(p: Point, name: str = "world"):
    return t"hello {name}"
"#;
        let result = parse_python_signature(code, None, false)?;
        assert_eq!(result.args.len(), 2);
        assert_eq!(
            result.args[0].typ,
            Typ::Object(ObjectType::new(
                Some("Point".to_string()),
                Some(vec![windmill_parser::ObjectProperty {
                    key: "x".to_string(),
                    typ: Box::new(Typ::Int)
                }])
            ))
        );
        assert_eq!(result.args[1].default, Some(json!("world")));
        Ok(())
    }

    #[test]
    fn test_parse_python_sig_main_lookalike_in_docstring() -> anyhow::Result<()> {
        for example in ["def main[T](x: T):", "def main(x: int, y: int):"] {
            let code = format!(
                "\"\"\"Usage example:\n{example}\n    return x\n\"\"\"\n\ndef main(value: str):\n    return value\n"
            );
            let result = parse_python_signature(&code, None, false)?;
            assert_eq!(
                result.args.iter().map(|a| &a.name).collect::<Vec<_>>(),
                vec!["value"],
                "{code}"
            );
        }
        Ok(())
    }

    #[test]
    fn test_parse_python_sig_async_main_docstring_args() -> anyhow::Result<()> {
        let code = r#"
from enum import Enum

class Color(str, Enum):
    RED = 'red'
    GREEN = 'green'

async def main(color: Color = Color.RED):
    """
    Args:
        color: Color to use
    """
    query = """
SELECT 1
"""
    return query
"#;
        let result = parse_python_signature(code, None, false)?;
        assert_eq!(result.args[0].otyp, Some("Color to use".to_string()));
        assert_eq!(
            result.args[0].typ,
            Typ::Str(Some(vec!["red".to_string(), "green".to_string()]))
        );
        assert_eq!(result.args[0].default, Some(json!("red")));
        Ok(())
    }

    // `json_schema.rs` gives this name the AI provider picker's format.
    #[test]
    fn test_parse_ai_provider() -> anyhow::Result<()> {
        let code = "import wmill\n\ndef main(llm: wmill.AiProvider): return\n";
        let sig = parse_python_signature(code, None, false)?;
        assert_eq!(sig.args[0].typ, Typ::Resource("AiProvider".to_string()));
        Ok(())
    }
}
