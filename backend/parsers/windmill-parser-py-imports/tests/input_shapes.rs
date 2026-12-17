use std::time::{Duration, Instant};

use windmill_parser_py_imports::{parse_code_for_imports, NImport};

fn budget() -> Duration {
    if cfg!(debug_assertions) {
        Duration::from_secs(30)
    } else {
        Duration::from_secs(1)
    }
}

#[test]
fn many_imports_scale_linearly() {
    // About 1 MB of import lines.
    let mut code = String::new();
    for i in 0..60_000 {
        code.push_str(&format!("import pkg_{i}\n"));
    }
    code.push_str("\ndef main():\n    pass\n");

    let start = Instant::now();
    let imports = parse_code_for_imports(&code, "f/x/script").unwrap();
    assert!(start.elapsed() < budget(), "took {:?}", start.elapsed());
    assert!(format!("{imports:?}").contains("pkg_59999"));
}

#[test]
fn pin_after_non_ascii_text_is_read_from_its_own_line() {
    let code = "s = \"héllo wörld\"\nimport requests # pin: requests==2.31.0\nimport os\n\ndef main():\n    pass\n";
    let imports = parse_code_for_imports(code, "f/x/script").unwrap();
    assert!(
        imports.iter().any(|i| matches!(
            i,
            NImport::Pin { pins, .. } if pins.iter().any(|p| p.pkg == "requests==2.31.0")
        )),
        "{imports:?}"
    );
}
