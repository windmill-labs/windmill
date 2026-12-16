//! A flow preview with `use_drafts` runs the caller's own drafts of the workspace scripts its
//! steps name or its code imports, and never another user's.

use serde_json::{json, Value};
use sqlx::{Pool, Postgres};
use windmill_test_utils::*;

async fn save_draft(db: &Pool<Postgres>, email: &str, path: &str, content: &str) {
    sqlx::query(
        "INSERT INTO draft (workspace_id, path, typ, email, value)
         VALUES ('test-workspace', $1, 'script', $2, $3)",
    )
    .bind(path)
    .bind(email)
    .bind(json!({ "content": content, "language": "bun" }))
    .execute(db)
    .await
    .unwrap();
}

#[sqlx::test(fixtures("base"))]
async fn test_flow_preview_uses_own_drafts(db: Pool<Postgres>) -> anyhow::Result<()> {
    initialize_tracing().await;
    let server = ApiServer::start(db.clone()).await?;
    let port = server.addr.port();

    let step = "u/test-user-2/step";
    save_draft(
        &db,
        "test2@windmill.dev",
        step,
        "export function main() { return 'mine' }",
    )
    .await;
    save_draft(
        &db,
        "test@windmill.dev",
        step,
        "export function main() { return 'theirs' }",
    )
    .await;
    let dep = "u/test-user-2/dep";
    save_draft(&db, "test2@windmill.dev", dep, "export const x = 1").await;
    // Deployed, with no draft, but importing one: only an inline job resolves imports by draft.
    let lib = "u/test-user-2/lib";
    sqlx::query(
        "INSERT INTO script (workspace_id, hash, path, content, language, kind, created_by,
           schema, summary, description, lock)
         VALUES ('test-workspace', 4242, $1, $2, 'bun', 'script', 'test-user-2', '{}', '', '', '')",
    )
    .bind(lib)
    .bind(format!(
        "import {{ x }} from '/{dep}'\nexport function main() {{ return x }}"
    ))
    .execute(&db)
    .await?;

    let flow = json!({ "modules": [
        { "id": "a", "value": { "type": "script", "path": step, "input_transforms": {} } },
        { "id": "b", "value": { "type": "rawscript", "language": "bun", "input_transforms": {},
            "content": format!("import {{ x }} from '/{dep}'\nexport function main() {{ return x }}") } },
        // Imports the script step `a` runs as a draft, which must be imported as that draft too.
        { "id": "c", "value": { "type": "rawscript", "language": "bun", "input_transforms": {},
            "content": format!("import {{ main as m }} from '/{step}'\nexport function main() {{ return m() }}") } },
        { "id": "d", "value": { "type": "script", "path": lib, "input_transforms": {} } },
    ]});
    let (flow, db) = (&flow, &db);
    let preview_as = |token: &'static str, use_drafts: bool| async move {
        let resp = reqwest::Client::new()
            .post(format!(
                "http://localhost:{port}/api/w/test-workspace/jobs/run/preview_flow"
            ))
            .bearer_auth(token)
            .json(
                &json!({ "args": {}, "path": "u/test-user-2/flow", "value": &flow,
                           "use_drafts": use_drafts }),
            )
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status(), 201);
        let id = resp.text().await.unwrap();
        sqlx::query_as::<_, (Value, Value)>("SELECT raw_flow, args FROM v2_job WHERE id = $1::uuid")
            .bind(id)
            .fetch_one(db)
            .await
            .unwrap()
    };
    let preview = |use_drafts: bool| preview_as("SECRET_TOKEN_2", use_drafts);

    let (raw_flow, args) = preview(true).await;
    let a = &raw_flow["modules"][0]["value"];
    assert_eq!(a["type"], "rawscript");
    assert_eq!(a["path"], step);
    assert!(a["content"].as_str().unwrap().contains("mine"), "{a}");
    assert!(args["_TEMP_SCRIPT_REFS"][dep].is_string(), "{args}");
    assert!(args["_TEMP_SCRIPT_REFS"][step].is_string(), "{args}");
    let d = &raw_flow["modules"][3]["value"];
    assert_eq!(
        (&d["type"], &d["path"]),
        (&json!("rawscript"), &json!(lib)),
        "{d}"
    );

    // A token that may not read `lib` must not get its deployed code copied into the job.
    sqlx::query(
        "INSERT INTO token (token_hash, token_prefix, token, email, label, super_admin, scopes)
         VALUES (encode(sha256('SCOPED'::bytea), 'hex'), 'SCOPED', 'SCOPED', 'test2@windmill.dev',
                 'scoped', false, $1)",
    )
    .bind(vec![
        "jobs:run",
        "drafts:read",
        "scripts:read:u/test-user-2/dep",
    ])
    .execute(db)
    .await?;
    let (raw_flow, _) = preview_as("SCOPED", true).await;
    assert_eq!(raw_flow["modules"][3]["value"]["type"], "script");

    let (raw_flow, args) = preview(false).await;
    assert_eq!(raw_flow["modules"][0]["value"]["type"], "script");
    assert!(args.get("_TEMP_SCRIPT_REFS").is_none(), "{args}");
    Ok(())
}
