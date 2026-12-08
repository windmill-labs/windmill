use serde_json::json;
use sqlx::{Pool, Postgres};

use windmill_test_utils::*;

fn folder_url(port: u16, endpoint: &str, name: &str) -> String {
    format!("http://localhost:{port}/api/w/test-workspace/folders/{endpoint}/{name}")
}

fn client() -> reqwest::Client {
    reqwest::Client::new()
}

fn authed(builder: reqwest::RequestBuilder) -> reqwest::RequestBuilder {
    builder.header("Authorization", "Bearer SECRET_TOKEN")
}

#[sqlx::test(migrations = "../migrations", fixtures("base"))]
async fn test_folder_endpoints(db: Pool<Postgres>) -> anyhow::Result<()> {
    initialize_tracing().await;
    let server = ApiServer::start(db.clone()).await?;
    let port = server.addr.port();
    let base = format!("http://localhost:{port}/api/w/test-workspace/folders");

    // --- create ---
    let resp = authed(client().post(format!("{base}/create")))
        .json(&json!({
            "name": "test_folder",
            "summary": "A test folder",
            "display_name": "Test Folder"
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 200, "create: {}", resp.text().await?);

    // create second folder
    let resp = authed(client().post(format!("{base}/create")))
        .json(&json!({
            "name": "another_folder",
            "summary": "Another folder"
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 200, "create another: {}", resp.text().await?);

    // --- exists ---
    let resp = authed(client().get(folder_url(port, "exists", "test_folder")))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 200);
    assert_eq!(resp.json::<bool>().await?, true);

    let resp = authed(client().get(folder_url(port, "exists", "nonexistent")))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 200);
    assert_eq!(resp.json::<bool>().await?, false);

    // --- get ---
    let resp = authed(client().get(folder_url(port, "get", "test_folder")))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 200);
    let body = resp.json::<serde_json::Value>().await?;
    assert_eq!(body["name"], "test_folder");
    assert_eq!(body["summary"], "A test folder");

    // --- list ---
    let resp = authed(client().get(format!("{base}/list")))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 200);
    let list = resp.json::<Vec<serde_json::Value>>().await?;
    assert!(list.iter().any(|f| f["name"] == "test_folder"));

    // --- listnames ---
    let resp = authed(client().get(format!("{base}/listnames")))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 200);
    let names = resp.json::<Vec<String>>().await?;
    assert!(names.contains(&"test_folder".to_string()));

    // --- update ---
    let resp = authed(client().post(folder_url(port, "update", "test_folder")))
        .json(&json!({"summary": "Updated summary"}))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 200);

    let resp = authed(client().get(folder_url(port, "get", "test_folder")))
        .send()
        .await
        .unwrap();
    let body = resp.json::<serde_json::Value>().await?;
    assert_eq!(body["summary"], "Updated summary");

    // --- addowner ---
    let resp = authed(client().post(folder_url(port, "addowner", "test_folder")))
        .json(&json!({"owner": "u/test-user"}))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 200, "addowner: {}", resp.text().await?);

    // verify ownership
    let resp = authed(client().get(folder_url(port, "get", "test_folder")))
        .send()
        .await
        .unwrap();
    let body = resp.json::<serde_json::Value>().await?;
    let owners = body["owners"].as_array().unwrap();
    assert!(
        owners.iter().any(|o| o.as_str() == Some("u/test-user")),
        "expected u/test-user in owners, got: {:?}",
        owners
    );

    // --- removeowner ---
    let resp = authed(client().post(folder_url(port, "removeowner", "test_folder")))
        .json(&json!({"owner": "u/test-user"}))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 200);

    // --- getusage ---
    let resp = authed(client().get(folder_url(port, "getusage", "test_folder")))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 200);

    // --- is_owner ---
    let resp = authed(client().get(format!("{base}/is_owner/f/test_folder")))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 200);
    resp.json::<bool>().await?;

    // --- delete ---
    let resp = authed(client().delete(folder_url(port, "delete", "another_folder")))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 200);

    let resp = authed(client().get(folder_url(port, "exists", "another_folder")))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.json::<bool>().await?, false);

    Ok(())
}

