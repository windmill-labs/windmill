use ruff_python_ast::{
    visitor::{walk_expr, walk_stmt, Visitor},
    Expr, ExprCall, ExprDict, FStringPartRef, InterpolatedStringElement, Keyword, Stmt, StmtAssign,
};
use ruff_python_parser::parse_module;
use std::collections::HashMap;
use windmill_parser::asset_parser::{
    asset_was_used, merge_assets, parse_asset_syntax, parse_pipeline_annotations, AssetKind,
    AssetUsageAccessType, ParseAssetsOutput, ParseAssetsResult,
};
use AssetUsageAccessType::*;

mod references;

pub fn parse_assets(input: &str) -> anyhow::Result<ParseAssetsOutput> {
    let ast = parse_module(input)
        .map_err(|e| anyhow::anyhow!("Error parsing code: {}", e.to_string()))?
        .into_suite();

    let mut assets_finder = AssetsFinder { assets: vec![], var_identifiers: HashMap::new() };
    assets_finder.visit_body(&ast);

    for (kind, path, _) in assets_finder.var_identifiers.into_values() {
        // if a db = wmill.datatable() was never used (e.g db.query(...)),
        // we still want to register the asset as unknown access type
        if asset_was_used(&assets_finder.assets, (kind, &path)) == false {
            assets_finder.assets.push(ParseAssetsResult {
                kind,
                path,
                access_type: None,
                columns: None,
            });
        }
    }

    let pipeline = parse_pipeline_annotations(input);
    let mut output =
        ParseAssetsOutput::new(merge_assets(assets_finder.assets), Vec::new(), pipeline);
    output.references = references::find_references(&ast);
    Ok(output)
}

type VarAssetName = String;
type VarAssetSchema = Option<String>;
struct AssetsFinder {
    assets: Vec<ParseAssetsResult>,
    var_identifiers: HashMap<String, (AssetKind, VarAssetName, VarAssetSchema)>,
}

impl<'a> Visitor<'a> for AssetsFinder {
    fn visit_stmt(&mut self, stmt: &'a Stmt) {
        if let Stmt::Assign(node) = stmt {
            self.track_assignment(node);
        }
        // Continue with generic visit to catch any other assets in the statement
        walk_stmt(self, stmt);
    }

    fn visit_expr(&mut self, expr: &'a Expr) {
        match expr {
            // A detected asset call does not recurse,
            // so this is only reached when no further context was found
            Expr::StringLiteral(s) => self.visit_str(s.value.to_str()),
            Expr::FString(f) => {
                // Literal text between two interpolations reads as one string, across the
                // pieces of an implicitly concatenated f-string too.
                let mut literal = String::new();
                for part in &f.value {
                    match part {
                        FStringPartRef::Literal(s) => literal.push_str(&s.value),
                        FStringPartRef::FString(f) => {
                            for element in &f.elements {
                                match element {
                                    InterpolatedStringElement::Literal(l) => {
                                        literal.push_str(&l.value)
                                    }
                                    InterpolatedStringElement::Interpolation(_) => {
                                        self.visit_str(&std::mem::take(&mut literal))
                                    }
                                }
                            }
                        }
                    }
                }
                self.visit_str(&literal);
                walk_expr(self, expr);
            }
            Expr::Call(node) => {
                if self.visit_expr_call_inner(node).is_err() {
                    walk_expr(self, expr);
                }
            }
            _ => walk_expr(self, expr),
        }
    }
}

impl AssetsFinder {
    fn visit_str(&mut self, s: &str) {
        if let Some((kind, path)) = parse_asset_syntax(s, false) {
            self.assets.push(ParseAssetsResult {
                kind,
                path: path.to_string(),
                access_type: None,
                columns: None,
            });
        }
    }

