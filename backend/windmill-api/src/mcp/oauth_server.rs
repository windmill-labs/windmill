//! OAuth 2.0 Authorization Server for MCP (RFC 6749, 7591, 7636, 8414, 9728)

use axum::{
    extract::{Extension, Path, Query},
    response::{IntoResponse, Redirect},
    routing::{get, post},
    Form, Json, Router,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use sqlx::FromRow;
use windmill_common::{
    auth::{hash_token, TOKEN_PREFIX_LEN},
    error::{Error, Result},
    global_settings::mcp_base_url,
    min_version::MIN_VERSION_SUPPORTS_TOKEN_HASH,
    utils::rd_string,
    BASE_URL, DB,
};

use crate::db::ApiAuthed;
use windmill_mcp::{common::SESSION_SCOPE, parse_mcp_scopes};

/// Token expiration for MCP OAuth tokens (1 week in seconds)
const MCP_OAUTH_TOKEN_EXPIRATION_SECS: u64 = 7 * 24 * 60 * 60;

/// Refresh token expiration for MCP OAuth (30 days in seconds)
const MCP_OAUTH_REFRESH_TOKEN_EXPIRATION_SECS: u64 = 30 * 24 * 60 * 60;

/// RFC 8414
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AuthorizationMetadata {
    pub issuer: String,
    pub authorization_endpoint: String,
    pub token_endpoint: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub registration_endpoint: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub scopes_supported: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub response_types_supported: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub grant_types_supported: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub code_challenge_methods_supported: Option<Vec<String>>,
}

/// RFC 9728
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProtectedResourceMetadata {
    pub resource: String,
    pub authorization_servers: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub scopes_supported: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bearer_methods_supported: Option<Vec<String>>,
}

#[derive(Debug, Serialize)]
pub struct OAuthJsonError {
    pub error: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error_description: Option<String>,
}

impl OAuthJsonError {
    fn new(error: &str, description: Option<&str>) -> Self {
        Self { error: error.to_string(), error_description: description.map(|s| s.to_string()) }
    }
}

impl IntoResponse for OAuthJsonError {
    fn into_response(self) -> axum::response::Response {
        (axum::http::StatusCode::BAD_REQUEST, Json(self)).into_response()
    }
}

#[derive(Debug, Serialize)]
pub struct OAuthTokenError {
    pub error: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error_description: Option<String>,
}

impl OAuthTokenError {
    fn invalid_request(description: &str) -> Self {
        Self {
            error: "invalid_request".to_string(),
            error_description: Some(description.to_string()),
        }
    }

    fn invalid_grant(description: &str) -> Self {
        Self {
            error: "invalid_grant".to_string(),
            error_description: Some(description.to_string()),
        }
    }

    fn unsupported_grant_type(description: &str) -> Self {
        Self {
            error: "unsupported_grant_type".to_string(),
            error_description: Some(description.to_string()),
        }
    }

    fn server_error(description: &str) -> Self {
        Self { error: "server_error".to_string(), error_description: Some(description.to_string()) }
    }
}

impl IntoResponse for OAuthTokenError {
    fn into_response(self) -> axum::response::Response {
        let status = match self.error.as_str() {
            "server_error" => axum::http::StatusCode::INTERNAL_SERVER_ERROR,
            _ => axum::http::StatusCode::BAD_REQUEST,
        };
        (status, Json(self)).into_response()
    }
}

#[derive(Debug, Deserialize)]
pub struct ClientRegistrationRequest {
    pub client_name: String,
    pub redirect_uris: Vec<String>,
}

#[derive(Debug, Serialize)]
pub struct ClientRegistrationResponse {
    pub client_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub client_secret: Option<String>,
    pub client_name: String,
    pub redirect_uris: Vec<String>,
}

#[derive(Debug, Deserialize)]
pub struct AuthorizeQuery {
    pub response_type: String,
    pub client_id: String,
    pub redirect_uri: String,
    #[serde(default)]
    pub scope: Option<String>,
    #[serde(default)]
    pub state: Option<String>,
    #[serde(default)]
    pub code_challenge: Option<String>,
    #[serde(default)]
    pub code_challenge_method: Option<String>,
    #[serde(default)]
    pub resource: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct ApprovalForm {
    pub client_id: String,
    pub redirect_uri: String,
    pub scope: String,
    pub state: String,
    pub code_challenge: String,
    pub code_challenge_method: String,
    /// The token carries the approver's superadmin rights: every workspace, members or not.
    #[serde(default)]
    pub super_admin: bool,
    /// The token carries the approver's workspace admin rights. Off, it acts as a regular member.
    #[serde(default)]
    pub admin: bool,
}

#[derive(Debug, Deserialize)]
pub struct TokenRequest {
    pub grant_type: String,
    #[serde(default)]
    pub code: String,
    #[serde(default)]
    pub redirect_uri: String,
    #[serde(default)]
    pub client_id: String,
    #[serde(default)]
    pub code_verifier: Option<String>,
    #[serde(default)]
    pub refresh_token: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct TokenResponse {
    pub access_token: String,
    pub token_type: String,
    pub expires_in: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub scope: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub refresh_token: Option<String>,
}

#[allow(dead_code)]
#[derive(Debug, FromRow)]
struct OAuthClient {
    client_id: String,
    client_name: String,
    redirect_uris: Vec<String>,
}

#[allow(dead_code)]
#[derive(Debug, FromRow)]
struct AuthorizationCode {
    code: String,
    client_id: String,
    user_email: String,
    workspace_id: Option<String>,
    scopes: Vec<String>,
    redirect_uri: String,
    code_challenge: Option<String>,
    code_challenge_method: Option<String>,
    super_admin: bool,
    admin: bool,
}

#[allow(dead_code)]
#[derive(Debug, FromRow)]
struct RefreshTokenRow {
    id: i64,
    refresh_token: String,
    access_token_hash: String,
    client_id: String,
    user_email: String,
    workspace_id: Option<String>,
    scopes: Vec<String>,
    token_family: sqlx::types::Uuid,
    created_at: chrono::DateTime<chrono::Utc>,
    expires_at: chrono::DateTime<chrono::Utc>,
    used_at: Option<chrono::DateTime<chrono::Utc>>,
    revoked: bool,
    super_admin: bool,
    admin: bool,
}

/// The scopes that grant access. A protected resource advertises only these: MCP clients
/// that request every listed scope must not pick up a narrowing, which would make the
/// consent page start from a narrower access than they meant to ask for.
fn granting_scopes() -> Vec<String> {
    [
        "mcp:all",
        "mcp:favorites",
        "mcp:scripts:*",
        "mcp:flows:*",
        "mcp:endpoints:*",
    ]
    .map(String::from)
    .to_vec()
}

fn supported_scopes() -> Vec<String> {
    let mut scopes = granting_scopes();
    scopes.extend(["mcp:read_only", "mcp:read_run", "mcp:runnables_as_tools"].map(String::from));
    scopes
}

/// Splits a requested scope into its scope tokens (RFC 6749 §3.3: separated by spaces).
/// The consent page shows the scopes split on spaces alone, so any other separator or control
/// character is refused: Rust's `split_whitespace` also splits on U+0085 and tabs, which would
/// grant scope tokens the page displayed as part of another one.
fn parse_scope_param(scope: &str) -> std::result::Result<Vec<String>, &'static str> {
    if scope.bytes().any(|b| !(0x20..=0x7e).contains(&b)) {
        return Err("scope may only hold printable ASCII scope tokens separated by spaces");
    }
    Ok(scope
        .split(' ')
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .collect())
}

/// GET /.well-known/oauth-authorization-server/api/w/:workspace_id/mcp/oauth/server
///
/// `client_base_url` serves what the MCP client calls itself, `base_url` the authorization
/// endpoint the user's browser opens.
fn build_oauth_metadata(
    oauth_prefix: &str,
    base_url: &str,
    client_base_url: &str,
) -> AuthorizationMetadata {
    AuthorizationMetadata {
        issuer: format!("{}{}", client_base_url, oauth_prefix),
        authorization_endpoint: format!("{}{}/authorize", base_url, oauth_prefix),
        token_endpoint: format!("{}{}/token", client_base_url, oauth_prefix),
        registration_endpoint: Some(format!("{}/api/mcp/oauth/server/register", client_base_url)),
        scopes_supported: Some(supported_scopes()),
        response_types_supported: Some(vec!["code".to_string()]),
        grant_types_supported: Some(vec![
            "authorization_code".to_string(),
            "refresh_token".to_string(),
        ]),
        code_challenge_methods_supported: Some(vec!["S256".to_string()]),
    }
}

fn build_protected_resource_metadata(
    resource_path: &str,
    oauth_prefix: &str,
    base_url: &str,
) -> ProtectedResourceMetadata {
    // With an external issuer configured, clients sign in there: Windmill's own server keeps
    // honouring the tokens it issued, but no longer hands out new ones to MCP clients.
    let (authorization_server, scopes) = match super::external_idp::configured() {
        Some(idp) => (
            idp.issuer.clone(),
            super::external_idp::REQUESTED_SCOPES
                .split(' ')
                .map(str::to_string)
                .collect(),
        ),
        None => (format!("{}{}", base_url, oauth_prefix), granting_scopes()),
    };
    ProtectedResourceMetadata {
        resource: format!("{}{}", base_url, resource_path),
        authorization_servers: vec![authorization_server],
        scopes_supported: Some(scopes),
        bearer_methods_supported: Some(vec!["header".to_string()]),
    }
}

pub async fn workspaced_oauth_metadata(
    Path(workspace_id): Path<String>,
) -> Json<AuthorizationMetadata> {
    let base_url = BASE_URL.load();
    let oauth_prefix = format!("/api/w/{}/mcp/oauth/server", workspace_id);
    Json(build_oauth_metadata(&oauth_prefix, &base_url, &base_url))
}

/// GET /.well-known/oauth-protected-resource/api/mcp/w/:workspace_id/mcp
pub async fn protected_resource_metadata_by_path(
    Path(workspace_id): Path<String>,
) -> Json<ProtectedResourceMetadata> {
    let base_url = BASE_URL.load();
    let resource_path = format!("/api/mcp/w/{}/mcp", workspace_id);
    let oauth_prefix = format!("/api/w/{}/mcp/oauth/server", workspace_id);
    Json(build_protected_resource_metadata(
        &resource_path,
        &oauth_prefix,
        &base_url,
    ))
}

/// GET /.well-known/oauth-protected-resource/api/mcp/w/:workspace_id/mcp/*path
pub async fn protected_resource_metadata_by_toolset_path(
    Path((workspace_id, path)): Path<(String, String)>,
) -> Json<ProtectedResourceMetadata> {
    let base_url = BASE_URL.load();
    let encoded_path = path
        .trim_matches('/')
        .split('/')
        .filter(|seg| !seg.is_empty())
        .map(|seg| urlencoding::encode(seg))
        .collect::<Vec<_>>()
        .join("/");
    let resource_path = format!("/api/mcp/w/{}/mcp/{}", workspace_id, encoded_path);
    let oauth_prefix = format!("/api/w/{}/mcp/oauth/server", workspace_id);
    let mut meta = build_protected_resource_metadata(&resource_path, &oauth_prefix, &base_url);
    if super::external_idp::configured().is_none() {
        meta.scopes_supported = Some(vec![format!("mcp:toolset:{encoded_path}")]);
    }
    Json(meta)
}

/// Schemes that a browser executes as script or uses to read local content. The
/// consent page navigates the user's browser to the registered redirect_uri
/// (`window.location` / anchor `href`), so accepting any of these turns dynamic
/// client registration into a stored-XSS / token-exfiltration primitive.
const DISALLOWED_REDIRECT_URI_SCHEMES: &[&str] =
    &["javascript", "data", "vbscript", "blob", "file"];

/// Validate a dynamically-registered redirect_uri.
///
/// RFC 7591 dynamic client registration is intentionally unauthenticated for MCP
/// interoperability, so the redirect_uri is the security boundary: it must be an
/// absolute URI (RFC 6749 §3.1.2) and must not use a browser-executable scheme.
fn validate_redirect_uri(uri: &str) -> Result<()> {
    let parsed = url::Url::parse(uri).map_err(|_| {
        Error::BadRequest(format!(
            "Invalid redirect_uri (must be an absolute URI): {uri}"
        ))
    })?;
    // `url` normalizes the scheme to lowercase ASCII.
    if DISALLOWED_REDIRECT_URI_SCHEMES.contains(&parsed.scheme()) {
        return Err(Error::BadRequest(format!(
            "redirect_uri scheme '{}' is not allowed",
            parsed.scheme()
        )));
    }
    Ok(())
}

/// POST /api/mcp/oauth/server/register - dynamic client registration
pub async fn oauth_register(
    Extension(db): Extension<DB>,
    Json(req): Json<ClientRegistrationRequest>,
) -> Result<(axum::http::StatusCode, Json<ClientRegistrationResponse>)> {
    if req.redirect_uris.is_empty() {
        return Err(Error::BadRequest(
            "At least one redirect_uri is required".to_string(),
        ));
    }

    for uri in &req.redirect_uris {
        validate_redirect_uri(uri)?;
    }

    let client_id = format!("mcp-client-{}", rd_string(16));

    sqlx::query!(
        "INSERT INTO mcp_oauth_server_client (client_id, client_name, redirect_uris)
         VALUES ($1, $2, $3)",
        client_id,
        req.client_name,
        &req.redirect_uris,
    )
    .execute(&db)
    .await
    .map_err(|e| Error::InternalErr(format!("Failed to register client: {}", e)))?;

    Ok((
        axum::http::StatusCode::CREATED,
        Json(ClientRegistrationResponse {
            client_id,
            client_secret: None,
            client_name: req.client_name,
            redirect_uris: req.redirect_uris,
        }),
    ))
}

#[derive(Debug, Serialize)]
pub struct ApprovalResponse {
    pub code: String,
    pub state: Option<String>,
}

/// POST /api/w/:workspace_id/mcp/oauth/server/token - exchange code for token or refresh
pub async fn oauth_token(
    Extension(db): Extension<DB>,
    Form(req): Form<TokenRequest>,
) -> std::result::Result<Json<TokenResponse>, OAuthTokenError> {
    let db_error = |e: sqlx::Error| {
        tracing::error!("Database error issuing MCP OAuth token: {}", e);
        OAuthTokenError::server_error("Database error")
    };
    let owner = match req.grant_type.as_str() {
        "authorization_code" => sqlx::query_scalar!(
            "SELECT user_email FROM mcp_oauth_server_code WHERE code = $1",
            req.code
        )
        .fetch_optional(&db)
        .await
        .map_err(db_error)?,
        "refresh_token" => sqlx::query_scalar!(
            "SELECT user_email FROM mcp_oauth_refresh_token WHERE refresh_token = $1",
            req.refresh_token.as_deref().unwrap_or_default()
        )
        .fetch_optional(&db)
        .await
        .map_err(db_error)?,
        _ => {
            return Err(OAuthTokenError::unsupported_grant_type(
                "Supported grant types: authorization_code, refresh_token",
            ))
        }
    };
    let mut tx = db.begin().await.map_err(db_error)?;
    if let Some(email) = &owner {
        windmill_common::auth::lock_mcp_oauth_grants(&mut tx, email, false)
            .await
            .map_err(db_error)?;
    }
    let res = if req.grant_type == "authorization_code" {
        handle_authorization_code_grant(&mut tx, &req).await
    } else {
        handle_refresh_token_grant(&mut tx, &req).await
    };
    // Committed on error too, so a rejected exchange still consumes its code or refresh token.
    let committed = tx.commit().await;
    match (res, committed) {
        (Ok(res), Ok(())) => Ok(res),
        (Err(e), committed) => {
            if let Err(ce) = committed {
                tracing::error!("Failed to commit rejected MCP OAuth exchange: {}", ce);
            }
            Err(e)
        }
        (Ok(_), Err(e)) => Err(db_error(e)),
    }
}

/// Handle authorization_code grant type
async fn handle_authorization_code_grant(
    tx: &mut sqlx::PgConnection,
    req: &TokenRequest,
) -> std::result::Result<Json<TokenResponse>, OAuthTokenError> {
    let auth_code = match sqlx::query_as!(
        AuthorizationCode,
        "DELETE FROM mcp_oauth_server_code
         WHERE code = $1 AND expires_at > now()
         RETURNING code, client_id, user_email, workspace_id, scopes, redirect_uri,
                   code_challenge, code_challenge_method, super_admin, admin",
        req.code
    )
    .fetch_optional(&mut *tx)
    .await
    {
        Ok(Some(code)) => code,
        Ok(None) => {
            return Err(OAuthTokenError::invalid_grant(
                "Invalid or expired authorization code",
            ));
        }
        Err(e) => {
            tracing::error!("Database error consuming auth code: {}", e);
            return Err(OAuthTokenError::server_error("Database error"));
        }
    };

    if auth_code.client_id != req.client_id {
        return Err(OAuthTokenError::invalid_grant("client_id mismatch"));
    }

    if auth_code.redirect_uri != req.redirect_uri {
        return Err(OAuthTokenError::invalid_grant("redirect_uri mismatch"));
    }

    let challenge = auth_code.code_challenge.as_ref().ok_or_else(|| {
        OAuthTokenError::invalid_grant("Authorization code missing PKCE challenge")
    })?;

    let verifier = req
        .code_verifier
        .as_ref()
        .ok_or_else(|| OAuthTokenError::invalid_request("code_verifier is required"))?;

    let method = auth_code.code_challenge_method.as_deref().unwrap_or("S256");
    if method != "S256" {
        return Err(OAuthTokenError::invalid_grant(
            "Only S256 PKCE method is supported",
        ));
    }

    if !validate_pkce_s256(verifier, challenge) {
        return Err(OAuthTokenError::invalid_grant("Invalid code_verifier"));
    }

    let access_token = rd_string(32);
    let access_token_hash = hash_token(&access_token);
    let access_token_prefix = access_token
        .get(..TOKEN_PREFIX_LEN)
        .unwrap_or(&access_token);
    let plaintext: Option<&str> = if MIN_VERSION_SUPPORTS_TOKEN_HASH.met().await {
        None
    } else {
        Some(&access_token)
    };
    let refresh_token = rd_string(32);
    let token_family = sqlx::types::Uuid::new_v4();
    let scopes = auth_code.scopes;

    // Create access token (rejects archived workspaces inline)
    let rows = sqlx::query!(
        "INSERT INTO token (token_hash, token_prefix, token, email, label, expiration, scopes, workspace_id, super_admin, admin)
         SELECT $1::varchar, $2::varchar, $3::varchar, $4::varchar, $5::varchar, now() + ($6 || ' seconds')::interval, $7::text[], $8::varchar,
             $9::bool AND COALESCE((SELECT super_admin FROM password WHERE email = $4), false), $10::bool
         WHERE NOT EXISTS(SELECT 1 FROM workspace WHERE id = $8 AND deleted = true)",
        access_token_hash,
        access_token_prefix,
        plaintext as Option<&str>,
        auth_code.user_email,
        format!("mcp-oauth-{}", auth_code.client_id),
        MCP_OAUTH_TOKEN_EXPIRATION_SECS.to_string(),
        &scopes,
        auth_code.workspace_id,
        auth_code.super_admin,
        auth_code.admin,
    )
    .execute(&mut *tx)
    .await
    .map_err(|e| {
        tracing::error!("Failed to create access token: {}", e);
        OAuthTokenError::server_error("Failed to create access token")
    })?;
    if rows.rows_affected() == 0 {
        return Err(OAuthTokenError::invalid_grant(
            "Cannot create a token for an archived workspace",
        ));
    }

    // Create refresh token — store the hash of the access token so we can delete it later
    sqlx::query!(
        "INSERT INTO mcp_oauth_refresh_token
         (refresh_token, access_token_hash, client_id, user_email, workspace_id, scopes, token_family, expires_at, super_admin, admin)
         VALUES ($1, $2, $3, $4, $5, $6, $7, now() + ($8 || ' seconds')::interval, $9, $10)",
        refresh_token,
        access_token_hash,
        auth_code.client_id,
        auth_code.user_email,
        auth_code.workspace_id,
        &scopes,
        token_family,
        MCP_OAUTH_REFRESH_TOKEN_EXPIRATION_SECS.to_string(),
        auth_code.super_admin,
        auth_code.admin,
    )
    .execute(&mut *tx)
    .await
    .map_err(|e| {
        tracing::error!("Failed to create refresh token: {}", e);
        OAuthTokenError::server_error("Failed to create refresh token")
    })?;

    Ok(Json(TokenResponse {
        access_token,
        token_type: "Bearer".to_string(),
        expires_in: MCP_OAUTH_TOKEN_EXPIRATION_SECS,
        scope: Some(scopes.join(" ")),
        refresh_token: Some(refresh_token),
    }))
}

/// Handle refresh_token grant type with token rotation and theft detection
async fn handle_refresh_token_grant(
    tx: &mut sqlx::PgConnection,
    req: &TokenRequest,
) -> std::result::Result<Json<TokenResponse>, OAuthTokenError> {
    let refresh_token_value = req
        .refresh_token
        .as_ref()
        .ok_or_else(|| OAuthTokenError::invalid_request("refresh_token is required"))?;

    if req.client_id.is_empty() {
        return Err(OAuthTokenError::invalid_request("client_id is required"));
    }

    // Deleting the access token revokes this grant from a trigger, locking the token row and
    // then this one; take them in that same order, or a concurrent delete deadlocks.
    sqlx::query!(
        "SELECT 1 AS locked FROM token WHERE token_hash =
             (SELECT access_token_hash FROM mcp_oauth_refresh_token WHERE refresh_token = $1)
         FOR UPDATE",
        refresh_token_value
    )
    .fetch_optional(&mut *tx)
    .await
    .map_err(|e| {
        tracing::error!("Database error locking MCP access token: {}", e);
        OAuthTokenError::server_error("Database error")
    })?;

    // Atomically claim the refresh token by setting used_at in a single UPDATE.
    let token_row = match sqlx::query_as!(
        RefreshTokenRow,
        "UPDATE mcp_oauth_refresh_token
         SET used_at = now()
         WHERE refresh_token = $1
           AND client_id = $2
           AND used_at IS NULL
           AND NOT revoked
           AND expires_at > now()
         RETURNING id, refresh_token, access_token_hash, client_id, user_email, workspace_id,
                   scopes, token_family, created_at, expires_at, used_at, revoked, super_admin, admin",
        refresh_token_value,
        req.client_id
    )
    .fetch_optional(&mut *tx)
    .await
    {
        Ok(Some(row)) => row,
        Ok(None) => {
            // Check for token reuse (theft detection) and revoke family if detected
            if let Ok(Some(family)) = sqlx::query_scalar!(
                "SELECT token_family FROM mcp_oauth_refresh_token
                 WHERE refresh_token = $1 AND used_at IS NOT NULL",
                refresh_token_value
            )
            .fetch_optional(&mut *tx)
            .await
            {
                tracing::warn!("Refresh token reuse detected, revoking family {:?}", family);
                let _ = sqlx::query!(
                    "UPDATE mcp_oauth_refresh_token SET revoked = TRUE WHERE token_family = $1",
                    family
                )
                .execute(&mut *tx)
                .await;
            }
            return Err(OAuthTokenError::invalid_grant("Invalid refresh token"));
        }
        Err(e) => {
            tracing::error!("Database error claiming refresh token: {}", e);
            return Err(OAuthTokenError::server_error("Database error"));
        }
    };

    // Delete old access token using the stored hash
    sqlx::query!(
        "DELETE FROM token WHERE token_hash = $1",
        token_row.access_token_hash
    )
    .execute(&mut *tx)
    .await
    .map_err(|e| {
        tracing::error!("Failed to delete old access token: {}", e);
        OAuthTokenError::server_error("Database error")
    })?;

    // Generate new tokens
    let new_access_token = rd_string(32);
    let new_access_token_hash = hash_token(&new_access_token);
    let new_access_token_prefix = new_access_token
        .get(..TOKEN_PREFIX_LEN)
        .unwrap_or(&new_access_token);
    let new_plaintext: Option<&str> = if MIN_VERSION_SUPPORTS_TOKEN_HASH.met().await {
        None
    } else {
        Some(&new_access_token)
    };
    let new_refresh_token = rd_string(32);
    // Re-issues the grant's scopes verbatim: containment is enforced where they are written, at
    // approval and by `update_token_scopes`, so no re-check here.
    let scopes = token_row.scopes;

    // Create new access token (rejects archived workspaces inline)
    let rows = sqlx::query!(
        "INSERT INTO token (token_hash, token_prefix, token, email, label, expiration, scopes, workspace_id, super_admin, admin)
         SELECT $1::varchar, $2::varchar, $3::varchar, $4::varchar, $5::varchar, now() + ($6 || ' seconds')::interval, $7::text[], $8::varchar,
             $9::bool AND COALESCE((SELECT super_admin FROM password WHERE email = $4), false), $10::bool
         WHERE NOT EXISTS(SELECT 1 FROM workspace WHERE id = $8 AND deleted = true)",
        new_access_token_hash,
        new_access_token_prefix,
        new_plaintext as Option<&str>,
        token_row.user_email,
        format!("mcp-oauth-{}", token_row.client_id),
        MCP_OAUTH_TOKEN_EXPIRATION_SECS.to_string(),
        &scopes,
        token_row.workspace_id,
        token_row.super_admin,
        token_row.admin,
    )
    .execute(&mut *tx)
    .await
    .map_err(|e| {
        tracing::error!("Failed to create new access token: {}", e);
        OAuthTokenError::server_error("Failed to create access token")
    })?;
    if rows.rows_affected() == 0 {
        return Err(OAuthTokenError::invalid_grant(
            "Cannot create a token for an archived workspace",
        ));
    }

    // Create new refresh token (same token family for tracking) — store hash of access token
    sqlx::query!(
        "INSERT INTO mcp_oauth_refresh_token
         (refresh_token, access_token_hash, client_id, user_email, workspace_id, scopes, token_family, expires_at, super_admin, admin)
         VALUES ($1, $2, $3, $4, $5, $6, $7, now() + ($8 || ' seconds')::interval, $9, $10)",
        new_refresh_token,
        new_access_token_hash,
        token_row.client_id,
        token_row.user_email,
        token_row.workspace_id,
        &scopes,
        token_row.token_family,
        MCP_OAUTH_REFRESH_TOKEN_EXPIRATION_SECS.to_string(),
        token_row.super_admin,
        token_row.admin,
    )
    .execute(&mut *tx)
    .await
    .map_err(|e| {
        tracing::error!("Failed to create new refresh token: {}", e);
        OAuthTokenError::server_error("Failed to create refresh token")
    })?;

    Ok(Json(TokenResponse {
        access_token: new_access_token,
        token_type: "Bearer".to_string(),
        expires_in: MCP_OAUTH_TOKEN_EXPIRATION_SECS,
        scope: Some(scopes.join(" ")),
        refresh_token: Some(new_refresh_token),
    }))
}

/// Shared authorize logic — validates params, looks up client, redirects to consent page.
/// When `workspace_id` is Some, passes it to frontend; when None, passes `gateway=true`.
async fn oauth_authorize_inner(
    db: &DB,
    params: AuthorizeQuery,
    workspace_id: Option<String>,
) -> axum::response::Response {
    let client = match sqlx::query_as!(
        OAuthClient,
        "SELECT client_id, client_name, redirect_uris FROM mcp_oauth_server_client WHERE client_id = $1",
        params.client_id
    )
    .fetch_optional(db)
    .await
    {
        Ok(Some(client)) => client,
        Ok(None) => {
            return OAuthJsonError::new("invalid_client", Some("Unknown client_id"))
                .into_response();
        }
        Err(e) => {
            tracing::error!("Database error looking up client: {}", e);
            return OAuthJsonError::new("server_error", Some("Database error"))
                .into_response();
        }
    };

    if !client.redirect_uris.contains(&params.redirect_uri) {
        return OAuthJsonError::new(
            "invalid_request",
            Some("redirect_uri does not match registered URIs"),
        )
        .into_response();
    }

    if params.response_type != "code" {
        return OAuthErrorRedirect::new(
            &params.redirect_uri,
            "unsupported_response_type",
            Some("Only 'code' response type is supported"),
            params.state.as_deref(),
        )
        .into_response();
    }

    if let Err(e) = parse_scope_param(params.scope.as_deref().unwrap_or_default()) {
        return OAuthErrorRedirect::new(
            &params.redirect_uri,
            "invalid_scope",
            Some(e),
            params.state.as_deref(),
        )
        .into_response();
    }

    let code_challenge = match &params.code_challenge {
        Some(challenge) if !challenge.is_empty() => challenge.as_str(),
        _ => {
            return OAuthErrorRedirect::new(
                &params.redirect_uri,
                "invalid_request",
                Some("PKCE required: code_challenge parameter is mandatory"),
                params.state.as_deref(),
            )
            .into_response();
        }
    };

    let code_challenge_method = params.code_challenge_method.as_deref().unwrap_or("S256");

    if code_challenge_method != "S256" {
        return OAuthErrorRedirect::new(
            &params.redirect_uri,
            "invalid_request",
            Some("Invalid code_challenge_method: only 'S256' is supported"),
            params.state.as_deref(),
        )
        .into_response();
    }

    let resource = match &params.resource {
        Some(r) => r,
        None => {
            return OAuthErrorRedirect::new(
                &params.redirect_uri,
                "invalid_request",
                Some("Missing 'resource' parameter. Required for MCP audience binding."),
                params.state.as_deref(),
            )
            .into_response();
        }
    };

    // Build frontend redirect params — gateway mode vs workspace mode
    let (mode_key, mode_value) = match &workspace_id {
        Some(w_id) => ("workspace_id", w_id.as_str()),
        None => ("gateway", "true"),
    };

    let base_url = BASE_URL.load();
    let frontend_url = format!(
        "{}/oauth/mcp_authorize?{}",
        base_url,
        serde_urlencoded::to_string(&[
            (mode_key, mode_value),
            ("client_id", params.client_id.as_str()),
            ("redirect_uri", params.redirect_uri.as_str()),
            ("scope", params.scope.as_deref().unwrap_or("mcp:all")),
            ("state", params.state.as_deref().unwrap_or("")),
            ("code_challenge", code_challenge),
            ("code_challenge_method", code_challenge_method),
            ("resource", resource),
        ])
        .unwrap_or_default()
    );

    Redirect::temporary(&frontend_url).into_response()
}

/// Shared approve logic — validates form, checks membership, stores auth code.
async fn ensure_member(db: &DB, workspace_id: &str, email: &str) -> Result<()> {
    let is_member = sqlx::query_scalar!(
        "SELECT EXISTS(SELECT 1 FROM usr WHERE workspace_id = $1 AND email = $2 AND NOT disabled)",
        workspace_id,
        email
    )
    .fetch_one(db)
    .await
    .map_err(|e| Error::InternalErr(format!("Database error: {}", e)))?
    .unwrap_or(false);

    if !is_member {
        return Err(Error::NotAuthorized(format!(
            "User is not a member of workspace '{workspace_id}'"
        )));
    }
    Ok(())
}

/// `workspace_id` is the workspace the minted token is bound to; without one, the token
/// reaches what its scopes allow (`mcp:workspaces:`), or every workspace of its owner.
async fn oauth_approve_inner(
    db: &DB,
    authed: &ApiAuthed,
    workspace_id: Option<&str>,
    form: ApprovalForm,
) -> Result<Json<ApprovalResponse>> {
    // Approval is the user's consent, and the code is exchanged for a token holding only this
    // email, with no `job_id`: the checks that keep a job token to its own job would not apply
    // to it. Both approve routes reach the exchange through here.
    if authed.job_id.is_some() {
        return Err(Error::NotAuthorized(
            "A job token ($WM_TOKEN) cannot approve an MCP client. Approve it from the consent \
             page in a signed-in browser session, or with a personal token created from the \
             User settings drawer."
                .to_string(),
        ));
    }
    // The exchanged token carries no IP restriction, so approving would lift the caller's.
    if authed.allowed_ips.is_some() {
        return Err(Error::NotAuthorized(
            "A token restricted to IP addresses cannot approve an MCP client".to_string(),
        ));
    }
    // A server that predates the `admin` column mints every sign-in with admin rights, so during an
    // upgrade one approved here without them could still get them.
    if authed.admin_withheld {
        return Err(Error::NotAuthorized(
            "A token without its owner's admin rights cannot approve an MCP client".to_string(),
        ));
    }

    let caller_restricted = authed
        .scopes
        .as_deref()
        .is_some_and(|s| s.iter().any(|x| !x.starts_with("if_jobs:filter_tags:")));
    if form.super_admin {
        windmill_api_auth::require_super_admin(db, authed).await?;
        // The owner's role is not the credential's: an MCP token minted without superadmin
        // access may approve a narrower token, never one carrying that access.
        if caller_restricted {
            return Err(Error::NotAuthorized(
                "Only an interactive session can grant superadmin access".to_string(),
            ));
        }
    } else if let Some(workspace_id) = workspace_id {
        ensure_member(db, workspace_id, &authed.email).await?;
    }

    // Verify client exists and redirect_uri is registered
    let client = sqlx::query_as!(
        OAuthClient,
        "SELECT client_id, client_name, redirect_uris FROM mcp_oauth_server_client WHERE client_id = $1",
        form.client_id
    )
    .fetch_optional(db)
    .await
    .map_err(|e| Error::InternalErr(format!("Database error: {}", e)))?
    .ok_or_else(|| Error::BadRequest("Unknown client_id".to_string()))?;

    if !client.redirect_uris.contains(&form.redirect_uri) {
        return Err(Error::BadRequest(
            "Invalid redirect_uri for this client".to_string(),
        ));
    }

    if form.code_challenge.is_empty() {
        return Err(Error::BadRequest(
            "PKCE required: code_challenge is mandatory".to_string(),
        ));
    }

    if form.code_challenge_method.is_empty() {
        return Err(Error::BadRequest(
            "PKCE required: code_challenge_method is mandatory".to_string(),
        ));
    }

    if form.code_challenge_method != "S256" {
        return Err(Error::BadRequest(
            "Invalid code_challenge_method: only 'S256' is supported".to_string(),
        ));
    }

    let code = format!("mcp-code-{}", rd_string(32));

    let mut scopes =
        parse_scope_param(&form.scope).map_err(|e| Error::BadRequest(e.to_string()))?;
    if scopes.iter().any(|s| s == "mcp:all") && !scopes.iter().any(|s| s == SESSION_SCOPE) {
        scopes.push(SESSION_SCOPE.to_string());
    }
    windmill_api_auth::ensure_mcp_scopes_unmixed(Some(&scopes))?;

    // What is approved here is an MCP client's access: an empty grant would mint a token the
    // auth layer treats as unscoped (the full API), and any other scope reaches past MCP.
    if scopes.is_empty() {
        return Err(Error::BadRequest(
            "An MCP client must be granted at least one MCP (mcp:*) scope".to_string(),
        ));
    }
    if let Some(other) = scopes.iter().find(|s| !s.starts_with("mcp:")) {
        return Err(Error::BadRequest(format!(
            "An MCP client can only be granted MCP (mcp:*) scopes, not '{other}'"
        )));
    }

    // The approver's own token bounds what it may grant: a scope-restricted MCP
    // token must not approve a broader one (e.g. mcp:scripts:f/x -> mcp:all). An
    // unrestricted approver (interactive session, scopes None) grants freely,
    // which is the normal consent flow. This is the legitimate MCP-narrowing
    // path, so it uses MCP-pattern containment rather than the byte-identical
    // rule ensure_scopes_within_caller applies on the generic token endpoints.
    if caller_restricted {
        let caller_config = parse_mcp_scopes(authed.scopes.as_deref().unwrap_or(&[]))
            .map_err(|e| Error::InternalErr(format!("Failed to parse caller MCP scopes: {e}")))?;
        let requested_config = parse_mcp_scopes(&scopes)
            .map_err(|e| Error::BadRequest(format!("Failed to parse requested MCP scopes: {e}")))?;
        if !caller_config.contains(&requested_config) {
            return Err(Error::NotAuthorized(
                "Requested scopes exceed the approving token's own MCP scopes".to_string(),
            ));
        }
    }

    sqlx::query!(
        "INSERT INTO mcp_oauth_server_code
         (code, client_id, user_email, workspace_id, scopes, redirect_uri, code_challenge, code_challenge_method, super_admin, admin)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10)",
        code,
        form.client_id,
        authed.email,
        workspace_id,
        &scopes,
        form.redirect_uri,
        &form.code_challenge,
        &form.code_challenge_method,
        form.super_admin,
        form.admin,
    )
    .execute(db)
    .await
    .map_err(|e| Error::InternalErr(format!("Failed to store authorization code: {}", e)))?;

    Ok(Json(ApprovalResponse {
        code,
        state: if form.state.is_empty() {
            None
        } else {
            Some(form.state)
        },
    }))
}

/// GET /api/w/:workspace_id/mcp/oauth/server/authorize
pub async fn workspaced_oauth_authorize(
    Extension(db): Extension<DB>,
    Path(workspace_id): Path<String>,
    Query(params): Query<AuthorizeQuery>,
) -> impl IntoResponse {
    oauth_authorize_inner(&db, params, Some(workspace_id)).await
}

/// POST /api/w/:workspace_id/mcp/oauth/server/approve
pub async fn workspaced_oauth_approve(
    Extension(db): Extension<DB>,
    Path(workspace_id): Path<String>,
    authed: ApiAuthed,
    Json(form): Json<ApprovalForm>,
) -> Result<Json<ApprovalResponse>> {
    oauth_approve_inner(&db, &authed, Some(&workspace_id), form).await
}

/// PKCE validation (S256 only)
fn validate_pkce_s256(verifier: &str, challenge: &str) -> bool {
    let mut hasher = Sha256::new();
    hasher.update(verifier.as_bytes());
    let computed = base64_url_encode(&hasher.finalize());
    constant_time_eq(computed.as_bytes(), challenge.as_bytes())
}

/// Base64 URL encoding (no padding)
fn base64_url_encode(data: &[u8]) -> String {
    use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
    URL_SAFE_NO_PAD.encode(data)
}

/// Constant-time comparison
fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    a.iter().zip(b.iter()).fold(0, |acc, (x, y)| acc | (x ^ y)) == 0
}

