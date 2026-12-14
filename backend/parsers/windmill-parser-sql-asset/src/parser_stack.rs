use sqlparser::{
    dialect::DuckDbDialect,
    tokenizer::{Token, Tokenizer},
};

/// Stack the tree walk and drop of one chained term take, in a release build, at twice the most
/// measured per counted token.
const TERM_STACK_BYTES: usize = 1024;

/// The most tokens of one statement that can each add a level to its tree. The parser counts
/// nesting through brackets against its own recursion limit but builds a chain of operators
/// (`a OR b OR …`, `1+1+…`, `x::t::t…`) in a loop, one level per operator, and the tree's walk
/// and drop recurse through every level. Literals, commas, brackets and whitespace never extend
/// such a chain, so a long `IN (…)` list or `VALUES` row costs nothing here.
fn deepest_statement_terms(sql: &str) -> usize {
    let Ok(tokens) = Tokenizer::new(&DuckDbDialect, sql).tokenize() else {
        // Parsing tokenizes first and fails on the same error, before building any tree.
        return 0;
    };
    let mut deepest = 0usize;
    let mut terms = 0usize;
    for token in &tokens {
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

/// Runs `parse`, which parses `sql` with `sqlparser` and walks and drops what it built, on a
/// parser thread whose stack covers the deepest statement of `sql`.
pub(crate) fn on_sql_parser_stack<T: Send>(
    sql: &str,
    parse: impl FnOnce() -> T + Send,
) -> Result<T, String> {
    let terms = deepest_statement_terms(sql);
    let limit = max_statement_terms();
    if terms > limit {
        return Err(format!(
            "a SQL statement chains {terms} operators and names, over the limit of {limit} \
             (split it into several statements or common table expressions, or raise the limit \
             with the PARSER_MAX_STACK_BYTES environment variable)"
        ));
    }
    windmill_parser::with_parser_stack_estimate(sql, terms * TERM_STACK_BYTES, parse)
}

#[cfg(test)]
mod tests {
    use super::deepest_statement_terms;

    #[test]
    fn literals_and_lists_do_not_count_as_chained_terms() {
        let values = format!(
            "INSERT INTO t VALUES {}",
            vec!["(1, 'a', 2.5)"; 1000].join(", ")
        );
        assert_eq!(deepest_statement_terms(&values), 4);
        let chain = format!("SELECT 1{}", " OR 1".repeat(3000));
        assert_eq!(deepest_statement_terms(&chain), 3001);
        assert_eq!(deepest_statement_terms("SELECT a + b; SELECT 1"), 4);
    }
}
