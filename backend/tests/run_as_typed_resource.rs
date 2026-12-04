//! A member running a runnable that executes as another identity hands it only what they can
//! read themselves: their references resolve as them, encrypted for that one job.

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
    for (path, value) in [
        ("u/test-user/secret", "hunter2"),
        ("u/test-user-2/mine", "mine-secret"),
        ("u/test-user-2/sneaky", "$var:u/test-user/secret"),
    ] {
        sqlx::query(
            "INSERT INTO variable (workspace_id, path, value, is_secret, description, extra_perms)
             VALUES ('test-workspace', $1, $2, false, '', '{}')",
        )
        .bind(path)
        .bind(value)
        .execute(db)
        .await?;
    }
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
async fn caller_references_are_encrypted_for_the_job(db: Pool<Postgres>) -> anyhow::Result<()> {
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

    let resp = run(json!({
        "db": "$res:u/test-user-2/db",
        "other": { "nested": "$var:u/test-user-2/mine", "sneaky": "$var:u/test-user-2/sneaky" },
    }))
    .await?;
    let status = resp.status();
    let body = resp.text().await?;
    assert_eq!(status, 201, "{body}");
    let id = Uuid::parse_str(body.trim())?;
    let args: Value = sqlx::query_scalar("SELECT args FROM v2_job WHERE id = $1")
        .bind(id)
        .fetch_one(&db)
        .await?;
    // The worker decrypts with the id of the job's root, which this job is.
    let mc = build_crypt_with_key_suffix(&db, "test-workspace", &id.to_string()).await?;
    let decrypted = |k: &str| -> anyhow::Result<Value> {
        let encrypted = args[k]
            .as_str()
            .and_then(|s| s.strip_prefix("$encrypted:"))
            .unwrap_or_else(|| panic!("{k} must be encrypted: {args}"));
        Ok(serde_json::from_str(&decrypt(&mc, encrypted.to_string())?)?)
    };
    assert_eq!(decrypted("db")?, json!({ "host": "mine" }));
    let other = decrypted("other")?;
    assert_eq!(other["nested"], "mine-secret");
    assert!(
        !other["sneaky"]
            .as_str()
            .unwrap_or_default()
            .contains("$var:"),
        "reference text in a value must not reach the job: {other}"
    );

    for args in [
        json!({ "db": "$res:u/test-user/db" }),
        json!({ "other": "$var:u/test-user/secret" }),
    ] {
        let resp = run(args.clone()).await?;
        assert!(
            resp.status().is_client_error(),
            "{args}: {}",
            resp.text().await?
        );
    }
    Ok(())
}

/// An `mcp:all` token reaches everything its user can read, which the scopes it carries do not
/// grant on their own: its references resolve as its user, as a token without scopes does.
#[sqlx::test(fixtures("base"))]
async fn mcp_all_references_resolve_as_the_caller(db: Pool<Postgres>) -> anyhow::Result<()> {
    initialize_tracing().await;
    seed(&db).await?;
    let authed = windmill_api_auth::ApiAuthed {
        email: "test2@windmill.dev".into(),
        username: "test-user-2".into(),
        scopes: Some(vec!["mcp:all".into()]),
        ..Default::default()
    };
    let run_as = windmill_common::jobs::OnBehalfOf {
        email: "test@windmill.dev".into(),
        permissioned_as: "u/test-user".into(),
    };
    let mut run_query = windmill_api::jobs::RunJobQuery::default();
    let args = windmill_queue::PushArgsOwned {
        args: [(
            "other".to_string(),
            serde_json::value::to_raw_value("$var:u/test-user-2/mine")?,
        )]
        .into(),
        extra: None,
    };
    let args = windmill_api::jobs::caller_run_args(
        &db,
        &windmill_common::db::UserDB::new(db.clone()),
        &authed,
        "test-workspace",
        Some(&run_as),
        None,
        &mut run_query,
        args,
    )
    .await?;
    let id = run_query.job_id.expect("a job id to encrypt for");
    let mc = build_crypt_with_key_suffix(&db, "test-workspace", &id.to_string()).await?;
    let encrypted: String = serde_json::from_str(args.args["other"].get())?;
    let encrypted = encrypted.strip_prefix("$encrypted:").expect("encrypted");
    assert_eq!(decrypt(&mc, encrypted.to_string())?, "\"mine-secret\"");
    Ok(())
}
