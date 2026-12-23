use serde_json::json;
use sqlx::{Pool, Postgres};

use windmill_test_utils::*;

fn user_url(port: u16, endpoint: &str, name: &str) -> String {
    format!("http://localhost:{port}/api/w/test-workspace/users/{endpoint}/{name}")
}

fn client() -> reqwest::Client {
    reqwest::Client::new()
}

fn authed(builder: reqwest::RequestBuilder) -> reqwest::RequestBuilder {
    builder.header("Authorization", "Bearer SECRET_TOKEN")
}

#[sqlx::test(migrations = "../migrations", fixtures("base"))]
async fn test_user_endpoints(db: Pool<Postgres>) -> anyhow::Result<()> {
    initialize_tracing().await;
    let server = ApiServer::start(db.clone()).await?;
    let port = server.addr.port();
    let base = format!("http://localhost:{port}/api/w/test-workspace/users");

    // ===== Global (non-workspace) endpoints =====
    let global_base = format!("http://localhost:{port}/api/users");

    // --- global whoami ---
    let resp = authed(client().get(format!("{global_base}/whoami")))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 200);
    let body = resp.json::<serde_json::Value>().await?;
    assert_eq!(body["email"], "test@windmill.dev");

    // --- get_email ---
    let resp = authed(client().get(format!("{global_base}/email")))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 200);
    let email = resp.text().await?;
    assert_eq!(email, "test@windmill.dev");

    // --- exists_email ---
    let resp = authed(client().get(format!("{global_base}/exists/test@windmill.dev")))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 200);
    assert_eq!(resp.json::<bool>().await?, true);

    let resp = authed(client().get(format!("{global_base}/exists/nonexistent@windmill.dev")))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 200);
    assert_eq!(resp.json::<bool>().await?, false);

    // --- list_as_super_admin ---
    let resp = authed(client().get(format!("{global_base}/list_as_super_admin")))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 200);
    let list = resp.json::<Vec<serde_json::Value>>().await?;
    assert!(!list.is_empty());

    // --- tokens/list ---
    let resp = authed(client().get(format!("{global_base}/tokens/list")))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 200);
    resp.json::<Vec<serde_json::Value>>().await?;

    // --- tokens/create ---
    let resp = authed(client().post(format!("{global_base}/tokens/create")))
        .json(&json!({"label": "test-token"}))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 201);
    let new_token = resp.text().await?;
    assert!(!new_token.is_empty());

    let token_prefix = &new_token[..std::cmp::min(new_token.len(), 10)];

    // --- tokens/update_scopes (set explicit scopes) ---
    let resp = authed(client().post(format!("{global_base}/tokens/update_scopes/{token_prefix}")))
        .json(&json!({"scopes": ["jobs:run:scripts"]}))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 200, "update_scopes: {}", resp.text().await?);

    // Verify via tokens/list that scopes were applied.
    let resp = authed(client().get(format!("{global_base}/tokens/list")))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 200);
    let tokens = resp.json::<Vec<serde_json::Value>>().await?;
    let updated = tokens
        .iter()
        .find(|t| t["token_prefix"] == *token_prefix)
        .expect("token in list");
    assert_eq!(updated["scopes"], json!(["jobs:run:scripts"]));

    // --- tokens/update_scopes (clear scopes via null = full access) ---
    let resp = authed(client().post(format!("{global_base}/tokens/update_scopes/{token_prefix}")))
        .json(&json!({"scopes": null}))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 200);

    // --- tokens/update_scopes on nonexistent prefix returns 404 ---
    let resp = authed(client().post(format!("{global_base}/tokens/update_scopes/zzznotreal")))
        .json(&json!({"scopes": ["jobs:run:scripts"]}))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 404);

    // --- tokens/delete ---
    let resp = authed(client().delete(format!("{global_base}/tokens/delete/{token_prefix}")))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 200, "delete token: {}", resp.text().await?);

    // --- list_invites ---
    let resp = authed(client().get(format!("{global_base}/list_invites")))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 200);
    resp.json::<Vec<serde_json::Value>>().await?;

    // --- username_info ---
    let resp = authed(client().get(format!("{global_base}/username_info/test@windmill.dev")))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 200);
    let body = resp.json::<serde_json::Value>().await?;
    assert_eq!(body["username"], "test-user");

    // --- global usage ---
    let resp = authed(client().get(format!("{global_base}/usage")))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 200);

    // --- tutorial_progress (get, then set, then get again) ---
    let resp = authed(client().get(format!("{global_base}/tutorial_progress")))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 200);
    resp.json::<serde_json::Value>().await?;

    let resp = authed(client().post(format!("{global_base}/tutorial_progress")))
        .json(&json!({"progress": 42, "skipped_all": false}))
        .send()
        .await
        .unwrap();
    assert_eq!(
        resp.status(),
        200,
        "set tutorial_progress: {}",
        resp.text().await?
    );

    let resp = authed(client().get(format!("{global_base}/tutorial_progress")))
        .send()
        .await
        .unwrap();
    let body = resp.json::<serde_json::Value>().await?;
    assert_eq!(body["progress"], 42);

    // --- global update user ---
    let resp = authed(client().post(format!("{global_base}/update/test2@windmill.dev")))
        .json(&json!({"name": "Updated Test User 2"}))
        .send()
        .await
        .unwrap();
    assert_eq!(
        resp.status(),
        200,
        "global update user: {}",
        resp.text().await?
    );

    // --- setpassword (EE-gated in OSS) ---
    let resp = authed(client().post(format!("{global_base}/setpassword")))
        .json(&json!({"password": "new-test-password-123"}))
        .send()
        .await
        .unwrap();
    assert!(
        resp.status() == 200 || resp.status() == 500,
        "setpassword: unexpected status {}",
        resp.status()
    );

    // --- all_runnables ---
    let resp = authed(client().get(format!("{global_base}/all_runnables")))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 200);
    resp.json::<Vec<serde_json::Value>>().await?;

    // --- onboarding (EE-gated in OSS) ---
    let resp = authed(client().post(format!("{global_base}/onboarding")))
        .json(&json!({"touch_point": "test", "use_case": "testing"}))
        .send()
        .await
        .unwrap();
    assert!(
        resp.status() == 200 || resp.status() == 500,
        "onboarding: unexpected status {}",
        resp.status()
    );

    // --- decline_invite (no pending invite, but endpoint should handle gracefully) ---
    let resp = authed(client().post(format!("{global_base}/decline_invite")))
        .json(&json!({"workspace_id": "nonexistent-ws"}))
        .send()
        .await
        .unwrap();
    assert!(
        resp.status() == 200 || resp.status() == 404,
        "decline_invite: unexpected status {}",
        resp.status()
    );

    // --- auth: is_first_time_setup (unauthed) ---
    let resp = client()
        .get(format!(
            "http://localhost:{port}/api/auth/is_first_time_setup"
        ))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 200);
    let is_first = resp.json::<bool>().await?;
    assert_eq!(is_first, false);

    // --- auth: is_smtp_configured (unauthed) ---
    let resp = client()
        .get(format!(
            "http://localhost:{port}/api/auth/is_smtp_configured"
        ))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 200);
    resp.json::<bool>().await?;

    // --- create user (global, EE-gated in OSS) ---
    let resp = authed(client().post(format!("{global_base}/create")))
        .json(&json!({
            "email": "newglobaluser@windmill.dev",
            "password": "test-password-123",
            "super_admin": false,
            "name": "New Global User"
        }))
        .send()
        .await
        .unwrap();
    let create_status = resp.status();
    assert!(
        create_status == 201 || create_status == 500,
        "create user: unexpected status {}",
        create_status
    );

    if create_status == 201 {
        // --- rename user (only if create succeeded / EE) ---
        let resp =
            authed(client().post(format!("{global_base}/rename/newglobaluser@windmill.dev")))
                .json(&json!({"new_username": "renamed_user"}))
                .send()
                .await
                .unwrap();
        assert_eq!(resp.status(), 200, "rename user: {}", resp.text().await?);

        // --- global delete user ---
        let resp =
            authed(client().delete(format!("{global_base}/delete/newglobaluser@windmill.dev")))
                .send()
                .await
                .unwrap();
        assert_eq!(
            resp.status(),
            200,
            "global delete user: {}",
            resp.text().await?
        );
    }

    // ===== Auth (unauthed) endpoints =====
    let auth_base = format!("http://localhost:{port}/api/auth");

    // --- login (will fail: password hash in fixture is fake) ---
    // An unparseable stored hash must read as a failed login, not as a server error
    // relaying the hash parser's message to an unauthenticated caller.
    let resp = client()
        .post(format!("{auth_base}/login"))
        .json(&json!({"email": "test@windmill.dev", "password": "wrong-password"}))
        .send()
        .await
        .unwrap();
    assert_eq!(
        resp.status(),
        400,
        "login: unexpected status {}",
        resp.status()
    );

    // --- logout (POST, with auth token) ---
    let resp = authed(client().post(format!("{auth_base}/logout")))
        .send()
        .await
        .unwrap();
    assert!(
        resp.status() == 200 || resp.status() == 303,
        "logout POST: unexpected status {}",
        resp.status()
    );

    // --- logout (GET, with auth token) ---
    let resp = authed(client().get(format!("{auth_base}/logout")))
        .send()
        .await
        .unwrap();
    assert!(
        resp.status() == 200 || resp.status() == 303,
        "logout GET: unexpected status {}",
        resp.status()
    );

    // --- request_password_reset (returns 400 if SMTP not configured) ---
    let resp = client()
        .post(format!("{auth_base}/request_password_reset"))
        .json(&json!({"email": "test@windmill.dev"}))
        .send()
        .await
        .unwrap();
    assert!(
        resp.status() == 200 || resp.status() == 400,
        "request_password_reset: unexpected status {}",
        resp.status()
    );

    // --- reset_password (EE-gated, invalid token) ---
    let resp = client()
        .post(format!("{auth_base}/reset_password"))
        .json(&json!({"token": "invalid-token", "new_password": "new-pass"}))
        .send()
        .await
        .unwrap();
    assert!(
        resp.status() == 400 || resp.status() == 500,
        "reset_password: unexpected status {}",
        resp.status()
    );

    // ===== Workspace-scoped endpoints =====

    // --- whoami ---
    let resp = authed(client().get(format!("{base}/whoami")))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 200);
    let body = resp.json::<serde_json::Value>().await?;
    assert_eq!(body["username"], "test-user");
    assert_eq!(body["email"], "test@windmill.dev");
    assert_eq!(body["is_admin"], true);

    // --- list ---
    let resp = authed(client().get(format!("{base}/list")))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 200);
    let list = resp.json::<Vec<serde_json::Value>>().await?;
    assert!(!list.is_empty());
    assert!(list.iter().any(|u| u["username"] == "test-user"));

    // --- list_usernames ---
    let resp = authed(client().get(format!("{base}/list_usernames")))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 200);
    let usernames = resp.json::<Vec<String>>().await?;
    assert!(usernames.contains(&"test-user".to_string()));

    // --- get ---
    let resp = authed(client().get(user_url(port, "get", "test-user")))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 200);
    let body = resp.json::<serde_json::Value>().await?;
    assert_eq!(body["username"], "test-user");

    // --- whois ---
    let resp = authed(client().get(user_url(port, "whois", "test-user")))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 200);
    let body = resp.json::<serde_json::Value>().await?;
    assert_eq!(body["username"], "test-user");

    // --- username_to_email ---
    let resp = authed(client().get(user_url(port, "username_to_email", "test-user")))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 200);
    let email = resp.text().await?;
    assert_eq!(email, "test@windmill.dev");

    // --- exists ---
    let resp = authed(client().post(format!("{base}/exists")))
        .json(&json!({"username": "test-user"}))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 200);
    assert_eq!(resp.json::<bool>().await?, true);

    let resp = authed(client().post(format!("{base}/exists")))
        .json(&json!({"username": "nonexistent"}))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 200);
    assert_eq!(resp.json::<bool>().await?, false);

    // --- list_usage ---
    let resp = authed(client().get(format!("{base}/list_usage")))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 200);
    resp.json::<Vec<serde_json::Value>>().await?;

    // --- is_owner ---
    let resp = authed(client().get(format!(
        "http://localhost:{port}/api/w/test-workspace/users/is_owner/u/test-user/test"
    )))
    .send()
    .await
    .unwrap();
    assert_eq!(resp.status(), 200);

    // --- update (make non-admin, then revert) ---
    let resp = authed(client().post(user_url(port, "update", "test-user")))
        .json(&json!({"is_admin": false}))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 200, "update user: {}", resp.text().await?);

    // revert back to admin
    let resp = authed(client().post(user_url(port, "update", "test-user")))
        .json(&json!({"is_admin": true}))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 200);

    // --- delete workspace user (admin deletes test-user-2) ---
    let resp = authed(client().delete(user_url(port, "delete", "test-user-2")))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 200, "delete user: {}", resp.text().await?);

    // verify deleted
    let resp = authed(client().get(format!("{base}/list_usernames")))
        .send()
        .await
        .unwrap();
    let usernames = resp.json::<Vec<String>>().await?;
    assert!(!usernames.contains(&"test-user-2".to_string()));

    // --- leave workspace (test-user-3 leaves voluntarily) ---
    let resp = client()
        .post(format!("{base}/leave"))
        .header("Authorization", "Bearer SECRET_TOKEN_3")
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 200, "leave: {}", resp.text().await?);

    // verify left
    let resp = authed(client().get(format!("{base}/list_usernames")))
        .send()
        .await
        .unwrap();
    let usernames = resp.json::<Vec<String>>().await?;
    assert!(!usernames.contains(&"test-user-3".to_string()));

    Ok(())
}