    // Handle assignment statements like: x = wmill.datatable('name')
    fn track_assignment(&mut self, node: &StmtAssign) {
        // Check if the value is a call to a tracked function
        if let Some(Expr::Name(expr_name)) = node.targets.first() {
            // Remove any tracked variables with that name in case of reassignment
            let var_name = expr_name.id.to_string();
            let removed = self.var_identifiers.remove(&var_name);
            // if a db = wmill.datatable() or similar was removed, but never used (e.g db.query(...)),
            // we still want to register the asset as unknown access type
            match removed {
                Some((kind, path, _)) => {
                    if !asset_was_used(&self.assets, (kind, &path)) {
                        self.assets.push(ParseAssetsResult {
                            kind,
                            path,
                            access_type: None,
                            columns: None,
                        });
                    }
                }
                None => {}
            }

            if let Some((kind, name, schema)) = self.extract_asset_from_call(&node.value) {
                // Track target variable
                self.var_identifiers
                    .insert(var_name, (kind.clone(), name.clone(), schema.clone()));
            }
        }
    }

    /// Extract asset info from calls like wmill.datatable('name'), wmill.ducklake('name'), etc.
    fn extract_asset_from_call(
        &self,
        expr: &Expr,
    ) -> Option<(AssetKind, VarAssetName, VarAssetSchema)> {
        let call = expr.as_call_expr()?;

        // Check for wmill.datatable, wmill.ducklake pattern
        let attr = call.func.as_attribute_expr()?;

        // Verify the object is 'wmill'
        let obj_name = attr.value.as_name_expr()?;
        if obj_name.id.as_str() != "wmill" {
            return None;
        }

        let method_name = attr.attr.as_str();
        let kind = match method_name {
            "datatable" => AssetKind::DataTable,
            "ducklake" => AssetKind::Ducklake,
            _ => return None,
        };

        // Get the first argument (the asset name)
        let name = call
            .arguments
            .args
            .first()
            .or_else(|| {
                // Try keyword argument 'name' or 'path'
                call.arguments
                    .keywords
                    .iter()
                    .find(|kw| matches!(kw.arg.as_deref(), Some("name") | Some("path")))
                    .map(|kw| &kw.value)
            })
            .and_then(|first_arg| {
                if let Expr::StringLiteral(name) = first_arg {
                    Some(name.value.to_str().to_string())
                } else {
                    None
                }
            });
        let (name, schema) = match name {
            None => ("main".to_string(), None),
            Some(name) => {
                if let Some((name, s)) = name.split_once(':') {
                    let schema = Some(s.to_string());
                    let name = if name.is_empty() { "main" } else { name };
                    (name.to_string(), schema)
                } else {
                    (name, None)
                }
            }
        };

        Some((kind, name, schema))
    }

