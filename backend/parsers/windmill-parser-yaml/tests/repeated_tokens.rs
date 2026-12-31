#[test]
fn every_token_class_repeated_to_the_limit_parses_or_fails() {
    windmill_parser::repeated_tokens::survive_in_child_process(
        "every_token_class_repeated_to_the_limit_parses_or_fails",
        || windmill_parser::repeated_tokens::longest_accepted("- hosts: all\n  vars:\n    x: "),
        |code| {
            let _ = windmill_parser_yaml::parse_ansible_sig(code);
        },
    );
}