/// Helper for OAuth error redirects
struct OAuthErrorRedirect {
    redirect_uri: String,
    error: String,
    error_description: Option<String>,
    state: Option<String>,
}

impl OAuthErrorRedirect {
    fn new(
        redirect_uri: &str,
        error: &str,
        error_description: Option<&str>,
        state: Option<&str>,
    ) -> Self {
        Self {
            redirect_uri: redirect_uri.to_string(),
            error: error.to_string(),
            error_description: error_description.map(|s| s.to_string()),
            state: state.map(|s| s.to_string()),
        }
    }
}

impl IntoResponse for OAuthErrorRedirect {
    fn into_response(self) -> axum::response::Response {
        let mut url = format!("{}?error={}", self.redirect_uri, self.error);
        if let Some(desc) = &self.error_description {
            url.push_str(&format!("&error_description={}", urlencoding::encode(desc)));
        }
        if let Some(state) = &self.state {
            url.push_str(&format!("&state={}", state));
        }
        Redirect::temporary(&url).into_response()
    }
}

// ── Gateway (workspace-agnostic) OAuth handlers ──
// Thin wrappers that delegate to the shared inner functions above.

pub async fn gateway_oauth_metadata() -> Json<AuthorizationMetadata> {
    let base_url = BASE_URL.load();
    Json(build_oauth_metadata(
        "/api/mcp/gateway/oauth/server",
        &base_url,
        &mcp_base_url(),
    ))
}

