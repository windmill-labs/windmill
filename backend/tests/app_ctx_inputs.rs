//! A context input a raw app runnable declares (`fields.<arg> = { type: "ctx", .. }`) is
//! filled by the server from the viewer's session. Whatever the request sends under that
//! name is discarded: a runnable filters rows on it, so a viewer who could set it would
//! read someone else's.
//!
//! Users from the `base` fixture:
//!   test-user   (admin,     token SECRET_TOKEN)
//!   test-user-2 (developer, token SECRET_TOKEN_2)

use serde_json::json;
use sqlx::{Pool, Postgres};
use windmill_test_utils::*;

const ADMIN_TOKEN: &str = "SECRET_TOKEN";
const VIEWER_TOKEN: &str = "SECRET_TOKEN_2";
const APP_PATH: &str = "u/test-user/ctx_app";
const CONTENT: &str = "export function main(who: string) { return who }";
// sha256 of CONTENT, the key an inline runnable is pinned under.
const CONTENT_SHA: &str = "6e198199621d57e4fed834510cb0c2692274aa4cbe976e1704fab2806be9d744";

fn authed(builder: reqwest::RequestBuilder, token: &str) -> reqwest::RequestBuilder {
    builder.header("Authorization", format!("Bearer {}", token))
}

#[sqlx::test(fixtures("base"))]
async fn a_declared_ctx_input_ignores_the_value_the_viewer_sends(
    db: Pool<Postgres>,
) -> anyhow::Result<()> {
    initialize_tracing().await;
    let server = ApiServer::start(db.clone()).await?;
    let port = server.addr.port();
    let ws = format!("http://localhost:{port}/api/w/test-workspace");
    let client = reqwest::Client::new();

    let resp = authed(client.post(format!("{ws}/apps/create")), ADMIN_TOKEN)
        .json(&json!({
            "path": APP_PATH,
            "summary": "ctx inputs",
            "value": {
                "runnables": {
                    "whoami": {
                        "type": "inline",
                        "inlineScript": { "language": "bun", "content": CONTENT },
                        "fields": { "who": { "type": "ctx", "ctx": "username" } }
                    }
                }
            },
            // The policy says nothing of context inputs: the server reads the
            // declaration from the deployed runnable.
            "policy": {
                "execution_mode": "anonymous",
                "triggerables_v2": {
                    format!("whoami:rawscript/{CONTENT_SHA}"): {
                        "static_inputs": {},
                        "one_of_inputs": {}
                    }
                }
            }
        }))
        .send()
        .await?;
    assert!(resp.status().is_success(), "{}", resp.text().await?);

    // Both spellings a viewer could send: a forged literal, and no argument at all.
    for args in [json!({ "who": "test-user" }), json!({})] {
        let resp = authed(
            client.post(format!("{ws}/apps_u/execute_component/{APP_PATH}")),
            VIEWER_TOKEN,
        )
        .json(&json!({
            "component": "whoami",
            "args": args,
            "raw_code": { "language": "bun", "content": CONTENT }
        }))
        .send()
        .await?;
        assert!(resp.status().is_success(), "{}", resp.text().await?);
        let job_id: uuid::Uuid = resp.text().await?.parse()?;

        let queued: serde_json::Value = sqlx::query_scalar("SELECT args FROM v2_job WHERE id = $1")
            .bind(job_id)
            .fetch_one(&db)
            .await?;
        assert_eq!(queued["who"], json!("test-user-2"), "sent {args}");
    }

    Ok(())
}

// An app version written before the write path stripped NULs can hold a `\u0000` escape,
// which makes `->` and `::jsonb` on the `json` column raise 22P05. These tests poison a
// version with direct SQL, since the create endpoint strips them. Each uses its own app
// path: `APP_POLICY_CACHE` is process-wide and keyed on (workspace, path), so a shared
// path could skip `deployed_ctx_inputs` and pass with the fix reverted.

const NUL_ASSET: &str = r#""files":{"/asset.bin":"a\u0000b"},"#;

async fn create_ctx_app(
    client: &reqwest::Client,
    ws: &str,
    path: &str,
    fields: serde_json::Value,
) -> anyhow::Result<()> {
    let resp = authed(client.post(format!("{ws}/apps/create")), ADMIN_TOKEN)
        .json(&json!({
            "path": path,
            "summary": "ctx inputs",
            "value": {
                "runnables": {
                    "whoami": {
                        "type": "inline",
                        "inlineScript": { "language": "bun", "content": CONTENT },
                        "fields": fields
                    }
                }
            },
            "policy": {
                "execution_mode": "anonymous",
                "triggerables_v2": {
                    format!("whoami:rawscript/{CONTENT_SHA}"): {
                        "static_inputs": {},
                        "one_of_inputs": {}
                    }
                }
            }
        }))
        .send()
        .await?;
    assert!(resp.status().is_success(), "{}", resp.text().await?);
    Ok(())
}

async fn latest_value_text(db: &Pool<Postgres>, path: &str) -> anyhow::Result<String> {
    Ok(sqlx::query_scalar(
        "SELECT value::text FROM app_version
         WHERE id = (SELECT versions[array_upper(versions, 1)] FROM app WHERE path = $1)",
    )
    .bind(path)
    .fetch_one(db)
    .await?)
}

