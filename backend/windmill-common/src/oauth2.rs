/*
 * Author: Ruben Fiszel
 * Copyright: Windmill Labs, Inc 2022
 * This file and its contents are licensed under the AGPLv3 License.
 * Please see the included NOTICE for copyright information and
 * LICENSE-AGPL for a copy of the license.
 */

use std::sync::atomic::AtomicBool;

use hmac::Hmac;
use serde::Serialize;
use sha2::Sha256;

pub type HmacSha256 = Hmac<Sha256>;

pub const WORKSPACE_SLACK_BOT_TOKEN_PATH: &str = "f/slack_bot/bot_token";

pub const GLOBAL_SLACK_BOT_TOKEN_PATH: &str = "f/slack_bot/global_bot_token";

pub const GLOBAL_TEAMS_BOT_TOKEN_PATH: &str = "f/teams_bot/global_bot_token";

pub const GLOBAL_TEAMS_API_TOKEN_PATH: &str = "f/teams_bot/global_api_token";

/// Key under the `oauths` setting holding the Teams Entra app (id, secret, tenant). One app
/// serves the Enterprise bot and Graph connect for the `ms_teams` resource type.
pub const TEAMS_OAUTH_KEY: &str = "ms_teams";

/// Pre-rename key for the same entry. The 20261016120000 migration copies it to `ms_teams`
/// and keeps it so servers still on the old version work during a rolling upgrade.
/// TODO: drop this fallback once every supported version reads `ms_teams`.
pub const LEGACY_TEAMS_OAUTH_KEY: &str = "teams";
lazy_static::lazy_static! {

    pub static ref REQUIRE_PREEXISTING_USER_FOR_OAUTH: AtomicBool = AtomicBool::new(std::env::var("REQUIRE_PREEXISTING_USER_FOR_OAUTH")
        .ok()
        .and_then(|x| x.parse::<bool>().ok())
        .unwrap_or(false));

    /// Domain to append to emails missing a domain during external login (OAuth/SAML).
    /// If set, emails without '@' will have '@{LOGIN_DOMAIN}' appended.
    /// Example: LOGIN_DOMAIN=example.com transforms "john" to "john@example.com"
    pub static ref LOGIN_DOMAIN: Option<String> = std::env::var("LOGIN_DOMAIN").ok();

}

/// Normalize an email from external login by appending LOGIN_DOMAIN if the email is missing a domain.
/// Returns the email lowercased.
pub fn normalize_external_email(email: &str) -> String {
    let email = email.trim();
    if email.contains('@') {
        email.to_lowercase()
    } else if let Some(domain) = LOGIN_DOMAIN.as_ref() {
        format!("{}@{}", email, domain).to_lowercase()
    } else {
        email.to_lowercase()
    }
}

/// Sign-in hosts of the Entra ID clouds. A login entry whose authorize URL is on one of them
/// is a Microsoft login whatever its key; one elsewhere (Azure AD B2C, a proxy) is not, even
/// keyed `microsoft`, since its authority need not be an Entra tenant.
const ENTRA_LOGIN_HOSTS: &[&str] = &[
    "login.microsoftonline.com",
    "login.microsoft.com",
    "login.windows.net",
    "login.microsoftonline.us",
    "login.chinacloudapi.cn",
    "login.partner.microsoftonline.cn",
    "login.microsoftonline.de",
];

/// Entra authorities that name no tenant.
const ENTRA_SHARED_AUTHORITIES: &[&str] = &["common", "organizations", "consumers"];

pub const ENTRA_TENANT_REQUIRED: &str = "Microsoft login needs a named Entra tenant: set the \
     Tenant ID to the Directory (tenant) ID shown on the Overview page of the app registration in \
     the Azure portal (it goes in the login URLs, login.microsoftonline.com/<tenant id>/...). To \
     admit several tenants, enter their IDs separated by commas (stored as `allowed_tenants`)";

/// Which Entra tenants a Microsoft login admits.
#[derive(Debug, Clone, PartialEq)]
pub struct EntraTenancy {
    /// First path segment of the authorize URL, lowercased: a tenant id, a verified domain of
    /// the tenant, or one of the shared authorities.
    pub authority: String,
    /// `allowed_tenants`, lowercased. When non-empty, the ID token's `tid` must be one of them.
    pub allowed: Vec<String>,
}

/// What the callback compares an ID token's `tid` with.
#[derive(Debug, Clone, PartialEq)]
pub enum EntraExpectedTenants {
    /// These tenant ids.
    Ids(Vec<String>),
    /// The tenant whose verified domain names the authority; its id comes from the
    /// authority's OpenID discovery document.
    Domain(String),
    /// No tenant is named (a configuration saved before tenants were required).
    Unbounded,
}

