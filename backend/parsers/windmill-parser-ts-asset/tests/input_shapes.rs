use std::time::{Duration, Instant};

use windmill_parser_ts_asset::parse_assets;

fn budget() -> Duration {
    if cfg!(debug_assertions) {
        Duration::from_secs(30)
    } else {
        Duration::from_secs(1)
    }
}

#[test]
fn many_blocks_with_many_bindings_scale_linearly() {
    // About 1 MB: a few thousand datatable bindings, then many blocks.
    let mut code = String::new();
    for i in 0..5_000 {
        code.push_str(&format!("let d{i} = wmill.datatable('db{i}')\n"));
    }
    for i in 0..60_000 {
        code.push_str(&format!("{{ let x{i} = {i} }}\n"));
    }
    code.push_str("export async function main() {}\n");

    let start = Instant::now();
    parse_assets(&code).unwrap();
    assert!(start.elapsed() < budget(), "took {:?}", start.elapsed());
}

#[test]
fn inner_binding_goes_out_of_scope_with_its_block() {
    let code = r#"
        export async function main() {
            let sql = wmill.datatable('outer')
            {
                let sql = wmill.datatable('inner')
            }
            return await sql`SELECT * FROM t`.fetch()
        }
    "#;
    let out = parse_assets(code).unwrap();
    assert_eq!(out.sql_queries.len(), 1);
    assert_eq!(out.sql_queries[0].source_name, "outer");
}
