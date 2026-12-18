use serde_json::json;
use serial_test::serial;
use sqlx::{Pool, Postgres};
use windmill_test_utils::*;

/// Every test here must be `#[serial]`, and start by dropping the cache entry. The rights cache is
/// process-global and keyed by workspace id alone, while `sqlx::test` gives each test its own
/// database under this same id — so two running at once can answer each other's reads from one
/// cached entry, and a withdrawal a test ends on reads as withdrawn in the next one's database.
const WS: &str = "test-workspace";

fn operator_client() -> reqwest::Client {
    let mut headers = reqwest::header::HeaderMap::new();
    headers.insert(
        reqwest::header::AUTHORIZATION,
        reqwest::header::HeaderValue::from_str("Bearer OPERATOR_TOKEN_1").unwrap(),
    );
    reqwest::ClientBuilder::new()
        .default_headers(headers)
        .build()
        .unwrap()
}

fn new_schedule(path: &str) -> serde_json::Value {
    json!({
        "path": path,
        "schedule": "0 0 * * * *",
        "timezone": "UTC",
        "script_path": "u/operator/some_script",
        "is_flow": false,
        "enabled": false,
    })
}

/// Saves `body` as the workspace's operator settings and drops the local cache entry, which a test
/// flipping the setting out of band has to do itself — the notify trigger only reaches other
/// processes.
async fn set_settings(api: &str, body: serde_json::Value) -> anyhow::Result<u16> {
    let resp = reqwest::Client::new()
        .post(format!("{api}/workspaces/operator_settings"))
        .header("Authorization", "Bearer SECRET_TOKEN")
        .json(&body)
        .send()
        .await?;
    let status = resp.status().as_u16();
    windmill_common::roles::invalidate_all_roles_cache();
    Ok(status)
}

/// Granted unless withdrawn, and a payload that omits the key leaves the stored value alone.
#[sqlx::test(migrations = "../migrations", fixtures("base", "permissions_test"))]
#[serial]
async fn test_operator_manage_rights(db: Pool<Postgres>) -> anyhow::Result<()> {
    initialize_tracing().await;
    windmill_common::roles::invalidate_all_roles_cache();
    let server = ApiServer::start(db.clone()).await?;
    let port = server.addr.port();
    let api = format!("http://localhost:{port}/api/w/{WS}");
    let c = operator_client();

    // Never configured: the right is held.
    let resp = c
        .post(format!("{api}/schedules/create"))
        .json(&new_schedule("u/operator/sched_default"))
        .send()
        .await?;
    assert_eq!(resp.status(), 200, "{}", resp.text().await?);

    // Both polarities: a 403 alone would equally be the route's own ownership check refusing.
    let share = async || -> anyhow::Result<(u16, String)> {
        let resp = c
            .post(format!("{api}/acls/add/schedule/u/operator/sched_default"))
            .json(&json!({"owner": "u/alice", "write": true}))
            .send()
            .await?;
        Ok((resp.status().as_u16(), resp.text().await?))
    };
    let (status, body) = share().await?;
    assert_eq!(status, 200, "{body}");

    // An admin withdraws it.
    assert_eq!(
        set_settings(&api, json!({"manage_schedules": false})).await?,
        200
    );

    // 403 is a contract, not an incidental status - see `check_operator_can_manage`.
    let resp = c
        .post(format!("{api}/schedules/create"))
        .json(&new_schedule("u/operator/sched_withdrawn"))
        .send()
        .await?;
    assert_eq!(resp.status(), 403, "{}", resp.text().await?);

    let (status, body) = share().await?;
    assert_eq!(status, 403, "{body}");

    // The gate refuses on `is_operator` alone, so one over-broad condition costs every admin their
    // schedule and trigger writes. The admin call above proves nothing: its route is not gated.
    let resp = reqwest::Client::new()
        .post(format!("{api}/schedules/create"))
        .header("Authorization", "Bearer SECRET_TOKEN")
        .json(&new_schedule("u/admin/sched_admin"))
        .send()
        .await?;
    assert_eq!(resp.status(), 200, "{}", resp.text().await?);

    // A payload omitting the key must not restore it.
    assert_eq!(set_settings(&api, json!({"runs": true})).await?, 200);

    let resp = c
        .post(format!("{api}/schedules/create"))
        .json(&new_schedule("u/operator/sched_still_withdrawn"))
        .send()
        .await?;
    assert_eq!(resp.status(), 403, "{}", resp.text().await?);

    // Nor withdraw a stored grant.
    assert_eq!(
        set_settings(&api, json!({"manage_schedules": true})).await?,
        200
    );
    assert_eq!(set_settings(&api, json!({"runs": true})).await?, 200);

    let resp = c
        .post(format!("{api}/schedules/create"))
        .json(&new_schedule("u/operator/sched_restored"))
        .send()
        .await?;
    assert_eq!(resp.status(), 200, "{}", resp.text().await?);

    Ok(())
}

