/*
 * Author: Windmill Labs, Inc
 * Copyright: Windmill Labs, Inc 2024
 * This file and its contents are licensed under the AGPLv3 License.
 * Please see the included NOTICE for copyright information and
 * LICENSE-AGPL for a copy of the license.
 */

pub mod auth;
pub mod composed;
#[cfg(feature = "private")]
pub mod ee;
pub mod ee_oss;
pub mod request_site;
pub mod scopes;
#[cfg(all(feature = "private", feature = "enterprise"))]
mod token_ip_allowlist_ee;
pub mod token_ip_allowlist_oss;
pub use token_ip_allowlist_oss::{client_ip_allowed, token_ip_allowlist};

use axum::extract::{FromRequestParts, OptionalFromRequestParts, Path, Request, State};
use axum::middleware::Next;
use axum::response::Response;
use axum::Extension;
use http::request::Parts;
use std::collections::HashMap;

use windmill_audit::audit_oss::AuditAuthorable;
use windmill_common::{
    auth::{
        fetch_authed_from_permissioned_as, hash_token, is_devops_email, is_super_admin_email,
        TOKEN_PREFIX_LEN,
    },
    db::{Authable, Authed, AuthedRef},
    error::{self, Error, Result},
    jobs::JobTriggerKind,
    roles::RoleCapabilities,
    triggers::TriggerMetadata,
    users::username_to_permissioned_as,
    workspaces::{check_operator_can_manage, ManageKind},
    DB,
};

use scopes::ScopeDefinition;
use windmill_common::client_ip::IpNet;
use windmill_common::scopes::scope_contains;

// Re-export key auth types and functions
pub use auth::{
    get_end_user_email, invalidate_token_from_cache, is_no_auth, is_superadmin_secret, AuthCache,
    ExpiringAuthCache, OptTokened, Tokened, TruncatedTokenWithEmail, AUTH_CACHE, SUPERADMIN_SECRET,
};

// ------------ ApiAuthed & OptJobAuthed types ------------

/// Prefix `username_override_from_label` puts on the label of a generic user token. The
/// override keeps this form even though `display_username` skips it: `require_job_read_access`
/// matches it against `created_by` to let a token re-read the jobs it launched.
pub const GENERIC_TOKEN_LABEL_PREFIX: &str = "label-";

#[derive(Default, Clone, Debug)]
pub struct OptJobAuthed {
    pub job_id: Option<uuid::Uuid>,
    pub authed: ApiAuthed,
}

#[derive(Clone, Debug, Default, Hash, Eq, PartialEq)]
pub struct ApiAuthed {
    pub email: String,
    pub username: String,
    pub is_admin: bool,
    pub is_operator: bool,
    pub groups: Vec<String>,
    // (folder name, can write, is owner)
    pub folders: Vec<(String, bool, bool)>,
    pub scopes: Option<Vec<String>>,
    pub username_override: Option<String>,
    /// Whether `username_override` is a generic user-token label rather than a name that
    /// identifies the requester. It cannot be recovered from the value: the ephemeral
    /// end-user override passes a `created_by` through verbatim, and that may itself be a
    /// `label-*` string. Only `username_override_from_label` sets it.
    pub username_override_is_token_label: bool,
    /// Whether the request authenticated with the session token minted at browser login.
    /// Read by `trigger_or_fallback` and by `TriggerSource::of_request` (which attributes a
    /// trigger mutation to the UI) — see `is_session_label` for why it attributes rather than
    /// proves, and must not gate authority.
    pub is_session_token: bool,
    pub token_prefix: Option<String>,
    pub read_only: bool,
    /// Set when this authed was resolved from a job's `WM_TOKEN`. Such a token's
    /// identity is derived from an app/flow `on_behalf_of` that a `wm_deployers`
    /// member can point at a superadmin, so it must never be trusted as a global
    /// superadmin (`require_super_admin`), GHSA-hfh4-cx4h-3fcr.
    pub job_id: Option<uuid::Uuid>,
    /// When this credential itself expires, if it carries its own expiry rather than a
    /// token row. Set for a guest JWT and an external JWT (`jwt_ext_`), from its `exp`: a
    /// token minted from either is capped at this, since there is no row to look the limit
    /// up in, and an app's isolated render refuses to mint for an external JWT without it.
    /// `None` for every credential whose limit lives in `token`.
    pub credential_expiry: Option<chrono::DateTime<chrono::Utc>>,
    /// The OAuth client of an external issuer acting for this user (`mcp_external_idp`).
    /// Recorded on the runs it starts and handed to their steps as `WM_MCP_CLIENT`.
    pub mcp_client: Option<String>,
    /// The role's capabilities in the request's workspace (`AuthCache::get_opt_job_authed`); `None`
    /// outside a request.
    pub capabilities: Option<RoleCapabilities>,
    /// The networks the token row this identity came from may be used from (`token.allowed_ips`).
    /// Enforced by `AuthCache::get_opt_job_authed` against each request's client IP; a token
    /// minted from this identity through `tokens/create` is held within them.
    pub allowed_ips: Option<Vec<IpNet>>,
    /// The token row this identity came from does not carry its owner's workspace admin rights
    /// (`token.admin`): `is_admin` is already capped, and a credential minted from this identity
    /// must not regain them.
    pub admin_withheld: bool,
    /// The token row this identity came from does not carry its owner's superadmin rights
    /// (`token.super_admin`, sessions excepted). Superadmin gates key off the account's email,
    /// so they must read this: [`require_super_admin`], [`is_super_admin_authed`].
    pub super_admin_withheld: bool,
    /// Scopes that limit this job token on top of what its user can (`job_perms.extra_scopes`),
    /// each only within the domain it names, plus the reserved
    /// [`CONFINED_SCOPE`](windmill_common::scopes::CONFINED_SCOPE) entry. Every
    /// job it starts and every JWT minted from it carries them, and no `token` row can, so
    /// `tokens/create` refuses it. Enforced by [`check_scopes`], [`build_scope_path_predicate`],
    /// the store's value reads and the route layer. `None` everywhere but a job token whose job
    /// was pushed with them. See `docs/extra-scopes.md`.
    pub extra_scopes: Option<Vec<String>>,
}

impl ApiAuthed {
    pub fn to_authed_ref<'e>(&'e self) -> AuthedRef<'e> {
        AuthedRef {
            email: &self.email,
            username: &self.username,
            is_admin: &self.is_admin,
            is_operator: &self.is_operator,
            groups: &self.groups,
            folders: &self.folders,
            scopes: &self.scopes,
            token_prefix: &self.token_prefix,
            capabilities: self.capabilities,
            confined: windmill_common::scopes::is_confined(self.extra_scopes.as_deref()),
        }
    }

    /// The name a run triggered by this principal is credited to (`v2_job.created_by`). A
    /// trigger-token override names the entity that fired the request and wins; a generic
    /// token label does not, so the token owner is credited and stays traceable even when
    /// `permissioned_as` is an on-behalf-of identity. The audit `end_user` is the override
    /// itself, label included, so the two diverge for a labeled token.
    pub fn display_username(&self) -> &str {
        match self.username_override.as_deref() {
            Some(o) if !self.username_override_is_token_label => o,
            _ => &self.username,
        }
    }

    /// Set an override that names the entity acting, e.g. a trigger. Assigning
    /// `username_override` on its own would keep the provenance flag of whatever this authed
    /// was built from, and a stale `true` makes `display_username` ignore the new value.
    pub fn set_acting_username_override(&mut self, username_override: Option<String>) {
        self.username_override = username_override;
        self.username_override_is_token_label = false;
    }

    /// The `trigger_kind` a run started through a `/jobs/run*` route is stamped with: a trigger
    /// that built its own metadata always wins, a run started with a job's own `WM_TOKEN` is
    /// [`JobTriggerKind::Job`] and names that job, and a run driven by any other token —
    /// webhooks, the CLI, the SDKs outside a job — is `webhook`, matching the `wm_trigger.kind`
    /// the preprocessor already reports for these routes. Derived from the token, never from the
    /// request, because the column is authority-bearing for other kinds (`app` marks a file as
    /// app-produced).
    ///
    /// A browser session is [`JobTriggerKind::Ui`]. Until every worker can decode those two
    /// labels, a session's run is left unstamped and a job's is `webhook`: an older worker
    /// would strand the jobs carrying them.
    pub fn trigger_or_fallback(&self, trigger: Option<TriggerMetadata>) -> Option<TriggerMetadata> {
        if trigger.is_some() {
            return trigger;
        }
        let any_kind_decodes = || {
            windmill_common::min_version::MIN_VERSION_SUPPORTS_ANY_TRIGGER_KIND.met_conservatively()
        };
        if self.is_session_token {
            return any_kind_decodes().then(|| TriggerMetadata::new(None, JobTriggerKind::Ui));
        }
        if let Some(job_id) = self.job_id.filter(|_| any_kind_decodes()) {
            return Some(TriggerMetadata::new(
                Some(job_id.to_string()),
                JobTriggerKind::Job,
            ));
        }
        Some(TriggerMetadata::new(None, JobTriggerKind::Webhook))
    }
}

impl From<ApiAuthed> for Authed {
    fn from(value: ApiAuthed) -> Self {
        Self {
            email: value.email,
            username: value.username,
            is_admin: value.is_admin,
            is_operator: value.is_operator,
            groups: value.groups,
            folders: value.folders,
            scopes: value.scopes,
            token_prefix: value.token_prefix,
            mcp_client: value.mcp_client,
            capabilities: value.capabilities,
            extra_scopes: value.extra_scopes,
        }
    }
}

impl From<Authed> for ApiAuthed {
    fn from(value: Authed) -> Self {
        Self {
            email: value.email,
            username: value.username,
            is_admin: value.is_admin,
            is_operator: value.is_operator,
            groups: value.groups,
            folders: value.folders,
            scopes: value.scopes,
            username_override: None,
            username_override_is_token_label: false,
            is_session_token: false,
            token_prefix: value.token_prefix,
            read_only: false,
            job_id: None,
            credential_expiry: None,
            mcp_client: value.mcp_client,
            capabilities: value.capabilities,
            allowed_ips: None,
            admin_withheld: false,
            super_admin_withheld: false,
            extra_scopes: value.extra_scopes,
        }
    }
}

impl AuditAuthorable for ApiAuthed {
    fn username(&self) -> &str {
        self.username.as_str()
    }
    fn email(&self) -> &str {
        self.email.as_str()
    }
    fn username_override(&self) -> Option<&str> {
        self.username_override.as_deref()
    }
    fn token_prefix(&self) -> Option<&str> {
        self.token_prefix.as_deref()
    }
}

impl Authable for ApiAuthed {
    fn is_admin(&self) -> bool {
        self.is_admin
    }

    fn is_operator(&self) -> bool {
        self.is_operator
    }

    fn capabilities(&self) -> Option<RoleCapabilities> {
        self.capabilities
    }

    fn groups(&self) -> &[String] {
        &self.groups
    }

    fn folders(&self) -> &[(String, bool, bool)] {
        &self.folders
    }

    fn scopes(&self) -> Option<&[std::string::String]> {
        self.scopes.as_ref().map(|x| x.as_slice())
    }

    fn email(&self) -> &str {
        &self.email
    }

    fn username(&self) -> &str {
        &self.username
    }
}

// ------------ McpAuth impl (feature-gated) ------------

#[cfg(feature = "mcp")]
impl windmill_mcp::server::McpAuth for ApiAuthed {
    fn username(&self) -> &str {
        &self.username
    }

    fn email(&self) -> &str {
        &self.email
    }

    fn is_admin(&self) -> bool {
        self.is_admin
    }

    fn is_operator(&self) -> bool {
        self.is_operator
    }

    fn groups(&self) -> &[String] {
        &self.groups
    }

    fn folders(&self) -> &[(String, bool, bool)] {
        &self.folders
    }

    fn scopes(&self) -> Option<&[String]> {
        self.scopes.as_deref()
    }

    fn read_only(&self) -> bool {
        self.read_only
    }
}

// ------------ Utility functions ------------

/// Assert the *email* belongs to a superadmin. Prefer [`require_super_admin`],
/// which also rejects job tokens (`WM_TOKEN`); use this only where no `ApiAuthed`
/// is available and the caller has separately guaranteed it is not a job token.
pub async fn require_super_admin_email(db: &DB, email: &str) -> error::Result<()> {
    let is_admin = is_super_admin_email(db, email).await?;

    if !is_admin {
        Err(Error::NotAuthorized(
            "This endpoint requires the caller to be a super admin".to_owned(),
        ))
    } else {
        Ok(())
    }
}

/// Assert the caller is a superadmin acting under their own credentials.
///
/// A job's `WM_TOKEN` runs as the runnable's `on_behalf_of` identity, which a
/// non-superadmin `wm_deployers` member can point at a superadmin — so a job
/// token must never satisfy a global superadmin gate regardless of whose email
/// it carries (GHSA-hfh4-cx4h-3fcr). A real superadmin needing this from a script
/// uses a dedicated superadmin token instead of `$WM_TOKEN`.
pub async fn require_super_admin(db: &DB, authed: &ApiAuthed) -> error::Result<()> {
    if authed.job_id.is_some() {
        return Err(Error::NotAuthorized(
            "This endpoint cannot be called with a job token ($WM_TOKEN). If a script \
             genuinely needs to do this, create a dedicated superadmin token from the User \
             settings drawer (the 'Tokens' section), store it as a secret, and use that token \
             explicitly instead of $WM_TOKEN."
                .to_owned(),
        ));
    }
    if authed.super_admin_withheld {
        return Err(Error::NotAuthorized(
            "This endpoint requires superadmin rights, which this token does not carry. Create \
             a token with 'Superadmin rights' turned on to call it."
                .to_owned(),
        ));
    }
    require_super_admin_email(db, &authed.email).await
}

