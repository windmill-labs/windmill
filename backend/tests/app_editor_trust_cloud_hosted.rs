//! What the editors ask on the cloud (`CLOUD_HOSTED`) about a version under the viewer's own
//! name, for an app whose policy sets `sandbox`.
//!
//! One test in its own binary on purpose: `CLOUD_HOSTED` is read once into a `lazy_static`, so
//! it must be set before anything reads it and cannot be unset for a sibling test.
//!
//! Users from the `base` fixture:
//!   test-user   (admin,     token SECRET_TOKEN)

use serde_json::{json, Value};
use sqlx::{Pool, Postgres};
use windmill_test_utils::*;

#[sqlx::test(fixtures("base"))]
async fn low_code_editor_asks_about_a_sandboxed_app(db: Pool<Postgres>) -> anyhow::Result<()> {
    unsafe { std::env::set_var("CLOUD_HOSTED", "true") };
    initialize_tracing().await;
    let server = ApiServer::start(db.clone()).await?;
    let ws = format!(
        "http://localhost:{}/api/w/test-workspace",
        server.addr.port()
    );
    let client = reqwest::Client::new();

    for (path, raw_app, asked) in [
        ("u/test-user/low_code", false, true),
        ("u/test-user/raw", true, false),
    ] {
        let resp = client
            .post(format!("{ws}/apps/create"))
            .bearer_auth("SECRET_TOKEN")
            .json(&json!({
                "path": path,
                "summary": "",
                "value": { "grid": [] },
                "policy": { "execution_mode": "publisher", "sandbox": true }
            }))
            .send()
            .await?;
        assert!(resp.status().is_success(), "{}", resp.text().await?);
        sqlx::query(
            "UPDATE app_version av SET raw_app = $2 FROM app
             WHERE app.id = av.app_id AND app.workspace_id = 'test-workspace' AND app.path = $1",
        )
        .bind(path)
        .bind(raw_app)
        .execute(&db)
        .await?;

        let trust: Value = client
            .get(format!("{ws}/apps/editor_trust/p/{path}"))
            .bearer_auth("SECRET_TOKEN")
            .send()
            .await?
            .json()
            .await?;
        assert_eq!(!trust["trust_prompt"].is_null(), asked, "{path}: {trust}");
        if asked {
            assert_eq!(trust["trust_prompt"]["deployed_by_viewer"], true, "{trust}");
        }
    }

    Ok(())
}
