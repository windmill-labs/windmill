//! Where clients built for workspace-supplied storage may connect, and with whose credentials.

use std::sync::Arc;

use async_trait::async_trait;
use object_store::ClientOptions;
use reqwest::header::HeaderMap;
use windmill_common::error;
use windmill_common::ssrf::PrivateHostAllowance;

use crate::{
    gcs_service_account_key_is_blank, s3_resource_has_static_credentials, ObjectStoreResource,
};

/// Lets workspace storage reach hosts on a private network: `true`, `false`, or a
/// comma-separated list of hosts, `host:port`, IP addresses and CIDR ranges. Unset, it admits the
/// usual self-hosted networks ([`DEFAULT_PRIVATE_STORAGE_NETWORKS`]); never honored on a
/// cloud-hosted instance, where workspace storage reaches public addresses only.
pub const ALLOW_PRIVATE_OBJECT_STORAGE_ENDPOINTS_ENV: &str =
    "ALLOW_PRIVATE_OBJECT_STORAGE_ENDPOINTS";

/// RFC 1918, loopback, shared address space and unique local ranges, where a self-hosted
/// MinIO or S3-compatible store usually lives. Link-local (cloud metadata services) is left out.
pub const DEFAULT_PRIVATE_STORAGE_NETWORKS: &str =
    "10.0.0.0/8,172.16.0.0/12,192.168.0.0/16,127.0.0.0/8,100.64.0.0/10,::1/128,fc00::/7";

fn workspace_storage_allowance_from(
    value: Option<&str>,
    cloud_hosted: bool,
) -> PrivateHostAllowance {
    if cloud_hosted {
        if value.is_some_and(|v| !v.trim().is_empty()) {
            tracing::warn!(
                "Ignoring {ALLOW_PRIVATE_OBJECT_STORAGE_ENDPOINTS_ENV}: workspace storage only \
                 reaches public addresses on a cloud-hosted instance"
            );
        }
        return PrivateHostAllowance::None;
    }
    let value = value
        .map(str::trim)
        .filter(|v| !v.is_empty())
        .unwrap_or(DEFAULT_PRIVATE_STORAGE_NETWORKS);
    let (allowance, invalid) = PrivateHostAllowance::parse(value);
    for entry in invalid {
        tracing::warn!(
            "Ignoring {ALLOW_PRIVATE_OBJECT_STORAGE_ENDPOINTS_ENV} entry {entry:?}: expected a \
             host, host:port, IP address or CIDR range"
        );
    }
    allowance
}

lazy_static::lazy_static! {
    static ref WORKSPACE_STORAGE_ALLOWANCE: Arc<PrivateHostAllowance> =
        Arc::new(workspace_storage_allowance_from(
            std::env::var(ALLOW_PRIVATE_OBJECT_STORAGE_ENDPOINTS_ENV).ok().as_deref(),
            *windmill_common::worker::CLOUD_HOSTED,
        ));

    /// The settings of `windmill_common::utils::HTTP_CLIENT` (user agent, request timeout,
    /// `FORCE_IPV4`), resolving hosts through [`StorageResolver`].
    static ref WORKSPACE_STORAGE_HTTP_CLIENT: reqwest::Client = workspace_storage_client_builder()
        .timeout(std::time::Duration::from_secs(20))
        .build()
        .expect("Failed to build the workspace storage HTTP client");

    // reqwest's `timeout` also covers a streamed request and response body, so the transfer
    // clients have none. Their `read_timeout` is a single deadline from send to the response
    // headers, then renewed each time a response body chunk is handed to the reader, so it also
    // fires when the reader stops pulling. It can only serve downloads: an upload's response
    // starts once the whole body is sent.
    static ref WORKSPACE_STORAGE_DOWNLOAD_HTTP_CLIENT: reqwest::Client =
        workspace_storage_client_builder()
            .read_timeout(std::time::Duration::from_secs(120))
            .build()
            .expect("Failed to build the workspace storage download HTTP client");

    static ref WORKSPACE_STORAGE_UPLOAD_HTTP_CLIENT: reqwest::Client =
        workspace_storage_client_builder()
            .build()
            .expect("Failed to build the workspace storage upload HTTP client");
}

