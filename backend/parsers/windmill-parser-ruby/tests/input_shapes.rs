use windmill_parser_ruby::{parse_ruby_requirements, parse_ruby_signature};

#[test]
fn deeply_nested_expression_parses() {
    let depth = 200_000;
    let code = format!(
        "x = {}1{}\n\ndef main(a, b = 2)\nend\n",
        "[".repeat(depth),
        "]".repeat(depth)
    );
    let sig = parse_ruby_signature(&code).unwrap();
    let names: Vec<_> = sig.args.iter().map(|a| a.name.as_str()).collect();
    assert_eq!(names, ["a", "b"]);
    parse_ruby_requirements(&code).unwrap();
}
