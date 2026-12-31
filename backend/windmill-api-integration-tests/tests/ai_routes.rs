use serde_json::json;
use sqlx::{Pool, Postgres};
use windmill_test_utils::*;

fn client() -> reqwest::Client {
    reqwest::Client::new()
}

fn authed(builder: reqwest::RequestBuilder) -> reqwest::RequestBuilder {
    builder.header("Authorization", "Bearer SECRET_TOKEN")
}

fn authed_with(builder: reqwest::RequestBuilder, token: &str) -> reqwest::RequestBuilder {
    builder.header("Authorization", format!("Bearer {token}"))
}

fn assert_2xx(status: u16, body: &str, endpoint: &str) {
    assert!(
        (200..300).contains(&status),
        "{endpoint} returned {status}: {body}",
    );
}

/// Start a mock AI API answering a chat completion whose content is the request body it got.
async fn start_mock_ai_api() -> u16 {
    use axum::{response::IntoResponse, routing::post, Json, Router};

    let app = Router::new().fallback(post(|body: String| async move {
        let streams =
            serde_json::from_str::<serde_json::Value>(&body).is_ok_and(|v| v["stream"] == true);
        if streams {
            // OpenAI Responses API events, which `/ai/complete` reads.
            let delta = json!({"type": "response.output_text.delta", "delta": body});
            let done = json!({"type": "response.completed", "response": {}});
            return (
                [("content-type", "text/event-stream")],
                format!("data: {delta}\n\ndata: {done}\n\n"),
            )
                .into_response();
        }
        Json(json!({
            "id": "chatcmpl-test",
            "object": "chat.completion",
            "choices": [{"message": {"role": "assistant", "content": body}}]
        }))
        .into_response()
    }));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    port
}

