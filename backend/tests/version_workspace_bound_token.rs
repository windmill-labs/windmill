//! `/api/version` shows the exact version to a token bound to a workspace, which opens no other
//! route outside that workspace, and only the edition to a token that is no longer usable there.

use sqlx::{Pool, Postgres};
use windmill_test_utils::*;

#[sqlx::test(fixtures("base"))]
async fn test_version_for_workspace_bound_token(db: Pool<Postgres>) -> anyhow::Result<()> {
    let server = ApiServer::start(db.clone()).await?;
    let api = format!("http://localhost:{}/api", server.addr.port());
    let http = reqwest::Client::new();

    for (token, email, scopes, expired) in [
        ("VERSION_BOUND", "test2@windmill.dev", None, false),
        (
            "VERSION_SCOPED",
            "test2@windmill.dev",
            Some(vec!["resources:read"]),
            false,
        ),
        (
            "VERSION_APP_VIEWER",
            "test2@windmill.dev",
            Some(vec!["raw_app_sdk"]),
            false,
        ),
        ("VERSION_EXPIRED", "test2@windmill.dev", None, true),
        ("VERSION_NOT_MEMBER", "stranger@windmill.dev", None, false),
    ] {
        sqlx::query(
            "INSERT INTO token (token_hash, token_prefix, email, label, super_admin, workspace_id,
                                scopes, expiration)
             VALUES (encode(sha256($1::bytea), 'hex'), left($1, 10), $2, 'ci', false, 'test-workspace', $3,
                     CASE WHEN $4 THEN now() - interval '1 hour' END)",
        )
        .bind(token)
        .bind(email)
        .bind(scopes)
        .bind(expired)
        .execute(&db)
        .await?;
    }

    let get = |path: &'static str, token: &'static str| {
        http.get(format!("{api}/{path}")).bearer_auth(token).send()
    };
    for (token, exact) in [
        ("VERSION_BOUND", true),
        ("VERSION_SCOPED", true),
        ("VERSION_APP_VIEWER", false),
        ("VERSION_EXPIRED", false),
        ("VERSION_NOT_MEMBER", false),
        ("VERSION_UNKNOWN", false),
    ] {
        let r = get("version", token).await?;
        assert_eq!(r.status(), 200, "{token}");
        assert_eq!(r.text().await?.contains(' '), exact, "{token}");
    }
    // Introspection reports the verdict the route itself gives.
    for (token, allowed) in [("VERSION_BOUND", true), ("VERSION_APP_VIEWER", false)] {
        let r = get("tokens/introspect?path=/api/version", token).await?;
        assert_eq!(r.status(), 200, "{token}");
        let body: serde_json::Value = r.json().await?;
        assert_eq!(body["route"]["allowed"], allowed, "{token}: {body}");
    }
    // Uses the identity cached by the calls above.
    for path in ["users/whoami", "uptodate", "workspaces/list"] {
        assert_eq!(get(path, "VERSION_BOUND").await?.status(), 401, "{path}");
    }
    Ok(())
}
