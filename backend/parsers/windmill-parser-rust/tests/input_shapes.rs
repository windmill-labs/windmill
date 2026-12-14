use windmill_parser_rust::{parse_rust_deps_into_manifest, parse_rust_signature};

#[test]
fn doc_comment_line_starting_with_multibyte_char() {
    let code =
        "//! ```cargo\n//! [dependencies]\n//! anyhow = \"1.0\"\n//! ```\n//!é\n\nfn main() {}\n";
    let manifest = parse_rust_deps_into_manifest(code).unwrap();
    assert!(manifest.contains("anyhow"), "{manifest}");
}

#[test]
fn deeply_nested_body_does_not_affect_signature() {
    let depth = 200_000;
    let code = format!(
        "fn helper() -> i32 {{ {}1{} }}\n\nfn main(a: i32, b: Vec<String>) -> i32 {{ a }}\n",
        "(".repeat(depth),
        ")".repeat(depth)
    );
    let sig = parse_rust_signature(&code).unwrap();
    let names: Vec<_> = sig.args.iter().map(|a| a.name.as_str()).collect();
    assert_eq!(names, ["a", "b"]);
}

#[test]
fn oversized_main_signature_is_refused() {
    let code = format!("fn main(x: {}i32) {{}}\n", "&".repeat(100_000));
    assert!(parse_rust_signature(&code).is_err());
}
