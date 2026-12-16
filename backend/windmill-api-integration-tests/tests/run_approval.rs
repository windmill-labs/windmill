use serde_json::{json, Value};
use sqlx::{Pool, Postgres};
use windmill_test_utils::*;

const WS: &str = "test-workspace";
// `test-user` is a workspace admin; `test-user-2` and `test-user-3` are members.
const ADMIN: &str = "SECRET_TOKEN";
const MEMBER: &str = "SECRET_TOKEN_2";
const VIEWER: &str = "SECRET_TOKEN_3";

fn client(token: &str) -> reqwest::Client {
    let mut headers = reqwest::header::HeaderMap::new();
    headers.insert(
        reqwest::header::AUTHORIZATION,
        reqwest::header::HeaderValue::from_str(&format!("Bearer {token}")).unwrap(),
    );
    reqwest::ClientBuilder::new()
        .default_headers(headers)
        .build()
        .unwrap()
}

async fn add_script(db: &Pool<Postgres>, hash: i64, path: &str, owner: &str) -> anyhow::Result<()> {
    sqlx::query(
        "INSERT INTO script (workspace_id, hash, path, content, language, kind, created_by, schema,
             summary, description, lock, extra_perms)
         VALUES ($1, $2, $3, 'export function main() {}', 'bun', 'script', $4, '{}', '', '', '',
             '{\"g/all\": false}')",
    )
    .bind(WS)
    .bind(hash)
    .bind(path)
    .bind(owner)
    .execute(db)
    .await?;
    Ok(())
}

/// The fixture's members are in no group: put them in `all`, which the runnables are shared with.
async fn join_all(db: &Pool<Postgres>) -> anyhow::Result<()> {
    sqlx::query(
        "INSERT INTO usr_to_group (workspace_id, group_, usr)
         SELECT $1, 'all', username FROM usr WHERE workspace_id = $1",
    )
    .bind(WS)
    .execute(db)
    .await?;
    Ok(())
}

async fn set_admin(db: &Pool<Postgres>, username: &str, is_admin: bool) -> anyhow::Result<()> {
    sqlx::query("UPDATE usr SET is_admin = $1 WHERE workspace_id = $2 AND username = $3")
        .bind(is_admin)
        .bind(WS)
        .bind(username)
        .execute(db)
        .await?;
    Ok(())
}

async fn create_app(
    api: &str,
    token: &str,
    path: &str,
    script: &str,
    mode: &str,
) -> anyhow::Result<()> {
    let resp = client(token)
        .post(format!("{api}/apps/create"))
        .json(
            &json!({"path": path, "summary": "", "value": app_value(script),
            "policy": app_policy(script, mode)}),
        )
        .send()
        .await?;
    assert_eq!(resp.status(), 201, "{}", resp.text().await?);
    let resp = client(token)
        .post(format!("{api}/acls/add/app/{path}"))
        .json(&json!({"owner": "g/all", "write": true}))
        .send()
        .await?;
    assert_eq!(resp.status(), 200, "{}", resp.text().await?);
    Ok(())
}

fn app_value(script: &str) -> Value {
    json!({
        "grid": [{"id": "a", "data": {"type": "buttoncomponent", "componentInput": {
            "type": "runnable",
            "runnable": {"type": "runnableByPath", "path": script, "runType": "script", "name": "s"}
        }}}],
        "hiddenInlineScripts": [],
        "version": 1
    })
}

fn app_policy(script: &str, mode: &str) -> Value {
    json!({"execution_mode": mode, "triggerables_v2": {
        format!("a:script/{script}"): {"static_inputs": {}, "one_of_inputs": {}, "allow_user_resources": []}
    }})
}

async fn run(api: &str, token: &str, app: &str, script: &str) -> anyhow::Result<u16> {
    let resp = client(token)
        .post(format!("{api}/apps_u/execute_component/{app}"))
        .json(&json!({"component": "a", "path": format!("script/{script}"), "args": {}}))
        .send()
        .await?;
    Ok(resp.status().as_u16())
}

async fn get_json(token: &str, url: String) -> anyhow::Result<Value> {
    let resp = client(token).get(url).send().await?;
    let status = resp.status();
    let text = resp.text().await?;
    assert_eq!(status, 200, "{text}");
    Ok(serde_json::from_str(&text)?)
}

/// A sign-in session of `email`: only one records an approval.
async fn session_of(db: &Pool<Postgres>, token: &str, email: &str) -> anyhow::Result<()> {
    sqlx::query(
        "INSERT INTO token(token_hash, token_prefix, token, email, label, super_admin)
         VALUES (encode(sha256($1::bytea), 'hex'), 'SESSION_TO', $1, $2, 'session', false)",
    )
    .bind(token)
    .bind(email)
    .execute(db)
    .await?;
    Ok(())
}

