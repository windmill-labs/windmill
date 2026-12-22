#[test]
fn every_token_class_repeated_to_the_limit_parses_or_fails() {
    windmill_parser::repeated_tokens::survive_in_child_process(
        "every_token_class_repeated_to_the_limit_parses_or_fails",
        || windmill_parser::repeated_tokens::longest_accepted("x = "),
        |code| {
            let _ = windmill_parser_py_imports::parse_relative_imports(code, "f/a/b");
        },
    );
}
