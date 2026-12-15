use std::time::{Duration, Instant};

use windmill_parser_r::parse_r_requirements;

fn budget() -> Duration {
    if cfg!(debug_assertions) {
        Duration::from_secs(20)
    } else {
        Duration::from_secs(1)
    }
}

#[test]
fn nested_module_calls_scale_linearly() {
    // About 1 MB: blocks of `module(` calls nested 200 deep, each importing a package.
    let (blocks, depth) = (250, 200);
    let mut code = String::new();
    for b in 0..blocks {
        for d in 0..depth {
            code.push_str(&format!("module({{import(p{b}x{d})\n"));
        }
        for _ in 0..depth {
            code.push_str("})");
        }
        code.push('\n');
    }

    let start = Instant::now();
    let packages = parse_r_requirements(&code).unwrap();
    assert!(start.elapsed() < budget(), "took {:?}", start.elapsed());
    assert_eq!(packages.lines().count(), blocks * depth);
}
