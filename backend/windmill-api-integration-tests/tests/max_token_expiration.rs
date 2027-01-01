//! `max_token_expiration_days`: the instance-wide ceiling on how far ahead a token a caller
//! picks the lifetime of may expire, and the service-account exemption.

use serde_json::json;
use sqlx::types::chrono::{DateTime, Utc};
use sqlx::{Pool, Postgres};
use windmill_test_utils::*;

const DAY: u64 = 24 * 60 * 60;

fn client() -> reqwest::Client {
    reqwest::Client::new()
}

fn from_now(secs: u64) -> DateTime<Utc> {
    Utc::now() + std::time::Duration::from_secs(secs)
}

async fn set_max(db: &Pool<Postgres>, value: serde_json::Value) {
    sqlx::query(
        "INSERT INTO global_settings (name, value) VALUES ('max_token_expiration_days', $1)
         ON CONFLICT (name) DO UPDATE SET value = EXCLUDED.value",
    )
    .bind(value)
    .execute(db)
    .await
    .unwrap();
}

/// Mints as `test2@windmill.dev`, a plain member of `test-workspace`.
async fn create_token(port: u16, body: serde_json::Value) -> reqwest::Response {
    client()
        .post(format!("http://localhost:{port}/api/users/tokens/create"))
        .header("Authorization", "Bearer SECRET_TOKEN_2")
        .json(&body)
        .send()
        .await
        .unwrap()
}

async fn stored_expiration(db: &Pool<Postgres>, label: &str) -> Option<DateTime<Utc>> {
    sqlx::query_scalar::<_, Option<DateTime<Utc>>>("SELECT expiration FROM token WHERE label = $1")
        .bind(label)
        .fetch_one(db)
        .await
        .unwrap()
}

#[sqlx::test(migrations = "../migrations", fixtures("base"))]
async fn test_max_token_expiration_days_shortens_user_tokens(
    db: Pool<Postgres>,
) -> anyhow::Result<()> {
    initialize_tracing().await;
    let server = ApiServer::start(db.clone()).await?;
    let port = server.addr.port();

    let resp = create_token(port, json!({ "label": "unset" })).await;
    assert_eq!(resp.status(), 201);
    assert_eq!(
        stored_expiration(&db, "unset").await,
        None,
        "with no setting a token may still have no expiration"
    );

    // Refused at write time: the token routes can only read a value they cannot parse as no
    // ceiling at all.
    let resp = client()
        .post(format!(
            "http://localhost:{port}/api/settings/global/max_token_expiration_days"
        ))
        .header("Authorization", "Bearer SECRET_TOKEN")
        .json(&json!({ "value": 7.5 }))
        .send()
        .await?;
    assert_eq!(resp.status(), 400);

    set_max(&db, json!(7)).await;

    // The token form reads the ceiling as whoever is creating the token, usually not a
    // superadmin, so it can offer only expirations the server would keep.
    let resp = client()
        .get(format!(
            "http://localhost:{port}/api/settings/global/max_token_expiration_days"
        ))
        .header("Authorization", "Bearer SECRET_TOKEN_2")
        .send()
        .await?;
    assert_eq!(resp.status(), 200);
    assert_eq!(resp.text().await?, "7");

    let resp = create_token(port, json!({ "label": "none asked" })).await;
    assert_eq!(resp.status(), 201);
    let expiration = stored_expiration(&db, "none asked")
        .await
        .expect("a token asking for no expiration gets the ceiling");
    assert!(
        expiration > from_now(6 * DAY) && expiration <= from_now(7 * DAY),
        "expected the 7 day ceiling, got {expiration}"
    );

    let resp = create_token(
        port,
        json!({ "label": "past the ceiling", "expiration": from_now(30 * DAY) }),
    )
    .await;
    assert_eq!(resp.status(), 201);
    let expiration = stored_expiration(&db, "past the ceiling").await.unwrap();
    assert!(
        expiration > from_now(6 * DAY) && expiration <= from_now(7 * DAY),
        "expected an expiration past the ceiling to be shortened to it, got {expiration}"
    );

    let resp = create_token(
        port,
        json!({ "label": "within", "expiration": from_now(3 * DAY) }),
    )
    .await;
    assert_eq!(resp.status(), 201);
    let expiration = stored_expiration(&db, "within").await.unwrap();
    assert!(
        expiration <= from_now(3 * DAY),
        "an expiration within the ceiling must be kept, got {expiration}"
    );

    // The settings UI stores an integer, but the YAML instance config and config sync can write
    // the same whole number as a string or as `5.0`. Reading either as "unset" would silently
    // drop the ceiling, while the token form (`parseMaxTokenExpirationDays`) still showed it.
    for (stored, label) in [
        (json!("5"), "string setting"),
        (json!(5.0), "float setting"),
    ] {
        set_max(&db, stored).await;
        let resp = create_token(port, json!({ "label": label })).await;
        assert_eq!(resp.status(), 201);
        let expiration = stored_expiration(&db, label).await;
        assert!(
            expiration.is_some_and(|e| e > from_now(4 * DAY) && e <= from_now(5 * DAY)),
            "{label}: expected the 5 day ceiling, got {expiration:?}"
        );
    }

    // A superadmin impersonating a user picks the lifetime too, so the ceiling applies there;
    // left out, it would be the one way to mint a token that never expires.
    let resp = client()
        .post(format!(
            "http://localhost:{port}/api/users/tokens/impersonate"
        ))
        .header("Authorization", "Bearer SECRET_TOKEN")
        .json(&json!({ "label": "impersonated", "impersonate_email": "test3@windmill.dev" }))
        .send()
        .await?;
    assert_eq!(resp.status(), 201);
    assert!(
        stored_expiration(&db, "impersonated").await.is_some(),
        "an impersonation token asking for no expiration gets the ceiling"
    );

    Ok(())
}

