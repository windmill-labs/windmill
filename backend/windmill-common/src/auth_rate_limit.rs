//! Per-address limits on the unauthenticated endpoints that start or complete a sign-in other
//! than the password login itself, which `login_rate_limit` covers.
//!
//! Keyed on the enforced client address (`client_ip::client_ip_of`), the one token IP allowlists
//! use: a Cloudflare `CF-Connecting-IP` is never believed here, since a caller who can set it
//! could name a new address on every request and never reach a limit.
//!
//! Counts are per server, in memory (`PerMinuteCounter`): N servers admit N times a limit. The
//! one limit that must hold across servers, a password reset mail per account, is kept in the
//! database by its handler instead.

use std::net::IpAddr;
use std::sync::LazyLock;

use axum::extract::Request;
use axum::http::{header::RETRY_AFTER, HeaderValue, StatusCode};
use axum::middleware::Next;
use axum::response::Response;

use crate::error::{Error, Result};
use crate::per_minute_counter::PerMinuteCounter;
use crate::worker::CLOUD_HOSTED;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum AuthLimit {
    /// `POST /auth/request_password_reset`
    PasswordResetRequest,
    /// `POST /auth/reset_password`: a guess at a secret token.
    TokenRedeem,
    /// OAuth and SAML sign-in starts and callbacks.
    Sso,
}

struct Config {
    env: &'static str,
    default: u32,
    /// Active on self-hosted only when its variable is set: a large office behind one address
    /// signs in through these at a rate no default fits.
    cloud_only_by_default: bool,
}

impl AuthLimit {
    fn config(self) -> Config {
        match self {
            AuthLimit::PasswordResetRequest => Config {
                env: "AUTH_RATE_LIMIT_PASSWORD_RESET_PER_IP",
                default: 5,
                cloud_only_by_default: false,
            },
            AuthLimit::TokenRedeem => Config {
                env: "AUTH_RATE_LIMIT_TOKEN_REDEEM_PER_IP",
                default: 20,
                cloud_only_by_default: false,
            },
            AuthLimit::Sso => Config {
                env: "AUTH_RATE_LIMIT_SSO_PER_IP",
                default: 120,
                cloud_only_by_default: true,
            },
        }
    }

    fn name(self) -> &'static str {
        match self {
            AuthLimit::PasswordResetRequest => "password_reset_request",
            AuthLimit::TokenRedeem => "token_redeem",
            AuthLimit::Sso => "sso",
        }
    }
}

/// Requests a minute per address, `None` when the limit is off (`0` turns one off).
fn limit_of(limit: AuthLimit) -> Option<u32> {
    let config = limit.config();
    let explicit = std::env::var(config.env)
        .ok()
        .and_then(|v| v.trim().parse::<u32>().ok());
    let value = match explicit {
        Some(v) => v,
        None if config.cloud_only_by_default && !*CLOUD_HOSTED => return None,
        None => config.default,
    };
    (value > 0).then_some(value)
}

static LIMITS: LazyLock<[(AuthLimit, Option<u32>); 3]> = LazyLock::new(|| {
    [
        AuthLimit::PasswordResetRequest,
        AuthLimit::TokenRedeem,
        AuthLimit::Sso,
    ]
    .map(|l| (l, limit_of(l)))
});

static COUNTER: LazyLock<PerMinuteCounter<(AuthLimit, IpAddr)>> =
    LazyLock::new(PerMinuteCounter::new);

pub fn too_many_requests() -> Error {
    Error::Generic(
        StatusCode::TOO_MANY_REQUESTS,
        "Too many requests. Please try again later.".to_string(),
    )
}

/// Counts one request from `client_ip` against `limit`, refusing with 429 once it is reached
/// this minute. A request with no known address (no TCP peer, as in some tests) is not counted.
pub fn check(limit: AuthLimit, client_ip: Option<IpAddr>) -> Result<()> {
    let Some(max) = LIMITS
        .iter()
        .find(|(l, _)| *l == limit)
        .and_then(|(_, m)| *m)
    else {
        return Ok(());
    };
    let Some(ip) = client_ip else {
        return Ok(());
    };
    if COUNTER.try_increment((limit, ip), max) {
        Ok(())
    } else {
        tracing::warn!(
            limit = limit.name(),
            client_ip = %ip,
            "auth rate limit reached"
        );
        Err(too_many_requests())
    }
}

/// Middleware for the OAuth and SAML routers: limits the sign-in starts and callbacks, which
/// live in the enterprise handlers, by their path within the router.
pub async fn sso_layer(req: Request, next: Next) -> Response {
    let path = req.uri().path();
    let is_sign_in =
        path.starts_with("/login/") || path.starts_with("/login_callback/") || path == "/acs";
    if is_sign_in {
        let ip = crate::client_ip::client_ip_of(req.extensions(), req.headers());
        if let Err(e) = check(AuthLimit::Sso, ip) {
            return with_retry_after(axum::response::IntoResponse::into_response(e));
        }
    }
    with_retry_after(next.run(req).await)
}

/// Middleware adding `Retry-After` to a 429 that has none: what is left of the current
/// wall-clock minute, when the per-minute limits reset. The TOTP lockout on `/auth/login` runs a
/// minute from its first failure instead, so for it this is a lower bound, not the exact wait.
pub async fn retry_after_layer(req: Request, next: Next) -> Response {
    with_retry_after(next.run(req).await)
}

fn with_retry_after(mut res: Response) -> Response {
    if res.status() == StatusCode::TOO_MANY_REQUESTS && !res.headers().contains_key(RETRY_AFTER) {
        let left = 60 - chrono::Utc::now().timestamp().rem_euclid(60);
        res.headers_mut()
            .insert(RETRY_AFTER, HeaderValue::from(left as u64));
    }
    res
}