/// The trigger gate is a layer over the whole trigger router rather than a check inside each
/// handler, because a trigger kind may register routes of its own beside the shared CRUD ones.
/// Bulk HTTP creation is exactly that: it inserts directly and never enters the shared create
/// handler, so a per-handler check missed it. Asserting both polarities is what proves the route
/// is reached and gated rather than merely absent - a route that did not exist would answer 404,
/// not 403.
#[cfg(feature = "http_trigger")]
#[sqlx::test(migrations = "../migrations", fixtures("base", "permissions_test"))]
#[serial]
async fn test_manage_triggers_covers_a_route_outside_the_shared_handler(
    db: Pool<Postgres>,
) -> anyhow::Result<()> {
    initialize_tracing().await;
    windmill_common::roles::invalidate_all_roles_cache();
    let server = ApiServer::start(db.clone()).await?;
    let port = server.addr.port();
    let api = format!("http://localhost:{port}/api/w/{WS}");
    let c = operator_client();

    let bulk = json!([{
        "path": "u/operator/bulk",
        "script_path": "u/operator/some_script",
        "is_flow": false,
        "route_path": "bulk_route",
        "request_type": "async",
        "authentication_method": "none",
        "http_method": "post",
        "is_static_website": false,
        // Non-admins may only create routes under the workspace prefix.
        "workspaced_route": true,
    }]);

    let create_many = async || -> anyhow::Result<(u16, String)> {
        let resp = c
            .post(format!("{api}/http_triggers/create_many"))
            .json(&bulk)
            .send()
            .await?;
        Ok((resp.status().as_u16(), resp.text().await?))
    };

    // Capture is a separate router with its own layer, so a reshuffle of the nesting can drop it.
    let set_capture = async || -> anyhow::Result<(u16, String)> {
        let resp = c
            .post(format!("{api}/capture/set_config"))
            .json(&json!({
                "trigger_kind": "webhook",
                "path": "u/operator/some_script",
                "is_flow": false,
            }))
            .send()
            .await?;
        Ok((resp.status().as_u16(), resp.text().await?))
    };

    // Held by default: the route is reached and does its own work.
    let (status, body) = create_many().await?;
    assert_eq!(status, 201, "{body}");
    let (status, body) = set_capture().await?;
    assert_eq!(status, 200, "{body}");

    assert_eq!(
        set_settings(&api, json!({"manage_triggers": false})).await?,
        200
    );

    let (status, body) = create_many().await?;
    assert_eq!(status, 403, "{body}");
    let (status, body) = set_capture().await?;
    assert_eq!(status, 403, "{body}");

    // Moving captures re-points existing configs between runnables, so it is gated too; the
    // builders skip it while the right is withdrawn.
    let resp = c
        .post(format!("{api}/capture/move/script/u/operator/draft_path"))
        .json(&json!({"new_path": "u/operator/some_script"}))
        .send()
        .await?;
    assert_eq!(resp.status(), 403, "{}", resp.text().await?);

    Ok(())
}

