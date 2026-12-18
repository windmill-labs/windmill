//! A member whose role lacks `code` may read a secret variable's metadata, and runs may use it,
//! but no route hands its plaintext back to that member's own credential.

use sqlx::{Pool, Postgres};
use windmill_test_utils::*;

const SECRET: &str = "S3CRET-LOAD-VALUE";

async fn get(base: &str, path: &str, token: &str) -> (u16, String) {
    let resp = reqwest::Client::new()
        .get(format!("{base}/{path}"))
        .header("Authorization", format!("Bearer {token}"))
        .send()
        .await
        .expect("request");
    (resp.status().as_u16(), resp.text().await.expect("body"))
}

#[sqlx::test(fixtures("base"))]
async fn test_role_without_code_cannot_load_secrets(db: Pool<Postgres>) -> anyhow::Result<()> {
    initialize_tracing().await;

    let mc = windmill_common::variables::build_crypt(&db, "test-workspace").await?;
    let shared = r#"{"u/test-user-2": false, "u/test-user-3": false}"#;
    sqlx::query(
        "INSERT INTO variable (workspace_id, path, value, is_secret, description, extra_perms)
         VALUES ('test-workspace', 'u/test-user/sec', $1, true, '', $2::jsonb)",
    )
    .bind(windmill_common::variables::encrypt(&mc, SECRET))
    .bind(shared)
    .execute(&db)
    .await?;
    sqlx::query(
        "INSERT INTO resource (workspace_id, path, value, resource_type, extra_perms, created_by)
         VALUES ('test-workspace', 'u/test-user/res', '{\"pw\": \"$var:u/test-user/sec\"}',
                 'any', $1::jsonb, 'test-user')",
    )
    .bind(shared)
    .execute(&db)
    .await?;
    sqlx::query(
        "UPDATE usr SET operator = true WHERE workspace_id = 'test-workspace' AND username = 'test-user-3'",
    )
    .execute(&db)
    .await?;

    let server = ApiServer::start(db.clone()).await?;
    let base = format!(
        "http://localhost:{}/api/w/test-workspace",
        server.addr.port()
    );

    for path in [
        "variables/get_value/u/test-user/sec",
        "variables/get/u/test-user/sec?decrypt_secret=true",
        "resources/get_value_interpolated/u/test-user/res",
        "workspaces/tarball?plain_secrets=true",
    ] {
        let (status, body) = get(&base, path, "SECRET_TOKEN_3").await;
        assert_eq!(status, 403, "operator on {path}: {body}");
        assert!(!body.contains(SECRET), "operator on {path} got the secret");
    }

    // Not asking to decrypt keeps the metadata readable.
    let (status, body) = get(&base, "variables/get/u/test-user/sec", "SECRET_TOKEN_3").await;
    assert_eq!(status, 200, "{body}");
    assert!(
        !body.contains(SECRET),
        "default read decrypted for the operator"
    );

    for path in [
        "variables/get_value/u/test-user/sec",
        "variables/get/u/test-user/sec",
        "resources/get_value_interpolated/u/test-user/res",
    ] {
        let (status, body) = get(&base, path, "SECRET_TOKEN_2").await;
        assert_eq!(status, 200, "developer on {path}: {body}");
        assert!(body.contains(SECRET), "developer on {path} lost the secret");
    }
    Ok(())
}