/// Job-token-aware superadmin predicate for the many boolean `is_super_admin_email`
/// authorization branches (workspace deletion, fork drops, SSRF exemptions, ...).
/// A job's `WM_TOKEN` is never a superadmin regardless of whose email it carries
/// (GHSA-hfh4-cx4h-3fcr), so callers naturally fall through to the restricted path.
pub async fn is_super_admin_authed(db: &DB, authed: &ApiAuthed) -> error::Result<bool> {
    if authed.job_id.is_some() || authed.super_admin_withheld {
        return Ok(false);
    }
    is_super_admin_email(db, &authed.email).await
}

/// The caller's row in a workspace other than the one the request was authenticated against.
pub struct OtherWorkspaceMembership {
    pub username: String,
    /// Already false when the presented token withholds admin rights.
    pub is_admin: bool,
    pub operator: bool,
    pub workspace_role: Option<String>,
}

/// Looks up the caller's membership in `workspace_id`, a workspace other than the request's own,
/// by their email. That membership speaks for the caller only under their own credentials: a job
/// token carries the identity its runnable runs as, which the admins of the job's workspace
/// choose, so it is refused here rather than matched by email in another workspace.
pub async fn own_membership_in_other_workspace(
    db: &DB,
    authed: &ApiAuthed,
    workspace_id: &str,
) -> error::Result<Option<OtherWorkspaceMembership>> {
    if authed.job_id.is_some() {
        return Err(Error::PermissionDenied(format!(
            "A job token ($WM_TOKEN) acts only in its own workspace and cannot act on \
             workspace '{workspace_id}'. Use a token of your own for this request."
        )));
    }
    let row = sqlx::query!(
        "SELECT username, is_admin, operator, workspace_role FROM usr
         WHERE workspace_id = $1 AND email = $2 AND disabled = false",
        workspace_id,
        &authed.email
    )
    .fetch_optional(db)
    .await?;
    Ok(row.map(|r| OtherWorkspaceMembership {
        username: r.username,
        is_admin: r.is_admin && !authed.admin_withheld,
        operator: r.operator,
        workspace_role: r.workspace_role,
    }))
}

/// Whether the caller, under their own credentials, is an admin of `workspace_id` (a workspace
/// other than the request's own) or a superadmin. Refuses a job token, as
/// [`own_membership_in_other_workspace`] does.
pub async fn is_own_admin_of_other_workspace(
    db: &DB,
    authed: &ApiAuthed,
    workspace_id: &str,
) -> error::Result<bool> {
    Ok(own_membership_in_other_workspace(db, authed, workspace_id)
        .await?
        .is_some_and(|m| m.is_admin)
        || is_super_admin_authed(db, authed).await?)
}

/// Instance-global admin predicate, job-token-aware. `ApiAuthed::is_admin` is a
/// *workspace*-admin claim (also true for superadmins), and a `WM_TOKEN` is capped
/// at workspace admin (GHSA-hfh4-cx4h-3fcr). Routes with no workspace binding that
/// treat `is_admin` as instance authorization (worker-group config, arbitrary
/// workspace unarchive, global concurrency pruning) must use this instead of the
/// raw `authed.is_admin`, so a job token can't wield a workspace-admin claim as an
/// instance action. Interactive admins are unaffected.
pub fn is_instance_admin(authed: &ApiAuthed) -> bool {
    authed.is_admin && authed.job_id.is_none()
}

/// Hard-gate variant of [`is_instance_admin`] for instance-global routes: rejects
/// a job token (`WM_TOKEN`) explicitly, then requires admin.
pub fn require_instance_admin(authed: &ApiAuthed) -> error::Result<()> {
    if authed.job_id.is_some() {
        return Err(Error::NotAuthorized(
            "This endpoint cannot be called with a job token ($WM_TOKEN): it is an \
             instance-global admin action and a job token is capped at workspace admin. \
             If a script genuinely needs this, create a dedicated token from the User \
             settings drawer and use it explicitly instead of $WM_TOKEN."
                .to_owned(),
        ));
    }
    if !authed.is_admin {
        return Err(Error::RequireAdmin(authed.username.clone()));
    }
    Ok(())
}

/// Forbid sensitive global user/token management when authenticated as a
/// superadmin *via a job token* (`WM_TOKEN`).
///
/// A `WM_TOKEN`'s identity is derived from an app/flow `on_behalf_of`, which a
/// non-admin `wm_deployers` member can point at a superadmin. Trusting it for
/// these operations would let them establish *persistent* superadmin (promote a
/// user, reset a superadmin's password, mint a superadmin token, ...). `job_id`
/// is set only for `WM_TOKEN`s; regular session/API tokens have it `None`, so a
/// real superadmin who needs this from a script uses a dedicated superadmin API
/// token (which only a real superadmin can create) instead of `$WM_TOKEN`.
pub async fn forbid_superadmin_job_token(
    db: &DB,
    email: &str,
    job_id: Option<uuid::Uuid>,
) -> error::Result<()> {
    if job_id.is_some() && is_super_admin_email(db, email).await? {
        return Err(Error::NotAuthorized(
            "This operation cannot be performed with a job token ($WM_TOKEN) that runs as a \
             superadmin. If a script genuinely needs to do this, create a dedicated superadmin \
             token from the User settings drawer (the 'Tokens' section), store it as a secret, \
             and use that token explicitly instead of $WM_TOKEN."
                .to_owned(),
        ));
    }
    Ok(())
}

/// Forbid *minting a durable credential* from a job token that carries an elevated
/// instance identity (superadmin or `devops`; [`is_devops_email`] covers both).
///
/// The gates that cap `$WM_TOKEN` key off `ApiAuthed::job_id`, which only a job
/// token carries. A token minted from one is an ordinary database-backed token with
/// no such provenance, so it passes every one of those gates by email alone.
///
/// This refuses only the instance-level identities, so a job running as anyone else
/// still mints. Such a token is no longer tied to the job either, so it also passes
/// the gates that hold every job token to its own workspace
/// ([`own_membership_in_other_workspace`]) unless it is bound to one. The MCP client
/// approval, which can produce an unbound token, refuses every job token instead.
pub async fn forbid_elevated_job_token(
    db: &DB,
    email: &str,
    job_id: Option<uuid::Uuid>,
) -> error::Result<()> {
    if job_id.is_some() && is_devops_email(db, email).await? {
        return Err(Error::NotAuthorized(
            "A job token ($WM_TOKEN) running as a superadmin or devops user cannot mint a new \
             token, which would carry that identity without the job provenance that caps it. \
             If a script genuinely needs this, create a dedicated token from the User settings \
             drawer (the 'Tokens' section), store it as a secret, and use that token explicitly \
             instead of $WM_TOKEN."
                .to_owned(),
        ));
    }
    Ok(())
}

/// When the credential `token` that authenticated `authed` stops being valid, `None` if it does
/// not expire. A token minted from it expires no later: a job token's expiry bounds its job, and
/// a short-lived token must not be renewable into a longer one.
pub async fn caller_credential_expiry(
    db: &DB,
    authed: &ApiAuthed,
    token: &str,
) -> error::Result<Option<chrono::DateTime<chrono::Utc>>> {
    if let Some(expiry) = authed.credential_expiry {
        return Ok(Some(expiry));
    }
    if token.starts_with("jwt_ext_") {
        return Ok(None);
    }
    if let Some(jwt) = token.strip_prefix("jwt_") {
        let claims = windmill_common::jwt::decode_with_internal_secret::<
            windmill_common::auth::JWTAuthClaims,
        >(jwt)
        .await
        .map_err(|e| Error::NotAuthorized(format!("invalid token: {e}")))?;
        return Ok(chrono::DateTime::from_timestamp(claims.exp as i64, 0));
    }
    Ok(sqlx::query_scalar!(
        "SELECT expiration FROM token WHERE token_hash = $1",
        windmill_common::auth::hash_token(token)
    )
    .fetch_optional(db)
    .await?
    .flatten())
}

/// `requested`, no later than `ceiling`.
pub fn expiry_within(
    requested: Option<chrono::DateTime<chrono::Utc>>,
    ceiling: Option<chrono::DateTime<chrono::Utc>>,
) -> Option<chrono::DateTime<chrono::Utc>> {
    match (requested, ceiling) {
        (Some(r), Some(c)) => Some(r.min(c)),
        (r, c) => r.or(c),
    }
}

/// Forbid an irreversible action against the *account* a job token runs as.
///
/// A job token borrows an `on_behalf_of` identity to do the runnable's work, and a
/// `wm_deployers` member may point that at any real user. Destroying the account or
/// its credentials is never that work, and unlike the privilege gates the damage
/// does not depend on the identity being elevated — so this rejects every job
/// token, not just superadmin/devops ones (GHSA-hfh4-cx4h-3fcr).
pub fn forbid_job_token_account_destruction(authed: &ApiAuthed) -> error::Result<()> {
    if authed.job_id.is_some() {
        return Err(Error::NotAuthorized(
            "This endpoint cannot be called with a job token ($WM_TOKEN): it would destroy the \
             account or credentials of the identity the job runs as. If this is genuinely \
             intended, do it from the User settings drawer, or with a dedicated token created \
             there and used explicitly instead of $WM_TOKEN."
                .to_owned(),
        ));
    }
    Ok(())
}

/// Require the caller to hold every right of the account: not a job, read-only, scoped or
/// IP-restricted token, and not one withholding admin or superadmin rights the account has.
/// For actions that yield a credential carrying none of those limits, such as choosing the
/// password a later login is checked against.
pub async fn require_unrestricted_credentials(
    db: &DB,
    authed: &ApiAuthed,
    action: &str,
) -> error::Result<()> {
    if authed.job_id.is_some()
        || authed.read_only
        || !is_effectively_unscoped(authed.scopes.as_deref())
        || authed.allowed_ips.is_some()
    {
        return Err(Error::NotAuthorized(format!(
            "{action} requires your own session or an unscoped token without restrictions"
        )));
    }
    if authed.admin_withheld || authed.super_admin_withheld {
        let lifts_withheld = sqlx::query_scalar!(
            "SELECT ($2 AND EXISTS(SELECT 1 FROM usr WHERE email = $1 AND is_admin))
                OR ($3 AND COALESCE((SELECT super_admin FROM password WHERE email = $1), false))",
            &authed.email,
            authed.admin_withheld,
            authed.super_admin_withheld,
        )
        .fetch_one(db)
        .await?
        .unwrap_or(true);
        if lifts_withheld {
            return Err(Error::NotAuthorized(format!(
                "{action} requires a credential carrying all of the account's rights"
            )));
        }
    }
    Ok(())
}

pub fn check_scopes<F>(authed: &ApiAuthed, required: F) -> error::Result<()>
where
    F: FnOnce() -> String,
{
    if authed.scopes.is_none() && authed.extra_scopes.is_none() {
        return Ok(());
    }
    let required_scope = ScopeDefinition::from_required_scope_string(&required())?;
    let path = required_scope.resource.as_ref().and_then(|r| r.first());
    check_extra_scopes(
        authed,
        &required_scope.domain,
        &required_scope.action,
        path.map(String::as_str),
    )?;
    if let Some(scopes) = authed.scopes.as_ref() {
        let mut is_scoped_token = false;
        let mut holds_path_scoped = false;
        for scope in scopes {
            if !scope.starts_with("if_jobs:filter_tags:") {
                if !is_scoped_token {
                    is_scoped_token = true;
                }

                match ScopeDefinition::from_scope_string(scope) {
                    Ok(scope) if scope.grants(&required_scope) => return Ok(()),
                    Ok(scope) if required_scope.resource.is_none() && scope.resource.is_some() => {
                        let unpathed = ScopeDefinition { resource: None, ..scope };
                        holds_path_scoped |= unpathed.grants(&required_scope);
                    }
                    _ => {}
                }
            }
        }

        if is_scoped_token {
            let required = required_scope.as_string();
            let hint = if holds_path_scoped {
                path_scoped_hint(&required)
            } else {
                String::new()
            };
            return Err(Error::PermissionDenied(format!(
                "Required scope: {required}{hint}"
            )));
        }
    }
    Ok(())
}

/// Refuses `domain:action` on item `path` (`None`: the whole domain) to a token whose
/// [`ApiAuthed::extra_scopes`] name `domain` without granting it. Called by [`check_scopes`] and
/// by the store's value reads, which some routes reach without it.
pub fn check_extra_scopes(
    authed: &ApiAuthed,
    domain: &str,
    action: &str,
    path: Option<&str>,
) -> error::Result<()> {
    let Some(extra_scopes) = authed.extra_scopes.as_deref() else {
        return Ok(());
    };
    if windmill_common::scopes::extra_scopes_allow(extra_scopes, domain, action, path) {
        return Ok(());
    }
    let granted = extra_scopes
        .iter()
        .filter(|s| s.starts_with(&format!("{domain}:")) && !s.ends_with(":none"))
        .map(String::as_str)
        .collect::<Vec<_>>();
    let granted = if granted.is_empty() {
        "nothing".to_string()
    } else {
        granted.join(", ")
    };
    let what = path.map_or_else(|| format!("all {domain}"), |p| format!("{domain} {p}"));
    let way = match domain {
        "resources" => " Pick it in a resource input of the form, or keep it in the runnable's folder.",
        "variables" => " Keep it in the runnable's folder.",
        _ => "",
    };
    Err(Error::PermissionDenied(format!(
        "This job cannot {action} {what}: it runs another user's code with your identity, so in \
         {domain} it reaches only {granted}.{way}"
    )))
}

