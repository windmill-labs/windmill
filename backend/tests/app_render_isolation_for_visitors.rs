//! An app its publisher left unsandboxed renders same-origin only for members of its
//! workspace; the embed-token response tells every other viewer to isolate it.
//!
//! Users from the `base` fixture:
//!   test-user   (admin, superadmin, token SECRET_TOKEN)
//!   test-user-2 (member, token SECRET_TOKEN_2)

use serde_json::json;
use sqlx::{Pool, Postgres};
use windmill_test_utils::*;

const APP_PATH: &str = "u/test-user/unsandboxed_app";
const OUTSIDER_SUPERADMIN_TOKEN: &str = "OUTSIDER_SUPERADMIN";

async fn embed_sandbox(url: &str, token: Option<&str>) -> anyhow::Result<bool> {
    let mut req = reqwest::Client::new().get(url);
    if let Some(t) = token {
        req = req.header("Authorization", format!("Bearer {t}"));
    }
    let resp = req.send().await?;
    assert_eq!(resp.status(), 200, "{url}: {}", resp.text().await?);
    let body: serde_json::Value = resp.json().await?;
    Ok(body["sandbox"]
        .as_bool()
        .expect("embed-token response must say how to render"))
}

/// Only an app that was not isolated when new apps started running isolated may run
/// unsandboxed: plant that state on the app under test.
async fn unsandbox(db: &Pool<Postgres>) -> anyhow::Result<()> {
    sqlx::query(
        "UPDATE app SET sandbox_optional = true,
             policy = jsonb_set(policy, '{sandbox}', 'false') WHERE path = $1",
    )
    .bind(APP_PATH)
    .execute(db)
    .await?;
    Ok(())
}

#[sqlx::test(fixtures("base"))]
async fn unsandboxed_app_is_isolated_for_non_members(db: Pool<Postgres>) -> anyhow::Result<()> {
    initialize_tracing().await;
    let server = ApiServer::start(db.clone()).await?;
    let port = server.addr.port();
    let ws = format!("http://localhost:{port}/api/w/test-workspace");

    // A superadmin of the instance who is not a member of the app's workspace.
    sqlx::query(
        "INSERT INTO password(email, password_hash, login_type, super_admin, verified, name, username)
         VALUES ('outsider@windmill.dev', 'not-a-real-hash', 'password', true, true, 'Outsider', 'outsider')",
    )
    .execute(&db)
    .await?;
    sqlx::query(
        "INSERT INTO token(token_hash, token_prefix, token, email, label, super_admin)
         VALUES (encode(sha256($1::bytea), 'hex'), 'OUTSIDER_S', $1, 'outsider@windmill.dev', 'session', true)",
    )
    .bind(OUTSIDER_SUPERADMIN_TOKEN)
    .execute(&db)
    .await?;

    let resp = reqwest::Client::new()
        .post(format!("{ws}/apps/create"))
        .header("Authorization", "Bearer SECRET_TOKEN")
        .json(&json!({
            "path": APP_PATH,
            "summary": "Unsandboxed app",
            "value": {},
            "policy": { "execution_mode": "anonymous", "triggerables": {} }
        }))
        .send()
        .await?;
    assert_eq!(resp.status(), 201, "{}", resp.text().await?);
    unsandbox(&db).await?;
    let secret = reqwest::Client::new()
        .get(format!("{ws}/apps/secret_of/{APP_PATH}"))
        .header("Authorization", "Bearer SECRET_TOKEN")
        .send()
        .await?
        .text()
        .await?;

    let by_secret = format!("{ws}/apps_u/embed_token/{secret}");
    assert!(embed_sandbox(&by_secret, None).await?, "anonymous visitor");
    assert!(
        embed_sandbox(&by_secret, Some(OUTSIDER_SUPERADMIN_TOKEN)).await?,
        "superadmin outside the workspace"
    );
    assert!(
        !embed_sandbox(&by_secret, Some("SECRET_TOKEN_2")).await?,
        "a member keeps the publisher's choice"
    );

    let by_path = format!("{ws}/apps/embed_token/p/{APP_PATH}");
    assert!(
        embed_sandbox(&by_path, Some(OUTSIDER_SUPERADMIN_TOKEN)).await?,
        "superadmin outside the workspace, in-workspace viewer"
    );
    assert!(
        !embed_sandbox(&by_path, Some("SECRET_TOKEN")).await?,
        "a member keeps the publisher's choice, in-workspace viewer"
    );

    let resp = reqwest::Client::new()
        .post(format!("{ws}/workspaces/add_user"))
        .header("Authorization", "Bearer SECRET_TOKEN")
        .json(&json!({ "email": "outsider@windmill.dev", "is_admin": false, "operator": false }))
        .send()
        .await?;
    assert_eq!(resp.status(), 201, "{}", resp.text().await?);
    assert!(
        !embed_sandbox(&by_secret, Some(OUTSIDER_SUPERADMIN_TOKEN)).await?,
        "a member added by an admin"
    );
    Ok(())
}

