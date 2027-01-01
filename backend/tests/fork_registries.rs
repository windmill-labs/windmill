#![cfg(all(feature = "private", feature = "agent_worker_server"))]

use std::sync::atomic::Ordering;

use sqlx::{Pool, Postgres};
use windmill_common::{utils::worker_name_with_suffix, worker::Connection};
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
            ('wm-fork-reg-nested', 'nested', 'test-user', 'wm-fork-reg'),
            ('wm-fork-reg-agent', 'agent', 'test-user', 'wm-fork-reg')",
    )
    .execute(&db)
    .await?;
    *WORKSPACE_REGISTRIES.write().await = Some(serde_json::from_value(serde_json::json!({
        "test-workspace": { "pip_index_url": "https://parent.example/simple" },
        "wm-fork-reg": { "npmrc": "fork-npmrc" }
    }))?);
    let (_client, port, _server) = init_client_agent_mode(db.clone()).await;
    let agent = testing_http_connection(port).await;
    let Connection::Http(client) = &agent else {
        unreachable!("an agent connection is HTTP")
    };
    let auth = client
        .get::<windmill_common::agent_workers::AgentAuth>("/api/agent_workers/whoami")
        .await?;
    let agent_worker = worker_name_with_suffix(
        true,
        &auth.worker_group,
        &auth.suffix.unwrap_or_default().replace('-', ""),
    );
    let sql = Connection::Sql(db.clone());

    // An agent running no job in the workspace is refused its lineage. What it then installs
    // must stay out of every cache a resolved lookup reads, the fork's own included.
    let refused = workspace_registry_overrides("wm-fork-reg", &agent).await;
    assert_eq!(refused.get_str("npmrc"), Some("fork-npmrc"));
    assert_eq!(refused.get_str("pip_index_url"), None);
    let resolved = workspace_registry_overrides("wm-fork-reg", &sql).await;
    assert_eq!(resolved.cache_scope.as_deref(), Some("wm-fork-reg"));
    assert_ne!(refused.cache_scope, resolved.cache_scope);
    assert!(refused.lineage_unresolved && !resolved.lineage_unresolved);

    let job = sqlx::query_scalar::<_, uuid::Uuid>(
        "INSERT INTO v2_job (id, workspace_id, tag, kind) VALUES
            (gen_random_uuid(), 'wm-fork-reg-agent', 'python3', 'preview') RETURNING id",
    )
    .fetch_one(&db)
    .await?;
    sqlx::query(
        "INSERT INTO v2_job_queue (id, workspace_id, scheduled_for, tag, running, worker)
            VALUES ($1, 'wm-fork-reg-agent', now(), 'python3', true, $2)",
    )
    .bind(job)
    .bind(&agent_worker)
    .execute(&db)
    .await?;
    let on_agent = workspace_registry_overrides("wm-fork-reg-agent", &agent).await;
    assert_eq!(on_agent, resolved);

    let inherited = workspace_registry_overrides("wm-fork-reg-nested", &sql).await;
    assert_eq!(
        inherited.get_str("pip_index_url"),
        Some("https://parent.example/simple")
    );
    assert_eq!(inherited.get_str("npmrc"), Some("fork-npmrc"));
    assert_eq!(inherited.cache_scope.as_deref(), Some("wm-fork-reg"));

    FORKS_INHERIT_WORKSPACE_REGISTRIES.store(false, Ordering::Relaxed);
    let own = workspace_registry_overrides("wm-fork-reg-nested", &sql).await;
    assert_eq!(own, Default::default());
    Ok(())
}