impl EntraTenancy {
    fn is_shared_authority(&self) -> bool {
        ENTRA_SHARED_AUTHORITIES.contains(&self.authority.as_str())
    }

    /// Neither the URLs nor `allowed_tenants` name a tenant.
    pub fn names_no_tenant(&self) -> bool {
        self.allowed.is_empty() && self.is_shared_authority()
    }

    pub fn expected_tenants(&self) -> EntraExpectedTenants {
        if !self.allowed.is_empty() {
            EntraExpectedTenants::Ids(self.allowed.clone())
        } else if self.is_shared_authority() {
            EntraExpectedTenants::Unbounded
        } else if is_entra_tenant_id(&self.authority) {
            EntraExpectedTenants::Ids(vec![self.authority.clone()])
        } else {
            EntraExpectedTenants::Domain(self.authority.clone())
        }
    }
}

/// A tenant id in its usual form, a hyphenated GUID.
pub fn is_entra_tenant_id(s: &str) -> bool {
    s.len() == 36 && uuid::Uuid::parse_str(s).is_ok()
}

fn first_path_segment(url: &url::Url) -> Option<String> {
    url.path_segments()?
        .next()
        .filter(|s| !s.is_empty())
        .map(|s| s.to_lowercase())
}

/// The tenancy of a login entry, `None` when it is not a Microsoft login: its authorize URL is
/// not on an Entra sign-in host.
pub fn entra_login_tenancy(
    auth_url: &str,
    allowed_tenants: Option<&[String]>,
) -> Option<EntraTenancy> {
    let url = url::Url::parse(auth_url).ok();
    let entra_host = url
        .as_ref()
        .and_then(|u| u.host_str())
        .is_some_and(|h| ENTRA_LOGIN_HOSTS.contains(&h.to_lowercase().as_str()));
    if !entra_host {
        return None;
    }
    Some(EntraTenancy {
        authority: url
            .as_ref()
            .and_then(first_path_segment)
            .unwrap_or_default(),
        allowed: allowed_tenants
            .unwrap_or_default()
            .iter()
            .map(|t| t.trim().to_lowercase())
            .filter(|t| !t.is_empty())
            .collect(),
    })
}

/// The registry's own Microsoft login URLs, used by an entry without a `login_config`.
fn registry_login_auth_url(name: &str) -> Option<String> {
    static REGISTRY: std::sync::LazyLock<serde_json::Value> = std::sync::LazyLock::new(|| {
        serde_json::from_str(include_str!("../../oauth_login.json")).unwrap_or_default()
    });
    REGISTRY
        .get(name)?
        .get("auth_url")?
        .as_str()
        .map(str::to_string)
}

fn entry_entra_tenancy(name: &str, entry: &serde_json::Value) -> Option<EntraTenancy> {
    let login_config = entry.get("login_config").filter(|c| !c.is_null());
    let auth_url = match login_config {
        Some(c) => c.get("auth_url")?.as_str()?.to_string(),
        None => registry_login_auth_url(name)?,
    };
    let allowed: Option<Vec<String>> = entry
        .get("allowed_tenants")
        .and_then(|v| serde_json::from_value(v.clone()).ok());
    entra_login_tenancy(&auth_url, allowed.as_deref())
}

/// Why the app-level token of an `oauths` entry may not be saved, `None` when it may. One already
/// stored in `previous` is left alone, so it does not block saving the rest of the entry.
pub fn slack_app_token_problem(
    name: &str,
    entry: &serde_json::Value,
    previous: Option<&serde_json::Value>,
) -> Option<&'static str> {
    let token = entry.get("app_token").filter(|_| name == "slack")?;
    if token.is_null() || previous.and_then(|p| p.get("app_token")) == Some(token) {
        return None;
    }
    let valid = token
        .as_str()
        .is_some_and(|t| t.is_empty() || t.starts_with("xapp-"));
    (!valid).then_some(
        "an app-level token starts with xapp-: generate one with the connections:write scope \
         under Basic Information in the app's settings",
    )
}

/// Why an `oauths` entry may not be saved as a Microsoft login, `None` when it may (or is not
/// one). An entry that already named no tenant in `previous` keeps that shape until it is
/// given one; a new entry, or one that named a tenant, must name one.
pub fn entra_login_entry_problem(
    name: &str,
    entry: &serde_json::Value,
    previous: Option<&serde_json::Value>,
) -> Option<String> {
    let tenancy = entry_entra_tenancy(name, entry)?;
    if let Some(bad) = tenancy.allowed.iter().find(|t| !is_entra_tenant_id(t)) {
        return Some(format!(
            "allowed_tenants takes Directory (tenant) IDs, which are GUIDs such as \
             00000000-0000-0000-0000-000000000000; got {bad:?}"
        ));
    }
    let token_authority = entry
        .get("login_config")
        .and_then(|c| c.get("token_url"))
        .and_then(|u| u.as_str())
        .and_then(|u| url::Url::parse(u).ok())
        .and_then(|u| first_path_segment(&u));
    if let Some(token_authority) = token_authority {
        if token_authority != tenancy.authority {
            return Some(format!(
                "the authorize URL names tenant {:?} but the token URL names {token_authority:?}; \
                 both must name the same tenant",
                tenancy.authority
            ));
        }
    }
    let previously_unbounded = previous
        .and_then(|p| entry_entra_tenancy(name, p))
        .is_some_and(|t| t.names_no_tenant());
    (tenancy.names_no_tenant() && !previously_unbounded).then(|| ENTRA_TENANT_REQUIRED.to_string())
}

