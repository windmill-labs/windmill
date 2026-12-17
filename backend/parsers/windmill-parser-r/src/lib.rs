#![cfg_attr(target_arch = "wasm32", feature(c_variadic))]

#[cfg(target_arch = "wasm32")]
pub mod wasm_libc;

use anyhow::anyhow;
use serde_json::Value;
use tree_sitter::Node;
use tree_sitter::Range;
use windmill_parser::json_to_typ;
use windmill_parser::Arg;
use windmill_parser::MainArgSignature;

pub fn parse_r_sig_meta(code: &str) -> anyhow::Result<MainArgSignature> {
    let mut parser = tree_sitter::Parser::new();
    let language = tree_sitter_r::LANGUAGE;
    parser
        .set_language(&language.into())
        .map_err(|e| anyhow!("Error setting R as language: {e}"))?;

    let tree = parser
        .parse(code, None)
        .ok_or(anyhow!("Failed to parse code"))?;
    let root_node = tree.root_node();

    let args = find_main_signature(root_node, code)?;
    let main_sig = MainArgSignature {
        star_args: false,
        star_kwargs: false,
        args: args.unwrap_or_default(),
        has_preprocessor: None,
        auto_kind: None,
        ..Default::default()
    };

    Ok(main_sig)
}

pub fn parse_r_signature(code: &str) -> anyhow::Result<MainArgSignature> {
    Ok(parse_r_sig_meta(code)?)
}

/// Extract the packages R code depends on: `library()`, `require()`, `requireNamespace()`,
/// `loadNamespace()` (also written `base::library()` and so on), `pkg::fun` / `pkg:::fun`,
/// `pacman::p_load()` (or `p_load()` with pacman attached), `box::use()`, `import::from()`,
/// `import::here()` and `import::into()`, `xfun::pkg_attach()`, `modules::import()` (and
/// `import()` inside `modules::module()`) and `targets::tar_option_set(packages = )`, the
/// forms renv's dependency scan also reads. Returns a newline-separated, sorted list.
///
/// This list is the whole input of the worker's resolution: a package loaded any other way is
/// not installed.
pub fn parse_r_requirements(code: &str) -> anyhow::Result<String> {
    let mut parser = tree_sitter::Parser::new();
    let language = tree_sitter_r::LANGUAGE;
    parser
        .set_language(&language.into())
        .map_err(|e| anyhow!("Error setting R as language: {e}"))?;

    let tree = parser
        .parse(code, None)
        .ok_or(anyhow!("Failed to parse code"))?;
    let root_node = tree.root_node();

    let mut packages = vec![];
    let mut bare_p_load = vec![];
    find_library_calls(root_node, code, &mut packages, &mut bare_p_load);
    // A bare `p_load()` is pacman's only once pacman is attached.
    if packages.iter().any(|p| p == "pacman") {
        packages.extend(bare_p_load);
    }

    // Deduplicate and exclude base packages
    packages.sort();
    packages.dedup();
    packages.retain(|p| !is_base_package(p));

    Ok(packages.join("\n"))
}

