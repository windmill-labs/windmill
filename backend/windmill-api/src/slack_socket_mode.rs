//! Slack Socket Mode: an instance that Slack cannot reach opens a websocket to Slack instead, with
//! the app's app-level token (`xapp-…`), and Slack delivers over it what it would otherwise POST to
//! the app's request URLs (interactivity, events and slash commands).
//!
//! Each delivery is turned back into the request Slack would have sent, signed with the app's
//! signing secret, and handed to the same handler that serves that request URL. The handlers'
//! checks (signature, team and app binding, the HMAC on approval buttons) therefore apply
//! unchanged: there is no second, trusted way in. An app with no signing secret is not connected.
//!
//! Every server process holds one connection per app; Slack sends each delivery down one of an
//! app's open connections (at most 10), so no leader is needed.

use std::{
    collections::{HashMap, HashSet},
    time::Duration,
};

use axum::Extension;
use bytes::Bytes;
use futures::{SinkExt, StreamExt};
use hmac::{Hmac, Mac};
use http::{HeaderMap, HeaderValue};
use serde::Deserialize;
use serde_json::{json, Value};
use sha2::Sha256;
use tokio::{sync::mpsc, task::JoinHandle};
use tokio_tungstenite::tungstenite::Message;
use windmill_common::{
    error::{to_anyhow, Error},
    slack_binding::slack_api_url,
    DB,
};

use crate::HTTP_CLIENT;

/// How often the set of apps to connect is read again, so a token set or removed in the settings
/// takes effect without a restart.
const REFRESH_INTERVAL: Duration = Duration::from_secs(30);
/// Slack pings an open connection every few seconds; this long without any frame means it is gone.
const READ_TIMEOUT: Duration = Duration::from_secs(120);
const MAX_BACKOFF: Duration = Duration::from_secs(60);

/// An app to keep connected: its app-level token and the signing secret its requests are
/// checked against.
#[derive(Clone, PartialEq, Eq, Hash)]
struct App {
    app_token: String,
    signing_secret: String,
    /// `instance` or `workspace`, the telemetry key of its connections.
    scope: &'static str,
}

pub fn start(db: DB, mut killpill_rx: tokio::sync::broadcast::Receiver<()>) {
    tokio::spawn(async move {
        let mut running: HashMap<App, JoinHandle<()>> = HashMap::new();
        let mut warned: HashSet<String> = HashSet::new();
        let mut warned_unlicensed = false;
        loop {
            match configured_apps(&db, &mut warned).await {
                Ok(mut apps) => {
                    // Read on every refresh, so a lapsed license closes the connections and a
                    // license added later opens them, without a restart.
                    if licensed() {
                        warned_unlicensed = false;
                    } else if !apps.is_empty() {
                        if !warned_unlicensed {
                            tracing::warn!(
                                "Slack Socket Mode requires Windmill Enterprise Edition: the Slack \
                                 apps with an app-level token are not connected"
                            );
                            warned_unlicensed = true;
                        }
                        apps.clear();
                    }
                    running.retain(|app, handle| {
                        let keep = apps.contains(app);
                        if !keep {
                            handle.abort();
                            tracing::info!("Slack Socket Mode: closing connection of removed app");
                        }
                        keep
                    });
                    for app in apps {
                        if !running.contains_key(&app) {
                            let handle = tokio::spawn(keep_connected(db.clone(), app.clone()));
                            running.insert(app, handle);
                        }
                    }
                }
                Err(e) => tracing::error!("Slack Socket Mode: could not read the apps: {e:#}"),
            }
            tokio::select! {
                _ = killpill_rx.recv() => {
                    running.values().for_each(|h| h.abort());
                    return;
                }
                _ = tokio::time::sleep(REFRESH_INTERVAL) => {}
            }
        }
    });
}