/// Whether the claims of an Entra ID token belong to one of `expected` tenant ids: `tid` is
/// one of them, and the issuer, when present, is that tenant's
/// (`https://<host>/<tid>/v2.0`, or `https://sts.windows.net/<tid>/` for v1 tokens).
pub fn entra_claims_tenant(
    claims: &serde_json::Value,
    expected: &[String],
) -> Result<String, String> {
    let tid = claims
        .get("tid")
        .and_then(|t| t.as_str())
        .map(|t| t.trim().to_lowercase())
        .filter(|t| !t.is_empty())
        .ok_or_else(|| "the ID token carries no tenant (tid)".to_string())?;
    if !expected.iter().any(|e| e.eq_ignore_ascii_case(&tid)) {
        return Err(format!(
            "this Microsoft account belongs to tenant {tid}, which this instance does not admit"
        ));
    }
    if let Some(iss) = claims.get("iss").and_then(|i| i.as_str()) {
        let iss_tenant = url::Url::parse(iss)
            .ok()
            .and_then(|u| first_path_segment(&u));
        if iss_tenant.as_deref() != Some(tid.as_str()) {
            return Err(format!(
                "the ID token's issuer {iss} is not the one of its tenant {tid}"
            ));
        }
    }
    Ok(tid)
}

/// The tenant id in an Entra OpenID discovery document's issuer.
pub fn entra_tenant_of_issuer(issuer: &str) -> Option<String> {
    url::Url::parse(issuer)
        .ok()
        .and_then(|u| first_path_segment(&u))
        .filter(|t| is_entra_tenant_id(t))
}

#[derive(Serialize)]
#[serde(tag = "type")]
pub enum InstanceEvent {
    UserSignupOAuth { email: String },
    UserAdded { email: String },
    // UserDeleted { email: String },
    // UserDeletedWorkspace { workspace: String, email: String },
    UserAddedWorkspace { workspace: String, email: String },
    UserInvitedWorkspace { workspace: String, email: String },
    UserJoinedWorkspace { workspace: String, email: String, username: String },
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const T1: &str = "11111111-1111-1111-1111-111111111111";
    const T2: &str = "22222222-2222-2222-2222-222222222222";

    fn microsoft(authority: &str) -> serde_json::Value {
        json!({ "id": "x", "secret": "y", "login_config": {
            "auth_url": format!("https://login.microsoftonline.com/{authority}/oauth2/v2.0/authorize"),
            "token_url": format!("https://login.microsoftonline.com/{authority}/oauth2/v2.0/token"),
        }})
    }

    #[test]
    fn slack_app_token_must_be_app_level() {
        let entry = |t: &str| json!({ "id": "x", "secret": "y", "app_token": t });
        assert!(slack_app_token_problem("slack", &entry("xoxb-1"), None).is_some());
        assert!(slack_app_token_problem("slack", &entry("xapp-1"), None).is_none());
        assert!(slack_app_token_problem("slack", &json!({ "id": "x" }), None).is_none());
        // A token stored before this check does not block an unrelated edit.
        let stored = entry("xoxb-1");
        assert!(slack_app_token_problem("slack", &entry("xoxb-1"), Some(&stored)).is_none());
        assert!(slack_app_token_problem("slack", &entry("xoxb-2"), Some(&stored)).is_some());
    }