/// Appended when the token holds a path-scoped form of a scope the request needs whole.
fn path_scoped_hint(required: &str) -> String {
    format!(
        ". This request is not limited to one path, so a path-scoped {required}:<path> does not \
         grant it; add {required}."
    )
}

/// A trigger or schedule runs what it names as its owner, in a background job that carries no
/// token scopes, so the `jobs:run` scope a direct run would need is checked at save time against
/// the caller's token.
pub fn check_run_scopes<'a>(
    authed: &ApiAuthed,
    runnables: impl IntoIterator<Item = &'a windmill_common::runnable_ref::RunnableRef>,
) -> error::Result<()> {
    for runnable in runnables {
        let kind = if runnable.is_flow() {
            "flows"
        } else {
            "scripts"
        };
        check_scopes(authed, || format!("jobs:run:{kind}:{}", runnable.path()))?;
    }
    Ok(())
}

/// Returns the caller's "real" scope restrictions: every scope other than
/// `if_jobs:filter_tags:` tag filters. `None` means the token is unscoped and
/// has the full privileges of its user; `Some` means it is restricted to the
/// returned scopes. An empty or filter-tags-only scope list is treated as
/// unscoped, mirroring `check_scopes`/`check_route_access`.
fn scope_restrictions(scopes: Option<&[String]>) -> Option<Vec<&String>> {
    let restrictions: Vec<&String> = scopes?
        .iter()
        .filter(|s| !s.starts_with("if_jobs:filter_tags:"))
        .collect();
    (!restrictions.is_empty()).then_some(restrictions)
}

/// True when the token carries no real scope restriction — unscoped, an empty scope
/// list, or only `if_jobs:filter_tags:` filters — so it holds the full privileges of
/// its user and can reach any non-job route they are authorized for (mirrors
/// `check_scopes` / `check_route_access`). A `false` result means the token is
/// genuinely scope-restricted.
pub fn is_effectively_unscoped(scopes: Option<&[String]>) -> bool {
    scope_restrictions(scopes).is_none()
}

/// Forbid reaching the workspace encryption key with a scope-restricted token.
///
/// The key is not the read or the write of any one domain: it decrypts every secret
/// variable offline, outliving the token that reached it, and it mints the secrets
/// that unlock public apps. Replacing it is the same capability — the server
/// re-encrypts every secret under the new key, so a caller that chooses the key can
/// decrypt them all. No scope grants either, so any scope-restricted token is
/// refused. An admin check is not a substitute — it answers for the user behind the
/// token, not for the token's own scopes.
///
/// This bounds the token making the request, not every route to the key. The jobs a
/// scoped user token runs get a token with their owner's privileges, capped only by the
/// runnable's own `job_token_scopes` (see [`caller_scope_ceiling`]), so a `jobs:run`
/// token still reaches the key indirectly by running an unrestricted job as a workspace
/// admin — the same property that lets git-sync export it.
pub fn forbid_scoped_token_workspace_key(authed: &ApiAuthed) -> error::Result<()> {
    if is_effectively_unscoped(authed.scopes.as_deref()) {
        return Ok(());
    }
    Err(Error::PermissionDenied(
        "The workspace encryption key cannot be read or replaced with a scoped token: it \
         decrypts every secret of the workspace offline, past the scopes and the lifetime of \
         the token that reached it. Use a token created without scopes."
            .to_string(),
    ))
}

/// For a route that authenticates its token itself rather than through the route layer
/// (which checks scopes): a job token restricted by `job_token_scopes` must still hold
/// `required` there. Other credentials keep the access those routes always gave them.
pub fn check_job_token_scope<F>(authed: &ApiAuthed, required: F) -> error::Result<()>
where
    F: FnOnce() -> String,
{
    if authed.job_id.is_some() {
        check_scopes(authed, required)
    } else {
        Ok(())
    }
}

/// The cap on the token of a job pushed on `authed`'s request, to pass to `push` as its
/// scope ceiling. A job token caps every job it starts at its own job's scopes and extra
/// scopes, so a restricted or confined job cannot widen its reach by running another one,
/// whatever identity that one runs as; the job row is the source rather than the token's
/// claims, which the MCP proxy narrows per route. Any other credential caps nothing beyond
/// its own extra scopes: the jobs it runs act as their owner, as they always did.
pub async fn caller_scope_ceiling(
    db: &windmill_common::DB,
    authed: &ApiAuthed,
) -> error::Result<Option<windmill_common::scopes::ScopeCeiling>> {
    // A job token is minted with scopes or extra scopes exactly when its job holds them, so
    // one without either has nothing to read.
    if authed.scopes.is_none() && authed.extra_scopes.is_none() {
        return Ok(None);
    }
    let Some(job_id) = authed.job_id else {
        return Ok(authed.extra_scopes.clone().map(|extra_scopes| {
            windmill_common::scopes::ScopeCeiling {
                job_token_scopes: None,
                extra_scopes: Some(extra_scopes),
            }
        }));
    };
    let row = sqlx::query!(
        "SELECT job_token_scopes, extra_scopes FROM job_perms WHERE job_id = $1",
        job_id
    )
    .fetch_optional(db)
    .await?;
    let ceiling = match row {
        Some(row) => windmill_common::scopes::ScopeCeiling {
            job_token_scopes: row.job_token_scopes,
            // Never narrower than the token itself carries.
            extra_scopes: windmill_common::scopes::intersect_extra_scopes(
                row.extra_scopes.as_deref(),
                authed.extra_scopes.as_deref(),
            ),
        },
        // The job left the queue and its row was swept: only the token's own claims are left.
        None => windmill_common::scopes::ScopeCeiling {
            job_token_scopes: authed.scopes.clone(),
            extra_scopes: authed.extra_scopes.clone(),
        },
    };
    Ok((!ceiling.is_empty()).then_some(ceiling))
}

/// Enforce monotonic privilege when a token lifecycle endpoint mints or rescopes
/// a credential on behalf of `authed`: the resulting credential must never be
/// more privileged than the caller's own token.
///
/// - An unscoped caller may grant any scopes (this is the existing UI/CLI flow).
/// - A scope-restricted caller may only grant scopes that are a subset of its
///   own, and may never produce an unscoped credential.
///
/// Without this, a `users:write` token could create or rescope a token to be
/// unscoped, and a `users:read` token could refresh into an unscoped session —
/// escaping its own restrictions.
pub fn ensure_scopes_within_caller(
    authed: &ApiAuthed,
    requested_scopes: Option<&[String]>,
) -> error::Result<()> {
    ensure_scopes_within(authed.scopes.as_deref(), requested_scopes)
}

/// Whether scopes mix MCP access with access to the regular API. The job tag fence narrows both.
pub fn mixes_mcp_scopes(scopes: Option<&[String]>) -> bool {
    let mut scopes = scopes
        .unwrap_or_default()
        .iter()
        .filter(|s| !s.starts_with("if_jobs:filter_tags:"))
        .map(|s| s.starts_with("mcp:"));
    scopes
        .next()
        .is_some_and(|first| scopes.any(|s| s != first))
}

/// Refuses giving a token MCP scopes next to regular ones: an MCP token calls tools only, and a
/// regular scope on it opens routes its MCP access level does not limit.
pub fn ensure_mcp_scopes_unmixed(scopes: Option<&[String]>) -> error::Result<()> {
    if mixes_mcp_scopes(scopes) {
        return Err(Error::BadRequest(
            "a token cannot mix MCP scopes with other scopes: create a token for each".to_string(),
        ));
    }
    Ok(())
}

/// Whether a credential holding `holder_scopes` covers `requested_scopes`, by the rules of
/// [`ensure_scopes_within_caller`].
pub fn ensure_scopes_within(
    holder_scopes: Option<&[String]>,
    requested_scopes: Option<&[String]>,
) -> error::Result<()> {
    // It confines every other scope the token carries, so dropping it widens the token.
    if crate::scopes::has_provision_scope(holder_scopes)
        && !crate::scopes::has_provision_scope(requested_scopes)
    {
        return Err(Error::PermissionDenied(format!(
            "removing {} widens the token",
            crate::scopes::PROVISION_SCOPE
        )));
    }
    if let Some(caller_restrictions) = scope_restrictions(holder_scopes) {
        let Some(requested_restrictions) = scope_restrictions(requested_scopes) else {
            return Err(Error::PermissionDenied(
                "A scope-restricted token cannot create or update a token with broader (unscoped) \
                 privileges"
                    .to_string(),
            ));
        };

        // MCP scopes (`mcp:all`, `mcp:favorites`, `mcp:scripts:*`, etc.) use a
        // custom format that ScopeDefinition::from_scope_string parses
        // permissively but the MCP runtime interprets via its own parser
        // (parse_mcp_scopes). The two views disagree — e.g. the generic parser
        // accepts `mcp:scripts` as an unrestricted-resource scope, while the
        // MCP runtime ignores it as unrecognized but interprets `mcp:scripts:*`
        // as granting all scripts. So generic containment would silently allow
        // `mcp:scripts` → `mcp:scripts:*` (a widening). Legitimate MCP token
        // issuance goes through the OAuth gateway (mcp/oauth_server.rs), not
        // these user-token endpoints, so require byte-identical match for MCP
        // scopes here rather than trying to mirror MCP semantics in two places.
        // Unparseable non-MCP caller scopes are intentionally dropped
        // (fail-closed): a caller scope that fails to parse can only narrow
        // the set of requested scopes that get covered, never widen it.
        // Unparseable requested scopes surface as `BadRequest`, which is what
        // we want — the client is sending garbage.
        let parsed_caller: Vec<ScopeDefinition> = caller_restrictions
            .iter()
            .filter(|s| !s.starts_with("mcp:"))
            .filter_map(|s| ScopeDefinition::from_scope_string(s).ok())
            .collect();
        let caller_mcp: std::collections::HashSet<&str> = caller_restrictions
            .iter()
            .filter(|s| s.starts_with("mcp:"))
            .map(|s| s.as_str())
            .collect();

        // Some scopes narrow an MCP grant rather than add to it (`mcp:workspaces:`,
        // `mcp:read_only`, `mcp:scripts:` beside `mcp:endpoints:`, a path cap the MCP proxy
        // keeps), so a requested MCP grant must keep every scope the caller holds.
        if requested_restrictions
            .iter()
            .any(|s| s.starts_with("mcp:") && s.as_str() != "mcp:session")
        {
            let requested: std::collections::HashSet<&str> =
                requested_restrictions.iter().map(|s| s.as_str()).collect();
            if let Some(missing) = caller_restrictions
                .iter()
                .find(|s| s.as_str() != "mcp:session" && !requested.contains(s.as_str()))
            {
                return Err(Error::PermissionDenied(format!(
                    "A scope-restricted token can only grant MCP scopes together with every scope \
                     it holds, including '{missing}'. Request the MCP scopes together with \
                     '{missing}', or create the token from your session."
                )));
            }
        }

        for requested in requested_restrictions {
            if requested.starts_with("mcp:") {
                // `mcp:session` (windmill_mcp's SESSION_SCOPE) grants nothing: it only picks
                // the toolset an `mcp:all` token gets, and `mcp:all` is matched here itself.
                if requested != "mcp:session" && !caller_mcp.contains(requested.as_str()) {
                    return Err(Error::PermissionDenied(format!(
                        "A scope-restricted token cannot grant MCP scope '{requested}' unless the \
                         caller holds the same scope verbatim"
                    )));
                }
                continue;
            }
            let requested_scope = ScopeDefinition::from_scope_string(requested)?;
            let covered = parsed_caller
                .iter()
                .any(|caller_scope| scope_contains(caller_scope, &requested_scope));
            if !covered {
                return Err(Error::PermissionDenied(format!(
                    "A scope-restricted token cannot grant scope '{requested}' which exceeds its \
                     own scopes"
                )));
            }
        }
    }

    // `if_jobs:filter_tags:` fences which job tags a token can run on (enforced
    // at job operations as `v2_job.tag = ANY(...)`), and is checked independently
    // of domain/action/resource subset. A caller restricted by filter_tags must
    // not be able to mint or rescope a credential that drops or widens the fence
    // — even if the caller has no other scope restrictions (filter_tags-only
    // tokens otherwise look "unscoped" to `scope_restrictions`).
    if let Some(caller_tags) = first_filter_tags(holder_scopes) {
        let Some(requested_tags) = first_filter_tags(requested_scopes) else {
            return Err(Error::PermissionDenied(
                "A token restricted by if_jobs:filter_tags cannot mint or rescope a token that \
                 drops the tag restriction"
                    .to_string(),
            ));
        };
        let caller_set: std::collections::HashSet<&str> = caller_tags.iter().copied().collect();
        for tag in &requested_tags {
            if !caller_set.contains(tag) {
                return Err(Error::PermissionDenied(format!(
                    "A token restricted by if_jobs:filter_tags cannot grant tag '{tag}' which is \
                     not within its own filter_tags"
                )));
            }
        }
    }

    Ok(())
}

