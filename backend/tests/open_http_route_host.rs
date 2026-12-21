//! On the cloud, an HTTP route anyone can call answers on the public app domain and, for its data,
//! on the main host. Any other route answers on the main host only.
//!
//! One test in its own binary on purpose: `CLOUD_HOSTED` and `PUBLIC_APP_DOMAIN` are read once
//! into `lazy_static`s, so they must be set before anything reads them.
#![cfg(feature = "http_trigger")]

use serde_json::json;
use sqlx::{Pool, Postgres};
use windmill_test_utils::*;

#[sqlx::test(fixtures("base", "hello"))]
async fn open_routes_answer_on_the_public_domain(db: Pool<Postgres>) -> anyhow::Result<()> {
    unsafe {
        std::env::set_var("CLOUD_HOSTED", "true");
        std::env::set_var("PUBLIC_APP_DOMAIN", "apps.test");
    }
    initialize_tracing().await;
    let server = ApiServer::start(db.clone()).await?;
    let base = format!("http://localhost:{}/api", server.addr.port());
    let client = reqwest::Client::new();

    let create = |name: &'static str, auth: &'static str| {
        client
            .post(format!("{base}/w/test-workspace/http_triggers/create"))
            .bearer_auth("SECRET_TOKEN")
            .json(&json!({
                "path": format!("u/test-user/{name}"),
                "script_path": "f/system/hello",
                "is_flow": false,
                "route_path": name,
                "request_type": "async",
                "authentication_method": auth,
                "raw_string": true,
                "http_method": "post",
                "is_static_website": false,
                "workspaced_route": true,
            }))
            .send()
    };
    let call = |host: &'static str, name: &'static str| {
        let req = client
            .post(format!("{base}/r/test-workspace/{name}"))
            .header("host", host)
            .bearer_auth("SECRET_TOKEN")
            .json(&json!({}));
        async move { anyhow::Ok(req.send().await?.status().as_u16()) }
    };

    for (name, auth) in [
        ("open", "none"),
        ("custom", "custom_script"),
        ("authed", "windmill"),
    ] {
        let resp = create(name, auth).await?;
        assert!(resp.status().is_success(), "{}", resp.text().await?);
    }
    for host in ["main.test", "apps.test"] {
        for name in ["open", "custom"] {
            assert!(call(host, name).await? < 300, "{name} on {host}");
        }
    }
    assert!(call("main.test", "authed").await? < 300);
    assert_eq!(call("apps.test", "authed").await?, 404);
    Ok(())
}
