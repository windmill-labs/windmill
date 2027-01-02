//! Deleting one's own account on the shared cloud (`CLOUD_HOSTED`).
//!
//! One test in its own binary on purpose: `CLOUD_HOSTED` is read once into a
//! `lazy_static`, so it must be set before anything reads it and cannot be unset for a
//! sibling test in the same process.

use sqlx::{Pool, Postgres};
use windmill_test_utils::*;

#[sqlx::test(fixtures("base"))]
async fn an_account_deletes_itself(db: Pool<Postgres>) -> anyhow::Result<()> {
    unsafe { std::env::set_var("CLOUD_HOSTED", "true") };
    initialize_tracing().await;
    let server = ApiServer::start(db.clone()).await?;
    let api = format!("http://localhost:{}/api/users", server.addr.port());
    let client = reqwest::Client::new();
    let delete = |token: &'static str| {
        let req = client
            .post(format!("{api}/delete_account"))
            .bearer_auth(token);
        async move {
            let resp = req.send().await?;
            anyhow::Ok((resp.status().as_u16(), resp.text().await?))
        }
    };

    // test2 is the only admin of a subscribed workspace; test-user-3 stays a mere member.
    for statement in [
        "UPDATE usr SET is_admin = (username = 'test-user-2')",
        "UPDATE workspace_settings SET plan = 'team'",
        "INSERT INTO token (token_hash, token_prefix, token, email, label, scopes)
         VALUES (encode(sha256('SCOPED_TOKEN'::bytea), 'hex'), 'SCOPED_TOK', 'SCOPED_TOKEN',
                 'test2@windmill.dev', 'scoped', ARRAY['users:write'])",
        "INSERT INTO workspace_invite (workspace_id, email, is_admin, operator)
         VALUES ('test-workspace', 'test2@windmill.dev', false, false)",
        "INSERT INTO usage (id, is_workspace, month_, usage)
         VALUES ('test2@windmill.dev', false, 1, 500)",
        "INSERT INTO folder (workspace_id, name, display_name, owners, extra_perms)
         VALUES ('test-workspace', 'shared', 'shared', ARRAY['u/test-user-2', 'u/test-user-3'],
                 '{\"u/test-user-2\": true}')",
    ] {
        sqlx::query(statement).execute(&db).await?;
    }

    let (_, body) = delete("SCOPED_TOKEN").await?;
    assert!(body.contains("unscoped token"), "{body}");
    let (status, body) = delete("SECRET_TOKEN").await?;
    assert_eq!(status, 400, "a superadmin: {body}");

    let preview: serde_json::Value = client
        .get(format!("{api}/account_deletion_preview"))
        .bearer_auth("SECRET_TOKEN_2")
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    assert_eq!(
        preview,
        serde_json::json!([{
            "id": "test-workspace", "name": "test-workspace", "archived": false,
            "other_members": 2, "other_admins": 0, "paid_plan": "subscription"
        }])
    );
    let (status, body) = delete("SECRET_TOKEN_2").await?;
    assert_eq!(status, 400, "the only admin of a paying workspace: {body}");
    assert!(body.contains("test-workspace"), "{body}");

    sqlx::query(
        "UPDATE workspace SET is_fork = true, owner = 'test2@windmill.dev'
         WHERE id = 'test-workspace'",
    )
    .execute(&db)
    .await?;
    let (status, body) = delete("SECRET_TOKEN_2").await?;
    assert_eq!(
        status, 400,
        "an owned fork with its own subscription: {body}"
    );

    for statement in [
        "UPDATE usr SET is_admin = true WHERE username = 'test-user'",
        "UPDATE password SET disabled = true WHERE email = 'test@windmill.dev'",
    ] {
        sqlx::query(statement).execute(&db).await?;
    }
    let (status, body) = delete("SECRET_TOKEN_2").await?;
    assert_eq!(status, 400, "the other admin cannot log in: {body}");

    sqlx::query("UPDATE password SET disabled = false WHERE email = 'test@windmill.dev'")
        .execute(&db)
        .await?;
    let (status, body) = delete("SECRET_TOKEN_2").await?;
    assert_eq!(
        status, 200,
        "another admin can take over the billing: {body}"
    );

    for table in ["password", "usr", "token", "workspace_invite"] {
        let left: i64 = sqlx::query_scalar(&format!(
            "SELECT count(*) FROM {table} WHERE email = 'test2@windmill.dev'"
        ))
        .fetch_one(&db)
        .await?;
        assert_eq!(left, 0, "{table}");
    }
    let (owners, extra_perms): (Vec<String>, serde_json::Value) =
        sqlx::query_as("SELECT owners, extra_perms FROM folder WHERE name = 'shared'")
            .fetch_one(&db)
            .await?;
    assert_eq!(owners, ["u/test-user-3"], "a freed username grants nothing");
    assert_eq!(extra_perms, serde_json::json!({}));
    let usage: i32 = sqlx::query_scalar("SELECT usage FROM usage WHERE id = 'test2@windmill.dev'")
        .fetch_one(&db)
        .await?;
    assert_eq!(usage, 500, "signing up again must not renew the free quota");
    let members: i64 =
        sqlx::query_scalar("SELECT count(*) FROM usr WHERE workspace_id = 'test-workspace'")
            .fetch_one(&db)
            .await?;
    assert_eq!(members, 2, "the other members stay");
    Ok(())
}
