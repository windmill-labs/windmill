//! Expressions are evaluated in parse helper processes, which this binary serves.
#![cfg(feature = "quickjs")]

use std::collections::HashMap;
use std::time::{Duration, Instant};

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_expression_is_evaluated_in_a_helper_and_one_past_its_memory_is_stopped() {
    std::env::set_var("PARSE_HELPER_POOL_SIZE", "1");
    windmill_parse_helper::enable(env!("CARGO_BIN_EXE_windmill").into());
    assert!(windmill_parse_helper::is_isolated());
    let globals = HashMap::from([("a".to_string(), serde_json::json!(2))]);

    let sum = windmill_jseval::eval_simple_js("w", "1 + a".to_string(), globals.clone())
        .await
        .unwrap();
    assert_eq!(sum.get(), "3");

    let started = Instant::now();
    let err = windmill_jseval::eval_simple_js(
        "w",
        "'x'.repeat(2 ** 29).length".to_string(),
        HashMap::new(),
    )
    .await
    .unwrap_err();
    assert!(started.elapsed() < Duration::from_secs(15), "{err:#}");
    assert!(!windmill_jseval::is_time_limit(&err), "{err:#}");

    let sum = windmill_jseval::eval_simple_js("w", "1 + a".to_string(), globals)
        .await
        .unwrap();
    assert_eq!(sum.get(), "3");
}
