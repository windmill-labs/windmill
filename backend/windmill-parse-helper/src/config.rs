//! Limits of the parser processes, each read once from its environment variable.

use std::sync::OnceLock;
use std::time::Duration;

pub const POOL_SIZE_ENV: &str = "PARSE_HELPER_POOL_SIZE";
pub const TIMEOUT_ENV: &str = "PARSE_HELPER_TIMEOUT_SECS";
pub const MAX_MEMORY_ENV: &str = "PARSE_HELPER_MAX_MEMORY_MB";
pub const QUEUE_TIMEOUT_ENV: &str = "PARSE_HELPER_QUEUE_TIMEOUT_SECS";
pub const MAX_REQUEST_ENV: &str = "PARSE_HELPER_MAX_REQUEST_MB";
pub const MAX_RESPONSE_ENV: &str = "PARSE_HELPER_MAX_RESPONSE_MB";
pub const MAX_EXPRESSION_ENV: &str = "PARSE_HELPER_MAX_EXPRESSION_MB";
pub const IDLE_TIMEOUT_ENV: &str = "PARSE_HELPER_IDLE_TIMEOUT_SECS";

/// The slowest parse among ~16k hub scripts and repository fixtures took 10 ms (a 340 KB
/// script); sources are capped at 8 MiB, about 25 times that, before parsing.
const DEFAULT_TIMEOUT_SECS: u64 = 5;
/// Parsing those scripts peaked under 20 MiB above the helper's idle size.
const DEFAULT_MAX_MEMORY_MB: u64 = 1024;
const DEFAULT_QUEUE_TIMEOUT_SECS: u64 = 60;
/// Sources are refused over 8 MiB before parsing; a request carries one plus its options.
const DEFAULT_MAX_REQUEST_MB: u64 = 16;
const DEFAULT_MAX_RESPONSE_MB: u64 = 64;
/// An expression's values (step results, flow inputs) and its result travel in one request and
/// one answer each, so they are sized as the step results flows pass around, past the 128 MiB
/// the expression engine itself may hold.
const DEFAULT_MAX_EXPRESSION_MB: u64 = 256;
/// Helpers idle for this long are stopped, all but one, which keeps a parse after a quiet spell
/// from waiting for a process to start.
const DEFAULT_IDLE_TIMEOUT_SECS: u64 = 300;

#[derive(Debug, Clone)]
pub struct Config {
    /// Most helper processes alive at once; 0 parses in the calling process.
    pub pool_size: usize,
    pub timeout: Duration,
    pub max_memory_bytes: u64,
    pub queue_timeout: Duration,
    pub max_request_bytes: usize,
    pub max_response_bytes: usize,
    /// Each of an operation registered by the binary (an expression), its values, and its
    /// result, in place of the two limits above.
    pub max_expression_bytes: usize,
    pub idle_timeout: Duration,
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
        max_expression_bytes: (env_u64(MAX_EXPRESSION_ENV)
            .unwrap_or(DEFAULT_MAX_EXPRESSION_MB) as usize)
            .saturating_mul(1024 * 1024),
        idle_timeout: Duration::from_secs(
            env_u64(IDLE_TIMEOUT_ENV)
                .unwrap_or(DEFAULT_IDLE_TIMEOUT_SECS)
                .max(1),
        ),
    })
}

/// Prefixes of the environment variables a helper process keeps: the parsers' own limits and
/// these. A limit a parser reads that is missing here is raised on the server but not where the
/// parse runs.
const FORWARDED_PREFIXES: &[&str] = &["PARSER_", "YAML_MAX_", "PARSE_HELPER_", "SQL_PARSER_"];

pub(crate) fn forwarded_env() -> impl Iterator<Item = (String, String)> {
    std::env::vars().filter(|(k, _)| FORWARDED_PREFIXES.iter().any(|p| k.starts_with(p)))
}
