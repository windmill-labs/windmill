//! The address a request comes from. Forwarding headers are believed only when the TCP peer is a
//! trusted proxy. Then either `CLIENT_IP_HEADER` names the one header the edge in front writes
//! authoritatively, or `X-Forwarded-For` is read from the right, stopping at the first hop that is
//! not itself a trusted proxy. Everything left of that hop was written by the client and is
//! ignored. `X-Real-IP` is never read implicitly: proxies that do not set it pass the client's own
//! through.
//!
//! **Accepted risk, by design.** With `TRUSTED_PROXIES` unset, loopback and the private ranges are
//! trusted, where the ingress or reverse proxy of almost every deployment sits, so client
//! addresses, token IP allowlists included, work behind a Helm or compose install with nothing
//! configured. Any host on the private network, a job's container included, can then name its own
//! address, an allowlisted one included. That is the trade-off: a leaked IP-restricted token stays
//! restricted for an outsider, whose requests come through the ingress, not for an insider who can
//! run a job or reach the network. It is decided, not overlooked: the server warns at startup, the
//! Client IP settings page and the token dialog point to `TRUSTED_PROXIES`, which closes it when
//! it names the actual proxies rather than `private`, and audit entries keep the peer and the raw
//! header (`request_origin.rs`) so a named address is told apart. See `docs/auth-surface.md`. A finding is a change that widens it: a public range trusted
//! by default, forwarding headers believed from a peer outside the trusted list, or Cloudflare
//! reaching the enforced view.
//!
//! Two views of one request, which differ only by Cloudflare:
//! - **enforced** (`ClientIp`, `client_ip_of`): token IP allowlists. Never trusts Cloudflare.
//! - **attributed** (`attributed_client_ip`): audit entries and the login rate limit. Trusts
//!   Cloudflare with `TRUST_CLOUDFLARE`.

use std::collections::HashMap;
use std::net::{IpAddr, SocketAddr};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, Instant};

use arc_swap::ArcSwap;
use axum::extract::{ConnectInfo, FromRequestParts};
use axum::http::{request::Parts, Extensions, HeaderMap, HeaderName};
pub use ipnet::IpNet;
use serde::Serialize;

const LOOPBACK: &[&str] = &["127.0.0.0/8", "::1/128"];
const PRIVATE: &[&str] = &["10.0.0.0/8", "172.16.0.0/12", "192.168.0.0/16", "fc00::/7"];
/// https://www.cloudflare.com/ips-v4 and /ips-v6. Public ranges: trusted only with
/// `TRUST_CLOUDFLARE`.
const CLOUDFLARE: &[&str] = &[
    "173.245.48.0/20",
    "103.21.244.0/22",
    "103.22.200.0/22",
    "103.31.4.0/22",
    "141.101.64.0/18",
    "108.162.192.0/18",
    "190.93.240.0/20",
    "188.114.96.0/20",
    "197.234.240.0/22",
    "198.41.128.0/17",
    "162.158.0.0/15",
    "104.16.0.0/13",
    "104.24.0.0/14",
    "172.64.0.0/13",
    "131.0.72.0/22",
    "2400:cb00::/32",
    "2606:4700::/32",
    "2803:f800::/32",
    "2405:b500::/32",
    "2405:8100::/32",
    "2a06:98c0::/29",
    "2c0f:f248::/32",
];

const HOST_REFRESH: Duration = Duration::from_secs(15);

pub struct ClientIpConfig {
    trusted: Vec<IpNet>,
    /// Hostnames in `TRUSTED_PROXIES` (a compose service such as `caddy`), re-resolved every
    /// `HOST_REFRESH` because a recreated container changes address. A name that does not
    /// resolve trusts nothing.
    hosts: Vec<String>,
    resolved: ArcSwap<Vec<(String, Vec<IpAddr>)>>,
    header: Option<HeaderName>,
    cloudflare: bool,
}

static CLOUDFLARE_NETS: LazyLock<Vec<IpNet>> = LazyLock::new(|| nets(CLOUDFLARE).collect());

impl ClientIpConfig {
    fn new(trusted_proxies: &str, cloudflare: bool, header: Option<HeaderName>) -> Self {
        let (mut trusted, hosts) = parse_trusted_proxies(trusted_proxies);
        if cloudflare {
            trusted.extend(nets(CLOUDFLARE));
        }
        Self { trusted, hosts, resolved: ArcSwap::from_pointee(vec![]), header, cloudflare }
    }

