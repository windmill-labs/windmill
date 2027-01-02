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
    let api = format!("http://localhost:{}/api/workspaces", server.addr.port());
    let url = format!("{api}/delete/test-workspace");
    let delete = |token: &'static str, query: &'static str| {
        let req = reqwest::Client::new()
            .delete(format!("{url}{query}"))
            .bearer_auth(token);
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

    let (status, body) = delete("SECRET_TOKEN_3", "").await?;
    assert_eq!(status, 403, "a member who is no admin: {body}");
    let (_, body) = delete("SCOPED_TOKEN", "").await?;
    assert!(body.contains("unscoped token"), "{body}");
    let (status, body) = delete("SECRET_TOKEN_2", "").await?;
    assert_eq!(status, 400, "a live subscription: {body}");
    assert!(body.contains("Cancel its subscription"), "{body}");

    sqlx::query("UPDATE workspace_settings SET plan = NULL")
        .execute(&db)
        .await?;
    sqlx::query("UPDATE workspace SET premium = true, is_fork = true WHERE id = 'test-workspace'")
        .execute(&db)
        .await?;
    let (status, body) = delete("SECRET_TOKEN_2", "").await?;
    assert_eq!(status, 400, "an enterprise plan: {body}");
    assert!(body.contains("enterprise plan"), "{body}");

    sqlx::query("UPDATE workspace_settings SET plan = 'team_canceled'")
        .execute(&db)
        .await?;
    // What the MCP `delete_fork` tool sends.
    let (status, body) = delete("SECRET_TOKEN_2", "?only_delete_forks=true").await?;
    assert_eq!(status, 403, "a fork's admin who is not its owner: {body}");

    // An archived workspace stays listed for its admins, and deletable by them.
    sqlx::query("UPDATE workspace SET deleted = true WHERE id = 'test-workspace'")
        .execute(&db)
        .await?;
    let resp = reqwest::Client::new()
        .get(format!("{api}/list_archived"))
        .bearer_auth("SCOPED_TOKEN")
        .send()
        .await?;
    assert!(!resp.status().is_success(), "a scoped token lists nothing");
    for (token, listed) in [("SECRET_TOKEN_2", 1), ("SECRET_TOKEN_3", 0)] {
        let archived: Vec<serde_json::Value> = reqwest::Client::new()
            .get(format!("{api}/list_archived"))
            .bearer_auth(token)
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;
        assert_eq!(archived.len(), listed, "{token}: {archived:?}");
    }
    let (status, body) = delete("SECRET_TOKEN_2", "").await?;
    assert_eq!(status, 200, "{body}");
    let left: bool =
        sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM workspace WHERE id = 'test-workspace')")
            .fetch_one(&db)
            .await?;
    assert!(!left);

    #[cfg(all(feature = "enterprise", feature = "private"))]
    {
        let (email, parameters): (Option<String>, serde_json::Value) = sqlx::query_as(
            "SELECT email, parameters FROM audit_partitioned
             WHERE workspace_id = 'admins' AND operation = 'workspaces.delete'
               AND resource = 'test-workspace'",
        )
        .fetch_one(&db)
        .await?;
        assert_eq!(email.as_deref(), Some("test2@windmill.dev"));
        for (key, value) in [
            ("name", "test-workspace"),
            ("owner", "test-user"),
            ("archived", "true"),
            ("plan", "team_canceled"),
            ("members", "3"),
            ("as_workspace_admin", "true"),
        ] {
            assert_eq!(parameters[key], value, "{key} in {parameters}");
        }
    }
    Ok(())
}