/// The folder, ACL and draft routes take the object from the URL, so the token's path scope
/// must be applied there and not only at the route's `domain:action`.
#[sqlx::test(migrations = "../migrations", fixtures("base"))]
async fn test_folder_acl_draft_routes_follow_token_path_scope(
    db: Pool<Postgres>,
) -> anyhow::Result<()> {
    initialize_tracing().await;
    let server = ApiServer::start(db.clone()).await?;
    let port = server.addr.port();
    let w = format!("http://localhost:{port}/api/w/test-workspace");

    for folder in ["allowed", "other"] {
        let resp = authed(client().post(format!("{w}/folders/create")))
            .json(&json!({ "name": folder }))
            .send()
            .await?;
        assert_eq!(
            resp.status(),
            200,
            "create {folder}: {}",
            resp.text().await?
        );
        let resp = authed(client().post(format!("{w}/drafts/update/script/f/{folder}/s")))
            .json(&json!({ "value": { "content": "x" } }))
            .send()
            .await?;
        assert_eq!(resp.status(), 200, "draft {folder}: {}", resp.text().await?);
    }
    sqlx::query(
        "INSERT INTO token (token_hash, token_prefix, token, email, label, super_admin, scopes) VALUES
         (encode(sha256('PATH_TOKEN'::bytea), 'hex'), 'PATH_TOKE', 'PATH_TOKEN', 'test@windmill.dev', 'path', true,
          ARRAY['folders:write:f/allowed', 'acls:write:f/allowed/*', 'drafts:read:f/allowed/*'])",
    )
    .execute(&db)
    .await?;

    for (folder, expected) in [("allowed", 200), ("other", 403)] {
        let requests = [
            client()
                .post(folder_url(port, "addowner", folder))
                .json(&json!({ "owner": "u/test-user-2" })),
            client()
                .post(format!("{w}/acls/add/folder/{folder}"))
                .json(&json!({ "owner": "u/test-user-2", "write": true })),
            client().get(format!("{w}/drafts/get_own/script/f/{folder}/s")),
        ];
        for request in requests {
            let resp = request
                .header("Authorization", "Bearer PATH_TOKEN")
                .send()
                .await?;
            let url = resp.url().to_string();
            assert_eq!(resp.status(), expected, "{url}: {}", resp.text().await?);
        }
    }
    let listed: Vec<serde_json::Value> = client()
        .get(format!("{w}/drafts/list"))
        .header("Authorization", "Bearer PATH_TOKEN")
        .send()
        .await?
        .json()
        .await?;
    let paths: Vec<&str> = listed.iter().filter_map(|d| d["path"].as_str()).collect();
    assert_eq!(paths, ["f/allowed/s"]);
    Ok(())
}

#[sqlx::test(migrations = "../migrations", fixtures("base"))]
async fn test_reserved_folder_names_admin_only(db: Pool<Postgres>) -> anyhow::Result<()> {
    initialize_tracing().await;
    let server = ApiServer::start(db.clone()).await?;
    let base = format!(
        "http://localhost:{}/api/w/test-workspace/folders",
        server.addr.port()
    );

    for name in windmill_common::RESERVED_FOLDER_NAMES {
        let resp = client()
            .post(format!("{base}/create"))
            .header("Authorization", "Bearer SECRET_TOKEN_2")
            .json(&json!({ "name": name }))
            .send()
            .await?;
        assert_eq!(resp.status(), 400, "non-admin creating {name}");
        assert!(resp.text().await?.contains("reserved"));
    }
    for name in ["slack_bot_2", "my_app_themes", "teams"] {
        let resp = client()
            .post(format!("{base}/create"))
            .header("Authorization", "Bearer SECRET_TOKEN_2")
            .json(&json!({ "name": name }))
            .send()
            .await?;
        assert_eq!(resp.status(), 200, "non-admin creating {name}");
    }

    let resp = authed(client().post(format!("{base}/create")))
        .json(&json!({ "name": "slack_bot" }))
        .send()
        .await?;
    assert_eq!(resp.status(), 200, "admin: {}", resp.text().await?);
    Ok(())
}