/// What a stored token grants, as a token edit leaves it.
pub struct TokenGrant<'a> {
    pub scopes: Option<&'a [String]>,
    pub super_admin: bool,
    pub admin: bool,
    pub allowed_ips: Option<&'a [IpNet]>,
}

/// Refuse a token edit that widens the token beyond what `authed` could mint through
/// `tokens/create` right now. Widening a token in place is then never stronger than minting a
/// new one: the scopes, the admin and superadmin rights and the IP allowlist are each held to
/// the caller's, as minting holds them.
pub fn ensure_grant_within_caller(authed: &ApiAuthed, grant: &TokenGrant) -> error::Result<()> {
    ensure_scopes_within_caller(authed, grant.scopes)?;
    let caller_scoped = authed
        .scopes
        .as_deref()
        .is_some_and(|s| s.iter().any(|x| !x.starts_with("if_jobs:filter_tags:")));
    if grant.super_admin && (caller_scoped || authed.super_admin_withheld) {
        return Err(Error::NotAuthorized(
            "Only an unscoped token carrying superadmin rights can widen a superadmin token"
                .to_string(),
        ));
    }
    if grant.admin && authed.admin_withheld {
        return Err(Error::NotAuthorized(
            "A token withholding workspace admin rights cannot widen a token carrying them"
                .to_string(),
        ));
    }
    if let Some(caller) = authed.allowed_ips.as_deref() {
        if !ip_nets_within(caller, grant.allowed_ips) {
            return Err(Error::PermissionDenied(
                "A token restricted to IP addresses cannot widen a token beyond the networks it \
                 may be used from itself"
                    .to_string(),
            ));
        }
    }
    Ok(())
}

/// Whether every network of `inner` lies within `outer`. `None` (usable from anywhere) lies
/// within no list.
pub fn ip_nets_within(outer: &[IpNet], inner: Option<&[IpNet]>) -> bool {
    inner.is_some_and(|nets| nets.iter().all(|n| outer.iter().any(|o| o.contains(n))))
}

/// Tags from the first `if_jobs:filter_tags:<a,b,...>` scope, matching the
/// semantics of [`get_scope_tags`] (which is what the job runtime consults).
/// Returns `None` if no such scope is present.
fn first_filter_tags(scopes: Option<&[String]>) -> Option<Vec<&str>> {
    scopes?.iter().find_map(|s| {
        s.strip_prefix("if_jobs:filter_tags:")
            .map(|tags| tags.split(',').collect())
    })
}

/// Returns a predicate that checks whether `path` is within the token's
/// scope for `{domain}:{action}:{path}`. For tokens without scope
/// restrictions (no scopes at all, or only `if_jobs:filter_tags:*` scopes),
/// the predicate always returns `true`.
///
/// Pre-parses the token's scopes once so the returned closure can cheaply
/// filter large listings without re-parsing on each call.
pub fn build_scope_path_predicate(
    authed: &ApiAuthed,
    domain: &str,
    action: &str,
) -> impl Fn(&str) -> bool {
    // Mirror check_scopes semantics: a token is "scope-restricted" iff it has
    // at least one non-`if_jobs:filter_tags:` scope. Unparseable scopes still
    // count as restrictive — they just match nothing.
    let (is_scoped_token, parsed): (bool, Vec<ScopeDefinition>) = match authed.scopes.as_ref() {
        Some(scopes) => {
            let mut is_scoped = false;
            let parsed = scopes
                .iter()
                .filter(|s| !s.starts_with("if_jobs:filter_tags:"))
                .inspect(|_| is_scoped = true)
                .filter_map(|s| ScopeDefinition::from_scope_string(s).ok())
                .collect();
            (is_scoped, parsed)
        }
        None => (false, Vec::new()),
    };
    let extra_scopes = authed.extra_scopes.clone();
    let domain = domain.to_string();
    let action = action.to_string();

    move |path: &str| -> bool {
        if extra_scopes.as_deref().is_some_and(|e| {
            !windmill_common::scopes::extra_scopes_allow(e, &domain, &action, Some(path))
        }) {
            return false;
        }
        if !is_scoped_token {
            return true;
        }
        let required =
            match ScopeDefinition::from_required_scope_string(&format!("{domain}:{action}:{path}"))
            {
                Ok(r) => r,
                Err(_) => return false,
            };
        parsed.iter().any(|s| s.grants(&required))
    }
}

/// The same `domain:action` path grant as [`build_scope_path_predicate`], decomposed
/// into what a SQL `WHERE` clause needs so the filtering happens IN the query.
///
/// Filtering in SQL rather than dropping rows after the fetch is mandatory wherever
/// the result is paginated: a post-fetch filter makes a page's size — and any
/// continuation cursor derived from it — reveal the count of rows the caller cannot
/// see. `ScopePathFilter::allows` mirrors the emitted SQL, and a cross-check test
/// pins both to the predicate.
pub enum ScopePathFilter {
    /// Unscoped token, or a grant that covers every path: no restriction.
    AllowAll,
    /// A path is granted iff it equals an `exact` entry or sits at or under a
    /// `prefix` (from a `prefix/*` grant, matched on the `/` boundary). Both empty
    /// grants nothing.
    Restricted { exact: Vec<String>, prefix: Vec<String> },
}

impl ScopePathFilter {
    /// The paths both filters grant.
    pub fn intersect(self, other: ScopePathFilter) -> ScopePathFilter {
        let (a, b) = match (self, other) {
            (ScopePathFilter::AllowAll, f) | (f, ScopePathFilter::AllowAll) => return f,
            (a, b) => (a, b),
        };
        let (
            ScopePathFilter::Restricted { exact: ae, prefix: ap },
            ScopePathFilter::Restricted { exact: be, prefix: bp },
        ) = (&a, &b)
        else {
            return ScopePathFilter::Restricted { exact: vec![], prefix: vec![] };
        };
        let under = |p: &str, prefixes: &[String]| {
            prefixes.iter().any(|q| {
                p == q
                    || p.strip_prefix(q.as_str())
                        .is_some_and(|r| r.starts_with('/'))
            })
        };
        let exact = ae
            .iter()
            .filter(|p| b.allows(p))
            .chain(be.iter().filter(|p| a.allows(p)))
            .cloned()
            .collect();
        // Two subtrees meet only where one holds the other, so the deeper one is kept.
        let prefix = ap
            .iter()
            .filter(|p| under(p, bp))
            .chain(bp.iter().filter(|p| under(p, ap)))
            .cloned()
            .collect();
        ScopePathFilter::Restricted { exact, prefix }
    }

    /// Whether `path` is granted. Mirrors the SQL a caller builds from this filter,
    /// and the matching rule in `resource_matches_pattern`.
    pub fn allows(&self, path: &str) -> bool {
        match self {
            ScopePathFilter::AllowAll => true,
            ScopePathFilter::Restricted { exact, prefix } => {
                exact.iter().any(|e| e == path)
                    || prefix.iter().any(|p| {
                        path == p || path.strip_prefix(p).is_some_and(|r| r.starts_with('/'))
                    })
            }
        }
    }
}

/// Restrictions equivalent to `build_scope_path_predicate(authed, domain, action)`,
/// but pushable into SQL. See [`ScopePathFilter`]. Not for `jobs:run` scopes (whose
/// `kind` dimension this ignores), matching the predicate's path-domain use.
pub fn build_scope_path_filter(authed: &ApiAuthed, domain: &str, action: &str) -> ScopePathFilter {
    let (is_scoped_token, parsed): (bool, Vec<ScopeDefinition>) = match authed.scopes.as_ref() {
        Some(scopes) => {
            let mut is_scoped = false;
            let parsed = scopes
                .iter()
                .filter(|s| !s.starts_with("if_jobs:filter_tags:"))
                .inspect(|_| is_scoped = true)
                .filter_map(|s| ScopeDefinition::from_scope_string(s).ok())
                .collect();
            (is_scoped, parsed)
        }
        None => (false, Vec::new()),
    };
    let token = if is_scoped_token {
        scope_path_filter_of(&parsed, domain, action)
    } else {
        ScopePathFilter::AllowAll
    };
    let extra: Vec<ScopeDefinition> = authed
        .extra_scopes
        .iter()
        .flatten()
        .filter_map(|s| ScopeDefinition::from_scope_string(s).ok())
        .filter(|s| s.domain == domain)
        .collect();
    if extra.is_empty() {
        token
    } else {
        token.intersect(scope_path_filter_of(&extra, domain, action))
    }
}

/// The paths `parsed` grant for `domain:action`, as a [`ScopePathFilter`].
fn scope_path_filter_of(parsed: &[ScopeDefinition], domain: &str, action: &str) -> ScopePathFilter {
    let mut exact = Vec::new();
    let mut prefix = Vec::new();
    for s in parsed {
        if s.domain != domain {
            continue;
        }
        // `write` covers `read`, mirroring ScopeDefinition::includes' action rule.
        if !(s.action == action || (s.action == "write" && action == "read")) {
            continue;
        }
        match &s.resource {
            // A domain:action scope with no path part grants every path.
            None => return ScopePathFilter::AllowAll,
            Some(resources) => {
                for r in resources {
                    // `*` grants every path (resources_match's wildcard short-circuit).
                    if r == "*" {
                        return ScopePathFilter::AllowAll;
                    }
                    match r.strip_suffix("/*") {
                        Some(p) => prefix.push(p.to_string()),
                        None => exact.push(r.clone()),
                    }
                }
            }
        }
    }
    ScopePathFilter::Restricted { exact, prefix }
}

/// Assert the caller holds the instance-level `devops` role under their own
/// credentials.
///
/// `devops` is instance-level and [`is_devops_email`] is also true for
/// superadmins, so this gate is reachable by the same job token that
/// [`require_super_admin`] rejects, and is capped the same way
/// (GHSA-hfh4-cx4h-3fcr).
pub async fn require_devops_role(db: &DB, authed: &ApiAuthed) -> error::Result<()> {
    if authed.job_id.is_some() {
        return Err(Error::NotAuthorized(
            "This endpoint cannot be called with a job token ($WM_TOKEN). If a script \
             genuinely needs this, create a dedicated token from the User settings drawer \
             (the 'Tokens' section), store it as a secret, and use that token explicitly \
             instead of $WM_TOKEN."
                .to_owned(),
        ));
    }
    // `is_devops_email` is also true for a superadmin, which a token withholding those rights
    // must not pass as: only the account's own devops role counts then.
    let is_devops = if authed.super_admin_withheld {
        sqlx::query_scalar!(
            "SELECT devops FROM password WHERE email = $1",
            &authed.email
        )
        .fetch_optional(db)
        .await?
        .unwrap_or(false)
    } else {
        is_devops_email(db, &authed.email).await?
    };
    if is_devops {
        Ok(())
    } else {
        Err(Error::NotAuthorized(
            "This endpoint requires the caller to have the `devops` role".to_string(),
        ))
    }
}

// ------------ Folder ownership checks ------------

pub fn is_owner(ApiAuthed { is_admin, folders, .. }: &ApiAuthed, name: &str) -> bool {
    if *is_admin {
        true
    } else {
        folders.into_iter().any(|x| x.0 == name && x.2)
    }
}

pub fn require_is_owner(authed: &ApiAuthed, name: &str) -> Result<()> {
    if is_owner(authed, name) {
        Ok(())
    } else {
        Err(Error::NotAuthorized(format!(
            "You are not owner of the folder {}",
            name
        )))
    }
}

pub fn require_owner_of_path(authed: &ApiAuthed, path: &str) -> Result<()> {
    if authed.is_admin {
        return Ok(());
    }
    if !path.is_empty() {
        let splitted = path.split("/").collect::<Vec<&str>>();
        // A valid path is at least `<kind>/<name>` (e.g. `u/alice/...`,
        // `f/folder/...`). Guard the `splitted[1]` accesses below so a
        // malformed single-segment path returns a clear error instead of
        // panicking with an out-of-bounds index.
        if splitted.len() < 2 {
            return Err(Error::BadRequest(format!(
                "Invalid path '{}': a valid path starts with 'u/<user>/' or 'f/<folder>/'",
                path
            )));
        }
        if splitted[0] == "u" {
            if splitted[1] == authed.username {
                Ok(())
            } else {
                Err(Error::BadRequest(format!(
                    "only the owner {} is authorized to perform this operation",
                    splitted[1]
                )))
            }
        } else if splitted[0] == "f" {
            require_is_owner(authed, splitted[1])
        } else {
            Err(Error::BadRequest(format!(
                "Not recognized path kind: {}",
                path
            )))
        }
    } else {
        Err(Error::BadRequest(
            "Cannot be owner of an empty path".to_string(),
        ))
    }
}

// ------------ Scope tag helpers ------------

pub fn get_scope_tags(authed: &ApiAuthed) -> Option<Vec<&str>> {
    authed.scopes.as_ref()?.iter().find_map(|s| {
        if s.starts_with("if_jobs:filter_tags:") {
            Some(
                s.trim_start_matches("if_jobs:filter_tags:")
                    .split(",")
                    .collect::<Vec<_>>(),
            )
        } else {
            None
        }
    })
}

// ------------ Maybe refresh folders ------------