#[sqlx::test(migrations = "../migrations", fixtures("base"))]
async fn test_list_addable_instance_users(db: Pool<Postgres>) -> anyhow::Result<()> {
    initialize_tracing().await;
    let server = ApiServer::start(db.clone()).await?;
    let port = server.addr.port();
    let base = format!("http://localhost:{port}/api/w/test-workspace/users/list_addable");

    // The three fixture accounts are all members of test-workspace already.
    sqlx::query(
        "INSERT INTO password(email, password_hash, login_type, verified, username, disabled) VALUES
         ('addable@windmill.dev', 'x', 'password', true, 'addable-user', false),
         ('with_underscore@windmill.dev', 'x', 'password', true, 'underscored', false),
         ('gone@windmill.dev', 'x', 'password', true, 'gone-user', true)"
    )
    .execute(&db)
    .await?;
    sqlx::query(
        "INSERT INTO usr(workspace_id, email, username, is_admin, role, is_service_account)
         VALUES ('test-workspace', 'sa@creator.test-workspace.sa.wm.dev', 'sa', false, 'User', true)"
    )
    .execute(&db)
    .await?;

    let emails = |query: &str| {
        let url = format!("{base}?{query}");
        async move {
            let resp = authed(client().get(url)).send().await.unwrap();
            assert_eq!(resp.status(), 200);
            resp.json::<Vec<serde_json::Value>>()
                .await
                .unwrap()
                .into_iter()
                .map(|u| u["email"].as_str().unwrap().to_string())
                .collect::<Vec<_>>()
        }
    };

    // Members, disabled accounts and service accounts are all out; a service account has no
    // `password` row at all, so it can never reach the picker.
    assert_eq!(
        emails("").await,
        vec![
            "addable@windmill.dev",
            // seeded by the migrations, not a member of test-workspace
            "admin@windmill.dev",
            "with_underscore@windmill.dev"
        ]
    );

    // The exclusions are part of the query, so the limit counts addable accounts only — a
    // workspace whose members sort first must not swallow the whole page.
    assert_eq!(emails("per_page=1").await, vec!["addable@windmill.dev"]);

    // Search matches the instance username as well as the email.
    assert_eq!(
        emails("search=addable-user").await,
        vec!["addable@windmill.dev"]
    );

    // Wildcards in the search are matched literally rather than expanded.
    assert_eq!(
        emails("search=_").await,
        vec!["with_underscore@windmill.dev"]
    );
    assert!(emails("search=%25").await.is_empty());

    // Listing instance-wide accounts is superadmin-only, workspace admin is not enough.
    let resp = client()
        .get(&base)
        .header("Authorization", "Bearer SECRET_TOKEN_3")
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 401);

    Ok(())
}

#[sqlx::test(migrations = "../migrations", fixtures("base"))]
async fn test_change_user_email(db: Pool<Postgres>) -> anyhow::Result<()> {
    initialize_tracing().await;
    let server = ApiServer::start(db.clone()).await?;
    let port = server.addr.port();
    let global_base = format!("http://localhost:{port}/api/users");

    let change_email = |email: &str, new_email: &str| {
        authed(client().post(format!("{global_base}/change_email/{email}")))
            .json(&json!({ "new_email": new_email }))
            .send()
    };

    sqlx::query!("UPDATE password SET username = 'test-user-2' WHERE email = 'test2@windmill.dev'")
        .execute(&db)
        .await?;
    sqlx::query!("UPDATE workspace SET owner = 'test2@windmill.dev' WHERE id = 'test-workspace'")
        .execute(&db)
        .await?;
    // A user whose username is their email is stored as the bare address in `permissioned_as` and
    // in an app's policy, rather than as `u/{username}`.
    sqlx::query!(
        "INSERT INTO schedule(workspace_id, path, edited_by, schedule, timezone, enabled, script_path, is_flow, args, email, permissioned_as)
         VALUES ('test-workspace', 'u/test-user-2/sched', 'test-user-2', '0 0 1 1 *', 'UTC', false, 'u/test-user-2/s', false, '{}'::json, 'test2@windmill.dev', 'test2@windmill.dev')"
    )
    .execute(&db)
    .await?;
    sqlx::query!(
        "INSERT INTO app(workspace_id, path, summary, policy, versions)
         VALUES ('test-workspace', 'u/test-user-2/app', '', '{\"on_behalf_of\": \"test2@windmill.dev\", \"on_behalf_of_email\": \"test2@windmill.dev\"}'::jsonb, '{}')"
    )
    .execute(&db)
    .await?;
    sqlx::query!(
        "INSERT INTO folder(workspace_id, name, display_name, owners, extra_perms, default_permissioned_as)
         VALUES ('test-workspace', 'fold', 'fold', '{}', '{}'::jsonb,
                 '[{\"path_glob\": \"a/**\", \"permissioned_as\": \"u/other\"}, {\"path_glob\": \"**\", \"permissioned_as\": \"test2@windmill.dev\"}]'::jsonb)"
    )
    .execute(&db)
    .await?;

    let resp = change_email("test2@windmill.dev", "renamed@windmill.dev")
        .await
        .unwrap();
    assert_eq!(resp.status(), 200, "change_email: {}", resp.text().await?);

    // The account row is moved, not recreated, so the instance-wide username and the workspace
    // membership follow the new address.
    let username =
        sqlx::query_scalar!("SELECT username FROM password WHERE email = 'renamed@windmill.dev'")
            .fetch_one(&db)
            .await?;
    assert_eq!(username.as_deref(), Some("test-user-2"));

    let workspaces =
        sqlx::query_scalar!("SELECT workspace_id FROM usr WHERE email = 'renamed@windmill.dev'")
            .fetch_all(&db)
            .await?;
    assert_eq!(workspaces, vec!["test-workspace".to_string()]);

    let owner = sqlx::query_scalar!("SELECT owner FROM workspace WHERE id = 'test-workspace'")
        .fetch_one(&db)
        .await?;
    assert_eq!(owner, "renamed@windmill.dev");

    // A `permissioned_as` (or app policy) holding the bare address is the sole identity reference
    // those rows have: left stale, the schedule tick and the deployed app run as an account that no
    // longer exists.
    let permissioned_as = sqlx::query_scalar!(
        "SELECT permissioned_as FROM schedule WHERE path = 'u/test-user-2/sched'"
    )
    .fetch_one(&db)
    .await?;
    assert_eq!(permissioned_as, "renamed@windmill.dev");

    let policy = sqlx::query_scalar!(
        "SELECT policy::text FROM app WHERE path = 'u/test-user-2/app' AND workspace_id = 'test-workspace'"
    )
    .fetch_one(&db)
    .await?
    .unwrap_or_default();
    assert!(
        !policy.contains("test2@windmill.dev") && policy.contains("renamed@windmill.dev"),
        "app policy should carry only the new address: {policy}"
    );

    // The rules keep their order, since the folder resolver takes the first glob that matches.
    let rules = sqlx::query_scalar!(
        "SELECT default_permissioned_as::text FROM folder WHERE workspace_id = 'test-workspace' AND name = 'fold'"
    )
    .fetch_one(&db)
    .await?
    .unwrap_or_default();
    let rules: serde_json::Value = serde_json::from_str(&rules)?;
    assert_eq!(rules[0]["permissioned_as"], "u/other");
    assert_eq!(rules[1]["permissioned_as"], "renamed@windmill.dev");

    let old_rows =
        sqlx::query_scalar!("SELECT COUNT(*) FROM password WHERE email = 'test2@windmill.dev'")
            .fetch_one(&db)
            .await?;
    assert_eq!(old_rows, Some(0));

    // Moving onto an address that already has an account would merge two identities. Login
    // lowercases what it is given, so a case-only difference collides just the same.
    let resp = change_email("test3@windmill.dev", "renamed@windmill.dev")
        .await
        .unwrap();
    assert_eq!(resp.status(), 400);

    sqlx::query!(
        "UPDATE password SET email = 'Legacy@windmill.dev' WHERE email = 'renamed@windmill.dev'"
    )
    .execute(&db)
    .await?;
    let resp = change_email("test3@windmill.dev", "legacy@windmill.dev")
        .await
        .unwrap();
    assert_eq!(resp.status(), 400);

    let resp = change_email("test3@windmill.dev", "not-an-email")
        .await
        .unwrap();
    assert_eq!(resp.status(), 400);

    let resp = change_email("nobody@windmill.dev", "somebody@windmill.dev")
        .await
        .unwrap();
    assert_eq!(resp.status(), 404);

    // Moving your own account would leave your cached identity pointing at a deleted address.
    let resp = change_email("test@windmill.dev", "self@windmill.dev")
        .await
        .unwrap();
    assert_eq!(resp.status(), 400);

    // Only super admins may move an account.
    let resp = client()
        .post(format!("{global_base}/change_email/test3@windmill.dev"))
        .header("Authorization", "Bearer SECRET_TOKEN_3")
        .json(&json!({ "new_email": "hijacked@windmill.dev" }))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 401);

    Ok(())
}

