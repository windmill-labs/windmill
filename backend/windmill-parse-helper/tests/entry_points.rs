//! Parser entry points are called through `windmill_parse_helper` everywhere outside the parser
//! crates, so that each parse runs under the helper's limits.

use std::path::{Path, PathBuf};

/// The grammar parsers' entry points. Linear scanners (bash, PowerShell, GraphQL, the SQL
/// dialect signatures, annotations) stay in-process and are not listed.
const ENTRY_POINTS: &[&str] = &[
    "parse_deno_signature",
    "parse_expr_for_imports",
    "parse_expr_for_ids",
    "parse_runtime_relative_imports",
    "remove_pinned_imports",
    "remove_pinned_import_specifiers",
    "windmill_parser_ts_asset::parse_assets",
    "parse_python_signature",
    "parse_code_for_imports",
    "windmill_parser_py_asset::parse_assets",
    "parse_go_sig",
    "parse_go_imports",
    "windmill_parser_sql_asset::parse_assets",
    "parse_wmill_sdk_sql_assets",
    "is_single_sql_expression",
    "is_single_function_call",
    "measure_expr_may_aggregate",
    "extract_expr_column_idents",
    "parse_ansible_sig",
    "parse_ansible_reqs",
    "windmill_parser_yaml::parse_assets",
    "add_versions_to_requirements_yaml",
    "load_yaml_documents",
    "parse_dbt_sig",
    "parse_dbt_descriptor",
    "dbt_arg_schema",
    "parse_php_signature",
    "parse_rust_signature",
    "parse_rust_deps_into_manifest",
    "parse_nu_signature",
    "parse_java_sig_meta",
    "parse_java_signature",
    "parse_csharp_sig_meta",
    "parse_csharp_signature",
    "parse_r_signature",
    "parse_r_requirements",
    "parse_r_source_imports",
    "parse_r_comments",
    "parse_r_sig_meta",
    "parse_ruby_sig_meta",
    "parse_workflow",
    "parse_python_workflow",
    "parse_ts_workflow",
    "parse_delegate_to_git_repo",
    "parse_ruby_signature",
    "parse_ruby_requirements",
    "deno_ast::parse_module",
    "serde_yml::from_str",
    "serde_yml::from_slice",
];

/// Directories (relative to `backend/`) whose code may call the parsers directly.
const ALLOWED_DIRS: &[&str] = &["parsers/", "windmill-parse-helper/", "target/"];

/// Single files that may, each with its reason.
const ALLOWED_FILES: &[(&str, &str)] = &[
    (
        "tests/nativets_dedicated.rs",
        "a test comparing the native runtime's argument order with the parser's",
    ),
    (
        "windmill-nativets-snapshot/build.rs",
        "transpiles the runtime's own bundled sources at build time",
    ),
    (
        "src/main.rs",
        "reads the instance configuration file the operator writes",
    ),
    (
        "windmill-operator/src/configmap_ee.rs",
        "reads the Kubernetes ConfigMap the operator writes",
    ),
    (
        "windmill-types/tests/listable_script_openapi.rs",
        "a test reading the repository's OpenAPI spec",
    ),
];

fn rust_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(ty) = entry.file_type() else { continue };
        if ty.is_dir() {
            if !matches!(
                path.file_name().and_then(|n| n.to_str()),
                Some("target" | "node_modules" | ".git")
            ) {
                rust_files(&path, out);
            }
        } else if path.extension().is_some_and(|e| e == "rs") {
            // Enterprise files are symlinks into another checkout: read them through the link.
            out.push(path);
        }
    }
}

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// Whether `line` names `entry` as a whole identifier (or qualified path).
fn names(line: &str, entry: &str) -> bool {
    line.match_indices(entry).any(|(i, _)| {
        let before = line[..i].chars().next_back();
        let after = line[i + entry.len()..].chars().next();
        !before.is_some_and(is_word)
            && !after.is_some_and(is_word)
            && !line[..i].ends_with("windmill_parse_helper::")
    })
}

#[test]
fn parsers_are_called_only_through_the_helper() {
    let backend = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    let mut files = vec![];
    rust_files(backend, &mut files);
    assert!(
        files.len() > 100,
        "found only {} files under {}",
        files.len(),
        backend.display()
    );

    let mut found = vec![];
    for file in files {
        let rel = file
            .strip_prefix(backend)
            .unwrap()
            .to_string_lossy()
            .replace('\\', "/");
        if ALLOWED_DIRS.iter().any(|d| rel.starts_with(d))
            || ALLOWED_FILES.iter().any(|(f, _)| *f == rel)
        {
            continue;
        }
        let Ok(text) = std::fs::read_to_string(&file) else {
            continue;
        };
        let lines: Vec<&str> = text.lines().collect();
        // Depth of braces inside a unit-test module, which compares against the parsers
        // directly; `Some(0)` right after its `#[cfg(test)]`.
        let mut in_tests: Option<i64> = None;
        for (n, line) in lines.iter().enumerate() {
            let code = line.trim_start();
            if let Some(depth) = in_tests.as_mut() {
                *depth += code.matches('{').count() as i64 - code.matches('}').count() as i64;
                if *depth <= 0 && code.contains('}') {
                    in_tests = None;
                }
                continue;
            }
            if code.starts_with("#[cfg(test)]")
                && lines
                    .get(n + 1)
                    .is_some_and(|l| l.trim_start().starts_with("mod "))
            {
                in_tests = Some(0);
                continue;
            }
            if code.starts_with("//") {
                continue;
            }
            let code = code.split(" //").next().unwrap_or(code);
            for entry in ENTRY_POINTS {
                if names(code, entry) {
                    found.push(format!("{rel}:{}: {entry}", n + 1));
                }
            }
        }
    }
    assert!(
        found.is_empty(),
        "parser entry points called outside windmill_parse_helper (call the function of the \
         same name in windmill_parse_helper instead):\n{}",
        found.join("\n")
    );
}
