use std::time::{Duration, Instant};

use windmill_parser_ts::parse_deno_signature;

/// Parses `code` on a thread with a small stack, as a tokio worker has, and returns the
/// signature as JSON, which must parse back within serde_json's own nesting limit.
fn signature_json(code: String) -> Result<String, String> {
    let started = Instant::now();
    let result = std::thread::Builder::new()
        .stack_size(256 * 1024)
        .spawn(move || {
            parse_deno_signature(&code, false, false, None)
                .map(|sig| serde_json::to_string(&sig).unwrap())
                .map_err(|e| e.to_string())
        })
        .unwrap()
        .join()
        .unwrap();
    assert!(
        started.elapsed() < Duration::from_secs(20),
        "took {:?}",
        started.elapsed()
    );
    if let Ok(json) = &result {
        serde_json::from_str::<serde_json::Value>(json).expect("signature JSON parses back");
    }
    result
}

#[test]
fn deeply_nested_sources_fail_or_parse_without_aborting() {
    let n = 2_000;
    signature_json(format!(
        "export function main(x: string{}) {{}}",
        "[]".repeat(20_000)
    ))
    .unwrap();
    signature_json(format!(
        "export function main(x: {}string{}) {{}}",
        "{ a: ".repeat(n),
        " }".repeat(n)
    ))
    .unwrap();
    signature_json(format!(
        "export function main(x = {}1{}) {{}}",
        "[".repeat(n),
        "]".repeat(n)
    ))
    .unwrap();
    signature_json(format!(
        "const y = {}1;\nexport function main(x: string) {{}}",
        "1 + ".repeat(200_000)
    ))
    .unwrap();
    signature_json(format!(
        "const y = {}1;\nexport function main(x: string) {{}}",
        "1 ? 1 : ".repeat(50_000)
    ))
    .unwrap();
    let err = signature_json(format!(
        "const y = {}1;\nexport function main(x: string) {{}}",
        "x => ".repeat(200_000)
    ))
    .unwrap_err();
    assert!(err.contains("PARSER_MAX_STACK_BYTES"), "{err}");

    let err = signature_json(format!(
        "export function main(x = {}1{}) {{}}",
        "[".repeat(5_000),
        "]".repeat(5_000)
    ))
    .unwrap_err();
    assert!(err.contains("brackets"), "{err}");
}

#[test]
fn types_referencing_each_other_expand_within_a_budget() {
    let mut code = String::new();
    for i in 0..40 {
        let next = if i == 39 {
            "string".to_string()
        } else {
            format!("T{}", i + 1)
        };
        code += &format!("type T{i} = {{ a: {next}, b: {next}, c: {next}, d: {next} }};\n");
    }
    code += "interface Loop extends Loop { x: T0 }\n";
    code += "export function main(x: T0, y: Loop) {}\n";
    let json = signature_json(code).unwrap();
    assert!(json.len() < 50_000_000, "{} bytes", json.len());
}