/// A superadmin acting outside every workspace has no username of their own, so their runnables
/// name them by their address — and an address may contain a `/`, which every reader of a
/// principal splits on. Moving such an account has to leave behind the form that decodes back to
/// them rather than one that reads as a group.
#[sqlx::test(migrations = "../migrations", fixtures("base"))]
async fn test_change_user_email_to_slash_address(db: Pool<Postgres>) -> anyhow::Result<()> {
    initialize_tracing().await;
    let server = ApiServer::start(db.clone()).await?;
    let global_base = format!("http://localhost:{}/api/users", server.addr.port());

    sqlx::query!(
        "INSERT INTO password(email, password_hash, login_type, super_admin, verified, name)
         VALUES ('ext@windmill.dev', 'not-a-real-hash', 'password', true, true, 'Ext')"
    )
    .execute(&db)
    .await?;
    sqlx::query!(
        "INSERT INTO script (workspace_id, path, hash, content, summary, description, language, created_by, created_at, on_behalf_of)
         VALUES ('test-workspace', 'u/test-user/s', 93001, 'def main(): pass', '', '', 'python3', 'test-user', NOW(), 'ext@windmill.dev')"
    )
    .execute(&db)
    .await?;

    // The principal follows the address, and a job row carries it in a narrower column than the
    // runnable does, so a move that would make it unenqueueable is refused rather than silently
    // leaving runnables that look configured and cannot start.
    let resp = authed(client().post(format!("{global_base}/change_email/ext@windmill.dev")))
        .json(&json!({ "new_email": "a-very-long-superadmin-address-for-this-test@windmill.dev" }))
        .send()
        .await?;
    let status = resp.status();
    let body = resp.text().await?;
    assert_eq!(status, 400, "{body}");
    assert!(body.contains("characters a job can carry"), "{body}");

    let resp = authed(client().post(format!("{global_base}/change_email/ext@windmill.dev")))
        .json(&json!({ "new_email": "ops/alice@windmill.dev" }))
        .send()
        .await?;
    assert_eq!(resp.status(), 200, "change_email: {}", resp.text().await?);

    assert_eq!(
        sqlx::query_scalar!(
            "SELECT on_behalf_of FROM script WHERE path = 'u/test-user/s' AND workspace_id = 'test-workspace'"
        )
        .fetch_one(&db)
        .await?
        .as_deref(),
        Some("u/ops/alice@windmill.dev"),
        "left bare, the new address would come back as group 'alice@windmill.dev'"
    );

    Ok(())
}

/// A group's synthetic address (`group-{name}@windmill.dev`) can also be a real user's, and a
/// runnable configured for the *group* carries that address next to `g/{name}`. Moving the
/// colliding user's account must leave it alone: rewriting one half of the pair would leave it
/// naming two different people, which the deploy path rejects.
#[sqlx::test(migrations = "../migrations", fixtures("base"))]
async fn test_change_user_email_leaves_group_identities(db: Pool<Postgres>) -> anyhow::Result<()> {
    initialize_tracing().await;
    let server = ApiServer::start(db.clone()).await?;
    let global_base = format!("http://localhost:{}/api/users", server.addr.port());

    sqlx::query!(
        "UPDATE password SET email = 'group-ops@windmill.dev' WHERE email = 'test2@windmill.dev'"
    )
    .execute(&db)
    .await?;
    sqlx::query!(
        "UPDATE usr SET email = 'group-ops@windmill.dev' WHERE email = 'test2@windmill.dev'"
    )
    .execute(&db)
    .await?;
    sqlx::query!(
        "INSERT INTO group_(workspace_id, name, summary, extra_perms) VALUES ('test-workspace', 'ops', '', '{}')"
    )
    .execute(&db)
    .await?;

    // An email change never moves a username, so the principal these rows hold stays put. What
    // moves is the address beside it — kept for the workers that still read it — and in every
    // pair a group-owned identity keeps the group's synthetic address even though a real account
    // now holds it: rewriting one half leaves the pair naming two accounts.
    sqlx::query!(
        "INSERT INTO app(workspace_id, path, summary, policy, versions)
         VALUES ('test-workspace', 'u/test-user/g', '', '{\"on_behalf_of\": \"g/ops\", \"on_behalf_of_email\": \"group-ops@windmill.dev\"}'::jsonb, '{}'),
                ('test-workspace', 'u/test-user/u', '', '{\"on_behalf_of\": \"u/test-user-2\", \"on_behalf_of_email\": \"group-ops@windmill.dev\"}'::jsonb, '{}')"
    )
    .execute(&db)
    .await?;

    sqlx::query!(
        "INSERT INTO script (workspace_id, path, hash, content, summary, description, language, created_by, created_at, on_behalf_of, on_behalf_of_email)
         VALUES ('test-workspace', 'u/test-user/sg', 95001, 'def main(): pass', '', '', 'python3', 'test-user', NOW(), 'g/ops', 'group-ops@windmill.dev'),
                ('test-workspace', 'u/test-user/su', 95002, 'def main(): pass', '', '', 'python3', 'test-user', NOW(), 'u/test-user-2', 'group-ops@windmill.dev')"
    )
    .execute(&db)
    .await?;

    sqlx::query!(
        "INSERT INTO draft(workspace_id, path, typ, value, email)
         VALUES ('test-workspace', 'u/test-user/dg', 'script', '{\"on_behalf_of\": \"g/ops\", \"on_behalf_of_email\": \"group-ops@windmill.dev\"}'::json, 'test@windmill.dev'),
                ('test-workspace', 'u/test-user/du', 'script', '{\"on_behalf_of\": \"u/test-user-2\", \"on_behalf_of_email\": \"group-ops@windmill.dev\"}'::json, 'test@windmill.dev')"
    )
    .execute(&db)
    .await?;

    let resp = authed(client().post(format!("{global_base}/change_email/group-ops@windmill.dev")))
        .json(&json!({ "new_email": "renamed@windmill.dev" }))
        .send()
        .await?;
    assert_eq!(resp.status(), 200, "change_email: {}", resp.text().await?);

    let apps = sqlx::query!(
        "SELECT path, policy->>'on_behalf_of_email' AS email FROM app WHERE workspace_id = 'test-workspace' ORDER BY path"
    )
    .fetch_all(&db)
    .await?;
    assert_eq!(
        apps.iter()
            .map(|r| (r.path.as_str(), r.email.as_deref()))
            .collect::<Vec<_>>(),
        vec![
            ("u/test-user/g", Some("group-ops@windmill.dev")),
            ("u/test-user/u", Some("renamed@windmill.dev")),
        ],
        "the group-owned app keeps the group's address; the user-owned one moves"
    );

    let scripts = sqlx::query!(
        "SELECT path, on_behalf_of_email AS email FROM script WHERE workspace_id = 'test-workspace' AND path LIKE 'u/test-user/s%' ORDER BY path"
    )
    .fetch_all(&db)
    .await?;
    assert_eq!(
        scripts
            .iter()
            .map(|r| (r.path.as_str(), r.email.as_deref()))
            .collect::<Vec<_>>(),
        vec![
            ("u/test-user/sg", Some("group-ops@windmill.dev")),
            ("u/test-user/su", Some("renamed@windmill.dev")),
        ],
        "the group-owned script keeps the group's address; the user-owned one moves"
    );

    let drafts = sqlx::query!(
        "SELECT path, value->>'on_behalf_of_email' AS email, value->>'on_behalf_of' AS principal FROM draft WHERE workspace_id = 'test-workspace' ORDER BY path"
    )
    .fetch_all(&db)
    .await?;
    assert_eq!(
        drafts
            .iter()
            .map(|r| (r.path.as_str(), r.principal.as_deref(), r.email.as_deref()))
            .collect::<Vec<_>>(),
        vec![
            (
                "u/test-user/dg",
                Some("g/ops"),
                Some("group-ops@windmill.dev")
            ),
            (
                "u/test-user/du",
                Some("u/test-user-2"),
                Some("renamed@windmill.dev")
            ),
        ],
        "a draft's pair moves as a whole or not at all — either half left behind is a 400 on deploy"
    );

    Ok(())
}