/// Socket Mode is an Enterprise Edition feature: an EE build whose license verified. The `cfg` is
/// load-bearing, since a build without `enterprise` holds `LICENSE_KEY_VALID` at `true`.
fn licensed() -> bool {
    #[cfg(feature = "enterprise")]
    {
        windmill_common::ee_oss::LICENSE_KEY_VALID.load(std::sync::atomic::Ordering::Relaxed)
    }
    #[cfg(not(feature = "enterprise"))]
    {
        false
    }
}

/// The apps with an app-level token: the instance's Slack app, from its OAuth setting, and each
/// workspace's own Slack app. An app set on several workspaces is connected once.
async fn configured_apps(db: &DB, warned: &mut HashSet<String>) -> anyhow::Result<HashSet<App>> {
    let mut apps = HashSet::new();
    let mut add = |app_token: String, secret: Option<String>, scope, whose: &str| match secret {
        Some(signing_secret) => {
            apps.insert(App { app_token, signing_secret, scope });
        }
        None => {
            if warned.insert(app_token) {
                tracing::warn!(
                    "Slack Socket Mode: {whose} has an app-level token but no signing secret, so \
                     it is not connected. Set the app's signing secret."
                );
            }
        }
    };

    let instance = sqlx::query!(
        "SELECT value->'slack'->>'app_token' AS app_token,
                COALESCE(value->'slack'->>'signing_secret', '') <> '' AS \"secret_saved!\"
         FROM global_settings WHERE name = 'oauths'"
    )
    .fetch_optional(db)
    .await?;
    if let Some(token) = instance
        .as_ref()
        .and_then(|i| i.app_token.clone())
        .filter(|t| !t.is_empty())
    {
        // Signed with the secret the handlers verify against, which the server reloads from the
        // setting a little after it is saved: until then the app waits, without a warning.
        let secret = crate::slack_agents::instance_signing_secrets()
            .into_iter()
            .next();
        if secret.is_some() || !instance.is_some_and(|i| i.secret_saved) {
            add(token, secret, "instance", "the instance Slack app");
        }
    }

    let workspace_apps = sqlx::query!(
        "SELECT workspace_id, slack_app_token AS \"slack_app_token!\", slack_signing_secret
         FROM workspace_settings
         WHERE slack_app_token IS NOT NULL AND slack_oauth_client_id IS NOT NULL"
    )
    .fetch_all(db)
    .await?;
    for w in workspace_apps {
        // Only the workspace's own secret, never the `SLACK_SIGNING_SECRET` fallback the HTTP path
        // accepts: that one is the instance app's, so signing with it would pass any app a
        // workspace admin connects off as the instance app.
        add(
            w.slack_app_token,
            w.slack_signing_secret.filter(|s| !s.is_empty()),
            "workspace",
            &format!("the Slack app of workspace {}", w.workspace_id),
        );
    }
    Ok(apps)
}

async fn keep_connected(db: DB, app: App) {
    let mut backoff = Duration::from_secs(1);
    loop {
        match connect_once(&db, &app, &mut backoff).await {
            Ok(()) => {}
            Err(e) => {
                tracing::error!(
                    "Slack Socket Mode: connection failed, retrying in {}s: {e:#}",
                    backoff.as_secs()
                );
            }
        }
        tokio::time::sleep(backoff).await;
        backoff = (backoff * 2).min(MAX_BACKOFF);
    }
}

#[derive(Deserialize)]
struct OpenResponse {
    ok: bool,
    url: Option<String>,
    error: Option<String>,
}

#[derive(Deserialize)]
struct Envelope {
    r#type: String,
    envelope_id: Option<String>,
    payload: Option<Value>,
    reason: Option<String>,
}

