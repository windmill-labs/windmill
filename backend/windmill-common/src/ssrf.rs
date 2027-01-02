use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};

use crate::error::Error;

pub const ALLOW_PRIVATE_MCP_SERVER_URLS_ENV: &str = "ALLOW_PRIVATE_MCP_SERVER_URLS";

pub const ALLOW_PRIVATE_SAML_METADATA_URLS_ENV: &str = "ALLOW_PRIVATE_SAML_METADATA_URLS";

pub const ALLOW_PRIVATE_GUEST_JWKS_URLS_ENV: &str = "ALLOW_PRIVATE_GUEST_JWKS_URLS";

pub const ALLOW_PRIVATE_WEBHOOK_URLS_ENV: &str = "ALLOW_PRIVATE_WEBHOOK_URLS";

/// Lets every git call reach hosts on a private network, whoever it is made for.
/// Without it, [`private_git_host_allowed`] decides.
pub const ALLOW_LOCAL_GIT_REMOTES_ENV: &str = "ALLOW_LOCAL_GIT_REMOTES";

/// Why a URL failed SSRF validation.
///
/// The distinction matters for callers that gate private endpoints behind a
/// flag (e.g. `ALLOW_PRIVATE_AI_BASE_URLS`): a "set this env var" hint is only
/// actionable for [`SsrfValidationError::Private`]. Surfacing that hint for a
/// malformed URL or bad scheme sends users down the wrong path (see #9171).
#[derive(Debug)]
pub enum SsrfValidationError {
    /// The URL could not be parsed (e.g. missing `http://` scheme).
    InvalidUrl(String),
    /// Scheme is not `http`/`https`.
    DisallowedScheme(String),
    /// The URL uses `http` where `https` is required (guest JWKS). The private-host opt-in
    /// also permits `http`, so, unlike the other scheme errors, this one the flag can fix.
    HttpsRequired,
    /// No host in the URL.
    MissingHost,
    /// DNS resolution failed for the host.
    ResolutionFailed { host: String, source: String },
    /// Host did not resolve to any address.
    NoAddresses(String),
    /// The URL targets (or resolves to) a private/internal address. `resolved`
    /// is true when the host was a DNS name that resolved to a private IP.
    Private { resolved: bool },
    /// The host is (or resolves to) an instance metadata address, which no setting admits.
    InstanceMetadata,
}

impl std::fmt::Display for SsrfValidationError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            SsrfValidationError::InvalidUrl(e) => write!(f, "Invalid URL: {e}"),
            SsrfValidationError::DisallowedScheme(s) => write!(
                f,
                "URL scheme '{s}' is not allowed, only http and https are permitted"
            ),
            SsrfValidationError::HttpsRequired => {
                write!(f, "URL must use https")
            }
            SsrfValidationError::MissingHost => write!(f, "URL must have a host"),
            SsrfValidationError::ResolutionFailed { host, source } => {
                write!(f, "Failed to resolve host '{host}': {source}")
            }
            SsrfValidationError::NoAddresses(host) => {
                write!(f, "Host '{host}' did not resolve to any addresses")
            }
            SsrfValidationError::Private { resolved: false } => {
                write!(f, "URL targets a private/internal IP address")
            }
            SsrfValidationError::Private { resolved: true } => {
                write!(f, "URL resolves to a private/internal IP address")
            }
            SsrfValidationError::InstanceMetadata => {
                write!(f, "it is an instance metadata address")
            }
        }
    }
}

// Enables `?` from `validate_url_for_ssrf` in functions returning
// `anyhow::Result` (e.g. the EE SAML metadata loader).
impl std::error::Error for SsrfValidationError {}

/// A URL that passed SSRF validation, carrying the exact addresses its host
/// resolved to so the eventual connect targets the SAME address that was
/// checked.
///
/// Validation resolves the host once and verifies every address is public; it
/// then hands those addresses back instead of discarding them. Callers pin them
/// onto their client — [`apply_dns_pinning`](ValidatedTarget::apply_dns_pinning)
/// for reqwest, or [`pinned_addrs`](ValidatedTarget::pinned_addrs) for a raw TCP
/// connect — so a DNS rebinder cannot answer a public IP at check-time and an
/// internal one (e.g. 169.254.169.254) at connect-time. Without pinning the
/// check and the connect resolve independently and the guard is a TOCTOU no-op.
///
/// `addrs` is empty when the host was an IP literal (there is nothing to rebind)
/// or when an `ALLOW_PRIVATE_*` override skipped resolution entirely; pinning is
/// then a no-op and the caller connects normally.
///
/// Limitation: pinning governs only *direct* connections. When a deployment
/// configures an outbound egress proxy (`HTTP_PROXY`/`HTTPS_PROXY`), the proxy
/// resolves the target host itself and the pin does not reach it — a property of
/// proxy-based egress shared by every app-side SSRF guard, not specific to this
/// one. The public/private pre-check still runs; closing the proxy hop would
/// require the proxy to resolve, which it owns.
#[derive(Debug, Clone)]
pub struct ValidatedTarget {
    /// The URL host, exactly as reqwest keys its DNS override on.
    pub host: String,
    /// Public addresses the host resolved to, to pin at connect time.
    pub addrs: Vec<SocketAddr>,
}

impl ValidatedTarget {
    /// A target with nothing to pin: an IP-literal host (no rebinding possible)
    /// or a host whose SSRF check was skipped by an `ALLOW_PRIVATE_*` override.
    fn unpinned(host: &str) -> Self {
        ValidatedTarget { host: host.to_string(), addrs: Vec::new() }
    }

    /// Pin the validated addresses onto a reqwest client builder so connect-time
    /// resolution cannot diverge from what was checked. No-op when there is
    /// nothing to pin (IP-literal host, or a skipped `ALLOW_PRIVATE_*` check).
    pub fn apply_dns_pinning(&self, builder: reqwest::ClientBuilder) -> reqwest::ClientBuilder {
        if self.addrs.is_empty() {
            builder
        } else {
            builder.resolve_to_addrs(&self.host, &self.addrs)
        }
    }

    /// The validated addresses to connect to, for callers that pin by opening
    /// the socket themselves (e.g. the WebSocket trigger's raw TCP connect)
    /// rather than through reqwest. Empty means "nothing to pin, connect
    /// normally".
    pub fn pinned_addrs(&self) -> &[SocketAddr] {
        &self.addrs
    }
}

impl From<SsrfValidationError> for Error {
    fn from(e: SsrfValidationError) -> Self {
        Error::BadRequest(e.to_string())
    }
}

