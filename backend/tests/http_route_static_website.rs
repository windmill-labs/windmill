//! Publishing a static website, or changing the folder it serves, takes a workspace admin.
//! Every other edit of such a route stays open to whoever may edit it.

#![cfg(feature = "http_trigger")]

use serde_json::{json, Value};
use sqlx::{Pool, Postgres};
use windmill_test_utils::*;

const ADMIN: &str = "SECRET_TOKEN";
const MEMBER: &str = "SECRET_TOKEN_2";

fn route(path: &str, route_path: &str, folder: &str, is_static_website: bool) -> Value {
    json!({
        "path": path,
        "script_path": "",
        "is_flow": false,
        "route_path": route_path,
        "request_type": "sync",
        "authentication_method": "none",
        "http_method": "get",
        "static_asset_config": { "s3": folder },
        "is_static_website": is_static_website,
        "workspaced_route": true,
    })
}

#[sqlx::test(fixtures("base"))]
async fn static_website_folder_is_chosen_by_an_admin(db: Pool<Postgres>) -> anyhow::Result<()> {
    initialize_tracing().await;
    let server = ApiServer::start(db.clone()).await?;
    let base = format!(
        "http://localhost:{}/api/w/test-workspace/http_triggers",
        server.addr.port()
    );
    let client = reqwest::Client::new();
    let post = |url: String, token: &'static str, body: Value| {
        client.post(url).bearer_auth(token).json(&body).send()
    };

    let site = "u/test-user-2/site";
    let resp = post(
        format!("{base}/create"),
        MEMBER,
        route(site, "site", "site", true),
    )
    .await?;
    let status = resp.status();
    let body = resp.text().await?;
    assert_eq!(status, 403, "{body}");
    assert!(
        body.contains("Only an admin of workspace test-workspace"),
        "{body}"
    );

    let many = vec![route(site, "site", "site", true)];
    let resp = post(format!("{base}/create_many"), MEMBER, json!(many)).await?;
    assert_eq!(resp.status(), 403, "{}", resp.text().await?);

    // A single file is served sandboxed, so a member may still publish one.
    let asset = route("u/test-user-2/asset", "asset", "file.html", false);
    let resp = post(format!("{base}/create"), MEMBER, asset).await?;
    assert!(resp.status().is_success(), "{}", resp.text().await?);

    let resp = post(
        format!("{base}/create"),
        ADMIN,
        route(site, "site", "site", true),
    )
    .await?;
    assert!(resp.status().is_success(), "{}", resp.text().await?);

    let update = format!("{base}/update/{site}");
    let mut same_folder = route(site, "site", "site/", true);
    same_folder["summary"] = json!("renamed by a member");
    let resp = post(update.clone(), MEMBER, same_folder).await?;
    assert!(resp.status().is_success(), "{}", resp.text().await?);

    let resp = post(update.clone(), MEMBER, route(site, "site", "other", true)).await?;
    assert_eq!(resp.status(), 403, "{}", resp.text().await?);

    // `_default_` is the primary storage the route already serves from; an empty name is a
    // secondary storage of that name, so it is another storage.
    let mut default_storage = route(site, "site", "site", true);
    default_storage["static_asset_config"]["storage"] = json!("_default_");
    let resp = post(update.clone(), MEMBER, default_storage).await?;
    assert!(resp.status().is_success(), "{}", resp.text().await?);
    let mut empty_storage = route(site, "site", "site", true);
    empty_storage["static_asset_config"]["storage"] = json!("");
    let resp = post(update.clone(), MEMBER, empty_storage).await?;
    assert_eq!(resp.status(), 403, "{}", resp.text().await?);

    let resp = post(update.clone(), MEMBER, route(site, "site", "site", false)).await?;
    assert!(resp.status().is_success(), "{}", resp.text().await?);

    let resp = post(update.clone(), MEMBER, route(site, "site", "site", true)).await?;
    assert_eq!(resp.status(), 403, "{}", resp.text().await?);

    let resp = post(update, ADMIN, route(site, "site", "other", true)).await?;
    assert!(resp.status().is_success(), "{}", resp.text().await?);
    Ok(())
}