    fn visit_expr_call_inner(&mut self, node: &ExprCall) -> Result<(), ()> {
        let ident: String = node
            .func
            .as_name_expr()
            .map(|o| o.id.to_string())
            .or_else(|| {
                node.func
                    .as_attribute_expr()
                    .map(|attr| attr.attr.to_string())
            })
            .ok_or(())?;

        // `obj_name` is the object (receiver) - i.e., `obj` in `obj.method()`
        let obj_name: String = node
            .func
            .as_attribute_expr()
            .and_then(|attr| attr.value.as_name_expr())
            .map(|name| name.id.to_string())
            .ok_or(())?;

        if obj_name == "wmill" {
            // Continue
        } else if let Some((kind, ref path, ref schema)) = self.var_identifiers.get(&obj_name) {
            if ident == "query" {
                let expr_name = node.arguments.args.get(0).or_else(|| {
                    node.arguments
                        .keywords
                        .iter()
                        .find(|kw| kw.arg.as_deref() == Some("name"))
                        .map(|kw| &kw.value)
                });
                let sql = match expr_name {
                    Some(Expr::StringLiteral(sql)) => sql.value.to_str(),
                    _ => return Err(()),
                };
                // We use the SQL parser to detect RW, specific tables, etc.
                let sql_assets = windmill_parser_sql_asset::parse_wmill_sdk_sql_assets(
                    *kind,
                    path,
                    schema.as_deref(),
                    sql,
                );
                match sql_assets {
                    Ok(Some(sql_assets)) => self.assets.extend(sql_assets),
                    _ => {}
                }
                return Ok(());
            } else {
                return Err(());
            }
        } else {
            return Err(());
        }

        use AssetKind::*;
        let (kind, access_type, arg) = match ident.as_str() {
            "load_s3_file" => (S3Object, Some(R), Arg(0, "s3object")),
            "load_s3_file_reader" => (S3Object, Some(R), Arg(0, "s3object")),
            "write_s3_file" => (S3Object, Some(W), Arg(0, "s3object")),
            "get_resource" => (Resource, None, Arg(0, "path")),
            "set_resource" => (Resource, Some(W), Arg(0, "path")),
            "get_boto3_connection_settings" => (Resource, None, Arg(0, "s3_resource_path")),
            "get_polars_connection_settings" => (Resource, None, Arg(0, "s3_resource_path")),
            "get_duckdb_connection_settings" => (Resource, None, Arg(0, "s3_resource_path")),
            _ => return Err(()),
        };

        let arg_val = match arg {
            Arg(i, name) => node.arguments.args.get(i).or_else(|| {
                // Get arg by name
                node.arguments
                    .keywords
                    .iter()
                    .find(|kw| kw.arg.as_deref() == Some(name))
                    .map(|kw| &kw.value)
            }),
        };

        match arg_val {
            // S3 helpers take an `S3Object` (constructor or dict literal) or an
            // `s3://bucket/key` string. Other helpers take a bare resource-path
            // string literal.
            Some(arg) if matches!(kind, AssetKind::S3Object) => {
                let path = s3_object_arg_path(arg).ok_or(())?;
                self.assets
                    .push(ParseAssetsResult { kind, path, access_type, columns: None });
            }
            Some(Expr::StringLiteral(value)) => {
                let value = value.value.to_str();
                let path = parse_asset_syntax(value, false)
                    .map(|(_, p)| p)
                    .unwrap_or(std::borrow::Cow::Borrowed(value));
                self.assets.push(ParseAssetsResult {
                    kind,
                    path: path.to_string(),
                    access_type,
                    columns: None,
                });
            }
            _ => return Err(()),
        };
        Ok(())
    }
}

