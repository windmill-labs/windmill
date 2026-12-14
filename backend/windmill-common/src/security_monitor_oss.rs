/*
 * Author: Windmill Labs, Inc
 * Copyright: Windmill Labs, Inc 2026
 * This file and its contents are licensed under the AGPLv3 License.
 * Please see the included NOTICE for copyright information and
 * LICENSE-AGPL for a copy of the license.
 */

//! The security monitor (the `security_monitor` setting) is an Enterprise Edition feature: it scans
//! the audit log and instance state for suspicious activity and alerts the superadmins and the
//! configured recipients. A community build stores the setting but never scans.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::instance_config::CriticalErrorChannel;

#[cfg(all(feature = "private", feature = "enterprise"))]
pub use crate::security_monitor_ee::tick;

#[cfg(not(all(feature = "private", feature = "enterprise")))]
pub async fn tick(_db: &crate::DB, _model: &dyn TriageModel) {}

/// The model the monitor triages findings with. Implemented where the instance AI credentials
/// are resolved (`windmill-api`), which this crate cannot depend on.
#[async_trait::async_trait]
pub trait TriageModel: Send + Sync {
    /// One completion on the instance AI config. The implementation records the usage under
    /// [`USAGE_SOURCE`] in the `admins` workspace.
    async fn complete(
        &self,
        ai: &AiTriageSettings,
        system: &str,
        user: &str,
    ) -> Result<String, String>;
}

/// `ai_token_usage.source` for the monitor's model calls.
pub const USAGE_SOURCE: &str = "security_monitor";
/// `ai_token_usage.email` for the monitor's model calls: no user makes them.
pub const USAGE_EMAIL: &str = "security_monitor";

#[derive(Deserialize, Serialize, Clone, Debug)]
#[cfg_attr(feature = "instance_config_schema", derive(schemars::JsonSchema))]
pub struct SecurityMonitorSettings {
    #[serde(default)]
    pub enabled: bool,
    /// Where alerts go besides the superadmins. Security contacts need not be Windmill users.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub recipients: Vec<CriticalErrorChannel>,
    /// Also email every superadmin (through the instance SMTP settings).
    #[serde(default = "default_true")]
    pub notify_superadmins: bool,
    /// Send medium-severity alerts as one digest at most once an hour. High severity is always
    /// sent at once.
    #[serde(default = "default_true")]
    pub digest_medium: bool,
    /// Per-rule overrides, keyed by [`Rule::id`]. A rule missing here keeps its defaults.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub rules: BTreeMap<String, RuleSettings>,
    /// Triage findings with a model from the instance AI settings before delivering them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ai: Option<AiTriageSettings>,
}

#[derive(Deserialize, Serialize, Clone, Debug)]
#[cfg_attr(feature = "instance_config_schema", derive(schemars::JsonSchema))]
pub struct AiTriageSettings {
    /// A provider configured in the instance AI settings, e.g. `anthropic`.
    pub provider: String,
    pub model: String,
    /// Input plus output tokens the monitor may spend in a calendar month (UTC). Once reached,
    /// findings are delivered without triage until the month ends.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub monthly_token_budget: Option<u64>,
}

fn default_true() -> bool {
    true
}

#[derive(Deserialize, Serialize, Clone, Debug, Default)]
#[cfg_attr(feature = "instance_config_schema", derive(schemars::JsonSchema))]
pub struct RuleSettings {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub enabled: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub threshold: Option<u32>,
    /// Users whose own actions do not raise this rule, by email (case-insensitive).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub exempt_users: Vec<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Severity {
    Medium,
    High,
}

impl Severity {
    pub fn as_str(self) -> &'static str {
        match self {
            Severity::Medium => "medium",
            Severity::High => "high",
        }
    }
}

pub struct Rule {
    pub id: &'static str,
    pub default_enabled: bool,
    /// `None` for a rule that fires on any occurrence.
    pub default_threshold: Option<u32>,
    pub severity: Severity,
}

const fn rule(
    id: &'static str,
    default_enabled: bool,
    default_threshold: Option<u32>,
    severity: Severity,
) -> Rule {
    Rule { id, default_enabled, default_threshold, severity }
}

/// Failed logins per email or per client IP within ten minutes.
pub const BRUTE_FORCE: Rule = rule("brute_force", true, Some(10), Severity::High);
pub const IMPERSONATION: Rule = rule("impersonation", true, None, Severity::High);
/// Someone became a superadmin, a devops user or a workspace admin.
pub const PRIVILEGE_GRANT: Rule = rule("privilege_grant", true, None, Severity::High);
/// A token was created that holds superadmin rights and never expires.
pub const RISKY_TOKEN: Rule = rule("risky_token", true, None, Severity::Medium);
/// A change to an instance setting that weakens authentication, auditing or job isolation.
pub const CONFIG_TAMPER: Rule = rule("config_tamper", true, None, Severity::High);
/// A superadmin or workspace admin signed in from an address not seen for them in 30 days.
pub const LOGIN_NEW_IP_PRIVILEGED: Rule =
    rule("login_new_ip_privileged", false, None, Severity::Medium);
