//! OAuth endpoints a workspace chooses (a client-credentials token URL override, the server of a
//! workspace's Nextcloud app), as opposed to those the instance configuration or the built-in
//! registry fixes.
//!
//! Such an endpoint must be a public address, or a private host its `ALLOW_PRIVATE_*` setting
//! names, which a cloud-hosted instance ignores. It is checked when it is saved and again before
//! every request, the request is sent to the addresses that check resolved, and redirects are not
//! followed.

use windmill_common::error::{self, Error};
use windmill_common::ssrf::{
    validate_url_for_ssrf_allowing, PrivateHostAllowance, SsrfValidationError, ValidatedTarget,
};

/// Private hosts a client-credentials token URL override may reach: `true`, or a comma-separated
/// list of hosts, `host:port`, IP addresses and CIDR ranges.
pub const ALLOW_PRIVATE_OAUTH_TOKEN_URLS_ENV: &str = "ALLOW_PRIVATE_OAUTH_TOKEN_URLS";

/// Private Nextcloud servers a workspace app or a connection's resource may name, in the same
/// format.
pub const ALLOW_PRIVATE_NEXTCLOUD_URLS_ENV: &str = "ALLOW_PRIVATE_NEXTCLOUD_URLS";

fn allowance_for(env: &str) -> PrivateHostAllowance {
    if *windmill_common::worker::CLOUD_HOSTED {
        if std::env::var(env).is_ok_and(|v| !v.trim().is_empty()) {
            tracing::warn!("Ignoring {env}: a cloud-hosted instance reaches public addresses only");
        }
        return PrivateHostAllowance::None;
    }
    PrivateHostAllowance::from_env(env)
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
        validate_url_for_ssrf_allowing(url, self.allowance())
            .await
            .map_err(|e| Error::BadRequest(self.refusal(url, &e)))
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

    #[tokio::test]
    async fn token_url_must_be_public() {
        for url in [
            "http://127.0.0.1:8080/token",
            "http://169.254.169.254/latest/meta-data",
            "http://2130706433/token",
            "http://0x7f.1/token",
            "http://[::ffff:127.0.0.1]/token",
            "http://localhost/token",
            "file:///etc/passwd",
        ] {
            assert!(
                WorkspaceEndpoint::TokenUrl.check(url).await.is_err(),
                "{url} was accepted"
            );
        }
        assert!(WorkspaceEndpoint::TokenUrl
            .check("https://93.184.215.14/oauth/token")
            .await
            .is_ok());
    }
}
