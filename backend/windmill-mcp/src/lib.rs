//! Windmill MCP (Model Context Protocol) implementation
//!
//! This crate provides:
//! - MCP client for connecting to external MCP servers (used by AI agents)
//! - Common types and utilities for MCP implementations
//! - MCP server types (when `server` feature is enabled)
//! - OAuth support (when `auth` feature is enabled)

// Common types and utilities module
pub mod common;

// Client module
pub mod client;

// Re-export common types at crate root for convenience
pub use common::{
    convert_schema_to_schema_type, is_resource_allowed, parse_mcp_scopes, transform_hub_path,
    transform_path, FlowInfo, HubResponse, HubScriptInfo, ItemSchema, McpScopeConfig, ResourceInfo,
    ResourceType, SchemaType, ScriptInfo, ToolableItem, WorkspaceId,
};

// Re-export client types at crate root for backward compatibility
pub use client::{McpClient, McpResource, McpToolSource};

// Re-export rmcp types for client usage
pub use rmcp::model::Tool as McpTool;

// Server module (when server feature is enabled)
#[cfg(feature = "server")]
pub mod server;

// MCP OAuth client registration (when auth feature is enabled)
#[cfg(feature = "auth")]
pub mod client_registration;

// Re-export rmcp auth types when auth feature is enabled
#[cfg(feature = "auth")]
pub mod oauth {
    //! Re-exports of rmcp auth and oauth2 types for MCP OAuth implementations

    use std::{sync::Arc, time::Duration};

    use oauth2::{http, HttpRequest, HttpResponse};
    pub use rmcp::transport::auth::AuthorizationMetadata;
    use rmcp::transport::auth::{
        AuthorizationManager, AuthorizationMetadataSource, OAuthHttpClient, OAuthHttpClientFuture,
        OAuthHttpRequest,
    };
    use windmill_common::ssrf::{
        mcp_server_allowance, mcp_ssrf_error_message, validate_url_for_ssrf_allowing,
        PrivateHostAllowance,
    };

    const DEFAULT_OAUTH_HTTP_TIMEOUT: Duration = Duration::from_secs(30);
    const MAX_DISCOVERY_RESPONSE_BYTES: usize = 1024 * 1024;

    /// Checks and pins every discovery request, not only those to the MCP server: its
    /// metadata names further URLs to fetch, on hosts of its choosing. rmcp checks only
    /// the host strings of those, and its own resolver filter ignores
    /// `ALLOW_PRIVATE_MCP_SERVER_URLS`.
    struct DiscoveryHttpClient {
        allowance: PrivateHostAllowance,
    }

    impl DiscoveryHttpClient {
        async fn send(&self, request: HttpRequest) -> anyhow::Result<HttpResponse> {
            let target =
                validate_url_for_ssrf_allowing(&request.uri().to_string(), &self.allowance)
                    .await
                    .map_err(|e| anyhow::anyhow!(mcp_ssrf_error_message(&e)))?;
            let mut response = no_redirect_http_client_pinned(&target)?
                .execute(request.try_into()?)
                .await?;

            let mut builder = http::Response::builder()
                .status(response.status())
                .version(response.version());
            for (name, value) in response.headers() {
                builder = builder.header(name, value);
            }
            let mut body = Vec::new();
            while let Some(chunk) = response.chunk().await? {
                if body.len() + chunk.len() > MAX_DISCOVERY_RESPONSE_BYTES {
                    anyhow::bail!("response exceeds {MAX_DISCOVERY_RESPONSE_BYTES} bytes");
                }
                body.extend_from_slice(&chunk);
            }
            Ok(builder.body(body)?)
        }
    }