pub async fn gateway_protected_resource_metadata() -> Json<ProtectedResourceMetadata> {
    Json(build_protected_resource_metadata(
        "/api/mcp/gateway",
        "/api/mcp/gateway/oauth/server",
        &mcp_base_url(),
    ))
}

/// GET /.well-known/oauth-protected-resource/api/mcp
pub async fn gateway_session_protected_resource_metadata() -> Json<ProtectedResourceMetadata> {
    Json(build_protected_resource_metadata(
        "/api/mcp",
        "/api/mcp/gateway/oauth/server",
        &mcp_base_url(),
    ))
}

/// GET /api/mcp/gateway/oauth/server/authorize — gateway mode (no workspace in path)
pub async fn gateway_oauth_authorize(
    Extension(db): Extension<DB>,
    Query(params): Query<AuthorizeQuery>,
) -> impl IntoResponse {
    oauth_authorize_inner(&db, params, None).await
}

/// POST /api/mcp/gateway/oauth/server/approve — the workspaces come from the JSON body
pub async fn gateway_oauth_approve(
    Extension(db): Extension<DB>,
    authed: ApiAuthed,
    Json(form): Json<GatewayApprovalForm>,
) -> Result<Json<ApprovalResponse>> {
    let mut scope = form.scope;
    let mut workspace_ids = form.workspace_ids;
    if workspace_ids.is_empty() {
        workspace_ids.extend(form.workspace_id);
    }
    // A selection of scripts and flows names paths, which only mean something in one workspace.
    let requested = parse_scope_param(&scope).map_err(|e| Error::BadRequest(e.to_string()))?;
    if !requested.iter().any(|s| s == "mcp:all") && (form.all_workspaces || workspace_ids.len() > 1)
    {
        return Err(Error::BadRequest(
            "Selected scripts and flows come from one workspace: pick one".to_string(),
        ));
    }
    let workspace_id = if form.all_workspaces {
        None
    } else {
        match workspace_ids.as_slice() {
            [] => {
                return Err(Error::BadRequest(
                    "Pick at least one workspace, or all of them".to_string(),
                ))
            }
            [only] => Some(only.as_str()),
            several => {
                if !form.super_admin {
                    for workspace_id in several {
                        ensure_member(&db, workspace_id, &authed.email).await?;
                    }
                }
                scope.push_str(&format!(" mcp:workspaces:{}", several.join(",")));
                None
            }
        }
    };
    oauth_approve_inner(
        &db,
        &authed,
        workspace_id,
        ApprovalForm {
            client_id: form.client_id,
            redirect_uri: form.redirect_uri,
            scope,
            state: form.state,
            code_challenge: form.code_challenge,
            code_challenge_method: form.code_challenge_method,
            super_admin: form.super_admin,
            admin: form.admin,
        },
    )
    .await
}

