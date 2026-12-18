//! The transpile the native TypeScript runtime runs a script through, done where a source that
//! exhausts the parser fails only its own job.

use deno_ast::ParseParams;

/// Runs on a parser thread sized for the source's nesting, as every other parse does.
pub(crate) fn transpile_ts(expr: String) -> anyhow::Result<String> {
    let source = expr.clone();
    windmill_parser::with_parser_stack(&source, move || transpile_ts_unbounded(expr))
        .map_err(|e| anyhow::anyhow!(e))?
}

fn transpile_ts_unbounded(expr: String) -> anyhow::Result<String> {
    let parsed = deno_ast::parse_module(ParseParams {
        specifier: url::Url::parse("file:///eval.ts")?,
        capture_tokens: false,
        scope_analysis: false,
        media_type: deno_ast::MediaType::TypeScript,
        maybe_syntax: None,
        text: expr.into(),
    })?;
    check_scope_nesting(&parsed.program(), windmill_parser::max_bracket_nesting())?;
    Ok(parsed
        .transpile(
            &Default::default(),
            &Default::default(),
            &Default::default(),
        )?
        .into_source()
        .text)
}

/// The transpile renames shadowed bindings against every enclosing scope, which costs memory
/// quadratic in scope depth (about 40 bytes per level squared: 4 GB at 10,000). Brackets bound
/// most nesting, but `x => x => …` nests scopes without any, so the depth is read off the tree.
fn check_scope_nesting(program: &deno_ast::swc::ast::Program, limit: usize) -> anyhow::Result<()> {
    use deno_ast::swc::ast::{ArrowExpr, BlockStmt, Function};
    use deno_ast::swc::ecma_visit::{Visit, VisitWith};

    struct Depth {
        depth: usize,
        max: usize,
    }
    impl Depth {
        fn nest(&mut self, children: impl FnOnce(&mut Self)) {
            self.depth += 1;
            self.max = self.max.max(self.depth);
            children(self);
            self.depth -= 1;
        }
    }
    impl Visit for Depth {
        fn visit_function(&mut self, n: &Function) {
            self.nest(|v| n.visit_children_with(v));
        }
        fn visit_arrow_expr(&mut self, n: &ArrowExpr) {
            self.nest(|v| n.visit_children_with(v));
        }
        fn visit_block_stmt(&mut self, n: &BlockStmt) {
            self.nest(|v| n.visit_children_with(v));
        }
    }

    let mut depth = Depth { depth: 0, max: 0 };
    program.visit_with(&mut depth);
    if depth.max > limit {
        anyhow::bail!(
            "the script nests functions and blocks {} levels deep, over the limit of {limit}: \
             move inner functions to the top level (an instance administrator can raise this \
             limit)",
            depth.max
        );
    }
    Ok(())
}

#[cfg(test)]
#[test]
fn transpile_refuses_deep_arrow_chains() {
    let chain = |n: usize| {
        format!(
            "const y = {}1;\nexport function main() {{ return 1 }}",
            "x => ".repeat(n)
        )
    };
    assert!(transpile_ts(chain(1_000)).is_ok());
    let err = transpile_ts(chain(5_000)).unwrap_err().to_string();
    assert!(err.contains("levels deep"), "{err}");
    let err = transpile_ts(chain(200_000)).unwrap_err().to_string();
    assert!(err.contains("MiB of stack"), "{err}");
}
