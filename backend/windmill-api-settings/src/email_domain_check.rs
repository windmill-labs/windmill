//! Superadmin diagnostics for the `email_domain` setting: what stands between an outside sender
//! and the SMTP server email triggers run on.

use std::{net::IpAddr, time::Duration};

use axum::{extract::Path, Extension, Json};
use hickory_resolver::{
    proto::{op::ResponseCode, ProtoErrorKind},
    ResolveError, TokioResolver,
};
use serde::{Deserialize, Serialize};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, BufReader},
    net::TcpStream,
    time::timeout,
};
use uuid::Uuid;
use windmill_api_auth::{require_super_admin, ApiAuthed};
use windmill_common::{
    email_oss::{send_email_plain_text, SMTP_ENABLED},
    error::{Error, JsonResult, Result},
    global_settings::{load_value_from_global_settings, EMAIL_DOMAIN_SETTING},
    inbound_email::{self, ListenerStatus},
    server::{is_smtp_configured, load_smtp_config},
    DB,
};

/// Start of the greeting `smtp_server_ee.rs` sends.
const WINDMILL_GREETING: &str = "220 Windmill SMTP";
const MAX_MX_HOSTS: usize = 3;
const PROBE_TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Serialize, Clone, Copy, Debug, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum CheckStatus {
    Ok,
    /// Works only in some setups, or could not be told from here.
    Warning,
    Error,
}

#[derive(Serialize)]
pub struct CheckStep {
    label: String,
    status: CheckStatus,
    message: String,
}

impl CheckStep {
    fn new(label: impl Into<String>, status: CheckStatus, message: impl Into<String>) -> Self {
        Self { label: label.into(), status, message: message.into() }
    }
}

#[derive(Deserialize)]
pub struct CheckEmailDomain {
    domain: String,
}

pub async fn check_email_domain(
    Extension(db): Extension<DB>,
    authed: ApiAuthed,
    Json(CheckEmailDomain { domain }): Json<CheckEmailDomain>,
) -> JsonResult<Vec<CheckStep>> {
    require_super_admin(&db, &authed).await?;
    let domain = domain.trim().trim_end_matches('.').to_ascii_lowercase();
    if domain.is_empty() {
        return Err(Error::BadRequest("An email domain is required".to_string()));
    }

    let mut steps = vec![listener_step()];
    let resolver = TokioResolver::builder_tokio()
        .map_err(|e| Error::internal_err(format!("Could not read the DNS configuration: {e}")))?
        .build();
    let (mx_step, hosts) = mx_step(&resolver, &domain).await;
    steps.push(mx_step);
    steps.extend(
        futures::future::join_all(hosts.iter().map(|host| port_25_step(&resolver, host))).await,
    );
    Ok(Json(steps))
}

fn listener_step() -> CheckStep {
    let (status, message) = match inbound_email::listener_status() {
        ListenerStatus::Listening => (
            CheckStatus::Ok,
            "Windmill is listening for emails on port 2525.".to_string(),
        ),
        ListenerStatus::NotStarted => (
            CheckStatus::Error,
            "Windmill is not listening for emails yet. It starts once the email domain is saved \
             and the server has restarted, which takes up to a minute."
                .to_string(),
        ),
        ListenerStatus::Failed(e) => (
            CheckStatus::Error,
            format!("Windmill could not listen for emails on port 2525: {e}"),
        ),
    };
    CheckStep::new("SMTP server", status, message)
}

/// Whether the DNS answered that there is no such record. hickory reports a resolver failure
/// (SERVFAIL, REFUSED) as "no records found" too, told apart by the response code only.
fn is_absent(e: &ResolveError) -> bool {
    matches!(
        e.proto().map(|e| e.kind()),
        Some(ProtoErrorKind::NoRecordsFound {
            response_code: ResponseCode::NoError | ResponseCode::NXDomain,
            ..
        })
    )
}

/// The MX step, and the hosts to probe, by preference.
async fn mx_step(resolver: &TokioResolver, domain: &str) -> (CheckStep, Vec<String>) {
    const LABEL: &str = "MX record";
    // The trailing dot keeps the resolver's search domains (Kubernetes sets several) out of it.
    let records = match resolver.mx_lookup(format!("{domain}.")).await {
        Ok(mx) => {
            let mut records = mx
                .iter()
                .map(|mx| {
                    let host = mx.exchange().to_ascii();
                    (mx.preference(), host.trim_end_matches('.').to_string())
                })
                .collect::<Vec<_>>();
            records.sort();
            records
        }
        Err(e) if is_absent(&e) => vec![],
        Err(e) => {
            let message = format!("Could not look up the MX record of {domain}: {e}");
            return (CheckStep::new(LABEL, CheckStatus::Warning, message), vec![]);
        }
    };

    if records.is_empty() {
        // RFC 5321 §5.1: without an MX record, senders deliver to the domain's own address.
        return match resolver.lookup_ip(format!("{domain}.")).await {
            Ok(_) => (
                CheckStep::new(
                    LABEL,
                    CheckStatus::Warning,
                    format!(
                        "{domain} has no MX record. Most senders fall back to the address of \
                         {domain} itself, but adding an MX record is recommended."
                    ),
                ),
                vec![domain.to_string()],
            ),
            Err(_) => (
                CheckStep::new(
                    LABEL,
                    CheckStatus::Error,
                    format!(
                        "{domain} has no MX record. Add one at your DNS provider, pointing to the \
                         host name that exposes port 25. New records can take a while to propagate."
                    ),
                ),
                vec![],
            ),
        };
    }

    let mut hosts: Vec<String> = vec![];
    for (_, host) in records {
        if !host.is_empty() && !hosts.contains(&host) {
            hosts.push(host);
        }
    }
    if hosts.is_empty() {
        let message = format!(
            "The MX record of {domain} is \".\", which declares that it accepts no email. Point it \
             to the host name that exposes port 25."
        );
        return (CheckStep::new(LABEL, CheckStatus::Error, message), hosts);
    }
    let message = format!("{domain} points to {}.", hosts.join(", "));
    (
        CheckStep::new(LABEL, CheckStatus::Ok, message),
        hosts.into_iter().take(MAX_MX_HOSTS).collect(),
    )
}