#[sqlx::test(migrations = "../migrations", fixtures("base"))]
async fn test_service_accounts_are_exempt(db: Pool<Postgres>) -> anyhow::Result<()> {
    initialize_tracing().await;
    let server = ApiServer::start(db.clone()).await?;
    let port = server.addr.port();

    set_max(&db, json!(7)).await;
    // The same email is a service account in one workspace and an ordinary user in another.
    sqlx::query(
        "UPDATE usr SET is_service_account = true
         WHERE email = 'test2@windmill.dev' AND workspace_id = 'test-workspace'",
    )
    .execute(&db)
    .await?;
    sqlx::query("INSERT INTO workspace (id, name, owner) VALUES ('other', 'other', 'test-user')")
        .execute(&db)
        .await?;
    sqlx::query("INSERT INTO workspace_settings (workspace_id) VALUES ('other')")
        .execute(&db)
        .await?;
    sqlx::query(
        "INSERT INTO usr (workspace_id, email, username, is_admin, role)
         VALUES ('other', 'test2@windmill.dev', 'test-user-2', false, 'User')",
    )
    .execute(&db)
    .await?;

    // The token form decides the exemption from this list, so it must carry each membership's flag.
    let memberships: serde_json::Value = client()
        .get(format!("http://localhost:{port}/api/workspaces/users"))
        .header("Authorization", "Bearer SECRET_TOKEN_2")
        .send()
        .await?
        .json()
        .await?;
    for (workspace, is_service_account) in [("test-workspace", true), ("other", false)] {
        let membership = memberships["workspaces"]
            .as_array()
            .and_then(|ws| ws.iter().find(|w| w["id"] == workspace))
            .unwrap_or_else(|| panic!("{workspace} missing from {memberships}"));
        assert_eq!(membership["is_service_account"], json!(is_service_account));
    }

    for (label, workspace_id, exempt) in [
        ("own workspace", Some("test-workspace"), true),
        ("other workspace", Some("other"), false),
        // A workspace-less token has no workspace to match, so a service account anywhere counts.
        ("global", None, true),
    ] {
        let resp = create_token(
            port,
            json!({ "label": label, "workspace_id": workspace_id }),
        )
        .await;
        assert_eq!(resp.status(), 201);
        assert_eq!(
            stored_expiration(&db, label).await.is_none(),
            exempt,
            "{label}: expected exempt = {exempt}"
        );
    }

    // Impersonation checks the impersonated account, not the superadmin minting the token.
    let resp = client()
        .post(format!(
            "http://localhost:{port}/api/users/tokens/impersonate"
        ))
        .header("Authorization", "Bearer SECRET_TOKEN")
        .json(&json!({ "label": "impersonated service account", "impersonate_email": "test2@windmill.dev" }))
        .send()
        .await?;
    assert_eq!(resp.status(), 201);
    assert_eq!(
        stored_expiration(&db, "impersonated service account").await,
        None
    );

    Ok(())
}