/// One connection, until Slack asks to reconnect (`Ok`) or it fails. `backoff` restarts from 1s
/// once Slack greets the connection, so only consecutive failed attempts lengthen the wait.
async fn connect_once(db: &DB, app: &App, backoff: &mut Duration) -> anyhow::Result<()> {
    let open: OpenResponse = HTTP_CLIENT
        .post(slack_api_url("apps.connections.open"))
        .bearer_auth(&app.app_token)
        .send()
        .await?
        .json()
        .await?;
    let url = match open {
        OpenResponse { ok: true, url: Some(url), .. } => url,
        OpenResponse { error, .. } => anyhow::bail!(
            "apps.connections.open: {}",
            error.unwrap_or_else(|| "no url".to_string())
        ),
    };

    // Slack's websocket URL is its own, never user input, so there is no address to pin.
    let (ws, _) =
        windmill_trigger_websocket::proxy::connect_async_with_proxy(url.as_str(), &[]).await?;
    let (mut write, mut read) = ws.split();
    let (ack_tx, mut ack_rx) = mpsc::channel::<String>(64);

    loop {
        tokio::select! {
            Some(ack) = ack_rx.recv() => {
                write.send(Message::Text(ack)).await?;
            }
            msg = tokio::time::timeout(READ_TIMEOUT, read.next()) => {
                let msg = match msg {
                    Err(_) => anyhow::bail!("no frame from Slack in {}s", READ_TIMEOUT.as_secs()),
                    Ok(None) => anyhow::bail!("connection closed by Slack"),
                    Ok(Some(msg)) => msg?,
                };
                let text = match msg {
                    Message::Text(text) => text,
                    Message::Close(_) => anyhow::bail!("connection closed by Slack"),
                    _ => continue,
                };
                let envelope: Envelope = match serde_json::from_str(&text) {
                    Ok(e) => e,
                    Err(e) => {
                        tracing::warn!("Slack Socket Mode: unreadable message: {e}");
                        continue;
                    }
                };
                match envelope.r#type.as_str() {
                    "hello" => {
                        tracing::info!("Slack Socket Mode: connected");
                        *backoff = Duration::from_secs(1);
                        windmill_common::feature_usage::log_feature_usage(
                            "slack_socket_mode",
                            "connected",
                            app.scope,
                        );
                    }
                    "disconnect" => {
                        tracing::info!(
                            "Slack Socket Mode: Slack asked to reconnect ({})",
                            envelope.reason.as_deref().unwrap_or("no reason")
                        );
                        return Ok(());
                    }
                    kind @ ("interactive" | "events_api" | "slash_commands") => {
                        let (Some(envelope_id), Some(payload)) =
                            (envelope.envelope_id, envelope.payload)
                        else {
                            continue;
                        };
                        windmill_common::feature_usage::log_feature_usage(
                            "slack_socket_mode",
                            "delivery",
                            kind,
                        );
                        let (db, secret, kind, ack_tx) =
                            (db.clone(), app.signing_secret.clone(), kind.to_string(), ack_tx.clone());
                        tokio::spawn(async move {
                            let Some(response) = dispatch(&db, &secret, &kind, payload).await
                            else {
                                return;
                            };
                            let mut ack = json!({ "envelope_id": envelope_id });
                            if let Some(response) = response {
                                ack["payload"] = response;
                            }
                            let _ = ack_tx.send(ack.to_string()).await;
                        });
                    }
                    other => tracing::debug!("Slack Socket Mode: ignoring message type {other}"),
                }
            }
        }
    }
}