/// `bare_p_load` collects the packages of `p_load()` calls not written `pacman::p_load()`.
///
/// One pass over the tree with an explicit stack: each node is visited once, whatever the
/// nesting depth, with a flag for whether it sits inside the arguments of a `module()` call.
fn find_library_calls(
    node: Node,
    code: &str,
    packages: &mut Vec<String>,
    bare_p_load: &mut Vec<String>,
) {
    let text = |n: Node| n.utf8_text(code.as_bytes()).unwrap_or("");
    let mut stack: Vec<(Node, bool)> = vec![];
    let mut cursor = node.walk();
    stack.extend(node.children(&mut cursor).map(|c| (c, false)));
    while let Some((child, in_module)) = stack.pop() {
        // Arguments of a `module()` call met below this node.
        let mut module_args = None;
        if in_module && child.kind() == "call" {
            if let (Some(func), Some(args)) = (
                child.child_by_field_name("function"),
                child.child_by_field_name("arguments"),
            ) {
                if text(func) == "import" {
                    packages.extend(modules_import_package(args, code));
                }
            }
        }
        match child.kind() {
            "call" => {
                if let (Some(func_node), Some(args_node)) = (
                    child.child_by_field_name("function"),
                    child.child_by_field_name("arguments"),
                ) {
                    let func = text(func_node);
                    let func = func
                        .strip_prefix("base:::")
                        .or_else(|| func.strip_prefix("base::"))
                        .unwrap_or(func);
                    match func {
                        // `library` and `require` take a bare name unless
                        // `character.only = TRUE`; the namespace functions take a string.
                        "library" | "require" | "requireNamespace" | "loadNamespace" => {
                            let bare_name_allowed = matches!(func, "library" | "require")
                                && !has_character_only(args_node, code);
                            if let Some(value) = package_argument(args_node, code) {
                                let pkg = match value.kind() {
                                    "identifier" if bare_name_allowed => Some(text(value)),
                                    "string" => Some(text(value).trim_matches(['"', '\''])),
                                    _ => None,
                                };
                                if let Some(pkg) = pkg.filter(|p| !p.is_empty()) {
                                    packages.push(pkg.to_string());
                                }
                            }
                        }
                        "pacman::p_load" | "pacman:::p_load" => {
                            packages.extend(p_load_packages(args_node, code))
                        }
                        "p_load" => bare_p_load.extend(p_load_packages(args_node, code)),
                        "box::use" | "box:::use" => {
                            packages.extend(box_use_packages(args_node, code))
                        }
                        "import::from" | "import:::from" => {
                            packages.extend(import_package(args_node, code, true))
                        }
                        "import::here" | "import:::here" | "import::into" | "import:::into" => {
                            packages.extend(import_package(args_node, code, false))
                        }
                        "xfun::pkg_attach" | "xfun:::pkg_attach" | "xfun::pkg_attach2"
                        | "xfun:::pkg_attach2" | "pkg_attach" | "pkg_attach2" => {
                            let mut cursor = args_node.walk();
                            for arg in args_node.children(&mut cursor).filter(|a| {
                                a.kind() == "argument"
                                    && !a
                                        .child_by_field_name("name")
                                        .is_some_and(|n| matches!(text(n), "install" | "message"))
                            }) {
                                collect_strings(arg, code, packages);
                            }
                        }
                        "modules::import" | "modules:::import" => {
                            packages.extend(modules_import_package(args_node, code))
                        }
                        "modules::module" | "modules:::module" | "module" => {
                            module_args = Some(args_node)
                        }
                        "targets::tar_option_set"
                        | "targets:::tar_option_set"
                        | "tar_option_set" => {
                            packages.push("targets".to_string());
                            if let Some(value) = named_argument(args_node, code, "packages") {
                                collect_strings(value, code, packages);
                            }
                        }
                        _ => {}
                    }
                }
            }
            "namespace_operator" => {
                if let Some(lhs) = child.child_by_field_name("lhs") {
                    if matches!(lhs.kind(), "identifier" | "string") {
                        let pkg = text(lhs).trim_matches(['"', '\'']);
                        if !pkg.is_empty() {
                            packages.push(pkg.to_string());
                        }
                    }
                }
            }
            _ => {}
        }
        let mut cursor = child.walk();
        for grandchild in child.children(&mut cursor) {
            let inside = in_module || module_args.is_some_and(|a| a.id() == grandchild.id());
            stack.push((grandchild, inside));
        }
    }
}

/// The packages `p_load(...)` names as bare names or string literals. Named arguments are
/// options or `char =`, a vector built at run time, and so is every bare name under
/// `character.only = TRUE`.
fn p_load_packages(args_node: Node, code: &str) -> Vec<String> {
    let bare_name_allowed = !has_character_only(args_node, code);
    let mut cursor = args_node.walk();
    let packages = args_node
        .children(&mut cursor)
        .filter(|arg| arg.kind() == "argument" && arg.child_by_field_name("name").is_none())
        .filter_map(|arg| arg.child_by_field_name("value"))
        .filter_map(|value| match value.kind() {
            "identifier" if bare_name_allowed => value.utf8_text(code.as_bytes()).ok(),
            "string" => value
                .utf8_text(code.as_bytes())
                .ok()
                .map(|s| s.trim_matches(['"', '\''])),
            _ => None,
        })
        .filter(|p| !p.is_empty())
        .map(str::to_string)
        .collect();
    packages
}