#[derive(Debug, Serialize)]
pub struct RegisteredClient {
    client_id: String,
    client_name: String,
    redirect_uris: Vec<String>,
    created_at: chrono::DateTime<chrono::Utc>,
}

/// GET /api/mcp/gateway/oauth/server/client/:client_id — what the consent page shows: the
/// authorization URL's own copy of the client name is the client's to choose.
pub async fn get_registered_client(
    Extension(db): Extension<DB>,
    _authed: ApiAuthed,
    Path(client_id): Path<String>,
) -> Result<Json<RegisteredClient>> {
    let client = sqlx::query_as!(
        RegisteredClient,
        "SELECT client_id, client_name, redirect_uris, created_at FROM mcp_oauth_server_client
         WHERE client_id = $1",
        client_id
    )
    .fetch_optional(&db)
    .await?
    .ok_or_else(|| Error::NotFound("Unknown client_id".to_string()))?;
    Ok(Json(client))
}

/// Gateway approval form — same as ApprovalForm, plus the workspaces the token reaches:
/// one binds the token to it, several are listed in its scopes.
#[derive(Debug, Deserialize)]
pub struct GatewayApprovalForm {
    pub client_id: String,
    pub redirect_uri: String,
    pub scope: String,
    pub state: String,
    pub code_challenge: String,
    pub code_challenge_method: String,
    #[serde(default)]
    pub workspace_ids: Vec<String>,
    /// The single workspace a consent page loaded before `workspace_ids` existed sends.
    #[serde(default)]
    pub workspace_id: Option<String>,
    /// Every workspace the user is a member of, including ones they join later.
    #[serde(default)]
    pub all_workspaces: bool,
    #[serde(default)]
    pub super_admin: bool,
    #[serde(default)]
    pub admin: bool,
}

