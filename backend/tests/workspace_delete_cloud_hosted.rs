//! Who may delete a workspace on the shared cloud (`CLOUD_HOSTED`).
//!
//! One test in its own binary on purpose: `CLOUD_HOSTED` is read once into a
//! `lazy_static`, so it must be set before anything reads it and cannot be unset for a
//! sibling test in the same process.

use sqlx::{Pool, Postgres};
use windmill_test_utils::*;

#[sqlx::test(fixtures("base"))]
async fn a_workspace_admin_deletes_an_unsubscribed_workspace(
    db: Pool<Postgres>,
) -> anyhow::Result<()> {
    unsafe { std::env::set_var("CLOUD_HOSTED", "true") };
    initialize_tracing().await;
    let server = ApiServer::start(db.clone()).await?;
    let url = format!(
        "http://localhost:{}/api/workspaces/delete/test-workspace",
        server.addr.port()
    );
    let delete = |token: &'static str| {
        let req = reqwest::Client::new().delete(&url).bearer_auth(token);
        async move {
            let resp = req.send().await?;
            anyhow::Ok((resp.status().as_u16(), resp.text().await?))
        }
    };

    sqlx::query("UPDATE usr SET is_admin = true WHERE username = 'test-user-2'")
        .execute(&db)
        .await?;
    sqlx::query("UPDATE workspace_settings SET plan = 'team'")
        .execute(&db)
        .await?;
    sqlx::query(
        "INSERT INTO token (token_hash, token_prefix, token, email, label, scopes)
         VALUES (encode(sha256('SCOPED_TOKEN'::bytea), 'hex'), 'SCOPED_TOK', 'SCOPED_TOKEN',
                 'test2@windmill.dev', 'scoped', ARRAY['workspaces:write'])",
    )
    .execute(&db)
    .await?;

    let (status, body) = delete("SECRET_TOKEN_3").await?;
    assert_eq!(status, 403, "a member who is no admin: {body}");
    let (status, body) = delete("SCOPED_TOKEN").await?;
    assert!(
        status == 401 || status == 403,
        "a scoped token of an admin: {status} {body}"
    );
    let (status, body) = delete("SECRET_TOKEN_2").await?;
    assert_eq!(status, 400, "a live subscription: {body}");
    assert!(body.contains("Cancel its subscription"), "{body}");

    sqlx::query("UPDATE workspace_settings SET plan = 'team_canceled'")
        .execute(&db)
        .await?;
    let (status, body) = delete("SECRET_TOKEN_2").await?;
    assert_eq!(status, 200, "{body}");
    let left: bool =
        sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM workspace WHERE id = 'test-workspace')")
            .fetch_one(&db)
            .await?;
    assert!(!left);
    Ok(())
}