/// The packages `box::use(...)` imports: `pkg`, `pkg[...]` and `alias = pkg`. Module paths
/// (`./mod`, `prefix/mod`) are not packages.
fn box_use_packages(args_node: Node, code: &str) -> Vec<String> {
    let mut cursor = args_node.walk();
    let packages = args_node
        .children(&mut cursor)
        .filter(|arg| arg.kind() == "argument")
        .filter_map(|arg| arg.child_by_field_name("value"))
        .filter_map(|value| match value.kind() {
            "identifier" => Some(value),
            "subset" => value
                .child_by_field_name("function")
                .filter(|f| f.kind() == "identifier"),
            _ => None,
        })
        .filter_map(|name| name.utf8_text(code.as_bytes()).ok())
        .filter(|p| !p.is_empty())
        .map(str::to_string)
        .collect();
    packages
}

/// The package of `import::from(pkg, ...)`, or of `.from = pkg` in any of the `import`
/// functions (`from_positional` is false for `here` and `into`, whose first argument is not
/// the package). A bare name is a package unless `.character_only = TRUE`; a `.R` file is a
/// module, not a package.
fn import_package(args_node: Node, code: &str, from_positional: bool) -> Option<String> {
    let value = if from_positional {
        argument(args_node, code, ".from")
    } else {
        named_argument(args_node, code, ".from")
    }?;
    let character_only = named_argument(args_node, code, ".character_only")
        .is_some_and(|v| matches!(v.utf8_text(code.as_bytes()).unwrap_or(""), "TRUE" | "T"));
    let pkg = match value.kind() {
        "identifier" if !character_only => value.utf8_text(code.as_bytes()).ok()?,
        "string" => value
            .utf8_text(code.as_bytes())
            .ok()?
            .trim_matches(['"', '\'']),
        _ => return None,
    };
    (!pkg.is_empty() && !pkg.ends_with(".R") && !pkg.ends_with(".r")).then(|| pkg.to_string())
}

/// The package of `modules::import(from, ...)`, a bare name or a string.
fn modules_import_package(args_node: Node, code: &str) -> Option<String> {
    let value = argument(args_node, code, "from")?;
    let pkg = match value.kind() {
        "identifier" => value.utf8_text(code.as_bytes()).ok()?,
        "string" => value
            .utf8_text(code.as_bytes())
            .ok()?
            .trim_matches(['"', '\'']),
        _ => return None,
    };
    (!pkg.is_empty()).then(|| pkg.to_string())
}

/// Every string literal under `node`, such as each package of `c("a", "b")`.
fn collect_strings(node: Node, code: &str, out: &mut Vec<String>) {
    let mut stack = vec![node];
    while let Some(node) = stack.pop() {
        if node.kind() == "string" {
            let s = node
                .utf8_text(code.as_bytes())
                .unwrap_or("")
                .trim_matches(['"', '\'']);
            if !s.is_empty() {
                out.push(s.to_string());
            }
            continue;
        }
        let mut cursor = node.walk();
        stack.extend(node.children(&mut cursor));
    }
}

/// A `source()` of another Windmill script.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct RSourceImport {
    /// The byte range of the path's string literal, quotes included.
    pub range: std::ops::Range<usize>,
    /// The script it names, such as `f/lib/utils`.
    pub path: String,
    /// Written `./...` or `../...`, so it may also be a file next to the job rather than a
    /// script.
    pub relative: bool,
}

/// The `source("...")` calls of R code that name a Windmill script: `/f/...` or `/u/...`, or
/// `./...` and `../...` relative to `script_path`, with an optional `.r` or `.R` extension.
/// Other files, and paths built at run time, are left to R.
pub fn parse_r_source_imports(code: &str, script_path: &str) -> anyhow::Result<Vec<RSourceImport>> {
    let mut parser = tree_sitter::Parser::new();
    parser
        .set_language(&tree_sitter_r::LANGUAGE.into())
        .map_err(|e| anyhow!("Error setting R as language: {e}"))?;
    let tree = parser
        .parse(code, None)
        .ok_or(anyhow!("Failed to parse code"))?;
    let mut imports = vec![];
    let mut stack = vec![tree.root_node()];
    while let Some(node) = stack.pop() {
        if node.kind() == "call" {
            let is_source = node
                .child_by_field_name("function")
                .is_some_and(|f| f.utf8_text(code.as_bytes()).unwrap_or("") == "source");
            let literal = node
                .child_by_field_name("arguments")
                .and_then(|args| argument(args, code, "file"))
                .filter(|v| v.kind() == "string");
            if let (true, Some(literal)) = (is_source, literal) {
                let text = literal.utf8_text(code.as_bytes()).unwrap_or("");
                if let Some((path, relative)) = windmill_source_path(text, script_path) {
                    imports.push(RSourceImport { range: literal.byte_range(), path, relative });
                }
            }
        }
        let mut cursor = node.walk();
        stack.extend(node.children(&mut cursor));
    }
    imports.sort_by_key(|i| i.range.start);
    Ok(imports)
}