// ── Router constructors ──

/// Mounted at /api/mcp/oauth/server
pub fn global_service() -> Router {
    Router::new().route("/register", post(oauth_register))
}

/// Workspace-scoped OAuth endpoints that don't require authentication
/// Mounted at /api/w/:workspace_id/mcp/oauth/server (outside authenticated section)
pub fn workspaced_unauthed_service() -> Router {
    Router::new()
        .route("/authorize", get(workspaced_oauth_authorize))
        .route("/token", post(oauth_token))
}

/// Workspace-scoped OAuth endpoints that require authentication
/// Mounted at /api/w/:workspace_id/mcp/oauth/server (inside authenticated section)
pub fn workspaced_authed_service() -> Router {
    Router::new().route("/approve", post(workspaced_oauth_approve))
}

/// Gateway OAuth endpoints that don't require authentication
/// Mounted at /api/mcp/gateway/oauth/server (outside authenticated section)
pub fn gateway_unauthed_service() -> Router {
    Router::new()
        .route("/authorize", get(gateway_oauth_authorize))
        .route("/token", post(oauth_token))
}

/// Gateway OAuth endpoints that require authentication
/// Mounted at /api/mcp/gateway/oauth/server (inside authenticated section)
pub fn gateway_authed_service() -> Router {
    Router::new()
        .route("/approve", post(gateway_oauth_approve))
        .route("/client/{client_id}", get(get_registered_client))
        .route(
            "/workspace_access",
            get(super::role_access::list_workspace_access),
        )
}