/// An address with no `password` row can own a draft, and the account paths carry the delete and
/// rename that no foreign key does any more.
#[sqlx::test(migrations = "../migrations", fixtures("base"))]
async fn test_drafts_follow_their_owner_without_a_fkey(db: Pool<Postgres>) -> anyhow::Result<()> {
    initialize_tracing().await;
    let server = ApiServer::start(db.clone()).await?;
    let port = server.addr.port();
    let global_base = format!("http://localhost:{port}/api/users");

    // The destination of the rename below already holds a draft of the same item — it belongs to
    // an accountless principal, so `change_email`'s "address is free" check does not see it.
    sqlx::query!(
        "INSERT INTO draft(workspace_id, path, typ, value, email) VALUES
            ('test-workspace', 'u/ext/s', 'script', '{}'::json, 'ext-jwt@windmill.dev'),
            ('test-workspace', 'u/two/s', 'script', '{\"summary\": \"moving\"}'::json, 'test2@windmill.dev'),
            ('test-workspace', 'u/two/s', 'script', '{\"summary\": \"displaced\"}'::json, 'renamed@windmill.dev'),
            ('test-workspace', 'u/three/s', 'script', '{}'::json, 'test3@windmill.dev')"
    )
    .execute(&db)
    .await?;

    // A null username is how the legacy workspace-level row is encoded, so an owner nobody can
    // name must be absent from the owner circles rather than pose as one.
    let resp = authed(client().get(format!(
        "http://localhost:{port}/api/w/test-workspace/drafts/list?all_users=true"
    )))
    .send()
    .await
    .unwrap();
    assert_eq!(resp.status(), 200);
    let listed = resp.json::<serde_json::Value>().await?;
    let ext = listed
        .as_array()
        .unwrap()
        .iter()
        .find(|d| d["path"] == "u/ext/s")
        .expect("the accountless owner's draft is listed");
    assert_eq!(ext.get("draft_users"), None);

    let resp = authed(client().post(format!("{global_base}/change_email/test2@windmill.dev")))
        .json(&json!({ "new_email": "renamed@windmill.dev" }))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 200, "change_email: {}", resp.text().await?);
    let moved = sqlx::query!(
        "SELECT email, value->>'summary' AS summary FROM draft WHERE path = 'u/two/s'"
    )
    .fetch_all(&db)
    .await?;
    assert_eq!(
        moved
            .iter()
            .map(|r| (r.email.as_deref(), r.summary.as_deref()))
            .collect::<Vec<_>>(),
        vec![(Some("renamed@windmill.dev"), Some("moving"))],
        "the moving account's draft wins the unique index it now collides on"
    );

    let resp = authed(client().delete(format!("{global_base}/delete/test3@windmill.dev")))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 200, "delete_user: {}", resp.text().await?);
    let remaining = sqlx::query_scalar!("SELECT path FROM draft ORDER BY path")
        .fetch_all(&db)
        .await?;
    assert_eq!(
        remaining,
        vec!["u/ext/s".to_string(), "u/two/s".to_string()],
        "the deleted account's draft goes, the accountless owner's stays"
    );

    Ok(())
}

#[sqlx::test(migrations = "../migrations", fixtures("base"))]
async fn test_impersonation_session_is_never_refreshed(db: Pool<Postgres>) -> anyhow::Result<()> {
    initialize_tracing().await;
    let server = ApiServer::start(db.clone()).await?;
    let base = format!("http://localhost:{}/api/users", server.addr.port());
    let get = |token: &'static str, path: &str| {
        client()
            .get(format!("{base}/{path}"))
            .header("Authorization", format!("Bearer {token}"))
            .send()
    };

    sqlx::query(
        "INSERT INTO token (token_hash, token_prefix, email, label, expiration)
         VALUES (encode(sha256('IMPERSONATION_TOKEN'::bytea), 'hex'), 'IMPERSONAT',
                 'test2@windmill.dev', 'impersonation:test@windmill.dev', now() + interval '1 day')",
    )
    .execute(&db)
    .await?;
    let refused = get("IMPERSONATION_TOKEN", "refresh_token").await?;
    assert_eq!(refused.status(), 400);
    assert!(refused.headers().get("set-cookie").is_none());
    assert!(refused.text().await?.contains("not a session"));

    // Once the row is gone, as when the monitor sweeps an expired one, the auth cache still
    // accepts the token for a while.
    sqlx::query("DELETE FROM token WHERE label LIKE 'impersonation:%'")
        .execute(&db)
        .await?;
    assert_eq!(get("IMPERSONATION_TOKEN", "whoami").await?.status(), 200);
    let refused = get("IMPERSONATION_TOKEN", "refresh_token").await?;
    assert_eq!(refused.status(), 400);
    assert!(refused.headers().get("set-cookie").is_none());
    assert!(refused.text().await?.contains("not a session"));

    let sessions: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM token WHERE email = 'test2@windmill.dev' AND label = 'session'",
    )
    .fetch_one(&db)
    .await?;
    assert_eq!(sessions, 0);

    sqlx::query(
        "INSERT INTO token (token_hash, token_prefix, email, label, expiration)
         VALUES (encode(sha256('SESSION_TOKEN_3'::bytea), 'hex'), 'SESSION_TO',
                 'test3@windmill.dev', 'session', now() + interval '1 day')",
    )
    .execute(&db)
    .await?;
    let refreshed = get("SESSION_TOKEN_3", "refresh_token")
        .await?
        .text()
        .await?;
    assert_eq!(
        refreshed, "token refreshed",
        "an ordinary session still refreshes"
    );

    Ok(())
}

#[cfg(all(feature = "enterprise", feature = "private"))]
#[sqlx::test(migrations = "../migrations", fixtures("base"))]
async fn test_set_password_revokes_mcp_oauth_grants(db: Pool<Postgres>) -> anyhow::Result<()> {
    initialize_tracing().await;
    let server = ApiServer::start(db.clone()).await?;

    sqlx::raw_sql(
        "INSERT INTO mcp_oauth_server_client (client_id, client_name, redirect_uris)
         VALUES ('mcp-client', 'MCP client', ARRAY['http://localhost/cb']);
         INSERT INTO token (token_hash, token_prefix, email, label, expiration)
         VALUES (encode(sha256('MCP_ACCESS_TOKEN'::bytea), 'hex'), 'MCP_ACCESS', 'test2@windmill.dev',
                 'mcp-oauth-mcp-client', now() + interval '7 days'),
                (encode(sha256('OTHER_MCP_TOKEN'::bytea), 'hex'), 'OTHER_MCP_', 'test3@windmill.dev',
                 'mcp-oauth-mcp-client', now() + interval '7 days');
         INSERT INTO mcp_oauth_refresh_token
             (refresh_token, access_token_hash, client_id, user_email, workspace_id, scopes, token_family, expires_at)
         VALUES ('test2-refresh', encode(sha256('MCP_ACCESS_TOKEN'::bytea), 'hex'), 'mcp-client',
                 'test2@windmill.dev', 'test-workspace', ARRAY['mcp:all'], gen_random_uuid(), now() + interval '30 days'),
                ('test3-refresh', encode(sha256('OTHER_MCP_TOKEN'::bytea), 'hex'), 'mcp-client',
                 'test3@windmill.dev', 'test-workspace', ARRAY['mcp:all'], gen_random_uuid(), now() + interval '30 days');
         INSERT INTO mcp_oauth_server_code (code, client_id, user_email, workspace_id, scopes, redirect_uri)
         VALUES ('test2-code', 'mcp-client', 'test2@windmill.dev', 'test-workspace', ARRAY['mcp:all'],
                 'http://localhost/cb');",
    )
    .execute(&db)
    .await?;

    // A refresh in flight: it holds the grant lock and writes its rotated tokens while the
    // password change is waiting on that lock.
    let mut grant = db.begin().await?;
    sqlx::query("SELECT 1 FROM password WHERE email = $1 FOR SHARE")
        .bind("test2@windmill.dev")
        .execute(&mut *grant)
        .await?;
    let request = tokio::spawn(
        authed(client().post(format!(
            "http://localhost:{}/api/users/set_password_of/test2@windmill.dev",
            server.addr.port()
        )))
        .json(&json!({"password": "new-test-password-123"}))
        .send(),
    );
    let mut waiting = false;
    for _ in 0..100 {
        waiting = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM pg_stat_activity
             WHERE wait_event_type = 'Lock' AND datname = current_database())",
        )
        .fetch_one(&db)
        .await?;
        if waiting {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    assert!(
        waiting,
        "the password change never waited on the grant lock"
    );
    sqlx::raw_sql(
        "INSERT INTO token (token_hash, token_prefix, email, label, expiration)
         VALUES (encode(sha256('MCP_ROTATED_TOKEN'::bytea), 'hex'), 'MCP_ROTATE', 'test2@windmill.dev',
                 'mcp-oauth-mcp-client', now() + interval '7 days');
         INSERT INTO mcp_oauth_refresh_token
             (refresh_token, access_token_hash, client_id, user_email, workspace_id, scopes, token_family, expires_at)
         VALUES ('test2-rotated', encode(sha256('MCP_ROTATED_TOKEN'::bytea), 'hex'), 'mcp-client',
                 'test2@windmill.dev', 'test-workspace', ARRAY['mcp:all'], gen_random_uuid(), now() + interval '30 days');",
    )
    .execute(&mut *grant)
    .await?;
    grant.commit().await?;

    let resp = request.await??;
    assert_eq!(resp.status(), 200, "{}", resp.text().await?);

    let labels: Vec<(String, String)> = sqlx::query_as(
        "SELECT email, label FROM token WHERE email IN ('test2@windmill.dev', 'test3@windmill.dev') ORDER BY email, label",
    )
    .fetch_all(&db)
    .await?;
    assert_eq!(
        labels,
        vec![
            ("test2@windmill.dev".to_string(), "test token 2".to_string()),
            (
                "test3@windmill.dev".to_string(),
                "mcp-oauth-mcp-client".to_string()
            ),
            ("test3@windmill.dev".to_string(), "test token 3".to_string()),
        ]
    );
    let refresh: Vec<String> = sqlx::query_scalar(
        "SELECT refresh_token FROM mcp_oauth_refresh_token ORDER BY refresh_token",
    )
    .fetch_all(&db)
    .await?;
    assert_eq!(refresh, vec!["test3-refresh".to_string()]);
    let invalidated: Vec<String> = sqlx::query_scalar(
        "SELECT payload FROM notify_event WHERE channel = 'notify_token_invalidation' ORDER BY payload",
    )
    .fetch_all(&db)
    .await?;
    assert_eq!(
        invalidated,
        vec!["MCP_ACCESS".to_string(), "MCP_ROTATE".to_string()]
    );
    let codes: i64 = sqlx::query_scalar("SELECT count(*) FROM mcp_oauth_server_code")
        .fetch_one(&db)
        .await?;
    assert_eq!(codes, 0);

    Ok(())
}