fn windmill_source_path(literal: &str, script_path: &str) -> Option<(String, bool)> {
    let quote = literal.chars().next().filter(|c| *c == '"' || *c == '\'')?;
    let raw = literal.strip_prefix(quote)?.strip_suffix(quote)?;
    if raw.contains('\\') {
        return None;
    }
    let raw = raw
        .strip_suffix(".r")
        .or_else(|| raw.strip_suffix(".R"))
        .unwrap_or(raw);
    // Only the characters of a Windmill path, so the path fetched and the file written agree.
    if !raw
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.' | '/'))
    {
        return None;
    }
    let relative = raw.starts_with("./") || raw.starts_with("../");
    let joined = if raw.starts_with("/f/") || raw.starts_with("/u/") {
        raw[1..].to_string()
    } else if relative {
        let dir = script_path.rsplit_once('/').map(|(d, _)| d).unwrap_or("");
        format!("{dir}/{raw}")
    } else {
        return None;
    };
    let mut parts: Vec<&str> = vec![];
    for part in joined.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            p => parts.push(p),
        }
    }
    let valid = matches!(parts.first(), Some(&"f") | Some(&"u")) && parts.len() >= 3;
    valid.then(|| (parts.join("/"), relative))
}

/// The text of every comment in R code, each starting with `#`.
pub fn parse_r_comments(code: &str) -> anyhow::Result<Vec<String>> {
    let mut parser = tree_sitter::Parser::new();
    parser
        .set_language(&tree_sitter_r::LANGUAGE.into())
        .map_err(|e| anyhow!("Error setting R as language: {e}"))?;
    let tree = parser
        .parse(code, None)
        .ok_or(anyhow!("Failed to parse code"))?;
    let mut comments = vec![];
    let mut stack = vec![tree.root_node()];
    while let Some(node) = stack.pop() {
        if node.kind() == "comment" {
            comments.push(node.utf8_text(code.as_bytes()).unwrap_or("").to_string());
            continue;
        }
        let mut cursor = node.walk();
        stack.extend(node.children(&mut cursor));
    }
    Ok(comments)
}

/// The first positional argument, or the one named `package`.
fn package_argument<'a>(args_node: Node<'a>, code: &str) -> Option<Node<'a>> {
    argument(args_node, code, "package")
}

/// The first positional argument, or the one named `name_wanted`.
fn argument<'a>(args_node: Node<'a>, code: &str, name_wanted: &str) -> Option<Node<'a>> {
    let mut cursor = args_node.walk();
    let mut first_positional = None;
    for arg in args_node.children(&mut cursor) {
        if arg.kind() != "argument" {
            continue;
        }
        match arg.child_by_field_name("name") {
            Some(name) if name.utf8_text(code.as_bytes()).unwrap_or("") == name_wanted => {
                return arg.child_by_field_name("value");
            }
            Some(_) => {}
            None if first_positional.is_none() => {
                first_positional = arg.child_by_field_name("value");
            }
            None => {}
        }
    }
    first_positional
}

/// The argument named `name_wanted`, and only that one.
fn named_argument<'a>(args_node: Node<'a>, code: &str, name_wanted: &str) -> Option<Node<'a>> {
    let mut cursor = args_node.walk();
    let found = args_node
        .children(&mut cursor)
        .filter(|arg| arg.kind() == "argument")
        .find(|arg| {
            arg.child_by_field_name("name")
                .is_some_and(|n| n.utf8_text(code.as_bytes()).unwrap_or("") == name_wanted)
        })
        .and_then(|arg| arg.child_by_field_name("value"));
    found
}