    impl OAuthHttpClient for DiscoveryHttpClient {
        /// Never follows a redirect, whatever the request's policy: its target is unchecked.
        fn execute(&self, request: OAuthHttpRequest) -> OAuthHttpClientFuture<'_> {
            Box::pin(async move { self.send(request.request).await.map_err(Into::into) })
        }
    }

    /// Discover the MCP server's OAuth metadata, refusing endpoints the server
    /// never advertised.
    ///
    /// When a server publishes no metadata at all, rmcp's `resolve_metadata`
    /// falls back to inventing `/authorize`, `/token` and `/register` on the
    /// server's own host. Dynamic client registration and the token exchange
    /// both carry secrets, so they must only ever reach endpoints the server
    /// actually published — a guessed path would send them somewhere the
    /// operator never designated as an authorization server.
    pub async fn discover_authorization_metadata(
        mcp_server_url: &str,
    ) -> anyhow::Result<AuthorizationMetadata> {
        discover_allowing(mcp_server_url, mcp_server_allowance()).await
    }

    async fn discover_allowing(
        mcp_server_url: &str,
        allowance: PrivateHostAllowance,
    ) -> anyhow::Result<AuthorizationMetadata> {
        let manager = AuthorizationManager::new_with_oauth_http_client(
            mcp_server_url,
            Arc::new(DiscoveryHttpClient { allowance }),
        )
        .await?;
        let resolution = manager.resolve_metadata().await?;
        if resolution.source == AuthorizationMetadataSource::LegacyEndpointFallback {
            anyhow::bail!("MCP server does not publish OAuth authorization metadata");
        }
        Ok(resolution.metadata)
    }

    pub fn no_redirect_http_client() -> Result<reqwest::Client, reqwest::Error> {
        no_redirect_http_client_with_timeout(DEFAULT_OAUTH_HTTP_TIMEOUT)
    }

    pub(crate) fn no_redirect_http_client_with_timeout(
        timeout: Duration,
    ) -> Result<reqwest::Client, reqwest::Error> {
        reqwest::Client::builder()
            .timeout(timeout)
            .redirect(reqwest::redirect::Policy::none())
            .build()
    }

    /// Like [`no_redirect_http_client`], but pins DNS to the address the SSRF
    /// guard validated for the request URL so the connect cannot rebind to an
    /// internal IP after the check (TOCTOU). The OAuth DCR/discovery/token
    /// requests target author-controlled URLs and carry secrets, so they must
    /// go through this rather than the unpinned client. Empty `addrs` (IP literal,
    /// or a host ALLOW_PRIVATE_MCP_SERVER_URLS allows by name or by `true`) leaves
    /// resolution untouched.
    pub fn no_redirect_http_client_pinned(
        target: &windmill_common::ssrf::ValidatedTarget,
    ) -> Result<reqwest::Client, reqwest::Error> {
        let mut builder = reqwest::Client::builder()
            .timeout(DEFAULT_OAUTH_HTTP_TIMEOUT)
            .redirect(reqwest::redirect::Policy::none());
        if !target.addrs.is_empty() {
            builder = builder.resolve_to_addrs(&target.host, &target.addrs);
        }
        builder.build()
    }

    // Re-export oauth2 types needed for MCP OAuth flow
    pub use oauth2::{
        basic::BasicClient, AuthUrl, ClientId, ClientSecret, CsrfToken, PkceCodeChallenge,
        RedirectUrl, Scope, TokenUrl,
    };

    #[cfg(test)]
    mod tests {
        use super::*;
        use std::{
            io::Read,
            net::TcpListener,
            thread,
            time::{Duration, Instant},
        };

        #[tokio::test]
        async fn no_redirect_http_client_times_out_stalled_responses() {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let addr = listener.local_addr().unwrap();

            let handle = thread::spawn(move || {
                if let Ok((mut stream, _)) = listener.accept() {
                    let _ = stream.set_read_timeout(Some(Duration::from_millis(200)));
                    let mut buffer = [0; 1024];
                    let _ = stream.read(&mut buffer);
                    thread::sleep(Duration::from_millis(300));
                }
            });

            let client = no_redirect_http_client_with_timeout(Duration::from_millis(50)).unwrap();
            let started = Instant::now();
            let err = client
                .get(format!("http://{addr}/stall"))
                .send()
                .await
                .expect_err("stalled response should time out");

            assert!(err.is_timeout(), "expected timeout error, got: {err}");
            assert!(
                started.elapsed() < Duration::from_secs(2),
                "stalled request should fail promptly"
            );

            handle.join().unwrap();
        }

        /// Allowing the MCP server's private host must not allow the others its metadata names.
        #[tokio::test]
        async fn discovery_request_to_another_private_host_is_not_sent() {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            listener.set_nonblocking(true).unwrap();
            let port = listener.local_addr().unwrap().port();

            let (allowance, _) = PrivateHostAllowance::parse("mcp.internal");
            let request = http::Request::get(format!("http://localhost:{port}/any?path=1"))
                .body(Vec::new())
                .unwrap();
            let err = DiscoveryHttpClient { allowance }
                .send(request)
                .await
                .expect_err("a host resolving to loopback must be refused");

            assert!(err.to_string().contains("private"), "unexpected: {err}");
            assert!(listener.accept().is_err(), "the request reached the host");
        }

        /// A server publishing no OAuth metadata must be rejected, not have its
        /// endpoints guessed: rmcp's own fallback would invent `/authorize`,
        /// `/token` and `/register` on that host, and DCR and the token exchange
        /// send secrets to whatever comes back.
        #[tokio::test]
        async fn discovery_refuses_endpoints_the_server_never_published() {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let addr = listener.local_addr().unwrap();

            let handle = thread::spawn(move || {
                // Every discovery probe 404s, which is what a plain MCP server
                // with no authorization server looks like.
                while let Ok((mut stream, _)) = listener.accept() {
                    let mut buffer = [0u8; 2048];
                    let _ = stream.read(&mut buffer);
                    let _ = std::io::Write::write_all(
                        &mut stream,
                        b"HTTP/1.1 404 Not Found\r\ncontent-length: 0\r\nconnection: close\r\n\r\n",
                    );
                }
            });

            let (allowance, _) = PrivateHostAllowance::parse(&addr.to_string());
            let err = discover_allowing(&format!("http://{addr}/mcp"), allowance)
                .await
                .expect_err("must not fall back to guessed endpoints");
            assert!(
                err.to_string().contains("does not publish OAuth"),
                "unexpected error: {err}"
            );

            drop(handle);
        }
    }
}
