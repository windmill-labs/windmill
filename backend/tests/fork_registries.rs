#![cfg(all(feature = "private", feature = "agent_worker_server"))]

use std::sync::atomic::Ordering;

use sqlx::{Pool, Postgres};
use windmill_common::worker::Connection;
use windmill_test_utils::*;
use windmill_worker::{
    workspace_registry_overrides, FORKS_INHERIT_WORKSPACE_REGISTRIES, WORKSPACE_REGISTRIES,
};

/// One test: the registry settings and the lineage cache are process-wide.
#[sqlx::test(fixtures("base"))]
async fn fork_resolves_registries_over_its_lineage(db: Pool<Postgres>) -> anyhow::Result<()> {
    sqlx::query(
        "INSERT INTO workspace (id, name, owner, parent_workspace_id) VALUES
            ('wm-fork-reg', 'fork', 'test-user', 'test-workspace'),
            ('wm-fork-reg-nested', 'nested', 'test-user', 'wm-fork-reg')",
    )
    .execute(&db)
    .await?;
    *WORKSPACE_REGISTRIES.write().await = Some(serde_json::from_value(serde_json::json!({
        "test-workspace": { "pip_index_url": "https://parent.example/simple" }
    }))?);
    let (_client, port, _server) = init_client_agent_mode(db.clone()).await;
    let agent = testing_http_connection(port).await;
    let sql = Connection::Sql(db);

    // An agent running no job in the workspace is refused its lineage. What it then installs
    // must stay out of the caches the instance shares.
    let refused = workspace_registry_overrides("wm-fork-reg-nested", &agent).await;
    assert!(refused.values.is_empty());
    assert_eq!(refused.cache_scope.as_deref(), Some("wm-fork-reg-nested"));

    let inherited = workspace_registry_overrides("wm-fork-reg-nested", &sql).await;
    assert_eq!(
        inherited.get_str("pip_index_url"),
        Some("https://parent.example/simple")
    );
    assert_eq!(inherited.cache_scope.as_deref(), Some("test-workspace"));

    FORKS_INHERIT_WORKSPACE_REGISTRIES.store(false, Ordering::Relaxed);
    let own = workspace_registry_overrides("wm-fork-reg-nested", &sql).await;
    assert_eq!(own, Default::default());
    Ok(())
}