fn has_character_only(args_node: Node, code: &str) -> bool {
    let mut cursor = args_node.walk();
    let found = args_node.children(&mut cursor).any(|arg| {
        arg.kind() == "argument"
            && arg
                .child_by_field_name("name")
                .is_some_and(|n| n.utf8_text(code.as_bytes()).unwrap_or("") == "character.only")
            && arg
                .child_by_field_name("value")
                .is_some_and(|v| matches!(v.utf8_text(code.as_bytes()).unwrap_or(""), "TRUE" | "T"))
    });
    found
}

fn is_base_package(pkg: &str) -> bool {
    matches!(
        pkg,
        "base"
            | "compiler"
            | "datasets"
            | "grDevices"
            | "graphics"
            | "grid"
            | "methods"
            | "parallel"
            | "splines"
            | "stats"
            | "stats4"
            | "tcltk"
            | "tools"
            | "utils"
    )
}

/// Find the main function signature in R code.
/// R function definitions look like: `main <- function(x, y = 10) { ... }`
/// In the tree-sitter-r AST, this is a `binary_operator` node with:
///   - child 0: identifier "main"
///   - child 1: "<-" or "="
///   - child 2: function_definition node
fn find_main_signature<'a>(root_node: Node<'a>, code: &str) -> anyhow::Result<Option<Vec<Arg>>> {
    let mut cursor = root_node.walk();
    for x in root_node.children(&mut cursor) {
        if x.kind() == "binary_operator" {
            let child_count = x.child_count();
            if child_count < 3 {
                continue;
            }

            // First child should be identifier "main"
            let ident_node = x.child(0).unwrap();
            if ident_node.kind() != "identifier" {
                continue;
            }
            let ident = ident_node.utf8_text(code.as_bytes()).unwrap_or("");
            if ident != "main" {
                continue;
            }

            // Second child should be "<-" or "="
            let op_node = x.child(1).unwrap();
            let op = op_node.utf8_text(code.as_bytes()).unwrap_or("");
            if op != "<-" && op != "=" {
                continue;
            }

            // Third child should be the function_definition
            let func_node = x.child(2).unwrap();
            if func_node.kind() != "function_definition" {
                continue;
            }

            return Ok(Some(parse_function_params(func_node, code)?));
        }
    }
    Ok(None)
}

/// Parse parameters from a function_definition node.
/// function_definition has children: "function", parameters, body
/// Each parameter node has:
///   - 1 child (identifier) for positional args
///   - 3 children (identifier, "=", value) for default args
fn parse_function_params(func_node: Node, code: &str) -> anyhow::Result<Vec<Arg>> {
    let mut args = vec![];
    let mut func_cursor = func_node.walk();

    for child in func_node.children(&mut func_cursor) {
        if child.kind() == "parameters" {
            let mut param_cursor = child.walk();
            for param in child.children(&mut param_cursor) {
                if param.kind() != "parameter" {
                    continue;
                }

                let param_child_count = param.child_count();
                if param_child_count == 1 {
                    // Simple parameter: just identifier
                    let ident_node = param.child(0).unwrap();
                    let name = ident_node.utf8_text(code.as_bytes())?;
                    args.push(Arg { name: name.to_owned(), ..Default::default() });
                } else if param_child_count >= 3 {
                    // Default parameter: identifier = value
                    let ident_node = param.child(0).unwrap();
                    let value_node = param.child(2).unwrap();
                    let name = ident_node.utf8_text(code.as_bytes())?;

                    let Range { start_byte, end_byte, .. } = value_node.range();
                    let raw = &code[start_byte..end_byte];
                    // Convert R literals to JSON
                    let unparsed = raw
                        .replace("NULL", "null")
                        .replace("TRUE", "true")
                        .replace("FALSE", "false");
                    match serde_json::from_str::<Value>(&unparsed) {
                        Ok(default) => {
                            args.push(Arg {
                                name: name.to_owned(),
                                typ: json_to_typ(&default, true),
                                default: Some(default),
                                has_default: true,
                                ..Default::default()
                            });
                        }
                        Err(_) => {
                            args.push(Arg {
                                name: name.to_owned(),
                                has_default: true,
                                ..Default::default()
                            });
                        }
                    }
                }
            }
        }
    }
    Ok(args)
}

