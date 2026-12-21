//! A runnable a job's code picks while it runs is held to what the job's identity could start
//! through the run API. One a saved or previewed definition names is refused only when its author
//! cannot read it and it runs as someone else.

use serde_json::{json, Value};
use sqlx::{Pool, Postgres};
use windmill_common::{
    auth::fetch_authed_from_permissioned_as,
    runnable_access::{check_can_start, StartTarget},
    runnable_ref::RunnableRef,
};
use windmill_test_utils::*;

const W_ID: &str = "test-workspace";
const MEMBER: &str = "SECRET_TOKEN_2";

/// `f/closed` is readable by the admin only, `f/open` by every member. `f/closed/s` runs as the
/// admin, `f/closed/plain` as whoever runs it, and `f/closed/f` steps through `f/closed/s`. Of
/// `f/closed/d`, which runs as the admin, the member reads only a deleted version.
async fn plant(db: &Pool<Postgres>) -> anyhow::Result<()> {
    sqlx::raw_sql(
        r#"INSERT INTO folder (workspace_id, name, display_name, owners, extra_perms) VALUES
             ('test-workspace', 'closed', 'closed', '{u/test-user}', '{"u/test-user": true}'),
             ('test-workspace', 'open', 'open', '{u/test-user}', '{"u/test-user": true, "g/all": false}');
           INSERT INTO script (workspace_id, created_by, content, schema, summary, description, path, hash, language, lock, on_behalf_of) VALUES
             ('test-workspace', 'test-user', 'echo', '{}', '', '', 'f/closed/s', 4101, 'bash', '', 'u/test-user'),
             ('test-workspace', 'test-user', 'echo', '{}', '', '', 'f/open/s', 4102, 'bash', '', NULL),
             ('test-workspace', 'test-user', 'echo', '{}', '', '', 'f/closed/plain', 4103, 'bash', '', NULL);
           INSERT INTO script (workspace_id, created_by, content, schema, summary, description, path, hash, language, lock, on_behalf_of, deleted, extra_perms, created_at) VALUES
             ('test-workspace', 'test-user', '', '{}', '', '', 'f/closed/d', 4104, 'bash', '', 'u/test-user', true, '{"u/test-user-2": false}', now() - interval '1 day'),
             ('test-workspace', 'test-user', 'echo', '{}', '', '', 'f/closed/d', 4105, 'bash', '', 'u/test-user', false, '{}', now());
           INSERT INTO flow (workspace_id, summary, description, path, versions, schema, value, edited_by) VALUES
             ('test-workspace', '', '', 'f/closed/f', '{}', '{}', '{"modules": []}', 'test-user');
           WITH v AS (
             INSERT INTO flow_version (workspace_id, path, value, schema, created_by) VALUES ('test-workspace', 'f/closed/f',
               '{"modules": [{"id": "a", "value": {"type": "script", "path": "f/closed/s", "input_transforms": {}}}]}', '{}', 'test-user')
             RETURNING id)
           UPDATE flow SET versions = ARRAY[(SELECT id FROM v)] WHERE path = 'f/closed/f';
           INSERT INTO usr_to_group (workspace_id, group_, usr) VALUES ('test-workspace', 'all', 'test-user-2');"#,
    )
    .execute(db)
    .await?;
    Ok(())
}

fn step(kind: &str, path: &str) -> Value {
    json!({"id": "a", "value": {"type": kind, "path": path, "input_transforms": {}}})
}

