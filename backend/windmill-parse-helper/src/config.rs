//! Limits of the parser processes, each read once from its environment variable.

use std::sync::OnceLock;
use std::time::Duration;

pub const POOL_SIZE_ENV: &str = "PARSE_HELPER_POOL_SIZE";
pub const TIMEOUT_ENV: &str = "PARSE_HELPER_TIMEOUT_SECS";
pub const MAX_MEMORY_ENV: &str = "PARSE_HELPER_MAX_MEMORY_MB";
pub const QUEUE_TIMEOUT_ENV: &str = "PARSE_HELPER_QUEUE_TIMEOUT_SECS";
pub const MAX_REQUEST_ENV: &str = "PARSE_HELPER_MAX_REQUEST_MB";
pub const MAX_RESPONSE_ENV: &str = "PARSE_HELPER_MAX_RESPONSE_MB";

/// The slowest parse of a real script measured was under 0.2 s; this leaves room for a loaded
/// machine and an unoptimized build.
const DEFAULT_TIMEOUT_SECS: u64 = 10;
/// The largest resident size measured while parsing a real script was under 400 MiB.
const DEFAULT_MAX_MEMORY_MB: u64 = 2048;
const DEFAULT_QUEUE_TIMEOUT_SECS: u64 = 60;
/// Sources are refused over 8 MiB before parsing; a request carries one plus its options.
const DEFAULT_MAX_REQUEST_MB: u64 = 16;
const DEFAULT_MAX_RESPONSE_MB: u64 = 64;

#[derive(Debug, Clone)]
pub struct Config {
    /// Most helper processes alive at once; 0 parses in the calling process.
    pub pool_size: usize,
    pub timeout: Duration,
    pub max_memory_bytes: u64,
    pub queue_timeout: Duration,
    pub max_request_bytes: usize,
    pub max_response_bytes: usize,
}

fn env_u64(name: &str) -> Option<u64> {
    let v = std::env::var(name).ok()?;
    match v.trim().parse() {
        Ok(n) => Some(n),
        Err(_) => {
            tracing::warn!("ignoring {name}={v:?}: not a non-negative integer");
            None
        }
    }
}

fn default_pool_size() -> usize {
    std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(2)
        .clamp(2, 8)
}

pub fn config() -> &'static Config {
    static CONFIG: OnceLock<Config> = OnceLock::new();
    CONFIG.get_or_init(|| Config {
        pool_size: env_u64(POOL_SIZE_ENV)
            .map(|n| n as usize)
            .unwrap_or_else(default_pool_size),
        timeout: Duration::from_secs(env_u64(TIMEOUT_ENV).unwrap_or(DEFAULT_TIMEOUT_SECS).max(1)),
        max_memory_bytes: env_u64(MAX_MEMORY_ENV)
            .unwrap_or(DEFAULT_MAX_MEMORY_MB)
            .max(64)
            .saturating_mul(1024 * 1024),
        queue_timeout: Duration::from_secs(
            env_u64(QUEUE_TIMEOUT_ENV).unwrap_or(DEFAULT_QUEUE_TIMEOUT_SECS),
        ),
        max_request_bytes: (env_u64(MAX_REQUEST_ENV).unwrap_or(DEFAULT_MAX_REQUEST_MB) as usize)
            .saturating_mul(1024 * 1024),
        max_response_bytes: (env_u64(MAX_RESPONSE_ENV).unwrap_or(DEFAULT_MAX_RESPONSE_MB) as usize)
            .saturating_mul(1024 * 1024),
    })
}

/// Environment variables a helper process keeps: the parsers' own limits.
pub(crate) fn forwarded_env() -> impl Iterator<Item = (String, String)> {
    std::env::vars().filter(|(k, _)| k.starts_with("PARSER_") || k.starts_with("YAML_MAX_"))
}
