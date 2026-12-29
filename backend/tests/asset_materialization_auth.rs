//! `materialized_partition` and `materialized_asset_schema` have no RLS: the asset routes decide
//! who reads and records their rows from the script whose job recorded them.

use reqwest::StatusCode;
use serde_json::{json, Value};
use sqlx::{Pool, Postgres};
use uuid::Uuid;
use windmill_test_utils::*;

const PRODUCER: &str = "u/alice/my_script";
const ASSET: &str = "main/orders";

async fn insert_job(
    db: &Pool<Postgres>,
    user: &str,
    kind: &str,
    path: &str,
) -> anyhow::Result<(Uuid, String)> {
    let id = Uuid::new_v4();
    let email = format!("{user}@windmill.dev");
    sqlx::query(
        "INSERT INTO v2_job (id, workspace_id, created_by, permissioned_as, permissioned_as_email,
            kind, script_lang, runnable_path, tag)
        VALUES ($1, 'test-workspace', $2, 'u/' || $2, $3, $4::job_kind, 'deno', $5, 'deno')",
    )
    .bind(id)
    .bind(user)
    .bind(&email)
    .bind(kind)
    .bind(path)
    .execute(db)
    .await?;
    sqlx::query(
        "INSERT INTO v2_job_queue (id, workspace_id, scheduled_for, running)
        VALUES ($1, 'test-workspace', now(), true)",
    )
    .bind(id)
    .execute(db)
    .await?;
    let token = windmill_common::auth::create_token_for_owner(
        db,
        "test-workspace",
        &format!("u/{user}"),
        "ephemeral-script",
        300,
        &email,
        &id,
        None,
        None,
    )
    .await?;
    Ok((id, token))
}

async fn count(base: &str, token: &str, route: &str, asset: &str) -> anyhow::Result<usize> {
    let rows: Vec<Value> = reqwest::Client::new()
        .get(format!("{base}/{route}"))
        .query(&[("path", asset)])
        .bearer_auth(token)
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    Ok(rows.len())
}

async fn record(base: &str, token: &str, asset: &str) -> anyhow::Result<StatusCode> {
    Ok(reqwest::Client::new()
        .post(format!("{base}/record_materialization"))
        .bearer_auth(token)
        .json(&json!({
            "asset_kind": "ducklake", "asset_path": asset, "partition": "2026-01-01",
            "status": "materialized", "job_id": Uuid::nil(),
            "schema": [{"name": "id", "type": "BIGINT"}],
        }))
        .send()
        .await?
        .status())
}

#[sqlx::test(fixtures("base", "permissions_test"))]
async fn materialization_state_follows_its_producer(db: Pool<Postgres>) -> anyhow::Result<()> {
    initialize_tracing().await;
    set_jwt_secret().await;
    let server = ApiServer::start(db.clone()).await?;
    let base = format!(
        "http://localhost:{}/api/w/test-workspace/assets",
        server.addr.port()
    );
    let (job, producer) = insert_job(&db, "alice", "script", PRODUCER).await?;
    let (_, other_script) = insert_job(&db, "bob", "script", "u/bob/my_script").await?;
    // The path of a preview is the caller's choice, so it proves nothing.
    let (_, preview) = insert_job(&db, "bob", "preview", PRODUCER).await?;
    // Bob cannot read the script, but this job runs it.
    let (on_behalf_job, on_behalf) = insert_job(&db, "bob", "script", PRODUCER).await?;

    assert_eq!(record(&base, &producer, ASSET).await?, StatusCode::OK);
    let recorded: Option<Uuid> =
        sqlx::query_scalar("SELECT job_id FROM materialized_partition WHERE asset_path = $1")
            .bind(ASSET)
            .fetch_one(&db)
            .await?;
    assert_eq!(recorded, Some(job), "the body's job_id must be ignored");

    for token in ["OPERATOR_TOKEN_1", "BOB_TOKEN_TEST12", "ALICE_TOKEN_TEST"] {
        assert_ne!(
            record(&base, token, ASSET).await?,
            StatusCode::OK,
            "{token}"
        );
    }
    assert_ne!(record(&base, &other_script, ASSET).await?, StatusCode::OK);
    assert_ne!(record(&base, &preview, ASSET).await?, StatusCode::OK);

    // Anyone who deploys a script can declare a write, so declaring one unlocks nothing.
    sqlx::query(
        "INSERT INTO asset (workspace_id, path, kind, usage_access_type, usage_path, usage_kind)
        VALUES ('test-workspace', $1, 'ducklake', 'w', $2, 'script')",
    )
    .bind(ASSET)
    .bind("u/bob/my_script")
    .execute(&db)
    .await?;

    assert_ne!(record(&base, &other_script, ASSET).await?, StatusCode::OK);
    // Retention deletes the job; its script's readers keep the rows.
    sqlx::query("DELETE FROM v2_job WHERE id = $1")
        .bind(job)
        .execute(&db)
        .await?;

    for route in ["partitions", "asset_schemas"] {
        assert_eq!(count(&base, "ALICE_TOKEN_TEST", route, ASSET).await?, 1);
        assert_eq!(count(&base, "ADMIN_TOKEN_TEST", route, ASSET).await?, 1);
        assert_eq!(count(&base, "BOB_TOKEN_TEST12", route, ASSET).await?, 0);
        assert_eq!(count(&base, "OPERATOR_TOKEN_1", route, ASSET).await?, 0);
    }

    assert_eq!(record(&base, &on_behalf, ASSET).await?, StatusCode::OK);

    // A row naming no script, as a preview records it, is read by whoever can see its job.
    let unowned = "main/dynamic";
    assert_eq!(record(&base, &other_script, unowned).await?, StatusCode::OK);
    for table in ["materialized_partition", "materialized_asset_schema"] {
        sqlx::query(&format!(
            "UPDATE {table} SET script_path = NULL WHERE asset_path = $1"
        ))
        .bind(unowned)
        .execute(&db)
        .await?;
    }
    for route in ["partitions", "asset_schemas"] {
        assert_eq!(count(&base, "BOB_TOKEN_TEST12", route, unowned).await?, 1);
        assert_eq!(count(&base, "ALICE_TOKEN_TEST", route, unowned).await?, 0);
    }

    // The rows follow their script when a user's whole path moves.
    sqlx::query("DELETE FROM v2_job WHERE id = $1")
        .bind(on_behalf_job)
        .execute(&db)
        .await?;
    let mut tx = db.begin().await?;
    windmill_common::materialization::move_materializations_by_prefix(
        &mut tx,
        "test-workspace",
        "u/alice/",
        "u/bob/",
    )
    .await?;
    tx.commit().await?;
    for route in ["partitions", "asset_schemas"] {
        assert_eq!(count(&base, "BOB_TOKEN_TEST12", route, ASSET).await?, 1);
        assert_eq!(count(&base, "ALICE_TOKEN_TEST", route, ASSET).await?, 0);
    }
    Ok(())
}