fn workspace_storage_client_builder() -> reqwest::ClientBuilder {
    let proxy_hosts: Arc<[String]> = system_proxy_hosts().into();
    windmill_common::utils::configure_client(reqwest::Client::builder())
        .dns_resolver(Arc::new(StorageResolver {
            allowance: WORKSPACE_STORAGE_ALLOWANCE.clone(),
            proxy_hosts,
        }))
        .redirect(reqwest::redirect::Policy::none())
        .user_agent("windmill/beta")
        .connect_timeout(std::time::Duration::from_secs(10))
        .pool_max_idle_per_host(32)
        .pool_idle_timeout(std::time::Duration::from_secs(90))
}

/// Whether a client for `resource` would authenticate as the server itself: an S3 resource with
/// no access key or secret key (default AWS chain), an Azure one with no account key (managed or
/// workload identity, read from the server), a GCS one with no service account key (metadata
/// server).
pub fn uses_ambient_credentials(resource: &ObjectStoreResource) -> bool {
    match resource {
        ObjectStoreResource::S3(s3) => !s3_resource_has_static_credentials(s3),
        ObjectStoreResource::Azure(az) => az.access_key.as_deref().unwrap_or("").is_empty(),
        ObjectStoreResource::Gcs(gcs) => gcs_service_account_key_is_blank(&gcs.service_account_key),
        ObjectStoreResource::Filesystem(_) => false,
    }
}

/// Refuses a workspace storage resource that would authenticate as the server on a cloud-hosted
/// instance, and elsewhere an Azure one whose endpoint is not Azure Storage over https: its client
/// sends the server's bearer token to that endpoint. Callers that let a non-admin choose the
/// resource refuse the cloud case earlier.
pub fn check_workspace_storage_credentials(resource: &ObjectStoreResource) -> error::Result<()> {
    if !uses_ambient_credentials(resource) {
        return Ok(());
    }
    if *windmill_common::worker::CLOUD_HOSTED {
        return Err(error::Error::BadRequest(
            "This storage resource has no credentials of its own (access key, account key or \
             service account key). Add them to the resource to use it."
                .to_string(),
        ));
    }
    if let ObjectStoreResource::Azure(az) = resource {
        check_ambient_azure_account_name(&az.account_name)?;
        check_ambient_azure_endpoint(az.endpoint.as_deref(), az.use_ssl.unwrap_or(false))?;
    }
    Ok(())
}

/// Without an endpoint the host is built from the account name
/// (`https://{account}.blob.core.windows.net`), so a name like `attacker.example/` would move the
/// token elsewhere: hold it to Azure's own rule, 3 to 24 lowercase letters and digits.
fn check_ambient_azure_account_name(account_name: &str) -> error::Result<()> {
    let valid = (3..=24).contains(&account_name.len())
        && account_name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit());
    if !valid {
        return Err(error::Error::BadRequest(format!(
            "Azure Blob resource without an account key: account name {account_name:?} must be 3 \
             to 24 lowercase letters and digits."
        )));
    }
    Ok(())
}

/// Hosts of Azure Storage in the public and national clouds, including DNS zone endpoints.
const AZURE_STORAGE_HOST_SUFFIXES: &[&str] = &[
    ".blob.core.windows.net",
    ".dfs.core.windows.net",
    ".blob.storage.azure.net",
    ".dfs.storage.azure.net",
    ".blob.core.usgovcloudapi.net",
    ".dfs.core.usgovcloudapi.net",
    ".blob.core.chinacloudapi.cn",
    ".dfs.core.chinacloudapi.cn",
];

