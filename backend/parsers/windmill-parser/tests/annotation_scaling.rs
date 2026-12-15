use std::time::{Duration, Instant};

use windmill_parser::asset_parser::{
    merge_assets, parse_pipeline_annotations, AssetKind, ParseAssetsResult,
};

fn budget() -> Duration {
    if cfg!(debug_assertions) {
        Duration::from_secs(20)
    } else {
        Duration::from_secs(1)
    }
}

#[test]
fn long_annotation_header_scales_linearly() {
    // About 1 MB of distinct accumulating header lines, each kind repeated once.
    let n = 8_000;
    let mut code = String::new();
    for i in 0..n {
        code.push_str(&format!("// use f/lib/macros_{i}\n"));
        code.push_str(&format!("// measure m_{i} = sum(amount_{i})\n"));
        code.push_str(&format!("// dimension d_{i} = col_{i}\n"));
        code.push_str(&format!("// on s3://bucket/input_{i}.parquet\n"));
        code.push_str(&format!("// mute s3://bucket/muted_{i}.parquet\n"));
    }
    code.push_str("// use f/lib/macros_0\n// measure m_0 = count(*)\n");
    code.push_str("SELECT 1;\n");

    let start = Instant::now();
    let out = parse_pipeline_annotations(&code);
    assert!(start.elapsed() < budget(), "took {:?}", start.elapsed());
    assert_eq!(out.use_libs.len(), n);
    assert_eq!(out.use_libs[1], "f/lib/macros_1");
    assert_eq!(out.measures.len(), n);
    assert_eq!(out.measures[0].expr, "sum(amount_0)");
    assert_eq!(out.dimensions.len(), n);
    assert_eq!(out.triggers.len(), n);
    assert_eq!(out.mute.len(), n);
}

#[test]
fn merging_many_assets_scales_linearly() {
    let n = 50_000;
    let assets: Vec<ParseAssetsResult> = (0..2 * n)
        .map(|i| ParseAssetsResult {
            kind: AssetKind::S3Object,
            path: format!("bucket/file_{}.parquet", i % n),
            access_type: None,
            columns: None,
        })
        .collect();

    let start = Instant::now();
    let merged = merge_assets(assets);
    assert!(start.elapsed() < budget(), "took {:?}", start.elapsed());
    assert_eq!(merged.len(), n);
}
