//! On the cloud, an HTTP route anyone can call answers on the public app domain only, and any
//! other route on the main host only. A route older than the rule keeps its main-host URL until
//! it takes an authentication.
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

    let save = |action: &'static str, name: &'static str, auth: &'static str| {
        client
            .post(format!("{base}/w/test-workspace/http_triggers/{action}"))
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

    for (name, auth) in [("open", "none"), ("custom", "custom_script"), ("authed", "windmill")] {
        let resp = save("create", name, auth).await?;
        assert!(resp.status().is_success(), "{}", resp.text().await?);
    }
    for name in ["open", "custom"] {
        assert_eq!(call("main.test", name).await?, 404, "{name}");
        assert!(call("apps.test", name).await? < 300, "{name}");
    }
    assert!(call("main.test", "authed").await? < 300);
    assert_eq!(call("apps.test", "authed").await?, 404);

    sqlx::query("UPDATE http_trigger SET open_on_main_host = true WHERE route_path = 'open'")
        .execute(&db)
        .await?;
    let kept = || {
        sqlx::query_scalar::<_, bool>(
            "SELECT open_on_main_host FROM http_trigger WHERE route_path = 'open'",
        )
        .fetch_one(&db)
    };
    let resp = save("update/u/test-user/open", "open", "none").await?;
    assert!(resp.status().is_success(), "{}", resp.text().await?);
    assert!(kept().await?, "an edit keeps the main-host URL");
    // The update bumped the routers' version, which each call checks once the notify lands.
    let mut status = 0;
    for _ in 0..50 {
        status = call("main.test", "open").await?;
        if status < 300 {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    assert!(status < 300, "{status}");

    let resp = save("update/u/test-user/open", "open", "windmill").await?;
    assert!(resp.status().is_success(), "{}", resp.text().await?);
    assert!(!kept().await?, "taking an authentication gives it up");
    Ok(())
}