fn check_ambient_azure_endpoint(endpoint: Option<&str>, use_ssl: bool) -> error::Result<()> {
    let Some(endpoint) = endpoint.map(str::trim).filter(|e| !e.is_empty()) else {
        return Ok(());
    };
    let rendered = crate::render_endpoint(endpoint.to_string(), use_ssl, None, None, String::new());
    let refuse = || {
        error::Error::BadRequest(format!(
            "Azure Blob resource without an account key: its endpoint {endpoint} must be an https \
             Azure Storage address (*.blob.core.windows.net or a national cloud's), since the \
             server's managed or workload identity token is sent to it. Add an account key to use \
             another endpoint."
        ))
    };
    let url = reqwest::Url::parse(&rendered).map_err(|_| refuse())?;
    let host = url.host_str().unwrap_or_default().to_ascii_lowercase();
    if url.scheme() != "https"
        || !AZURE_STORAGE_HOST_SUFFIXES
            .iter()
            .any(|s| host.ends_with(s))
    {
        return Err(refuse());
    }
    Ok(())
}

/// Refuses a request to `url`, built by hand for a workspace storage resource with credentials of
/// its own, that [`workspace_storage_http_client`] must not send: a host outside the public
/// internet and [`ALLOW_PRIVATE_OBJECT_STORAGE_ENDPOINTS_ENV`], or the egress proxy.
pub fn check_workspace_storage_url(url: &str) -> error::Result<()> {
    let parsed = reqwest::Url::parse(url)
        .map_err(|e| error::Error::BadRequest(format!("Invalid storage endpoint: {e}")))?;
    let port = match parsed.scheme() {
        "http" | "https" => parsed.port_or_known_default().unwrap_or(80),
        scheme => {
            return Err(error::Error::BadRequest(format!(
                "Storage endpoint scheme '{scheme}' is not allowed, only http and https are"
            )))
        }
    };
    let host = parsed
        .host_str()
        .ok_or_else(|| error::Error::BadRequest("Storage endpoint has no host".to_string()))?;
    check_storage_target(
        &WORKSPACE_STORAGE_ALLOWANCE,
        &system_proxy_hosts(),
        host,
        port,
    )
    .map_err(error::Error::BadRequest)
}

/// The client for requests built by hand to a workspace storage endpoint (see
/// [`check_workspace_storage_url`], which every such request must pass first): it resolves hosts
/// as [`PublicOnlyConnector`] does and follows no redirect. Each request must finish within 20
/// seconds, body included: a request carrying an object's bytes goes through
/// [`workspace_storage_download_http_client`] or [`workspace_storage_upload_http_client`].
pub fn workspace_storage_http_client() -> &'static reqwest::Client {
    &WORKSPACE_STORAGE_HTTP_CLIENT
}

/// [`workspace_storage_http_client`] for a request with no body whose response may be an object:
/// no total deadline, but ended when no body chunk moves for two minutes, whether the upstream or
/// the reader stalled.
pub fn workspace_storage_download_http_client() -> &'static reqwest::Client {
    &WORKSPACE_STORAGE_DOWNLOAD_HTTP_CLIENT
}

/// [`workspace_storage_http_client`] for a request whose body may be an object, with no deadline:
/// the caller sending the body ends a stalled transfer by hanging up.
pub fn workspace_storage_upload_http_client() -> &'static reqwest::Client {
    &WORKSPACE_STORAGE_UPLOAD_HTTP_CLIENT
}

fn private_target_message(host: &str) -> String {
    let hint = if *windmill_common::worker::CLOUD_HOSTED {
        String::new()
    } else {
        format!(
            ". To use storage on this network, list its host (host, host:port or CIDR range) in \
             the comma-separated {ALLOW_PRIVATE_OBJECT_STORAGE_ENDPOINTS_ENV} environment \
             variable of the Windmill servers and workers. Once set, the list replaces the \
             default private networks ({DEFAULT_PRIVATE_STORAGE_NETWORKS})"
        )
    };
    format!("Storage endpoint '{host}' is not a public address{hint}")
}

fn metadata_target_message(host: &str) -> String {
    format!("Storage endpoint '{host}' is an instance metadata address, which is never reachable")
}

