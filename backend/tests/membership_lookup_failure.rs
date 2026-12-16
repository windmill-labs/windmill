//! A token resolves to its owner's membership in the requested workspace, and to nothing when
//! that membership cannot be read: the request fails and the next one reads it again.

use sqlx::{Pool, Postgres};

use windmill_test_utils::*;

#[sqlx::test(fixtures("base"))]
async fn test_membership_lookup_failure_refuses(db: Pool<Postgres>) -> anyhow::Result<()> {
    initialize_tracing().await;
    let server = ApiServer::start(db.clone()).await?;
    let base = format!(
        "http://localhost:{}/api/w/test-workspace",
        server.addr.port()
    );
    let client = reqwest::Client::new();
    let whoami = || {
        client
            .get(format!("{base}/users/whoami"))
            .bearer_auth("SECRET_TOKEN_2")
            .send()
    };

    // Cached plans are re-analysed after the rename, so the membership read fails while the
    // token row still resolves.
    sqlx::query("ALTER TABLE usr RENAME COLUMN workspace_role TO workspace_role_off")
        .execute(&db)
        .await?;
    assert_eq!(whoami().await?.status(), 500);
    sqlx::query("ALTER TABLE usr RENAME COLUMN workspace_role_off TO workspace_role")
        .execute(&db)
        .await?;

    let resp = whoami().await?;
    assert_eq!(resp.status(), 200);
    let user: serde_json::Value = resp.json().await?;
    assert_eq!(user["username"], "test-user-2");
    assert_eq!(user["is_admin"], false);
    Ok(())
}