#[cfg(test)]
mod test {
    use serde_json::json;
    use windmill_parser::Typ;

    use super::parse_r_sig_meta as parse;

    #[test]
    fn test_parse_r_source_imports() {
        let code = r#"source("/f/lib/utils.r")
source('./helpers')
source(file = "../shared/io.R", local = TRUE)
source("data/local_file.R")
source(paste0("/f/lib/", name))
x <- "source('/f/lib/not_a_call')"
source("../../../escape")
source("/f/../../x")
source("/f/a/..")
source("/f/a/b?temp_script_hash=1")
source("/f/a/b%2Fc")
"#;
        let imports = super::parse_r_source_imports(code, "f/scoring/models/main").unwrap();
        let paths: Vec<&str> = imports.iter().map(|i| i.path.as_str()).collect();
        assert_eq!(
            paths,
            [
                "f/lib/utils",
                "f/scoring/models/helpers",
                "f/scoring/shared/io"
            ]
        );
        assert_eq!(&code[imports[1].range.clone()], "'./helpers'");
        let relative: Vec<bool> = imports.iter().map(|i| i.relative).collect();
        assert_eq!(relative, [false, true, true]);
    }

    #[test]
    fn test_parse_r_no_main() {
        let code = r#"
not_main <- function() {}
helper <- function(x) { x + 1 }
"#;
        let sig = parse(code).unwrap();
        assert_eq!(
            sig,
            windmill_parser::MainArgSignature { auto_kind: None, ..Default::default() }
        );
    }

    #[test]
    fn test_parse_r_no_args() {
        let code = r#"
main <- function() {
    return(42)
}
"#;
        let sig = parse(code).unwrap();
        assert_eq!(
            sig,
            windmill_parser::MainArgSignature { auto_kind: None, ..Default::default() }
        );
    }

    #[test]
    fn test_parse_r_positional_args() {
        let code = r#"main <- function(a, b, c) { a + b + c }"#;
        let sig = parse(code).unwrap();
        assert_eq!(
            sig,
            windmill_parser::MainArgSignature {
                args: vec![
                    windmill_parser::Arg { name: "a".into(), ..Default::default() },
                    windmill_parser::Arg { name: "b".into(), ..Default::default() },
                    windmill_parser::Arg { name: "c".into(), ..Default::default() },
                ],
                auto_kind: None,
                ..Default::default()
            }
        );
    }

    #[test]
    fn test_parse_r_default_args() {
        let code = r#"main <- function(a = 10, b = "hey", c = FALSE) { }"#;
        let sig = parse(code).unwrap();
        assert_eq!(sig.args.len(), 3);
        assert_eq!(sig.args[0].name, "a");
        assert_eq!(sig.args[0].default, Some(json!(10)));
        assert_eq!(sig.args[0].typ, Typ::Int);
        assert_eq!(sig.args[1].name, "b");
        assert_eq!(sig.args[1].default, Some(json!("hey")));
        assert_eq!(sig.args[1].typ, Typ::Str(None));
        assert_eq!(sig.args[2].name, "c");
        assert_eq!(sig.args[2].default, Some(json!(false)));
        assert_eq!(sig.args[2].typ, Typ::Bool);
    }

    #[test]
    fn test_parse_r_equals_assignment() {
        let code = r#"main = function(x, y = 5) { x + y }"#;
        let sig = parse(code).unwrap();
        assert_eq!(sig.args.len(), 2);
        assert_eq!(sig.args[0].name, "x");
        assert_eq!(sig.args[1].name, "y");
        assert_eq!(sig.args[1].default, Some(json!(5)));
    }

    #[test]
    fn test_parse_r_null_default() {
        let code = r#"main <- function(x = NULL) { x }"#;
        let sig = parse(code).unwrap();
        assert_eq!(sig.args.len(), 1);
        assert_eq!(sig.args[0].name, "x");
        assert_eq!(sig.args[0].default, Some(json!(null)));
    }

    #[test]
    fn test_parse_r_requirements() {
        use super::parse_r_requirements;

        let code = r#"
library(dplyr)
library(ggplot2)
require(tidyr)
library(stats)

main <- function(x) {
    library(stringr)
    x
}
"#;
        let reqs = parse_r_requirements(code).unwrap();
        let pkgs: Vec<&str> = reqs.lines().collect();
        assert!(pkgs.contains(&"dplyr"));
        assert!(pkgs.contains(&"ggplot2"));
        assert!(pkgs.contains(&"tidyr"));
        assert!(pkgs.contains(&"stringr"));
        assert!(!pkgs.contains(&"stats")); // base package excluded
    }

