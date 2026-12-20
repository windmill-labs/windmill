#[test]
fn every_token_class_repeated_to_the_limit_parses_or_fails() {
    windmill_parser::repeated_tokens::survive_in_child_process(
        "every_token_class_repeated_to_the_limit_parses_or_fails",
        || windmill_parser::repeated_tokens::longest_accepted("SELECT "),
        |code| {
            let _ = windmill_parser_sql_asset::parse_assets(code);
        },
    );
}

#[test]
fn operator_chains_parse_up_to_the_stack_limit() {
    // The default limit of 512 MiB at 1 KiB per chained term, counting `SELECT` as one.
    let limit = 512 * 1024;
    let sum = |terms: usize| format!("SELECT 1{};", "+1".repeat(terms - 1));
    let ors = format!("SELECT a{} FROM t;", " OR a".repeat((limit - 4) / 2));
    windmill_parser::repeated_tokens::survive_in_child_process(
        "operator_chains_parse_up_to_the_stack_limit",
        || vec![sum(limit), ors],
        |code| {
            windmill_parser_sql_asset::parse_assets(code).unwrap();
        },
    );
    let err = windmill_parser_sql_asset::parse_assets(&sum(limit + 1)).unwrap_err();
    assert!(
        err.to_string().contains("over the limit of 524288"),
        "{err}"
    );
}
