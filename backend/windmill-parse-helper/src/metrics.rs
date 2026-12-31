//! Counts of parses and of what stopped them, kept as plain counters and, with the `prometheus`
//! feature, as metrics.

use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Stats {
    pub parses: u64,
    pub timeouts: u64,
    pub memory_kills: u64,
    pub exits: u64,
    pub busy: u64,
    pub spawned: u64,
    pub queue_wait_micros: u64,
}

static PARSES: AtomicU64 = AtomicU64::new(0);
static TIMEOUTS: AtomicU64 = AtomicU64::new(0);
static MEMORY: AtomicU64 = AtomicU64::new(0);
static EXITS: AtomicU64 = AtomicU64::new(0);
static BUSY: AtomicU64 = AtomicU64::new(0);
static SPAWNED: AtomicU64 = AtomicU64::new(0);
static QUEUE_WAIT_MICROS: AtomicU64 = AtomicU64::new(0);

/// Counts since the process started.
pub fn stats() -> Stats {
    Stats {
        parses: PARSES.load(Ordering::Relaxed),
        timeouts: TIMEOUTS.load(Ordering::Relaxed),
        memory_kills: MEMORY.load(Ordering::Relaxed),
        exits: EXITS.load(Ordering::Relaxed),
        busy: BUSY.load(Ordering::Relaxed),
        spawned: SPAWNED.load(Ordering::Relaxed),
        queue_wait_micros: QUEUE_WAIT_MICROS.load(Ordering::Relaxed),
    }
}

#[cfg(feature = "prometheus")]
mod prom {
    use std::sync::LazyLock;
    pub static OUTCOMES: LazyLock<Option<prometheus::IntCounterVec>> = LazyLock::new(|| {
        prometheus::register_int_counter_vec!(
            "parse_helper_requests",
            "Parses sent to a parser process, by outcome",
            &["outcome"]
        )
        .ok()
    });
    pub static QUEUE_WAIT: LazyLock<Option<prometheus::Histogram>> = LazyLock::new(|| {
        prometheus::register_histogram!(
            "parse_helper_queue_wait_seconds",
            "Time a parse waited for a parser process",
            vec![0.0001, 0.001, 0.01, 0.1, 1.0, 10.0]
        )
        .ok()
    });
    pub static SPAWNS: LazyLock<Option<prometheus::IntCounter>> = LazyLock::new(|| {
        prometheus::register_int_counter!("parse_helper_spawns", "Parser processes started").ok()
    });
}

pub(crate) fn outcome(kind: &'static str) {
    PARSES.fetch_add(1, Ordering::Relaxed);
    let counter = match kind {
        "timeout" => Some(&TIMEOUTS),
        "memory" => Some(&MEMORY),
        "exited" | "io" => Some(&EXITS),
        "busy" => Some(&BUSY),
        _ => None,
    };
    if let Some(c) = counter {
        c.fetch_add(1, Ordering::Relaxed);
    }
    #[cfg(feature = "prometheus")]
    if let Some(c) = prom::OUTCOMES.as_ref() {
        c.with_label_values(&[kind]).inc();
    }
}

pub(crate) fn queue_wait(d: Duration) {
    QUEUE_WAIT_MICROS.fetch_add(d.as_micros() as u64, Ordering::Relaxed);
    #[cfg(feature = "prometheus")]
    if let Some(h) = prom::QUEUE_WAIT.as_ref() {
        h.observe(d.as_secs_f64());
    }
}

pub(crate) fn spawned(took: Duration) {
    SPAWNED.fetch_add(1, Ordering::Relaxed);
    tracing::debug!("started a parse helper in {took:?}");
    #[cfg(feature = "prometheus")]
    if let Some(c) = prom::SPAWNS.as_ref() {
        c.inc();
    }
}
