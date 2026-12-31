//! Every server replica runs the auto-pull poller: a repository is polled once per interval
//! across all of them, and re-reading its credential each time does not flood the audit log.
#![cfg(all(feature = "enterprise", feature = "private"))]

use sqlx::{Pool, Postgres};
use windmill_common::variables::{build_crypt, encrypt};
use windmill_git_sync::{
    claim_auto_pull_poll, clear_auto_pull_backoff, extend_auto_pull_backoff, get_auto_pull_backoff,
    release_auto_pull_poll,
};
use windmill_store::resources::{
    auto_pull_credential_fingerprint, resolve_git_repository_resource,
};

const REPO: &str = "$res:u/admin/repo";

#[sqlx::test]
async fn a_repository_is_claimed_once_per_interval(db: Pool<Postgres>) -> anyhow::Result<()> {
    let claims = (0..8).map(|_| claim_auto_pull_poll(&db, "admins", REPO, 45));
    let won = futures::future::try_join_all(claims).await?;
    let mut won: Vec<_> = won.into_iter().flatten().collect();
    assert_eq!(won.len(), 1);
    let other = "$res:u/admin/other";
    assert!(claim_auto_pull_poll(&db, "admins", other, 45)
        .await?
        .is_some());

    let elapse = |repo: &'static str, secs: i64| {
        sqlx::query(
            "UPDATE background_task_state
             SET value = value || jsonb_build_object($1::text, (value->>$1)::bigint - $2)
             WHERE name = 'git_auto_pull_last_poll'",
        )
        .bind(format!("admins|{repo}"))
        .bind(secs)
        .execute(&db)
    };

    // Released, it is due again an interval after the poll started.
    release_auto_pull_poll(&db, "admins", REPO, won.remove(0)).await?;
    assert!(claim_auto_pull_poll(&db, "admins", REPO, 45)
        .await?
        .is_none());
    elapse(REPO, 46).await?;
    assert!(claim_auto_pull_poll(&db, "admins", REPO, 45)
        .await?
        .is_some());

    // Still being polled, it is left alone past the interval, but not for good.
    elapse(other, 46).await?;
    assert!(claim_auto_pull_poll(&db, "admins", other, 45)
        .await?
        .is_none());
    elapse(other, 300).await?;
    assert!(claim_auto_pull_poll(&db, "admins", other, 45)
        .await?
        .is_some());
    Ok(())
}

async fn create_repo(db: &Pool<Postgres>, name: &str, url_var: &str) -> anyhow::Result<()> {
    sqlx::query(
        "INSERT INTO resource (workspace_id, path, value, resource_type)
         VALUES ('admins', 'u/admin/' || $1, jsonb_build_object('url', '$var:u/admin/' || $2), 'git_repository')",
    )
    .bind(name)
    .bind(url_var)
    .execute(db)
    .await?;
    Ok(())
}

async fn store_token(db: &Pool<Postgres>, url_var: &str, token: &str) -> anyhow::Result<()> {
    let value = encrypt(&build_crypt(db, "admins").await?, token);
    sqlx::query(
        "INSERT INTO variable (workspace_id, path, value, is_secret, description)
         VALUES ('admins', 'u/admin/' || $1, $2, true, '')
         ON CONFLICT (workspace_id, path) DO UPDATE SET value = EXCLUDED.value",
    )
    .bind(url_var)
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
    create_repo(&db, "repo", "git_url").await?;

    store_token(&db, "git_url", "https://old@example.com/r.git").await?;
    for _ in 0..3 {
        let polled = poll(&db, true).await?;
        assert_eq!(polled, ("https://old@example.com/r.git".to_string(), 1));
    }

    store_token(&db, "git_url", "https://new@example.com/r.git").await?;
    for _ in 0..2 {
        let polled = poll(&db, true).await?;
        assert_eq!(polled, ("https://new@example.com/r.git".to_string(), 2));
    }

    // A read made on demand is audited every time.
    assert_eq!(poll(&db, false).await?.1, 3);
    assert_eq!(poll(&db, false).await?.1, 4);
    Ok(())
}

// Not `REPO`: what was audited lately is remembered per path by the whole process, so the
// tests of this file would see each other's reads.
const FAILING: &str = "$res:u/admin/failing";

