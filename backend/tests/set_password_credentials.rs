//! Setting the account's own password takes a credential holding every right of the account.
#![cfg(all(feature = "enterprise", feature = "private"))]

use sqlx::{Pool, Postgres};

use windmill_test_utils::*;

#[sqlx::test(fixtures("base"))]
async fn test_set_password_requires_unrestricted_credentials(
    db: Pool<Postgres>,
) -> anyhow::Result<()> {
    initialize_tracing().await;
    let server = ApiServer::start(db.clone()).await?;
    let base = format!("http://localhost:{}/api/users", server.addr.port());
    let client = reqwest::Client::new();

    // `test@windmill.dev` is a superadmin.
    for (token, scopes, nets, super_admin) in [
        ("SCOPED_TOKEN", Some("{users:write}"), None, true),
        ("IP_TOKEN", None, Some("{127.0.0.1/32,::1/128}"), true),
        ("NO_SUPERADMIN_TOKEN", None, None, false),
    ] {
        sqlx::query(
            "INSERT INTO token (token_hash, token_prefix, email, label, super_admin, scopes,
                                allowed_ips)
             VALUES (encode(sha256($1::bytea), 'hex'), substr($1, 1, 10), 'test@windmill.dev',
                     'ci', $2, $3::text[], $4::cidr[])",
        )
        .bind(token)
        .bind(super_admin)
        .bind(scopes)
        .bind(nets)
        .execute(&db)
        .await?;
    }

    let set_password = |token: &'static str| {
        client
            .post(format!("{base}/setpassword"))
            .bearer_auth(token)
            .json(&serde_json::json!({ "password": "a-new-password" }))
            .send()
    };
    for token in ["SCOPED_TOKEN", "IP_TOKEN", "NO_SUPERADMIN_TOKEN"] {
        let resp = set_password(token).await?;
        assert_eq!(resp.status(), 401, "{token}: {}", resp.text().await?);
    }
    for token in ["SCOPED_TOKEN", "IP_TOKEN"] {
        let resp = client
            .post(format!("{base}/set_password_of/test@windmill.dev"))
            .bearer_auth(token)
            .json(&serde_json::json!({ "password": "a-new-password" }))
            .send()
            .await?;
        assert_eq!(resp.status(), 401, "{token}: {}", resp.text().await?);
    }
    let unchanged: String =
        sqlx::query_scalar("SELECT password_hash FROM password WHERE email = 'test@windmill.dev'")
            .fetch_one(&db)
            .await?;
    assert_eq!(unchanged, "not-a-real-hash");

    let resp = set_password("SECRET_TOKEN").await?;
    assert_eq!(resp.status(), 200, "{}", resp.text().await?);
    // Withholding superadmin rights the account does not have restricts nothing.
    let resp = set_password("SECRET_TOKEN_2").await?;
    assert_eq!(resp.status(), 200, "{}", resp.text().await?);
    Ok(())
}
