use std::collections::HashMap;

use windmill_common::azure_workload_identity::{azure_ai_access_token, WORKLOAD_IDENTITY_PASSWORD};
use windmill_common::error::Result;

use crate::ai_providers::{AIPlatform, AIProvider};
use crate::request_overrides::RequestOverrides;
use crate::vertex_workload_identity::VertexWorkloadIdentity;

/// Resolved provider credentials shared by API proxy and worker execution.
///
/// Raw API resources and worker agent payloads convert into this shape at their
/// execution boundaries. Request-specific state such as the selected model stays
/// outside this type.
#[derive(Clone, Debug)]
pub struct ProviderCredentials {
    pub provider: AIProvider,
    pub base_url: String,
    pub api_key: Option<String>,
    pub access_token: Option<String>,
    pub organization_id: Option<String>,
    pub user: Option<String>,
    pub region: Option<String>,
    pub aws_access_key_id: Option<String>,
    pub aws_secret_access_key: Option<String>,
    pub aws_session_token: Option<String>,
    /// AWS IAM role to assume through Windmill's OIDC provider. Only consulted
    /// when no bearer key and no explicit IAM keys are set — see
    /// [`crate::ai_bedrock::bedrock_oidc_role_to_assume`]. The API proxy
    /// exchanges it for temporary keys before it builds the request; the worker
    /// exchanges it at the Bedrock call, because only the API can sign an OIDC
    /// token.
    ///
    /// The two paths therefore present different tokens to AWS: the proxy a
    /// workspace claim with `sub = "<email>::<workspace>"`, the worker the job
    /// claim `/oidc/token` issues, `sub = "<email>::<path>::<flow_path>::<workspace>"`.
    /// A role trust policy that conditions on `sub` has to admit both, or only
    /// one of the copilot and the AI agent step will be able to assume the role.
    pub oidc_role_arn: Option<String>,
    /// Anthropic Workload Identity Federation settings, from an `anthropic_federated`
    /// resource. The API proxy exchanges an OIDC token minted for the requesting
    /// user for a short-lived access token, which then goes out as `access_token`.
    pub anthropic_federation: Option<AnthropicFederation>,
    /// Google Cloud Workload Identity Federation settings, from a `vertex_ai_federated`
    /// resource. The OIDC token is exchanged for a Google access token, sent as
    /// the Vertex bearer token: by the API proxy for the requesting user, by the
    /// worker for the job.
    pub vertex_workload_identity: Option<VertexWorkloadIdentity>,
    pub platform: AIPlatform,
    pub custom_headers: HashMap<String, String>,
    /// Set only for Custom AI, whose OpenAI-compatible endpoints differ in body fields.
    pub request_overrides: RequestOverrides,
    /// The base URL is this instance's own AI proxy, built from the worker's configured API
    /// address rather than from anything a user typed, so it skips the private-address check
    /// that guards provider URLs.
    pub windmill_ai_proxy: bool,
    /// Whether the instance's `AI_HTTP_HEADERS` go with the request: only when the base URL is
    /// one the instance chose (its AI settings, or a provider's default address), never a URL a
    /// user wrote into a resource, which would hand those headers to any host.
    pub instance_headers: bool,
}

impl ProviderCredentials {
    /// The Entra ID token an Azure resource authenticates with when its API key is
    /// `ms_entraid`, to go out as `access_token`; `None` for any other resource. Cached per
    /// process and renewed near expiry, so ask for it on every request rather than keeping it.
    pub async fn azure_workload_identity_token(&self) -> Result<Option<String>> {
        let requested = matches!(
            self.provider,
            AIProvider::AzureOpenAI | AIProvider::AzureFoundry
        ) && self.api_key.as_deref().map(str::trim)
            == Some(WORKLOAD_IDENTITY_PASSWORD);
        if !requested {
            return Ok(None);
        }
        Ok(Some(azure_ai_access_token(&self.base_url).await?))
    }
}

/// The identifiers a Claude Console federation rule needs in a token exchange.
/// None of them is a secret: what authorises the exchange is the OIDC token.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct AnthropicFederation {
    pub federation_rule_id: String,
    pub organization_id: String,
    pub service_account_id: String,
    /// Required by Anthropic only when the rule is enabled in several workspaces.
    pub workspace_id: Option<String>,
}