async fn port_25_step(resolver: &TokioResolver, host: &str) -> CheckStep {
    let label = format!("Port 25 on {host}");
    if host.parse::<IpAddr>().is_ok() {
        return CheckStep::new(
            label,
            CheckStatus::Error,
            "An MX record must point to a host name, not to an IP address. Create an A record for \
             the address and point the MX record to it.",
        );
    }
    let addrs = match resolver.lookup_ip(format!("{host}.")).await {
        Ok(ips) => ips.iter().map(|ip| (ip, 25).into()).collect::<Vec<_>>(),
        Err(e) if is_absent(&e) => {
            let message = format!(
                "{host} does not resolve to an address. Add an A or CNAME record for it at your \
                 DNS provider."
            );
            return CheckStep::new(label, CheckStatus::Error, message);
        }
        Err(e) => {
            let message = format!("Could not look up the address of {host}: {e}");
            return CheckStep::new(label, CheckStatus::Warning, message);
        }
    };
    let (status, message) = match timeout(PROBE_TIMEOUT, TcpStream::connect(&addrs[..])).await {
        Ok(Ok(stream)) => judge_greeting(&read_greeting(stream).await),
        Ok(Err(e)) => cannot_connect(&e.to_string()),
        Err(_) => cannot_connect("timed out"),
    };
    CheckStep::new(label, status, message)
}

/// Empty when the peer closes, resets or stays silent.
async fn read_greeting(stream: TcpStream) -> String {
    let mut line = Vec::new();
    let _ = timeout(
        PROBE_TIMEOUT,
        BufReader::new(stream.take(512)).read_until(b'\n', &mut line),
    )
    .await;
    String::from_utf8_lossy(&line).trim().to_string()
}

/// A failed connection proves nothing: many clouds block outbound port 25, and a server often
/// cannot reach its own public address.
fn cannot_connect(reason: &str) -> (CheckStatus, String) {
    (
        CheckStatus::Warning,
        format!(
            "Could not connect from the Windmill server ({reason}). Either port 25 is not \
             exposed, or this server cannot reach it: many cloud providers block outbound port \
             25. Send a test email to find out."
        ),
    )
}

fn judge_greeting(greeting: &str) -> (CheckStatus, String) {
    if greeting.starts_with(WINDMILL_GREETING) {
        (CheckStatus::Ok, "Windmill answers on port 25.".to_string())
    } else if greeting.is_empty() {
        (
            CheckStatus::Error,
            "Port 25 is open, but nothing answers. Check that it forwards plain TCP to port 2525 \
             of the Windmill server."
                .to_string(),
        )
    } else {
        (
            CheckStatus::Warning,
            format!(
                "Something other than Windmill answers: \"{greeting}\". This only works if it \
                 relays emails to port 2525 of the Windmill server."
            ),
        )
    }
}

#[derive(Serialize)]
pub struct EmailDomainTest {
    id: Uuid,
    address: String,
    /// Whether Windmill sent an email to `address` through the instance SMTP settings.
    sent: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    send_error: Option<String>,
}

pub async fn start_email_domain_test(
    Extension(db): Extension<DB>,
    authed: ApiAuthed,
) -> JsonResult<EmailDomainTest> {
    require_super_admin(&db, &authed).await?;
    let domain = load_value_from_global_settings(&db, EMAIL_DOMAIN_SETTING)
        .await?
        .and_then(|v| v.as_str().map(str::to_string))
        .filter(|d| !d.is_empty())
        .ok_or_else(|| Error::BadRequest("Save an email domain first".to_string()))?;

    // A relay refused now may only retry after the test has expired.
    let listener = listener_step();
    if listener.status != CheckStatus::Ok {
        return Err(Error::BadRequest(listener.message));
    }

    let id = inbound_email::start_test(&db).await?;
    let address = inbound_email::test_address(id, &domain);

    let mut sent = false;
    let mut send_error = None;
    if SMTP_ENABLED && is_smtp_configured(&db).await? {
        if let Some(smtp) = load_smtp_config(&db).await? {
            match send_email_plain_text(
                "Windmill email trigger test",
                "This email checks that Windmill receives emails sent to its email domain.",
                vec![address.clone()],
                smtp,
                Some(Duration::from_secs(20)),
            )
            .await
            {
                Ok(()) => sent = true,
                Err(Error::Anyhow { error, .. }) => send_error = Some(format!("{error:#}")),
                Err(e) => send_error = Some(e.to_string()),
            }
        }
    }
    Ok(Json(EmailDomainTest { id, address, sent, send_error }))
}

pub async fn is_email_domain_test_received(
    Extension(db): Extension<DB>,
    authed: ApiAuthed,
    Path(id): Path<Uuid>,
) -> Result<Json<bool>> {
    require_super_admin(&db, &authed).await?;
    Ok(Json(inbound_email::is_test_received(&db, id).await?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn greeting_tells_windmill_from_a_silent_or_other_server() {
        let status = |greeting| judge_greeting(greeting).0;
        assert_eq!(status("220 Windmill SMTP Receiver"), CheckStatus::Ok);
        assert_eq!(status("220 mx.example.com ESMTP"), CheckStatus::Warning);
        assert_eq!(status(""), CheckStatus::Error);
    }
}
