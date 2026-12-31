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

    // What the caller cannot read runs without it, as any reference they may not pass.
    let resp =
        run(json!({ "db": "$res:u/test-user/db", "other": "$var:u/test-user/secret" })).await?;
    let status = resp.status();
    let body = resp.text().await?;
    assert_eq!(status, 201, "{body}");
    let args: Value = sqlx::query_scalar("SELECT args FROM v2_job WHERE id = $1")
        .bind(Uuid::parse_str(body.trim())?)
        .fetch_one(&db)
        .await?;
    assert_eq!(
        args,
        json!({
            "db": "The following resource reference was not resolved: u/test-user/db",
            "other": "The following variable reference was not resolved: u/test-user/secret",
        })
    );
    Ok(())
}

/// A caller's references resolve within its scopes: an `mcp:all` token reaches everything its
/// user can read, a job or scoped token what its scopes grant, a scoped token also a resource in
/// an input typed as such. The rest is omitted.
#[sqlx::test(fixtures("base"))]
async fn references_resolve_within_the_caller_scopes(db: Pool<Postgres>) -> anyhow::Result<()> {
    initialize_tracing().await;
    seed(&db).await?;
    let resolve =
        |scopes: &[&str], job_id: Option<Uuid>, key: &'static str, reference: &'static str| {
            let db = db.clone();
            let authed = windmill_api_auth::ApiAuthed {
                email: "test2@windmill.dev".into(),
                username: "test-user-2".into(),
                scopes: Some(scopes.iter().map(|s| s.to_string()).collect()),
                job_id,
                ..Default::default()
            };
            async move {
                let run_as = windmill_common::jobs::OnBehalfOf {
                    email: "test@windmill.dev".into(),
                    permissioned_as: "u/test-user".into(),
                };
                let mut run_query = windmill_api::jobs::RunJobQuery::default();
                let args = windmill_queue::PushArgsOwned {
                    args: [(key.to_string(), serde_json::value::to_raw_value(reference)?)].into(),
                    extra: None,
                };
                let args = windmill_api::jobs::caller_run_args(
                    &db,
                    &windmill_common::db::UserDB::new(db.clone()),
                    &authed,
                    "test-workspace",
                    Some(&run_as),
                    Some(windmill_api::jobs::RunSchema::Script(4321)),
                    &mut run_query,
                    args,
                )
                .await?;
                let arg: String = serde_json::from_str(args.args[key].get())?;
                let Some(encrypted) = arg.strip_prefix("$encrypted:") else {
                    return anyhow::Ok(None);
                };
                let id = run_query
                    .job_id
                    .expect("a job id to encrypt for")
                    .to_string();
                let mc = build_crypt_with_key_suffix(&db, "test-workspace", &id).await?;
                anyhow::Ok(Some(serde_json::from_str::<Value>(&decrypt(
                    &mc,
                    encrypted.to_string(),
                )?)?))
            }
        };
    let mine = "$var:u/test-user-2/mine";
    let job = Some(Uuid::new_v4());

    assert_eq!(
        resolve(&["mcp:all"], None, "other", mine).await?,
        Some(json!("mine-secret"))
    );
    assert_eq!(
        resolve(&["mcp:all"], None, "other", "$var:u/test-user/secret").await?,
        None
    );
    assert_eq!(resolve(&["jobs:run"], job, "other", mine).await?, None);
    let read_mine = "variables:read:u/test-user-2/mine";
    assert_eq!(
        resolve(&[read_mine], job, "other", mine).await?,
        Some(json!("mine-secret"))
    );
    let hook = "jobs:run:scripts:u/test-user/typed";
    assert_eq!(resolve(&[hook], None, "other", mine).await?, None);
    assert_eq!(
        resolve(&[hook, read_mine], None, "other", mine).await?,
        Some(json!("mine-secret"))
    );
    let own_db = "$res:u/test-user-2/db";
    assert_eq!(
        resolve(&[hook], None, "db", own_db).await?,
        Some(json!({ "host": "mine" }))
    );
    assert_eq!(resolve(&[hook], None, "other", own_db).await?, None);
    Ok(())
}

/// A Hub script's own schema types its resource inputs, as a deployed script's does: a scoped
/// token cannot hold `resources:read` alongside its MCP scopes, so it reads them only that way.
#[sqlx::test(fixtures("base"))]
async fn hub_script_resource_inputs_resolve_for_a_scoped_token(
    db: Pool<Postgres>,
) -> anyhow::Result<()> {
    initialize_tracing().await;
    seed(&db).await?;
    // Served from the Hub cache, so the test reaches no Hub. An id no Hub assigns, distinct per
    // process: the cache directory is shared with concurrent test runs.
    let hub_id = i32::MAX - (std::process::id() % 100_000) as i32;
    tokio::fs::create_dir_all(&*windmill_common::worker::HUB_CACHE_DIR).await?;
    windmill_common::worker::write_file(
        &windmill_common::worker::HUB_CACHE_DIR,
        &hub_id.to_string(),
        &json!({
            "content": "export async function main(db: any, other: any) { return db }",
            "lockfile": null,
            "language": "bun",
            "schema": { "type": "object", "properties": {
                "db": { "type": "object", "format": "resource-c_db" }, "other": {} } },
            "summary": null,
        })
        .to_string(),
    )?;
    let authed = windmill_api_auth::ApiAuthed {
        email: "test2@windmill.dev".into(),
        username: "test-user-2".into(),
        scopes: Some(vec!["mcp:hub:c".into()]),
        ..Default::default()
    };
    let mut run_query = windmill_api::jobs::RunJobQuery::default();
    let reference = serde_json::value::to_raw_value("$res:u/test-user-2/db")?;
    let args = windmill_api::jobs::caller_run_args(
        &db,
        &windmill_common::db::UserDB::new(db.clone()),
        &authed,
        "test-workspace",
        None,
        Some(windmill_api::jobs::RunSchema::Hub(format!(
            "hub/{hub_id}/c/typed"
        ))),
        &mut run_query,
        windmill_queue::PushArgsOwned {
            args: [
                ("db".to_string(), reference.clone()),
                ("other".to_string(), reference),
            ]
            .into(),
            extra: None,
        },
    )
    .await;
    let _ = std::fs::remove_file(format!(
        "{}/{hub_id}",
        *windmill_common::worker::HUB_CACHE_DIR
    ));
    let args = args?;
    let id = run_query
        .job_id
        .expect("a job id to encrypt for")
        .to_string();
    let mc = build_crypt_with_key_suffix(&db, "test-workspace", &id).await?;
    let db_arg: String = serde_json::from_str(args.args["db"].get())?;
    let encrypted = db_arg
        .strip_prefix("$encrypted:")
        .unwrap_or_else(|| panic!("db must be encrypted: {db_arg}"));
    assert_eq!(
        serde_json::from_str::<Value>(&decrypt(&mc, encrypted.to_string())?)?,
        json!({ "host": "mine" })
    );
    assert_eq!(
        serde_json::from_str::<String>(args.args["other"].get())?,
        "The following resource reference was not resolved: u/test-user-2/db"
    );
    Ok(())
}