/// Without automatic usernames, a username is only unique within a workspace, so renaming one
/// account must leave the memberships of a like-named account elsewhere alone.
#[sqlx::test(migrations = "../migrations", fixtures("base"))]
async fn test_rename_keeps_other_workspaces_like_named_memberships(
    db: Pool<Postgres>,
) -> anyhow::Result<()> {
    initialize_tracing().await;
    let server = ApiServer::start(db.clone()).await?;
    let port = server.addr.port();

    sqlx::raw_sql(
        "INSERT INTO workspace (id, name, owner) VALUES ('other-workspace', 'other', 'test-user');
         INSERT INTO usr (workspace_id, email, username, is_admin, role)
             VALUES ('other-workspace', 'test3@windmill.dev', 'test-user-2', false, 'User');
         INSERT INTO group_ (workspace_id, name, summary, extra_perms) VALUES
             ('test-workspace', 'ops', '', '{}'), ('other-workspace', 'finance', '', '{}');
         INSERT INTO usr_to_group (workspace_id, group_, usr) VALUES
             ('test-workspace', 'ops', 'test-user-2'),
             ('other-workspace', 'finance', 'test-user-2');",
    )
    .execute(&db)
    .await?;

    let resp = authed(client().post(format!(
        "http://localhost:{port}/api/users/rename/test2@windmill.dev"
    )))
    .json(&json!({ "new_username": "alice" }))
    .send()
    .await?;
    assert_eq!(resp.status(), 200, "rename: {}", resp.text().await?);

    let memberships: Vec<(String, String, String)> = sqlx::query_as(
        "SELECT workspace_id, group_, usr FROM usr_to_group
         WHERE group_ IN ('ops', 'finance') ORDER BY workspace_id",
    )
    .fetch_all(&db)
    .await?;
    assert_eq!(
        memberships,
        vec![
            (
                "other-workspace".into(),
                "finance".into(),
                "test-user-2".into()
            ),
            ("test-workspace".into(), "ops".into(), "alice".into()),
        ]
    );

    Ok(())
}

/// Renaming an account that holds a reserved job name keeps Windmill's jobs under that name:
/// `SUPERADMIN_SECRET` runs keep both columns, visitor runs keep `created_by = anonymous`. The
/// account's own `u/anonymous` principal, and every job of an audit-only name (`sso`), follow it.
#[sqlx::test(migrations = "../migrations", fixtures("base"))]
async fn test_rename_from_reserved_name_keeps_system_jobs(
    db: Pool<Postgres>,
) -> anyhow::Result<()> {
    initialize_tracing().await;
    let server = ApiServer::start(db.clone()).await?;
    let port = server.addr.port();

    sqlx::raw_sql(
        "UPDATE usr SET username = 'superadmin_secret' WHERE email = 'test3@windmill.dev';
         UPDATE password SET username = 'superadmin_secret' WHERE email = 'test3@windmill.dev';
         UPDATE usr SET username = 'sso' WHERE email = 'test2@windmill.dev';
         UPDATE password SET username = 'sso' WHERE email = 'test2@windmill.dev';
         INSERT INTO password (email, password_hash, login_type, verified, username)
         VALUES ('test4@windmill.dev', 'not-a-real-hash', 'password', true, 'anonymous');
         INSERT INTO usr (workspace_id, email, username, is_admin, role)
         VALUES ('test-workspace', 'test4@windmill.dev', 'anonymous', false, 'User');
         INSERT INTO v2_job (id, workspace_id, created_by, permissioned_as, kind, tag, args)
         VALUES (gen_random_uuid(), 'test-workspace', 'superadmin_secret', 'u/superadmin_secret', 'script', 'deno', '{}'::jsonb),
                (gen_random_uuid(), 'test-workspace', 'sso', 'u/sso', 'script', 'deno', '{}'::jsonb),
                (gen_random_uuid(), 'test-workspace', 'anonymous', 'u/test-user', 'script', 'deno', '{}'::jsonb),
                (gen_random_uuid(), 'test-workspace', 'anonymous', 'u/anonymous', 'script', 'deno', '{}'::jsonb);",
    )
    .execute(&db)
    .await?;

    for (email, new_username) in [
        ("test3@windmill.dev", "former_secret"),
        ("test2@windmill.dev", "former_sso"),
        ("test4@windmill.dev", "former_anonymous"),
    ] {
        let resp =
            authed(client().post(format!("http://localhost:{port}/api/users/rename/{email}")))
                .json(&json!({ "new_username": new_username }))
                .send()
                .await?;
        assert_eq!(resp.status(), 200, "rename: {}", resp.text().await?);
    }

    let username: String =
        sqlx::query_scalar("SELECT username FROM usr WHERE email = 'test3@windmill.dev'")
            .fetch_one(&db)
            .await?;
    assert_eq!(username, "former_secret");
    let jobs: Vec<(String, String)> = sqlx::query_as(
        "SELECT created_by, permissioned_as FROM v2_job WHERE workspace_id = 'test-workspace'
         ORDER BY created_by, permissioned_as",
    )
    .fetch_all(&db)
    .await?;
    assert_eq!(
        jobs,
        vec![
            ("anonymous".to_string(), "u/former_anonymous".to_string()),
            ("anonymous".to_string(), "u/test-user".to_string()),
            ("former_sso".to_string(), "u/former_sso".to_string()),
            (
                "superadmin_secret".to_string(),
                "u/superadmin_secret".to_string()
            ),
        ]
    );

    Ok(())
}

/// Schedules, triggers and folder default rules run as `permissioned_as`; one left on the old
/// username no longer resolves, and the server disables the schedule at its next push.
#[sqlx::test(migrations = "../migrations", fixtures("base"))]
async fn test_rename_moves_run_as_of_schedules_and_triggers(
    db: Pool<Postgres>,
) -> anyhow::Result<()> {
    initialize_tracing().await;
    let server = ApiServer::start(db.clone()).await?;
    let port = server.addr.port();

    sqlx::raw_sql(
        r#"INSERT INTO schedule (workspace_id, path, edited_by, edited_at, schedule, timezone, enabled, script_path, is_flow, email, permissioned_as, extra_perms)
           VALUES ('test-workspace', 'f/ops/nightly', 'test-user-2', NOW(), '0 * * * *', 'UTC', true, 'f/ops/job', false, 'test2@windmill.dev', 'u/test-user-2', '{}');
         INSERT INTO http_trigger (workspace_id, path, route_path, route_path_key, script_path, is_flow, edited_by, permissioned_as, edited_at, extra_perms, http_method, authentication_method, mode)
           VALUES ('test-workspace', 'u/test-user-2/hook', '/hook', 'hook', 'u/test-user-2/job', false, 'test-user-2', 'u/test-user-2', NOW(), '{"u/test-user-2": true}', 'post', 'none', 'enabled');
         INSERT INTO kafka_trigger (workspace_id, path, kafka_resource_path, topics, group_id, script_path, is_flow, edited_by, permissioned_as)
           VALUES ('test-workspace', 'u/test-user-2/k', 'f/ops/kafka', '{t}', 'g', 'f/ops/job', false, 'test-user-2', 'u/test-user-2');
         INSERT INTO kafka_pending_commits (workspace_id, kafka_trigger_path, topic, partition, "offset")
           VALUES ('test-workspace', 'u/test-user-2/k', 't', 0, 1);
         INSERT INTO folder (workspace_id, name, display_name, owners, extra_perms, created_by, default_permissioned_as)
           VALUES ('test-workspace', 'ops', 'ops', '{}', '{}', 'test-user',
                   '[{"path_glob": "a/*", "permissioned_as": "u/test-user"}, {"path_glob": "*", "permissioned_as": "u/test-user-2"}]');"#,
    )
    .execute(&db)
    .await?;

    let resp = authed(client().post(format!(
        "http://localhost:{port}/api/users/rename/test2@windmill.dev"
    )))
    .json(&json!({ "new_username": "alice" }))
    .send()
    .await?;
    assert_eq!(resp.status(), 200, "rename: {}", resp.text().await?);

    let schedule: String = sqlx::query_scalar(
        "SELECT permissioned_as FROM schedule WHERE workspace_id = 'test-workspace' AND path = 'f/ops/nightly'",
    )
    .fetch_one(&db)
    .await?;
    assert_eq!(schedule, "u/alice");

    let trigger: (String, String, String, String, serde_json::Value) = sqlx::query_as(
        "SELECT path, script_path, edited_by, permissioned_as, extra_perms FROM http_trigger
         WHERE workspace_id = 'test-workspace'",
    )
    .fetch_one(&db)
    .await?;
    assert_eq!(
        trigger,
        (
            "u/alice/hook".into(),
            "u/alice/job".into(),
            "alice".into(),
            "u/alice".into(),
            json!({ "u/alice": true })
        )
    );

    let pending_commit: String =
        sqlx::query_scalar("SELECT kafka_trigger_path FROM kafka_pending_commits")
            .fetch_one(&db)
            .await?;
    assert_eq!(pending_commit, "u/alice/k");

    let rules: serde_json::Value = sqlx::query_scalar(
        "SELECT default_permissioned_as FROM folder WHERE workspace_id = 'test-workspace' AND name = 'ops'",
    )
    .fetch_one(&db)
    .await?;
    assert_eq!(
        rules,
        json!([
            { "path_glob": "a/*", "permissioned_as": "u/test-user" },
            { "path_glob": "*", "permissioned_as": "u/alice" }
        ])
    );

    Ok(())
}

