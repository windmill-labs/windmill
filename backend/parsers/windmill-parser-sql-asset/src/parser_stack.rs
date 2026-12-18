use sqlparser::{
    dialect::DuckDbDialect,
    tokenizer::{Token, Tokenizer},
};

use crate::nesting::{nesting_cost, MAX_NESTING_COST};

/// Stack the tree walk and drop of one chained term take, in a release build, at twice the most
/// measured per counted token.
const TERM_STACK_BYTES: usize = 1024;

/// The most tokens of one statement that can each add a level to its tree. The parser counts
/// nesting through brackets against its own recursion limit but builds a chain of operators
/// (`a OR b OR …`, `1+1+…`, `x::t::t…`) in a loop, one level per operator, and the tree's walk
/// and drop recurse through every level. Literals, commas, brackets and whitespace never extend
/// such a chain, so a long `IN (…)` list or `VALUES` row costs nothing here.
fn deepest_statement_terms(tokens: &[Token]) -> usize {
    let mut deepest = 0usize;
    let mut terms = 0usize;
    for token in tokens {
        match token {
            Token::SemiColon => {
                deepest = deepest.max(terms);
                terms = 0;
            }
            Token::Whitespace(_)
            | Token::Comma
            | Token::LParen
            | Token::RParen
            | Token::EOF
            | Token::Number(..)
            | Token::SingleQuotedString(_)
            | Token::DoubleQuotedString(_)
            | Token::TripleSingleQuotedString(_)
            | Token::TripleDoubleQuotedString(_)
            | Token::DollarQuotedString(_)
            | Token::SingleQuotedByteStringLiteral(_)
            | Token::DoubleQuotedByteStringLiteral(_)
            | Token::TripleSingleQuotedByteStringLiteral(_)
            | Token::TripleDoubleQuotedByteStringLiteral(_)
            | Token::SingleQuotedRawStringLiteral(_)
            | Token::DoubleQuotedRawStringLiteral(_)
            | Token::TripleSingleQuotedRawStringLiteral(_)
            | Token::TripleDoubleQuotedRawStringLiteral(_)
            | Token::NationalStringLiteral(_)
            | Token::EscapedStringLiteral(_)
            | Token::UnicodeStringLiteral(_)
            | Token::HexStringLiteral(_) => {}
            _ => terms += 1,
        }
    }
    deepest.max(terms)
}

/// The most chained terms one statement may have, from the stack a parse may reserve.
fn max_statement_terms() -> usize {
    windmill_parser::max_parser_stack() / TERM_STACK_BYTES
}

/// [`MAX_NESTING_COST`], raised or lowered by `SQL_PARSER_MAX_NESTING`.
fn max_nesting_cost() -> usize {
    static LIMIT: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
    *LIMIT.get_or_init(|| {
        std::env::var("SQL_PARSER_MAX_NESTING")
            .ok()
            .and_then(|v| v.trim().parse().ok())
            .unwrap_or(MAX_NESTING_COST)
    })
}

/// Why `sql` is not handed to the parser, if it is not; otherwise how many chained terms its
/// deepest statement has.
fn check_parse_limits(sql: &str) -> Result<usize, String> {
    // Parsing tokenizes first and fails on the same error, before building any tree.
    let tokens = Tokenizer::new(&DuckDbDialect, sql)
        .tokenize()
        .unwrap_or_default();
    let nesting = nesting_cost(&tokens);
    let max_nesting = max_nesting_cost();
    if nesting > max_nesting {
        return Err(format!(
            "a SQL statement nests expressions {nesting} deep, over the limit of {max_nesting} \
             (each bracket or CASE counts 1, and 2 when led by CAST, CASE, NOT, INTERVAL or a \
             similar keyword): move inner expressions into common table expressions (an \
             instance administrator can raise this limit)"
        ));
    }
    let terms = deepest_statement_terms(&tokens);
    let limit = max_statement_terms();
    if terms > limit {
        return Err(format!(
            "a SQL statement chains {terms} operators and names, over the limit of {limit}: \
             split it into several statements or common table expressions (an instance \
             administrator can raise this limit)"
        ));
    }
    Ok(terms)
}

/// Why `sql` is too large or too deeply nested to be parsed, if it is.
pub fn sql_parse_limit_error(sql: &str) -> Option<String> {
    check_parse_limits(sql).err()
}

/// Runs `parse`, which parses `sql` with `sqlparser` and walks and drops what it built, on a
/// parser thread whose stack covers the deepest statement of `sql`.
pub(crate) fn on_sql_parser_stack<T: Send>(
    sql: &str,
    parse: impl FnOnce() -> T + Send,
) -> Result<T, String> {
    let terms = check_parse_limits(sql)?;
    windmill_parser::with_parser_stack_estimate(sql, terms * TERM_STACK_BYTES, parse)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn terms(sql: &str) -> usize {
        deepest_statement_terms(&Tokenizer::new(&DuckDbDialect, sql).tokenize().unwrap())
    }

    #[test]
    fn literals_and_lists_do_not_count_as_chained_terms() {
        let values = format!(
            "INSERT INTO t VALUES {}",
            vec!["(1, 'a', 2.5)"; 1000].join(", ")
        );
        assert_eq!(terms(&values), 4);
        let chain = format!("SELECT 1{}", " OR 1".repeat(3000));
        assert_eq!(terms(&chain), 3001);
        assert_eq!(terms("SELECT a + b; SELECT 1"), 4);
    }

    #[test]
    fn deeply_nested_expressions_are_refused_before_parsing() {
        let started = std::time::Instant::now();
        for unit in [
            "CAST(",
            "CASE WHEN a THEN ",
            "POSITION(",
            "INTERVAL ",
            "f(a := ",
            "NOT -",
        ] {
            let sql = format!("SELECT {}1", unit.repeat(40));
            let err = on_sql_parser_stack(&sql, || ()).unwrap_err();
            assert!(err.contains("nests expressions"), "{err}");
        }
        assert!(started.elapsed() < std::time::Duration::from_secs(1));
    }

    #[test]
    fn nested_expressions_under_the_limit_parse() {
        let nested = "SELECT CASE WHEN a IN (SELECT b FROM t WHERE NOT EXISTS (SELECT 1 FROM u \
            WHERE u.x = CAST(coalesce(nullif(trim(t.y), ''), '0') AS INT))) THEN 1 ELSE 0 END";
        assert!(on_sql_parser_stack(nested, || ()).is_ok());
        let signs = format!("SELECT a + b{} + -(-c) AS x, -1", " * -1".repeat(40));
        assert!(on_sql_parser_stack(&signs, || ()).is_ok());
        let deep = "CAST(".repeat(200);
        let in_literals =
            format!("SELECT '{deep}', \"{deep}\", $q${deep}$q$ -- {deep}\n/* {deep} */");
        assert!(on_sql_parser_stack(&in_literals, || ()).is_ok());
    }
}