pub async fn maybe_refresh_folders(
    path: &str,
    w_id: &str,
    authed: ApiAuthed,
    db: &DB,
) -> ApiAuthed {
    use windmill_common::auth::{get_folders_for_user, get_groups_for_user};

    if authed.is_admin {
        return authed;
    }
    let splitted = path.split('/').collect::<Vec<_>>();
    if splitted.len() >= 2
        && splitted[0] == "f"
        && !authed.folders.iter().any(|(f, _, _)| f == splitted[1])
    {
        let name = &authed.username;
        let groups = get_groups_for_user(w_id, name, &authed.email, db)
            .await
            .ok()
            .unwrap_or_default();

        let folders = get_folders_for_user(w_id, name, &groups, db)
            .await
            .ok()
            .unwrap_or_default();
        ApiAuthed { folders, ..authed }
    } else {
        authed
    }
}

// ------------ Router-level gate for withdrawable operator rights ------------

/// Refuses every write (anything but GET/HEAD/OPTIONS) under the router it layers, unless the
/// workspace still grants operators `kind`. It sits on the router rather than in each handler so
/// that a route added later is covered without its author doing anything; read
/// `docs/operator-write-rights.md` before putting a new route under one of these routers.
pub async fn gate_operator_writes(
    State(kind): State<ManageKind>,
    Extension(db): Extension<DB>,
    Path(params): Path<HashMap<String, String>>,
    request: Request,
    next: Next,
) -> Result<Response> {
    if matches!(
        *request.method(),
        http::Method::GET | http::Method::HEAD | http::Method::OPTIONS
    ) {
        return Ok(next.run(request).await);
    }

    // Resolved here rather than taken as an extractor so that reads, which are the traffic under
    // these routers, do not pay for it.
    let (mut parts, body) = request.into_parts();
    let authed = <ApiAuthed as FromRequestParts<()>>::from_request_parts(&mut parts, &()).await?;

    // Absent only if this is layered outside `/w/{workspace_id}`, which is a wiring mistake:
    // refuse rather than let the write through unchecked.
    let w_id = params.get("workspace_id").ok_or_else(|| {
        Error::internal_err("operator write gate layered outside a workspaced router".to_string())
    })?;
    check_operator_can_manage(&db, w_id, &authed, kind).await?;

    Ok(next.run(Request::from_parts(parts, body)).await)
}

/// Whether a path of the jobs router starts a run on the caller's behalf. Anything under a run
/// prefix is, so a run route added later is gated without its author doing anything; the
/// exceptions are code tooling gated by `code` (dependency locks, inline dynamic selects) or steps
/// of a run already started (workflow-as-code), which a view-only member's scheduled or triggered
/// runs still need. A deployed dynamic select checks `run` in its handler, which tells it apart.
fn starts_run(path: &str) -> bool {
    let mut segments = path.trim_start_matches('/').split('/');
    match (segments.next(), segments.next()) {
        // Script previews check `run` in their handlers, after the in-job data table exemption.
        (Some("run" | "run_inline" | "run_wait_result"), Some("preview")) => false,
        (Some("run"), Some(next)) => !matches!(
            next,
            "dependencies"
                | "dependencies_async"
                | "flow_dependencies"
                | "flow_dependencies_async"
                | "dynamic_select"
                | "workflow_as_code"
        ),
        (
            Some(
                "run_wait_result" | "run_and_stream" | "run_inline" | "restart" | "add_batch_jobs",
            ),
            _,
        ) => true,
        _ => false,
    }
}

/// Refuses a run under the jobs router unless the caller's role holds `run`. Layered on the router
/// rather than per handler for the reason `gate_operator_writes` is; GET counts, since
/// `run_and_stream` and `run_wait_result` start runs over GET.
pub async fn gate_role_runs(
    Extension(db): Extension<DB>,
    request: Request,
    next: Next,
) -> Result<Response> {
    if matches!(
        *request.method(),
        http::Method::HEAD | http::Method::OPTIONS
    ) || !starts_run(request.uri().path())
    {
        return Ok(next.run(request).await);
    }
    let (mut parts, body) = request.into_parts();
    let Path(params) = <Path<HashMap<String, String>> as FromRequestParts<()>>::from_request_parts(
        &mut parts,
        &(),
    )
    .await
    .map_err(|e| {
        Error::internal_err(format!("run gate layered outside a workspaced router: {e}"))
    })?;
    let authed = <ApiAuthed as FromRequestParts<()>>::from_request_parts(&mut parts, &()).await?;
    let w_id = params.get("workspace_id").ok_or_else(|| {
        Error::internal_err("run gate layered outside a workspaced router".to_string())
    })?;
    windmill_common::workspaces::check_role_can_run(&db, w_id, &authed).await?;
    Ok(next.run(Request::from_parts(parts, body)).await)
}

// ------------ FromRequestParts impls (direct call to auth module) ------------

impl<S> FromRequestParts<S> for ApiAuthed
where
    S: Send + Sync,
{
    type Rejection = Error;

    async fn from_request_parts(
        parts: &mut Parts,
        _state: &S,
    ) -> std::result::Result<Self, Self::Rejection> {
        let opt_job_authed = OptJobAuthed::from_request_parts(parts, _state).await?;
        Ok(opt_job_authed.authed)
    }
}

impl<S> OptionalFromRequestParts<S> for ApiAuthed
where
    S: Send + Sync,
{
    type Rejection = std::convert::Infallible;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &S,
    ) -> std::result::Result<Option<Self>, Self::Rejection> {
        Ok(
            <Self as FromRequestParts<S>>::from_request_parts(parts, state)
                .await
                .ok(),
        )
    }
}

impl<S> FromRequestParts<S> for OptJobAuthed
where
    S: Send + Sync,
{
    type Rejection = Error;

    async fn from_request_parts(
        parts: &mut Parts,
        _state: &S,
    ) -> std::result::Result<Self, Self::Rejection> {
        // Swap out parts so we can pass ownership to resolve_opt_job_authed
        let owned_parts = std::mem::replace(parts, empty_parts());
        match auth::resolve_opt_job_authed(owned_parts).await {
            Ok((result, returned_parts)) => {
                *parts = returned_parts;
                Ok(result)
            }
            Err((err, returned_parts)) => {
                *parts = returned_parts;
                Err(err)
            }
        }
    }
}

fn empty_parts() -> Parts {
    let (parts, _body) = http::Request::new(()).into_parts();
    parts
}

// ------------ OptAuthed (optional auth extractor) ------------

#[derive(Clone, Debug)]
pub struct OptAuthed(pub Option<ApiAuthed>);

impl<S> FromRequestParts<S> for OptAuthed
where
    S: Send + Sync,
{
    type Rejection = (http::StatusCode, String);

    async fn from_request_parts(
        parts: &mut Parts,
        state: &S,
    ) -> std::result::Result<Self, Self::Rejection> {
        <ApiAuthed as FromRequestParts<S>>::from_request_parts(parts, state)
            .await
            .map(|authed| Self(Some(authed)))
            .or_else(|_| Ok(Self(None)))
    }
}

// ------------ fetch_api_authed helpers ------------

lazy_static::lazy_static! {
    static ref API_AUTHED_CACHE: quick_cache::sync::Cache<(String,String,String), ExpiringAuthCache> = quick_cache::sync::Cache::new(300);
}

#[allow(unused)]
pub async fn fetch_api_authed(
    username: String,
    email: String,
    w_id: &str,
    db: &DB,
    username_override: Option<String>,
) -> error::Result<ApiAuthed> {
    let permissioned_as = username_to_permissioned_as(username.as_str());
    fetch_api_authed_from_permissioned_as(permissioned_as, email, w_id, db, username_override).await
}

#[allow(unused)]
pub async fn fetch_api_authed_from_permissioned_as(
    permissioned_as: String,
    email: String,
    w_id: &str,
    db: &DB,
    username_override: Option<String>,
) -> error::Result<ApiAuthed> {
    // Keyed by the supplied address, so an entry built for a principal's previous holder is reused
    // while that address is still supplied, until its 120s expiry: a cached dispatch address is
    // evicted sooner, an app's stored one (a username deleted then reused) may not be. Accepted;
    // the rebuild after expiry is the current holder's.
    let key = (w_id.to_string(), permissioned_as.clone(), email.clone());

    let mut api_authed = match API_AUTHED_CACHE.get(&key) {
        Some(expiring_authed) if expiring_authed.expiry > chrono::Utc::now() => {
            tracing::debug!("API authed cache hit for user {}", email);
            expiring_authed.authed
        }
        _ => {
            tracing::debug!("API authed cache miss for user {}", email);

            let authed =
                fetch_authed_from_permissioned_as(&permissioned_as, &email, w_id, db).await?;

            let api_authed = ApiAuthed {
                username: authed.username,
                // The resolved one, not the address we were handed: that is the point of
                // `fetch_authed_from_permissioned_as` validating it against the principal's live
                // binding, and this value goes on to the job row, `job_perms` and the JWT.
                email: authed.email,
                is_admin: authed.is_admin,
                is_operator: authed.is_operator,
                groups: authed.groups,
                folders: authed.folders,
                scopes: authed.scopes,
                username_override: None,
                username_override_is_token_label: false,
                is_session_token: false,
                token_prefix: authed.token_prefix,
                read_only: false,
                job_id: None,
                credential_expiry: None,
                mcp_client: None,
                capabilities: None,
                allowed_ips: None,
                admin_withheld: false,
                super_admin_withheld: false,
                extra_scopes: None,
            };

            API_AUTHED_CACHE.insert(
                key,
                ExpiringAuthCache {
                    authed: api_authed.clone(),
                    expiry: chrono::Utc::now() + chrono::Duration::try_seconds(120).unwrap(),
                    job_id: None,
                },
            );

            api_authed
        }
    };

    // Callers pass a trigger or app identity here, never a token label.
    api_authed.set_acting_username_override(username_override);
    Ok(api_authed)
}

// ------------ Token creation ------------

#[derive(serde::Deserialize)]
pub struct NewToken {
    pub label: Option<String>,
    pub expiration: Option<chrono::DateTime<chrono::Utc>>,
    pub impersonate_email: Option<String>,
    pub scopes: Option<Vec<String>>,
    pub workspace_id: Option<String>,
    #[serde(default)]
    pub read_only: Option<bool>,
    /// Whether the token carries its owner's superadmin rights (admin in every workspace, the
    /// superadmin routes). `None` inherits them, except for an MCP token; the `tokens/create`
    /// handler turns `None` into `false`. Never grants rights the owner or caller lacks.
    #[serde(default)]
    pub super_admin: Option<bool>,
    /// Whether the token carries its owner's workspace admin rights, under the same rules as
    /// `super_admin` (`None` inherits, the handler withholds unless asked).
    #[serde(default)]
    pub admin: Option<bool>,
    /// IPs or CIDRs the token may be used from; `None` is anywhere. [`create_token_internal`]
    /// validates it and holds it within the caller's own.
    #[serde(default)]
    pub allowed_ips: Option<Vec<String>>,
}

impl NewToken {
    pub fn new(
        label: Option<String>,
        expiration: Option<chrono::DateTime<chrono::Utc>>,
        impersonate_email: Option<String>,
        scopes: Option<Vec<String>>,
        workspace_id: Option<String>,
        read_only: Option<bool>,
    ) -> Self {
        Self {
            label,
            expiration,
            impersonate_email,
            scopes,
            workspace_id,
            read_only,
            super_admin: None,
            admin: None,
            allowed_ips: None,
        }
    }
}