#[sqlx::test(migrations = "../migrations", fixtures("base"))]
async fn test_ai_proxy_endpoints(db: Pool<Postgres>) -> anyhow::Result<()> {
    initialize_tracing().await;
    // Allow the mock AI API on 127.0.0.1 to pass the SSRF check
    std::env::set_var("ALLOW_PRIVATE_AI_BASE_URLS", "true");
    let server = ApiServer::start(db.clone()).await?;
    let port = server.addr.port();

    // Start mock AI API
    let mock_port = start_mock_ai_api().await;
    let mock_url = format!("http://127.0.0.1:{mock_port}/v1");

    // Create an openai resource pointing to the mock
    let resp = authed(
        client()
            .post(format!(
                "http://localhost:{port}/api/w/test-workspace/resources/create"
            ))
            .json(&json!({
                "path": "f/ai/openai_config",
                "resource_type": "openai",
                "value": {
                    "api_key": "test-key",
                    "base_url": mock_url
                }
            })),
    )
    .send()
    .await?;
    assert_2xx(
        resp.status().as_u16(),
        &resp.text().await?,
        "create openai resource",
    );

    // Set ai_config on workspace_settings directly via SQL
    sqlx::query(
        "UPDATE workspace_settings SET ai_config = $1::jsonb WHERE workspace_id = 'test-workspace'",
    )
    .bind(json!({
        "providers": {
            "openai": {
                "resource_path": "f/ai/openai_config",
                "models": ["gpt-4", "gpt-3.5-turbo"]
            }
        },
        "default_model": {"provider": "openai", "model": "gpt-4/thinking"},
        "max_tokens_per_model": {"openai:gpt-4": 100}
    }))
    .execute(&db)
    .await?;

    let proxy = |body: &'static str| {
        authed(
            client()
                .post(format!(
                    "http://localhost:{port}/api/w/test-workspace/ai/proxy/chat/completions"
                ))
                .header("X-Provider", "openai")
                .header("Content-Type", "application/json")
                .body(body),
        )
        .send()
    };
    let complete = |body: serde_json::Value| {
        authed(
            client()
                .post(format!(
                    "http://localhost:{port}/api/w/test-workspace/ai/complete"
                ))
                .json(&body),
        )
        .send()
    };

    // An enabled model with no token limit reaches upstream byte for byte.
    let sent = r#"{ "messages": [{"role": "user", "content": "hi"}], "model": "gpt-3.5-turbo" }"#;
    let resp = proxy(sent).await?;
    let status = resp.status().as_u16();
    let body = resp.text().await?;
    assert_2xx(status, &body, "POST /ai/proxy/chat/completions");
    let received: serde_json::Value = serde_json::from_str(&body)?;
    assert_eq!(received["choices"][0]["message"]["content"], sent);

    // A limited model's output is capped, in the field the provider reads.
    let resp = proxy(
        r#"{"model": "gpt-4", "max_completion_tokens": 5000, "max_output_tokens": 9000, "messages": []}"#,
    )
    .await?;
    let status = resp.status().as_u16();
    let body = resp.text().await?;
    assert_2xx(
        status,
        &body,
        "POST /ai/proxy/chat/completions with a limit",
    );
    let received: serde_json::Value = serde_json::from_str(&body)?;
    let upstream: serde_json::Value = serde_json::from_str(
        received["choices"][0]["message"]["content"]
            .as_str()
            .unwrap(),
    )?;
    assert_eq!(
        upstream["max_completion_tokens"], 100,
        "upstream got: {upstream}"
    );
    assert!(
        upstream.get("max_output_tokens").is_none(),
        "upstream got: {upstream}"
    );

    // The workspace's key is not spent on a model the admin has not enabled.
    let resp =
        proxy(r#"{"model": "gpt-4o", "messages": [{"role": "user", "content": "hi"}]}"#).await?;
    assert_eq!(resp.status().as_u16(), 400, "proxy: {}", resp.text().await?);
    let resp = complete(json!({
        "system": "s",
        "user": "hi",
        "model": {"provider": "openai", "model": "gpt-4o"}
    }))
    .await?;
    assert_eq!(
        resp.status().as_u16(),
        400,
        "complete: {}",
        resp.text().await?
    );

    // A legacy `/thinking` default runs as the model without the suffix.
    let resp = complete(json!({"system": "s", "user": "hi"})).await?;
    let status = resp.status().as_u16();
    let body = resp.text().await?;
    assert_2xx(status, &body, "POST /ai/complete with the default model");
    let text = serde_json::from_str::<serde_json::Value>(&body)?["text"]
        .as_str()
        .unwrap_or_default()
        .to_string();
    let upstream: serde_json::Value = serde_json::from_str(&text)?;
    assert_eq!(upstream["model"], "gpt-4", "upstream got: {text}");

    let resp = complete(json!({
        "system": "s",
        "user": "hi",
        "model": {"provider": "openai", "model": "gpt-4"},
        "max_tokens": 5000
    }))
    .await?;
    let status = resp.status().as_u16();
    let body = resp.text().await?;
    assert_2xx(status, &body, "POST /ai/complete with a larger max_tokens");
    let text = serde_json::from_str::<serde_json::Value>(&body)?["text"]
        .as_str()
        .unwrap_or_default()
        .to_string();
    let upstream: serde_json::Value = serde_json::from_str(&text)?;
    assert_eq!(upstream["max_output_tokens"], 100, "upstream got: {text}");

    Ok(())
}

