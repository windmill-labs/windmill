/*
 * Author: Ruben Fiszel
 * Copyright: Windmill Labs, Inc 2022
 * This file and its contents are licensed under the AGPLv3 License.
 * Please see the included NOTICE for copyright information and
 * LICENSE-AGPL for a copy of the license.
 */

use crate::s3_log_batching::{record_s3_log, S3ProxyRequest};
use ::tracing::{field, Span};
use axum::extract::Request;
use axum::middleware::Next;
use axum::response::Response as AxumResponse;
use hyper::Response;
use tower_http::trace::{MakeSpan, OnFailure, OnResponse};
use uuid::Uuid;
use windmill_common::log_context::{with_log_context, LogContext};

/// Routes that take a credential as a path segment, each given as the segments that precede it
/// (`*` matches any one). A route that takes a secret in its path belongs here, or the secret is
/// written to the request logs.
const SECRET_PATH_SEGMENTS: &[&[&str]] = &[
    &["scripts_u", "tokened_raw", "*"],
    &["jobs_u", "resume", "*", "*"],
    &["jobs_u", "cancel", "*", "*"],
    &["jobs_u", "get_flow", "*", "*"],
    &["apps_u", "public_app"],
    &["apps_u", "guest_entry"],
    &["apps_u", "embed_token"],
    &["auth", "login_link"],
    &["remote_deploy", "proxy"],
];

fn is_secret_query_key(key: &str) -> bool {
    let key = key.to_ascii_lowercase();
    key == "code"
        || [
            "token",
            "secret",
            "password",
            "signature",
            "api_key",
            "apikey",
        ]
        .iter()
        .any(|s| key.contains(s))
}

/// A request URI as logs record it: with the credentials it may carry masked.
pub(crate) struct RedactedUri<'a>(pub &'a axum::http::Uri);

impl std::fmt::Display for RedactedUri<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let mut segments: Vec<&str> = self.0.path().split('/').collect();
        for i in 0..segments.len() {
            for prefix in SECRET_PATH_SEGMENTS {
                let secret = i + prefix.len();
                if secret < segments.len()
                    && prefix
                        .iter()
                        .zip(&segments[i..])
                        .all(|(p, s)| *p == "*" || p == s)
                {
                    segments[secret] = "***";
                }
            }
        }
        f.write_str(&segments.join("/"))?;
        if let Some(query) = self.0.query() {
            f.write_str("?")?;
            for (i, pair) in query.split('&').enumerate() {
                if i > 0 {
                    f.write_str("&")?;
                }
                match pair.split_once('=') {
                    Some((key, _)) if is_secret_query_key(key) => write!(f, "{key}=***")?,
                    _ => f.write_str(pair)?,
                }
            }
        }
        Ok(())
    }
}

lazy_static::lazy_static! {
    static ref LOG_REQUESTS: bool = std::env::var("LOG_REQUESTS")
    .ok()
    .and_then(|x| x.parse::<bool>().ok())
    .unwrap_or(true);
}

#[derive(Clone)]
pub struct MyOnResponse {}

impl<B> OnResponse<B> for MyOnResponse {
    fn on_response(
        self,
        response: &Response<B>,
        latency: std::time::Duration,
        _span: &tracing::Span,
    ) {
        if *LOG_REQUESTS {
            if let Some(s3req) = response.extensions().get::<S3ProxyRequest>() {
                let status = response.status().as_u16();
                if response.status().is_success() || response.status().is_redirection() {
                    record_s3_log(&s3req.uri, &s3req.method, status, latency.as_millis());
                    return;
                }
                // 4xx/5xx errors are rare and shouldn't be batched
            }

            let latency = latency.as_millis();
            let status = response.status().as_u16();
            if response.status().is_success() || response.status().is_redirection() {
                tracing::info!(latency = latency, status = status, "response")
            } else if status == 404 || status == 410 || status == 409 {
                // A refused turn is as expected as a miss: the flow chat takes the turn that
                // refused it and sends its message after it.
                tracing::warn!(latency = latency, status = status, "response")
            } else {
                tracing::error!(latency = latency, status = status, "response")
            }
        }
    }
}

#[derive(Clone)]
pub struct MyOnFailure {}

