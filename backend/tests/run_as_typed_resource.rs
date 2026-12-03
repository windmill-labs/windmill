//! A member running a runnable that executes as another identity hands it only what they can
//! read themselves: a resource of the type an input declares, encrypted for that one job, and no
//! other reference.

use serde_json::{json, Value};
use sqlx::{Pool, Postgres};
use uuid::Uuid;
use windmill_common::variables::{build_crypt_with_key_suffix, decrypt};
use windmill_test_utils::*;

async fn seed(db: &Pool<Postgres>) -> anyhow::Result<()> {
    sqlx::query(
        "INSERT INTO resource_type (workspace_id, name, schema, description, created_by)
         VALUES ('test-workspace', 'c_db', '{}', '', 'test-user')",
    )
    .execute(db)
    .await?;
    for (path, owner, host) in [
        ("u/test-user-2/db", "test-user-2", "mine"),
        ("u/test-user/db", "test-user", "owner"),
    ] {
        sqlx::query(
            "INSERT INTO resource (workspace_id, path, value, resource_type, extra_perms, created_by)
             VALUES ('test-workspace', $1, $2, 'c_db', '{}', $3)",
        )
        .bind(path)
        .bind(json!({ "host": host }))
        .bind(owner)
        .execute(db)
        .await?;
    }
    sqlx::query(
        "INSERT INTO variable (workspace_id, path, value, is_secret, description, extra_perms)
         VALUES ('test-workspace', 'u/test-user/secret', 'hunter2', false, '', '{}')",
    )
    .execute(db)
    .await?;
    sqlx::query(
        r#"INSERT INTO script (workspace_id, hash, path, content, language, kind, created_by, schema,
             summary, description, lock, on_behalf_of, extra_perms)
           VALUES ('test-workspace', 4321, 'u/test-user/typed',
             'export async function main(db: any, other: any) { return { db, other }; }',
             'bun', 'script', 'test-user',
             '{"type": "object", "properties": {"db": {"type": "object", "format": "resource-c_db"},
               "other": {}}}',
             '', '', E'{}\n//bun.lock\n<empty>', 'u/test-user', '{"u/test-user-2": false}')"#,
    )
    .execute(db)
    .await?;
    Ok(())
}

#[sqlx::test(fixtures("base"))]
async fn caller_resource_is_encrypted_for_the_job(db: Pool<Postgres>) -> anyhow::Result<()> {
    initialize_tracing().await;
    seed(&db).await?;
    let server = ApiServer::start(db.clone()).await?;
    let run = |args: Value| {
        reqwest::Client::new()
            .post(format!(
                "http://localhost:{}/api/w/test-workspace/jobs/run/p/u/test-user/typed",
                server.addr.port()
            ))
            .bearer_auth("SECRET_TOKEN_2")
            .json(&args)
            .send()
    };

    let resp =
        run(json!({ "db": "$res:u/test-user-2/db", "other": "$var:u/test-user/secret" })).await?;
    let status = resp.status();
    let body = resp.text().await?;
    assert_eq!(status, 201, "{body}");
    let id = Uuid::parse_str(body.trim())?;
    let args: Value = sqlx::query_scalar("SELECT args FROM v2_job WHERE id = $1")
        .bind(id)
        .fetch_one(&db)
        .await?;

    let encrypted = args["db"]
        .as_str()
        .and_then(|s| s.strip_prefix("$encrypted:"));
    let encrypted = encrypted.unwrap_or_else(|| panic!("db must be encrypted: {args}"));
    // The worker decrypts with the id of the job's root, which this job is.
    let mc = build_crypt_with_key_suffix(&db, "test-workspace", &id.to_string()).await?;
    let value: Value = serde_json::from_str(&decrypt(&mc, encrypted.to_string())?)?;
    assert_eq!(value, json!({ "host": "mine" }));
    assert!(
        args["other"].as_str().is_some_and(|s| !s.contains("$var:")),
        "an untyped reference must not resolve as the run-as identity: {args}"
    );

    let resp = run(json!({ "db": "$res:u/test-user/db" })).await?;
    assert_eq!(resp.status(), 400, "{}", resp.text().await?);
    Ok(())
}