#[cfg(test)]
mod tests {
    use super::{build_oauth_metadata, parse_scope_param, validate_redirect_uri};

    #[test]
    fn scope_param_splits_on_spaces_only() {
        assert_eq!(
            parse_scope_param(" mcp:scripts:f/x/*  mcp:runnables_as_tools ").unwrap(),
            vec!["mcp:scripts:f/x/*", "mcp:runnables_as_tools"]
        );
        assert_eq!(parse_scope_param("").unwrap(), Vec::<String>::new());
        for scope in [
            "mcp:scripts:f/x/*\u{85}mcp:all",
            "mcp:scripts:f/x/*\tmcp:all",
            "mcp:scripts:f/x/*\nmcp:all",
            "mcp:scripts:f/x/*\u{a0}mcp:all",
            "mcp:scripts:f/x/*\u{2028}mcp:all",
        ] {
            assert!(
                parse_scope_param(scope).is_err(),
                "expected {scope:?} to be refused"
            );
        }
    }

    #[test]
    fn authorization_endpoint_stays_on_base_url() {
        let m = build_oauth_metadata(
            "/api/mcp/gateway/oauth/server",
            "https://private.corp",
            "https://mcp.example.com",
        );
        assert_eq!(
            m.issuer,
            "https://mcp.example.com/api/mcp/gateway/oauth/server"
        );
        assert_eq!(
            m.token_endpoint,
            "https://mcp.example.com/api/mcp/gateway/oauth/server/token"
        );
        assert_eq!(
            m.registration_endpoint.as_deref(),
            Some("https://mcp.example.com/api/mcp/oauth/server/register")
        );
        assert_eq!(
            m.authorization_endpoint,
            "https://private.corp/api/mcp/gateway/oauth/server/authorize"
        );
    }