async fn approve(api: &str, token: &str, app: &str, info: &Value) -> anyhow::Result<u16> {
    let resp = client(token)
        .post(format!("{api}/apps/run_approval/p/{app}"))
        .json(&json!({"version": info["version"], "settings_digest": info["settings_digest"]}))
        .send()
        .await?;
    Ok(resp.status().as_u16())
}

/// A Viewer-mode app runs as a viewer only once they approved its live version, its settings and
/// the version of each script it names, unless they or a current workspace admin deployed each.
#[sqlx::test(migrations = "../migrations", fixtures("base"))]
async fn viewer_mode_app_runs_once_approved(db: Pool<Postgres>) -> anyhow::Result<()> {
    initialize_tracing().await;
    let server = ApiServer::start(db.clone()).await?;
    let api = format!("http://localhost:{}/api/w/{WS}", server.addr.port());
    join_all(&db).await?;
    // A redeploy below goes straight to the table, past the deploy that would refresh it.
    windmill_common::DEPLOYED_SCRIPT_CACHE_DISABLED
        .store(true, std::sync::atomic::Ordering::Relaxed);
    let script = "u/test-user-2/s";
    add_script(&db, 7001, script, "test-user-2").await?;
    let session = "SESSION_TOKEN_3";
    session_of(&db, session, "test3@windmill.dev").await?;

    let app = "u/test-user-2/app";
    create_app(&api, MEMBER, app, script, "viewer").await?;
    assert_eq!(
        run(&api, MEMBER, app, script).await?,
        200,
        "its deployer is not asked"
    );
    assert_eq!(run(&api, VIEWER, app, script).await?, 428);
    assert_eq!(
        run(&api, ADMIN, app, script).await?,
        428,
        "an admin viewer is asked too"
    );

    let info = get_json(session, format!("{api}/apps/run_approval/p/{app}")).await?;
    assert_eq!(info["approved"], false);
    assert_eq!(info["deployed_by"], "test-user-2");
    assert_eq!(info["runnables"][0]["path"], script);
    assert_eq!(
        approve(&api, VIEWER, app, &info).await?,
        403,
        "an API token cannot approve"
    );
    assert_eq!(approve(&api, session, app, &info).await?, 204);
    assert_eq!(run(&api, VIEWER, app, script).await?, 200);

    // The script it names, deployed again, asks again: the approval covered the version read.
    sqlx::query("UPDATE script SET created_at = now() - interval '1 minute' WHERE hash = 7001")
        .execute(&db)
        .await?;
    add_script(&db, 7002, script, "test-user-2").await?;
    assert_eq!(run(&api, VIEWER, app, script).await?, 428);
    let info2 = get_json(session, format!("{api}/apps/run_approval/p/{app}")).await?;
    assert_eq!(
        approve(&api, session, app, &info).await?,
        409,
        "what was read is stale"
    );
    assert_eq!(approve(&api, session, app, &info2).await?, 204);
    assert_eq!(run(&api, VIEWER, app, script).await?, 200);

    // A new version of the app asks again.
    let resp = client(MEMBER)
        .post(format!("{api}/apps/update/{app}"))
        .json(&json!({"policy": app_policy(script, "viewer"), "value": app_value(script)}))
        .send()
        .await?;
    assert_eq!(resp.status(), 200, "{}", resp.text().await?);
    let info3 = get_json(session, format!("{api}/apps/run_approval/p/{app}")).await?;
    assert_eq!(info3["approved"], false);

    // An admin's version runs for members unasked, until a member edits its settings without
    // deploying a version, or the admin is demoted.
    let admin_script = "u/test-user/s";
    add_script(&db, 7003, admin_script, "test-user").await?;
    let admin_app = "u/test-user/app";
    create_app(&api, ADMIN, admin_app, admin_script, "viewer").await?;
    assert_eq!(run(&api, VIEWER, admin_app, admin_script).await?, 200);
    let mut edited = app_policy(admin_script, "viewer");
    edited["triggerables_v2"][format!("a:script/{admin_script}")]["static_inputs"] =
        json!({"x": 1});
    let resp = client(MEMBER)
        .post(format!("{api}/apps/update/{admin_app}"))
        .json(&json!({"policy": edited}))
        .send()
        .await?;
    assert_eq!(resp.status(), 200, "{}", resp.text().await?);
    let info4 = get_json(session, format!("{api}/apps/run_approval/p/{admin_app}")).await?;
    assert_eq!(info4["approved"], false);

    let admin_app2 = "u/test-user/app2";
    create_app(&api, ADMIN, admin_app2, admin_script, "viewer").await?;
    assert_eq!(run(&api, VIEWER, admin_app2, admin_script).await?, 200);
    set_admin(&db, "test-user", false).await?;
    assert_eq!(run(&api, VIEWER, admin_app2, admin_script).await?, 428);

    // Publisher mode runs as the deployer and asks nobody.
    let publisher_app = "u/test-user-2/publisher";
    create_app(&api, MEMBER, publisher_app, script, "publisher").await?;
    assert_eq!(run(&api, VIEWER, publisher_app, script).await?, 200);
    Ok(())
}