// Positional arguments in python can also be used by their name
struct Arg(usize, &'static str);

/// Extract a string-literal keyword argument, e.g. `s3="value"` in a call.
fn keyword_str_value(keywords: &[Keyword], name: &str) -> Option<String> {
    keywords
        .iter()
        .find(|kw| kw.arg.as_deref() == Some(name))
        .and_then(|kw| match &kw.value {
            Expr::StringLiteral(s) => Some(s.value.to_str().to_string()),
            _ => None,
        })
}

/// Extract a string-literal value from a dict literal, e.g. `{"s3": "value"}`.
fn dict_str_value(dict: &ExprDict, name: &str) -> Option<String> {
    dict.items
        .iter()
        .find_map(|item| match (item.key.as_ref()?, &item.value) {
            (Expr::StringLiteral(k), Expr::StringLiteral(v)) if k.value.to_str() == name => {
                Some(v.value.to_str().to_string())
            }
            _ => None,
        })
}

/// Resolve the SDK `S3Object` argument of `load_s3_file`/`load_s3_file_reader`/
/// `write_s3_file` to a canonical asset path, mirroring `windmill-parser-ts-asset`:
/// `S3Object(s3="<key>", storage="<bucket>"?)` — or the equivalent dict literal —
/// maps to the URI `s3://<bucket>/<key>` (empty bucket for default storage, i.e.
/// `s3:///<key>`), and a `"s3://bucket/key"` URI string is passed through.
/// String args mirror the runtime `parse_s3_object` contract exactly: only a
/// `s3://<storage>/<key>` URI with a non-empty key is valid — any other
/// string (bare key, `s3://x`, empty key) raises at run time, so recording an
/// edge for it would be a phantom node for a call that can only error.
/// The resulting URI is fed through `parse_asset_syntax` so the stored path
/// matches the TS object form and the `# on s3:///…` trigger form exactly.
fn s3_object_arg_path(expr: &Expr) -> Option<String> {
    let uri = match expr {
        Expr::StringLiteral(s) => {
            let s = s.value.to_str();
            match s
                .strip_prefix("s3://")
                .and_then(|rest| rest.split_once('/'))
            {
                Some((_, key)) if !key.is_empty() => s.to_string(),
                _ => return None,
            }
        }
        Expr::Call(call) => {
            // `S3Object(...)` imported directly or as `wmill.S3Object(...)`
            let func_name = call
                .func
                .as_name_expr()
                .map(|n| n.id.as_str())
                .or_else(|| call.func.as_attribute_expr().map(|a| a.attr.as_str()))?;
            if func_name != "S3Object" {
                return None;
            }
            let key = keyword_str_value(&call.arguments.keywords, "s3")?;
            let storage =
                keyword_str_value(&call.arguments.keywords, "storage").unwrap_or_default();
            format!("s3://{storage}/{key}")
        }
        Expr::Dict(dict) => {
            let key = dict_str_value(dict, "s3")?;
            let storage = dict_str_value(dict, "storage").unwrap_or_default();
            format!("s3://{storage}/{key}")
        }
        _ => return None,
    };
    Some(
        parse_asset_syntax(&uri, false)
            .map(|(_, p)| p.to_string())
            .unwrap_or(uri),
    )
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::*;

    #[test]
    fn test_py_asset_parser_load_s3() {
        let input = r#"
import wmill
def main():
    wmill.load_s3_file('s3:///test.csv')
"#;
        let s = parse_assets(input).map(|o| o.assets);
        assert_eq!(
            s.map_err(|e| e.to_string()),
            Ok(vec![ParseAssetsResult {
                kind: AssetKind::S3Object,
                path: "/test.csv".to_string(),
                access_type: Some(R),
                columns: None,
            },])
        );
    }

    #[test]
    fn test_py_asset_parser_bare_string_no_asset() {
        // A plain (non-`s3://`) string is rejected by the runtime
        // `parse_s3_object`, so the parser must not record a phantom asset
        // for a call that can only error.
        let input = r#"
import wmill
def main():
    wmill.write_s3_file("pipelines/etl/out.jsonl", b"")
"#;
        let s = parse_assets(input).map(|o| o.assets);
        assert_eq!(s.map_err(|e| e.to_string()), Ok(vec![]));
    }

    #[test]
    fn test_py_asset_parser_invalid_uri_no_write_edge() {
        // `s3://x` (no key part) and `s3://bucket/` (empty key) are rejected
        // by the runtime `parse_s3_object` — same rule for the SDK-arg path:
        // no R/W edge. The generic URI-literal scan may still record them as
        // ambiguous (`access_type: None`) assets, like any `s3://…` string
        // constant anywhere in a script.
        let input = r#"
import wmill
def main():
    wmill.write_s3_file("s3://broken", b"")
    wmill.write_s3_file("s3://bucket/", b"")
"#;
        let assets = parse_assets(input).expect("parse").assets;
        assert!(
            assets.iter().all(|a| a.access_type.is_none()),
            "invalid URIs must not produce R/W edges: {assets:?}"
        );
    }

    #[test]
    fn test_py_asset_parser_write_s3_object_constructor() {
        // The SDK signature is `write_s3_file(s3object: S3Object | str, ...)` and
        // its docstring recommends the constructor form with a bare key. It must
        // resolve to the same canonical path as the TS object form and a
        // `# on s3:///<key>` trigger.
        let input = r#"
import wmill
from wmill import S3Object
def main():
    wmill.write_s3_file(S3Object(s3="analytics/x.csv"), b"content")
"#;
        let s = parse_assets(input).map(|o| o.assets);
        assert_eq!(
            s.map_err(|e| e.to_string()),
            Ok(vec![ParseAssetsResult {
                kind: AssetKind::S3Object,
                path: "/analytics/x.csv".to_string(),
                access_type: Some(W),
                columns: None,
            },])
        );
    }

    #[test]
    fn test_py_write_key_matches_duckdb_read_key() {
        // Cross-language lineage: this default-storage write records
        // `/exports/x`, the same path a DuckDB `read_csv('s3:///exports/x')`
        // resolves to (see windmill-parser-sql-asset
        // `test_duckdb_read_key_matches_sdk_write_key`), so the producer and
        // consumer connect in the pipeline graph.
        let input = r#"
import wmill
from wmill import S3Object
def main():
    wmill.write_s3_file(S3Object(s3="exports/x"), b"content")
"#;
        let s = parse_assets(input).map(|o| o.assets);
        assert_eq!(
            s.map_err(|e| e.to_string()),
            Ok(vec![ParseAssetsResult {
                kind: AssetKind::S3Object,
                path: "/exports/x".to_string(),
                access_type: Some(W),
                columns: None,
            },])
        );
    }

    #[test]
    fn test_py_asset_parser_s3_object_with_storage() {
        // `S3Object(s3=..., storage=...)` maps to `s3://<storage>/<key>`,
        // matching the `s3://bucket/key` string form and the TS object form.
        let input = r#"
import wmill
from wmill import S3Object
def main():
    wmill.load_s3_file(S3Object(s3="dir/in.csv", storage="mybucket"))
"#;
        let s = parse_assets(input).map(|o| o.assets);
        assert_eq!(
            s.map_err(|e| e.to_string()),
            Ok(vec![ParseAssetsResult {
                kind: AssetKind::S3Object,
                path: "mybucket/dir/in.csv".to_string(),
                access_type: Some(R),
                columns: None,
            },])
        );
    }

    #[test]
    fn test_py_asset_parser_s3_object_reader_and_keyword_arg() {
        // load_s3_file_reader + passing the S3Object via the `s3object` keyword
        // and via the `wmill.S3Object` attribute form.
        let input = r#"
import wmill
def main():
    wmill.load_s3_file_reader(s3object=wmill.S3Object(s3="dir/in.csv"))
"#;
        let s = parse_assets(input).map(|o| o.assets);
        assert_eq!(
            s.map_err(|e| e.to_string()),
            Ok(vec![ParseAssetsResult {
                kind: AssetKind::S3Object,
                path: "/dir/in.csv".to_string(),
                access_type: Some(R),
                columns: None,
            },])
        );
    }

    #[test]
    fn test_py_asset_parser_s3_object_dict_literal() {
        // `S3Object` subclasses dict, so the SDK also accepts a plain dict
        // literal — same resolution as the constructor form.
        let input = r#"
import wmill
def main():
    wmill.write_s3_file({"s3": "out.json"}, b"{}")
    wmill.load_s3_file({"s3": "dir/in.csv", "storage": "mybucket"})
"#;
        let s = parse_assets(input).map(|o| o.assets);
        assert_eq!(
            s.map_err(|e| e.to_string()),
            Ok(vec![
                ParseAssetsResult {
                    kind: AssetKind::S3Object,
                    path: "/out.json".to_string(),
                    access_type: Some(W),
                    columns: None,
                },
                ParseAssetsResult {
                    kind: AssetKind::S3Object,
                    path: "mybucket/dir/in.csv".to_string(),
                    access_type: Some(R),
                    columns: None,
                },
            ])
        );
    }

    #[test]
    fn test_py_asset_parser_multiple_s3_object_writes() {
        // Several direct constructor-form writes in main() — all outputs must
        // be detected (merge_assets returns a deterministic path-sorted order).
        let input = r#"
import wmill
from wmill import S3Object
def main():
    wmill.write_s3_file(S3Object(s3="pipelines/km_real/raw_events.json"), b"[]")
    wmill.write_s3_file(S3Object(s3="pipelines/km_real/enriched.json"), b"[]")
    wmill.write_s3_file(S3Object(s3="pipelines/km_real/summary.json"), b"[]")
    wmill.write_s3_file(S3Object(s3="pipelines/km_real/report.json"), b"{}")
"#;
        let s = parse_assets(input).map(|o| o.assets);
        assert_eq!(
            s.map_err(|e| e.to_string()),
            Ok(vec![
                ParseAssetsResult {
                    kind: AssetKind::S3Object,
                    path: "/pipelines/km_real/enriched.json".to_string(),
                    access_type: Some(W),
                    columns: None,
                },
                ParseAssetsResult {
                    kind: AssetKind::S3Object,
                    path: "/pipelines/km_real/raw_events.json".to_string(),
                    access_type: Some(W),
                    columns: None,
                },
                ParseAssetsResult {
                    kind: AssetKind::S3Object,
                    path: "/pipelines/km_real/report.json".to_string(),
                    access_type: Some(W),
                    columns: None,
                },
                ParseAssetsResult {
                    kind: AssetKind::S3Object,
                    path: "/pipelines/km_real/summary.json".to_string(),
                    access_type: Some(W),
                    columns: None,
                },
            ])
        );
    }

    #[test]
    fn test_py_asset_parser_s3_object_dynamic_key_no_false_positive() {
        // A computed key can't be resolved statically — must yield nothing
        // rather than a bogus path.
        let input = r#"
import wmill
from wmill import S3Object
def main(name: str):
    wmill.write_s3_file(S3Object(s3=f"pipelines/{name}.json"), b"{}")
"#;
        let s = parse_assets(input).map(|o| o.assets);
        assert_eq!(s.map_err(|e| e.to_string()), Ok(vec![]));
    }

    #[test]
    fn test_py_asset_parser_unused_sql() {
        let input = r#"
import wmill
def main():
    db = wmill.datatable()
"#;
        let s = parse_assets(input).map(|o| o.assets);
        assert_eq!(
            s.map_err(|e| e.to_string()),
            Ok(vec![ParseAssetsResult {
                kind: AssetKind::DataTable,
                path: "main".to_string(),
                access_type: None,
                columns: None,
            },])
        );
    }

    #[test]
    fn test_py_asset_parser_sql_read() {
        let input = r#"
import wmill
def main(x: int):
    db = wmill.datatable('dt')
    return db.query('SELECT * FROM friends WHERE age = $1', x).fetch()
"#;
        let s = parse_assets(input).map(|o| o.assets);
        assert_eq!(
            s.map_err(|e| e.to_string()),
            Ok(vec![ParseAssetsResult {
                kind: AssetKind::DataTable,
                path: "dt/friends".to_string(),
                access_type: Some(R),
                columns: None,
            },])
        );
    }

    #[test]
    fn test_py_asset_parser_sql_read_write() {
        let input = r#"
import wmill
def main(x: int):
    db = wmill.datatable('dt')
    db.query('UPDATE friends SET x = $1', x).fetch()
    db.query('SELECT * FROM friends WHERE age = $1', x).fetch_one()
    db.query('SELECT * FROM analytics').fetch()
"#;
        let s = parse_assets(input).map(|o| o.assets);
        assert_eq!(
            s.map_err(|e| e.to_string()),
            Ok(vec![
                ParseAssetsResult {
                    kind: AssetKind::DataTable,
                    path: "dt/analytics".to_string(),
                    access_type: Some(R),
                    columns: None,
                },
                ParseAssetsResult {
                    kind: AssetKind::DataTable,
                    path: "dt/friends".to_string(),
                    access_type: Some(RW),
                    columns: Some(BTreeMap::from([("x".to_string(), AssetUsageAccessType::W)])),
                },
            ])
        );
    }

    #[test]
    fn test_py_asset_parser_multiple_sql_scopes() {
        let input = r#"
import wmill
def main():
    def f(x: int):
        db = wmill.datatable()
        return db.query('SELECT * FROM friends WHERE age = $1', x)
    db = wmill.datatable('another1')
    return db.query('INSERT INTO customers VALUES ($1)', 0)

def g():
    db = wmill.ducklake('another2')
"#;
        let s = parse_assets(input).map(|o| o.assets);
        assert_eq!(
            s.map_err(|e| e.to_string()),
            Ok(vec![
                ParseAssetsResult {
                    kind: AssetKind::DataTable,
                    path: "another1/customers".to_string(),
                    access_type: Some(W),
                    columns: None,
                },
                ParseAssetsResult {
                    kind: AssetKind::Ducklake,
                    path: "another2".to_string(),
                    access_type: None,
                    columns: None,
                },
                ParseAssetsResult {
                    kind: AssetKind::DataTable,
                    path: "main/friends".to_string(),
                    access_type: Some(R),
                    columns: None,
                },
            ])
        );
    }

    #[test]
    fn test_py_asset_parser_overriden_var_identifier() {
        let input = r#"
import wmill
def main():
    db = wmill.datatable('another1')
def g():
    db = wmill.ducklake()
"#;
        let s = parse_assets(input).map(|o| o.assets);
        assert_eq!(
            s.map_err(|e| e.to_string()),
            Ok(vec![
                ParseAssetsResult {
                    kind: AssetKind::DataTable,
                    path: "another1".to_string(),
                    access_type: None,
                    columns: None,
                },
                ParseAssetsResult {
                    kind: AssetKind::Ducklake,
                    path: "main".to_string(),
                    access_type: None,
                    columns: None,
                },
            ])
        );
    }

    #[test]
    fn test_py_asset_parser_datatable_with_schema() {
        let input = r#"
import wmill
def main(x: int):
    db = wmill.datatable('dt:public')
    return db.query('SELECT * FROM friends WHERE age = $1', x).fetch()
"#;
        let s = parse_assets(input).map(|o| o.assets);
        assert_eq!(
            s.map_err(|e| e.to_string()),
            Ok(vec![ParseAssetsResult {
                kind: AssetKind::DataTable,
                path: "dt/public.friends".to_string(),
                access_type: Some(R),
                columns: None,
            },])
        );
    }

    #[test]
    fn test_py_asset_parser_ducklake_with_schema() {
        let input = r#"
import wmill
def main():
    db = wmill.ducklake('lake1:analytics')
    return db.query('SELECT * FROM metrics').fetch()
"#;
        let s = parse_assets(input).map(|o| o.assets);
        assert_eq!(
            s.map_err(|e| e.to_string()),
            Ok(vec![ParseAssetsResult {
                kind: AssetKind::Ducklake,
                path: "lake1/analytics.metrics".to_string(),
                access_type: Some(R),
                columns: None,
            },])
        );
    }

    #[test]
    fn test_py_asset_parser_schema_with_write() {
        let input = r#"
import wmill
def main(x: int):
    db = wmill.datatable('dt:public')
    db.query('INSERT INTO users VALUES ($1)', x).fetch()
    return db.query('SELECT * FROM users').fetch()
"#;
        let s = parse_assets(input).map(|o| o.assets);
        assert_eq!(
            s.map_err(|e| e.to_string()),
            Ok(vec![ParseAssetsResult {
                kind: AssetKind::DataTable,
                path: "dt/public.users".to_string(),
                access_type: Some(RW),
                columns: None,
            },])
        );
    }

    #[test]
    fn test_py_asset_parser_unused_datatable_with_schema() {
        let input = r#"
import wmill
def main():
    db = wmill.datatable('dt:public')
"#;
        let s = parse_assets(input).map(|o| o.assets);
        assert_eq!(
            s.map_err(|e| e.to_string()),
            Ok(vec![ParseAssetsResult {
                kind: AssetKind::DataTable,
                path: "dt".to_string(),
                access_type: None,
                columns: None,
            },])
        );
    }

    #[test]
    fn test_py_asset_parser_recent_syntax() {
        let input = r#"
import wmill
lazy import polars

type Rows = list[dict]

def main[T](name: str):
    try:
        with wmill.load_s3_file_reader('s3:///in.csv') as f:
            f.read()
    except ValueError, TypeError:
        pass
    greeting = t"hello {name}"
    return f"{wmill.get_resource("u/user/pg")["host"]}"
"#;
        let s = parse_assets(input).map(|o| o.assets);
        assert_eq!(
            s.map_err(|e| e.to_string()),
            Ok(vec![
                ParseAssetsResult {
                    kind: AssetKind::S3Object,
                    path: "/in.csv".to_string(),
                    access_type: Some(R),
                    columns: None,
                },
                ParseAssetsResult {
                    kind: AssetKind::Resource,
                    path: "u/user/pg".to_string(),
                    access_type: None,
                    columns: None,
                },
            ])
        );
    }

    #[test]
    fn test_py_asset_parser_schema_qualified_db_without_table() {
        let input = r#"
import wmill
def main():
    db = wmill.datatable('dt:sch')
    db.query("ATTACH 'ducklake://other' AS o")
    db.query("SELECT * FROM t")
"#;
        let s = parse_assets(input).map(|o| o.assets);
        assert_eq!(
            s.map_err(|e| e.to_string())
                .map(|a| a.into_iter().map(|a| (a.kind, a.path)).collect::<Vec<_>>()),
            Ok(vec![
                (AssetKind::DataTable, "dt".to_string()),
                (AssetKind::DataTable, "dt/sch.t".to_string()),
                (AssetKind::Ducklake, "other".to_string()),
            ])
        );
    }

    #[test]
    fn test_py_references_follow_renamed_imports_and_argument_positions() {
        use windmill_parser::item_reference::{ItemKind::*, ItemReference, ReferenceAccess::*};
        let input = r#"
import wmill
import wmill.client as sdk
from wmill import Windmill as Client
from wmill import get_variable as secret, task_script

def main():
    # wmill.get_variable("u/admin/commented_out")
    key = secret("f/ops/api_key")
    wmill.set_resource("f/ops/state", {"a": 1})
    wmill.Windmill().set_resource({"a": 1}, "f/ops/client_state")
    wmill.Windmill().set_resource("f/ops/value", path="f/ops/named_state", resource_type="any")
    wmill.Windmill().set_resource("f/ops/value", "f/ops/positional_state", resource_type="any")
    client = wmill.Windmill()
    client.set_resource("f/ops/other_value", "f/ops/client_var_state", resource_type="any")
    sdk.set_resource("f/ops/aliased_module_state", {})
    typed: wmill.Windmill = wmill.Windmill()
    typed.set_resource("f/ops/v", "f/ops/typed_client_state")
    Client().set_resource("f/ops/v", "f/ops/aliased_client_state")
    wmill.load_s3_file("s3:///a.csv", s3_resource_path="f/ops/bucket")
    wmill.run_script_async("8e5d6c4f1a2b3c4d")
    wmill.run_flow_async(path="f/ops/sync")
    task_script("f/ops/step")
"#;
        let reference =
            |kind, path: &str, access| ItemReference { kind, path: path.to_string(), access };
        assert_eq!(
            parse_assets(input).unwrap().references,
            vec![
                reference(Resource, "f/ops/aliased_client_state", Write),
                reference(Resource, "f/ops/aliased_module_state", Write),
                reference(Resource, "f/ops/bucket", Read),
                reference(Resource, "f/ops/client_state", Write),
                reference(Resource, "f/ops/client_var_state", Write),
                reference(Resource, "f/ops/named_state", Write),
                reference(Resource, "f/ops/positional_state", Write),
                reference(Resource, "f/ops/state", Write),
                reference(Resource, "f/ops/typed_client_state", Write),
                reference(Variable, "f/ops/api_key", Read),
                reference(Script, "f/ops/step", Task),
                reference(Flow, "f/ops/sync", Run),
            ]
        );
    }
}