#[sqlx::test(fixtures("base"))]
async fn a_job_starts_only_what_its_identity_can_read(db: Pool<Postgres>) -> anyhow::Result<()> {
    initialize_tracing().await;
    plant(&db).await?;
    let member =
        fetch_authed_from_permissioned_as("u/test-user-2", "test2@windmill.dev", W_ID, &db).await?;
    let target = |path: &str, is_flow: bool, hash: Option<i64>| StartTarget {
        runnable: RunnableRef::from_path(path, is_flow).unwrap(),
        hash,
    };

    let open = [target("f/open/s", false, Some(4102))];
    assert!(check_can_start(&db, W_ID, &member, None, &open)
        .await
        .is_ok());

    for (i, targets) in [
        vec![
            target("f/open/s", false, Some(4102)),
            target("f/closed/s", false, None),
        ],
        vec![
            target("f/open/s", false, Some(4102)),
            target("f/closed/f", true, None),
        ],
    ]
    .into_iter()
    .enumerate()
    {
        let (index, err) = check_can_start(&db, W_ID, &member, None, &targets)
            .await
            .expect_err("closed target");
        assert_eq!(index, Some(1), "case {i}");
        assert!(
            err.to_string()
                .contains("is not readable by test2@windmill.dev"),
            "case {i}: {err}"
        );
    }

    let scoped = vec!["jobs:run:scripts:f/other/*".to_string()];
    let (_, err) = check_can_start(&db, W_ID, &member, Some(&scoped), &open)
        .await
        .expect_err("scoped token");
    assert!(
        err.to_string().contains("jobs:run:scripts:f/open/s"),
        "{err}"
    );
    Ok(())
}