/// A member who did not deploy the live version is asked to trust it, per version; the
/// deployer is not; `isolate` renders it sandboxed instead.
#[sqlx::test(fixtures("base"))]
async fn unsandboxed_app_asks_non_deployers_to_trust_it(db: Pool<Postgres>) -> anyhow::Result<()> {
    initialize_tracing().await;
    let server = ApiServer::start(db.clone()).await?;
    let ws = format!(
        "http://localhost:{}/api/w/test-workspace",
        server.addr.port()
    );

    let resp = reqwest::Client::new()
        .post(format!("{ws}/apps/create"))
        .header("Authorization", "Bearer SECRET_TOKEN")
        .json(&json!({
            "path": APP_PATH,
            "summary": "Unsandboxed app",
            "value": {},
            "policy": { "execution_mode": "anonymous", "triggerables": {} }
        }))
        .send()
        .await?;
    assert_eq!(resp.status(), 201, "{}", resp.text().await?);
    unsandbox(&db).await?;

    let secret = reqwest::Client::new()
        .get(format!("{ws}/apps/secret_of/{APP_PATH}"))
        .header("Authorization", "Bearer SECRET_TOKEN")
        .send()
        .await?
        .text()
        .await?;
    let embed = |token: &'static str, query: &'static str| {
        let url = format!("{ws}/apps_u/embed_token/{secret}{query}");
        async move {
            let resp = reqwest::Client::new()
                .get(url)
                .header("Authorization", format!("Bearer {token}"))
                .send()
                .await?;
            assert_eq!(resp.status(), 200);
            anyhow::Ok(resp.json::<serde_json::Value>().await?)
        }
    };

    let deployer = embed("SECRET_TOKEN", "").await?;
    assert_eq!(deployer["sandbox"], false);
    assert!(
        deployer.get("trust_prompt").is_none(),
        "the deployer: {deployer}"
    );

    let member = embed("SECRET_TOKEN_2", "").await?;
    assert_eq!(member["sandbox"], false);
    assert_eq!(
        member["trust_prompt"]["deployed_by"], "test-user",
        "{member}"
    );
    assert!(member["trust_prompt"]["version"].is_i64());

    let isolated = embed("SECRET_TOKEN_2", "?isolate=true").await?;
    assert_eq!(isolated["sandbox"], true);
    assert!(
        isolated["token"].is_string(),
        "a low-code app needs its embed token"
    );
    assert!(isolated.get("trust_prompt").is_none());
    Ok(())
}

/// A username names the member who held it when the version was deployed: one given to
/// someone else afterwards (its holder removed, the name reused) does not make them its
/// deployer.
#[sqlx::test(fixtures("base"))]
async fn reused_username_is_not_the_deployer(db: Pool<Postgres>) -> anyhow::Result<()> {
    initialize_tracing().await;
    let server = ApiServer::start(db.clone()).await?;
    let ws = format!(
        "http://localhost:{}/api/w/test-workspace",
        server.addr.port()
    );
    let resp = reqwest::Client::new()
        .post(format!("{ws}/apps/create"))
        .header("Authorization", "Bearer SECRET_TOKEN")
        .json(&json!({
            "path": APP_PATH,
            "summary": "Unsandboxed app",
            "value": {},
            "policy": { "execution_mode": "publisher", "triggerables": {} }
        }))
        .send()
        .await?;
    assert_eq!(resp.status(), 201, "{}", resp.text().await?);
    unsandbox(&db).await?;

    // test-user leaves, and test2@ is added under the name test-user.
    sqlx::query(
        "DELETE FROM usr WHERE workspace_id = 'test-workspace'
            AND username IN ('test-user', 'test-user-2')",
    )
    .execute(&db)
    .await?;
    sqlx::query(
        "INSERT INTO usr (workspace_id, email, username, is_admin, role)
            VALUES ('test-workspace', 'test2@windmill.dev', 'test-user', false, 'User')",
    )
    .execute(&db)
    .await?;
    let whoami: serde_json::Value = reqwest::Client::new()
        .get(format!("{ws}/users/whoami"))
        .header("Authorization", "Bearer SECRET_TOKEN_2")
        .send()
        .await?
        .json()
        .await?;
    assert_eq!(whoami["username"], "test-user", "{whoami}");

    let resp = reqwest::Client::new()
        .get(format!("{ws}/apps/editor_trust/p/{APP_PATH}"))
        .header("Authorization", "Bearer SECRET_TOKEN_2")
        .send()
        .await?;
    assert_eq!(resp.status(), 200, "{}", resp.text().await?);
    let trust: serde_json::Value = resp.json().await?;
    assert_eq!(trust["trust_prompt"]["deployed_by"], "test-user", "{trust}");
    // An answer about the account that deployed must not cover the one holding its name now.
    assert!(
        trust["trust_prompt"].get("deployer_key").is_none(),
        "{trust}"
    );
    assert_eq!(trust["viewer_isolates"], false, "{trust}");
    Ok(())
}