/// Validates that a URL is safe to fetch server-side (not targeting private/internal networks).
///
/// Checks:
/// 1. Scheme must be http or https
/// 2. Host must be present and not a private/loopback/link-local IP
/// 3. The host is resolved and every address verified public
///
/// Returns the resolved addresses as a [`ValidatedTarget`] so the caller can pin
/// them onto the client that actually connects. Validating here and re-resolving
/// at connect time is a TOCTOU no-op against a DNS rebinder — the check only
/// closes the hole if the connect targets the SAME address this resolved.
pub async fn validate_url_for_ssrf(url: &str) -> Result<ValidatedTarget, SsrfValidationError> {
    let parsed =
        url::Url::parse(url).map_err(|e| SsrfValidationError::InvalidUrl(e.to_string()))?;

    // 1. Scheme check
    match parsed.scheme() {
        "http" | "https" => {}
        scheme => {
            return Err(SsrfValidationError::DisallowedScheme(scheme.to_string()));
        }
    }

    // 2. Host check
    let host = parsed.host_str().ok_or(SsrfValidationError::MissingHost)?;

    // 3. If the host is an IP literal, check it directly. There is nothing to
    // rebind (reqwest connects straight to the literal), so no addresses to pin.
    if let Ok(ip) = host.parse::<IpAddr>() {
        if is_private_ip(&ip) {
            return Err(SsrfValidationError::Private { resolved: false });
        }
        return Ok(ValidatedTarget::unpinned(host));
    }

    // 4. DNS resolution check — resolve the hostname and verify all IPs are public
    let port = parsed.port().unwrap_or(match parsed.scheme() {
        "https" => 443,
        _ => 80,
    });
    let resolve_target = format!("{host}:{port}");
    let addrs: Vec<std::net::SocketAddr> = tokio::net::lookup_host(&resolve_target)
        .await
        .map_err(|e| SsrfValidationError::ResolutionFailed {
            host: host.to_string(),
            source: e.to_string(),
        })?
        .collect();

    if addrs.is_empty() {
        return Err(SsrfValidationError::NoAddresses(host.to_string()));
    }

    for addr in &addrs {
        if is_private_ip(&addr.ip()) {
            return Err(SsrfValidationError::Private { resolved: true });
        }
    }

    Ok(ValidatedTarget { host: host.to_string(), addrs })
}

pub fn allow_private_saml_metadata_urls() -> bool {
    std::env::var(ALLOW_PRIVATE_SAML_METADATA_URLS_ENV)
        .ok()
        .is_some_and(|v| v == "true" || v == "1")
}

fn allow_private_webhook_urls() -> bool {
    std::env::var(ALLOW_PRIVATE_WEBHOOK_URLS_ENV)
        .ok()
        .is_some_and(|v| v == "true" || v == "1")
}

/// Whether the instance opted into git remotes on the local network or disk.
pub fn local_git_remotes_allowed() -> bool {
    allow_local_git_remotes()
}

fn allow_local_git_remotes() -> bool {
    std::env::var(ALLOW_LOCAL_GIT_REMOTES_ENV)
        .ok()
        .is_some_and(|v| v == "true" || v == "1")
}

/// Who a git call is made for, which decides whether it may reach a host on a
/// private network, and whether the GitHub App installation serves it any
/// app-backed repository or only one an admin approved.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GitRemoteCaller {
    /// A workspace admin's request, or Windmill's own work (polling, webhook and
    /// token upkeep, the merge request after a deploy), whose errors only admins read.
    AdminOrSystem,
    /// A request from anyone who is not a workspace admin.
    NonAdmin,
}

/// Whether a git call made for `caller` may reach a host on a private network.
///
/// The refusal is for non-admins, who may not be able to run code (operators)
/// and would read git's error output back as a probe of the server's network.
/// An admin can run code, which reaches those hosts from a worker already. On a
/// cloud instance, where a workspace admin is anyone who signed up, every caller
/// is refused.
pub fn private_git_host_allowed(caller: GitRemoteCaller) -> bool {
    git_host_policy_allows(
        caller,
        allow_local_git_remotes(),
        *crate::worker::CLOUD_HOSTED,
    )
}

fn git_host_policy_allows(caller: GitRemoteCaller, opted_in: bool, cloud_hosted: bool) -> bool {
    opted_in || (caller == GitRemoteCaller::AdminOrSystem && !cloud_hosted)
}

/// Appended to a refusal of a private git host, naming what would let `caller`
/// through. `None` where nothing an instance administrator sets would help.
pub fn private_git_host_hint(caller: GitRemoteCaller) -> Option<String> {
    (caller == GitRemoteCaller::NonAdmin && !*crate::worker::CLOUD_HOSTED).then(|| {
        format!(
            "Only workspace admins can reach a git server on a private network. To allow \
             every user, set the {ALLOW_LOCAL_GIT_REMOTES_ENV}=true environment variable on \
             the Windmill servers"
        )
    })
}

pub async fn validate_saml_metadata_url(url: &str) -> Result<ValidatedTarget, SsrfValidationError> {
    let parsed =
        url::Url::parse(url).map_err(|e| SsrfValidationError::InvalidUrl(e.to_string()))?;

    match parsed.scheme() {
        "http" | "https" => {}
        scheme => return Err(SsrfValidationError::DisallowedScheme(scheme.to_string())),
    }

    let host = parsed.host_str().ok_or(SsrfValidationError::MissingHost)?;

    if allow_private_saml_metadata_urls() {
        return Ok(ValidatedTarget::unpinned(host));
    }

    validate_url_for_ssrf(url).await
}

/// Validate a workspace admin's guest-JWKS URL and return the [`ValidatedTarget`] so
/// the fetch can pin the connect. `https` is required (the JWKS authenticates guest JWTs);
/// `ALLOW_PRIVATE_GUEST_JWKS_URLS` opts a private range AND plaintext `http` in, for dev.
pub async fn validate_guest_jwks_url(url: &str) -> Result<ValidatedTarget, SsrfValidationError> {
    let parsed =
        url::Url::parse(url).map_err(|e| SsrfValidationError::InvalidUrl(e.to_string()))?;

    let allow_private = std::env::var(ALLOW_PRIVATE_GUEST_JWKS_URLS_ENV)
        .ok()
        .is_some_and(|v| v == "true" || v == "1");

    match parsed.scheme() {
        "https" => {}
        // Plaintext HTTP only under the explicit operator opt-in that also allows private
        // hosts (dev/loopback): the JWKS supplies the keys that authenticate guest JWTs, so an
        // on-path attacker who could replace an http response could forge accepted tokens.
        "http" if allow_private => {}
        "http" => return Err(SsrfValidationError::HttpsRequired),
        scheme => return Err(SsrfValidationError::DisallowedScheme(scheme.to_string())),
    }

    let host = parsed.host_str().ok_or(SsrfValidationError::MissingHost)?;

    if allow_private {
        return Ok(ValidatedTarget::unpinned(host));
    }

    validate_url_for_ssrf(url).await
}

/// Check an MCP server URL, allowing the private hosts `ALLOW_PRIVATE_MCP_SERVER_URLS` names
/// (`true`/`1` for all of them, or a [`PrivateHostAllowance`] list).
pub async fn validate_mcp_server_url(url: &str) -> Result<ValidatedTarget, SsrfValidationError> {
    validate_url_for_ssrf_allowing(url, &mcp_server_allowance()).await
}

