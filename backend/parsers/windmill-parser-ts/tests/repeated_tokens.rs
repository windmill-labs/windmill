#[test]
fn every_token_class_repeated_to_the_limit_parses_or_fails() {
    windmill_parser::repeated_tokens::survive_in_child_process(
        "every_token_class_repeated_to_the_limit_parses_or_fails",
        || {
            windmill_parser::repeated_tokens::longest_accepted(
                "export function main() {}\nconst x = ",
            )
        },
        |code| {
            let _ = windmill_parser_ts::parse_deno_signature(code, false, false, None);
            let _ = windmill_parser_ts::parse_expr_for_ids(code);
            let _ = windmill_parser_ts::parse_expr_for_imports(code, false);
        },
    );
}