/// Regression test for WIN-1971: the AI proxy's X-Resource-Path header must
/// honour resource RLS so that a low-privilege user cannot point the proxy
/// at a resource they are not allowed to read.
#[sqlx::test(migrations = "../migrations", fixtures("base"))]
async fn test_ai_proxy_x_resource_path_enforces_rls(db: Pool<Postgres>) -> anyhow::Result<()> {
    initialize_tracing().await;
    std::env::set_var("ALLOW_PRIVATE_AI_BASE_URLS", "true");
    let server = ApiServer::start(db.clone()).await?;
    let port = server.addr.port();

    let mock_port = start_mock_ai_api().await;
    let mock_url = format!("http://127.0.0.1:{mock_port}/v1");

    // Resource owned by test-user (admin). With default extra_perms {} the
    // RLS `see_own` policy restricts SELECT to user `test-user`.
    sqlx::query(
        "INSERT INTO resource (workspace_id, path, value, resource_type, extra_perms, created_by) \
         VALUES ('test-workspace', 'u/test-user/restricted_openai', $1::jsonb, 'openai', '{}', 'test-user')",
    )
    .bind(json!({
        "api_key": "sk-secret-restricted",
        "base_url": mock_url,
    }))
    .execute(&db)
    .await?;

    // Sanity-check: normal resource API rejects test-user-3 (non-admin) for the restricted path.
    let resp = authed_with(
        client().get(format!(
            "http://localhost:{port}/api/w/test-workspace/resources/get/u/test-user/restricted_openai"
        )),
        "SECRET_TOKEN_3",
    )
    .send()
    .await?;
    assert!(
        resp.status().as_u16() >= 400,
        "normal resource API should deny test-user-3 reading restricted resource, got {}",
        resp.status()
    );

    // The vulnerability: as a non-admin user, point X-Resource-Path at the
    // restricted resource. Must be rejected before the proxy fetches/uses it.
    let resp = authed_with(
        client()
            .post(format!(
                "http://localhost:{port}/api/w/test-workspace/ai/proxy/chat/completions"
            ))
            .header("X-Provider", "openai")
            .header("X-Resource-Path", "u/test-user/restricted_openai")
            .json(&json!({
                "model": "gpt-4",
                "messages": [{"role": "user", "content": "hi"}]
            })),
        "SECRET_TOKEN_3",
    )
    .send()
    .await?;
    let status = resp.status().as_u16();
    let body = resp.text().await?;
    assert!(
        status >= 400,
        "non-admin user should be rejected when X-Resource-Path points at a resource they cannot read, got {status}: {body}",
    );

    // A resource the non-admin owns must still work through X-Resource-Path.
    sqlx::query(
        "INSERT INTO resource (workspace_id, path, value, resource_type, extra_perms, created_by) \
         VALUES ('test-workspace', 'u/test-user-3/own_openai', $1::jsonb, 'openai', '{}', 'test-user-3')",
    )
    .bind(json!({
        "api_key": "sk-self",
        "base_url": mock_url,
    }))
    .execute(&db)
    .await?;

    let resp = authed_with(
        client()
            .post(format!(
                "http://localhost:{port}/api/w/test-workspace/ai/proxy/chat/completions"
            ))
            .header("X-Provider", "openai")
            .header("X-Resource-Path", "u/test-user-3/own_openai")
            .json(&json!({
                "model": "gpt-4",
                "messages": [{"role": "user", "content": "hi"}]
            })),
        "SECRET_TOKEN_3",
    )
    .send()
    .await?;
    assert_2xx(
        resp.status().as_u16(),
        &resp.text().await?,
        "non-admin with X-Resource-Path on owned resource",
    );

    // Admin must still be able to use X-Resource-Path on any resource.
    let resp = authed(
        client()
            .post(format!(
                "http://localhost:{port}/api/w/test-workspace/ai/proxy/chat/completions"
            ))
            .header("X-Provider", "openai")
            .header("X-Resource-Path", "u/test-user/restricted_openai")
            .json(&json!({
                "model": "gpt-4",
                "messages": [{"role": "user", "content": "hi"}]
            })),
    )
    .send()
    .await?;
    assert_2xx(
        resp.status().as_u16(),
        &resp.text().await?,
        "admin with X-Resource-Path on restricted resource",
    );

    Ok(())
}

