//! The `disable_signups` instance setting on the cloud (`CLOUD_HOSTED`).
//!
//! One test in its own binary on purpose: `CLOUD_HOSTED` is read once into a `lazy_static`, so it
//! must be set before anything reads it and cannot be unset for a sibling test.

use serde_json::{json, Value};
use sqlx::{Pool, Postgres};

use windmill_test_utils::*;

#[sqlx::test(migrations = "../migrations", fixtures("base"))]
async fn test_disable_signups_refuses_new_workspaces(db: Pool<Postgres>) -> anyhow::Result<()> {
    std::env::set_var("CLOUD_HOSTED", "true");
    std::env::set_var("CREATE_WORKSPACE_REQUIRE_SUPERADMIN", "false");
    initialize_tracing().await;
    let server = ApiServer::start(db.clone()).await?;
    let api = format!("http://localhost:{}/api", server.addr.port());
    let client = reqwest::Client::new();

    sqlx::query(
        "INSERT INTO global_settings (name, value) VALUES
            ('automate_username_creation', 'true'),
            ('disable_signups', 'true'), ('disable_signups_message', '\" Back on Monday \"')
         ON CONFLICT (name) DO UPDATE SET value = EXCLUDED.value",
    )
    .execute(&db)
    .await?;

    let create = |token: &'static str, id: &'static str| {
        client
            .post(format!("{api}/workspaces/create"))
            .bearer_auth(token)
            .json(&json!({ "id": id, "name": id }))
            .send()
    };

    let status: Value = client
        .get(format!("{api}/auth/signup_status"))
        .send()
        .await?
        .json()
        .await?;
    assert_eq!(
        status,
        json!({ "disabled": true, "message": "Back on Monday" })
    );

    let refused = create("SECRET_TOKEN_2", "refused").await?;
    assert_eq!(refused.status(), 400);
    assert!(refused.text().await?.contains("Back on Monday"));

    let by_superadmin = create("SECRET_TOKEN", "by-superadmin").await?;
    assert_eq!(
        by_superadmin.status(),
        200,
        "{}",
        by_superadmin.text().await?
    );
    Ok(())
}