/// The check every request of a [`PublicOnlyConnector`] client passes before it connects, where
/// the port is known. Host names are judged again by [`StorageResolver`] on the addresses the
/// connect uses.
fn check_storage_target(
    allowance: &PrivateHostAllowance,
    proxy_hosts: &[String],
    host: &str,
    port: u16,
) -> Result<(), String> {
    let bare = host.trim_start_matches('[').trim_end_matches(']');
    let admitted = match bare.parse::<std::net::IpAddr>() {
        Ok(ip) if windmill_common::ssrf::is_instance_metadata_ip(&ip) => {
            return Err(metadata_target_message(host));
        }
        Ok(ip) => {
            let admitted = allowance.admits_ip(&ip, Some(port));
            if windmill_common::ssrf::is_private_ip(&ip) && !admitted {
                return Err(private_target_message(host));
            }
            admitted
        }
        Err(_) => {
            // The resolver trusts a host some entry names without seeing the port, so an entry
            // held to another port is enforced here.
            let admitted = allowance.admits_name(bare, Some(port));
            if allowance.names_host(bare) && !admitted {
                return Err(private_target_message(&format!("{host}:{port}")));
            }
            admitted
        }
    };
    if !admitted && proxy_hosts.iter().any(|p| p.eq_ignore_ascii_case(bare)) {
        return Err(format!("Storage endpoint '{host}' is the egress proxy"));
    }
    Ok(())
}

/// [`check_storage_target`] on the host the request is sent to. The reqwest client re-parses the
/// URI as a WHATWG URL, which reads hosts such as `2130706433` or `0x7f.1` as IPv4 literals and
/// connects to them without a lookup, so the host is taken from that same parse.
fn check_request_uri(
    allowance: &PrivateHostAllowance,
    proxy_hosts: &[String],
    uri: &str,
) -> Result<(), String> {
    let url = reqwest::Url::parse(uri).map_err(|e| format!("Invalid storage endpoint: {e}"))?;
    let host = url
        .host_str()
        .ok_or_else(|| "Storage endpoint has no host".to_string())?;
    let port = url.port_or_known_default().unwrap_or(443);
    check_storage_target(allowance, proxy_hosts, host, port)
}

/// The addresses `host` resolves to, refused when one of them is private and not admitted.
/// Judged without the port, so only allowance entries without one admit an address here.
async fn resolve_storage_host(
    allowance: &PrivateHostAllowance,
    proxy_hosts: &[String],
    host: &str,
) -> Result<Vec<std::net::SocketAddr>, String> {
    let proxy = proxy_hosts.iter().any(|p| p.eq_ignore_ascii_case(host));
    let trusted = proxy || *allowance == PrivateHostAllowance::All || allowance.names_host(host);
    let addrs: Vec<std::net::SocketAddr> = tokio::net::lookup_host((host, 0))
        .await
        .map_err(|e| format!("failed to resolve '{host}': {e}"))?
        .collect();
    if !proxy
        && addrs
            .iter()
            .any(|a| windmill_common::ssrf::is_instance_metadata_ip(&a.ip()))
    {
        return Err(metadata_target_message(host));
    }
    if !trusted
        && addrs.iter().any(|a| {
            windmill_common::ssrf::is_private_ip(&a.ip()) && !allowance.admits_ip(&a.ip(), None)
        })
    {
        return Err(private_target_message(host));
    }
    Ok(addrs)
}

/// An object-store HTTP connector whose client reaches public addresses, plus the private hosts
/// its allowance names.
///
/// Validating a caller-supplied endpoint up front does not bind the connection: object_store
/// resolves the host again when it connects, so a name can answer a public address to the check
/// and an internal one to the connect. This client resolves every host through
/// [`StorageResolver`], which judges the very addresses it hands to the connect, refuses IP-literal
/// hosts that are not admitted (they never reach a resolver), and follows no redirect.
///
/// The environment's egress proxy (`HTTP(S)_PROXY`/`ALL_PROXY`) is still used, and its own host is
/// exempt from the resolver check: it is operator configuration and typically internal. A request
/// whose target is the proxy host itself is refused unless the allowance names it, so the exemption
/// only ever serves the proxy hop. A proxied request's target is resolved by the proxy, out of this
/// client's reach (see `ssrf::ValidatedTarget`).
#[derive(Debug, Clone)]
pub struct PublicOnlyConnector {
    allowance: Arc<PrivateHostAllowance>,
}

