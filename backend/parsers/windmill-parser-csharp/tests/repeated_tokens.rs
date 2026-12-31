#[test]
fn every_token_class_repeated_to_the_limit_parses_or_fails() {
    windmill_parser::repeated_tokens::survive_in_child_process(
        "every_token_class_repeated_to_the_limit_parses_or_fails",
        // Tree-sitter parses without recursion, so a source's length does not change the stack
        // it takes, while its error recovery is quadratic in time and memory on these sources.
        || {
            windmill_parser::repeated_tokens::longest_accepted(
                "class Script { public static void Main() {} static int x = ",
            )
            .into_iter()
            .map(|mut source| {
                source.truncate(2048);
                source
            })
            .collect()
        },
        |code| {
            let _ = windmill_parser_csharp::parse_csharp_signature(code);
        },
    );
}