#[sqlx::test(fixtures("base"))]
async fn a_saved_definition_names_what_runs_as_others_only_if_its_author_can_read_it(
    db: Pool<Postgres>,
) -> anyhow::Result<()> {
    initialize_tracing().await;
    plant(&db).await?;
    // Saved before its author's steps were checked: kept steps stay, added ones are checked.
    sqlx::query(
        "INSERT INTO flow (workspace_id, summary, description, path, versions, schema, value, edited_by)
         VALUES ('test-workspace', '', '', 'u/test-user-2/kept', '{}', '{}', $1, 'test-user-2')",
    )
    .bind(json!({"modules": [step("script", "f/closed/s")]}))
    .execute(&db)
    .await?;
    let version: i64 = sqlx::query_scalar(
        "INSERT INTO flow_version (workspace_id, path, value, schema, created_by)
         VALUES ('test-workspace', 'u/test-user-2/kept', $1, '{}', 'test-user-2') RETURNING id",
    )
    .bind(json!({"modules": [step("script", "f/closed/s")]}))
    .fetch_one(&db)
    .await?;
    sqlx::query("UPDATE flow SET versions = ARRAY[$1] WHERE path = 'u/test-user-2/kept'")
        .bind(version)
        .execute(&db)
        .await?;

    let server = ApiServer::start(db.clone()).await?;
    let ws = format!("http://localhost:{}/api/w/{W_ID}", server.addr.port());
    let client = reqwest::Client::new();
    let post = |url: String, body: Value| {
        let client = client.clone();
        async move {
            let resp = client
                .post(url)
                .bearer_auth(MEMBER)
                .json(&body)
                .send()
                .await
                .unwrap();
            (resp.status().as_u16(), resp.text().await.unwrap())
        }
    };
    let flow = |modules: Vec<Value>| json!({"modules": modules});

    let cases = [
        (
            "create, closed script running as another user",
            format!("{ws}/flows/create"),
            json!({"path": "u/test-user-2/a", "summary": "", "value": flow(vec![step("script", "f/closed/s")])}),
            false,
        ),
        (
            "create, closed subflow in a loop stepping through it",
            format!("{ws}/flows/create"),
            json!({"path": "u/test-user-2/b", "summary": "", "value": flow(vec![json!({"id": "l", "value": {
             "type": "forloopflow", "iterator": {"type": "static", "value": [1]}, "skip_failures": false,
             "modules": [step("flow", "f/closed/f")]}})])}),
            false,
        ),
        (
            "create, closed script running as the runner",
            format!("{ws}/flows/create"),
            json!({"path": "u/test-user-2/c", "summary": "", "value": flow(vec![step("script", "f/closed/plain")])}),
            true,
        ),
        (
            "create, open script and paths not created yet",
            format!("{ws}/flows/create"),
            json!({"path": "u/test-user-2/d", "summary": "", "value": flow(vec![step("script", "f/open/s"),
             json!({"id": "b", "value": {"type": "script", "path": "f/closed/later", "input_transforms": {}}})])}),
            true,
        ),
        (
            "update, kept closed step",
            format!("{ws}/flows/update/u/test-user-2/kept"),
            json!({"path": "u/test-user-2/kept", "summary": "edited", "value": flow(vec![step("script", "f/closed/s")])}),
            true,
        ),
        (
            "update, added closed subflow",
            format!("{ws}/flows/update/u/test-user-2/kept"),
            json!({"path": "u/test-user-2/kept", "summary": "", "value": flow(vec![step("script", "f/closed/s"),
             json!({"id": "b", "value": {"type": "flow", "path": "f/closed/f", "input_transforms": {}}})])}),
            false,
        ),
        (
            "preview, closed script",
            format!("{ws}/jobs/run/preview_flow"),
            json!({"value": flow(vec![step("script", "f/closed/s")]), "args": {}}),
            false,
        ),
        (
            "preview of an own flow, kept closed step",
            format!("{ws}/jobs/run/preview_flow"),
            json!({"path": "u/test-user-2/kept", "value": flow(vec![step("script", "f/closed/s")]), "args": {}}),
            true,
        ),
        (
            "create, closed script whose only readable version is deleted",
            format!("{ws}/flows/create"),
            json!({"path": "u/test-user-2/e", "summary": "", "value": flow(vec![step("script", "f/closed/d")])}),
            false,
        ),
        (
            "agent, closed tool",
            format!("{ws}/resources/create"),
            json!({"path": "u/test-user-2/agent", "resource_type": "ai_agent", "value": {"tools": [{"id": "t",
             "value": {"tool_type": "flowmodule", "type": "script", "path": "f/closed/s", "input_transforms": {}}}]}}),
            false,
        ),
        (
            "schedule, closed failure handler",
            format!("{ws}/schedules/create"),
            json!({"path": "u/test-user-2/sch", "schedule": "0 0 0 1 1 *", "timezone": "UTC",
             "script_path": "f/open/s", "is_flow": false, "args": {}, "enabled": false,
             "on_failure": "script/f/closed/s"}),
            false,
        ),
        (
            "schedule, open failure handler",
            format!("{ws}/schedules/create"),
            json!({"path": "u/test-user-2/sch", "schedule": "0 0 0 1 1 *", "timezone": "UTC",
             "script_path": "f/open/s", "is_flow": false, "args": {}, "enabled": false,
             "on_failure": "script/f/open/s"}),
            true,
        ),
    ];
    #[allow(unused_mut)]
    let mut cases = cases.to_vec();
    #[cfg(feature = "http_trigger")]
    for (case, handler, allowed) in [
        ("http route, closed error handler", "f/closed/s", false),
        ("http route, open error handler", "f/open/s", true),
    ] {
        cases.push((
            case,
            format!("{ws}/http_triggers/create"),
            json!({"path": format!("u/test-user-2/{}", if allowed { "r1" } else { "r2" }),
             "script_path": "f/open/s", "is_flow": false,
             "route_path": if allowed { "named-open" } else { "named-closed" },
             "request_type": "async", "authentication_method": "windmill", "http_method": "post",
             "is_static_website": false, "workspaced_route": true, "error_handler_path": handler}),
            allowed,
        ));
    }
    for (case, url, body, allowed) in cases {
        let (status, text) = post(url, body).await;
        if allowed {
            assert!((200..300).contains(&status), "{case}: {status} {text}");
        } else {
            assert!(
                status == 403 && text.contains("as another user and is not readable by you"),
                "{case}: {status} {text}"
            );
        }
    }

    // An agent's tools are checked when it is written as an agent, so a resource of another type
    // does not become one.
    sqlx::raw_sql(
        "INSERT INTO resource_type (workspace_id, name, schema) VALUES
           ('test-workspace', 'plain', '{}'), ('test-workspace', 'other', '{}')",
    )
    .execute(&db)
    .await?;
    let tools = json!({"tools": [{"id": "t", "value": {"tool_type": "flowmodule", "type": "script",
        "path": "f/closed/s", "input_transforms": {}}}]});
    let (status, text) = post(
        format!("{ws}/resources/create"),
        json!({"path": "u/test-user-2/res", "resource_type": "plain", "value": tools}),
    )
    .await;
    assert_eq!(status, 201, "{text}");
    for (case, url, body) in [
        (
            "update",
            format!("{ws}/resources/update/u/test-user-2/res"),
            json!({"resource_type": "ai_agent", "value": tools}),
        ),
        (
            "upsert",
            format!("{ws}/resources/create?update_if_exists=true"),
            json!({"path": "u/test-user-2/res", "resource_type": "ai_agent", "value": tools}),
        ),
    ] {
        let (status, text) = post(url, body).await;
        assert!(
            status == 400 && text.contains("cannot be changed from plain to ai_agent"),
            "{case}: {status} {text}"
        );
    }
    let (status, text) = post(
        format!("{ws}/resources/update/u/test-user-2/res"),
        json!({"resource_type": "other", "value": tools}),
    )
    .await;
    assert_eq!(status, 200, "a change between other types: {text}");
    Ok(())
}