/// The private hosts `ALLOW_PRIVATE_MCP_SERVER_URLS` names.
pub fn mcp_server_allowance() -> PrivateHostAllowance {
    // Read per call rather than cached, so warn about bad entries once, not on every connect.
    static WARN_INVALID: std::sync::Once = std::sync::Once::new();
    let value = std::env::var(ALLOW_PRIVATE_MCP_SERVER_URLS_ENV).unwrap_or_default();
    let (allowance, invalid) = PrivateHostAllowance::parse(&value);
    if !invalid.is_empty() {
        WARN_INVALID.call_once(|| {
            tracing::warn!(
                "Ignoring {ALLOW_PRIVATE_MCP_SERVER_URLS_ENV} entries {invalid:?}: expected a \
                 host, host:port, IP address or CIDR range"
            )
        });
    }
    allowance
}

/// Save-time check only: the webhook is sent later from another task that resolves
/// the host again, so the returned target cannot be pinned onto that connect.
pub async fn validate_webhook_url(url: &str) -> Result<ValidatedTarget, SsrfValidationError> {
    let parsed =
        url::Url::parse(url).map_err(|e| SsrfValidationError::InvalidUrl(e.to_string()))?;

    match parsed.scheme() {
        "http" | "https" => {}
        scheme => return Err(SsrfValidationError::DisallowedScheme(scheme.to_string())),
    }

    let host = parsed.host_str().ok_or(SsrfValidationError::MissingHost)?;

    if allow_private_webhook_urls() {
        return Ok(ValidatedTarget::unpinned(host));
    }

    validate_url_for_ssrf(url).await
}

/// Validate an MCP-related URL and return the [`ValidatedTarget`] so the caller
/// can pin the connect: the OAuth registration/discovery/token requests carry
/// secrets, so they must target the validated address (see
/// `windmill_mcp::oauth::no_redirect_http_client_pinned`). Callers that only
/// pre-validate (no adjacent connect) can discard the target.
pub async fn validate_mcp_server_url_for_bad_request(
    url: &str,
    label: &str,
) -> Result<ValidatedTarget, Error> {
    validate_mcp_server_url(url).await.map_err(|e| {
        Error::BadRequest(format!(
            "{label} is not allowed: {}",
            mcp_ssrf_error_message(&e)
        ))
    })
}

pub fn mcp_ssrf_error_message(e: &SsrfValidationError) -> String {
    match e {
        SsrfValidationError::Private { .. } => format!(
            "{e}. To use a private/internal MCP server, add its host (host, host:port or \
             CIDR range) to the comma-separated {ALLOW_PRIVATE_MCP_SERVER_URLS_ENV} environment \
             variable, or set it to true to allow every private host"
        ),
        _ => e.to_string(),
    }
}

pub fn saml_ssrf_error_message(e: &SsrfValidationError) -> String {
    match e {
        SsrfValidationError::Private { .. } => format!(
            "{e}. If you need to use private/internal SAML metadata URLs, \
             set the {ALLOW_PRIVATE_SAML_METADATA_URLS_ENV}=true environment variable"
        ),
        _ => e.to_string(),
    }
}

pub fn webhook_ssrf_error_message(e: &SsrfValidationError) -> String {
    match e {
        SsrfValidationError::Private { .. } => format!(
            "{e}. If you need to use private/internal webhook URLs, \
             set the {ALLOW_PRIVATE_WEBHOOK_URLS_ENV}=true environment variable"
        ),
        _ => e.to_string(),
    }
}