impl<B> OnFailure<B> for MyOnFailure {
    fn on_failure(&mut self, _b: B, latency: std::time::Duration, _span: &tracing::Span) {
        tracing::error!(latency = latency.as_millis(), "response failure")
    }
}

lazy_static::lazy_static! {
    static ref TRACING_HEADER: String = std::env::var("TRACING_HEADER")
    .ok().unwrap_or_else(|| "x-tracing-id".to_string());
}
#[derive(Clone)]
pub struct MyMakeSpan {}

impl<B> MakeSpan<B> for MyMakeSpan {
    fn make_span(&mut self, request: &hyper::Request<B>) -> Span {
        let tracing_id = request
            .headers()
            .get(TRACING_HEADER.as_str())
            .and_then(|x| x.to_str().map(|x| x.to_string()).ok())
            .unwrap_or(Uuid::new_v4().to_string());
        // ERROR level, not INFO: a span is only recorded by a layer whose filter
        // enables it, so under RUST_LOG=error/warn an INFO span is dropped and the
        // 4xx/5xx `response` events in `MyOnResponse` print with no uri, method or
        // traceId.
        tracing::error_span!(
            "request",
            method = %request.method(),
            uri = %RedactedUri(request.uri()),
            username = field::Empty,
            workspace_id = field::Empty,
            traceId = tracing_id,
            email = field::Empty,
        )
    }
}

/// Axum middleware that seeds a per-request `LogContext` with method/uri/
/// traceId and wraps the downstream chain in a task-local scope. Auth and
/// workspace-resolution code later mutate this context (via
/// `update_log_context`) as email/username/workspace_id become known.
///
/// Registered at the top of the router layer stack in `windmill-api/src/lib.rs`
/// so every route — and critically, the `MyOnResponse::on_response` callback
/// that TraceLayer invokes on the way out — runs inside the scope and thus
/// flows through to exported OTEL LogRecords via the EE LogContextBridge.
pub async fn log_context_middleware(request: Request, next: Next) -> AxumResponse {
    let trace_id = request
        .headers()
        .get(TRACING_HEADER.as_str())
        .and_then(|x| x.to_str().ok())
        .map(|s| s.to_string());

    let ctx = LogContext {
        method: Some(request.method().to_string()),
        uri: Some(RedactedUri(request.uri()).to_string()),
        trace_id,
        ..Default::default()
    };

    with_log_context(ctx, next.run(request)).await
}

#[cfg(test)]
mod tests {
    use super::RedactedUri;

    fn redacted(uri: &str) -> String {
        RedactedUri(&uri.parse().unwrap()).to_string()
    }

    #[test]
    fn redacted_uri_masks_credentials() {
        for (uri, expected) in [
            (
                "/api/scripts_u/tokened_raw/ws/abc123/u/admin/foo.ts",
                "/api/scripts_u/tokened_raw/ws/***/u/admin/foo.ts",
            ),
            (
                "/api/w/ws/jobs_u/resume/0191/42/deadbeef?approver=bob",
                "/api/w/ws/jobs_u/resume/0191/42/***?approver=bob",
            ),
            (
                "/api/w/ws/jobs_u/get_flow/0191/42/deadbeef",
                "/api/w/ws/jobs_u/get_flow/0191/42/***",
            ),
            ("/api/w/ws/apps_u/public_app/s3cr3t", "/api/w/ws/apps_u/public_app/***"),
            ("/api/auth/login_link/tok", "/api/auth/login_link/***"),
            (
                "/api/w/dev/remote_deploy/proxy/key/flows/get/f/a?x=1",
                "/api/w/dev/remote_deploy/proxy/***/flows/get/f/a?x=1",
            ),
            (
                "/api/w/ws/jobs/run_wait_result/p/f/a?token=abc&x=1&view_token=v",
                "/api/w/ws/jobs/run_wait_result/p/f/a?token=***&x=1&view_token=***",
            ),
            ("/api/w/ws/flows/list?x=1", "/api/w/ws/flows/list?x=1"),
            ("/api/w/ws/jobs_u/resume", "/api/w/ws/jobs_u/resume"),
        ] {
            assert_eq!(redacted(uri), expected, "{uri}");
        }
    }
}