    #[test]
    fn test_parse_r_requirements_string_args() {
        use super::parse_r_requirements;

        let code = r#"
library("data.table")
require("jsonlite")

main <- function() { }
"#;
        let reqs = parse_r_requirements(code).unwrap();
        let pkgs: Vec<&str> = reqs.lines().collect();
        assert!(pkgs.contains(&"data.table"));
        assert!(pkgs.contains(&"jsonlite"));
    }

    #[test]
    fn test_parse_r_requirements_namespace_forms() {
        use super::parse_r_requirements;

        let code = r#"
suppressPackageStartupMessages(library("dplyr", quietly = TRUE))
library(package = tidyr)
x <- cli::rule()
y <- R6:::encapsulate
if (requireNamespace("crayon", quietly = TRUE)) {}
loadNamespace('digest')
z <- utils::head(1)
p <- "ggplot2"
library(p, character.only = TRUE)
requireNamespace(p)
"#;
        let reqs = parse_r_requirements(code).unwrap();
        let pkgs: Vec<&str> = reqs.lines().collect();
        assert_eq!(
            pkgs,
            vec!["R6", "cli", "crayon", "digest", "dplyr", "tidyr"]
        );

        let code = r#"
base::library("glue")
base::require(purrr)
base:::requireNamespace("withr")
"#;
        let reqs = parse_r_requirements(code).unwrap();
        let pkgs: Vec<&str> = reqs.lines().collect();
        assert_eq!(pkgs, vec!["glue", "purrr", "withr"]);
    }

    #[test]
    fn test_parse_r_requirements_pacman_and_box() {
        use super::parse_r_requirements;
        let pkgs = |code: &str| {
            parse_r_requirements(code)
                .unwrap()
                .lines()
                .map(str::to_string)
                .collect::<Vec<_>>()
        };

        let code = r#"
pacman::p_load(jsonlite, "digest", install = TRUE)
pacman::p_load(char = pk)
pacman::p_load(x, character.only = TRUE)
box::use(dplyr[filter, mutate], purrr, s = stringr, ./local/mod, app/mod)
"#;
        assert_eq!(
            pkgs(code),
            ["box", "digest", "dplyr", "jsonlite", "pacman", "purrr", "stringr"]
        );

        assert_eq!(
            pkgs("library(pacman)\np_load(glue, \"stringr\")\n"),
            ["glue", "pacman", "stringr"]
        );
        assert!(pkgs("p_load(glue)\n").is_empty());
    }

    #[test]
    fn test_parse_r_requirements_attach_helpers() {
        use super::parse_r_requirements;
        let pkgs = |code: &str| {
            parse_r_requirements(code)
                .unwrap()
                .lines()
                .map(str::to_string)
                .collect::<Vec<_>>()
        };

        let code = r#"
import::from(dplyr, select, filter)
import::from(.from = "tidyr", pivot_longer)
import::here(str_detect, .from = stringr)
import::into("env", .from = purrr, map)
import::from(helpers.R, util)
import::from(pk, x, .character_only = TRUE)
xfun::pkg_attach(c("glue", "withr"), install = TRUE)
pkg_attach2("cli")
modules::import(digest)
m <- modules::module({
  import("rlang")
})
targets::tar_option_set(packages = c("data.table", "fs"))
"#;
        assert_eq!(
            pkgs(code),
            [
                "cli",
                "data.table",
                "digest",
                "dplyr",
                "fs",
                "glue",
                "import",
                "modules",
                "purrr",
                "rlang",
                "stringr",
                "targets",
                "tidyr",
                "withr",
                "xfun"
            ]
        );
        assert!(pkgs("import(dplyr)\n").is_empty());
    }

    #[test]
    fn test_parse_r_requirements_no_deps() {
        use super::parse_r_requirements;

        let code = r#"main <- function(x) { x + 1 }"#;
        let reqs = parse_r_requirements(code).unwrap();
        assert!(reqs.is_empty());
    }
}