/// Which private hosts an `ALLOW_PRIVATE_*` opt-in lets a URL reach.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum PrivateHostAllowance {
    /// Private hosts are refused.
    #[default]
    None,
    /// Every private host is allowed; only the URL's scheme and host are checked (`true` / `1`).
    All,
    /// Only the private hosts these entries name are allowed.
    Hosts(Vec<AllowedPrivateHost>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AllowedPrivateHost {
    /// A host name, trusted whatever it resolves to.
    Name { name: String, port: Option<u16> },
    /// An address or network a URL's host may resolve into.
    Net { net: ipnet::IpNet, port: Option<u16> },
}

impl AllowedPrivateHost {
    fn parse(entry: &str) -> Option<Self> {
        if let Ok(net) = entry.parse::<ipnet::IpNet>() {
            return Some(Self::Net { net: net.trunc(), port: None });
        }
        let unbracketed = entry
            .strip_prefix('[')
            .and_then(|e| e.strip_suffix(']'))
            .unwrap_or(entry);
        if let Ok(ip) = unbracketed.parse::<IpAddr>() {
            return Some(Self::Net { net: ip.into(), port: None });
        }
        if let Ok(addr) = entry.parse::<SocketAddr>() {
            return Some(Self::Net { net: addr.ip().into(), port: Some(addr.port()) });
        }
        let (host, port) = match entry.rsplit_once(':') {
            Some((host, port)) => (host, Some(port.parse::<u16>().ok()?)),
            None => (entry, None),
        };
        // Normalized the way `url::Url` normalizes the host it is compared against. An address
        // reaching here is a loose WHATWG form (`10` is 0.0.0.10, not 10/8) and a `*` is not a
        // wildcard, so both are refused rather than read as something the operator never meant.
        match url::Host::parse(host.trim_end_matches('.')).ok()? {
            url::Host::Domain(name) if !name.is_empty() && !name.contains('*') => {
                Some(Self::Name { name, port })
            }
            _ => None,
        }
    }
}

/// `port` is `None` where the caller cannot see the port, which only an entry without one admits.
fn port_allowed(allowed: Option<u16>, port: Option<u16>) -> bool {
    match (allowed, port) {
        (None, _) => true,
        (Some(a), Some(p)) => a == p,
        (Some(_), None) => false,
    }
}

impl PrivateHostAllowance {
    /// `true`/`1` allows every private host; anything else is a comma-separated list of
    /// `host`, `host:port`, IP address, `ip:port` (`[v6]:port`) or CIDR entries. Also returns
    /// the entries that parse as none of these, which allow nothing.
    pub fn parse(value: &str) -> (Self, Vec<String>) {
        match value.trim() {
            "true" | "1" => return (Self::All, vec![]),
            "" | "false" | "0" => return (Self::None, vec![]),
            _ => {}
        }
        let mut hosts = vec![];
        let mut invalid = vec![];
        for entry in value.split(',').map(str::trim).filter(|e| !e.is_empty()) {
            match AllowedPrivateHost::parse(entry) {
                Some(host) => hosts.push(host),
                None => invalid.push(entry.to_string()),
            }
        }
        let allowance = if hosts.is_empty() {
            Self::None
        } else {
            Self::Hosts(hosts)
        };
        (allowance, invalid)
    }

    pub fn from_env(var: &str) -> Self {
        let Ok(value) = std::env::var(var) else {
            return Self::None;
        };
        let (allowance, invalid) = Self::parse(&value);
        for entry in invalid {
            tracing::warn!(
                "Ignoring {var} entry {entry:?}: expected a host, host:port, IP address or CIDR range"
            );
        }
        allowance
    }

    fn allows_name(&self, name: &str, port: Option<u16>) -> bool {
        let name = name.trim_end_matches('.');
        matches!(self, Self::Hosts(hosts) if hosts.iter().any(|h| matches!(h,
            AllowedPrivateHost::Name { name: n, port: p } if n == name && port_allowed(*p, port))))
    }

    fn allows_ip(&self, ip: &IpAddr, port: Option<u16>) -> bool {
        // Judged by where it is delivered: an allowed v6 range such as an operator's NAT64
        // prefix must not carry a request on to an embedded private v4 like 169.254.169.254.
        let ip = &match ip {
            // The local-use NAT64 prefix places its v4 by a prefix length only the site knows,
            // so the destination cannot be judged and no network entry admits it.
            IpAddr::V6(v6) if v6.segments()[..3] == [0x0064, 0xff9b, 0x0001] => return false,
            // `::1` and `::` sit inside the IPv4-compatible block but are v6's own.
            IpAddr::V6(v6) if !v6.is_loopback() && !v6.is_unspecified() => {
                embedded_ipv4(v6).map_or(*ip, IpAddr::V4)
            }
            IpAddr::V6(_) => *ip,
            IpAddr::V4(_) => *ip,
        };
        matches!(self, Self::Hosts(hosts) if hosts.iter().any(|h| matches!(h,
            AllowedPrivateHost::Net { net, port: p } if net.contains(ip) && port_allowed(*p, port))))
    }

    /// Whether a connection to the host `name` is trusted whatever it resolves to. A `port` of
    /// `None` is one the caller cannot see, which only an entry without a port admits.
    pub fn admits_name(&self, name: &str, port: Option<u16>) -> bool {
        *self == Self::All || self.allows_name(name, port)
    }

    /// Whether a connection may reach the private address `ip`, `port` read as in
    /// [`Self::admits_name`].
    pub fn admits_ip(&self, ip: &IpAddr, port: Option<u16>) -> bool {
        *self == Self::All || self.allows_ip(ip, port)
    }

    /// Whether some entry names the host `name`, whatever port it is held to.
    pub fn names_host(&self, name: &str) -> bool {
        let name = name.trim_end_matches('.');
        matches!(self, Self::Hosts(hosts) if hosts.iter().any(|h| matches!(h,
            AllowedPrivateHost::Name { name: n, .. } if n == name)))
    }
}

/// What a self-hosted instance lets an endpoint a workspace chooses reach when its
/// `ALLOW_PRIVATE_*` setting is unset: RFC 1918, shared address space and unique local ranges.
/// Loopback, the server's own services, is admitted only when listed.
pub const DEFAULT_PRIVATE_NETWORKS: &str =
    "10.0.0.0/8,172.16.0.0/12,192.168.0.0/16,100.64.0.0/10,fc00::/7";

/// The private hosts the setting `env`, whose value is `value`, lets an endpoint a workspace
/// chooses reach: what it lists, [`DEFAULT_PRIVATE_NETWORKS`] when it is unset, and nothing on
/// a cloud-hosted instance, which ignores it.
pub fn workspace_endpoint_allowance(
    env: &str,
    value: Option<&str>,
    cloud_hosted: bool,
) -> PrivateHostAllowance {
    if cloud_hosted {
        if value.is_some_and(|v| !v.trim().is_empty()) {
            tracing::warn!("Ignoring {env}: a cloud-hosted instance reaches public addresses only");
        }
        return PrivateHostAllowance::None;
    }
    let value = value
        .map(str::trim)
        .filter(|v| !v.is_empty())
        .unwrap_or(DEFAULT_PRIVATE_NETWORKS);
    let (allowance, invalid) = PrivateHostAllowance::parse(value);
    for entry in invalid {
        tracing::warn!(
            "Ignoring {env} entry {entry:?}: expected a host, host:port, IP address or CIDR range"
        );
    }
    allowance
}

/// [`validate_url_for_ssrf_allowing`] for an endpoint given as a host and a port (a database or
/// a broker), which also refuses instance metadata addresses whatever `allowance` admits, even
/// behind a name `allowance` trusts.
pub async fn validate_host_allowing(
    host: &str,
    port: u16,
    allowance: &PrivateHostAllowance,
) -> Result<(), SsrfValidationError> {
    let check = |ip: &IpAddr, trusted: bool, resolved: bool| {
        if is_instance_metadata_ip(ip) {
            Err(SsrfValidationError::InstanceMetadata)
        } else if !trusted && is_private_ip(ip) && !allowance.admits_ip(ip, Some(port)) {
            Err(SsrfValidationError::Private { resolved })
        } else {
            Ok(())
        }
    };
    let literal = host
        .strip_prefix('[')
        .and_then(|h| h.strip_suffix(']'))
        .unwrap_or(host);
    if let Ok(ip) = literal.parse::<IpAddr>() {
        return check(&ip, false, false);
    }
    if host.is_empty() {
        return Err(SsrfValidationError::MissingHost);
    }
    let trusted = allowance.admits_name(host, Some(port));
    let addrs: Vec<SocketAddr> = tokio::net::lookup_host((host, port))
        .await
        .map_err(|e| SsrfValidationError::ResolutionFailed {
            host: host.to_string(),
            source: e.to_string(),
        })?
        .collect();
    if addrs.is_empty() {
        return Err(SsrfValidationError::NoAddresses(host.to_string()));
    }
    addrs
        .iter()
        .try_for_each(|addr| check(&addr.ip(), trusted, true))
}

/// [`validate_url_for_ssrf`], except that the URL may also reach the private hosts
/// `allowance` names.
///
/// A host matched by name is trusted whatever it resolves to, so it is left unpinned. Any
/// other host must resolve only to public addresses or ones inside an allowed network, and
/// those addresses are pinned as usual.
pub async fn validate_url_for_ssrf_allowing(
    url: &str,
    allowance: &PrivateHostAllowance,
) -> Result<ValidatedTarget, SsrfValidationError> {
    if *allowance == PrivateHostAllowance::None {
        return validate_url_for_ssrf(url).await;
    }

    let parsed =
        url::Url::parse(url).map_err(|e| SsrfValidationError::InvalidUrl(e.to_string()))?;
    let port = match parsed.scheme() {
        "http" | "https" => parsed.port_or_known_default().unwrap_or(80),
        scheme => return Err(SsrfValidationError::DisallowedScheme(scheme.to_string())),
    };
    let host_str = parsed.host_str().ok_or(SsrfValidationError::MissingHost)?;

    if *allowance == PrivateHostAllowance::All {
        return Ok(ValidatedTarget::unpinned(host_str));
    }

    let ip = match parsed.host().ok_or(SsrfValidationError::MissingHost)? {
        url::Host::Domain(name) => {
            if allowance.allows_name(name, Some(port)) {
                return Ok(ValidatedTarget::unpinned(host_str));
            }
            None
        }
        url::Host::Ipv4(ip) => Some(IpAddr::V4(ip)),
        url::Host::Ipv6(ip) => Some(IpAddr::V6(ip)),
    };

    if let Some(ip) = ip {
        if is_private_ip(&ip) && !allowance.allows_ip(&ip, Some(port)) {
            return Err(SsrfValidationError::Private { resolved: false });
        }
        return Ok(ValidatedTarget::unpinned(host_str));
    }

    let addrs: Vec<SocketAddr> = tokio::net::lookup_host(format!("{host_str}:{port}"))
        .await
        .map_err(|e| SsrfValidationError::ResolutionFailed {
            host: host_str.to_string(),
            source: e.to_string(),
        })?
        .collect();
    if addrs.is_empty() {
        return Err(SsrfValidationError::NoAddresses(host_str.to_string()));
    }
    for addr in &addrs {
        if is_private_ip(&addr.ip()) && !allowance.allows_ip(&addr.ip(), Some(port)) {
            return Err(SsrfValidationError::Private { resolved: true });
        }
    }

    Ok(ValidatedTarget { host: host_str.to_string(), addrs })
}

/// Whether `ip` is loopback, private, link-local, or otherwise not a public
/// internet destination. The one predicate every server-side outbound-URL guard
/// (SSRF checks, git remotes, object storage tests) judges addresses with.
pub fn is_private_ip(ip: &IpAddr) -> bool {
    match ip {
        IpAddr::V4(ipv4) => is_private_ipv4(ipv4),
        IpAddr::V6(ipv6) => is_private_ipv6(ipv6),
    }
}

/// Whether `ip` is where cloud providers serve instance metadata and credentials: link-local
/// (169.254.0.0/16 and fe80::/10, used by AWS, GCP, Azure, ECS and others), 100.100.100.200
/// (Alibaba Cloud) and fd00:ec2::/32 (AWS over IPv6), judged on the address a request is
/// delivered to. Destinations that admit private networks still refuse these.
pub fn is_instance_metadata_ip(ip: &IpAddr) -> bool {
    let v4 = |ip: &Ipv4Addr| ip.is_link_local() || *ip == Ipv4Addr::new(100, 100, 100, 200);
    match ip {
        IpAddr::V4(ip) => v4(ip),
        IpAddr::V6(ip) => {
            let seg = ip.segments();
            (seg[0] & 0xffc0) == 0xfe80
                || (seg[0] == 0xfd00 && seg[1] == 0x0ec2)
                // A site's own NAT64 prefix places its IPv4 where only the site knows.
                || (seg[0] == 0x0064 && seg[1] == 0xff9b && seg[2] == 0x0001)
                || embedded_ipv4(ip).is_some_and(|e| v4(&e))
        }
    }
}

fn is_private_ipv4(ip: &Ipv4Addr) -> bool {
    ip.is_loopback()              // 127.0.0.0/8
        || ip.is_private()        // 10.0.0.0/8, 172.16.0.0/12, 192.168.0.0/16
        || ip.is_link_local()     // 169.254.0.0/16 (AWS IMDS lives here)
        || ip.is_broadcast()      // 255.255.255.255
        || ip.is_multicast()      // 224.0.0.0/4
        // RFC 1122 "this network": the whole /8, not just the unspecified
        // address `is_unspecified()` matches — stacks that map 0.x.y.z onto the
        // local host make `0.0.0.1` a bypass.
        || ip.octets()[0] == 0    // 0.0.0.0/8
        || ip.is_documentation()  // 192.0.2.0/24, 198.51.100.0/24, 203.0.113.0/24
        // CGNAT / shared address space
        || (ip.octets()[0] == 100 && (ip.octets()[1] & 0xC0) == 64) // 100.64.0.0/10
        || (ip.octets()[0] == 192 && ip.octets()[1] == 0 && ip.octets()[2] == 0) // 192.0.0.0/24
        || (ip.octets()[0] == 198 && (ip.octets()[1] & 0xFE) == 18) // 198.18.0.0/15
        || ip.octets()[0] >= 240 // 240.0.0.0/4 (reserved)
}

fn is_private_ipv6(ip: &Ipv6Addr) -> bool {
    let seg = ip.segments();
    ip.is_loopback()           // ::1
        || ip.is_unspecified() // ::
        || ip.is_multicast()   // ff00::/8
        // Unique local addresses (fc00::/7)
        || (seg[0] & 0xfe00) == 0xfc00
        // Link-local (fe80::/10) and deprecated site-local (fec0::/10)
        || (seg[0] & 0xffc0) == 0xfe80
        || (seg[0] & 0xffc0) == 0xfec0
        // NAT64 local-use prefix (64:ff9b:1::/48, RFC 8215): a site's own
        // translator, whose IPv4 placement depends on the prefix length it uses.
        || (seg[0] == 0x0064 && seg[1] == 0xff9b && seg[2] == 0x0001)
        || embedded_ipv4(ip).is_some_and(|v4| is_private_ipv4(&v4))
}

/// The IPv4 address an IPv6 address carries through a transition mechanism,
/// which a dual-stack host or a translator on the path will deliver to. Guards
/// must judge that address too, else e.g. `64:ff9b::a9fe:a9fe` reaches
/// 169.254.169.254 through a NAT64 gateway.
fn embedded_ipv4(ip: &Ipv6Addr) -> Option<Ipv4Addr> {
    let seg = ip.segments();
    let low32 = || {
        Ipv4Addr::new(
            (seg[6] >> 8) as u8,
            seg[6] as u8,
            (seg[7] >> 8) as u8,
            seg[7] as u8,
        )
    };
    match seg {
        // IPv4-mapped ::ffff:0:0/96
        [0, 0, 0, 0, 0, 0xffff, _, _] => Some(low32()),
        // IPv4-translated ::ffff:0:0:0/96 (SIIT)
        [0, 0, 0, 0, 0xffff, 0, _, _] => Some(low32()),
        // IPv4-compatible ::/96 (deprecated, still routed by some stacks)
        [0, 0, 0, 0, 0, 0, _, _] => Some(low32()),
        // NAT64 well-known prefix 64:ff9b::/96
        [0x0064, 0xff9b, 0, 0, 0, 0, _, _] => Some(low32()),
        // 6to4 2002::/16: the site router's IPv4 sits right after the prefix
        [0x2002, hi, lo, ..] => Some(Ipv4Addr::new(
            (hi >> 8) as u8,
            hi as u8,
            (lo >> 8) as u8,
            lo as u8,
        )),
        // Teredo 2001::/32: the client's IPv4 is stored bit-inverted
        [0x2001, 0, ..] => Some(Ipv4Addr::new(
            !(seg[6] >> 8) as u8,
            !seg[6] as u8,
            !(seg[7] >> 8) as u8,
            !seg[7] as u8,
        )),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    static TEST_ENV_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

    struct PrivateMcpServerUrlsEnvGuard {
        previous: Option<String>,
    }

    impl PrivateMcpServerUrlsEnvGuard {
        fn set(value: Option<&str>) -> Self {
            let previous = std::env::var(ALLOW_PRIVATE_MCP_SERVER_URLS_ENV).ok();
            match value {
                Some(value) => std::env::set_var(ALLOW_PRIVATE_MCP_SERVER_URLS_ENV, value),
                None => std::env::remove_var(ALLOW_PRIVATE_MCP_SERVER_URLS_ENV),
            }
            Self { previous }
        }
    }

    impl Drop for PrivateMcpServerUrlsEnvGuard {
        fn drop(&mut self) {
            match &self.previous {
                Some(value) => std::env::set_var(ALLOW_PRIVATE_MCP_SERVER_URLS_ENV, value),
                None => std::env::remove_var(ALLOW_PRIVATE_MCP_SERVER_URLS_ENV),
            }
        }
    }

    struct PrivateSamlMetadataUrlsEnvGuard {
        previous: Option<String>,
    }

    impl PrivateSamlMetadataUrlsEnvGuard {
        fn set(value: Option<&str>) -> Self {
            let previous = std::env::var(ALLOW_PRIVATE_SAML_METADATA_URLS_ENV).ok();
            match value {
                Some(value) => std::env::set_var(ALLOW_PRIVATE_SAML_METADATA_URLS_ENV, value),
                None => std::env::remove_var(ALLOW_PRIVATE_SAML_METADATA_URLS_ENV),
            }
            Self { previous }
        }
    }

    impl Drop for PrivateSamlMetadataUrlsEnvGuard {
        fn drop(&mut self) {
            match &self.previous {
                Some(value) => std::env::set_var(ALLOW_PRIVATE_SAML_METADATA_URLS_ENV, value),
                None => std::env::remove_var(ALLOW_PRIVATE_SAML_METADATA_URLS_ENV),
            }
        }
    }

    #[test]
    fn test_private_ip() {
        for s in [
            "127.0.0.1",
            "10.0.0.1",
            "172.16.0.1",
            "192.168.1.1",
            "169.254.169.254",
            "100.64.0.1",
            "192.0.0.170",
            "198.18.0.1",
            "198.19.255.254",
            "240.0.0.1",
            // The whole 0.0.0.0/8 block, not just the unspecified address.
            "0.0.0.0",
            "0.0.0.1",
            "0.255.255.255",
            "::1",
            "::",
            "fc00::1",
            "fd00::1",
            "fe80::1",
            // IPv4 carried inside IPv6 by a transition mechanism.
            "::ffff:127.0.0.1",         // IPv4-mapped
            "::169.254.169.254",        // IPv4-compatible
            "::ffff:0:a9fe:a9fe",       // IPv4-translated (SIIT)
            "64:ff9b::a9fe:a9fe",       // NAT64 well-known prefix
            "64:ff9b:1::a9fe:a9fe",     // NAT64 local-use prefix
            "64:ff9b:1:ffff::1",        // any address in the local-use prefix
            "2002:a9fe:a9fe::1",        // 6to4
            "2002:7f00:1::",            // 6to4
            "2001:0:1:2:0:0:80ff:fffe", // Teredo, client 127.0.0.1 bit-inverted
            "2001:0:1:2::5601:5601",    // Teredo, client 169.254.169.254 bit-inverted
        ] {
            let ip: IpAddr = s.parse().unwrap();
            assert!(is_private_ip(&ip), "{s} should be private");
        }
        for s in [
            "8.8.8.8",
            "1.1.1.1",
            "192.0.1.1",
            "198.20.0.1",
            "223.255.255.1",
            "2001:4860:4860::8888",
            "2606:4700:4700::1111",
            "64:ff9b::808:808",      // NAT64 of 8.8.8.8
            "2002:808:808::1",       // 6to4 of 8.8.8.8
            "2001:0:1:2::f7f7:f7f7", // Teredo, client 8.8.8.8
        ] {
            let ip: IpAddr = s.parse().unwrap();
            assert!(!is_private_ip(&ip), "{s} should be public");
        }
    }

    /// Loopback is only reached when listed, a metadata address never.
    #[tokio::test]
    async fn validate_host_applies_the_allowance_and_always_refuses_metadata() {
        let default = workspace_endpoint_allowance("X", None, false);
        for host in ["127.0.0.1", "[::1]", "localhost", "169.254.169.254"] {
            assert!(
                validate_host_allowing(host, 5432, &default).await.is_err(),
                "{host}"
            );
        }
        assert!(validate_host_allowing("10.1.2.3", 5432, &default)
            .await
            .is_ok());
        assert!(
            validate_host_allowing("10.1.2.3", 5432, &PrivateHostAllowance::None)
                .await
                .is_err()
        );

        let listed = workspace_endpoint_allowance("X", Some("localhost"), false);
        assert!(validate_host_allowing("localhost", 5432, &listed)
            .await
            .is_ok());

        assert!(matches!(
            validate_host_allowing("169.254.169.254", 80, &PrivateHostAllowance::All).await,
            Err(SsrfValidationError::InstanceMetadata)
        ));
        assert!(
            workspace_endpoint_allowance("X", Some("true"), true) == PrivateHostAllowance::None
        );
    }

    #[tokio::test]
    async fn test_validate_url_blocks_private() {
        assert!(validate_url_for_ssrf("http://127.0.0.1/foo").await.is_err());
        assert!(validate_url_for_ssrf("http://10.0.0.1/foo").await.is_err());
        assert!(
            validate_url_for_ssrf("http://169.254.169.254/latest/meta-data")
                .await
                .is_err()
        );
        assert!(validate_url_for_ssrf("http://[::1]/foo").await.is_err());
        assert!(validate_url_for_ssrf("ftp://example.com/foo")
            .await
            .is_err());
        assert!(validate_url_for_ssrf("file:///etc/passwd").await.is_err());
        assert!(validate_url_for_ssrf("not-a-url").await.is_err());
    }

    #[tokio::test]
    async fn test_validate_url_allows_public() {
        // This resolves to a public IP
        assert!(validate_url_for_ssrf("https://google.com").await.is_ok());
    }

    /// An IP-literal host has nothing to rebind — reqwest connects straight to
    /// the literal — so the target pins no addresses.
    #[tokio::test]
    async fn validate_url_ip_literal_pins_nothing() {
        let target = validate_url_for_ssrf("http://8.8.8.8:1234/x")
            .await
            .unwrap();
        assert_eq!(target.host, "8.8.8.8");
        assert!(target.pinned_addrs().is_empty());
    }

    /// Regression for the DNS-rebinding TOCTOU: the guard must surface the exact
    /// public addresses it validated so the caller can pin the connect to the
    /// SAME address. If
    /// this returned nothing, the connect would re-resolve and a rebinder could
    /// swap in an internal IP after the check.
    #[tokio::test]
    async fn validate_url_surfaces_resolved_addrs_for_pinning() {
        let target = validate_url_for_ssrf("https://google.com").await.unwrap();
        assert_eq!(target.host, "google.com");
        assert!(!target.pinned_addrs().is_empty());
        assert!(target
            .pinned_addrs()
            .iter()
            .all(|a| !is_private_ip(&a.ip())));
        // The pin applies cleanly onto a reqwest builder.
        let _ = target.apply_dns_pinning(reqwest::ClientBuilder::new());
    }

    /// Regression for #9171: a malformed base URL (missing scheme) must report
    /// `InvalidUrl`/`DisallowedScheme`, not `Private` — only `Private` gets the
    /// "set ALLOW_PRIVATE_AI_BASE_URLS" hint, which is misleading for a typo'd
    /// URL and sent the issue reporter down the wrong path.
    #[tokio::test]
    async fn test_error_variants_are_discriminated() {
        // No scheme and no colon → the exact "relative URL without a base"
        // error from the issue.
        assert!(matches!(
            validate_url_for_ssrf("api.example.com/v1").await,
            Err(SsrfValidationError::InvalidUrl(_))
        ));
        // `localhost:11434/v1` parses with `localhost` as the scheme — a very
        // common Ollama misconfiguration.
        assert!(matches!(
            validate_url_for_ssrf("localhost:11434/v1").await,
            Err(SsrfValidationError::DisallowedScheme(s)) if s == "localhost"
        ));
        assert!(matches!(
            validate_url_for_ssrf("ftp://example.com/foo").await,
            Err(SsrfValidationError::DisallowedScheme(_))
        ));
        assert!(matches!(
            validate_url_for_ssrf("http://127.0.0.1/foo").await,
            Err(SsrfValidationError::Private { resolved: false })
        ));
    }

    #[tokio::test]
    async fn validate_mcp_server_url_blocks_private_by_default() {
        let _lock = TEST_ENV_LOCK.lock().await;
        let _guard = PrivateMcpServerUrlsEnvGuard::set(None);

        assert!(matches!(
            validate_mcp_server_url("http://127.0.0.1/foo").await,
            Err(SsrfValidationError::Private { resolved: false })
        ));
    }

    #[tokio::test]
    async fn validate_mcp_server_url_allows_private_when_env_is_enabled() {
        let _lock = TEST_ENV_LOCK.lock().await;
        let _guard = PrivateMcpServerUrlsEnvGuard::set(Some("true"));

        assert!(validate_mcp_server_url("http://127.0.0.1/foo")
            .await
            .is_ok());
    }

    #[tokio::test]
    async fn validate_mcp_server_url_allows_private_when_env_is_one() {
        let _lock = TEST_ENV_LOCK.lock().await;
        let _guard = PrivateMcpServerUrlsEnvGuard::set(Some("1"));

        assert!(validate_mcp_server_url("http://10.0.0.1/foo").await.is_ok());
    }

    #[tokio::test]
    async fn validate_mcp_server_url_allows_only_listed_private_hosts() {
        let _lock = TEST_ENV_LOCK.lock().await;
        let _guard = PrivateMcpServerUrlsEnvGuard::set(Some("10.1.0.0/16, mcp.internal:8080"));

        assert!(validate_mcp_server_url("http://10.1.2.3/mcp").await.is_ok());
        assert!(validate_mcp_server_url("http://mcp.internal:8080/mcp")
            .await
            .is_ok());
        assert!(matches!(
            validate_mcp_server_url("http://10.2.0.1/mcp").await,
            Err(SsrfValidationError::Private { resolved: false })
        ));
        assert!(matches!(
            validate_mcp_server_url("http://169.254.169.254/").await,
            Err(SsrfValidationError::Private { resolved: false })
        ));
    }

    #[tokio::test]
    async fn validate_mcp_server_url_keeps_syntax_guards_when_private_urls_are_allowed() {
        let _lock = TEST_ENV_LOCK.lock().await;
        let _guard = PrivateMcpServerUrlsEnvGuard::set(Some("true"));

        assert!(matches!(
            validate_mcp_server_url("localhost:11434/v1").await,
            Err(SsrfValidationError::DisallowedScheme(_))
        ));
        assert!(matches!(
            validate_mcp_server_url("file:///tmp/socket").await,
            Err(SsrfValidationError::DisallowedScheme(_))
        ));
    }

    #[tokio::test]
    async fn private_mcp_error_message_includes_env_hint_only_for_private_urls() {
        let _lock = TEST_ENV_LOCK.lock().await;
        let _guard = PrivateMcpServerUrlsEnvGuard::set(None);

        let private_error = validate_mcp_server_url("http://127.0.0.1/foo")
            .await
            .unwrap_err();
        assert!(mcp_ssrf_error_message(&private_error).contains(ALLOW_PRIVATE_MCP_SERVER_URLS_ENV));

        let invalid_error = validate_mcp_server_url("localhost:11434/v1")
            .await
            .unwrap_err();
        assert!(!mcp_ssrf_error_message(&invalid_error).contains(ALLOW_PRIVATE_MCP_SERVER_URLS_ENV));
    }

    #[tokio::test]
    async fn allow_private_saml_metadata_urls_defaults_to_false() {
        let _lock = TEST_ENV_LOCK.lock().await;
        let _guard = PrivateSamlMetadataUrlsEnvGuard::set(None);
        assert!(!allow_private_saml_metadata_urls());
    }

    #[tokio::test]
    async fn allow_private_saml_metadata_urls_honors_true_and_one() {
        let _lock = TEST_ENV_LOCK.lock().await;

        let _guard = PrivateSamlMetadataUrlsEnvGuard::set(Some("true"));
        assert!(allow_private_saml_metadata_urls());

        let _guard = PrivateSamlMetadataUrlsEnvGuard::set(Some("1"));
        assert!(allow_private_saml_metadata_urls());

        let _guard = PrivateSamlMetadataUrlsEnvGuard::set(Some("false"));
        assert!(!allow_private_saml_metadata_urls());
    }

    #[tokio::test]
    async fn validate_saml_metadata_url_blocks_private_by_default() {
        let _lock = TEST_ENV_LOCK.lock().await;
        let _guard = PrivateSamlMetadataUrlsEnvGuard::set(None);

        assert!(matches!(
            validate_saml_metadata_url("http://127.0.0.1/metadata").await,
            Err(SsrfValidationError::Private { resolved: false })
        ));
    }

    #[tokio::test]
    async fn validate_saml_metadata_url_allows_private_when_env_is_enabled() {
        let _lock = TEST_ENV_LOCK.lock().await;
        let _guard = PrivateSamlMetadataUrlsEnvGuard::set(Some("true"));

        assert!(validate_saml_metadata_url("http://127.0.0.1/metadata")
            .await
            .is_ok());
    }

    #[tokio::test]
    async fn validate_saml_metadata_url_allows_private_when_env_is_one() {
        let _lock = TEST_ENV_LOCK.lock().await;
        let _guard = PrivateSamlMetadataUrlsEnvGuard::set(Some("1"));

        assert!(validate_saml_metadata_url("http://10.0.0.1/metadata")
            .await
            .is_ok());
    }

    #[tokio::test]
    async fn validate_saml_metadata_url_keeps_syntax_guards_when_private_urls_are_allowed() {
        let _lock = TEST_ENV_LOCK.lock().await;
        let _guard = PrivateSamlMetadataUrlsEnvGuard::set(Some("true"));

        assert!(matches!(
            validate_saml_metadata_url("ftp://example.com/metadata").await,
            Err(SsrfValidationError::DisallowedScheme(_))
        ));
        assert!(matches!(
            validate_saml_metadata_url("not-a-url").await,
            Err(SsrfValidationError::InvalidUrl(_))
        ));
    }

    struct PrivateWebhookUrlsEnvGuard {
        previous: Option<String>,
    }

    impl PrivateWebhookUrlsEnvGuard {
        fn set(value: Option<&str>) -> Self {
            let previous = std::env::var(ALLOW_PRIVATE_WEBHOOK_URLS_ENV).ok();
            match value {
                Some(value) => std::env::set_var(ALLOW_PRIVATE_WEBHOOK_URLS_ENV, value),
                None => std::env::remove_var(ALLOW_PRIVATE_WEBHOOK_URLS_ENV),
            }
            Self { previous }
        }
    }

    impl Drop for PrivateWebhookUrlsEnvGuard {
        fn drop(&mut self) {
            match &self.previous {
                Some(value) => std::env::set_var(ALLOW_PRIVATE_WEBHOOK_URLS_ENV, value),
                None => std::env::remove_var(ALLOW_PRIVATE_WEBHOOK_URLS_ENV),
            }
        }
    }

    #[tokio::test]
    async fn validate_webhook_url_blocks_private_by_default_with_env_hint() {
        let _lock = TEST_ENV_LOCK.lock().await;
        let _guard = PrivateWebhookUrlsEnvGuard::set(None);

        let private_error = validate_webhook_url("http://127.0.0.1/hook")
            .await
            .unwrap_err();
        assert!(matches!(
            private_error,
            SsrfValidationError::Private { resolved: false }
        ));
        assert!(
            webhook_ssrf_error_message(&private_error).contains("ALLOW_PRIVATE_WEBHOOK_URLS=true")
        );

        let invalid_error = validate_webhook_url("ftp://example.com/hook")
            .await
            .unwrap_err();
        assert!(
            !webhook_ssrf_error_message(&invalid_error).contains(ALLOW_PRIVATE_WEBHOOK_URLS_ENV)
        );
    }

    #[tokio::test]
    async fn validate_webhook_url_allows_private_when_env_is_set_but_keeps_syntax_guards() {
        let _lock = TEST_ENV_LOCK.lock().await;
        let _guard = PrivateWebhookUrlsEnvGuard::set(Some("true"));

        assert!(validate_webhook_url("http://127.0.0.1/hook").await.is_ok());
        assert!(validate_webhook_url("http://10.0.0.1/hook").await.is_ok());
        assert!(matches!(
            validate_webhook_url("file:///etc/passwd").await,
            Err(SsrfValidationError::DisallowedScheme(_))
        ));
        assert!(matches!(
            validate_webhook_url("not-a-url").await,
            Err(SsrfValidationError::InvalidUrl(_))
        ));
    }

    #[test]
    fn private_git_hosts_are_refused_to_non_admins_and_on_cloud() {
        use GitRemoteCaller::{AdminOrSystem, NonAdmin};
        assert!(git_host_policy_allows(AdminOrSystem, false, false));
        assert!(!git_host_policy_allows(NonAdmin, false, false));
        assert!(!git_host_policy_allows(AdminOrSystem, false, true));
        assert!(git_host_policy_allows(NonAdmin, true, true));
    }

    #[tokio::test]
    async fn saml_ssrf_error_message_includes_env_hint_only_for_private_urls() {
        let private_error = validate_url_for_ssrf("http://127.0.0.1/metadata")
            .await
            .unwrap_err();
        assert!(saml_ssrf_error_message(&private_error)
            .contains("ALLOW_PRIVATE_SAML_METADATA_URLS=true"));

        let invalid_error = validate_url_for_ssrf("ftp://example.com/metadata")
            .await
            .unwrap_err();
        assert!(
            !saml_ssrf_error_message(&invalid_error).contains(ALLOW_PRIVATE_SAML_METADATA_URLS_ENV)
        );
    }

    #[test]
    fn private_host_allowance_parses_flags_and_entries() {
        assert_eq!(
            PrivateHostAllowance::parse("true").0,
            PrivateHostAllowance::All
        );
        assert_eq!(
            PrivateHostAllowance::parse("false").0,
            PrivateHostAllowance::None
        );
        let (parsed, invalid) =
            PrivateHostAllowance::parse("Gateway.Internal., 10.1.0.0/16, x:y, 10, *.internal");
        // A bare `10` would otherwise be 0.0.0.10, and `*` is no wildcard.
        assert_eq!(invalid, ["x:y", "10", "*.internal"]);
        let PrivateHostAllowance::Hosts(hosts) = parsed else {
            panic!("{parsed:?}")
        };
        assert_eq!(
            hosts[0],
            AllowedPrivateHost::Name { name: "gateway.internal".into(), port: None }
        );
    }

    #[tokio::test]
    async fn private_host_allowance_admits_only_listed_hosts() {
        let a = PrivateHostAllowance::parse(
            "localhost:8080, 10.1.0.0/16, 127.0.0.2:9000, [::1]:443, 64:ff9b::/96, 64:ff9b:1::/48",
        )
        .0;
        let ok = |u: &'static str| {
            let a = a.clone();
            async move { validate_url_for_ssrf_allowing(u, &a).await.is_ok() }
        };
        // Trusted by name on its port only, so nothing to pin.
        let target = validate_url_for_ssrf_allowing("http://localhost:8080/v1", &a)
            .await
            .unwrap();
        assert!(target.pinned_addrs().is_empty());
        assert!(!ok("http://localhost:8081/v1").await);
        assert!(ok("http://10.1.2.3/v1").await);
        assert!(ok("http://[::ffff:10.1.2.3]/v1").await);
        assert!(!ok("http://10.2.0.1/v1").await);
        assert!(ok("http://127.0.0.2:9000/v1").await);
        assert!(!ok("http://127.0.0.2/v1").await);
        assert!(ok("https://[::1]/v1").await);
        assert!(!ok("http://[::1]/v1").await);
        // An allowed v6 range does not reach the private v4 it embeds.
        assert!(!ok("http://[64:ff9b::a9fe:a9fe]/").await);
        assert!(!ok("http://[64:ff9b:1::a9fe:a9fe]/").await);
        assert!(!ok("http://169.254.169.254/latest/meta-data").await);
        assert!(ok("http://8.8.8.8/v1").await);
    }

    #[tokio::test]
    async fn private_host_allowance_pins_hosts_resolved_into_allowed_nets() {
        let a = PrivateHostAllowance::parse("127.0.0.0/8, ::1").0;
        let target = validate_url_for_ssrf_allowing("http://localhost:1234/", &a)
            .await
            .unwrap();
        assert!(!target.pinned_addrs().is_empty());
    }
}
