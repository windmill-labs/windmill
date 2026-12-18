//! Helpers are shared by account, and by the time parses take: one account's workspaces
//! together hold no more than one workspace would, and a source that took the full time limit
//! is not parsed again for a while, nor any source of an account whose parses keep taking it.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use windmill_parse_helper::ParseCtx;

fn setup() {
    std::env::set_var("PARSE_HELPER_TIMEOUT_SECS", "2");
    std::env::set_var("PARSE_HELPER_POOL_SIZE", "2");
    windmill_parse_helper::enable(env!("CARGO_BIN_EXE_windmill-parse-helper").into());
    // One map for every test of this process, which share the pool.
    let mut payers: HashMap<String, String> =
        team().map(|w| (w, "one-account".to_string())).collect();
    payers.insert("keeps-stopping".to_string(), "an-account".to_string());
    // Workspaces missing from the map share one tenant with "elsewhere", whose waits are
    // timed: a parse run to the time limit there would make that tenant heavy.
    payers.insert("repeat".to_string(), "repeat-account".to_string());
    windmill_parse_helper::set_workspace_payers(payers);
}

fn team() -> impl Iterator<Item = String> {
    (0..10).map(|i| format!("team-{i}"))
}

fn slow_source(n: usize) -> String {
    format!("const x{n} = {}a;", "A<".repeat(12_000))
}

fn signature(workspace: &str, source: &str) -> anyhow::Result<usize> {
    windmill_parse_helper::ts_signature_blocking(
        &ParseCtx::workspace(workspace),
        source,
        false,
        false,
        None,
    )
    .map(|s| s.args.len())
}

#[test]
fn workspaces_of_one_account_share_its_part_of_the_pool() {
    setup();
    let workspaces: Vec<String> = team().collect();
    let ordinary = "export function main(a: string, b = 2) {}";
    assert_eq!(signature("elsewhere", ordinary).unwrap(), 2);

    let stop = Arc::new(AtomicBool::new(false));
    let next = Arc::new(AtomicUsize::new(0));
    let senders: Vec<_> = workspaces
        .iter()
        .flat_map(|w| [w.clone(), w.clone()])
        .map(|w| {
            let (stop, next) = (stop.clone(), next.clone());
            std::thread::spawn(move || {
                while !stop.load(Ordering::Relaxed) {
                    let _ = signature(&w, &slow_source(next.fetch_add(1, Ordering::Relaxed)));
                }
            })
        })
        .collect();

    std::thread::sleep(Duration::from_secs(3));
    let mut longest = Duration::ZERO;
    for _ in 0..5 {
        let started = Instant::now();
        assert_eq!(signature("elsewhere", ordinary).unwrap(), 2);
        longest = longest.max(started.elapsed());
        std::thread::sleep(Duration::from_millis(300));
    }
    stop.store(true, Ordering::Relaxed);
    for s in senders {
        s.join().unwrap();
    }
    assert!(
        longest < Duration::from_secs(1),
        "an ordinary parse waited {longest:?}"
    );
}

#[test]
fn a_source_that_took_the_time_limit_is_not_parsed_again_at_once() {
    setup();
    let source = slow_source(usize::MAX);
    let started = Instant::now();
    let first = signature("repeat", &source).unwrap_err();
    assert!(started.elapsed() >= Duration::from_secs(2), "{first:#}");

    let started = Instant::now();
    let again = signature("repeat", &source).unwrap_err();
    assert!(started.elapsed() < Duration::from_millis(500), "{again:#}");
    assert!(
        format!("{again:#}").contains("was not parsed again"),
        "{again:#}"
    );
    let stopped = again
        .downcast_ref::<windmill_parse_helper::ParseStopped>()
        .expect("a stopped parse");
    assert!(stopped.is_transient());

    assert_eq!(
        signature("repeat", "export function main(a: number) {}").unwrap(),
        1
    );
}

#[test]
fn an_account_whose_parses_keep_taking_the_time_limit_is_refused_for_a_while() {
    setup();
    for n in 0..3 {
        let started = Instant::now();
        let err = signature("keeps-stopping", &slow_source(1_000_000 + n)).unwrap_err();
        assert!(started.elapsed() >= Duration::from_secs(2), "{err:#}");
    }

    let started = Instant::now();
    let refused = signature("keeps-stopping", "export function main(a: number) {}").unwrap_err();
    assert!(started.elapsed() < Duration::from_millis(500), "{refused:#}");
    assert!(
        format!("{refused:#}").contains("its parses are not run"),
        "{refused:#}"
    );
    let stopped = refused
        .downcast_ref::<windmill_parse_helper::ParseStopped>()
        .expect("a stopped parse");
    assert!(stopped.is_transient() && !stopped.is_time_limit());

    assert_eq!(
        signature("another", "export function main(a: number) {}").unwrap(),
        1
    );
}
