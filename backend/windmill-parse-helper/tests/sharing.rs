//! Parses that take the full time limit in one workspace leave the pool to another workspace's
//! ordinary parses.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use windmill_parse_helper::ParseCtx;

#[test]
fn a_workspace_parsing_slowly_leaves_helpers_to_another() {
    std::env::set_var("PARSE_HELPER_TIMEOUT_SECS", "2");
    std::env::set_var("PARSE_HELPER_POOL_SIZE", "2");
    windmill_parse_helper::enable(env!("CARGO_BIN_EXE_windmill-parse-helper").into());

    let ordinary = || {
        windmill_parse_helper::ts_signature_blocking(
            &ParseCtx::workspace("ordinary"),
            "export function main(a: string, b = 2) {}",
            false,
            false,
            None,
        )
        .expect("an ordinary signature parses")
    };
    // A workspace alone may hold every helper, and a parse is not interrupted for another
    // workspace: one that has not parsed lately waits for the first helper to come free.
    ordinary();

    let slow = Arc::new(format!("const x = {}a;", "A<".repeat(12_000)));
    let stop = Arc::new(AtomicBool::new(false));
    let senders: Vec<_> = (0..4)
        .map(|_| {
            let (slow, stop) = (slow.clone(), stop.clone());
            std::thread::spawn(move || {
                while !stop.load(Ordering::Relaxed) {
                    let _ = windmill_parse_helper::ts_signature_blocking(
                        &ParseCtx::workspace("slow"),
                        &slow,
                        false,
                        false,
                        None,
                    );
                }
            })
        })
        .collect();

    std::thread::sleep(Duration::from_millis(500));
    let mut longest = Duration::ZERO;
    for _ in 0..5 {
        let started = Instant::now();
        let sig = ordinary();
        assert_eq!(sig.args.len(), 2);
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