    /// The client behind a Cloudflare edge is the one `CF-Connecting-IP` names, and its
    /// `X-Forwarded-For` is not walked further: any Cloudflare customer's Worker sends from these
    /// ranges with headers of its own choosing. Cloudflare overwrites `CF-Connecting-IP` only on
    /// requests to a Cloudflare zone, and a Worker calling the origin directly sets it itself, so
    /// it is good for attribution only.
    fn behind_cloudflare(&self, hop: IpAddr, headers: &HeaderMap) -> Option<IpAddr> {
        if !self.cloudflare || !CLOUDFLARE_NETS.iter().any(|n| n.contains(&hop)) {
            return None;
        }
        let mut values = headers.get_all("cf-connecting-ip").iter();
        Some(match (values.next(), values.next()) {
            (Some(v), None) => parse_addr(v.as_bytes()).unwrap_or(hop),
            _ => hop,
        })
    }

    fn is_trusted(&self, ip: IpAddr) -> bool {
        self.trusted.iter().any(|n| n.contains(&ip))
            || (!self.hosts.is_empty() && self.resolved.load().iter().any(|(_, a)| a.contains(&ip)))
    }
}

pub struct ClientIpSettings {
    enforced: ClientIpConfig,
    /// `None` when it is the enforced view.
    attributed: Option<ClientIpConfig>,
    trusted_proxies_set: bool,
}

impl ClientIpSettings {
    fn new(trusted_proxies: Option<&str>, cloudflare: bool, header: Option<HeaderName>) -> Self {
        // The accepted risk the module doc describes: never a public range here, and an explicit
        // list always replaces this default rather than adding to it.
        let list = match trusted_proxies {
            Some(v) => v.to_string(),
            None => [LOOPBACK, PRIVATE].concat().join(","),
        };
        // Cloudflare never reaches the enforced view: a Worker sending to an origin outside a
        // Cloudflare zone comes from the same ranges and may set CF-Connecting-IP itself, so only
        // the origin's own proof of the zone (e.g. authenticated origin pulls) could vouch for it.
        let enforced = ClientIpConfig::new(&list, false, header.clone());
        let attributed = cloudflare.then(|| ClientIpConfig::new(&list, true, header));
        Self {
            enforced,
            attributed,
            trusted_proxies_set: trusted_proxies.is_some(),
        }
    }

    pub fn enforced(&self) -> &ClientIpConfig {
        &self.enforced
    }

    pub fn attributed(&self) -> &ClientIpConfig {
        self.attributed.as_ref().unwrap_or(&self.enforced)
    }
}

/// `TRUSTED_PROXIES`: comma-separated IPs, CIDRs, hostnames and `private` (loopback plus the
/// private ranges); set but empty, or `none`, trusts no proxy.
/// `TRUST_CLOUDFLARE=true`: also trust Cloudflare's published ranges.
/// `CLIENT_IP_HEADER`: a header such as `CloudFront-Viewer-Address`, `CF-Connecting-IP` or
/// `X-Real-IP` that the trusted edge overwrites on every request, read instead of
/// `X-Forwarded-For`.
pub static CLIENT_IP_SETTINGS: LazyLock<ClientIpSettings> = LazyLock::new(|| {
    let header = std::env::var("CLIENT_IP_HEADER")
        .ok()
        .filter(|v| !v.trim().is_empty())
        .and_then(|v| match HeaderName::try_from(v.trim()) {
            Ok(h) => Some(h),
            Err(_) => {
                tracing::error!("CLIENT_IP_HEADER: {v:?} is not a header name, ignoring it");
                None
            }
        });
    let cloudflare = std::env::var("TRUST_CLOUDFLARE")
        .is_ok_and(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "true" | "1" | "yes"));
    ClientIpSettings::new(
        std::env::var("TRUSTED_PROXIES").ok().as_deref(),
        cloudflare,
        header,
    )
});

fn nets(list: &'static [&'static str]) -> impl Iterator<Item = IpNet> {
    list.iter()
        .map(|s| s.parse().expect("valid built-in network"))
}

fn is_hostname(s: &str) -> bool {
    s.len() <= 253
        && s.split('.').all(|l| {
            !l.is_empty()
                && l.len() <= 63
                && !l.starts_with('-')
                && l.chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
        })
}