impl PublicOnlyConnector {
    /// Public addresses only.
    pub fn public() -> Self {
        Self { allowance: Arc::new(PrivateHostAllowance::None) }
    }

    /// Public addresses and the private hosts [`ALLOW_PRIVATE_OBJECT_STORAGE_ENDPOINTS_ENV`] admits.
    pub fn workspace_storage() -> Self {
        Self { allowance: WORKSPACE_STORAGE_ALLOWANCE.clone() }
    }
}

impl object_store::client::HttpConnector for PublicOnlyConnector {
    fn connect(
        &self,
        options: &ClientOptions,
    ) -> object_store::Result<object_store::client::HttpClient> {
        let option_set = |key| options.get_config_value(&key).is_some_and(|v| v == "true");
        let allow_http = option_set(object_store::ClientConfigKey::AllowHttp);
        let proxy_hosts: Arc<[String]> = system_proxy_hosts().into();
        let mut builder = reqwest_object_store::Client::builder();
        // object_store's own client applies these; HTTP/1 only unless the options say otherwise.
        if option_set(object_store::ClientConfigKey::Http1Only) {
            builder = builder.http1_only();
        }
        if option_set(object_store::ClientConfigKey::Http2Only) {
            builder = builder.http2_prior_knowledge();
        }
        let client = builder
            .dns_resolver(Arc::new(StorageResolver {
                allowance: self.allowance.clone(),
                proxy_hosts: proxy_hosts.clone(),
            }))
            .redirect(reqwest_object_store::redirect::Policy::none())
            .connect_timeout(std::time::Duration::from_secs(5))
            .default_headers(HeaderMap::from_iter([(
                reqwest::header::ACCEPT_ENCODING,
                reqwest::header::HeaderValue::from_static(""),
            )]))
            .no_gzip()
            .no_brotli()
            .no_deflate()
            .no_zstd()
            .https_only(!allow_http)
            .build()
            .map_err(|e| object_store::Error::Generic {
                store: "HTTP client",
                source: Box::new(e),
            })?;
        Ok(object_store::client::HttpClient::new(PublicOnlyClient {
            client,
            allowance: self.allowance.clone(),
            proxy_hosts,
        }))
    }
}

#[derive(Debug)]
struct PublicOnlyClient {
    client: reqwest_object_store::Client,
    allowance: Arc<PrivateHostAllowance>,
    proxy_hosts: Arc<[String]>,
}

#[async_trait]
impl object_store::client::HttpService for PublicOnlyClient {
    async fn call(
        &self,
        req: object_store::client::HttpRequest,
    ) -> Result<object_store::client::HttpResponse, object_store::client::HttpError> {
        check_request_uri(&self.allowance, &self.proxy_hosts, &req.uri().to_string()).map_err(
            |msg| {
                object_store::client::HttpError::new(
                    object_store::client::HttpErrorKind::Unknown,
                    std::io::Error::other(msg),
                )
            },
        )?;
        object_store::client::HttpService::call(&self.client, req).await
    }
}

struct StorageResolver {
    allowance: Arc<PrivateHostAllowance>,
    proxy_hosts: Arc<[String]>,
}

/// The hosts of the proxies reqwest picks up from the environment.
fn system_proxy_hosts() -> Vec<String> {
    [
        "HTTP_PROXY",
        "http_proxy",
        "HTTPS_PROXY",
        "https_proxy",
        "ALL_PROXY",
        "all_proxy",
    ]
    .into_iter()
    .filter_map(|k| std::env::var(k).ok())
    .filter_map(|v| {
        let v = v.trim();
        let url = if v.contains("://") {
            v.to_string()
        } else {
            format!("http://{v}")
        };
        Some(
            reqwest::Url::parse(&url)
                .ok()?
                .host_str()?
                .to_ascii_lowercase(),
        )
    })
    .collect()
}

impl reqwest_object_store::dns::Resolve for StorageResolver {
    fn resolve(
        &self,
        name: reqwest_object_store::dns::Name,
    ) -> reqwest_object_store::dns::Resolving {
        let allowance = self.allowance.clone();
        let proxy_hosts = self.proxy_hosts.clone();
        Box::pin(async move {
            let addrs = resolve_storage_host(&allowance, &proxy_hosts, name.as_str()).await?;
            Ok(Box::new(addrs.into_iter()) as reqwest_object_store::dns::Addrs)
        })
    }
}

