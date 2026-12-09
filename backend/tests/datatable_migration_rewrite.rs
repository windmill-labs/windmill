//! A migration that has already run may be rewritten where `_wm_migrations` can record which SQL
//! ran. The database keeps the checksum of the SQL it ran, so the status shows the migration as
//! modified since, until someone acknowledges the new SQL as matching it.

use serde_json::{json, Value};
use sqlx::{Pool, Postgres};

use windmill_test_utils::*;

const ROLE: &str = "wm_dtmig_rewrite_role";
const ROLE_PASSWORD: &str = "wm_dtmig_rewrite_pwd";
const VERSION: i64 = 20260101000000;
const CODE_UP: &str = "CREATE TABLE widgets (id int);";

fn authed(b: reqwest::RequestBuilder) -> reqwest::RequestBuilder {
    b.header("Authorization", "Bearer DTMIG_ADMIN_TOKEN")
}

fn sha256_hex(s: &str) -> String {
    use sha2::{Digest, Sha256};
    hex::encode(Sha256::digest(s.as_bytes()))
}

#[sqlx::test(fixtures("datatable_migrations_grants"))]
async fn test_rewrite_an_applied_migration(db: Pool<Postgres>) -> anyhow::Result<()> {
    initialize_tracing().await;
    let opts = (*db.connect_options()).clone();
    let dbname = opts.get_database().expect("test database name").to_string();

    sqlx::query(&format!(
        "DO $$ BEGIN \
           CREATE ROLE {ROLE} LOGIN PASSWORD '{ROLE_PASSWORD}'; \
         EXCEPTION WHEN duplicate_object OR unique_violation THEN NULL; \
         END $$"
    ))
    .execute(&db)
    .await?;
    // A bookkeeping table from before checksums, owned by the data table's role so it can add them.
    sqlx::raw_sql(&format!(
        "GRANT CONNECT ON DATABASE \"{dbname}\" TO {ROLE}; \
         GRANT USAGE ON SCHEMA public TO {ROLE}; \
         CREATE TABLE _wm_migrations ( \
            datatable TEXT NOT NULL, \
            version BIGINT NOT NULL, \
            installed_at TIMESTAMPTZ NOT NULL DEFAULT now(), \
            PRIMARY KEY (datatable, version)); \
         ALTER TABLE _wm_migrations OWNER TO {ROLE}; \
         INSERT INTO _wm_migrations (datatable, version) VALUES ('main', {VERSION});"
    ))
    .execute(&db)
    .await?;
    sqlx::query(
        "INSERT INTO resource (workspace_id, path, value, resource_type, created_by) \
         VALUES ('dtmig-ws', 'u/dtmig-admin/pg', $1, 'postgresql', 'dtmig-admin')",
    )
    .bind(json!({
        "host": opts.get_host(),
        "port": opts.get_port(),
        "dbname": dbname,
        "user": ROLE,
        "password": ROLE_PASSWORD,
        "sslmode": "disable",
    }))
    .execute(&db)
    .await?;
    sqlx::query(
        "INSERT INTO datatable_migrations (workspace_id, datatable, timestamp, name, code_up) \
         VALUES ('dtmig-ws', 'main', $1, 'create_widgets', $2)",
    )
    .bind(VERSION)
    .bind(CODE_UP)
    .execute(&db)
    .await?;

    let server = ApiServer::start(db.clone()).await?;
    let base = format!(
        "http://localhost:{}/api/w/dtmig-ws/workspaces",
        server.addr.port()
    );
    let client = reqwest::Client::new();
    let modified = || async {
        let status: Value = authed(client.get(format!("{base}/datatable_migrations_status/main")))
            .send()
            .await?
            .json()
            .await?;
        anyhow::Ok(status["migrations"][0]["modified_since_run"].clone())
    };

    let resp = authed(client.post(format!("{base}/upsert_datatable_migration/main")))
        .json(&json!({
            "timestamp": VERSION,
            "name": "create_widgets",
            "code_up": "CREATE TABLE widgets (id bigint);",
        }))
        .send()
        .await?;
    assert_eq!(resp.status(), 200, "{}", resp.text().await?);

    // The row predates checksums: the SQL stored until the rewrite is what ran.
    let ran: Option<String> = sqlx::query_scalar("SELECT checksum FROM _wm_migrations")
        .fetch_one(&db)
        .await?;
    assert_eq!(ran, Some(sha256_hex(CODE_UP)));
    assert_eq!(modified().await?, json!(true));

    let resp = authed(client.post(format!(
        "{base}/acknowledge_datatable_migration/main/{VERSION}"
    )))
    .send()
    .await?;
    assert_eq!(resp.status(), 200, "{}", resp.text().await?);
    assert_eq!(modified().await?, json!(false));
    let ran: Option<String> = sqlx::query_scalar("SELECT checksum FROM _wm_migrations")
        .fetch_one(&db)
        .await?;
    assert_eq!(
        ran,
        Some(sha256_hex(CODE_UP)),
        "acknowledging keeps the SQL that ran"
    );

    Ok(())
}