    #[test]
    fn accepts_legitimate_redirect_uris() {
        for uri in [
            "https://app.example.com/oauth/callback",
            "http://localhost:9876/callback",
            "http://127.0.0.1:33418/oauth/callback",
            // Native/editor MCP clients use private-use URI schemes (RFC 8252).
            "vscode://anthropic.claude/oauth/callback",
            "cursor://anysphere.cursor/callback",
        ] {
            assert!(
                validate_redirect_uri(uri).is_ok(),
                "expected {uri} to be accepted"
            );
        }
    }

    #[test]
    fn rejects_browser_executable_and_relative_redirect_uris() {
        for uri in [
            // GHSA-q9xg-f2v2-695g: stored-XSS / token exfiltration via consent page.
            "javascript:fetch('/api/w/admins/tokens/create',{method:'POST'})//",
            "JavaScript:alert(document.domain)",
            "data:text/html,<script>alert(1)</script>",
            "vbscript:msgbox(1)",
            "blob:https://example.com/uuid",
            "file:///etc/passwd",
            // Not an absolute URI (RFC 6749 §3.1.2).
            "/relative/callback",
            "not a uri",
        ] {
            assert!(
                validate_redirect_uri(uri).is_err(),
                "expected {uri} to be rejected"
            );
        }
    }
}