impl reqwest::dns::Resolve for StorageResolver {
    fn resolve(&self, name: reqwest::dns::Name) -> reqwest::dns::Resolving {
        let allowance = self.allowance.clone();
        let proxy_hosts = self.proxy_hosts.clone();
        Box::pin(async move {
            let addrs = resolve_storage_host(&allowance, &proxy_hosts, name.as_str()).await?;
            Ok(Box::new(addrs.into_iter()) as reqwest::dns::Addrs)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windmill_types::s3::{AzureBlobResource, GcsResource, S3Resource};

    fn allowed(allowance: &PrivateHostAllowance, host: &str, port: u16) -> bool {
        check_storage_target(allowance, &[], host, port).is_ok()
    }

    #[test]
    fn self_hosted_default_admits_private_networks_but_not_link_local() {
        let default = workspace_storage_allowance_from(None, false);
        assert!(allowed(&default, "10.1.2.3", 9000));
        assert!(allowed(&default, "127.0.0.1", 9000));
        assert!(allowed(&default, "[fd00::1]", 9000));
        assert!(allowed(&default, "8.8.8.8", 443));
        assert!(!allowed(&default, "169.254.169.254", 80));
        assert!(!allowed(&default, "[::ffff:169.254.169.254]", 80));
        assert!(!allowed(&default, "[fe80::1]", 80));
    }

    #[test]
    fn listed_ranges_never_admit_metadata_addresses() {
        for setting in ["true", "100.64.0.0/10,fd00::/8,169.254.0.0/16"] {
            let listed = workspace_storage_allowance_from(Some(setting), false);
            for host in ["169.254.169.254", "100.100.100.200", "[fd00:ec2::254]"] {
                assert!(!allowed(&listed, host, 80), "{setting}: {host}");
            }
            assert!(allowed(&listed, "100.64.1.1", 9000), "{setting}");
        }
    }

    #[test]
    fn opt_in_narrows_and_cloud_admits_public_addresses_only() {
        let cloud = workspace_storage_allowance_from(Some("true"), true);
        assert_eq!(cloud, PrivateHostAllowance::None);
        assert!(!allowed(&cloud, "10.1.2.3", 9000));
        assert!(!allowed(&cloud, "127.0.0.1", 9000));
        assert!(allowed(&cloud, "8.8.8.8", 443));

        let off = workspace_storage_allowance_from(Some("false"), false);
        assert!(!allowed(&off, "192.168.1.10", 9000));

        let listed = workspace_storage_allowance_from(Some("10.0.0.5:9000,minio:9000"), false);
        assert!(allowed(&listed, "10.0.0.5", 9000));
        assert!(!allowed(&listed, "10.0.0.5", 22));
        assert!(!allowed(&listed, "10.0.0.6", 9000));
        assert!(allowed(&listed, "minio", 9000));
        assert!(!allowed(&listed, "minio", 22));

        assert!(check_storage_target(
            &off,
            &["proxy.internal".to_string()],
            "proxy.internal",
            3128
        )
        .is_err());
    }

    #[test]
    fn request_host_is_judged_as_the_client_parses_it() {
        let off = workspace_storage_allowance_from(Some("false"), false);
        for uri in [
            "http://127.0.0.1:9000/b/k",
            "http://2130706433:9000/b/k",
            "http://127.1/b/k",
            "http://0x7f.0.0.1/b/k",
            "http://0177.0.0.1/b/k",
            "http://0xa9fea9fe/latest",
            "https://0251.0376.0251.0376/latest",
            "http://[::ffff:7f00:1]/b/k",
        ] {
            assert!(
                check_request_uri(&off, &[], uri).is_err(),
                "{uri} should be refused"
            );
        }
        assert!(check_request_uri(&off, &[], "https://8.8.8.8/b/k").is_ok());
        assert!(check_request_uri(&off, &[], "https://134744072/b/k").is_ok());

        let listed = workspace_storage_allowance_from(Some("127.0.0.1:9000"), false);
        assert!(check_request_uri(&listed, &[], "http://2130706433:9000/b/k").is_ok());
        assert!(check_request_uri(&listed, &[], "http://2130706433:22/b/k").is_err());
    }

    #[test]
    fn resources_without_their_own_credentials_are_ambient() {
        let s3 = |access_key: Option<&str>, secret_key: Option<&str>| {
            ObjectStoreResource::S3(S3Resource {
                bucket: "b".to_string(),
                region: "us-east-1".to_string(),
                endpoint: "s3.amazonaws.com".to_string(),
                use_ssl: true,
                path_style: None,
                port: None,
                access_key: access_key.map(str::to_string),
                secret_key: secret_key.map(str::to_string),
                token: None,
                expiration: None,
            })
        };
        assert!(uses_ambient_credentials(&s3(None, None)));
        assert!(uses_ambient_credentials(&s3(Some(""), Some(""))));
        assert!(uses_ambient_credentials(&s3(Some("auto"), Some("s"))));
        assert!(uses_ambient_credentials(&s3(None, Some("s"))));
        assert!(!uses_ambient_credentials(&s3(Some("k"), Some("s"))));

        let gcs = |key: &str| {
            ObjectStoreResource::Gcs(GcsResource {
                bucket: "b".to_string(),
                service_account_key: key.to_string(),
            })
        };
        assert!(uses_ambient_credentials(&gcs("{}")));
        assert!(!uses_ambient_credentials(&gcs(r#"{"private_key":"x"}"#)));

        let azure = |access_key: Option<&str>| {
            ObjectStoreResource::Azure(AzureBlobResource {
                endpoint: None,
                use_ssl: None,
                account_name: "a".to_string(),
                tenant_id: None,
                client_id: None,
                container_name: "c".to_string(),
                access_key: access_key.map(str::to_string),
                federated_token_file: Some("/var/run/token".to_string()),
            })
        };
        assert!(uses_ambient_credentials(&azure(None)));
        assert!(!uses_ambient_credentials(&azure(Some("key"))));
    }

    #[test]
    fn ambient_azure_endpoint_must_be_azure_storage_over_https() {
        let ok = |e: Option<&str>, ssl| check_ambient_azure_endpoint(e, ssl).is_ok();
        assert!(ok(None, false));
        assert!(ok(Some(""), false));
        assert!(ok(Some("https://acct.blob.core.windows.net"), false));
        assert!(ok(Some("acct.blob.core.windows.net"), true));
        assert!(ok(Some("https://acct.z12.blob.storage.azure.net/"), false));
        assert!(ok(Some("https://acct.blob.core.usgovcloudapi.net"), false));
        assert!(!ok(Some("acct.blob.core.windows.net"), false));
        assert!(!ok(Some("http://acct.blob.core.windows.net"), true));
        assert!(!ok(Some("https://attacker.example"), true));
        assert!(!ok(
            Some("https://blob.core.windows.net.attacker.example"),
            true
        ));
        assert!(!ok(Some("https://169.254.169.254"), true));
        assert!(!ok(Some("http://127.0.0.1:10000/acct"), false));
    }

    #[test]
    fn ambient_azure_account_name_cannot_move_the_host() {
        let check = |account: &str, key: Option<&str>| {
            check_workspace_storage_credentials(&ObjectStoreResource::Azure(AzureBlobResource {
                endpoint: None,
                use_ssl: None,
                account_name: account.to_string(),
                tenant_id: None,
                client_id: None,
                container_name: "c".to_string(),
                access_key: key.map(str::to_string),
                federated_token_file: None,
            }))
            .is_ok()
        };
        assert!(check("acct01", None));
        assert!(!check("attacker.example/", None));
        assert!(!check("attacker.example?", None));
        assert!(!check("attacker.example#", None));
        assert!(!check("Acct", None));
        assert!(!check("ab", None));
        // An account key signs requests instead of sending a token: not this check's concern.
        assert!(check("attacker.example/", Some("key")));
    }
}