fn parse_trusted_proxies(v: &str) -> (Vec<IpNet>, Vec<String>) {
    let (mut trusted, mut hosts) = (vec![], vec![]);
    if v.trim().eq_ignore_ascii_case("none") {
        return (trusted, hosts);
    }
    for s in v.split(',').map(str::trim).filter(|s| !s.is_empty()) {
        if s.eq_ignore_ascii_case("private") {
            trusted.extend(nets(LOOPBACK).chain(nets(PRIVATE)));
        } else if let Some(net) = s
            .parse::<IpNet>()
            .ok()
            .or_else(|| s.parse::<IpAddr>().ok().map(IpNet::from))
        {
            trusted.push(net);
        } else if is_hostname(s) {
            hosts.push(s.to_ascii_lowercase());
        } else {
            tracing::error!("TRUSTED_PROXIES: ignoring invalid entry {s:?}");
        }
    }
    (trusted, hosts)
}

async fn resolve_hosts(cfg: &ClientIpConfig) {
    let mut resolved = Vec::with_capacity(cfg.hosts.len());
    for host in &cfg.hosts {
        let addrs = match tokio::net::lookup_host((host.as_str(), 0)).await {
            Ok(a) => {
                let mut a: Vec<IpAddr> = a.map(|a| canonical(a.ip())).collect();
                a.sort();
                a.dedup();
                a
            }
            Err(_) => vec![],
        };
        let before = cfg
            .resolved
            .load()
            .iter()
            .find(|(h, _)| h == host)
            .map(|(_, a)| a.clone());
        if before.as_ref() != Some(&addrs) {
            if addrs.is_empty() {
                tracing::warn!(
                    "TRUSTED_PROXIES: {host} does not resolve; no proxy is trusted under that name"
                );
            } else {
                tracing::info!("TRUSTED_PROXIES: {host} resolves to {addrs:?}");
            }
        }
        resolved.push((host.clone(), addrs));
    }
    cfg.resolved.store(Arc::new(resolved));
}

/// Logs what the server trusts and, for hostnames in `TRUSTED_PROXIES`, resolves them before
/// the server accepts requests, then keeps them resolved until `killpill`.
pub async fn init(mut killpill: tokio::sync::broadcast::Receiver<()>) {
    if LOCAL_JOBS_ONLY.load(std::sync::atomic::Ordering::Relaxed) {
        tracing::info!("Client IP: this process serves only its own jobs, no caller is a proxy");
        return;
    }
    let s = &*CLIENT_IP_SETTINGS;
    let describe = |c: &ClientIpConfig| {
        let mut parts: Vec<String> = c
            .trusted
            .iter()
            .filter(|n| !c.cloudflare || !nets(CLOUDFLARE).any(|cf| cf == **n))
            .map(|n| n.to_string())
            .collect();
        parts.extend(c.hosts.iter().cloned());
        if c.cloudflare {
            parts.push("Cloudflare".to_string());
        }
        if parts.is_empty() {
            "no proxy".to_string()
        } else {
            parts.join(", ")
        }
    };
    match &s.attributed {
        None => tracing::info!("Client IP: trusting {} as proxies", describe(&s.enforced)),
        Some(a) => tracing::info!(
            "Client IP: trusting {} as proxies for audit entries and login rate limits, {} for \
             token IP allowlists",
            describe(a),
            describe(&s.enforced)
        ),
    }
    if !s.trusted_proxies_set {
        tracing::warn!(
            "Client IP: TRUSTED_PROXIES is unset, so any host on the private network, a Windmill \
             job included, can name its own client address, which token IP allowlists then \
             accept. Set TRUSTED_PROXIES to your reverse proxies' addresses to trust only them."
        );
    }
    let configs: Vec<&'static ClientIpConfig> = [Some(&s.enforced), s.attributed.as_ref()]
        .into_iter()
        .flatten()
        .filter(|c| !c.hosts.is_empty())
        .collect();
    if configs.is_empty() {
        return;
    }
    for c in &configs {
        resolve_hosts(c).await;
    }
    tokio::spawn(async move {
        loop {
            tokio::select! {
                _ = killpill.recv() => return,
                _ = tokio::time::sleep(HOST_REFRESH) => {
                    for c in &configs {
                        resolve_hosts(c).await;
                    }
                }
            }
        }
    });
}

/// The client address of a request as token IP allowlists see it: `None` when the server was not
/// given the connection's peer (a router served without connect info, as in tests or internal
/// dispatch).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ClientIp(pub Option<IpAddr>);

impl<S: Send + Sync> FromRequestParts<S> for ClientIp {
    type Rejection = std::convert::Infallible;

    async fn from_request_parts(parts: &mut Parts, _state: &S) -> Result<Self, Self::Rejection> {
        Ok(ClientIp(client_ip_of_parts(parts)))
    }
}

/// The client address as audit entries and the login rate limit see it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AttributedClientIp(pub Option<IpAddr>);

