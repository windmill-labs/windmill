//! OAuth endpoints a workspace chooses (a client-credentials token URL override, the server of a
//! workspace's Nextcloud app), as opposed to those the instance configuration or the built-in
//! registry fixes.
//!
//! Such an endpoint must be a public address, or a private host its `ALLOW_PRIVATE_*` setting
//! admits (by default, on self-hosted, the usual private networks but not loopback), which a
//! cloud-hosted instance ignores, and never an instance metadata address. It is checked when it
//! is saved and again before every request, the request is sent to the addresses that check
//! resolved, and redirects are not followed.

use windmill_common::error::{self, Error};
use windmill_common::ssrf::{
    is_instance_metadata_ip, validate_url_for_ssrf_allowing, PrivateHostAllowance,
    SsrfValidationError, ValidatedTarget,
};

/// Private hosts a client-credentials token URL override may reach: `true`, `false`, or a
/// comma-separated list of hosts, `host:port`, IP addresses and CIDR ranges. Unset, it admits
/// [`DEFAULT_PRIVATE_NETWORKS`] on a self-hosted instance.
pub const ALLOW_PRIVATE_OAUTH_TOKEN_URLS_ENV: &str = "ALLOW_PRIVATE_OAUTH_TOKEN_URLS";

/// Private Nextcloud servers a workspace app or a connection's resource may name, in the same
/// format.
pub const ALLOW_PRIVATE_NEXTCLOUD_URLS_ENV: &str = "ALLOW_PRIVATE_NEXTCLOUD_URLS";

/// What a self-hosted instance admits when the setting is unset: RFC 1918, shared address space
/// and unique local ranges. Loopback, the server's own services, is admitted only when listed.
/// Instance metadata addresses are refused whatever the setting.
const DEFAULT_PRIVATE_NETWORKS: &str =
    "10.0.0.0/8,172.16.0.0/12,192.168.0.0/16,100.64.0.0/10,fc00::/7";

fn allowance_from(env: &str, value: Option<&str>, cloud_hosted: bool) -> PrivateHostAllowance {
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

fn allowance_for(env: &str) -> PrivateHostAllowance {
    allowance_from(
        env,
        std::env::var(env).ok().as_deref(),
        *windmill_common::worker::CLOUD_HOSTED,
    )
}

lazy_static::lazy_static! {
    static ref TOKEN_URL_ALLOWANCE: PrivateHostAllowance =
        allowance_for(ALLOW_PRIVATE_OAUTH_TOKEN_URLS_ENV);
    static ref NEXTCLOUD_ALLOWANCE: PrivateHostAllowance =
        allowance_for(ALLOW_PRIVATE_NEXTCLOUD_URLS_ENV);
}

/// The kind of workspace-chosen endpoint, which decides the setting that admits private hosts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorkspaceEndpoint {
    /// A client-credentials token URL override.
    TokenUrl,
    /// The server of a Nextcloud app or connection.
    Nextcloud,
}

impl WorkspaceEndpoint {
    pub fn allowance(self) -> &'static PrivateHostAllowance {
        match self {
            Self::TokenUrl => &TOKEN_URL_ALLOWANCE,
            Self::Nextcloud => &NEXTCLOUD_ALLOWANCE,
        }
    }

    fn env(self) -> &'static str {
        match self {
            Self::TokenUrl => ALLOW_PRIVATE_OAUTH_TOKEN_URLS_ENV,
            Self::Nextcloud => ALLOW_PRIVATE_NEXTCLOUD_URLS_ENV,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::TokenUrl => "token URL",
            Self::Nextcloud => "Nextcloud server",
        }
    }

    /// Checks `url` and returns the addresses a request to it must be sent to.
    pub async fn check(self, url: &str) -> error::Result<ValidatedTarget> {
        self.check_with(self.allowance(), url).await
    }

    async fn check_with(
        self,
        allowance: &PrivateHostAllowance,
        url: &str,
    ) -> error::Result<ValidatedTarget> {
        let target = validate_url_for_ssrf_allowing(url, allowance)
            .await
            .map_err(|e| Error::BadRequest(self.refusal(url, &e)))?;
        self.refuse_metadata(url, target).await
    }

    /// Refuses a `target` that reaches an instance metadata address, which no setting admits.
    /// A host an allowance trusts by name is resolved here and pinned to what it resolved to.
    async fn refuse_metadata(
        self,
        url: &str,
        target: ValidatedTarget,
    ) -> error::Result<ValidatedTarget> {
        let refused = || {
            Error::BadRequest(format!(
                "The {} {url} cannot be used: it is an instance metadata address",
                self.label()
            ))
        };
        // Parsed as the request is, so an IP host is judged as an address in any notation.
        let parsed = reqwest::Url::parse(url).map_err(|e| Error::BadRequest(e.to_string()))?;
        let host = parsed.host_str().unwrap_or_default();
        let literal = host
            .trim_start_matches('[')
            .trim_end_matches(']')
            .parse::<std::net::IpAddr>();
        if let Ok(ip) = literal {
            return if is_instance_metadata_ip(&ip) {
                Err(refused())
            } else {
                Ok(target)
            };
        }
        let addrs = if target.addrs.is_empty() {
            let port = parsed.port_or_known_default().unwrap_or(443);
            tokio::net::lookup_host((host, port))
                .await
                .map_err(|e| {
                    Error::BadRequest(format!(
                        "The {} {url} cannot be resolved: {e}",
                        self.label()
                    ))
                })?
                .collect()
        } else {
            target.addrs
        };
        if addrs.iter().any(|a| is_instance_metadata_ip(&a.ip())) {
            return Err(refused());
        }
        Ok(ValidatedTarget { host: target.host, addrs })
    }

    /// Why `url` was refused, with the setting that would admit it where one would.
    pub fn refusal(self, url: &str, e: &SsrfValidationError) -> String {
        let hint = match e {
            SsrfValidationError::Private { .. } if !*windmill_common::worker::CLOUD_HOSTED => {
                format!(
                    ". To use one on a private network, add its host (host, host:port or CIDR \
                     range) to the comma-separated {} environment variable of the Windmill \
                     servers",
                    self.env()
                )
            }
            _ => String::new(),
        };
        format!("The {} {url} cannot be used: {e}{hint}", self.label())
    }

    /// [`Self::check`], then a client that sends to the checked addresses and follows no redirect.
    pub async fn client(self, url: &str) -> error::Result<reqwest::Client> {
        let target = self.check(url).await?;
        pinned_client(&target)
    }
}