/// A draft is what the AI chat writes before it deploys, so an operator holding a manage right
/// may draft that kind, and only while they hold it. Builder rights are left off throughout: they
/// open flow drafts, and would otherwise be what admits these.
#[sqlx::test(migrations = "../migrations", fixtures("base", "permissions_test"))]
#[serial]
async fn test_manage_rights_admit_matching_drafts(db: Pool<Postgres>) -> anyhow::Result<()> {
    initialize_tracing().await;
    windmill_common::roles::invalidate_all_roles_cache();
    let server = ApiServer::start(db.clone()).await?;
    let port = server.addr.port();
    let api = format!("http://localhost:{port}/api/w/{WS}");
    let c = operator_client();

    let save = async |kind: &str, path: &str| -> anyhow::Result<(u16, String)> {
        let resp = c
            .post(format!("{api}/drafts/update/{kind}/{path}"))
            .json(&json!({ "value": { "path": path } }))
            .send()
            .await?;
        Ok((resp.status().as_u16(), resp.text().await?))
    };
    let listed = async || -> anyhow::Result<serde_json::Value> {
        let resp = c.get(format!("{api}/drafts/list")).send().await?;
        assert_eq!(resp.status(), 200);
        Ok(resp.json().await?)
    };
    let schedule_list_has_draft = async || -> anyhow::Result<bool> {
        let resp = c
            .get(format!("{api}/schedules/list?include_draft_only=true"))
            .send()
            .await?;
        assert_eq!(resp.status(), 200);
        let rows: Vec<serde_json::Value> = resp.json().await?;
        Ok(rows.iter().any(|r| r["path"] == "u/operator/sched_draft"))
    };

    let resp = c
        .post(format!(
            "{api}/drafts/update/trigger_schedule/u/operator/sched_draft"
        ))
        .json(&json!({ "value": {
            "path": "u/operator/sched_draft",
            "schedule": "0 0 12 * * *",
            "timezone": "UTC",
            "script_path": "f/system/hello",
            "is_flow": false,
            "args": {},
            "enabled": false
        } }))
        .send()
        .await?;
    assert_eq!(resp.status(), 200, "{}", resp.text().await?);
    assert!(schedule_list_has_draft().await?);
    let (status, body) = save("trigger_http", "u/operator/http_draft").await?;
    assert_eq!(status, 200, "{body}");
    // The rights name schedules and triggers, nothing else.
    let (status, body) = save("script", "u/operator/script_draft").await?;
    assert_eq!(status, 403, "{body}");

    let drafts = listed().await?;
    assert_eq!(drafts.as_array().map(Vec::len), Some(2), "{drafts}");

    assert_eq!(
        set_settings(&api, json!({"manage_schedules": false})).await?,
        200
    );
    let (status, body) = save("trigger_schedule", "u/operator/sched_draft").await?;
    assert_eq!(status, 403, "{body}");
    // The list follows the right too, as the app list follows `builder_apps`.
    assert!(!schedule_list_has_draft().await?);
    let (status, body) = save("trigger_http", "u/operator/http_draft").await?;
    assert_eq!(status, 200, "{body}");

    assert_eq!(
        set_settings(&api, json!({"manage_triggers": false})).await?,
        200
    );
    let (status, body) = save("trigger_http", "u/operator/http_draft").await?;
    assert_eq!(status, 403, "{body}");
    // Still listed, as their own, but no longer writable.
    let drafts = listed().await?;
    assert_eq!(drafts.as_array().map(Vec::len), Some(2), "{drafts}");
    assert!(
        drafts
            .as_array()
            .unwrap()
            .iter()
            .all(|d| d["can_write"] == json!(false)),
        "{drafts}"
    );

    Ok(())
}