/// Serves one delivery with the handler of the request URL Slack would have POSTed it to, and
/// returns what to send back with its acknowledgement, or `None` to send none. A failed delivery
/// must stay unacknowledged, as the HTTP handler's error status would leave it: Slack then
/// retries an event, and shows an interaction (a modal submission included) as failed.
async fn dispatch(db: &DB, secret: &str, kind: &str, payload: Value) -> Option<Option<Value>> {
    let result = match kind {
        // Slack posts interactivity form-encoded, the JSON in its `payload` field.
        "interactive" => {
            let body = form_encode(&[("payload".to_string(), payload.to_string())]);
            let headers = signed_headers(secret, &body);
            crate::slack_approvals::slack_app_callback_handler(
                None,
                crate::auth::OptTokened { token: None },
                Extension(db.clone()),
                headers,
                Bytes::from(body),
            )
            .await
            .map(|_| None)
        }
        "events_api" => {
            let body = payload.to_string();
            events(db, secret, body).await.map(|_| None)
        }
        // Slack posts slash commands form-encoded, one field per payload key.
        "slash_commands" => {
            let fields = payload
                .as_object()
                .map(|o| {
                    o.iter()
                        .filter_map(|(k, v)| v.as_str().map(|v| (k.clone(), v.to_string())))
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default();
            let body = form_encode(&fields);
            // Slack never retries a command: its error is the reply, as over HTTP.
            return Some(Some(
                json!({ "text": command(db, secret, body).await.unwrap_or_else(|e| e.to_string()) }),
            ));
        }
        _ => Ok(None),
    };
    match result {
        Ok(response) => Some(response),
        Err(e) => {
            tracing::warn!("Slack Socket Mode: {kind} delivery failed: {e}");
            None
        }
    }
}

#[cfg(feature = "private")]
async fn events(db: &DB, secret: &str, body: String) -> Result<(), Error> {
    let sig = sign(secret, &body);
    crate::oauth2_ee::slack_events(sig, Extension(db.clone()), Bytes::from(body))
        .await
        .map(|_| ())
}

#[cfg(not(feature = "private"))]
async fn events(_db: &DB, _secret: &str, _body: String) -> Result<(), Error> {
    Err(Error::BadRequest(
        "Slack events require Windmill Enterprise Edition".to_string(),
    ))
}

#[cfg(feature = "private")]
async fn command(db: &DB, secret: &str, body: String) -> Result<String, Error> {
    let sig = sign(secret, &body);
    crate::oauth2_ee::slack_command(sig, Extension(db.clone()), Bytes::from(body)).await
}

#[cfg(not(feature = "private"))]
async fn command(_db: &DB, _secret: &str, _body: String) -> Result<String, Error> {
    Err(Error::BadRequest(
        "Slack commands require Windmill Enterprise Edition".to_string(),
    ))
}

fn form_encode(fields: &[(String, String)]) -> String {
    serde_urlencoded::to_string(fields).unwrap_or_default()
}

/// Slack's request signature (`v0=` HMAC-SHA256 of `v0:{timestamp}:{body}`), as of now.
fn signature(secret: &str, body: &str) -> Result<(String, String), Error> {
    let ts = chrono::Utc::now().timestamp().to_string();
    let mut mac = Hmac::<Sha256>::new_from_slice(secret.as_bytes()).map_err(to_anyhow)?;
    mac.update(format!("v0:{ts}:{body}").as_bytes());
    Ok((
        format!("v0={}", hex::encode(mac.finalize().into_bytes())),
        ts,
    ))
}

fn signed_headers(secret: &str, body: &str) -> HeaderMap {
    let mut headers = HeaderMap::new();
    if let Ok((sig, ts)) = signature(secret, body) {
        if let (Ok(sig), Ok(ts)) = (HeaderValue::from_str(&sig), HeaderValue::from_str(&ts)) {
            headers.insert("X-Slack-Signature", sig);
            headers.insert("X-Slack-Request-Timestamp", ts);
        }
    }
    headers
}

#[cfg(feature = "private")]
fn sign(secret: &str, body: &str) -> crate::oauth2_ee::SlackSig {
    let (sig, ts) = signature(secret, body).unwrap_or_default();
    crate::oauth2_ee::SlackSig::new(sig, ts)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn signature_verifies_with_slacks_verifier() {
        let body = form_encode(&[(
            "payload".to_string(),
            r#"{"type":"block_actions"}"#.to_string(),
        )]);
        let (sig, ts) = signature("shh", &body).unwrap();
        assert!(windmill_oauth::SlackVerifier::new("shh")
            .unwrap()
            .verify(&ts, &body, &sig)
            .is_ok());
        assert!(windmill_oauth::SlackVerifier::new("other")
            .unwrap()
            .verify(&ts, &body, &sig)
            .is_err());
    }
}