/// Fail the head check of a poll, and return how long after its start the next is held back.
async fn fail(
    db: &Pool<Postgres>,
    fingerprint: &Option<String>,
    interval_s: i64,
) -> anyhow::Result<i64> {
    sqlx::query("DELETE FROM background_task_state WHERE name = 'git_auto_pull_last_poll'")
        .execute(db)
        .await?;
    let claim = claim_auto_pull_poll(db, "admins", FAILING, interval_s)
        .await?
        .expect("due");
    let previous = get_auto_pull_backoff(db, "admins", FAILING).await?;
    extend_auto_pull_backoff(
        db,
        "admins",
        FAILING,
        previous.as_ref(),
        fingerprint,
        interval_s,
        &claim,
    )
    .await?;
    release_auto_pull_poll(db, "admins", FAILING, claim).await?;
    let wait: i64 = sqlx::query_scalar(
        "SELECT (b.value->$1->>'retry_at')::bigint - (p.value->>$1)::bigint
         FROM background_task_state b, background_task_state p
         WHERE b.name = 'git_auto_pull_backoff' AND p.name = 'git_auto_pull_last_poll'",
    )
    .bind(format!("admins|{FAILING}"))
    .fetch_one(db)
    .await?;
    Ok(wait)
}

#[sqlx::test]
async fn a_failing_repository_is_retried_at_once_when_its_credential_changes(
    db: Pool<Postgres>,
) -> anyhow::Result<()> {
    let fingerprint = || async {
        windmill_store::var_resource_cache::RESOURCE_CACHE.clear();
        auto_pull_credential_fingerprint(&db, "admins", FAILING).await
    };
    create_repo(&db, "failing", "failing_url").await?;
    store_token(&db, "failing_url", "https://old@example.com/r.git").await?;
    let old = fingerprint().await;
    assert!(old.is_some());

    let mut waits = vec![];
    for _ in 0..6 {
        waits.push(fail(&db, &old, 60).await?);
    }
    assert_eq!(waits, [60, 120, 240, 480, 600, 600]);
    // An interval as long as the longest wait is not stretched.
    assert_eq!(fail(&db, &old, 3600).await?, 3600);
    let backoff = get_auto_pull_backoff(&db, "admins", FAILING)
        .await?
        .unwrap();
    assert!(backoff.holds(&fingerprint().await));

    store_token(&db, "failing_url", "https://new@example.com/r.git").await?;
    let new = fingerprint().await;
    assert!(!backoff.holds(&new));
    // A new credential that fails too starts over.
    assert_eq!(fail(&db, &new, 60).await?, 60);

    // A poll held back leaves the next one due when the wait ends, not an interval later.
    let backoff = get_auto_pull_backoff(&db, "admins", FAILING)
        .await?
        .unwrap();
    sqlx::query("DELETE FROM background_task_state WHERE name = 'git_auto_pull_last_poll'")
        .execute(&db)
        .await?;
    let mut claim = claim_auto_pull_poll(&db, "admins", FAILING, 3600)
        .await?
        .expect("due");
    claim.held_by(&backoff);
    release_auto_pull_poll(&db, "admins", FAILING, claim).await?;
    let due_in: i64 = sqlx::query_scalar(
        "SELECT (value->>$1)::bigint + 3600 - extract(epoch FROM now())::bigint
         FROM background_task_state WHERE name = 'git_auto_pull_last_poll'",
    )
    .bind(format!("admins|{FAILING}"))
    .fetch_one(&db)
    .await?;
    assert!((50..=60).contains(&due_in), "due in {due_in}s");

    clear_auto_pull_backoff(&db, "admins", FAILING).await?;
    assert!(get_auto_pull_backoff(&db, "admins", FAILING)
        .await?
        .is_none());
    Ok(())
}

#[sqlx::test]
async fn reconnecting_the_github_app_changes_the_fingerprint(
    db: Pool<Postgres>,
) -> anyhow::Result<()> {
    sqlx::query(
        "INSERT INTO resource (workspace_id, path, value, resource_type)
         VALUES ('admins', 'u/admin/app',
                 '{\"url\": \"https://github.com/acme/repo\", \"is_github_app\": true}', 'git_repository')",
    )
    .execute(&db)
    .await?;
    let fingerprint = |jwt: &'static str, token: &'static str| {
        let db = &db;
        async move {
            sqlx::query(
                "UPDATE workspace_settings SET git_app_installations = $1 WHERE workspace_id = 'admins'",
            )
            .bind(serde_json::json!([{
                "installation_id": 42, "account_id": "acme", "jwt_token": jwt,
                "installation_token": token, "installation_token_expiration": 4102444800i64
            }]))
            .execute(db)
            .await?;
            anyhow::Ok(auto_pull_credential_fingerprint(db, "admins", "$res:u/admin/app").await)
        }
    };
    let before = fingerprint("old", "a").await?;
    assert!(before.is_some());
    // Minted hourly: were it counted, a failing repository would never stay held back.
    assert_eq!(fingerprint("old", "b").await?, before);
    assert_ne!(fingerprint("new", "b").await?, before);
    Ok(())
}