impl<S: Send + Sync> FromRequestParts<S> for AttributedClientIp {
    type Rejection = std::convert::Infallible;

    async fn from_request_parts(parts: &mut Parts, _state: &S) -> Result<Self, Self::Rejection> {
        Ok(AttributedClientIp(
            peer_of(&parts.extensions).map(|p| attributed_client_ip(p, &parts.headers)),
        ))
    }
}

fn peer_of(extensions: &Extensions) -> Option<IpAddr> {
    extensions
        .get::<ConnectInfo<SocketAddr>>()
        .map(|c| c.0.ip())
}

pub fn client_ip_of_parts(parts: &Parts) -> Option<IpAddr> {
    client_ip_of(&parts.extensions, &parts.headers)
}

/// The same, for a handler holding the whole `Request` rather than its parts.
pub fn client_ip_of(extensions: &Extensions, headers: &HeaderMap) -> Option<IpAddr> {
    let peer = peer_of(extensions)?;
    Some(resolve_client_ip(
        peer,
        headers,
        CLIENT_IP_SETTINGS.enforced(),
    ))
}

pub fn attributed_client_ip(peer: IpAddr, headers: &HeaderMap) -> IpAddr {
    resolve_client_ip(peer, headers, CLIENT_IP_SETTINGS.attributed())
}

/// An IPv4 client of a dual-stack listener arrives as `::ffff:a.b.c.d`; compare it as IPv4 so
/// IPv4 networks match it.
pub fn canonical(ip: IpAddr) -> IpAddr {
    match ip {
        IpAddr::V6(v6) => v6.to_ipv4_mapped().map(IpAddr::V4).unwrap_or(ip),
        v4 => v4,
    }
}

/// An address as proxies write it: bare, `ip:port` or `[v6]:port`.
fn parse_addr(bytes: &[u8]) -> Option<IpAddr> {
    let s = std::str::from_utf8(bytes).ok()?.trim();
    s.parse::<IpAddr>()
        .ok()
        .or_else(|| s.parse::<SocketAddr>().ok().map(|a| a.ip()))
        .map(canonical)
}

/// `CloudFront-Viewer-Address` always ends in the source port, after an unbracketed IPv6
/// address. Read generically, `2001:db8::1:4430` is itself a valid address, so each source port
/// would name a different client.
fn parse_addr_then_port(bytes: &[u8]) -> Option<IpAddr> {
    let s = std::str::from_utf8(bytes).ok()?.trim();
    let (ip, port) = s.rsplit_once(':')?;
    port.parse::<u16>().ok()?;
    let ip = ip
        .strip_prefix('[')
        .and_then(|i| i.strip_suffix(']'))
        .unwrap_or(ip);
    ip.parse::<IpAddr>().ok().map(canonical)
}

/// Set in a process whose API only its own jobs call: a worker, listening on loopback by default.
/// No caller there is a proxy, and loopback's trust would let a job name any address, an
/// allowlisted one included.
static LOCAL_JOBS_ONLY: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub fn serve_local_jobs_only() {
    LOCAL_JOBS_ONLY.store(true, std::sync::atomic::Ordering::Relaxed);
}

pub fn resolve_client_ip(peer: IpAddr, headers: &HeaderMap, cfg: &ClientIpConfig) -> IpAddr {
    let peer = canonical(peer);
    if LOCAL_JOBS_ONLY.load(std::sync::atomic::Ordering::Relaxed) || !cfg.is_trusted(peer) {
        return peer;
    }
    if let Some(name) = &cfg.header {
        let mut values = headers.get_all(name).iter();
        return match (values.next(), values.next()) {
            (Some(v), None) if name.as_str() == "cloudfront-viewer-address" => {
                parse_addr_then_port(v.as_bytes()).unwrap_or(peer)
            }
            (Some(v), None) => parse_addr(v.as_bytes()).unwrap_or(peer),
            _ => peer,
        };
    }
    if let Some(client) = cfg.behind_cloudflare(peer, headers) {
        return client;
    }
    // Split on raw bytes: a field that is not valid UTF-8 must stay in the list as a hop we cannot
    // read, not vanish and let the fields around it shift into its place.
    let hops: Vec<&[u8]> = headers
        .get_all("x-forwarded-for")
        .iter()
        .flat_map(|v| v.as_bytes().split(|b| *b == b','))
        .collect();
    let mut client = peer;
    for hop in hops.iter().rev() {
        // A hop we cannot read ends what can be believed: the last trusted address stands.
        let Some(ip) = parse_addr(hop) else {
            return client;
        };
        client = ip;
        if let Some(client) = cfg.behind_cloudflare(ip, headers) {
            return client;
        }
        if !cfg.is_trusted(ip) {
            return ip;
        }
    }
    client
}