/// Secrets read by one user within ten minutes.
pub const SECRET_READ_BURST: Rule = rule("secret_read_burst", false, Some(50), Severity::Medium);
/// Changes to this monitor's own settings. Not in [`RULES`], so it cannot be turned off: whoever
/// could turn it off is who it watches.
pub const MONITOR_TAMPER: Rule = rule("monitor_tamper", true, None, Severity::High);

/// Sent once a month when the triage budget runs out. Not configurable, like [`MONITOR_TAMPER`].
pub const AI_BUDGET: Rule = rule("ai_budget", true, None, Severity::Medium);

/// Rules whose findings name no user who can be trusted to have acted: a brute force's subject is
/// the targeted email, chosen by whoever sends the logins, and a risky token's is its owner,
/// whom anyone impersonating them can create one for.
const NOT_EXEMPTIBLE: &[&str] = &[BRUTE_FORCE.id, RISKY_TOKEN.id];

/// The rules settings may name. `frontend/src/lib/components/instanceSettings/SecurityMonitor.svelte`
/// lists the same ids and defaults to draw them.
pub const RULES: &[Rule] = &[
    BRUTE_FORCE,
    IMPERSONATION,
    PRIVILEGE_GRANT,
    RISKY_TOKEN,
    CONFIG_TAMPER,
    LOGIN_NEW_IP_PRIVILEGED,
    SECRET_READ_BURST,
];

impl SecurityMonitorSettings {
    pub fn parse(value: &serde_json::Value) -> Result<Self, String> {
        let settings: Self = serde_json::from_value(value.clone())
            .map_err(|e| format!("invalid security_monitor setting: {e}"))?;
        for (id, overrides) in &settings.rules {
            let Some(known) = RULES.iter().find(|r| r.id == id) else {
                return Err(format!("unknown security monitor rule `{id}`"));
            };
            match overrides.threshold {
                Some(_) if known.default_threshold.is_none() => {
                    return Err(format!("rule `{id}` takes no threshold"))
                }
                Some(0) => return Err(format!("rule `{id}`: threshold must be at least 1")),
                _ => {}
            }
            if !overrides.exempt_users.is_empty() && NOT_EXEMPTIBLE.contains(&known.id) {
                return Err(format!("rule `{id}` takes no exempt users"));
            }
        }
        if let Some(ai) = &settings.ai {
            if ai.provider.trim().is_empty() || ai.model.trim().is_empty() {
                return Err("security monitor AI triage needs a provider and a model".into());
            }
            if ai.monthly_token_budget == Some(0) {
                return Err(
                    "security monitor AI triage: the token budget must be at least 1".into(),
                );
            }
        }
        Ok(settings)
    }

    pub fn rule_enabled(&self, rule: &Rule) -> bool {
        self.rules
            .get(rule.id)
            .and_then(|r| r.enabled)
            .unwrap_or(rule.default_enabled)
    }

    /// Whether a finding of `rule` is exempt: every user who may have acted (`actors`) is
    /// exempt, and there is at least one.
    pub fn exempt(&self, rule: &Rule, actors: &[String]) -> bool {
        let Some(overrides) = self.rules.get(rule.id) else {
            return false;
        };
        !actors.is_empty()
            && actors.iter().all(|actor| {
                overrides
                    .exempt_users
                    .iter()
                    .any(|u| u.trim().eq_ignore_ascii_case(actor.trim()))
            })
    }

    pub fn threshold(&self, rule: &Rule) -> u32 {
        self.rules
            .get(rule.id)
            .and_then(|r| r.threshold)
            .or(rule.default_threshold)
            .unwrap_or(1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn monitor_tamper_cannot_be_configured() {
        let value = serde_json::json!({ "enabled": true, "rules": { "monitor_tamper": { "enabled": false } } });
        assert!(SecurityMonitorSettings::parse(&value).is_err());
    }

    #[test]
    fn exemptions_skip_only_when_every_actor_is_exempt() {
        let rules = |id: &str| serde_json::json!({ "enabled": true, "rules": { id: { "exempt_users": ["a@b.c"] } } });
        assert!(SecurityMonitorSettings::parse(&rules("brute_force")).is_err());
        assert!(SecurityMonitorSettings::parse(&rules("risky_token")).is_err());
        let s = SecurityMonitorSettings::parse(&rules("impersonation")).unwrap();
        let users = |u: &[&str]| u.iter().map(|u| u.to_string()).collect::<Vec<_>>();
        assert!(s.exempt(&IMPERSONATION, &users(&["A@B.c"])));
        // No known actor, or one candidate who is not exempt, is never skipped.
        assert!(!s.exempt(&IMPERSONATION, &[]));
        assert!(!s.exempt(&IMPERSONATION, &users(&["a@b.c", "x@y.z"])));
        assert!(!s.exempt(&PRIVILEGE_GRANT, &users(&["a@b.c"])));
    }
}