/// The rename moves the user's runnables, so every handler naming one must follow in the form its
/// column stores, or it fails exactly when it fires. A handler under another user's path stays.
#[sqlx::test(migrations = "../migrations", fixtures("base"))]
async fn test_rename_moves_handler_paths(db: Pool<Postgres>) -> anyhow::Result<()> {
    initialize_tracing().await;
    let server = ApiServer::start(db.clone()).await?;
    let port = server.addr.port();

    sqlx::raw_sql(
        r#"INSERT INTO schedule (workspace_id, path, edited_by, edited_at, schedule, timezone, enabled, script_path, is_flow, email, permissioned_as, extra_perms, on_failure, on_recovery, on_success, dynamic_skip)
           VALUES ('test-workspace', 'f/ops/nightly', 'test-user', NOW(), '0 * * * *', 'UTC', true, 'f/ops/job', false, 'test@windmill.dev', 'u/test-user', '{}',
                   'script/u/test-user-2/on_fail', 'flow/u/test-user-2/on_recover', 'script/u/test-user/on_success', 'u/test-user-2/skip');
         INSERT INTO http_trigger (workspace_id, path, route_path, route_path_key, script_path, is_flow, edited_by, permissioned_as, edited_at, extra_perms, http_method, authentication_method, mode, error_handler_path)
           VALUES ('test-workspace', 'f/ops/hook', '/hook', 'hook', 'f/ops/job', false, 'test-user', 'u/test-user', NOW(), '{}', 'post', 'none', 'enabled', 'u/test-user-2/trigger_err');
         INSERT INTO kafka_trigger (workspace_id, path, kafka_resource_path, topics, group_id, script_path, is_flow, edited_by, permissioned_as, error_handler_path, server_id)
           VALUES ('test-workspace', 'f/ops/k', 'f/ops/kafka', '{t}', 'g', 'f/ops/job', false, 'test-user', 'u/test-user', 'u/test-user/trigger_err', 'srv'),
                  ('test-workspace', 'f/ops/k2', 'f/ops/kafka', '{t}', 'g', 'f/ops/job', false, 'test-user', 'u/test-user', 'u/test-user-2/trigger_err', 'srv');
         UPDATE workspace_settings SET
           error_handler = '{"path": "script/u/test-user-2/ws_err", "extra_args": {"channel": "ops"}, "muted_on_cancel": true}',
           success_handler = '{"path": "flow/u/test-user-2/ws_ok"}',
           variable_expiration_handler = '{"path": "script/u/test-user/expiry", "notify_before_secs": 60}',
           slack_command_script = 'script/u/test-user-2/slack_cmd',
           teams_command_script = 'u/test-user/teams_cmd',
           default_app = 'u/test-user-2/home'
         WHERE workspace_id = 'test-workspace';"#,
    )
    .execute(&db)
    .await?;

    let resp = authed(client().post(format!(
        "http://localhost:{port}/api/users/rename/test2@windmill.dev"
    )))
    .json(&json!({ "new_username": "alice" }))
    .send()
    .await?;
    assert_eq!(resp.status(), 200, "rename: {}", resp.text().await?);

    let schedule: (String, String, String, String) = sqlx::query_as(
        "SELECT on_failure, on_recovery, on_success, dynamic_skip FROM schedule
         WHERE workspace_id = 'test-workspace' AND path = 'f/ops/nightly'",
    )
    .fetch_one(&db)
    .await?;
    assert_eq!(
        schedule,
        (
            "script/u/alice/on_fail".into(),
            "flow/u/alice/on_recover".into(),
            "script/u/test-user/on_success".into(),
            "u/alice/skip".into()
        )
    );

    let http: String = sqlx::query_scalar(
        "SELECT error_handler_path FROM http_trigger WHERE workspace_id = 'test-workspace'",
    )
    .fetch_one(&db)
    .await?;
    assert_eq!(http, "u/alice/trigger_err");
    // A listener whose handler moved must restart to load it; one whose handler stayed is left be.
    let kafka: Vec<(String, String, Option<String>)> = sqlx::query_as(
        "SELECT path, error_handler_path, server_id FROM kafka_trigger
         WHERE workspace_id = 'test-workspace' ORDER BY path",
    )
    .fetch_all(&db)
    .await?;
    assert_eq!(
        kafka,
        vec![
            (
                "f/ops/k".into(),
                "u/test-user/trigger_err".into(),
                Some("srv".into())
            ),
            ("f/ops/k2".into(), "u/alice/trigger_err".into(), None),
        ]
    );

    let settings: (serde_json::Value, serde_json::Value, serde_json::Value) = sqlx::query_as(
        "SELECT error_handler, success_handler, variable_expiration_handler FROM workspace_settings
         WHERE workspace_id = 'test-workspace'",
    )
    .fetch_one(&db)
    .await?;
    assert_eq!(
        settings,
        (
            json!({ "path": "script/u/alice/ws_err", "extra_args": { "channel": "ops" }, "muted_on_cancel": true }),
            json!({ "path": "flow/u/alice/ws_ok" }),
            json!({ "path": "script/u/test-user/expiry", "notify_before_secs": 60 })
        )
    );

    let commands: (String, String, String) = sqlx::query_as(
        "SELECT slack_command_script, teams_command_script, default_app FROM workspace_settings
         WHERE workspace_id = 'test-workspace'",
    )
    .fetch_one(&db)
    .await?;
    assert_eq!(
        commands,
        (
            "script/u/alice/slack_cmd".into(),
            "u/test-user/teams_cmd".into(),
            "u/alice/home".into()
        )
    );

    Ok(())
}

/// Outside a superadmin's workspaces `u/{password.username}` resolves to them, so their rows there
/// follow the rename — but not in a workspace where a member holds that name, where it was theirs.
#[sqlx::test(migrations = "../migrations", fixtures("base"))]
async fn test_rename_superadmin_moves_run_as_outside_their_workspaces(
    db: Pool<Postgres>,
) -> anyhow::Result<()> {
    initialize_tracing().await;
    let server = ApiServer::start(db.clone()).await?;
    let port = server.addr.port();

    sqlx::raw_sql(
        r#"INSERT INTO workspace (id, name, owner) VALUES ('no-member', 'no-member', 'test-user'), ('like-named', 'like-named', 'test-user');
         INSERT INTO usr (workspace_id, email, username, is_admin, role)
           VALUES ('like-named', 'test3@windmill.dev', 'test-user', false, 'User');
         INSERT INTO schedule (workspace_id, path, edited_by, edited_at, schedule, timezone, enabled, script_path, is_flow, email, permissioned_as, extra_perms)
           VALUES ('no-member', 'f/ops/nightly', 'test-user', NOW(), '0 * * * *', 'UTC', true, 'f/ops/job', false, 'test@windmill.dev', 'u/test-user', '{}'),
                  ('like-named', 'f/ops/nightly', 'test-user', NOW(), '0 * * * *', 'UTC', true, 'f/ops/job', false, 'test3@windmill.dev', 'u/test-user', '{}');"#,
    )
    .execute(&db)
    .await?;

    let resp = authed(client().post(format!(
        "http://localhost:{port}/api/users/rename/test@windmill.dev"
    )))
    .json(&json!({ "new_username": "root" }))
    .send()
    .await?;
    assert_eq!(resp.status(), 200, "rename: {}", resp.text().await?);

    let schedules: Vec<(String, String)> = sqlx::query_as(
        "SELECT workspace_id, permissioned_as FROM schedule WHERE path = 'f/ops/nightly' ORDER BY workspace_id",
    )
    .fetch_all(&db)
    .await?;
    assert_eq!(
        schedules,
        vec![
            ("like-named".into(), "u/test-user".into()),
            ("no-member".into(), "u/root".into()),
        ]
    );

    Ok(())
}

/// A legacy `group-ops` member canonicalizes to `g/ops`; renaming them must not hand the group's
/// schedules and folder rules to the member.
#[sqlx::test(migrations = "../migrations", fixtures("base"))]
async fn test_rename_group_prefixed_member_keeps_group_run_as(
    db: Pool<Postgres>,
) -> anyhow::Result<()> {
    initialize_tracing().await;
    let server = ApiServer::start(db.clone()).await?;
    let port = server.addr.port();

    sqlx::raw_sql(
        r#"UPDATE usr SET username = 'group-ops' WHERE email = 'test2@windmill.dev';
         UPDATE password SET username = 'group-ops' WHERE email = 'test2@windmill.dev';
         INSERT INTO schedule (workspace_id, path, edited_by, edited_at, schedule, timezone, enabled, script_path, is_flow, email, permissioned_as, extra_perms)
           VALUES ('test-workspace', 'f/ops/nightly', 'test-user', NOW(), '0 * * * *', 'UTC', true, 'f/ops/job', false, 'test@windmill.dev', 'g/ops', '{}');
         INSERT INTO folder (workspace_id, name, display_name, owners, extra_perms, created_by, default_permissioned_as)
           VALUES ('test-workspace', 'ops', 'ops', '{}', '{}', 'test-user', '[{"path_glob": "*", "permissioned_as": "g/ops"}]');"#,
    )
    .execute(&db)
    .await?;

    let resp = authed(client().post(format!(
        "http://localhost:{port}/api/users/rename/test2@windmill.dev"
    )))
    .json(&json!({ "new_username": "alice" }))
    .send()
    .await?;
    assert_eq!(resp.status(), 200, "rename: {}", resp.text().await?);

    let (schedule, rules): (String, serde_json::Value) = sqlx::query_as(
        "SELECT s.permissioned_as, f.default_permissioned_as FROM schedule s, folder f
         WHERE s.path = 'f/ops/nightly' AND f.name = 'ops'",
    )
    .fetch_one(&db)
    .await?;
    assert_eq!(schedule, "g/ops");
    assert_eq!(
        rules,
        json!([{ "path_glob": "*", "permissioned_as": "g/ops" }])
    );

    Ok(())
}