/// A dynamic select helper deployed by a current admin loads for a member unasked; one deployed by
/// a member, or by an admin demoted since, asks.
#[sqlx::test(migrations = "../migrations", fixtures("base"))]
async fn dynamic_select_approval_exempts_current_admin_deployers(
    db: Pool<Postgres>,
) -> anyhow::Result<()> {
    initialize_tracing().await;
    let server = ApiServer::start(db.clone()).await?;
    let api = format!("http://localhost:{}/api/w/{WS}", server.addr.port());
    join_all(&db).await?;
    add_script(&db, 7101, "u/test-user/helper", "test-user").await?;
    add_script(&db, 7102, "u/test-user-2/helper", "test-user-2").await?;

    let approved = |path: &'static str| {
        let api = api.clone();
        async move {
            let v = get_json(
                VIEWER,
                format!("{api}/jobs/dynamic_select_approval?path={path}&runnable_kind=script"),
            )
            .await?;
            anyhow::Ok(v["approved"].as_bool().unwrap())
        }
    };
    assert!(approved("u/test-user/helper").await?);
    assert!(!approved("u/test-user-2/helper").await?);
    set_admin(&db, "test-user", false).await?;
    assert!(!approved("u/test-user/helper").await?);
    Ok(())
}

/// A runnable named under another spelling of its path, and an agent, are pinned as a run
/// resolves them; an agent asks again once its value changes.
#[sqlx::test(migrations = "../migrations", fixtures("base"))]
async fn viewer_mode_app_pins_agents_and_canonical_paths(db: Pool<Postgres>) -> anyhow::Result<()> {
    initialize_tracing().await;
    let server = ApiServer::start(db.clone()).await?;
    let api = format!("http://localhost:{}/api/w/{WS}", server.addr.port());
    join_all(&db).await?;
    let script = "u/test-user-2/s";
    add_script(&db, 7201, script, "test-user-2").await?;
    let agent = "u/test-user-2/bot";
    sqlx::query(
        "INSERT INTO resource (workspace_id, path, value, resource_type, created_by, extra_perms)
         VALUES ($1, $2, '{\"a\": 1}', 'ai_agent', 'test-user-2', '{\"g/all\": false}')",
    )
    .bind(WS)
    .bind(agent)
    .execute(&db)
    .await?;
    let session = "SESSION_TOKEN_3";
    session_of(&db, session, "test3@windmill.dev").await?;

    let app = "u/test-user-2/agents";
    let declared = json!({"static_inputs": {}, "one_of_inputs": {}, "allow_user_resources": []});
    let resp = client(MEMBER)
        .post(format!("{api}/apps/create"))
        .json(
            &json!({"path": app, "summary": "", "value": app_value(script),
            "policy": {"execution_mode": "viewer", "triggerables_v2": {
                format!("a:script//{script}"): declared,
                format!("b:c:agent/{agent}"): declared,
            }}}),
        )
        .send()
        .await?;
    assert_eq!(resp.status(), 201, "{}", resp.text().await?);
    let resp = client(MEMBER)
        .post(format!("{api}/acls/add/app/{app}"))
        .json(&json!({"owner": "g/all", "write": false}))
        .send()
        .await?;
    assert_eq!(resp.status(), 200, "{}", resp.text().await?);

    let run = |component: &'static str, path: String, args: Value| {
        let api = api.clone();
        async move {
            let resp = client(VIEWER)
                .post(format!("{api}/apps_u/execute_component/{app}"))
                .json(&json!({"component": component, "path": path, "args": args}))
                .send()
                .await?;
            anyhow::Ok(resp.status().as_u16())
        }
    };
    let info = get_json(session, format!("{api}/apps/run_approval/p/{app}")).await?;
    assert_eq!(approve(&api, session, app, &info).await?, 204);
    assert_eq!(run("a", format!("script//{script}"), json!({})).await?, 200);
    let message = || json!({"user_message": "hi"});
    assert_eq!(run("b:c", format!("agent/{agent}"), message()).await?, 200);

    sqlx::query("UPDATE resource SET value = '{\"a\": 2}' WHERE path = $1")
        .bind(agent)
        .execute(&db)
        .await?;
    assert_eq!(run("b:c", format!("agent/{agent}"), message()).await?, 428);
    Ok(())
}
