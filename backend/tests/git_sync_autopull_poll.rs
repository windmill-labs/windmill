//! Every server replica runs the auto-pull poller: a repository is polled once per interval
//! across all of them, and re-reading its credential each time does not flood the audit log.
#![cfg(all(feature = "enterprise", feature = "private"))]

use sqlx::{Pool, Postgres};
use windmill_common::variables::{build_crypt, encrypt};
use windmill_git_sync::claim_auto_pull_poll;
use windmill_store::resources::resolve_git_repository_resource;

const REPO: &str = "$res:u/admin/repo";

#[sqlx::test]
async fn a_repository_is_claimed_once_per_interval(db: Pool<Postgres>) -> anyhow::Result<()> {
    let claims = (0..8).map(|_| claim_auto_pull_poll(&db, "admins", REPO, 45));
    let won = futures::future::try_join_all(claims).await?;
    assert_eq!(won.into_iter().filter(|won| *won).count(), 1);

    assert!(claim_auto_pull_poll(&db, "admins", "$res:u/admin/other", 45).await?);

    sqlx::query(
        "UPDATE background_task_state
         SET value = value || jsonb_build_object($1::text, extract(epoch FROM now())::bigint - 46)
         WHERE name = 'git_auto_pull_last_poll'",
    )
    .bind(format!("admins|{REPO}"))
    .execute(&db)
    .await?;
    assert!(claim_auto_pull_poll(&db, "admins", REPO, 45).await?);
    assert!(!claim_auto_pull_poll(&db, "admins", "$res:u/admin/other", 45).await?);
    Ok(())
}

async fn store_token(db: &Pool<Postgres>, token: &str) -> anyhow::Result<()> {
    let value = encrypt(&build_crypt(db, "admins").await?, token);
    sqlx::query(
        "INSERT INTO variable (workspace_id, path, value, is_secret, description)
         VALUES ('admins', 'u/admin/git_url', $1, true, '')
         ON CONFLICT (workspace_id, path) DO UPDATE SET value = EXCLUDED.value",
    )
    .bind(value)
    .execute(db)
    .await?;
    Ok(())
}

async fn poll(db: &Pool<Postgres>, allow_cache: bool) -> anyhow::Result<(String, i64)> {
    // What the 30s cache does between two polls a minute apart.
    windmill_store::var_resource_cache::RESOURCE_CACHE.clear();
    let value = resolve_git_repository_resource(db, "admins", REPO, allow_cache)
        .await?
        .expect("repository resource");
    let audited = sqlx::query_scalar(
        "SELECT count(*) FROM audit_partitioned
         WHERE operation = 'variables.decrypt_secret' AND resource = 'u/admin/git_url'",
    )
    .fetch_one(db)
    .await?;
    Ok((
        value["url"].as_str().unwrap_or_default().to_string(),
        audited,
    ))
}

#[sqlx::test]
async fn polling_audits_a_secret_once_until_it_changes(db: Pool<Postgres>) -> anyhow::Result<()> {
    sqlx::query(
        "INSERT INTO resource (workspace_id, path, value, resource_type)
         VALUES ('admins', 'u/admin/repo', '{\"url\": \"$var:u/admin/git_url\"}', 'git_repository')",
    )
    .execute(&db)
    .await?;

    store_token(&db, "https://old@example.com/r.git").await?;
    for _ in 0..3 {
        let polled = poll(&db, true).await?;
        assert_eq!(polled, ("https://old@example.com/r.git".to_string(), 1));
    }

    store_token(&db, "https://new@example.com/r.git").await?;
    for _ in 0..2 {
        let polled = poll(&db, true).await?;
        assert_eq!(polled, ("https://new@example.com/r.git".to_string(), 2));
    }

    // A read made on demand is audited every time.
    assert_eq!(poll(&db, false).await?.1, 3);
    assert_eq!(poll(&db, false).await?.1, 4);
    Ok(())
}