/// Same rule for the runnables that carry their principal themselves: scripts, flows, drafts,
/// apps and agents running as `g/ops` stay the group's. The agent sits in a workspace the
/// member is not in, which is what the instance-wide sweep reaches.
#[sqlx::test(migrations = "../migrations", fixtures("base"))]
async fn test_rename_group_prefixed_member_keeps_group_runnables(
    db: Pool<Postgres>,
) -> anyhow::Result<()> {
    initialize_tracing().await;
    let server = ApiServer::start(db.clone()).await?;
    let port = server.addr.port();

    sqlx::raw_sql(
        r#"UPDATE usr SET username = 'group-ops' WHERE email = 'test2@windmill.dev';
         UPDATE password SET username = 'group-ops' WHERE email = 'test2@windmill.dev';
         INSERT INTO workspace (id, name, owner) VALUES ('other-workspace', 'other-workspace', 'test-user');
         INSERT INTO script (workspace_id, path, hash, content, summary, description, language, created_by, created_at, on_behalf_of, on_behalf_of_email)
           VALUES ('test-workspace', 'f/ops/job', 96001, 'def main(): pass', '', '', 'python3', 'test-user', NOW(), 'g/ops', 'group-ops@windmill.dev');
         INSERT INTO flow (workspace_id, path, summary, description, value, edited_by, edited_at, schema, extra_perms, on_behalf_of, on_behalf_of_email)
           VALUES ('test-workspace', 'f/ops/flow', '', '', '{"modules": []}', 'test-user', NOW(), '{}', '{}', 'g/ops', 'group-ops@windmill.dev');
         INSERT INTO draft (workspace_id, path, typ, value, email)
           VALUES ('test-workspace', 'f/ops/job', 'script', '{"on_behalf_of": "g/ops", "on_behalf_of_email": "group-ops@windmill.dev"}', 'test@windmill.dev'),
                  ('test-workspace', 'f/ops/app', 'app', '{"policy": {"on_behalf_of": "g/ops", "on_behalf_of_email": "test2@windmill.dev"}}', 'test@windmill.dev');
         INSERT INTO app (workspace_id, path, summary, policy, versions)
           VALUES ('test-workspace', 'f/ops/app', '', '{"on_behalf_of": "g/ops", "on_behalf_of_email": "test2@windmill.dev"}', '{}');
         INSERT INTO resource (workspace_id, path, value, resource_type, created_by)
           VALUES ('other-workspace', 'f/ops/agent', '{"run_on_behalf_of": true, "on_behalf_of": "g/ops"}', 'ai_agent', 'test-user');"#,
    )
    .execute(&db)
    .await?;

    let resp = authed(client().post(format!(
        "http://localhost:{port}/api/users/rename/test2@windmill.dev"
    )))
    .json(&json!({ "new_username": "alice" }))
    .send()
    .await?;
    assert_eq!(resp.status(), 200, "rename: {}", resp.text().await?);

    let principals: Vec<(String, Option<String>)> = sqlx::query_as(
        "SELECT 'script', on_behalf_of FROM script WHERE path = 'f/ops/job'
         UNION ALL SELECT 'flow', on_behalf_of FROM flow WHERE path = 'f/ops/flow'
         UNION ALL SELECT 'draft ' || typ, COALESCE(value->>'on_behalf_of', value->'policy'->>'on_behalf_of')
           FROM draft WHERE path LIKE 'f/ops/%'
         UNION ALL SELECT 'app', policy->>'on_behalf_of' FROM app WHERE path = 'f/ops/app'
         UNION ALL SELECT 'agent', value->>'on_behalf_of' FROM resource WHERE path = 'f/ops/agent'
         ORDER BY 1",
    )
    .fetch_all(&db)
    .await?;
    assert_eq!(
        principals,
        [
            "agent",
            "app",
            "draft app",
            "draft script",
            "flow",
            "script"
        ]
        .map(|k| (k.to_string(), Some("g/ops".to_string())))
        .to_vec()
    );

    Ok(())
}

#[sqlx::test(migrations = "../migrations", fixtures("base"))]
async fn test_generated_username_skips_anonymous(db: Pool<Postgres>) -> anyhow::Result<()> {
    let mut tx = db.begin().await?;
    let username = windmill_common::usernames::generate_instance_wide_unique_username(
        &mut tx,
        "anonymous@acme.com",
    )
    .await?;
    assert_eq!(username, "anonymous2");
    Ok(())
}

/// The `admin` column defaults to true, so the list must report the rights the owner holds,
/// not the opt-in alone.
#[sqlx::test(migrations = "../migrations", fixtures("base"))]
async fn test_list_tokens_reports_carried_rights(db: Pool<Postgres>) -> anyhow::Result<()> {
    initialize_tracing().await;
    let server = ApiServer::start(db.clone()).await?;
    let url = format!(
        "http://localhost:{}/api/users/tokens/list",
        server.addr.port()
    );

    let rights = |token: &'static str| {
        let url = url.clone();
        async move {
            let tokens = client()
                .get(url)
                .header("Authorization", format!("Bearer {token}"))
                .send()
                .await?
                .json::<serde_json::Value>()
                .await?;
            let t = tokens
                .as_array()
                .and_then(|a| {
                    a.iter()
                        .find(|t| t["label"].as_str().unwrap_or("").starts_with("test token"))
                })
                .cloned()
                .ok_or_else(|| anyhow::anyhow!("fixture token not listed: {tokens}"))?;
            anyhow::Ok((t["admin"].as_bool(), t["super_admin"].as_bool()))
        }
    };

    // test@: workspace admin and superadmin, token opted in to both.
    assert_eq!(rights("SECRET_TOKEN").await?, (Some(true), Some(true)));
    // test2@: a plain member, whose token carries the column's default `admin = true`.
    assert_eq!(rights("SECRET_TOKEN_2").await?, (Some(false), Some(false)));

    // An unlabeled token of a superadmin owner, minted without superadmin rights: it must
    // list as such rather than break the list.
    sqlx::query(
        "INSERT INTO token (token_hash, token_prefix, email, label, super_admin)
         VALUES (encode(sha256('UNLABELED'::bytea), 'hex'), 'UNLABELED0', 'test@windmill.dev', NULL, false)",
    )
    .execute(&db)
    .await?;
    let tokens = client()
        .get(&url)
        .header("Authorization", "Bearer SECRET_TOKEN")
        .send()
        .await?
        .error_for_status()?
        .json::<serde_json::Value>()
        .await?;
    let unlabeled = tokens
        .as_array()
        .and_then(|a| a.iter().find(|t| t["token_prefix"] == "UNLABELED0"))
        .ok_or_else(|| anyhow::anyhow!("unlabeled token not listed: {tokens}"))?;
    assert_eq!(unlabeled["super_admin"], false);

    // Withheld admin is reported as such even for an admin owner.
    sqlx::query(
        "UPDATE token SET admin = false, super_admin = false WHERE email = 'test@windmill.dev'",
    )
    .execute(&db)
    .await?;
    assert_eq!(rights("SECRET_TOKEN").await?, (Some(false), Some(false)));
    Ok(())
}