/// Prepends a `files` entry holding a real `\u0000` escape to the latest version's value.
async fn poison_latest_version(db: &Pool<Postgres>, path: &str) -> anyhow::Result<()> {
    sqlx::query(
        "UPDATE app_version SET value = ('{' || $2 || substr(ltrim(value::text), 2))::json
         WHERE id = (SELECT versions[array_upper(versions, 1)] FROM app WHERE path = $1)",
    )
    .bind(path)
    .bind(NUL_ASSET)
    .execute(db)
    .await?;
    let text = latest_value_text(db, path).await?;
    assert!(text.contains(r#""a\u0000b""#), "poison did not land: {text}");
    Ok(())
}

async fn execute_whoami(
    client: &reqwest::Client,
    ws: &str,
    path: &str,
    body: serde_json::Value,
) -> anyhow::Result<uuid::Uuid> {
    let resp = authed(
        client.post(format!("{ws}/apps_u/execute_component/{path}")),
        VIEWER_TOKEN,
    )
    .json(&body)
    .send()
    .await?;
    let status = resp.status();
    let text = resp.text().await?;
    assert!(status.is_success(), "{status}: {text}");
    Ok(text.parse()?)
}

async fn queued_args(db: &Pool<Postgres>, job_id: uuid::Uuid) -> anyhow::Result<serde_json::Value> {
    Ok(sqlx::query_scalar("SELECT args FROM v2_job WHERE id = $1")
        .bind(job_id)
        .fetch_one(db)
        .await?)
}

#[sqlx::test(fixtures("base"))]
async fn a_nul_in_bundled_files_keeps_ctx_inputs_server_filled(
    db: Pool<Postgres>,
) -> anyhow::Result<()> {
    initialize_tracing().await;
    let server = ApiServer::start(db.clone()).await?;
    let ws = format!("http://localhost:{}/api/w/test-workspace", server.addr.port());
    let client = reqwest::Client::new();
    let path = "u/test-user/nul_ctx_app";

    create_ctx_app(&client, &ws, path, json!({ "who": { "type": "ctx", "ctx": "username" } }))
        .await?;
    poison_latest_version(&db, path).await?;
    let before = latest_value_text(&db, path).await?;

    for args in [json!({ "who": "test-user" }), json!({})] {
        let job_id = execute_whoami(
            &client,
            &ws,
            path,
            json!({
                "component": "whoami",
                "args": args,
                "raw_code": { "language": "bun", "content": CONTENT }
            }),
        )
        .await?;
        assert_eq!(queued_args(&db, job_id).await?["who"], json!("test-user-2"), "sent {args}");
    }

    assert_eq!(latest_value_text(&db, path).await?, before, "execute must not rewrite the version");
    Ok(())
}

#[sqlx::test(fixtures("base"))]
async fn a_nul_version_without_lite_value_still_names_its_runnable(
    db: Pool<Postgres>,
) -> anyhow::Result<()> {
    initialize_tracing().await;
    let server = ApiServer::start(db.clone()).await?;
    let ws = format!("http://localhost:{}/api/w/test-workspace", server.addr.port());
    let client = reqwest::Client::new();
    let path = "u/test-user/nul_full_value_app";

    create_ctx_app(&client, &ws, path, json!({})).await?;
    let script_id: i64 = sqlx::query_scalar(
        "INSERT INTO app_script (app, hash, code, code_sha256)
         SELECT id, $2, $3, $2 FROM app WHERE path = $1 RETURNING id",
    )
    .bind(path)
    .bind(CONTENT_SHA)
    .bind(CONTENT)
    .fetch_one(&db)
    .await?;
    // The deployed version names the row only in its full value: the check reads
    // `v.value::jsonb` when no lite value exists.
    sqlx::query(
        "UPDATE app_version SET value = $2::jsonb::json
         WHERE id = (SELECT versions[array_upper(versions, 1)] FROM app WHERE path = $1)",
    )
    .bind(path)
    .bind(json!({ "runnables": { "whoami": {
        "type": "inline",
        "inlineScript": { "id": script_id, "language": "bun" }
    } } }))
    .execute(&db)
    .await?;
    sqlx::query(
        "DELETE FROM app_version_lite
         WHERE id = (SELECT versions[array_upper(versions, 1)] FROM app WHERE path = $1)",
    )
    .bind(path)
    .execute(&db)
    .await?;
    let lite: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM app_version_lite
         WHERE id = (SELECT versions[array_upper(versions, 1)] FROM app WHERE path = $1)",
    )
    .bind(path)
    .fetch_one(&db)
    .await?;
    assert_eq!(lite, 0);
    poison_latest_version(&db, path).await?;

    execute_whoami(
        &client,
        &ws,
        path,
        json!({
            "component": "whoami",
            "id": script_id,
            "args": {},
            "raw_code": { "language": "bun", "content": CONTENT }
        }),
    )
    .await?;
    Ok(())
}

/// JSON text `\\u0000` is an escaped backslash then `u0000`, not a NUL escape. A strip that
/// ignored parity would turn the arg name's `"who\\u0000"` into `"who\"`, which is not JSON.
#[sqlx::test(fixtures("base"))]
async fn an_escaped_backslash_u0000_in_a_ctx_declaration_is_kept(
    db: Pool<Postgres>,
) -> anyhow::Result<()> {
    initialize_tracing().await;
    let server = ApiServer::start(db.clone()).await?;
    let ws = format!("http://localhost:{}/api/w/test-workspace", server.addr.port());
    let client = reqwest::Client::new();
    let path = "u/test-user/nul_backslash_app";
    let arg = r"who\u0000";

    create_ctx_app(&client, &ws, path, json!({ arg: { "type": "ctx", "ctx": "username" } }))
        .await?;
    poison_latest_version(&db, path).await?;
    assert!(latest_value_text(&db, path).await?.contains(r#""who\\u0000""#));

    let job_id = execute_whoami(
        &client,
        &ws,
        path,
        json!({
            "component": "whoami",
            "args": { arg: "test-user" },
            "raw_code": { "language": "bun", "content": CONTENT }
        }),
    )
    .await?;
    assert_eq!(queued_args(&db, job_id).await?[arg], json!("test-user-2"));
    Ok(())
}
