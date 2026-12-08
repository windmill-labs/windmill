//! Storage resources without credentials of their own (an S3 resource with no access key, an
//! Azure one with no account key, a GCS one with no service account key). A client built from
//! one authenticates as the process that builds it, with that process's cloud identity, so a
//! superadmin decides in `trusted_keyless_storage_resources` which of them may be used by
//! someone who is not a workspace admin.

use globset::Glob;
use serde_json::Value;

use crate::global_settings::{
    load_value_from_global_settings, TRUSTED_KEYLESS_STORAGE_RESOURCES_SETTING,
};
pub use crate::instance_config::TrustedKeylessStorageResources;
use crate::DB;

/// The setting's raw value, as both the settings API and the declarative sync receive it.
pub fn parse(value: &Value) -> Result<TrustedKeylessStorageResources, String> {
    let setting: TrustedKeylessStorageResources =
        serde_json::from_value(value.clone()).map_err(|e| e.to_string())?;
    for entry in &setting.entries {
        validate_entry(entry).map_err(|e| format!("entry `{entry}`: {e}"))?;
    }
    Ok(setting)
}

fn validate_entry(entry: &str) -> Result<(), String> {
    if entry == "*" {
        return Ok(());
    }
    let Some((w_id, glob)) = entry.split_once(':') else {
        return Err("expected `<workspace_id>:<resource path glob>` or `*`".to_string());
    };
    if w_id.is_empty()
        || !w_id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    {
        return Err(format!("`{w_id}` is not a workspace id"));
    }
    if glob.is_empty() {
        return Err("the resource path glob is empty".to_string());
    }
    Glob::new(glob).map_err(|e| e.to_string())?;
    Ok(())
}

impl TrustedKeylessStorageResources {
    /// Whether an entry names the resource at `path` of workspace `w_id`. A glob's `*` matches
    /// `/` too, so `<workspace_id>:*` names every resource of the workspace.
    pub fn lists(&self, w_id: &str, path: &str) -> bool {
        self.entries.iter().any(|entry| {
            if entry == "*" {
                return true;
            }
            let Some((entry_w_id, glob)) = entry.split_once(':') else {
                return false;
            };
            entry_w_id == w_id && Glob::new(glob).is_ok_and(|g| g.compile_matcher().is_match(path))
        })
    }
}

/// The current setting. A stored value that does not parse (written around the settings API)
/// lists nothing.
pub async fn load(db: &DB) -> crate::error::Result<TrustedKeylessStorageResources> {
    let Some(value) =
        load_value_from_global_settings(db, TRUSTED_KEYLESS_STORAGE_RESOURCES_SETTING).await?
    else {
        return Ok(TrustedKeylessStorageResources::default());
    };
    Ok(parse(&value).unwrap_or_else(|e| {
        tracing::error!("Ignoring invalid {TRUSTED_KEYLESS_STORAGE_RESOURCES_SETTING}: {e}");
        TrustedKeylessStorageResources::default()
    }))
}

/// Why a caller was refused a storage resource without credentials of its own, and the fix.
pub fn refusal_message(w_id: &str, path: &str) -> String {
    if *crate::worker::CLOUD_HOSTED {
        return format!(
            "Storage resource {path} has no credentials of its own, so it would use the \
             instance's own cloud identity, which only workspace admins may use here. Add \
             credentials to the resource to use it."
        );
    }
    format!(
        "Storage resource {path} has no credentials of its own, so it would use the instance's \
         own cloud identity. A superadmin must add `{w_id}:{path}` to the trusted keyless \
         storage resources in the instance settings, or credentials must be added to the \
         resource."
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn setting(entries: &[&str]) -> TrustedKeylessStorageResources {
        parse(&serde_json::json!({ "entries": entries })).unwrap()
    }

    #[test]
    fn matches_workspace_and_glob() {
        let s = setting(&["ws:f/storage/*", "other:u/alice/lake"]);
        assert!(s.lists("ws", "f/storage/lake"));
        assert!(!s.lists("ws", "f/other/lake"));
        assert!(!s.lists("ws2", "f/storage/lake"));
        assert!(s.lists("other", "u/alice/lake"));
        assert!(!s.lists("other", "u/alice/lake2"));
        assert!(setting(&["ws:*"]).lists("ws", "f/a/b"));
        assert!(!setting(&["ws:*"]).lists("other", "f/a/b"));
        assert!(setting(&["*"]).lists("any", "u/x/y"));
        assert!(!setting(&[]).lists("ws", "f/a/b"));
    }

    #[test]
    fn rejects_malformed_entries() {
        for bad in ["ws", ":f/a", "ws:", "w s:f/a", "ws:f/[a"] {
            assert!(
                parse(&serde_json::json!({ "entries": [bad] })).is_err(),
                "{bad}"
            );
        }
        assert!(parse(&serde_json::json!({ "entries": "ws:*" })).is_err());
    }
}
