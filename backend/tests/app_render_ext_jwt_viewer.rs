//! A viewer authenticated by an external JWT (`jwt_ext_`) has no `usr` row, yet is a
//! member of the workspace its JWT names, so it keeps the publisher's unsandboxed
//! render. When the publisher isolates the app, its embed token must authenticate
//! without `usr`: a `token` row owned by the viewer's email never would, and the
//! embedded app would reload forever on 401s.
//!
//! The RSA keypair is a fixed test vector: `JWT_EXT_PUBLIC_KEY` is read once per
//! process, so it is set before the server first authenticates a `jwt_ext_` bearer.

#![cfg(all(feature = "enterprise", feature = "private"))]

use std::time::{SystemTime, UNIX_EPOCH};

use jsonwebtoken::{encode, Algorithm, EncodingKey, Header};
use serde_json::json;
use sqlx::{Pool, Postgres};
use windmill_test_utils::*;

const PRIV: &str = "-----BEGIN PRIVATE KEY-----\nMIIEvgIBADANBgkqhkiG9w0BAQEFAASCBKgwggSkAgEAAoIBAQDW0+VQN2+bO2ZA\nlXLaJgDvOxWL8Yt8JAjKxtBuoEXm7LKSlTRY/5IXPtfNu5NowYu2fW+4KUh89mQ4\ngg4oV6V7kS2qOBEUC4ODkxyKfOOfu+n+uTiZufD+xelaw2AClBFw8vzCIdzZofUJ\n8GJS9UNdEtUSYqzngV2QObN/cgN50JRJtymsbzgioOkvExGZY9qFOCpxxtsMBa/H\n6mwXPpAM4dO4cZq77aLn9erBjgBL5KaYZoHjMOSoWRCcY9mdgXx/FoR34Sk0khVF\n1JFAz1jD83+Yh9Y/slzCD2DL/6+GHa1lNwpaKDsYAQythHItErnKKJqsaaxdqHqU\nLGMzkKmDAgMBAAECggEAIShc0SrH8R++l+Kj8tkWyoCbbMQqu/hxMEsgyf0MN6j6\nTvb0jiAJk8jr/3cfjiBWyM3yO8HeIbDYpdgns0ED67SWuxp4QwMb7hJQv2yoqB5A\nREP2YSklR02TckzhjsRShNUcVM0WjLNwt3NWLxO9V/+bdNZXdaFZUvTKUwttTz8C\ncpsn2+Xw97NJk+xho2T0ddLpgP7gHORQ8Hwa8xyEXHWWftCaTw/1i61JGO5c6BvX\ncTAAsGpdSBQXEskwNc6J6v4KtcbE71FQM5wtxjbLIkt3etzJAMwByFd9Fm6gvprv\nyxugvgqI/XxCmK2+ecO5YNyxCzPJy/Om/9ZBuQAugQKBgQD7dZvFYQeB7IaoG5yB\ncIPj/mq7pGGrtpdBOsUUR9kDKV4b2b0AB3+itsfra3YXQz7aKhy7DSCdzM/iz7sy\n/mnfKuLJm8CNDApWmQIZpj+TMWHUWaZPqQtLFnTVnbu/lYrMevKs6o62AgQaVH1i\n/kVHlXl/r5M0ASagT2l9CcXjYQKBgQDatPRN5T/wcikjA1nxOvr+6L5vBiSwSvoJ\nIUGZ5qjvE4z09BrwUnsCtxsmCQ1i3zmCEP/p9AkUgAVPtP9dcF8TJECtp1S6CVx6\n6Qu6z+nimUTW1bGYd3KMZ+XKa1Uml0cliF9/wxnbRJdBsLQAqxxlN2G7guHZs/PI\nVGMGth6bYwKBgHzXaeu3fXuyizQA6VWWH9Tcpe7c8KTItRVscRXdic85BYD8PAo8\nrtCAwIaPxoRMHXNAvxzaqpvNaFRp3720c6mZaBjB2/nqxWMy+cj0MdIJDVHY5Gne\nOj4gOwcnFWRLgSp9y+evWATiwVi1I783D/w3KKgM6h9ChwPGCVBLvtRhAoGBAJtl\n0+i9KW9JTl1odjHnPIx/B0CP1uXEgGCYVqppsEMfWxp5j+KOWIUXYZzm9bH49j2q\noouzL/h29k8qRgA4ZfWN3r8ElDkTibhzejgknwS47qbPc77nsGZ/NFFdbkVbW9wZ\nR/HZyLd5xxeP3HZVHnn0nebEGoG7UU5YV3xfTuQNAoGBALKl0/GGg8A52+pV/0z1\n4ZSaP0/wBBk6IKMHCLM+4/2hWoNMW8SndD8HYegJ9TunxOGhuC0sXC0r/fAJ3HF8\nAjtlFwVPfLONjHEWwOG8ll77K9jy5eBDL+csySOHqHI9wzIyxSzKg65uDkIiP0ni\ndOQkC+Yq6YYGhMoOQShezBfm\n-----END PRIVATE KEY-----\n";
const PUB: &str = "-----BEGIN PUBLIC KEY-----\nMIIBIjANBgkqhkiG9w0BAQEFAAOCAQ8AMIIBCgKCAQEA1tPlUDdvmztmQJVy2iYA\n7zsVi/GLfCQIysbQbqBF5uyykpU0WP+SFz7XzbuTaMGLtn1vuClIfPZkOIIOKFel\ne5EtqjgRFAuDg5Mcinzjn7vp/rk4mbnw/sXpWsNgApQRcPL8wiHc2aH1CfBiUvVD\nXRLVEmKs54FdkDmzf3IDedCUSbcprG84IqDpLxMRmWPahTgqccbbDAWvx+psFz6Q\nDOHTuHGau+2i5/XqwY4AS+SmmGaB4zDkqFkQnGPZnYF8fxaEd+EpNJIVRdSRQM9Y\nw/N/mIfWP7Jcwg9gy/+vhh2tZTcKWig7GAEMrYRyLRK5yiiarGmsXah6lCxjM5Cp\ngwIDAQAB\n-----END PUBLIC KEY-----\n";