/// Operators create resources and variables on their pages with no operator setting in the way,
/// so they may draft them in any workspace — even one that withdrew every manage right — and
/// deploying a secret variable draft goes through the create route like a direct write.
#[sqlx::test(migrations = "../migrations", fixtures("base", "permissions_test"))]
#[serial]
async fn test_operators_draft_resources_and_variables(db: Pool<Postgres>) -> anyhow::Result<()> {
    initialize_tracing().await;
    windmill_common::roles::invalidate_all_roles_cache();
    let server = ApiServer::start(db.clone()).await?;
    let port = server.addr.port();
    let api = format!("http://localhost:{port}/api/w/{WS}");
    let c = operator_client();

    assert_eq!(
        set_settings(
            &api,
            json!({"manage_schedules": false, "manage_triggers": false})
        )
        .await?,
        200
    );

    let save = async |kind: &str, path: &str, value: serde_json::Value| {
        let resp = c
            .post(format!("{api}/drafts/update/{kind}/{path}"))
            .json(&json!({ "value": value }))
            .send()
            .await?;
        anyhow::Ok((resp.status().as_u16(), resp.text().await?))
    };

    let (status, body) = save(
        "resource",
        "u/operator/res_draft",
        json!({ "path": "u/operator/res_draft", "args": {}, "resource_type": "object" }),
    )
    .await?;
    assert_eq!(status, 200, "{body}");
    let (status, body) = save(
        "variable",
        "u/operator/secret_draft",
        json!({ "path": "u/operator/secret_draft", "variable": { "value": "hunter2", "is_secret": true } }),
    )
    .await?;
    assert_eq!(status, 200, "{body}");
    let (status, body) = save("script", "u/operator/script_draft", json!({})).await?;
    assert_eq!(status, 403, "{body}");

    // The Resources and Variables pages list a draft that has never been deployed.
    for (route, path) in [
        ("resources", "u/operator/res_draft"),
        ("variables", "u/operator/secret_draft"),
    ] {
        let listed: serde_json::Value = c
            .get(format!("{api}/{route}/list?include_draft_only=true"))
            .send()
            .await?
            .json()
            .await?;
        assert!(
            listed
                .as_array()
                .unwrap()
                .iter()
                .any(|r| r["path"] == path && r["draft_only"] == json!(true)),
            "{route}: {listed}"
        );
    }

    // Deploying a draft sends its stored value, the `$encrypted:` marker, to the create route.
    let stored: String = sqlx::query_scalar(
        "SELECT value::jsonb->'variable'->>'value' FROM draft
         WHERE workspace_id = $1 AND path = 'u/operator/secret_draft'",
    )
    .bind(WS)
    .fetch_one(&db)
    .await?;
    assert!(stored.starts_with("$encrypted:"), "{stored}");
    let resp = c
        .post(format!("{api}/variables/create"))
        .json(&json!({
            "path": "u/operator/secret_draft",
            "value": stored,
            "is_secret": true,
            "description": "",
        }))
        .send()
        .await?;
    assert_eq!(resp.status(), 201, "{}", resp.text().await?);
    // An operator's role cannot load secret values, its own included.
    let resp = c
        .get(format!("{api}/variables/get_value/u/operator/secret_draft"))
        .send()
        .await?;
    assert_eq!(resp.status(), 403, "{}", resp.text().await?);
    let resp = reqwest::Client::new()
        .get(format!("{api}/variables/get_value/u/operator/secret_draft"))
        .header("Authorization", "Bearer SECRET_TOKEN")
        .send()
        .await?;
    assert_eq!(resp.json::<String>().await?, "hunter2");

    Ok(())
}

/// The two endpoints that make the API server run `pg_dump`/`psql` against a database a request
/// names are closed to a role that cannot run code.
///
/// Both polarities on each route: a 403 alone would equally be a route that does not exist or one
/// refusing the source for some other reason, and the admin's 400 shows the gate is about the role
/// rather than the request. The source is deliberately unresolvable, so the gate is the only thing
/// that can answer 403 and no database is ever reached.
#[sqlx::test(migrations = "../migrations", fixtures("base", "permissions_test"))]
#[serial]
async fn test_dumping_a_database_needs_the_code_right(db: Pool<Postgres>) -> anyhow::Result<()> {
    initialize_tracing().await;
    windmill_common::roles::invalidate_all_roles_cache();
    let server = ApiServer::start(db.clone()).await?;
    let port = server.addr.port();
    let api = format!("http://localhost:{port}/api/w/{WS}");

    let cases = [
        (
            "workspaces/export_pg_schema",
            json!({"source": "u/operator/not-a-source"}),
            "export a database schema",
        ),
        (
            "workspaces/import_pg_database",
            json!({"source": "u/operator/not-a-source", "target": "u/operator/not-a-source",
                   "fork_behavior": "schema_only"}),
            "import a database",
        ),
    ];

    for (route, body, action) in cases {
        let resp = operator_client()
            .post(format!("{api}/{route}"))
            .json(&body)
            .send()
            .await?;
        let status = resp.status();
        let text = resp.text().await?;
        assert_eq!(status, 403, "{route}: {text}");
        assert!(
            text.contains(&format!("Your role cannot {action} in this workspace")),
            "{route} refused for another reason: {text}"
        );

        let resp = reqwest::Client::new()
            .post(format!("{api}/{route}"))
            .header("Authorization", "Bearer SECRET_TOKEN")
            .json(&body)
            .send()
            .await?;
        let status = resp.status();
        let text = resp.text().await?;
        assert_eq!(status, 400, "{route}: {text}");
        assert!(text.contains("Invalid source format"), "{route}: {text}");
    }

    Ok(())
}
