use std::time::{Duration, Instant};

use windmill_parser_py::parse_python_signature;

/// Parses `code` on a thread with a small stack, as a tokio worker has, and returns the
/// signature as JSON, which must parse back within serde_json's own nesting limit.
fn signature_json(code: String) -> Result<String, String> {
    let started = Instant::now();
    let result = std::thread::Builder::new()
        .stack_size(256 * 1024)
        .spawn(move || {
            parse_python_signature(&code, None, false)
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
        "def main(x = {}{}):\n  pass\n",
        "[".repeat(n),
        "]".repeat(n)
    ))
    .unwrap();
    signature_json(format!(
        "def main(x: {}int{}):\n  pass\n",
        "List[".repeat(n),
        "]".repeat(n)
    ))
    .unwrap();
    signature_json(format!("def main(x = {}1):\n  pass\n", "-".repeat(4_000))).unwrap();
    signature_json(format!(
        "def main(x = {}1):\n  pass\n",
        "1+".repeat(200_000)
    ))
    .unwrap();
    let err = signature_json(format!(
        "def main(x = {}1):\n  pass\n",
        "1+".repeat(1_000_000)
    ))
    .unwrap_err();
    assert!(err.contains("PARSER_MAX_STACK_BYTES"), "{err}");

    let err = signature_json(format!(
        "def main(x = {}{}):\n  pass\n",
        "[".repeat(5_000),
        "]".repeat(5_000)
    ))
    .unwrap_err();
    assert!(err.contains("brackets"), "{err}");
    let err = signature_json(format!(
        "def main(x = {}1):\n  pass\n",
        "not ".repeat(5_000)
    ))
    .unwrap_err();
    assert!(err.contains("prefix operators"), "{err}");
}

#[test]
fn models_referencing_each_other_expand_within_a_budget() {
    let mut code = String::from("from pydantic import BaseModel\n");
    for i in (0..40).rev() {
        code += &format!("class M{i}(BaseModel):\n");
        for f in 0..8 {
            code += &format!(
                "  f{f}: {}\n",
                if i == 39 {
                    "int".to_string()
                } else {
                    format!("M{}", i + 1)
                }
            );
        }
    }
    code += "def main(x: M0):\n  pass\n";
    let json = signature_json(code).unwrap();
    assert!(json.len() < 1_000_000, "{} bytes", json.len());
    // Past the budget models are left unexpanded rather than cut: every model shown keeps all
    // its fields.
    assert_eq!(
        json.matches("\"f0\"").count(),
        json.matches("\"f7\"").count()
    );
}

#[test]
fn a_model_keeps_every_field() {
    let mut code = String::from("from pydantic import BaseModel\nclass M(BaseModel):\n");
    for f in 0..450 {
        code += &format!("  f{f}: int\n");
    }
    code += "def main(x: M):\n  pass\n";
    let json = signature_json(code).unwrap();
    assert!(json.contains("\"f449\""), "{json}");
}