/// The forwarding header a request carries, as written (`CLIENT_IP_HEADER` when set, else every
/// `X-Forwarded-For` field), whether or not its peer is trusted.
pub fn forwarding_header(headers: &HeaderMap) -> Option<String> {
    let name = CLIENT_IP_SETTINGS
        .enforced
        .header
        .clone()
        .unwrap_or(HeaderName::from_static("x-forwarded-for"));
    let values: Vec<String> = headers
        .get_all(&name)
        .iter()
        .map(|v| String::from_utf8_lossy(v.as_bytes()).trim().to_string())
        .collect();
    (!values.is_empty()).then(|| values.join(", "))
}

const WARN_EVERY: Duration = Duration::from_secs(3600);
const MAX_FORWARDERS: usize = 64;
const MAX_WARNINGS_PER_HOUR: usize = 20;

struct Seen {
    last_seen: chrono::DateTime<chrono::Utc>,
    last_warned: Option<Instant>,
    requests: u64,
}

#[derive(Default)]
struct Forwarders {
    seen: HashMap<IpAddr, Seen>,
    warnings: Vec<Instant>,
}

static FORWARDERS: LazyLock<Mutex<Forwarders>> = LazyLock::new(Default::default);

/// Remembers a peer that sent a forwarding header the enforced view does not believe, and warns
/// once an hour per peer when the attributed view does not believe it either: client addresses
/// are then recorded as that proxy's.
pub fn note_forwarder(peer: IpAddr, headers: &HeaderMap) {
    let peer = canonical(peer);
    let s = &*CLIENT_IP_SETTINGS;
    let forwarded = match &s.enforced.header {
        Some(h) => headers.contains_key(h),
        None => headers.contains_key("x-forwarded-for"),
    };
    if !forwarded || s.enforced.is_trusted(peer) {
        return;
    }
    let untrusted = !s.attributed().is_trusted(peer);
    // Every request through a default-trusted ingress lands here: one that finds the map busy
    // skips its bookkeeping rather than wait.
    let mut f = match FORWARDERS.try_lock() {
        Ok(f) => f,
        Err(std::sync::TryLockError::Poisoned(e)) => e.into_inner(),
        Err(std::sync::TryLockError::WouldBlock) => return,
    };
    if !f.seen.contains_key(&peer) && f.seen.len() >= MAX_FORWARDERS {
        if let Some(oldest) = f
            .seen
            .iter()
            .min_by_key(|(_, v)| v.last_seen)
            .map(|(k, _)| *k)
        {
            f.seen.remove(&oldest);
        }
    }
    let now = Instant::now();
    let entry = f.seen.entry(peer).or_insert(Seen {
        last_seen: chrono::Utc::now(),
        last_warned: None,
        requests: 0,
    });
    entry.last_seen = chrono::Utc::now();
    entry.requests += 1;
    if !untrusted || entry.last_warned.is_some_and(|w| now - w < WARN_EVERY) {
        return;
    }
    entry.last_warned = Some(now);
    f.warnings.retain(|w| now - *w < WARN_EVERY);
    if f.warnings.len() >= MAX_WARNINGS_PER_HOUR {
        return;
    }
    f.warnings.push(now);
    tracing::warn!(
        "Requests arrive with forwarding headers from {peer}, which is not in TRUSTED_PROXIES: \
         client IPs are recorded as {peer}. If it is your reverse proxy or load balancer, add it \
         to TRUSTED_PROXIES (or set TRUST_CLOUDFLARE=true behind Cloudflare). If it is not, a \
         client is sending forwarding headers of its own, which are ignored."
    );
}

#[derive(Serialize)]
pub struct TrustView {
    pub networks: Vec<String>,
    pub hosts: Vec<TrustedHost>,
    pub cloudflare: bool,
}

#[derive(Serialize)]
pub struct TrustedHost {
    pub name: String,
    pub addresses: Vec<String>,
}

#[derive(Serialize)]
pub struct ForwarderSeen {
    pub peer: String,
    /// The audit entries and login rate limit believe its forwarding headers; token IP
    /// allowlists do not.
    pub attributed_only: bool,
    pub last_seen: chrono::DateTime<chrono::Utc>,
    pub requests: u64,
}