/// An unsaved resource value sent in X-Resource-Value is what the upstream is called
/// with, and a scoped token cannot use it to read a variable outside its scopes.
#[sqlx::test(migrations = "../migrations", fixtures("base"))]
async fn test_ai_proxy_x_resource_value(db: Pool<Postgres>) -> anyhow::Result<()> {
    use axum::{http::HeaderMap, http::StatusCode, routing::post, Json, Router};

    initialize_tracing().await;
    std::env::set_var("ALLOW_PRIVATE_AI_BASE_URLS", "true");
    let server = ApiServer::start(db.clone()).await?;
    let port = server.addr.port();

    // Only answers the key carried by the header, so another credential source fails.
    let app = Router::new().fallback(post(|headers: HeaderMap| async move {
        if headers.get("authorization").and_then(|v| v.to_str().ok()) == Some("Bearer sk-unsaved") {
            Ok(Json(json!({
                "id": "chatcmpl-test",
                "object": "chat.completion",
                "choices": [{"message": {"role": "assistant", "content": "hello"}}]
            })))
        } else {
            Err(StatusCode::UNAUTHORIZED)
        }
    }));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let base_url = format!("http://127.0.0.1:{}/v1", listener.local_addr()?.port());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });

    sqlx::query(
        "INSERT INTO token (token_hash, token_prefix, token, email, label, super_admin, scopes) \
         VALUES (encode(sha256('SCOPED_AI_TOKEN'::bytea), 'hex'), 'SCOPED_AI_', 'SCOPED_AI_TOKEN', \
                 'test@windmill.dev', 'scoped', true, ARRAY['ai:write', 'resources:write'])",
    )
    .execute(&db)
    .await?;

    let send = |api_key: &'static str, token: &'static str| {
        let value = json!({ "api_key": api_key, "base_url": base_url }).to_string();
        let encoded: String = value.bytes().map(|b| format!("%{b:02X}")).collect();
        authed_with(
            client()
                .post(format!(
                    "http://localhost:{port}/api/w/test-workspace/ai/proxy/chat/completions"
                ))
                .header("X-Provider", "openai")
                .header("X-Resource-Value", encoded)
                .json(&json!({
                    "model": "gpt-4",
                    "messages": [{"role": "user", "content": "hi"}]
                })),
            token,
        )
        .send()
    };

    let resp = send("sk-unsaved", "SECRET_TOKEN").await?;
    assert_2xx(
        resp.status().as_u16(),
        &resp.text().await?,
        "X-Resource-Value with an unsaved resource",
    );

    let resp = send("sk-other", "SECRET_TOKEN").await?;
    assert!(
        resp.status().as_u16() >= 400,
        "a different key must reach the upstream as is"
    );

    let resp = send("$var:u/test-user/secret", "SCOPED_AI_TOKEN").await?;
    let body = resp.text().await?;
    assert!(
        body.contains("variables:read:u/test-user/secret"),
        "a token without variables:read must not resolve a $var: reference, got: {body}"
    );

    Ok(())
}

/// A `$var:` reference in a resource's custom headers reaches the upstream resolved.
#[sqlx::test(migrations = "../migrations", fixtures("base"))]
async fn test_ai_proxy_resolves_header_var_refs(db: Pool<Postgres>) -> anyhow::Result<()> {
    use axum::{http::HeaderMap, http::StatusCode, routing::post, Json, Router};

    initialize_tracing().await;
    std::env::set_var("ALLOW_PRIVATE_AI_BASE_URLS", "true");
    let server = ApiServer::start(db.clone()).await?;
    let port = server.addr.port();

    let app = Router::new().fallback(post(|headers: HeaderMap| async move {
        if headers
            .get("x-subscription-key")
            .and_then(|v| v.to_str().ok())
            == Some("sub-key")
        {
            Ok(Json(json!({
                "id": "chatcmpl-test",
                "object": "chat.completion",
                "choices": [{"message": {"role": "assistant", "content": "hello"}}]
            })))
        } else {
            Err(StatusCode::UNAUTHORIZED)
        }
    }));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let base_url = format!("http://127.0.0.1:{}/v1", listener.local_addr()?.port());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });

    sqlx::query(
        "INSERT INTO variable (workspace_id, path, value, is_secret, description, extra_perms) \
         VALUES ('test-workspace', 'f/ai/sub_key', 'sub-key', false, '', '{}'::jsonb)",
    )
    .execute(&db)
    .await?;

    let value = json!({
        "api_key": "sk-test",
        "base_url": base_url,
        "headers": { "X-Subscription-Key": "$var:f/ai/sub_key" }
    })
    .to_string();
    let encoded: String = value.bytes().map(|b| format!("%{b:02X}")).collect();
    let resp = authed(
        client()
            .post(format!(
                "http://localhost:{port}/api/w/test-workspace/ai/proxy/chat/completions"
            ))
            .header("X-Provider", "customai")
            .header("X-Resource-Value", encoded)
            .json(&json!({
                "model": "gpt-4",
                "messages": [{"role": "user", "content": "hi"}]
            })),
    )
    .send()
    .await?;
    assert_2xx(
        resp.status().as_u16(),
        &resp.text().await?,
        "a $var: reference in a custom header must be resolved",
    );

    Ok(())
}