#[sqlx::test(fixtures("base"))]
async fn an_eval_run_refuses_a_judge_whose_tool_the_launcher_cannot_read(
    db: Pool<Postgres>,
) -> anyhow::Result<()> {
    initialize_tracing().await;
    plant(&db).await?;
    let server = ApiServer::start(db.clone()).await?;
    let ws = format!("http://localhost:{}/api/w/{W_ID}", server.addr.port());
    let client = reqwest::Client::new();
    let post = async |token: &str, route: &str, body: Value| {
        let resp = client
            .post(format!("{ws}/{route}"))
            .bearer_auth(token)
            .json(&body)
            .send()
            .await
            .unwrap();
        (resp.status().as_u16(), resp.text().await.unwrap())
    };

    let tool = |path: &str, hash: Option<&str>| {
        json!([{"id": "t", "value": {"tool_type": "flowmodule", "type": "script", "path": path,
            "hash": hash, "input_transforms": {}}}])
    };
    // 0x1007 is `f/closed/plain`: a pinned tool runs by hash, whatever path it is given.
    for (name, tools, refused) in [
        ("open", tool("f/open/s", None), false),
        ("closed", tool("f/closed/plain", None), true),
        ("deleted", tool("f/closed/d", None), true),
        ("pinned", tool("f/open/s", Some("0000000000001007")), true),
    ] {
        let judge = format!("f/open/judge_{name}");
        let dataset = format!("u/test-user-2/{name}");
        let (status, text) = post(
            "SECRET_TOKEN",
            "resources/create",
            json!({"path": judge, "resource_type": "ai_agent", "value": {"tools": tools}}),
        )
        .await;
        assert_eq!(status, 201, "{name}: {text}");
        let (status, text) = post(
            MEMBER,
            "ai_evals/datasets/create",
            json!({"path": dataset, "scorers": [{"kind": "agent", "path": judge}],
                "cases": [{"input": {"user_message": "hi"}}]}),
        )
        .await;
        assert!((200..300).contains(&status), "{name}: {status} {text}");

        let run = json!({"dataset": dataset,
            "subject": {"kind": "agent", "path": "f/open/judge_open"}});
        let (status, text) = post(MEMBER, "ai_evals/experiments/run", run).await;
        if refused {
            assert!(
                status == 403 && text.contains(&judge) && text.contains("readable"),
                "{name}: {status} {text}"
            );
        } else {
            assert_eq!(status, 200, "{name}: {text}");
        }
    }
    Ok(())
}