/// Low-level token mint shared by trusted callers (the user-facing
/// `tokens/create` handler and internal mints such as native-trigger webhook
/// tokens). It does NOT enforce that `token_config.scopes` is within the
/// caller's own scopes — callers exposed to untrusted input must call
/// [`ensure_scopes_within_caller`] first (internal narrowing mints intentionally
/// skip it, since their scopes derive from the action being authorized, not the
/// caller's token).
///
/// A token the system mints for itself with an `expiration` needs a label reserved in
/// `windmill_common::auth::is_user_token`, or its expiry alerts its owner (docs/auth-surface.md).
pub async fn create_token_internal(
    tx: &mut sqlx::PgConnection,
    db: &DB,
    authed: &ApiAuthed,
    token_config: NewToken,
) -> Result<String> {
    use tracing::Instrument;
    use windmill_audit::{audit_oss::audit_log, ActionKind};
    use windmill_common::{
        min_version::MIN_VERSION_SUPPORTS_TOKEN_HASH, utils::rd_string, worker::CLOUD_HOSTED,
    };

    if authed.extra_scopes.is_some() {
        return Err(Error::PermissionDenied(
            "A job token limited by extra scopes cannot create tokens".to_string(),
        ));
    }

    let token = rd_string(32);
    let t_hash = hash_token(&token);
    let t_prefix = token.get(..TOKEN_PREFIX_LEN).unwrap_or(&token);

    // Write plaintext token column until all workers support hash-based lookup
    let plaintext: Option<&str> = if MIN_VERSION_SUPPORTS_TOKEN_HASH.met().await {
        None
    } else {
        Some(&token)
    };

    let is_super_admin = sqlx::query_scalar!(
        "SELECT super_admin FROM password WHERE email = $1",
        authed.email
    )
    .fetch_optional(&mut *tx)
    .await?
    .unwrap_or(false);
    let is_mcp = token_config
        .scopes
        .as_deref()
        .is_some_and(|s| s.iter().any(|scope| scope.starts_with("mcp:")));
    // Held within the caller's own credential, so a token withholding them cannot mint one back.
    let is_super_admin = is_super_admin
        && !authed.super_admin_withheld
        && match token_config.super_admin {
            Some(requested) => requested,
            None => !is_mcp,
        };
    let carries_admin = token_config.admin.unwrap_or(true) && !authed.admin_withheld;
    // Here rather than in each handler: every token minted from a caller's identity (app SDK
    // and embed tokens, native trigger webhooks included) must inherit its IP restriction.
    let allowed_ips = token_ip_allowlist(
        authed.allowed_ips.as_deref(),
        token_config.allowed_ips.as_deref(),
    )?;
    if *CLOUD_HOSTED {
        let nb_tokens =
            sqlx::query_scalar!("SELECT COUNT(*) FROM token WHERE email = $1", &authed.email)
                .fetch_one(db)
                .await?;
        if nb_tokens.unwrap_or(0) >= 10000 {
            return Err(Error::BadRequest(
                "You have reached the maximum number of tokens (10000) on cloud. Contact support@windmill.dev to increase the limit"
                    .to_string(),
            ));
        }
    }
    let rows = sqlx::query!(
        "INSERT INTO token
            (token_hash, token_prefix, token, email, label, expiration, super_admin, scopes, workspace_id, read_only, allowed_ips, admin)
            SELECT $1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11::text[]::cidr[], $12
            WHERE $9::varchar IS NULL OR NOT EXISTS(
                SELECT 1 FROM workspace WHERE id = $9 AND deleted = true
            )",
        t_hash,
        t_prefix,
        plaintext as Option<&str>,
        authed.email,
        token_config.label,
        token_config.expiration,
        is_super_admin,
        token_config.scopes.as_ref().map(|x| x.as_slice()),
        token_config.workspace_id,
        token_config.read_only.unwrap_or(false),
        allowed_ips.as_deref(),
        carries_admin,
    )
    .execute(&mut *tx)
    .await?;
    if rows.rows_affected() == 0 {
        return Err(Error::BadRequest(
            "Cannot create a token for an archived workspace".to_string(),
        ));
    }

    register_token_expiry_notification(
        &mut *tx,
        &t_hash,
        token_config.label.as_deref(),
        token_config.expiration,
    )
    .await;

    let grant = TokenAuditGrant {
        label: token_config.label.as_deref(),
        expiration: token_config.expiration,
        scopes: token_config.scopes.as_deref(),
        workspace_id: token_config.workspace_id.as_deref(),
        read_only: token_config.read_only.unwrap_or(false),
        allowed_ips: allowed_ips.as_deref(),
        admin: carries_admin,
        super_admin: is_super_admin,
    }
    .params();
    audit_log(
        &mut *tx,
        authed,
        "users.token.create",
        ActionKind::Create,
        &"global",
        Some(t_prefix),
        Some(audit_params(&grant)),
    )
    .instrument(tracing::info_span!("token", email = &authed.email))
    .await?;

    Ok(token)
}

/// Insert a pending expiry notification row for user tokens that have an expiration.
/// Stores the token_hash so the join in check_expiring_tokens works even when
/// the plaintext token column is NULL (after hash migration).
pub async fn register_token_expiry_notification(
    tx: &mut sqlx::PgConnection,
    token_hash: &str,
    label: Option<&str>,
    expiration: Option<chrono::DateTime<chrono::Utc>>,
) {
    let Some(expiration) = expiration else { return };
    // System tokens don't get expiry notifications.
    if !windmill_common::auth::is_user_token(label) {
        return;
    }
    let warning_days = windmill_common::auth::TOKEN_EXPIRY_WARNING_DAYS;
    if expiration <= chrono::Utc::now() + chrono::Duration::days(warning_days.into()) {
        return;
    }
    if let Err(e) = sqlx::query!(
        "INSERT INTO token_expiry_notification (token_hash, expiration) VALUES ($1, $2) ON CONFLICT DO NOTHING",
        token_hash,
        expiration,
    )
    .execute(&mut *tx)
    .await
    {
        tracing::error!("Failed to register token expiry notification: {}", e);
    }
}

/// What a minted token row holds, recorded on its creation's audit entry. Token edits record
/// their fields' values before and after, so a token's history can be replayed from this.
pub struct TokenAuditGrant<'a> {
    pub label: Option<&'a str>,
    pub expiration: Option<chrono::DateTime<chrono::Utc>>,
    pub scopes: Option<&'a [String]>,
    pub workspace_id: Option<&'a str>,
    pub read_only: bool,
    pub allowed_ips: Option<&'a [String]>,
    pub admin: bool,
    pub super_admin: bool,
}

impl TokenAuditGrant<'_> {
    /// Each value JSON-encoded, so a `null` (none, never, anywhere) stays distinct from `""`.
    pub fn params(&self) -> Vec<(&'static str, String)> {
        let j = |v: serde_json::Value| v.to_string();
        vec![
            ("label", j(serde_json::json!(self.label))),
            ("expiration", j(serde_json::json!(self.expiration))),
            ("scopes", j(serde_json::json!(self.scopes))),
            ("workspace_id", j(serde_json::json!(self.workspace_id))),
            ("read_only", j(serde_json::json!(self.read_only))),
            ("allowed_ips", j(serde_json::json!(self.allowed_ips))),
            ("admin", j(serde_json::json!(self.admin))),
            ("super_admin", j(serde_json::json!(self.super_admin))),
        ]
    }
}

/// Audit parameters from owned values, as `audit_log` takes them.
pub fn audit_params<'a>(params: &'a [(&'a str, String)]) -> HashMap<&'a str, &'a str> {
    params.iter().map(|(k, v)| (*k, v.as_str())).collect()
}

/// Replace a token's pending expiry notification after its expiration changed, so a token
/// extended after its warning went out is warned again before the new date.
pub async fn reset_token_expiry_notification(
    tx: &mut sqlx::PgConnection,
    token_hash: &str,
    label: Option<&str>,
    expiration: Option<chrono::DateTime<chrono::Utc>>,
) -> Result<()> {
    sqlx::query!(
        "DELETE FROM token_expiry_notification WHERE token_hash = $1",
        token_hash
    )
    .execute(&mut *tx)
    .await?;
    register_token_expiry_notification(tx, token_hash, label, expiration).await;
    Ok(())
}

// ------------ Permission helpers ------------

pub fn get_perm_in_extra_perms_for_authed(
    v: serde_json::Value,
    authed: &ApiAuthed,
) -> Option<bool> {
    match v {
        serde_json::Value::Object(obj) => {
            let mut keys = vec![format!("u/{}", authed.username)];
            for g in authed.groups.iter() {
                keys.push(format!("g/{}", g));
            }
            let mut res = None;
            for k in keys {
                if let Some(v) = obj.get(&k) {
                    if let Some(v) = v.as_bool() {
                        if v {
                            return Some(true);
                        }
                        res = Some(v);
                    }
                }
            }
            res
        }
        _ => None,
    }
}

/// Write access granted by the path itself: admin, the owner of `u/<name>` or `f/<folder>`,
/// a member of the group of `g/<group>`, or a writer of the folder.
async fn is_namespace_writer<'e>(
    authed: &ApiAuthed,
    path: &str,
    w_id: &str,
    db: impl sqlx::PgExecutor<'e>,
) -> Result<bool> {
    if authed.is_admin || require_owner_of_path(authed, path).is_ok() {
        return Ok(true);
    }
    let mut parts = path.split('/');
    let (kind, name) = (parts.next(), parts.next());
    if let (Some("g"), Some(group)) = (kind, name) {
        return Ok(authed.groups.iter().any(|g| g == group));
    }
    if let (Some("f"), Some(folder)) = (kind, name) {
        let extra_perms = sqlx::query_scalar!(
            "SELECT extra_perms FROM folder WHERE name = $1 AND workspace_id = $2",
            folder,
            w_id
        )
        .fetch_optional(db)
        .await?;
        if let Some(perms) = extra_perms {
            return Ok(get_perm_in_extra_perms_for_authed(perms, authed).unwrap_or(false));
        }
    }
    Ok(false)
}

/// For the path an item is renamed to. The moved row keeps its own `extra_perms`, so whether
/// the destination may be written is decided from the path alone.
pub async fn require_rename_destination_writer<'e>(
    authed: &ApiAuthed,
    path: &str,
    w_id: &str,
    db: impl sqlx::PgExecutor<'e>,
) -> Result<()> {
    if is_namespace_writer(authed, path, w_id, db).await? {
        Ok(())
    } else {
        Err(Error::NotAuthorized(format!(
            "You don't have write permission at path {path}"
        )))
    }
}

pub async fn require_is_writer(
    authed: &ApiAuthed,
    path: &str,
    w_id: &str,
    db: DB,
    query: &str,
    kind: &str,
) -> Result<()> {
    if authed.is_admin {
        return Ok(());
    }
    if !path.is_empty() {
        if is_namespace_writer(authed, path, w_id, &db).await? {
            return Ok(());
        }
        let extra_perms = sqlx::query_scalar(query)
            .bind(path)
            .bind(w_id)
            .fetch_optional(&db)
            .await?;
        if let Some(perms) = extra_perms {
            let perm = get_perm_in_extra_perms_for_authed(perms, authed);
            match perm {
                Some(true) => Ok(()),
                Some(false) => Err(Error::BadRequest(format!(
                    "User {} is not a writer of {kind} path {path}",
                    authed.username
                ))),
                None => Err(Error::BadRequest(format!(
                    "User {} has neither read or write permission on {kind} {path}",
                    authed.username
                ))),
            }
        } else {
            Err(Error::BadRequest(format!(
                "{path} does not exist yet and user {} is not an owner of the parent folder",
                authed.username
            )))
        }
    } else {
        Err(Error::BadRequest(format!(
            "Cannot be writer of an empty path"
        )))
    }
}

// ------------ Preview access check ------------

pub fn require_path_read_access_for_preview(
    authed: &ApiAuthed,
    path: &Option<String>,
) -> Result<()> {
    let Some(path) = path else {
        return Ok(());
    };

    // Reject path traversal before any privilege-based short-circuit. A Preview's
    // path is request-supplied and bypasses the DB `proper_id` CHECK that deployed
    // runnables get; it then flows to the worker where it builds on-disk module
    // directories. A `..` segment or an absolute path could let a write escape the
    // per-job dir.
    if path.starts_with('/') || path.split('/').any(|seg| seg == "..") || path.contains('\0') {
        return Err(Error::BadRequest(format!(
            "Invalid path for preview job: {}",
            path
        )));
    }

    if authed.is_admin {
        return Ok(());
    }

    if path.is_empty() {
        return Ok(());
    }

    let splitted: Vec<&str> = path.split('/').collect();
    if splitted.len() < 2 {
        return Err(Error::BadRequest(format!(
            "Invalid path format for preview job: {}",
            path
        )));
    }

    match splitted[0] {
        "u" => {
            if splitted[1] == authed.username {
                Ok(())
            } else {
                Err(Error::BadRequest(format!(
                    "You can only run preview jobs in your own namespace (u/{}) or in folders you have read access to",
                    authed.username
                )))
            }
        }
        "f" => {
            let folder = splitted[1];
            if authed.folders.iter().any(|(f, _, _)| f == folder) {
                Ok(())
            } else {
                Err(Error::BadRequest(format!(
                    "You do not have read access to folder '{}'. Preview jobs require at least read access to the target folder.",
                    folder
                )))
            }
        }
        "hub" => Ok(()),
        _ => Err(Error::BadRequest(format!(
            "Invalid path format for preview job: {}. Path must start with 'u/' or 'f/'",
            path
        ))),
    }
}

