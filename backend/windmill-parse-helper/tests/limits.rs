//! Sources that take a parser too long, too much memory or too much stack end in an ordinary
//! error within the limits, and the calling process keeps parsing afterwards.

use std::sync::Once;
use std::time::{Duration, Instant};

use windmill_parse_helper::ParseCtx;

const TIMEOUT_SECS: u64 = 5;

fn setup() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        std::env::set_var("PARSE_HELPER_TIMEOUT_SECS", TIMEOUT_SECS.to_string());
        std::env::set_var("PARSE_HELPER_MAX_MEMORY_MB", "1024");
        std::env::set_var("PARSE_HELPER_POOL_SIZE", "4");
        windmill_parse_helper::enable(env!("CARGO_BIN_EXE_windmill-parse-helper").into());
    });
}

fn repeat(prefix: &str, unit: &str, n: usize, suffix: &str) -> String {
    let mut s = String::with_capacity(prefix.len() + unit.len() * n + suffix.len());
    s.push_str(prefix);
    for _ in 0..n {
        s.push_str(unit);
    }
    s.push_str(suffix);
    s
}

/// Runs `parse`, which must fail or answer within the timeout, then checks that an ordinary
/// TypeScript signature still parses.
fn bounded<T: std::fmt::Debug>(name: &str, parse: impl FnOnce() -> anyhow::Result<T>) {
    setup();
    let started = Instant::now();
    let r = parse();
    let took = started.elapsed();
    eprintln!(
        "{name}: {took:?}: {:?}",
        r.as_ref().map(|_| ()).map_err(|e| e.to_string())
    );
    assert!(
        took < Duration::from_secs(TIMEOUT_SECS + 3),
        "{name} took {took:?}"
    );
    let sig = windmill_parse_helper::ts_signature_blocking(
        &ParseCtx::NONE,
        "export function main(a: string, b = 2) {}",
        false,
        false,
        None,
    )
    .expect("an ordinary signature parses after it");
    assert_eq!(sig.args.len(), 2);
}

fn ts(code: &str) -> anyhow::Result<windmill_parser::MainArgSignature> {
    windmill_parse_helper::ts_signature_blocking(&ParseCtx::NONE, code, false, false, None)
}

#[test]
fn nested_sql_casts_are_bounded() {
    let sql = repeat("SELECT ", "CAST(", 30, " 1;");
    bounded("sql CAST(", || {
        windmill_parse_helper::sql_assets_blocking(&ParseCtx::NONE, &sql)
    });
    let expr = repeat("", "CAST(", 30, "1");
    bounded("sql expression CAST(", || {
        Ok(windmill_parse_helper::sql_is_single_expression_blocking(
            &ParseCtx::NONE,
            &expr,
        ))
    });
}

#[test]
fn sql_operator_chain_is_bounded() {
    let sql = repeat("SELECT 1", "+1", 524_284, ";");
    bounded("sql +1 chain", || {
        windmill_parse_helper::sql_assets_blocking(&ParseCtx::NONE, &sql)
    });
}

#[test]
fn nested_ts_statements_end_in_an_error() {
    let code = repeat("export function main() {}\n", "do ", 100_000, ";");
    bounded("ts do", || ts(&code));
    assert!(ts(&code).is_err());
}

#[test]
fn ts_labels_stop_at_the_memory_limit() {
    let code = repeat("export function main() {}\n", "a:", 15_000, ";");
    bounded("ts labels", || ts(&code));
}

#[test]
fn ts_type_arguments_stop_at_the_time_limit() {
    let code = repeat("export function main() {}\nconst x = ", "A<", 8_000, "");
    bounded("ts A<", || ts(&code));
}

#[test]
fn nested_go_function_types_end_in_an_error() {
    let code = repeat("package main\nfunc main(x ", "func()", 40_000, "int) {}");
    bounded("go func()", || {
        windmill_parse_helper::go_signature_blocking(&ParseCtx::NONE, &code)
    });
}

#[cfg(feature = "java")]
#[test]
fn java_arrow_chain_is_bounded() {
    let code = repeat(
        "public class Main { public static void main(String[] a) { var f = ",
        "x=>",
        10_000,
        "",
    );
    bounded("java x=>", || {
        windmill_parse_helper::java_signature_blocking(&ParseCtx::NONE, &code).map(|m| m.main_sig)
    });
}

#[cfg(feature = "rlang")]
#[test]
fn r_arrow_chain_is_bounded() {
    let code = repeat("main <- function() {\n", "x=>", 60_000, "\n}");
    bounded("r x=>", || {
        windmill_parse_helper::r_signature_blocking(&ParseCtx::NONE, &code)
    });
}

#[cfg(feature = "ruby")]
#[test]
fn ruby_ternary_chain_is_bounded() {
    let code = repeat("def main()\n  ", "a?a:", 20_000, "a\nend\n");
    bounded("ruby a?a:", || {
        windmill_parse_helper::ruby_signature_blocking(&ParseCtx::NONE, &code)
    });
}

#[test]
fn ordinary_sources_parse_as_in_process() {
    setup();
    let code =
        "export async function main(a: string, b: number = 3, c = null, d?: { x: string[] }) {}";
    let isolated = ts(code).unwrap();
    let local = windmill_parser_ts::parse_deno_signature(code, false, false, None).unwrap();
    assert_eq!(isolated, local);
}