/// What the server believes about the request asking and the proxies it has seen.
#[derive(Serialize)]
pub struct ClientIpDiagnostics {
    pub peer: Option<String>,
    pub forwarding_header: Option<String>,
    pub client_ip: Option<String>,
    pub enforced_client_ip: Option<String>,
    pub trusted_proxies_set: bool,
    pub client_ip_header: Option<String>,
    pub enforced: TrustView,
    pub attributed: Option<TrustView>,
    /// On this server process only, most recent first.
    pub forwarders: Vec<ForwarderSeen>,
}

fn trust_view(c: &ClientIpConfig, cloudflare: bool) -> TrustView {
    TrustView {
        networks: c
            .trusted
            .iter()
            .filter(|n| !cloudflare || !nets(CLOUDFLARE).any(|cf| cf == **n))
            .map(|n| n.to_string())
            .collect(),
        hosts: c
            .hosts
            .iter()
            .map(|h| TrustedHost {
                name: h.clone(),
                addresses: c
                    .resolved
                    .load()
                    .iter()
                    .find(|(n, _)| n == h)
                    .map(|(_, a)| a.iter().map(|a| a.to_string()).collect())
                    .unwrap_or_default(),
            })
            .collect(),
        cloudflare,
    }
}

pub fn diagnose(extensions: &Extensions, headers: &HeaderMap) -> ClientIpDiagnostics {
    let s = &*CLIENT_IP_SETTINGS;
    let peer = peer_of(extensions).map(canonical);
    let s_ip = |c: &ClientIpConfig| peer.map(|p| resolve_client_ip(p, headers, c).to_string());
    let mut forwarders: Vec<ForwarderSeen> = {
        let f = FORWARDERS.lock().unwrap_or_else(|e| e.into_inner());
        f.seen
            .iter()
            .filter(|(p, _)| !s.enforced.is_trusted(**p))
            .map(|(p, v)| ForwarderSeen {
                peer: p.to_string(),
                attributed_only: s.attributed().is_trusted(*p),
                last_seen: v.last_seen,
                requests: v.requests,
            })
            .collect()
    };
    forwarders.sort_by(|a, b| b.last_seen.cmp(&a.last_seen));
    ClientIpDiagnostics {
        peer: peer.map(|p| p.to_string()),
        forwarding_header: forwarding_header(headers),
        client_ip: s_ip(s.attributed()),
        enforced_client_ip: s_ip(&s.enforced),
        trusted_proxies_set: s.trusted_proxies_set,
        client_ip_header: s.enforced.header.as_ref().map(|h| h.to_string()),
        enforced: trust_view(&s.enforced, s.enforced.cloudflare),
        attributed: s
            .attributed
            .as_ref()
            .map(|a| trust_view(a, a.cloudflare)),
        forwarders,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::HeaderValue;

    fn headers(pairs: &[(&'static str, &[u8])]) -> HeaderMap {
        let mut h = HeaderMap::new();
        for (k, v) in pairs {
            h.append(*k, HeaderValue::from_bytes(v).unwrap());
        }
        h
    }

    fn ip(s: &str) -> IpAddr {
        s.parse().unwrap()
    }

    fn cfg(trusted: &str, header: Option<&'static str>) -> ClientIpConfig {
        ClientIpConfig::new(trusted, false, header.map(HeaderName::from_static))
    }

    /// `TRUSTED_PROXIES` unset on a self-hosted instance.
    fn unset(cloudflare: bool) -> ClientIpSettings {
        ClientIpSettings::new(None, cloudflare, None)
    }

    fn defaults() -> ClientIpConfig {
        cfg("private", None)
    }

    #[test]
    fn default_trusts_loopback_and_private_proxies() {
        let s = unset(false);
        let h = headers(&[("x-forwarded-for", b"5.5.5.5")]);
        for peer in ["10.0.0.1", "172.18.0.4", "192.168.1.2", "127.0.0.1", "fd00::1"] {
            assert_eq!(resolve_client_ip(ip(peer), &h, s.enforced()), ip("5.5.5.5"));
        }
        assert_eq!(resolve_client_ip(ip("100.64.0.1"), &h, s.enforced()), ip("100.64.0.1"));
    }

    #[test]
    fn public_peer_is_the_client() {
        let s = unset(false);
        let h = headers(&[("x-forwarded-for", b"10.0.0.9")]);
        for c in [s.attributed(), s.enforced()] {
            assert_eq!(resolve_client_ip(ip("1.2.3.4"), &h, c), ip("1.2.3.4"));
        }
        let c = cfg("10.0.0.0/8", Some("cf-connecting-ip"));
        let h = headers(&[("cf-connecting-ip", b"5.5.5.5")]);
        assert_eq!(resolve_client_ip(ip("1.2.3.4"), &h, &c), ip("1.2.3.4"));
    }

    #[test]
    fn prepended_addresses_are_not_believed() {
        let s = unset(false);
        // Straight from the client: the peer.
        let h = headers(&[("x-forwarded-for", b"1.2.3.4, 5.5.5.5")]);
        assert_eq!(
            resolve_client_ip(ip("5.5.5.5"), &h, s.attributed()),
            ip("5.5.5.5")
        );
        // Through a trusted proxy, which appended the real address: that address.
        assert_eq!(
            resolve_client_ip(ip("10.0.0.1"), &h, s.attributed()),
            ip("5.5.5.5")
        );
    }

    #[test]
    fn cloudflare_in_front_of_a_private_load_balancer() {
        let h = headers(&[
            ("x-forwarded-for", b"6.6.6.6, 5.5.5.5, 162.158.1.1"),
            ("cf-connecting-ip", b"5.5.5.5"),
        ]);
        let s = unset(false);
        assert_eq!(
            resolve_client_ip(ip("10.0.0.1"), &h, s.attributed()),
            ip("162.158.1.1")
        );
        for s in [unset(true), ClientIpSettings::new(Some("10.0.0.0/8"), true, None)] {
            assert_eq!(
                resolve_client_ip(ip("10.0.0.1"), &h, s.attributed()),
                ip("5.5.5.5")
            );
            // Cloudflare straight to the server.
            assert_eq!(
                resolve_client_ip(ip("162.158.1.1"), &h, s.attributed()),
                ip("5.5.5.5")
            );
            // Any Worker can send from these ranges with a CF-Connecting-IP of its choosing: an
            // allowlist sees the edge.
            assert_eq!(
                resolve_client_ip(ip("162.158.1.1"), &h, s.enforced()),
                ip("162.158.1.1")
            );
        }
        // A Worker's subrequest to a Cloudflare zone: it writes X-Forwarded-For, Cloudflare
        // writes CF-Connecting-IP.
        let s = unset(true);
        let h = headers(&[
            ("x-forwarded-for", b"5.5.5.5, 162.158.1.1"),
            ("cf-connecting-ip", b"2a06:98c0:3600::103"),
        ]);
        assert_eq!(
            resolve_client_ip(ip("10.0.0.1"), &h, s.attributed()),
            ip("2a06:98c0:3600::103")
        );
        // Without it, the edge itself.
        let h = headers(&[("x-forwarded-for", b"5.5.5.5, 162.158.1.1")]);
        assert_eq!(
            resolve_client_ip(ip("10.0.0.1"), &h, s.attributed()),
            ip("162.158.1.1")
        );
    }

    #[test]
    fn explicit_trusted_proxies_set_both_views() {
        let h = headers(&[("x-forwarded-for", b"5.5.5.5")]);
        for v in ["none", ""] {
            let s = ClientIpSettings::new(Some(v), false, None);
            for c in [s.attributed(), s.enforced()] {
                assert_eq!(resolve_client_ip(ip("127.0.0.1"), &h, c), ip("127.0.0.1"));
                assert_eq!(resolve_client_ip(ip("10.0.0.1"), &h, c), ip("10.0.0.1"));
            }
        }
        let s = ClientIpSettings::new(Some("10.1.0.0/16"), false, None);
        for c in [s.attributed(), s.enforced()] {
            assert_eq!(resolve_client_ip(ip("10.1.0.1"), &h, c), ip("5.5.5.5"));
            assert_eq!(resolve_client_ip(ip("10.2.0.1"), &h, c), ip("10.2.0.1"));
        }
    }

    #[test]
    fn hostnames_trust_what_they_resolve_to() {
        let c = cfg("caddy, 10.1.0.0/16", None);
        assert_eq!(c.hosts, vec!["caddy".to_string()]);
        let h = headers(&[("x-forwarded-for", b"5.5.5.5")]);
        assert_eq!(
            resolve_client_ip(ip("172.18.0.4"), &h, &c),
            ip("172.18.0.4")
        );
        c.resolved.store(Arc::new(vec![(
            "caddy".to_string(),
            vec![ip("172.18.0.4")],
        )]));
        assert_eq!(resolve_client_ip(ip("172.18.0.4"), &h, &c), ip("5.5.5.5"));
        assert_eq!(
            resolve_client_ip(ip("172.18.0.5"), &h, &c),
            ip("172.18.0.5")
        );
        assert!(cfg("not a host!", None).hosts.is_empty());
    }

    #[test]
    fn forwarded_for_is_read_from_the_right() {
        // A client-written leftmost entry is skipped: the proxy appended the real address.
        let h = headers(&[("x-forwarded-for", b"6.6.6.6, 5.5.5.5, 10.0.0.2")]);
        assert_eq!(
            resolve_client_ip(ip("10.0.0.1"), &h, &defaults()),
            ip("5.5.5.5")
        );
        let h = headers(&[
            ("x-forwarded-for", b"6.6.6.6"),
            ("x-forwarded-for", b"5.5.5.5"),
        ]);
        assert_eq!(
            resolve_client_ip(ip("10.0.0.1"), &h, &defaults()),
            ip("5.5.5.5")
        );
    }

    #[test]
    fn real_ip_is_not_read_implicitly() {
        let h = headers(&[("x-real-ip", b"5.5.5.5")]);
        assert_eq!(
            resolve_client_ip(ip("10.0.0.1"), &h, &defaults()),
            ip("10.0.0.1")
        );
    }

    #[test]
    fn unreadable_hop_stops_at_the_last_trusted_address() {
        let h = headers(&[("x-forwarded-for", b"5.5.5.5, garbage, 10.0.0.2")]);
        assert_eq!(
            resolve_client_ip(ip("10.0.0.1"), &h, &defaults()),
            ip("10.0.0.2")
        );
        // A non-UTF-8 field is a hop too, not a field to drop.
        let h = headers(&[
            ("x-forwarded-for", b"6.6.6.6"),
            ("x-forwarded-for", b"\x80, 10.0.0.2"),
        ]);
        assert_eq!(
            resolve_client_ip(ip("10.0.0.1"), &h, &defaults()),
            ip("10.0.0.2")
        );
    }

    #[test]
    fn a_configured_cdn_range_is_walked_through() {
        let c = cfg("10.0.0.0/8, 130.176.0.0/16", None);
        let h = headers(&[("x-forwarded-for", b"5.5.5.5, 130.176.1.1")]);
        assert_eq!(resolve_client_ip(ip("10.0.0.1"), &h, &c), ip("5.5.5.5"));
        assert_eq!(
            resolve_client_ip(ip("10.0.0.1"), &h, &defaults()),
            ip("130.176.1.1")
        );
    }

    #[test]
    fn configured_header_replaces_forwarded_for() {
        let c = cfg("10.0.0.0/8", Some("cloudfront-viewer-address"));
        let h = headers(&[
            ("x-forwarded-for", b"6.6.6.6"),
            (
                "cloudfront-viewer-address",
                b"2001:0db8:85a3:0000:0000:8a2e:0370:7334:46532",
            ),
        ]);
        assert_eq!(
            resolve_client_ip(ip("10.0.0.1"), &h, &c),
            ip("2001:db8:85a3::8a2e:370:7334")
        );
        let h = headers(&[("cloudfront-viewer-address", b"5.5.5.5:443")]);
        assert_eq!(resolve_client_ip(ip("10.0.0.1"), &h, &c), ip("5.5.5.5"));
        // Compressed IPv6 with a short port also parses as a bare address: the port must go.
        for port in ["4430", "4431"] {
            let v = format!("2001:db8::1:{port}");
            let h = headers(&[("cloudfront-viewer-address", v.as_bytes())]);
            assert_eq!(resolve_client_ip(ip("10.0.0.1"), &h, &c), ip("2001:db8::1"));
        }
        // Absent, repeated or unreadable: the peer, never a guess.
        let h = headers(&[("x-forwarded-for", b"6.6.6.6")]);
        assert_eq!(resolve_client_ip(ip("10.0.0.1"), &h, &c), ip("10.0.0.1"));
        let h = headers(&[
            ("cloudfront-viewer-address", b"5.5.5.5:1"),
            ("cloudfront-viewer-address", b"6.6.6.6:1"),
        ]);
        assert_eq!(resolve_client_ip(ip("10.0.0.1"), &h, &c), ip("10.0.0.1"));
    }

    #[test]
    fn mapped_v4_is_v4() {
        assert_eq!(
            resolve_client_ip(ip("::ffff:1.2.3.4"), &HeaderMap::new(), &defaults()),
            ip("1.2.3.4")
        );
        let h = headers(&[("x-forwarded-for", b"5.5.5.5")]);
        assert_eq!(
            resolve_client_ip(ip("::ffff:10.0.0.1"), &h, &defaults()),
            ip("5.5.5.5")
        );
    }
}