    #[test]
    fn microsoft_login_must_name_a_tenant() {
        let problem = |name: &str, e: serde_json::Value, prev: Option<serde_json::Value>| {
            entra_login_entry_problem(name, &e, prev.as_ref())
        };
        // Named tenants, by id or verified domain, and a list with `organizations`.
        assert_eq!(problem("microsoft", microsoft(T1), None), None);
        assert_eq!(
            problem("microsoft", microsoft("contoso.onmicrosoft.com"), None),
            None
        );
        let mut listed = microsoft("organizations");
        listed["allowed_tenants"] = json!([T1, T2]);
        assert_eq!(problem("microsoft", listed, None), None);
        // No tenant named: the registry's /common, or a shared authority.
        let bare = json!({ "id": "x", "secret": "y" });
        assert!(problem("microsoft", bare.clone(), None).is_some());
        for shared in ["common", "organizations", "consumers"] {
            assert!(problem("microsoft", microsoft(shared), None).is_some());
            // Under any key, on an Entra host.
            assert!(problem("azure", microsoft(shared), None).is_some());
        }
        // The public cloud's alias hosts are Entra hosts too, so their tenant list is enforced.
        let admitted = [T1.to_string()];
        for host in ["login.microsoft.com", "login.windows.net"] {
            let auth_url = format!("https://{host}/organizations/oauth2/v2.0/authorize");
            let tenancy = entra_login_tenancy(&auth_url, Some(&admitted));
            assert_eq!(
                tenancy.map(|t| t.expected_tenants()),
                Some(EntraExpectedTenants::Ids(vec![T1.to_string()]))
            );
            assert!(entra_login_tenancy(&auth_url, None).is_some_and(|t| t.names_no_tenant()));
        }
        // A stored entry that named no tenant keeps that shape when edited.
        assert_eq!(
            problem("microsoft", bare.clone(), Some(microsoft("common"))),
            None
        );
        assert!(problem("microsoft", bare, Some(microsoft(T1))).is_some());
        // The list takes ids, and both URLs name one tenant.
        let mut by_domain = microsoft("organizations");
        by_domain["allowed_tenants"] = json!(["contoso.com"]);
        assert!(problem("microsoft", by_domain, None).is_some());
        let mut split = microsoft(T1);
        split["login_config"]["token_url"] =
            json!("https://login.microsoftonline.com/common/oauth2/v2.0/token");
        assert!(problem("microsoft", split, None).is_some());
        // Keyed `microsoft` but off the Entra hosts (Azure AD B2C): not checked as Entra.
        let b2c = json!({ "id": "x", "secret": "y", "login_config": {
            "auth_url": "https://contoso.b2clogin.com/contoso.onmicrosoft.com/B2C_1_signin/oauth2/v2.0/authorize",
            "token_url": "https://contoso.b2clogin.com/contoso.onmicrosoft.com/B2C_1_signin/oauth2/v2.0/token",
        }});
        assert_eq!(problem("microsoft", b2c.clone(), None), None);
        assert_eq!(entry_entra_tenancy("microsoft", &b2c), None);
        // Other providers are not concerned.
        let keycloak = json!({ "id": "x", "secret": "y", "login_config": {
            "auth_url": "https://kc.example.com/realms/common/protocol/openid-connect/auth",
            "token_url": "https://kc.example.com/realms/common/protocol/openid-connect/token",
        }});
        assert_eq!(problem("keycloak", keycloak, None), None);
    }

    #[test]
    fn id_token_tenant_is_checked_against_the_admitted_ones() {
        let admitted = vec![T1.to_string()];
        let claims = |tid: &str, iss: &str| json!({ "tid": tid, "iss": iss });
        let v2 = |t: &str| format!("https://login.microsoftonline.com/{t}/v2.0");
        assert!(entra_claims_tenant(&claims(T1, &v2(T1)), &admitted).is_ok());
        assert!(entra_claims_tenant(
            &claims(
                &T1.to_uppercase(),
                &format!("https://sts.windows.net/{T1}/")
            ),
            &admitted
        )
        .is_ok());
        assert!(entra_claims_tenant(&claims(T2, &v2(T2)), &admitted).is_err());
        assert!(entra_claims_tenant(&claims(T1, &v2(T2)), &admitted).is_err());
        assert!(entra_claims_tenant(&json!({ "iss": v2(T1) }), &admitted).is_err());
    }

    #[test]
    fn test_normalize_external_email_with_domain() {
        // Email already has domain - should just lowercase
        assert_eq!(
            normalize_external_email("John.Doe@Example.COM"),
            "john.doe@example.com"
        );
        assert_eq!(
            normalize_external_email("user@domain.org"),
            "user@domain.org"
        );
    }

    #[test]
    fn test_normalize_external_email_trims_whitespace() {
        assert_eq!(
            normalize_external_email("  user@example.com  "),
            "user@example.com"
        );
        assert_eq!(normalize_external_email("  john  "), "john");
    }

    #[test]
    fn test_normalize_external_email_without_domain_no_env() {
        // When LOGIN_DOMAIN is not set, email without @ stays as-is (lowercased)
        // Note: This test's behavior depends on whether LOGIN_DOMAIN env var is set
        // In the test environment, it's typically not set
        let result = normalize_external_email("JohnDoe");
        // Result will either be "johndoe" or "johndoe@{LOGIN_DOMAIN}" depending on env
        assert!(result.starts_with("johndoe"));
        assert_eq!(result, result.to_lowercase());
    }
}