#[sqlx::test(migrations = "../migrations", fixtures("base"))]
async fn test_token_edits_widen_only_as_far_as_the_caller_could_mint(
    db: Pool<Postgres>,
) -> anyhow::Result<()> {
    initialize_tracing().await;
    let server = ApiServer::start(db.clone()).await?;
    let base = format!("http://localhost:{}/api/users/tokens", server.addr.port());
    let post = |token: String, path: String, body: serde_json::Value| {
        let url = format!("{base}/{path}");
        async move {
            let resp = client()
                .post(url)
                .header("Authorization", format!("Bearer {token}"))
                .json(&body)
                .send()
                .await?;
            let status = resp.status().as_u16();
            anyhow::Ok((status, resp.text().await?))
        }
    };
    let mint = |body: serde_json::Value| {
        let post = post.clone();
        async move {
            let (status, token) = post("SECRET_TOKEN".into(), "create".into(), body).await?;
            anyhow::ensure!(status == 201, "create: {token}");
            anyhow::Ok(token)
        }
    };
    let prefix = |t: &str| t[..10].to_string();
    let in_days = |d: u64| {
        (sqlx::types::chrono::Utc::now() + std::time::Duration::from_secs(d * 86400)).to_rfc3339()
    };

    let target = prefix(&mint(json!({"label": "target", "expiration": in_days(10)})).await?);
    let scoped = mint(json!({"label": "scoped", "scopes": ["users:write"]})).await?;

    // A scoped caller may shorten an unscoped token, never extend it: it could not mint one.
    let limits = format!("update_limits/{target}");
    let (s, body) = post(
        scoped.clone(),
        limits.clone(),
        json!({"expiration": in_days(5)}),
    )
    .await?;
    assert_eq!(s, 200, "{body}");
    let (s, body) = post(
        scoped.clone(),
        limits.clone(),
        json!({"expiration": in_days(20)}),
    )
    .await?;
    assert_eq!(s, 403, "{body}");
    let (s, body) = post(scoped.clone(), limits.clone(), json!({"expiration": null})).await?;
    assert_eq!(s, 403, "{body}");
    let (s, body) = post(
        "SECRET_TOKEN".into(),
        limits,
        json!({"expiration": in_days(20)}),
    )
    .await?;
    assert_eq!(s, 200, "{body}");
    // Other API servers evict their cached copy of the edited token.
    let evicted: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM notify_event
          WHERE channel = 'notify_token_invalidation' AND payload = $1)",
    )
    .bind(&target)
    .fetch_one(&db)
    .await?;
    assert!(evicted);

    // A token extends no token, itself included, past its own expiry; a session does.
    let short = mint(json!({"label": "short", "expiration": in_days(1)})).await?;
    let other = prefix(&mint(json!({"label": "other", "expiration": in_days(5)})).await?);
    let soon = prefix(
        &mint(
            json!({"label": "soon", "expiration": (sqlx::types::chrono::Utc::now()
            + std::time::Duration::from_secs(3600)).to_rfc3339()}),
        )
        .await?,
    );
    let expiration_of = |p: String| {
        sqlx::query_scalar::<_, Option<sqlx::types::chrono::DateTime<sqlx::types::chrono::Utc>>>(
            "SELECT expiration FROM token WHERE token_prefix = $1",
        )
        .bind(p)
        .fetch_one(&db)
    };
    for p in [prefix(&short), other.clone()] {
        let before = expiration_of(p.clone()).await?;
        for expiration in [json!(in_days(20)), json!(null)] {
            let (s, body) = post(
                short.clone(),
                format!("update_limits/{p}"),
                json!({"expiration": expiration}),
            )
            .await?;
            assert_eq!(s, 400, "{body}");
        }
        assert_eq!(expiration_of(p).await?, before);
    }
    let half_day =
        (sqlx::types::chrono::Utc::now() + std::time::Duration::from_secs(43200)).to_rfc3339();
    // `soon` is extended within the caller's life, `other` is shortened.
    for p in [&soon, &other] {
        let (s, body) = post(
            short.clone(),
            format!("update_limits/{p}"),
            json!({"expiration": half_day}),
        )
        .await?;
        assert_eq!(s, 200, "{body}");
    }
    sqlx::query(
        "INSERT INTO token (token_hash, token_prefix, email, label, super_admin, expiration)
         VALUES (encode(sha256('SESSION_TOKEN'::bytea), 'hex'), 'SESSION_TO', 'test@windmill.dev',
                 'session', true, now() + interval '1 day')",
    )
    .execute(&db)
    .await?;
    for expiration in [json!(in_days(20)), json!(null)] {
        let (s, body) = post(
            "SESSION_TOKEN".into(),
            format!("update_limits/{other}"),
            json!({"expiration": expiration}),
        )
        .await?;
        assert_eq!(s, 200, "{body}");
    }
    assert_eq!(expiration_of(other).await?, None);

    // The auth cache still serves `short` once its row is gone; its limit must not go with it.
    sqlx::query("DELETE FROM token WHERE token_prefix = $1")
        .bind(prefix(&short))
        .execute(&db)
        .await?;
    let (s, body) = post(
        short,
        format!("update_limits/{soon}"),
        json!({"expiration": null}),
    )
    .await?;
    assert_eq!(s, 401, "{body}");

    // Widening the scopes of a superadmin token needs a caller that could mint superadmin.
    let sa = prefix(
        &mint(
            json!({"label": "sa", "super_admin": true, "scopes": ["scripts:read", "users:write"]}),
        )
        .await?,
    );
    let scoped2 =
        mint(json!({"label": "s2", "scopes": ["scripts:read", "scripts:write", "users:write"]}))
            .await?;
    let rescope = format!("update_scopes/{sa}");
    let widen = json!({"scopes": ["scripts:write", "users:write"]});
    let (s, body) = post(scoped2.clone(), rescope.clone(), widen.clone()).await?;
    assert_eq!(s, 401, "{body}");
    let (s, body) = post(scoped2, rescope.clone(), json!({"scopes": ["users:write"]})).await?;
    assert_eq!(s, 200, "{body}");
    let (s, body) = post("SECRET_TOKEN".into(), rescope, widen).await?;
    assert_eq!(s, 200, "{body}");

    // A system-labelled token only narrows, and keeps its server-managed lifetime.
    let embed = prefix(&mint(json!({"label": "embed_app:x", "scopes": ["scripts:read"]})).await?);
    let rescope = format!("update_scopes/{embed}");
    let (s, body) = post(
        "SECRET_TOKEN".into(),
        rescope.clone(),
        json!({"scopes": null}),
    )
    .await?;
    assert_eq!(s, 400, "{body}");
    let (s, body) = post(
        "SECRET_TOKEN".into(),
        rescope,
        json!({"scopes": ["scripts:read:f/x"]}),
    )
    .await?;
    assert_eq!(s, 200, "{body}");
    let (s, body) = post(
        "SECRET_TOKEN".into(),
        format!("update_limits/{embed}"),
        json!({"expiration": in_days(1)}),
    )
    .await?;
    assert_eq!(s, 400, "{body}");
    Ok(())
}

/// A reset request answers alike for any address, sends one link per account within the
/// cooldown (so a stranger cannot void the link its owner just received), and is refused per
/// address once the limit is reached. One test: the per-address count is shared process-wide,
/// and an address of its own (the loopback peer is a trusted proxy) keeps other tests out of it.
#[sqlx::test(migrations = "../migrations", fixtures("base"))]
async fn test_password_reset_request_is_uniform_and_throttled(
    db: Pool<Postgres>,
) -> anyhow::Result<()> {
    initialize_tracing().await;
    let (smtp_port, mails) = start_smtp_sink().await?;
    sqlx::query("INSERT INTO global_settings (name, value) VALUES ('smtp_settings', $1)")
        .bind(json!({
            "smtp_host": "127.0.0.1",
            "smtp_port": smtp_port,
            "smtp_from": "wm@example.com",
            "smtp_disable_tls": true,
        }))
        .execute(&db)
        .await?;
    let server = ApiServer::start(db.clone()).await?;
    wait_out_a_minute_boundary().await;
    let url = format!(
        "http://localhost:{}/api/auth/request_password_reset",
        server.addr.port()
    );
    // The server builds its routes after `start` returns, so the first request waits for that.
    // An untimed one takes the wait: for an unknown account, so a delay specific to known ones
    // still shows, and from an address of its own, so the per-address count below stays exact.
    client()
        .post(&url)
        .header("X-Forwarded-For", "203.0.113.11")
        .json(&json!({ "email": "warmup@example.com" }))
        .send()
        .await?
        .error_for_status()?;
    let request = |email: &'static str| {
        let url = url.clone();
        async move {
            let client = client();
            let started = std::time::Instant::now();
            let resp = client
                .post(url)
                .header("X-Forwarded-For", "203.0.113.10")
                .json(&json!({ "email": email }))
                .send()
                .await?;
            let status = resp.status();
            let headers = resp.headers().clone();
            let body = resp.text().await?;
            anyhow::Ok((status, headers, body, started.elapsed()))
        }
    };
    let link_of = |email: &'static str| {
        let db = db.clone();
        async move {
            for _ in 0..100 {
                let token: Option<String> =
                    sqlx::query_scalar("SELECT token FROM magic_link WHERE email = $1")
                        .bind(email)
                        .fetch_optional(&db)
                        .await?;
                if token.is_some() {
                    return anyhow::Ok(token);
                }
                tokio::time::sleep(std::time::Duration::from_millis(50)).await;
            }
            anyhow::Ok(None)
        }
    };

    let (known_status, _, known_body, known_took) = request("test2@windmill.dev").await?;
    let (unknown_status, _, unknown_body, unknown_took) = request("nobody@example.com").await?;
    assert_eq!(known_status, 200);
    assert_eq!((known_status, &known_body), (unknown_status, &unknown_body));
    // The account is looked at after the reply, so neither waits on the database or mail.
    assert!(
        known_took.abs_diff(unknown_took) < std::time::Duration::from_millis(500),
        "{known_took:?} vs {unknown_took:?}"
    );
    let first = link_of("test2@windmill.dev")
        .await?
        .expect("a link is issued");

    // Within the cooldown: the same reply, and the link first sent stays the valid one.
    let (status, _, body, _) = request("test2@windmill.dev").await?;
    assert_eq!((status, body), (known_status, known_body));
    tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    let tokens: Vec<String> =
        sqlx::query_scalar("SELECT token FROM magic_link WHERE email = 'test2@windmill.dev'")
            .fetch_all(&db)
            .await?;
    assert_eq!(tokens, vec![first]);
    // One mail where the build can send any (`smtp`), none otherwise.
    assert!(mails.load(std::sync::atomic::Ordering::SeqCst) <= 1);

    // Five a minute per address: the fourth and fifth pass, the sixth is refused.
    for _ in 0..2 {
        assert_eq!(request("nobody@example.com").await?.0, 200);
    }
    let (status, headers, _, _) = request("nobody@example.com").await?;
    assert_eq!(status, 429);
    let retry_after: u64 = headers
        .get("retry-after")
        .expect("Retry-After on a 429")
        .to_str()?
        .parse()?;
    assert!((1..=60).contains(&retry_after));
    Ok(())
}

/// An SMTP server accepting every message, counting them.
async fn start_smtp_sink() -> anyhow::Result<(u16, std::sync::Arc<std::sync::atomic::AtomicUsize>)>
{
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let port = listener.local_addr()?.port();
    let mails = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let counted = mails.clone();
    tokio::spawn(async move {
        while let Ok((stream, _)) = listener.accept().await {
            let counted = counted.clone();
            tokio::spawn(async move {
                let (read, mut write) = stream.into_split();
                let mut lines = BufReader::new(read).lines();
                let _ = write.write_all(b"220 sink\r\n").await;
                let mut in_data = false;
                while let Ok(Some(line)) = lines.next_line().await {
                    let reply: &[u8] = if in_data {
                        if line != "." {
                            continue;
                        }
                        in_data = false;
                        counted.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                        b"250 queued\r\n"
                    } else if line.eq_ignore_ascii_case("DATA") {
                        in_data = true;
                        b"354 go on\r\n"
                    } else if line.eq_ignore_ascii_case("QUIT") {
                        let _ = write.write_all(b"221 bye\r\n").await;
                        return;
                    } else {
                        b"250 ok\r\n"
                    };
                    if write.write_all(reply).await.is_err() {
                        return;
                    }
                }
            });
        }
    });
    Ok((port, mails))
}

/// The limits count per wall-clock minute: a test that must reach one starts clear of a reset.
async fn wait_out_a_minute_boundary() {
    let second = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs()
        % 60;
    if second > 45 {
        tokio::time::sleep(std::time::Duration::from_secs(61 - second)).await;
    }
}

#[sqlx::test(migrations = "../migrations", fixtures("base"))]
async fn test_reset_password_guesses_are_throttled(db: Pool<Postgres>) -> anyhow::Result<()> {
    initialize_tracing().await;
    let server = ApiServer::start(db.clone()).await?;
    wait_out_a_minute_boundary().await;
    let url = format!("http://localhost:{}/api/auth/reset_password", server.addr.port());
    let guess = || {
        client()
            .post(&url)
            .header("X-Forwarded-For", "203.0.113.11")
            .json(&json!({ "token": "not-a-token", "new_password": "x" }))
            .send()
    };
    for _ in 0..20 {
        assert_eq!(guess().await?.status(), 400);
    }
    let resp = guess().await?;
    assert_eq!(resp.status(), 429);
    assert!(resp.headers().contains_key("retry-after"));
    Ok(())
}
