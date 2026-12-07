use serde_json::json;
use sqlx::{Pool, Postgres};
use windmill_test_utils::*;

fn client() -> reqwest::Client {
    reqwest::Client::new()
}

fn authed(builder: reqwest::RequestBuilder) -> reqwest::RequestBuilder {
    builder.header("Authorization", "Bearer SECRET_TOKEN")
}

fn assert_2xx(status: u16, body: &str, endpoint: &str) {
    assert!(
        (200..300).contains(&status),
        "{endpoint} returned {status}: {body}",
    );
}

#[sqlx::test(migrations = "../migrations", fixtures("base"))]
async fn test_granular_acls_endpoints(db: Pool<Postgres>) -> anyhow::Result<()> {
    initialize_tracing().await;
    let server = ApiServer::start(db.clone()).await?;
    let port = server.addr.port();
    let base = format!("http://localhost:{port}/api/w/test-workspace/acls");

    // GET /acls/get/group_/all → 200
    let resp = authed(client().get(format!("{base}/get/group_/all")))
        .send()
        .await?;
    let status = resp.status().as_u16();
    let body = resp.text().await?;
    assert_2xx(status, &body, "GET /acls/get/group_/all");

    // POST /acls/add/group_/all → 200
    let resp = authed(client().post(format!("{base}/add/group_/all")))
        .json(&json!({"owner": "u/test-user-2", "write": true}))
        .send()
        .await?;
    let status = resp.status().as_u16();
    let body = resp.text().await?;
    assert_2xx(status, &body, "POST /acls/add/group_/all");

    // POST /acls/remove/group_/all → 200
    let resp = authed(client().post(format!("{base}/remove/group_/all")))
        .json(&json!({"owner": "u/test-user-2"}))
        .send()
        .await?;
    let status = resp.status().as_u16();
    let body = resp.text().await?;
    assert_2xx(status, &body, "POST /acls/remove/group_/all");

    Ok(())
}

/// A renamed item's own grants say nothing about where it may be moved: the destination is
/// judged on the caller's rights over that path.
#[sqlx::test(migrations = "../migrations", fixtures("base"))]
async fn test_rename_destination_follows_path_rights(db: Pool<Postgres>) -> anyhow::Result<()> {
    initialize_tracing().await;
    let server = ApiServer::start(db.clone()).await?;
    let base = format!(
        "http://localhost:{}/api/w/test-workspace",
        server.addr.port()
    );
    let post_as = |token: &str, path: &str, body: serde_json::Value| {
        client()
            .post(format!("{base}/{path}"))
            .header("Authorization", format!("Bearer {token}"))
            .json(&body)
            .send()
    };
    let post = |path: &str, body: serde_json::Value| post_as("SECRET_TOKEN_2", path, body);
    // Before test-user-2's first request, which caches their groups.
    for (path, body) in [
        ("groups/create", json!({ "name": "ops" })),
        ("groups/create", json!({ "name": "other" })),
        ("groups/adduser/ops", json!({ "username": "test-user-2" })),
    ] {
        let resp = post_as("SECRET_TOKEN", path, body).await?;
        assert_2xx(resp.status().as_u16(), &resp.text().await?, path);
    }
    let script = |path: &str, parent_hash: Option<&str>| {
        json!({
            "path": path, "parent_hash": parent_hash, "summary": "", "description": "",
            "content": "export function main() { return 1 }", "language": "deno", "schema": {}
        })
    };

    let resp = post("scripts/create", script("u/test-user-2/s", None)).await?;
    assert_eq!(resp.status(), 201);
    let hash = resp.text().await?;
    let resp = post(
        "variables/create",
        json!({ "path": "u/test-user-2/v", "value": "x", "is_secret": false, "description": "" }),
    )
    .await?;
    assert_eq!(resp.status(), 201);
    for kind in ["script", "variable"] {
        let resp = post(
            &format!("acls/add/{kind}/u/test-user-2/{}", &kind[..1]),
            json!({ "owner": "u/test-user-2", "write": true }),
        )
        .await?;
        assert_2xx(resp.status().as_u16(), &resp.text().await?, "acls/add");
    }

    let resp = post("scripts/create", script("u/test-user-3/s", Some(&hash))).await?;
    assert_eq!(resp.status(), 401, "script: {}", resp.text().await?);
    let resp = post(
        "variables/update/u/test-user-2/v",
        json!({ "path": "u/test-user-3/v" }),
    )
    .await?;
    assert_eq!(resp.status(), 401, "variable: {}", resp.text().await?);

    let resp = post("scripts/create", script("u/test-user-2/s2", Some(&hash))).await?;
    assert_eq!(resp.status(), 201, "script: {}", resp.text().await?);
    let resp = post(
        "variables/update/u/test-user-2/v",
        json!({ "path": "u/test-user-2/v2" }),
    )
    .await?;
    assert_2xx(resp.status().as_u16(), &resp.text().await?, "variable");

    let resp = post(
        "variables/update/u/test-user-2/v2",
        json!({ "path": "g/other/v" }),
    )
    .await?;
    assert_eq!(resp.status(), 401, "other group: {}", resp.text().await?);
    let resp = post(
        "variables/update/u/test-user-2/v2",
        json!({ "path": "g/ops/v" }),
    )
    .await?;
    assert_2xx(resp.status().as_u16(), &resp.text().await?, "own group");

    Ok(())
}
