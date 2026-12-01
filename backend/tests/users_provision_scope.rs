//! A `users:provision` token manages ordinary instance accounts: it reaches a fixed set of
//! `/api/users/*` routes, and those refuse to make or touch a superadmin or devops account.
//!
//! The fixture provides `test@windmill.dev` (instance superadmin, token `SECRET_TOKEN`) and
//! `test2@windmill.dev` / `test3@windmill.dev` (ordinary accounts).

use serde_json::json;
use sqlx::{Pool, Postgres};
use windmill_test_utils::*;

async fn provision_token(api: &str, http: &reqwest::Client) -> String {
    let r = http
        .post(format!("{api}/users/tokens/create"))
        .bearer_auth("SECRET_TOKEN")
        .json(&json!({
            "label": "provisioning",
            "scopes": ["users:provision"],
            "super_admin": true,
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 201);
    r.text().await.unwrap()
}

#[sqlx::test(fixtures("base"))]
async fn test_provision_token_reaches_only_account_management(
    db: Pool<Postgres>,
) -> anyhow::Result<()> {
    let server = ApiServer::start(db.clone()).await?;
    let api = format!("http://localhost:{}/api", server.addr.port());
    let http = reqwest::Client::new();
    let token = provision_token(&api, &http).await;
    let call = |method: reqwest::Method, path: &str| {
        http.request(method, format!("{api}/{path}"))
            .bearer_auth(&token)
    };
    use reqwest::Method;

    let r = call(Method::GET, "users/exists/test2@windmill.dev")
        .send()
        .await?;
    assert_eq!(r.status(), 200);
    assert_eq!(r.json::<bool>().await?, true);
    let r = call(Method::GET, "users/list_as_super_admin")
        .send()
        .await?;
    assert_eq!(r.status(), 200);

    sqlx::query("UPDATE password SET devops = true WHERE email = 'test3@windmill.dev'")
        .execute(&db)
        .await?;
    for email in ["test@windmill.dev", "test3@windmill.dev"] {
        let r = call(Method::DELETE, &format!("users/delete/{email}"))
            .send()
            .await?;
        assert_eq!(r.status(), 403, "delete {email}");
        let r = call(Method::POST, "users/login_links")
            .json(&json!({ "email": email }))
            .send()
            .await?;
        assert!(!r.status().is_success(), "login link for {email}");
    }
    let r = call(Method::DELETE, "users/delete/test2@windmill.dev")
        .send()
        .await?;
    assert_eq!(r.status(), 200);

    let refused: &[(Method, &str, serde_json::Value)] = &[
        (Method::POST, "users/tokens/create", json!({ "label": "x" })),
        (Method::GET, "users/tokens/list", json!(null)),
        (
            Method::POST,
            "users/tokens/impersonate",
            json!({ "impersonate_email": "test3@windmill.dev" }),
        ),
        (
            Method::POST,
            "users/update/test3@windmill.dev",
            json!({ "is_super_admin": true }),
        ),
        (
            Method::POST,
            "users/set_password_of/test3@windmill.dev",
            json!({ "password": "x" }),
        ),
        (
            Method::POST,
            "users/rename/test3@windmill.dev",
            json!({ "new_username": "x" }),
        ),
        (Method::POST, "users/cloud_trial_offer/go", json!({})),
        (Method::GET, "settings/global/base_url", json!(null)),
        (Method::GET, "workers/list", json!(null)),
        (Method::GET, "w/test-workspace/users/whoami", json!(null)),
    ];
    for (method, path, body) in refused {
        let r = call(method.clone(), path).json(body).send().await?;
        assert_eq!(r.status(), 403, "{method} {path}");
    }

    #[cfg(feature = "private")]
    {
        let new_user = |super_admin: bool| {
            json!({
                "email": "provisioned@windmill.dev",
                "password": "a-long-enough-password",
                "super_admin": super_admin,
                "skip_email": true,
            })
        };
        let r = call(Method::POST, "users/create")
            .json(&new_user(true))
            .send()
            .await?;
        assert_eq!(r.status(), 403);
        let r = call(Method::POST, "users/create")
            .json(&new_user(false))
            .send()
            .await?;
        assert_eq!(r.status(), 201, "{}", r.text().await?);
        let r = call(Method::DELETE, "users/delete/provisioned@windmill.dev")
            .send()
            .await?;
        assert_eq!(r.status(), 200);

        // An instance group may already name the address with an elevated role.
        sqlx::raw_sql(
            "INSERT INTO instance_group (name, instance_role) VALUES ('ops', 'devops');
             INSERT INTO email_to_igroup (email, igroup) VALUES ('pending@windmill.dev', 'ops')",
        )
        .execute(&db)
        .await?;
        let r = call(Method::POST, "users/create")
            .json(&json!({
                "email": "pending@windmill.dev",
                "password": "a-long-enough-password",
                "super_admin": false,
                "skip_email": true,
            }))
            .send()
            .await?;
        assert_eq!(r.status(), 403);
    }

    // Another token of the same owner cannot lift the confinement.
    let narrower = http
        .post(format!("{api}/users/tokens/create"))
        .bearer_auth("SECRET_TOKEN")
        .json(&json!({ "label": "narrow", "scopes": ["users:write"] }))
        .send()
        .await?
        .text()
        .await?;
    let r = http
        .post(format!("{api}/users/tokens/update_scopes/{}", &token[..10]))
        .bearer_auth(&narrower)
        .json(&json!({ "scopes": ["users:write"] }))
        .send()
        .await?;
    assert!(!r.status().is_success(), "{}", r.status());
    let r = call(Method::GET, "users/tokens/list").send().await?;
    assert_eq!(r.status(), 403);
    Ok(())
}
