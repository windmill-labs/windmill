//! Package registry overrides of a workspace, resolved over its fork lineage.

use std::collections::HashMap;

/// The `workspace_registries` setting: workspace id -> registry setting key -> value.
pub type WorkspaceRegistryMap = HashMap<String, HashMap<String, serde_json::Value>>;

/// The registry overrides in effect for a workspace.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct EffectiveRegistries {
    pub values: HashMap<String, serde_json::Value>,
    /// The workspace whose name goes on caches filled through these registries, `None` when
    /// nothing is overridden and the caches shared by the whole instance apply.
    pub cache_scope: Option<String>,
    /// The fork lineage could not be resolved, so inherited overrides may be missing. Nothing
    /// installed through these registries may be cached under a name `cache_scope` is not part of.
    pub lineage_unresolved: bool,
}

impl EffectiveRegistries {
    pub fn get_str(&self, key: &str) -> Option<&str> {
        self.values.get(key).and_then(|v| v.as_str())
    }
}

/// Merge the overrides of `chain`, a workspace followed by the ancestors it inherits from
/// (nearest first). Each setting comes from the nearest workspace that overrides it, a blank
/// one included: that is how a fork opts out of its parent's registry.
pub fn effective_registries(
    registries: &WorkspaceRegistryMap,
    chain: &[String],
) -> EffectiveRegistries {
    let mut effective = EffectiveRegistries::default();
    for w_id in chain {
        let Some(overrides) = registries.get(w_id).filter(|o| !o.is_empty()) else {
            continue;
        };
        // A workspace adding nothing of its own resolves to exactly what this one does, so the
        // two can share caches. Anything nearer with an override would have been the scope.
        effective.cache_scope.get_or_insert_with(|| w_id.clone());
        for (key, value) in overrides {
            effective
                .values
                .entry(key.clone())
                .or_insert_with(|| value.clone());
        }
    }
    effective
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_setting_comes_from_the_nearest_override() {
        let registries: WorkspaceRegistryMap = serde_json::from_value(serde_json::json!({
            "prod": { "pip_index_url": "prod-index", "npmrc": "prod-npmrc" },
            "fork": { "pip_index_url": "fork-index", "npmrc": "" },
            "empty": {}
        }))
        .unwrap();
        let resolve = |chain: &[&str]| {
            let chain = chain.iter().map(|s| s.to_string()).collect::<Vec<_>>();
            effective_registries(&registries, &chain)
        };

        let prod = resolve(&["prod"]);
        assert_eq!(prod.get_str("pip_index_url"), Some("prod-index"));
        assert_eq!(prod.cache_scope.as_deref(), Some("prod"));

        // Nothing of its own, whether absent or empty: same registries, same caches.
        assert_eq!(resolve(&["plain-fork", "prod"]), prod);
        assert_eq!(resolve(&["empty", "prod"]), prod);

        let fork = resolve(&["nested", "fork", "prod"]);
        assert_eq!(fork.get_str("pip_index_url"), Some("fork-index"));
        assert_eq!(fork.get_str("npmrc"), Some(""));
        assert_eq!(fork.cache_scope.as_deref(), Some("fork"));

        assert_eq!(resolve(&["other"]), EffectiveRegistries::default());
    }
}