/// A token's own tokens expire no later than it does, and only a session is renewed; a session
/// stands for its user, so neither applies to it, and a token a session created with
/// `unbounded_mint_expiry` mints like one. An expiration a personal token names past its own is
/// refused, not shortened; an impersonation or job token's is still shortened.
#[sqlx::test(migrations = "../migrations", fixtures("base"))]
async fn test_token_minted_by_a_token_expires_with_it(db: Pool<Postgres>) -> anyhow::Result<()> {
    initialize_tracing().await;
    let server = ApiServer::start(db.clone()).await?;
    let base = format!("http://localhost:{}/api", server.addr.port());
    let parent_expiry = from_now(3600);
    for (token, label, expiration, unbounded) in [
        ("SHORT_TOKEN", "short", parent_expiry, false),
        ("SESSION_TOKEN", "session", from_now(DAY), false),
        ("UNBOUNDED_TOKEN", "cli-login:test2", from_now(DAY), true),
        (
            "IMPERSONATION_TOKEN",
            "impersonation:test2@windmill.dev",
            parent_expiry,
            false,
        ),
    ] {
        sqlx::query(
            "INSERT INTO token
                 (token_hash, token_prefix, email, label, expiration, unbounded_mint_expiry)
             VALUES (encode(sha256($1::bytea), 'hex'), 'TEST', 'test2@windmill.dev', $2, $3, $4)",
        )
        .bind(token)
        .bind(label)
        .bind(expiration)
        .bind(unbounded)
        .execute(&db)
        .await?;
    }
    let mint = |bearer: &'static str, label: &'static str, expiration: Option<DateTime<Utc>>| {
        client()
            .post(format!("{base}/users/tokens/create"))
            .bearer_auth(bearer)
            .json(&json!({ "label": label, "expiration": expiration }))
            .send()
    };
    let refused = mint("SHORT_TOKEN", "from-short", Some(from_now(30 * DAY))).await?;
    assert_eq!(refused.status(), 400);
    assert!(refused
        .text()
        .await?
        .contains("cannot create one expiring later"));

    let unset = mint("SHORT_TOKEN", "from-short-unset", None).await?;
    assert_eq!(unset.status(), 201);
    let header = unset
        .headers()
        .get("x-windmill-token-expiration")
        .expect("granted expiration header")
        .to_str()?
        .parse::<DateTime<Utc>>()?;
    let from_short = stored_expiration(&db, "from-short-unset").await.unwrap();
    assert!(
        (from_short - parent_expiry).num_seconds().abs() <= 1,
        "{from_short}"
    );
    assert!((header - from_short).num_seconds().abs() <= 1, "{header}");

    // The editor asks for a 72h language-server token while impersonating a 24h service account.
    let impersonating = mint(
        "IMPERSONATION_TOKEN",
        "from-impersonation",
        Some(from_now(3 * DAY)),
    )
    .await?;
    assert_eq!(impersonating.status(), 201);
    let shortened = stored_expiration(&db, "from-impersonation").await.unwrap();
    assert!(
        (shortened - parent_expiry).num_seconds().abs() <= 1,
        "{shortened}"
    );

    let asked = from_now(600);
    let within = mint("SHORT_TOKEN", "from-short-within", Some(asked)).await?;
    assert_eq!(within.status(), 201);
    let kept = stored_expiration(&db, "from-short-within").await.unwrap();
    assert!((kept - asked).num_seconds().abs() <= 1, "{kept} vs {asked}");

    assert_eq!(
        mint("SESSION_TOKEN", "from-session", Some(from_now(30 * DAY)))
            .await?
            .status(),
        201
    );
    assert!(stored_expiration(&db, "from-session").await.unwrap() > from_now(29 * DAY));
    assert_eq!(
        mint(
            "UNBOUNDED_TOKEN",
            "from-unbounded",
            Some(from_now(30 * DAY))
        )
        .await?
        .status(),
        201
    );
    assert!(stored_expiration(&db, "from-unbounded").await.unwrap() > from_now(29 * DAY));

    // Only a session grants the flag, and a token carrying it cannot pass it on.
    let flag = |bearer: &'static str, label: &'static str| {
        client()
            .post(format!("{base}/users/tokens/create"))
            .bearer_auth(bearer)
            .json(&json!({ "label": label, "unbounded_mint_expiry": true }))
            .send()
    };
    assert_eq!(flag("SHORT_TOKEN", "flag-from-short").await?.status(), 400);
    assert_eq!(
        flag("UNBOUNDED_TOKEN", "flag-from-unbounded")
            .await?
            .status(),
        400
    );
    // The flagged token the session creates expires in an hour, yet mints a 30-day token.
    let granted = client()
        .post(format!("{base}/users/tokens/create"))
        .bearer_auth("SESSION_TOKEN")
        .json(&json!({
            "label": "flag-from-session",
            "unbounded_mint_expiry": true,
            "expiration": from_now(3600),
        }))
        .send()
        .await?;
    assert_eq!(granted.status(), 201);
    let flagged_token = granted.text().await?;
    let long = client()
        .post(format!("{base}/users/tokens/create"))
        .bearer_auth(&flagged_token)
        .json(&json!({ "label": "from-flag-from-session", "expiration": from_now(30 * DAY) }))
        .send()
        .await?;
    assert_eq!(long.status(), 201);
    assert!(
        stored_expiration(&db, "from-flag-from-session")
            .await
            .unwrap()
            > from_now(29 * DAY)
    );
    // A system label hides a token's other risks, not this one.
    let borrowed = client()
        .post(format!("{base}/users/tokens/create"))
        .bearer_auth("SESSION_TOKEN")
        .json(&json!({
            "label": "debugger-token",
            "unbounded_mint_expiry": true,
            "expiration": from_now(3600),
        }))
        .send()
        .await?;
    assert_eq!(borrowed.status(), 201);
    let flagged = |label: &'static str| {
        sqlx::query_scalar::<_, bool>("SELECT unbounded_mint_expiry FROM token WHERE label = $1")
            .bind(label)
            .fetch_one(&db)
    };
    assert!(flagged("flag-from-session").await?);
    assert!(!flagged("from-unbounded").await?);
    let risks: Vec<String> =
        sqlx::query_scalar("SELECT risks FROM token_risk WHERE label = 'flag-from-session'")
            .fetch_one(&db)
            .await?;
    assert!(
        risks.contains(&"unbounded_mint_expiry".to_string()),
        "{risks:?}"
    );
    let risks: Vec<String> =
        sqlx::query_scalar("SELECT risks FROM token_risk WHERE label = 'debugger-token'")
            .fetch_one(&db)
            .await?;
    assert_eq!(risks, vec!["unbounded_mint_expiry".to_string()]);

    let refresh = |bearer: &'static str| {
        client()
            .get(format!("{base}/users/refresh_token"))
            .bearer_auth(bearer)
            .send()
    };
    let refused = refresh("SHORT_TOKEN").await?;
    assert_eq!(refused.status(), 400);
    assert!(refused.headers().get("set-cookie").is_none());
    assert!(refused.text().await?.contains("not a session"));
    let renewed = refresh("SESSION_TOKEN").await?;
    assert!(renewed.headers().get("set-cookie").is_some());
    Ok(())
}
