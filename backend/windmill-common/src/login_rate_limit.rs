use chrono::Utc;
use hyper::StatusCode;
use std::sync::atomic::{AtomicI32, AtomicI64, Ordering};
use std::sync::LazyLock;

use crate::error::{Error, Result};
use crate::per_minute_counter::PerMinuteCounter;
use crate::worker::CLOUD_HOSTED;

const DEFAULT_PER_IP_LIMIT: u32 = 120;
const DEFAULT_PER_ACCOUNT_LIMIT: u32 = 30;
const DEFAULT_GLOBAL_LIMIT: i32 = 10000;

static IP_RATE_LIMIT: LazyLock<PerMinuteCounter<String>> = LazyLock::new(PerMinuteCounter::new);
static ACCOUNT_RATE_LIMIT: LazyLock<PerMinuteCounter<String>> =
    LazyLock::new(PerMinuteCounter::new);

static GLOBAL: GlobalCounter = GlobalCounter::new();

static PER_IP_LIMIT: LazyLock<u32> = LazyLock::new(|| {
    std::env::var("LOGIN_RATE_LIMIT_PER_IP")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(DEFAULT_PER_IP_LIMIT)
});

static PER_IP_LIMIT_EXPLICIT: LazyLock<bool> = LazyLock::new(|| {
    std::env::var("LOGIN_RATE_LIMIT_PER_IP")
        .ok()
        .and_then(|v| v.parse::<u32>().ok())
        .is_some()
});

static PER_ACCOUNT_LIMIT: LazyLock<u32> = LazyLock::new(|| {
    std::env::var("LOGIN_RATE_LIMIT_PER_ACCOUNT")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(DEFAULT_PER_ACCOUNT_LIMIT)
});

static PER_ACCOUNT_LIMIT_EXPLICIT: LazyLock<bool> = LazyLock::new(|| {
    std::env::var("LOGIN_RATE_LIMIT_PER_ACCOUNT")
        .ok()
        .and_then(|v| v.parse::<u32>().ok())
        .is_some()
});

static GLOBAL_LIMIT: LazyLock<i32> = LazyLock::new(|| {
    std::env::var("LOGIN_RATE_LIMIT_GLOBAL")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(DEFAULT_GLOBAL_LIMIT)
});

fn too_many_attempts() -> Error {
    Error::Generic(
        StatusCode::TOO_MANY_REQUESTS,
        "Too many login attempts. Please try again later.".to_string(),
    )
}

/// Called BEFORE authentication. Checks the per-IP and per-account limits, then counts
/// the attempt against the global limit. The global counter counts every attempt that
/// passes the narrower limits (not just failures), so it acts as a general throttle on
/// login traffic per server instance; an attempt refused for its own address or account
/// does not use it up.
/// Per-IP is only active on CLOUD_HOSTED or when LOGIN_RATE_LIMIT_PER_IP is explicitly set.
pub fn check_and_increment_login_attempt(
    client_ip: Option<std::net::IpAddr>,
    email: &str,
) -> Result<()> {
    let limits = Limits {
        per_ip: (*CLOUD_HOSTED || *PER_IP_LIMIT_EXPLICIT).then_some(*PER_IP_LIMIT),
        per_account: (*CLOUD_HOSTED || *PER_ACCOUNT_LIMIT_EXPLICIT).then_some(*PER_ACCOUNT_LIMIT),
        global: *GLOBAL_LIMIT,
    };
    check_attempt(
        &limits,
        &IP_RATE_LIMIT,
        &ACCOUNT_RATE_LIMIT,
        &GLOBAL,
        Utc::now().timestamp() / 60,
        client_ip,
        email,
    )
}

struct Limits {
    per_ip: Option<u32>,
    per_account: Option<u32>,
    global: i32,
}

fn check_attempt(
    limits: &Limits,
    ip_counter: &PerMinuteCounter<String>,
    account_counter: &PerMinuteCounter<String>,
    global: &GlobalCounter,
    current_minute: i64,
    client_ip: Option<std::net::IpAddr>,
    email: &str,
) -> Result<()> {
    if let (Some(limit), Some(ip)) = (limits.per_ip, client_ip) {
        if !ip_counter.try_increment(ip.to_string(), limit) {
            return Err(too_many_attempts());
        }
    }

    // Read-only: failures are recorded separately.
    if let Some(limit) = limits.per_account {
        if account_counter.count(email) >= limit {
            return Err(too_many_attempts());
        }
    }

    global.check_and_increment(limits.global, current_minute)
}

/// Login attempts in the current minute on this server. A single key, so atomics
/// rather than a map.
struct GlobalCounter {
    count: AtomicI32,
    minute: AtomicI64,
}

impl GlobalCounter {
    const fn new() -> Self {
        Self { count: AtomicI32::new(0), minute: AtomicI64::new(0) }
    }

    fn check_and_increment(&self, limit: i32, current_minute: i64) -> Result<()> {
        let stored_minute = self.minute.load(Ordering::Relaxed);
        if stored_minute != current_minute {
            // Minute rolled over — reset. Race here is benign: worst case two threads
            // both reset, and we lose a few counts at the boundary.
            self.minute.store(current_minute, Ordering::Relaxed);
            self.count.store(1, Ordering::Relaxed);
            return Ok(());
        }

        let count = self.count.fetch_add(1, Ordering::Relaxed);
        if count >= limit {
            return Err(too_many_attempts());
        }

        Ok(())
    }
}

/// Called AFTER authentication failure. Records per-account failure.
/// Per-account is only active on CLOUD_HOSTED or when LOGIN_RATE_LIMIT_PER_ACCOUNT is explicitly set.
pub fn record_login_failure(email: &str) {
    if *CLOUD_HOSTED || *PER_ACCOUNT_LIMIT_EXPLICIT {
        ACCOUNT_RATE_LIMIT.increment(email.to_string());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_address_past_its_limit_leaves_the_global_count_unchanged() {
        let limits = Limits { per_ip: Some(3), per_account: None, global: 100 };
        let ips = PerMinuteCounter::new();
        let accounts = PerMinuteCounter::new();
        let global = GlobalCounter::new();
        let first: std::net::IpAddr = "10.0.0.1".parse().unwrap();
        let second: std::net::IpAddr = "10.0.0.2".parse().unwrap();
        let attempt = |ip| {
            check_attempt(
                &limits,
                &ips,
                &accounts,
                &global,
                7,
                Some(ip),
                "a@example.com",
            )
        };

        for _ in 0..3 {
            attempt(first).unwrap();
        }
        let counted = global.count.load(Ordering::Relaxed);
        assert_eq!(counted, 3);
        for _ in 0..50 {
            assert!(attempt(first).is_err());
        }
        assert_eq!(global.count.load(Ordering::Relaxed), counted);
        attempt(second).unwrap();
        assert_eq!(global.count.load(Ordering::Relaxed), counted + 1);
    }
}