#[cfg(test)]
mod route_classes_tests;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ip_nets_within_holds_lists_to_the_outer_networks() {
        let nets = |v: &[&str]| v.iter().map(|x| x.parse().unwrap()).collect::<Vec<IpNet>>();
        let outer = nets(&["10.0.0.0/8", "192.168.1.0/24"]);
        assert!(ip_nets_within(
            &outer,
            Some(&nets(&["10.1.2.3/32", "192.168.1.0/25"]))
        ));
        assert!(!ip_nets_within(&outer, Some(&nets(&["10.0.0.0/7"]))));
        assert!(!ip_nets_within(
            &outer,
            Some(&nets(&["10.1.0.0/16", "172.16.0.0/12"]))
        ));
        // Usable from anywhere lies within no list.
        assert!(!ip_nets_within(&outer, None));
        assert!(!ip_nets_within(&[], Some(&nets(&["10.0.0.1/32"]))));
    }

    fn authed_with_scopes(scopes: Option<Vec<&str>>) -> ApiAuthed {
        ApiAuthed {
            scopes: scopes.map(|v| v.into_iter().map(String::from).collect()),
            ..Default::default()
        }
    }

    /// `display_username` is what `push` credits a run to, so a token label standing in for
    /// it erases the caller from `created_by` and from the audit trail — irrecoverably when
    /// `permissioned_as` is an on-behalf-of identity that also takes the `username` slot.
    #[test]
    fn generic_token_label_credits_the_token_owner() {
        let owner_of = |label: &str| {
            let (username_override, username_override_is_token_label) =
                auth::username_override_from_label(Some(label.to_string()));
            ApiAuthed {
                username: "alice".into(),
                username_override,
                username_override_is_token_label,
                ..Default::default()
            }
        };

        // Arbitrary user-chosen labels, and the auto-generated MCP OAuth one.
        assert_eq!(owner_of("my-personal-token").display_username(), "alice");
        assert_eq!(
            owner_of("mcp-oauth-mcp-client-9f3a1c").display_username(),
            "alice"
        );

        // A trigger-*shaped* label is just as user-settable as any other, so it is credited
        // the same way. Its value is still kept as the override, for `require_job_read_access`.
        let webhookish = owner_of("webhook-f/svc/my_script");
        assert_eq!(webhookish.display_username(), "alice");
        assert_eq!(
            webhookish.username_override.as_deref(),
            Some("webhook-f/svc/my_script")
        );

        // Only labels `create_token` refuses to mint name the entity that fired the request.
        assert_eq!(
            owner_of("ephemeral-webhook-google-abc12").display_username(),
            "ephemeral-webhook-google-abc12"
        );

        // Minted by the editor through the public handler, so it names no principal either.
        assert_eq!(owner_of("Ephemeral lsp token").display_username(), "alice");

        // The SMTP trigger sets its `email-*` identity server-side rather than through a
        // label, so a token carrying that prefix is just a user token.
        assert_eq!(owner_of("email-f/team/inbox").display_username(), "alice");
        assert_eq!(
            owner_of("ephemeral-script-end-user-enduser42").display_username(),
            "enduser42"
        );

        // The end-user token forwards a `created_by` verbatim, and `created_by` is not
        // constrained to a username — a job launched before the owner was credited still
        // carries `label-*`. That is an end user, not this token's label, so it stands.
        assert_eq!(
            owner_of("ephemeral-script-end-user-label-alice").display_username(),
            "label-alice"
        );
    }

    /// A browser session is the one shape stamped `ui` and a job's token the one stamped `job`,
    /// each only once every worker can decode it. Every other label — every shape a member can
    /// pass to `create_token` — is `webhook`.
    #[test]
    fn only_sessions_and_job_tokens_are_not_stamped_webhook() {
        use windmill_common::min_version::MIN_VERSION;
        let kind_of = |label: Option<&str>| {
            ApiAuthed {
                is_session_token: windmill_common::auth::is_session_label(label),
                ..Default::default()
            }
            .trigger_or_fallback(None)
            .map(|t| t.trigger_kind.to_string())
        };

        let before = MIN_VERSION.load_full();
        MIN_VERSION.store(std::sync::Arc::new(semver::Version::new(0, 0, 0)));
        assert_eq!(kind_of(Some("session")), None, "unknown fleet");
        MIN_VERSION.store(std::sync::Arc::new(semver::Version::new(1, 775, 0)));
        assert_eq!(kind_of(Some("session")), None, "a worker predates ui");
        MIN_VERSION.store(std::sync::Arc::new(semver::Version::new(1, 776, 0)));
        assert_eq!(kind_of(Some("session")).as_deref(), Some("ui"));
        let job_id = uuid::Uuid::from_u128(1);
        let from_job = ApiAuthed { job_id: Some(job_id), ..Default::default() };
        let stamped = from_job.trigger_or_fallback(None).unwrap();
        assert_eq!(stamped.trigger_kind.to_string(), "job");
        assert_eq!(stamped.trigger_path, Some(job_id.to_string()));
        MIN_VERSION.store(std::sync::Arc::new(semver::Version::new(1, 775, 0)));
        let stamped = from_job.trigger_or_fallback(None).unwrap();
        assert_eq!(stamped.trigger_kind.to_string(), "webhook");
        assert_eq!(stamped.trigger_path, None);
        MIN_VERSION.store(before);

        for label in [
            Some("my-personal-token"),
            Some("webhook-f/svc/my_script"),
            Some("Ephemeral lsp token"),
            Some("ephemeral-script"),
            Some("ephemeral-webhook-google-abc12"),
            Some("mcp-oauth-mcp-client-9f3a1c"),
            Some(""),
            // A token created without a label.
            None,
        ] {
            assert_eq!(
                kind_of(label).as_deref(),
                Some("webhook"),
                "label {label:?}"
            );
        }
    }

    /// A trigger that built its own metadata must survive the fallback, or a scheduled or
    /// routed run started under a personal token would be re-attributed to a webhook.
    #[test]
    fn a_real_trigger_wins_over_the_token_fallback() {
        let authed = ApiAuthed::default();
        let schedule = TriggerMetadata::new(
            Some("u/alice/nightly".to_string()),
            JobTriggerKind::Schedule,
        );

        let kept = authed.trigger_or_fallback(Some(schedule)).unwrap();
        assert_eq!(kept.trigger_kind.to_string(), "schedule");
        assert_eq!(kept.trigger_path.as_deref(), Some("u/alice/nightly"));
    }

    // Regression tests for the Preview path traversal: a Preview's path skips the
    // DB `proper_id` CHECK and reaches the worker, where it builds on-disk module
    // dirs. Traversal must be rejected even for admins, who otherwise bypass the
    // namespace/folder access check.
    #[test]
    fn preview_path_rejects_traversal() {
        let admin = ApiAuthed { is_admin: true, username: "admin".into(), ..Default::default() };
        for path in [
            "u/admin/../../../../../../tmp/evil/payload",
            "../../tmp/evil",
            "/tmp/evil",
            "u/admin/ok/../../../../etc/cron.d/x",
        ] {
            assert!(
                require_path_read_access_for_preview(&admin, &Some(path.to_string())).is_err(),
                "expected traversal path to be rejected: {path}"
            );
        }
    }

    #[test]
    fn preview_path_allows_legitimate_paths() {
        let alice = ApiAuthed { username: "alice".into(), ..Default::default() };
        assert!(require_path_read_access_for_preview(&alice, &None).is_ok());
        assert!(require_path_read_access_for_preview(&alice, &Some(String::new())).is_ok());
        assert!(
            require_path_read_access_for_preview(&alice, &Some("u/alice/my_script".into())).is_ok()
        );

        let admin = ApiAuthed { is_admin: true, username: "admin".into(), ..Default::default() };
        assert!(
            require_path_read_access_for_preview(&admin, &Some("hub/foo/bar/baz".into())).is_ok()
        );
        // `..` only as a substring of a segment is a valid name, not traversal.
        assert!(
            require_path_read_access_for_preview(&admin, &Some("f/team/my..script".into())).is_ok()
        );
    }

    // Regression for WIN-2157: a malformed single-segment path (e.g. a draft
    // saved at a bare `u`) must return a clear error, not panic on the
    // `splitted[1]` index. Non-admins reach this branch (admins short-circuit).
    #[test]
    fn require_owner_of_path_rejects_malformed_path_without_panicking() {
        let alice = ApiAuthed { username: "alice".into(), ..Default::default() };
        for path in ["u", "f", "g", "nonsense"] {
            let err =
                require_owner_of_path(&alice, path).expect_err("malformed path must be rejected");
            assert!(
                matches!(err, Error::BadRequest(_)),
                "expected BadRequest for '{path}', got {err:?}"
            );
        }
        // A well-formed foreign path returns the owner error, not a malformed one.
        assert!(require_owner_of_path(&alice, "u/bob/script").is_err());
        // The user's own namespace resolves.
        assert!(require_owner_of_path(&alice, "u/alice/script").is_ok());
    }

    #[test]
    fn path_filters_intersect_to_what_both_grant() {
        let restricted = |exact: &[&str], prefix: &[&str]| ScopePathFilter::Restricted {
            exact: exact.iter().map(|s| s.to_string()).collect(),
            prefix: prefix.iter().map(|s| s.to_string()).collect(),
        };
        let both = restricted(&["f/a/x", "u/bob/y"], &["f/team", "f/other/sub"])
            .intersect(restricted(&["u/bob/y"], &["f/team/deep", "f/other", "f/a"]));
        for (path, allowed) in [
            ("f/a/x", true),
            ("u/bob/y", true),
            ("f/team/deep/z", true),
            ("f/other/sub/z", true),
            ("f/team/z", false),
            ("f/other/z", false),
            ("f/a/other", false),
        ] {
            assert_eq!(both.allows(path), allowed, "{path}");
        }
        assert!(matches!(
            ScopePathFilter::AllowAll.intersect(restricted(&[], &[])),
            ScopePathFilter::Restricted { .. }
        ));
    }

    #[test]
    fn check_scopes_reads_the_required_path_literally() {
        let authed = authed_with_scopes(Some(vec![
            "jobs:run:scripts:u/alice/ping",
            "resources:read:f/team/*",
        ]));
        assert!(check_scopes(&authed, || "jobs:run:scripts:u/alice/ping".into()).is_ok());
        assert!(check_scopes(&authed, || "resources:read:f/team/db".into()).is_ok());
        for required in [
            "jobs:run:scripts:hub/1/x,u/alice/ping",
            "jobs:run:scripts:hub/1/x,*",
            "jobs:run:scripts:*",
            "jobs:run:scripts:u/*",
            "resources:read:CUSTOM_INSTANCE_DB/x,f/team/db",
            "resources:read:*",
            "resources:read:f/*",
        ] {
            assert!(
                check_scopes(&authed, || required.to_string()).is_err(),
                "{required}"
            );
        }
        let allowed = build_scope_path_predicate(&authed, "resources", "read");
        assert!(!allowed("x,f/team/db"));
        assert!(!allowed("*"));
    }

    #[test]
    fn check_scopes_names_the_whole_scope_a_path_scoped_token_lacks() {
        let authed = authed_with_scopes(Some(vec!["variables:read:u/alice/x"]));
        let err = check_scopes(&authed, || "variables:read".into())
            .unwrap_err()
            .to_string();
        assert!(err.contains("add variables:read."), "{err}");
        let err = check_scopes(&authed, || "resources:write".into())
            .unwrap_err()
            .to_string();
        assert!(!err.contains("path-scoped"), "{err}");
    }

    #[test]
    fn predicate_no_scopes_allows_all() {
        let authed = authed_with_scopes(None);
        let allowed = build_scope_path_predicate(&authed, "resources", "read");
        assert!(allowed("u/alice/anything"));
        assert!(allowed("u/bob/other"));
    }

    #[test]
    fn predicate_tag_filter_only_allows_all() {
        let authed = authed_with_scopes(Some(vec!["if_jobs:filter_tags:default"]));
        let allowed = build_scope_path_predicate(&authed, "resources", "read");
        assert!(allowed("u/alice/foo"));
    }

    #[test]
    fn predicate_single_resource_scope_filters_others() {
        // Regression test for WIN-1981: a token scoped to one resource must
        // not match unrelated paths in listings (e.g. /resources/list_search).
        let authed = authed_with_scopes(Some(vec!["resources:read:u/alice/allowed_resource"]));
        let allowed = build_scope_path_predicate(&authed, "resources", "read");
        assert!(allowed("u/alice/allowed_resource"));
        assert!(!allowed("u/alice/other_resource"));
        assert!(!allowed("u/bob/foo"));
    }

    #[test]
    fn predicate_wildcard_scope_matches_subtree() {
        let authed = authed_with_scopes(Some(vec!["resources:read:f/team/*"]));
        let allowed = build_scope_path_predicate(&authed, "resources", "read");
        assert!(allowed("f/team/db"));
        assert!(allowed("f/team/sub/nested"));
        assert!(!allowed("f/other/db"));
    }

    #[test]
    fn predicate_wrong_domain_is_rejected() {
        let authed = authed_with_scopes(Some(vec!["variables:read:u/alice/secret"]));
        let allowed = build_scope_path_predicate(&authed, "resources", "read");
        assert!(!allowed("u/alice/secret"));
    }

    #[test]
    fn predicate_write_implies_read() {
        let authed = authed_with_scopes(Some(vec!["resources:write:u/alice/foo"]));
        let allowed = build_scope_path_predicate(&authed, "resources", "read");
        assert!(allowed("u/alice/foo"));
        assert!(!allowed("u/alice/bar"));
    }

    // The SQL-pushable filter must grant exactly what the post-fetch predicate does:
    // any divergence either leaks/over-grants (filter looser) or hides authorized
    // rows (filter tighter). Cross-check both over a matrix of scope sets and paths.
    #[test]
    fn scope_path_filter_agrees_with_predicate() {
        let scope_sets: Vec<Option<Vec<&str>>> = vec![
            None,
            Some(vec![]),
            Some(vec!["if_jobs:filter_tags:default"]),
            Some(vec!["resources:read"]),
            Some(vec!["resources:read:*"]),
            Some(vec!["resources:read:u/alice/foo"]),
            Some(vec!["resources:read:f/team/*"]),
            Some(vec!["resources:write:f/team/*"]),
            Some(vec!["resources:read:u/alice/foo,f/team/*"]),
            Some(vec!["variables:read:f/team/*"]),
            Some(vec!["resources:read:f/team", "resources:read:f/team2/*"]),
        ];
        let paths = [
            "u/alice/foo",
            "u/alice/foobar",
            "u/bob/foo",
            "f/team",
            "f/team/db",
            "f/team/sub/nested",
            "f/team2",
            "f/other/db",
        ];
        for scopes in &scope_sets {
            let authed = authed_with_scopes(scopes.clone());
            let predicate = build_scope_path_predicate(&authed, "resources", "read");
            let filter = build_scope_path_filter(&authed, "resources", "read");
            for path in paths {
                assert_eq!(
                    filter.allows(path),
                    predicate(path),
                    "mismatch for scopes {scopes:?} path {path}"
                );
            }
        }
    }

    fn opt_scopes(scopes: Option<Vec<&str>>) -> Option<Vec<String>> {
        scopes.map(|v| v.into_iter().map(String::from).collect())
    }

    // Regression tests for WIN-1999: scoped user tokens must not be able to
    // mint or rescope credentials with broader privileges than themselves.

    #[test]
    fn unscoped_caller_can_grant_anything() {
        let authed = authed_with_scopes(None);
        assert!(ensure_scopes_within_caller(&authed, None).is_ok());
        assert!(ensure_scopes_within_caller(
            &authed,
            opt_scopes(Some(vec!["jobs:run:scripts"])).as_deref()
        )
        .is_ok());
    }

    #[test]
    fn filter_tags_only_caller_is_unrestricted_on_domain_action_dimension() {
        // The domain/action/resource subset check treats filter-tags-only as
        // unrestricted, mirroring check_scopes/check_route_access. The tag
        // dimension is checked separately (see filter_tags_dimension_is_monotonic).
        let authed = authed_with_scopes(Some(vec!["if_jobs:filter_tags:default"]));
        assert!(ensure_scopes_within_caller(
            &authed,
            opt_scopes(Some(vec!["users:write", "if_jobs:filter_tags:default"])).as_deref()
        )
        .is_ok());
    }

    #[test]
    fn filter_tags_dimension_is_monotonic() {
        // Caller restricted to tag fence "a" cannot drop the fence …
        let single = authed_with_scopes(Some(vec!["if_jobs:filter_tags:a"]));
        assert!(ensure_scopes_within_caller(&single, None).is_err());
        assert!(
            ensure_scopes_within_caller(&single, opt_scopes(Some(vec!["users:read"])).as_deref())
                .is_err(),
            "minting a token without filter_tags must be rejected"
        );
        // … cannot widen to a tag it lacks …
        assert!(ensure_scopes_within_caller(
            &single,
            opt_scopes(Some(vec!["if_jobs:filter_tags:a,b"])).as_deref()
        )
        .is_err());
        // … and cannot mint a token fenced on a disjoint tag.
        assert!(ensure_scopes_within_caller(
            &single,
            opt_scopes(Some(vec!["if_jobs:filter_tags:b"])).as_deref()
        )
        .is_err());
        // Narrowing or matching the tag fence is allowed.
        let multi = authed_with_scopes(Some(vec!["if_jobs:filter_tags:a,b"]));
        assert!(ensure_scopes_within_caller(
            &multi,
            opt_scopes(Some(vec!["if_jobs:filter_tags:a"])).as_deref()
        )
        .is_ok());
        assert!(ensure_scopes_within_caller(
            &multi,
            opt_scopes(Some(vec!["if_jobs:filter_tags:a,b"])).as_deref()
        )
        .is_ok());
        // A caller with a real scope plus a tag fence cannot drop just the fence.
        let mixed = authed_with_scopes(Some(vec!["jobs:run:scripts", "if_jobs:filter_tags:a"]));
        assert!(ensure_scopes_within_caller(
            &mixed,
            opt_scopes(Some(vec!["jobs:run:scripts"])).as_deref()
        )
        .is_err());
        assert!(ensure_scopes_within_caller(
            &mixed,
            opt_scopes(Some(vec!["jobs:run:scripts", "if_jobs:filter_tags:a"])).as_deref()
        )
        .is_ok());
        // An unrestricted caller may grant filter_tags freely.
        let unscoped = authed_with_scopes(None);
        assert!(ensure_scopes_within_caller(
            &unscoped,
            opt_scopes(Some(vec!["if_jobs:filter_tags:x"])).as_deref()
        )
        .is_ok());
    }

    #[test]
    fn scoped_caller_cannot_mint_unscoped_token() {
        // Primitive 2 in the report: a users:write token minting an unscoped token.
        let authed = authed_with_scopes(Some(vec!["users:write"]));
        assert!(ensure_scopes_within_caller(&authed, None).is_err());
        // Empty scope list is effectively unscoped and must also be rejected.
        assert!(ensure_scopes_within_caller(&authed, Some(&[])).is_err());
        // A scope list of only tag filters is effectively unscoped too.
        assert!(ensure_scopes_within_caller(
            &authed,
            opt_scopes(Some(vec!["if_jobs:filter_tags:default"])).as_deref()
        )
        .is_err());
    }

    #[test]
    fn scoped_caller_cannot_remove_its_own_scopes() {
        // Primitive 3 in the report: a users:write token setting its scopes to null.
        let authed = authed_with_scopes(Some(vec!["users:write"]));
        assert!(ensure_scopes_within_caller(&authed, None).is_err());
    }

    #[test]
    fn scoped_caller_cannot_grant_scope_it_lacks() {
        let authed = authed_with_scopes(Some(vec!["users:write"]));
        assert!(ensure_scopes_within_caller(
            &authed,
            opt_scopes(Some(vec!["jobs:run:scripts"])).as_deref()
        )
        .is_err());
    }

    #[test]
    fn scoped_caller_can_grant_subset_of_own_scopes() {
        let authed = authed_with_scopes(Some(vec!["users:write", "jobs:run:scripts"]));
        // Equal scope is allowed.
        assert!(ensure_scopes_within_caller(
            &authed,
            opt_scopes(Some(vec!["jobs:run:scripts"])).as_deref()
        )
        .is_ok());
        // write implies read, so a narrower read scope is allowed.
        assert!(ensure_scopes_within_caller(
            &authed,
            opt_scopes(Some(vec!["users:read"])).as_deref()
        )
        .is_ok());
        // Tag filters narrow further and are always permitted.
        assert!(ensure_scopes_within_caller(
            &authed,
            opt_scopes(Some(vec!["users:read", "if_jobs:filter_tags:default"])).as_deref()
        )
        .is_ok());
        // A `*` path grant spans the domain, so it may mint the unqualified form a
        // whole-collection read requires; a listed path may not.
        let wildcard = authed_with_scopes(Some(vec!["resources:read:*"]));
        assert!(ensure_scopes_within_caller(
            &wildcard,
            opt_scopes(Some(vec!["resources:read"])).as_deref()
        )
        .is_ok());
        let path_scoped = authed_with_scopes(Some(vec!["resources:read:f/team/db"]));
        assert!(ensure_scopes_within_caller(
            &path_scoped,
            opt_scopes(Some(vec!["resources:read"])).as_deref()
        )
        .is_err());
        // Apps `write` covers `run`, so an app-editor token can mint the run-only
        // credential for the same app — but only within its own resource subtree,
        // and the equivalence stays Apps-only.
        let app_editor = authed_with_scopes(Some(vec!["apps:write:u/me/a", "jobs:write"]));
        assert!(ensure_scopes_within_caller(
            &app_editor,
            opt_scopes(Some(vec!["apps:run:u/me/a"])).as_deref()
        )
        .is_ok());
        assert!(ensure_scopes_within_caller(
            &app_editor,
            opt_scopes(Some(vec!["apps:run:u/me/b"])).as_deref()
        )
        .is_err());
        assert!(ensure_scopes_within_caller(
            &app_editor,
            opt_scopes(Some(vec!["jobs:run"])).as_deref()
        )
        .is_err());
    }

    #[test]
    fn scoped_caller_cannot_broaden_resource_scope() {
        let authed = authed_with_scopes(Some(vec!["scripts:read:f/team/*"]));
        // Narrower resource within the subtree is allowed.
        assert!(ensure_scopes_within_caller(
            &authed,
            opt_scopes(Some(vec!["scripts:read:f/team/sub"])).as_deref()
        )
        .is_ok());
        // A nested subtree within the caller's subtree is allowed.
        assert!(ensure_scopes_within_caller(
            &authed,
            opt_scopes(Some(vec!["scripts:read:f/team/sub/*"])).as_deref()
        )
        .is_ok());
        // The subtree root itself is allowed.
        assert!(ensure_scopes_within_caller(
            &authed,
            opt_scopes(Some(vec!["scripts:read:f/team"])).as_deref()
        )
        .is_ok());
        // A path outside the subtree is rejected.
        assert!(ensure_scopes_within_caller(
            &authed,
            opt_scopes(Some(vec!["scripts:read:f/other/x"])).as_deref()
        )
        .is_err());
        // read caller cannot grant write.
        assert!(ensure_scopes_within_caller(
            &authed,
            opt_scopes(Some(vec!["scripts:write:f/team/db"])).as_deref()
        )
        .is_err());
    }

    #[test]
    fn mcp_scopes_require_byte_identical_match() {
        // Regression for the access-grant-OR vs runtime-MCP-parser confusion:
        // ScopeDefinition treats `mcp:scripts` as an unrestricted-resource scope
        // and `mcp:scripts:*` as a strictly narrower one, so generic containment
        // would silently allow widening. The MCP runtime however ignores
        // `mcp:scripts` (unrecognized) while `mcp:scripts:*` grants all scripts.
        // Legitimate MCP token issuance is the OAuth gateway, not these
        // user-token endpoints, so MCP scopes must match the caller verbatim.

        // The bypass the reviewer flagged: malformed `mcp:scripts` would widen
        // into the real `mcp:scripts:*` under generic containment.
        let bypass = authed_with_scopes(Some(vec!["users:write", "mcp:scripts"]));
        assert!(ensure_scopes_within_caller(
            &bypass,
            opt_scopes(Some(vec!["users:write", "mcp:scripts:*"])).as_deref()
        )
        .is_err());

        // A caller without any MCP scope cannot grant one (widening on the MCP
        // dimension), even if the rest of the requested scopes are within reach.
        let no_mcp = authed_with_scopes(Some(vec!["users:write"]));
        assert!(ensure_scopes_within_caller(
            &no_mcp,
            opt_scopes(Some(vec!["users:write", "mcp:scripts:*"])).as_deref()
        )
        .is_err());

        // Byte-identical MCP scope passes; an additional non-matching MCP scope
        // alongside it does not.
        let mcp_caller = authed_with_scopes(Some(vec!["mcp:scripts:*"]));
        assert!(ensure_scopes_within_caller(
            &mcp_caller,
            opt_scopes(Some(vec!["mcp:scripts:*"])).as_deref()
        )
        .is_ok());
        assert!(ensure_scopes_within_caller(
            &mcp_caller,
            opt_scopes(Some(vec!["mcp:scripts:*", "mcp:flows:*"])).as_deref()
        )
        .is_err());

        // Even a narrowing within MCP semantics (`mcp:all` → `mcp:scripts:*`)
        // is rejected by the byte-identical rule. This is intentional — these
        // endpoints are not the legitimate path for narrowing MCP tokens.
        let mcp_all = authed_with_scopes(Some(vec!["mcp:all"]));
        assert!(ensure_scopes_within_caller(
            &mcp_all,
            opt_scopes(Some(vec!["mcp:scripts:*"])).as_deref()
        )
        .is_err());
        assert!(ensure_scopes_within_caller(
            &mcp_all,
            opt_scopes(Some(vec!["mcp:all", "mcp:session"])).as_deref()
        )
        .is_ok());
    }

    #[test]
    fn mcp_grant_keeps_every_caller_scope() {
        let fenced = authed_with_scopes(Some(vec!["mcp:all", "mcp:workspaces:a", "users:write"]));
        for requested in [
            vec!["mcp:all"],
            vec!["mcp:all", "users:write"],
            vec!["mcp:all", "mcp:workspaces:a"],
        ] {
            assert!(
                ensure_scopes_within_caller(&fenced, opt_scopes(Some(requested)).as_deref())
                    .is_err()
            );
        }
        assert!(ensure_scopes_within_caller(
            &fenced,
            opt_scopes(Some(vec![
                "mcp:all",
                "mcp:workspaces:a",
                "users:write",
                "mcp:session"
            ]))
            .as_deref()
        )
        .is_ok());
        // A grant without MCP scopes is held to ordinary containment.
        assert!(ensure_scopes_within_caller(
            &fenced,
            opt_scopes(Some(vec!["users:write"])).as_deref()
        )
        .is_ok());
    }

    #[test]
    fn scoped_caller_cannot_escalate_to_wildcard_or_superset() {
        // Regression for the access-grant-OR vs subset-containment confusion:
        // ScopeDefinition::includes would (incorrectly) allow all of these.
        let star = authed_with_scopes(Some(vec!["scripts:read:f/team/a"]));
        // Minting `*` from a single-path scope must be rejected.
        assert!(ensure_scopes_within_caller(
            &star,
            opt_scopes(Some(vec!["scripts:read:*"])).as_deref()
        )
        .is_err());
        // Minting a broader subtree must be rejected.
        assert!(ensure_scopes_within_caller(
            &star,
            opt_scopes(Some(vec!["scripts:read:f/team/*"])).as_deref()
        )
        .is_err());

        // A comma-separated list that adds an uncovered resource must be rejected,
        // even though one element overlaps the caller's scope.
        let list = authed_with_scopes(Some(vec!["scripts:read:f/team/a"]));
        assert!(ensure_scopes_within_caller(
            &list,
            opt_scopes(Some(vec!["scripts:read:f/team/a,f/other/b"])).as_deref()
        )
        .is_err());

        // A subset of a multi-resource caller scope is allowed.
        let multi = authed_with_scopes(Some(vec!["scripts:read:f/team/a,f/team/b"]));
        assert!(ensure_scopes_within_caller(
            &multi,
            opt_scopes(Some(vec!["scripts:read:f/team/a"])).as_deref()
        )
        .is_ok());

        // A wildcard caller covers any subset, but not `*`-less escalation rules apply
        // only when the caller itself lacks `*`.
        let wildcard = authed_with_scopes(Some(vec!["scripts:read:*"]));
        assert!(ensure_scopes_within_caller(
            &wildcard,
            opt_scopes(Some(vec!["scripts:read:f/team/a"])).as_deref()
        )
        .is_ok());
    }
}