/// A client bound to the addresses `target` resolved, that follows no redirect.
pub fn pinned_client(target: &ValidatedTarget) -> error::Result<reqwest::Client> {
    let mut builder = reqwest::ClientBuilder::new()
        .user_agent("windmill/oauth")
        .connect_timeout(std::time::Duration::from_secs(10))
        .timeout(std::time::Duration::from_secs(30))
        .redirect(reqwest::redirect::Policy::none());
    if !target.addrs.is_empty() {
        builder = builder.resolve_to_addrs(&target.host, &target.addrs);
    }
    builder
        .build()
        .map_err(|e| Error::internal_err(format!("building the OAuth client: {e}")))
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn admitted(allowance: &PrivateHostAllowance, url: &str) -> bool {
        WorkspaceEndpoint::TokenUrl
            .check_with(allowance, url)
            .await
            .is_ok()
    }

    #[tokio::test]
    async fn cloud_token_url_must_be_public() {
        let cloud = allowance_from("X", Some("true"), true);
        for url in [
            "http://127.0.0.1:8080/token",
            "http://10.0.0.5/token",
            "http://169.254.169.254/latest/meta-data",
            "http://2130706433/token",
            "http://0x7f.1/token",
            "http://[::ffff:127.0.0.1]/token",
            "http://localhost/token",
            "file:///etc/passwd",
        ] {
            assert!(!admitted(&cloud, url).await, "{url} was accepted");
        }
        assert!(admitted(&cloud, "https://93.184.215.14/oauth/token").await);
    }

    #[tokio::test]
    async fn self_hosted_default_admits_private_networks_but_not_loopback() {
        let default = allowance_from("X", None, false);
        for url in [
            "http://10.0.0.5/token",
            "http://192.168.1.2:8443/token",
            "http://172.20.0.3/token",
            "http://100.64.1.1/token",
            "http://[fd00::1]/token",
            "https://93.184.215.14/oauth/token",
        ] {
            assert!(admitted(&default, url).await, "{url} was refused");
        }
        for url in [
            "http://127.0.0.1:8080/token",
            "http://[::1]:8080/token",
            "http://localhost/token",
            "http://169.254.169.254/latest/meta-data",
            "http://100.100.100.200/latest/meta-data",
            "http://[fd00:ec2::254]/latest/meta-data",
            "http://[fe80::1]/token",
            "http://[::ffff:169.254.169.254]/token",
            "file:///etc/passwd",
        ] {
            assert!(!admitted(&default, url).await, "{url} was accepted");
        }
        let strict = allowance_from("X", Some("false"), false);
        assert!(!admitted(&strict, "http://10.0.0.5/token").await);
    }

    #[tokio::test]
    async fn listed_ranges_never_admit_metadata_addresses() {
        for setting in ["true", "100.64.0.0/10,fd00::/8,169.254.0.0/16", "127.0.0.1"] {
            let listed = allowance_from("X", Some(setting), false);
            for url in [
                "http://169.254.169.254/latest",
                "http://100.100.100.200/latest",
                "http://[fd00:ec2::254]/latest",
                "http://[64:ff9b::a9fe:a9fe]/latest",
            ] {
                assert!(
                    !admitted(&listed, url).await,
                    "{setting}: {url} was accepted"
                );
            }
        }
        let listed = allowance_from("X", Some("127.0.0.1,100.64.0.0/10"), false);
        assert!(admitted(&listed, "http://127.0.0.1:8080/token").await);
        assert!(admitted(&listed, "http://100.100.100.100/token").await);
    }
}