async fn create_app(
    client: &reqwest::Client,
    db: &Pool<Postgres>,
    ws: &str,
    path: &str,
    sandbox: bool,
) -> anyhow::Result<String> {
    let resp = client
        .post(format!("{ws}/apps/create"))
        .header("Authorization", "Bearer SECRET_TOKEN")
        .json(&json!({
            "path": path,
            "summary": "Embedded with an external JWT",
            "value": {},
            "policy": { "execution_mode": "publisher", "triggerables": {} }
        }))
        .send()
        .await?;
    assert_eq!(resp.status(), 201, "{}", resp.text().await?);
    if !sandbox {
        // Only an app that predates new apps running isolated may run unsandboxed.
        sqlx::query(
            "UPDATE app SET sandbox_optional = true,
                 policy = jsonb_set(policy, '{sandbox}', 'false') WHERE path = $1",
        )
        .bind(path)
        .execute(db)
        .await?;
    }
    // Read access through the group the JWT claims, as a publisher-mode app requires.
    sqlx::query("UPDATE app SET extra_perms = '{\"g/all\": false}' WHERE path = $1")
        .bind(path)
        .execute(db)
        .await?;
    Ok(client
        .get(format!("{ws}/apps/secret_of/{path}"))
        .header("Authorization", "Bearer SECRET_TOKEN")
        .send()
        .await?
        .text()
        .await?)
}

async fn get_json(
    client: &reqwest::Client,
    url: &str,
    bearer: &str,
) -> anyhow::Result<serde_json::Value> {
    let resp = client
        .get(url)
        .header("Authorization", format!("Bearer {bearer}"))
        .send()
        .await?;
    assert_eq!(resp.status(), 200, "{url}: {}", resp.text().await?);
    Ok(resp.json().await?)
}

#[sqlx::test(fixtures("base"))]
async fn ext_jwt_viewer_renders_embedded_apps(db: Pool<Postgres>) -> anyhow::Result<()> {
    unsafe { std::env::set_var("JWT_EXT_PUBLIC_KEY", PUB) };
    initialize_tracing().await;
    set_jwt_secret().await;
    let server = ApiServer::start(db.clone()).await?;
    let ws = format!(
        "http://localhost:{}/api/w/test-workspace",
        server.addr.port()
    );
    let client = reqwest::Client::new();
    let open_secret = create_app(&client, &db, &ws, "u/test-user/ext_jwt_open", false).await?;
    let isolated_secret =
        create_app(&client, &db, &ws, "u/test-user/ext_jwt_isolated", true).await?;

    let exp = SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs() + 3600;
    let jwt = encode(
        &Header::new(Algorithm::RS256),
        &json!({
            "email": "embedded@example.com",
            "username": "embedded",
            "is_admin": false,
            "is_operator": false,
            "groups": ["all"],
            "folders": [],
            "workspace_id": "test-workspace",
            "exp": exp,
        }),
        &EncodingKey::from_rsa_pem(PRIV.as_bytes())?,
    )?;
    let viewer = format!("jwt_ext_{jwt}");

    let body = get_json(
        &client,
        &format!("{ws}/apps_u/embed_token/{open_secret}"),
        &viewer,
    )
    .await?;
    assert_eq!(body["sandbox"], json!(false), "{body}");
    assert!(body["token"].is_null(), "no embed token to mint: {body}");

    let body = get_json(
        &client,
        &format!("{ws}/apps_u/embed_token/{isolated_secret}"),
        &viewer,
    )
    .await?;
    assert_eq!(body["sandbox"], json!(true), "{body}");
    let embed = body["token"]
        .as_str()
        .expect("an isolated render gets a token");
    let expiration: chrono::DateTime<chrono::Utc> =
        serde_json::from_value(body["expiration"].clone())?;
    assert!(
        expiration.timestamp() <= exp as i64,
        "capped on the viewer's JWT: {body}"
    );
    let whoami = get_json(&client, &format!("{ws}/users/whoami"), embed).await?;
    assert_eq!(whoami["email"], json!("embedded@example.com"));
    get_json(
        &client,
        &format!("{ws}/apps_u/public_app/{isolated_secret}"),
        embed,
    )
    .await?;
    // Held to the embed scopes: it cannot renew itself or reach another app.
    for url in [
        format!("{ws}/apps_u/embed_token/{isolated_secret}"),
        format!("{ws}/apps/get/p/u/test-user/ext_jwt_open"),
    ] {
        let status = client
            .get(&url)
            .header("Authorization", format!("Bearer {embed}"))
            .send()
            .await?
            .status();
        assert!(status == 401 || status == 403, "{url}: {status}");
    }

    let tokens: i64 = sqlx::query_scalar("SELECT count(*) FROM token WHERE email = $1")
        .bind("embedded@example.com")
        .fetch_one(&db)
        .await?;
    assert_eq!(tokens, 0);
    Ok(())
}
