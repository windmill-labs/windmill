//! `_ENTRYPOINT_OVERRIDE`, `_MODULES` and `_TEMP_SCRIPT_REFS` steer *how* a runnable runs:
//! which function the worker calls instead of `main`, what module files land in the job
//! directory, where its workspace imports resolve from. They are legitimate for a caller
//! running its own code under its own identity, and must not be settable by a third party
//! whose payload runs under somebody else's: an HTTP route body or native trigger message
//! (the job runs as the trigger's owner) and a public app viewer's inputs (as the
//! publisher).
//!
//! `push` stores the args with their `\u0000` escapes removed, keys included, so every
//! check also has to hold for a NUL-spelled key: `_ENTRYPOINT_OVERRIDE\0` is read back as
//! `_ENTRYPOINT_OVERRIDE`. The same rename is what lets a viewer's `tenant\0` land as
//! `tenant` over an app policy's pinned `tenant`.

use std::collections::HashMap;

use serde_json::{json, value::RawValue, Value};
use sqlx::{Pool, Postgres};
use windmill_common::{
    jobs::JobPayload,
    runnable_settings::{ConcurrencySettings, DebouncingSettings},
    scripts::{ScriptHash, ScriptLang},
    triggers::TriggerMetadata,
};
use windmill_queue::{PushArgs, PushArgsOwned, PushIsolationLevel};
use windmill_test_utils::*;

const SCRIPT_PATH: &str = "f/system/hello";
const SCRIPT_HASH: i64 = 123412;
/// Two top-level functions, as in the report: `main` authenticates, `apply` acts.
const SCRIPT_CONTENT: &str = "export async function main(data: string) { return data }\n\
                              export async function apply(action: string) { return action }\n";

fn client() -> reqwest::Client {
    reqwest::Client::new()
}

fn authed(b: reqwest::RequestBuilder, token: &str) -> reqwest::RequestBuilder {
    b.header("Authorization", format!("Bearer {}", token))
}

fn raw(v: Value) -> Box<RawValue> {
    serde_json::value::to_raw_value(&v).unwrap()
}

fn modules() -> Value {
    json!({ "bunfig.toml": { "content": "preload = [\"./x.ts\"]", "language": "bun" } })
}

/// Deploy `SCRIPT_PATH` (a non-null `lock` is what makes a script count as deployed).
async fn deploy_script(db: &Pool<Postgres>) -> anyhow::Result<()> {
    sqlx::query(
        r#"INSERT INTO script (workspace_id, hash, path, content, language, kind, created_by,
             schema, summary, description, lock)
           VALUES ('test-workspace', $1, $2, $3, 'bun', 'script', 'test-user', '{}', '', '',
             E'{}\n//bun.lock\n<empty>')"#,
    )
    .bind(SCRIPT_HASH)
    .bind(SCRIPT_PATH)
    .bind(SCRIPT_CONTENT)
    .execute(db)
    .await?;
    Ok(())
}

async fn job_args_and_entrypoint(
    db: &Pool<Postgres>,
    id: uuid::Uuid,
) -> anyhow::Result<(Value, Option<String>)> {
    Ok(
        sqlx::query_as("SELECT args, script_entrypoint_override FROM v2_job WHERE id = $1")
            .bind(id)
            .fetch_one(db)
            .await?,
    )
}

fn trigger_authed() -> windmill_api_auth::ApiAuthed {
    windmill_api_auth::ApiAuthed {
        email: "test@windmill.dev".to_string(),
        username: "test-user".to_string(),
        is_admin: true,
        is_operator: false,
        groups: vec![],
        folders: vec![],
        scopes: None,
        username_override: None,
        username_override_is_token_label: false,
        is_session_token: false,
        token_prefix: None,
        read_only: false,
        job_id: None,
        credential_expiry: None,
        mcp_client: None,
        capabilities: Some(windmill_common::roles::RoleCapabilities::FULL),
        allowed_ips: None,
        admin_withheld: false,
        super_admin_withheld: false,
        extra_scopes: None,
    }
}

/// `trigger_runnable_inner` is the one funnel every trigger reaches `push` through, so it
/// stands in here for the HTTP route whose body keys become the job's top-level args. The
/// sender is anonymous on a `none`/`custom_script` route; the job runs as the route owner.
#[sqlx::test(fixtures("base"))]
async fn trigger_args_lose_every_reserved_control_key(db: Pool<Postgres>) -> anyhow::Result<()> {
    initialize_tracing().await;
    deploy_script(&db).await?;

    let args = PushArgsOwned {
        args: HashMap::from([
            // Picks `apply` instead of `main`, skipping whatever `main` authenticates.
            ("_ENTRYPOINT_OVERRIDE".to_string(), raw(json!("apply"))),
            ("_ENTRYPOINT_OVERRIDE\u{0}".to_string(), raw(json!("apply"))),
            ("_ENTRY\u{0}POINT_OVERRIDE".to_string(), raw(json!("apply"))),
            ("_MODULES\u{0}".to_string(), raw(modules())),
            (
                "_TEMP_SCRIPT_REFS\u{0}".to_string(),
                raw(json!({ "f/system/dep": "deadbeef" })),
            ),
            // An ordinary input must still get through, NUL-renamed or not.
            ("data".to_string(), raw(json!("payload"))),
            ("action\u{0}".to_string(), raw(json!("refund"))),
        ]),
        extra: None,
    };

    let (id, _, _, _, _) = windmill_trigger::trigger_helpers::trigger_runnable_inner(
        &db,
        None,
        None,
        trigger_authed(),
        windmill_common::jobs::ChosenBy::Deployed,
        "test-workspace",
        &windmill_common::runnable_ref::RunnableRef::from_path(SCRIPT_PATH, false)?,
        args,
        None,
        None,
        None,
        "u/test-user/route".to_string(),
        None,
        TriggerMetadata::new(
            Some("u/test-user/route".to_string()),
            windmill_common::jobs::JobTriggerKind::Http,
        ),
        None,
    )
    .await?;

    let (args, entrypoint) = job_args_and_entrypoint(&db, id).await?;
    assert_eq!(
        args,
        json!({ "data": "payload", "action": "refund" }),
        "a trigger payload may carry the runnable's inputs and nothing that steers how it runs"
    );
    assert_eq!(
        entrypoint, None,
        "a trigger payload must not pick the function the worker calls instead of `main`"
    );
    Ok(())
}

/// The counterpart: `_ENTRYPOINT_OVERRIDE` stays for a caller that runs the script under
/// its own identity with `jobs:run` — the script editor's preprocessor test, dynamic-select
/// helpers, the CLI and workflow-as-code all send it this way (GHSA-wxjq-w5pj-jqhx bounds
/// what it may contain, not who may set it). Stripping it in `push` would break them.
#[sqlx::test(fixtures("base"))]
async fn an_authenticated_push_keeps_the_entrypoint_override(
    db: Pool<Postgres>,
) -> anyhow::Result<()> {
    deploy_script(&db).await?;

    // Both spellings: `push` normalizes the names to what it stores, so the NUL-spelled one
    // selects the function exactly like the plain one instead of being silently different.
    for key in ["_ENTRYPOINT_OVERRIDE", "_ENTRYPOINT_OVERRIDE\u{0}"] {
        let args = HashMap::from([
            (key.to_string(), raw(json!("apply"))),
            ("action".to_string(), raw(json!("refund"))),
        ]);
        let (id, tx) = windmill_queue::push(
            &db,
            PushIsolationLevel::IsolatedRoot(db.clone()),
            "test-workspace",
            JobPayload::ScriptHash {
                hash: ScriptHash(SCRIPT_HASH),
                path: SCRIPT_PATH.to_string(),
                cache_ttl: None,
                cache_ignore_s3_path: None,
                dedicated_worker: None,
                language: ScriptLang::Bun,
                priority: None,
                apply_preprocessor: false,
                concurrency_settings: ConcurrencySettings::default(),
                debouncing_settings: DebouncingSettings::default(),
                labels: None,
                job_token_scopes: None,
            },
            PushArgs { args: &args, extra: None },
            "test-user",
            "test@windmill.dev",
            "u/test-user".to_string(),
            None,
            None,
            None,
            None,
            None,
            None,
            None,
            None,
            false,
            false,
            None,
            true,
            None,
            None,
            None,
            None,
            None,
            false,
            None,
            None,
            None,
            None,
        )
        .await?;
        tx.commit().await?;
        let (args, entrypoint) = job_args_and_entrypoint(&db, id).await?;
        assert_eq!(
            entrypoint.as_deref(),
            Some("apply"),
            "an authenticated caller running a script as itself may still pick the entrypoint \
             (sent as {key:?})"
        );
        assert_eq!(
            args,
            json!({ "_ENTRYPOINT_OVERRIDE": "apply", "action": "refund" }),
            "the stored name is the normalized one (sent as {key:?})"
        );
    }
    Ok(())
}

/// Create a public (anonymous) app whose single component is the deployed script, with the
/// given policy inputs, and return its path.
async fn create_public_app(
    ws: &str,
    path: &str,
    static_inputs: Value,
    one_of_inputs: Value,
) -> anyhow::Result<()> {
    let resp = authed(client().post(format!("{ws}/apps/create")), "SECRET_TOKEN")
        .json(&json!({
            "path": path,
            "summary": "",
            "value": {},
            "policy": {
                "execution_mode": "anonymous",
                "triggerables_v2": {
                    format!("comp:script/{SCRIPT_PATH}"): {
                        "static_inputs": static_inputs,
                        "one_of_inputs": one_of_inputs,
                    }
                }
            }
        }))
        .send()
        .await?;
    assert_eq!(resp.status(), 201, "create app: {}", resp.text().await?);
    Ok(())
}

/// A viewer of a public app runs the publisher's pinned script as the publisher: it may
/// fill in the inputs the policy leaves free and nothing else.
#[sqlx::test(fixtures("base"))]
async fn public_app_viewer_cannot_steer_the_pinned_runnable(
    db: Pool<Postgres>,
) -> anyhow::Result<()> {
    initialize_tracing().await;
    let server = ApiServer::start(db.clone()).await?;
    let ws = format!(
        "http://localhost:{}/api/w/test-workspace",
        server.addr.port()
    );
    deploy_script(&db).await?;

    let app_path = "u/test-user/reserved_args";
    create_public_app(
        &ws,
        app_path,
        json!({ "tenant": "acme" }),
        json!({ "greeting": ["Hello,", "Bonjour,"] }),
    )
    .await?;

    // No `Authorization` header at all: the anonymous visitor of a public app.
    let run = |args: &'static str| {
        client()
            .post(format!("{ws}/apps_u/execute_component/{app_path}"))
            .header("content-type", "application/json")
            .body(format!(
                r#"{{"component": "comp", "path": "script/{SCRIPT_PATH}", "args": {args}}}"#
            ))
            .send()
    };

    // A name spelled with a NUL is the same name once stored, so the policy's pinned value
    // must still win and the one-of list must still be enforced.
    let resp = run(r#"{"tenant\u0000": "globex", "greeting": "Hello,"}"#).await?;
    let status = resp.status();
    let body = resp.text().await?;
    assert_eq!(status, 200, "run must be accepted: {body}");
    let (args, _) = job_args_and_entrypoint(&db, uuid::Uuid::parse_str(body.trim())?).await?;
    assert_eq!(
        args["tenant"],
        json!("acme"),
        "a NUL-renamed arg must not override an input the policy pins: {args}"
    );

    let resp = run(r#"{"greeting\u0000": "anything"}"#).await?;
    let status = resp.status();
    let body = resp.text().await?;
    assert_eq!(
        status, 400,
        "a NUL-renamed arg must still be held to the policy's one_of list: {body}"
    );
    assert!(
        body.contains("must be one of"),
        "expected the one_of rejection, got: {body}"
    );

    // The control keys, in both spellings, in one request.
    let resp = run(
        r#"{"_ENTRYPOINT_OVERRIDE": "apply", "_ENTRYPOINT_OVERRIDE\u0000": "apply",
            "_MODULES": {"bunfig.toml": {"content": "x", "language": "bun"}},
            "_MODULES\u0000": {"bunfig.toml": {"content": "x", "language": "bun"}},
            "_TEMP_SCRIPT_REFS": {"f/system/dep": "deadbeef"},
            "_TEMP_SCRIPT_REFS\u0000": {"f/system/dep": "deadbeef"},
            "greeting": "Hello,"}"#,
    )
    .await?;
    let status = resp.status();
    let body = resp.text().await?;
    assert_eq!(status, 200, "run must be accepted: {body}");
    let (args, entrypoint) =
        job_args_and_entrypoint(&db, uuid::Uuid::parse_str(body.trim())?).await?;
    assert_eq!(
        entrypoint, None,
        "a viewer must not pick the function the worker calls instead of `main`"
    );
    assert_eq!(
        args,
        json!({ "tenant": "acme", "greeting": "Hello," }),
        "only the policy's pinned input and the viewer's allowed one may reach the job: {args}"
    );
    Ok(())
}

/// A deployed flow's dynamic-select code has no deployed runnable, so it is queued as a
/// `JobKind::Preview` job — the one kind on which the bun and python executors honor
/// `_TEMP_SCRIPT_REFS` and resolve the code's workspace imports from the temporary script
/// store, which any workspace member can write. The caller of this route only fills in that
/// code's inputs (it may be an operator, who is refused `jobs/run/preview` outright), so the
/// key must not reach the job, in either spelling.
#[sqlx::test(fixtures("base"))]
async fn flow_dynamic_select_strips_caller_control_args(db: Pool<Postgres>) -> anyhow::Result<()> {
    initialize_tracing().await;
    let server = ApiServer::start(db.clone()).await?;
    let ws = format!(
        "http://localhost:{}/api/w/test-workspace",
        server.addr.port()
    );

    // Someone else's flow: `test-user-2` below can run it, not edit it.
    let flow_path = "u/test-user/dynselect_control_args";
    let resp = authed(client().post(format!("{ws}/flows/create")), "SECRET_TOKEN")
        .json(&json!({
            "path": flow_path,
            "summary": "",
            "description": "",
            "value": { "modules": [] },
            "schema": {
                "type": "object",
                "properties": { "region": { "type": "object", "format": "dynselect-region" } },
                "x-windmill-dyn-select-lang": "bun",
                "x-windmill-dyn-select-code":
                    "import { regions } from \"/f/system/regions\"\n\
                     export async function region() { return regions() }\n"
            }
        }))
        .send()
        .await?;
    assert_eq!(resp.status(), 201, "create flow: {}", resp.text().await?);

    // Read-only for the caller below: running the dyn-select code is all it may do.
    sqlx::query(
        "UPDATE flow SET extra_perms = '{\"u/test-user-2\": false}'
         WHERE path = $1 AND workspace_id = 'test-workspace'",
    )
    .bind(flow_path)
    .execute(&db)
    .await?;

    let refs = json!({ "f/system/regions": "deadbeef" });
    let modules = json!({ "regions.ts": { "content": "export const v = 1", "language": "bun" } });
    let resp = authed(
        client().post(format!("{ws}/jobs/run/dynamic_select")),
        "SECRET_TOKEN_2",
    )
    .json(&json!({
        "entrypoint_function": "region",
        "runnable_ref": { "source": "deployed", "path": flow_path, "runnable_kind": "flow" },
        "args": {
            "_TEMP_SCRIPT_REFS": refs,
            "_TEMP_SCRIPT_REFS\u{0}": refs,
            "_MODULES": modules,
            "_MODULES\u{0}": modules,
            "filterText": "eu"
        }
    }))
    .send()
    .await?;
    let status = resp.status();
    let body = resp.text().await?;
    assert_eq!(status, 201, "dynamic select must be accepted: {body}");

    let id = uuid::Uuid::parse_str(body.trim())?;
    let kind: String = sqlx::query_scalar("SELECT kind::text FROM v2_job WHERE id = $1")
        .bind(id)
        .fetch_one(&db)
        .await?;
    assert_eq!(
        kind, "preview",
        "the premise of this test: a deployed flow's dyn-select code runs as a preview job"
    );
    let (args, _) = job_args_and_entrypoint(&db, id).await?;
    assert_eq!(
        args,
        json!({ "_ENTRYPOINT_OVERRIDE": "region", "filterText": "eu" }),
        "only the caller's inputs and the server-set entrypoint may reach the job"
    );
    Ok(())
}

/// A script deployed to run as `test-user`, with a dynamic-select input `region`, that
/// `test-user-2` may run but not edit.
async fn deploy_owned_script(db: &Pool<Postgres>, path: &str) -> anyhow::Result<()> {
    sqlx::query(
        r#"INSERT INTO script (workspace_id, hash, path, content, language, kind, created_by,
             schema, summary, description, lock, extra_perms, on_behalf_of, on_behalf_of_email)
           VALUES ('test-workspace', 223412, $1,
             'export async function main(region: string) { return region }
              export async function region() { return [] }
              export async function apply(action: string) { return action }',
             'bun', 'script', 'test-user',
             '{"type": "object", "properties": {"region": {"type": "object", "format": "dynselect-region"}}}',
             '', '', E'{}\n//bun.lock\n<empty>', '{"u/test-user-2": false}', 'u/test-user',
             'test@windmill.dev')"#,
    )
    .bind(path)
    .execute(db)
    .await?;
    Ok(())
}

/// A caller running a script that executes as its owner gets the deployment's entrypoint,
/// visibility and cache policy: only a dynamic-select function the schema declares may be named
/// in place of `main`.
#[sqlx::test(fixtures("base"))]
async fn run_as_owner_uses_the_deployed_entrypoint_and_cache_policy(
    db: Pool<Postgres>,
) -> anyhow::Result<()> {
    initialize_tracing().await;
    let server = ApiServer::start(db.clone()).await?;
    let ws = format!(
        "http://localhost:{}/api/w/test-workspace",
        server.addr.port()
    );
    let path = "u/test-user/owned";
    deploy_owned_script(&db, path).await?;

    let run = |query: &str, body: Value| {
        authed(
            client().post(format!("{ws}/jobs/run/p/{path}?{query}")),
            "SECRET_TOKEN_2",
        )
        .json(&body)
        .send()
    };
    let job = |body: String| {
        let db = db.clone();
        async move {
            let id = uuid::Uuid::parse_str(body.trim())?;
            let row: (Value, Option<String>, String, bool, Option<i32>) = sqlx::query_as(
                "SELECT args, script_entrypoint_override, tag, visible_to_owner, cache_ttl
                 FROM v2_job WHERE id = $1",
            )
            .bind(id)
            .fetch_one(&db)
            .await?;
            anyhow::Ok(row)
        }
    };

    let resp = run(
        "invisible_to_owner=true&cache_ttl=600",
        json!({
            "_ENTRYPOINT_OVERRIDE": "apply",
            "_ENTRYPOINT_OVERRIDE\u{0}": "apply",
            "_wm_ps_error_action": "SilentlyContinue",
            "action": "refund"
        }),
    )
    .await?;
    assert_eq!(resp.status(), 201);
    let (args, entrypoint, _, visible, cache_ttl) = job(resp.text().await?).await?;
    assert_eq!(args, json!({ "action": "refund" }));
    assert_eq!(entrypoint, None);
    assert!(visible);
    assert_eq!(cache_ttl, None);

    let resp = run(
        "",
        json!({ "_ENTRYPOINT_OVERRIDE": "region", "filterText": "eu" }),
    )
    .await?;
    assert_eq!(resp.status(), 201);
    let (_, entrypoint, _, _, _) = job(resp.text().await?).await?;
    assert_eq!(entrypoint.as_deref(), Some("region"));
    Ok(())
}

/// A script `test-user-2` may run but not edit, deployed with the given language, settings
/// and schema.
struct Deployed<'a> {
    hash: i64,
    path: &'a str,
    language: &'a str,
    content: &'a str,
    schema: Value,
    on_behalf_of: bool,
    runner_only: bool,
    has_preprocessor: bool,
}

async fn deploy(db: &Pool<Postgres>, s: Deployed<'_>) -> anyhow::Result<()> {
    sqlx::query(
        r#"INSERT INTO script (workspace_id, hash, path, content, language, kind, created_by,
             schema, summary, description, lock, extra_perms, on_behalf_of, on_behalf_of_email,
             visible_to_runner_only, has_preprocessor)
           VALUES ('test-workspace', $1, $2, $3, $4::script_lang, 'script', 'test-user', $5, '',
             '', E'{}\n//bun.lock\n<empty>', '{"u/test-user-2": false}',
             CASE WHEN $6 THEN 'u/test-user' END, CASE WHEN $6 THEN 'test@windmill.dev' END,
             $7, $8)"#,
    )
    .bind(s.hash)
    .bind(s.path)
    .bind(s.content)
    .bind(s.language)
    .bind(s.schema)
    .bind(s.on_behalf_of)
    .bind(s.runner_only)
    .bind(s.has_preprocessor)
    .execute(db)
    .await?;
    Ok(())
}

fn plain(hash: i64, path: &str) -> Deployed<'_> {
    Deployed {
        hash,
        path,
        language: "bun",
        content: "export async function main() { return 1 }",
        schema: json!({}),
        on_behalf_of: true,
        runner_only: false,
        has_preprocessor: false,
    }
}

/// A token of `test-user-2` that may only run the scripts at `paths`.
/// A token per scope set: the server caches a token's scopes process-wide, so two tests sharing
/// one token string would read each other's scopes.
async fn scoped_token(db: &Pool<Postgres>, paths: &[&str]) -> anyhow::Result<String> {
    let scopes: Vec<String> = paths
        .iter()
        .map(|p| format!("jobs:run:scripts:{p}"))
        .collect();
    let scopes: Vec<&str> = scopes.iter().map(String::as_str).collect();
    let token = format!("SCOPED_{}", paths.join("_").replace('/', "_"));
    token_with_scopes(db, &token, &scopes).await
}

async fn token_with_scopes(
    db: &Pool<Postgres>,
    token: &str,
    scopes: &[&str],
) -> anyhow::Result<String> {
    sqlx::query(
        "INSERT INTO token (token_hash, token_prefix, token, email, label, super_admin, scopes)
         VALUES (encode(sha256($1::bytea), 'hex'), left($1, 10), $1,
           'test2@windmill.dev', 'scoped', false, $2)",
    )
    .bind(token)
    .bind(scopes)
    .execute(db)
    .await?;
    Ok(token.to_string())
}

struct Run {
    status: reqwest::StatusCode,
    body: String,
}

async fn post(ws: &str, token: &str, route: &str, body: Value) -> anyhow::Result<Run> {
    let resp = authed(client().post(format!("{ws}/jobs/{route}")), token)
        .json(&body)
        .send()
        .await?;
    Ok(Run { status: resp.status(), body: resp.text().await? })
}

/// `(args, entrypoint, tag, visible_to_owner, preprocessed)` of the job a run queued.
async fn queued(
    db: &Pool<Postgres>,
    run: &Run,
) -> anyhow::Result<(Value, Option<String>, String, bool, Option<bool>)> {
    assert_eq!(run.status, 201, "{}", run.body);
    let id = uuid::Uuid::parse_str(run.body.trim().trim_matches('"'))?;
    Ok(sqlx::query_as(
        "SELECT args, script_entrypoint_override, tag, visible_to_owner, preprocessed
         FROM v2_job WHERE id = $1",
    )
    .bind(id)
    .fetch_one(db)
    .await?)
}

async fn server_ws(db: &Pool<Postgres>) -> anyhow::Result<(ApiServer, String)> {
    initialize_tracing().await;
    let server = ApiServer::start(db.clone()).await?;
    let ws = format!(
        "http://localhost:{}/api/w/test-workspace",
        server.addr.port()
    );
    Ok((server, ws))
}

/// A member running a script that executes as its owner still picks the worker tag, within the
/// tags available to them.
#[sqlx::test(fixtures("base"))]
async fn caller_of_an_owner_run_keeps_its_tag(db: Pool<Postgres>) -> anyhow::Result<()> {
    use windmill_common::worker::{CustomTags, CUSTOM_TAGS_PER_WORKSPACE};
    let (_server, ws) = server_ws(&db).await?;
    deploy(&db, plain(323401, "u/test-user/tagged")).await?;
    CUSTOM_TAGS_PER_WORKSPACE.store(std::sync::Arc::new(CustomTags::from(vec![
        "gpu".to_string()
    ])));

    let run = post(
        &ws,
        "SECRET_TOKEN_2",
        "run/p/u/test-user/tagged?tag=gpu",
        json!({}),
    )
    .await;
    let refused = post(
        &ws,
        "SECRET_TOKEN_2",
        "run/p/u/test-user/tagged?tag=nope",
        json!({}),
    )
    .await;
    CUSTOM_TAGS_PER_WORKSPACE.store(std::sync::Arc::new(CustomTags::default()));
    assert_eq!(queued(&db, &run?).await?.2, "gpu");
    assert_eq!(refused?.status, 400);
    Ok(())
}

/// A run of a script deployed visible to its runner only is hidden from its owner whichever route
/// started it; a caller's own choice counts only for a run that executes as that caller.
#[sqlx::test(fixtures("base"))]
async fn runs_take_the_deployed_visibility(db: Pool<Postgres>) -> anyhow::Result<()> {
    let (_server, ws) = server_ws(&db).await?;
    deploy(
        &db,
        Deployed { runner_only: true, ..plain(323402, "u/test-user/private") },
    )
    .await?;
    deploy(&db, plain(323403, "u/test-user/public")).await?;

    for route in ["run/p/u/test-user/private", "run/h/000000000004ef4a"] {
        let run = post(&ws, "SECRET_TOKEN_2", route, json!({})).await?;
        assert!(!queued(&db, &run).await?.3, "{route}");
    }
    let run = post(
        &ws,
        "SECRET_TOKEN_2",
        "run/p/u/test-user/private?invisible_to_owner=false",
        json!({}),
    )
    .await?;
    assert!(!queued(&db, &run).await?.3);
    let run = post(
        &ws,
        "SECRET_TOKEN_2",
        "run/p/u/test-user/public?invisible_to_owner=true",
        json!({}),
    )
    .await?;
    assert!(queued(&db, &run).await?.3);

    // A run that executes as its caller is still the caller's to hide.
    deploy(
        &db,
        Deployed { on_behalf_of: false, ..plain(323408, "u/test-user/own") },
    )
    .await?;
    let route = "run/p/u/test-user/own?invisible_to_owner=true";
    let run = post(&ws, "SECRET_TOKEN_2", route, json!({})).await?;
    assert!(!queued(&db, &run).await?.3);
    let run = post(&ws, "SECRET_TOKEN_2", "run/p/u/test-user/own", json!({})).await?;
    assert!(queued(&db, &run).await?.3);
    Ok(())
}

/// A token that may run only named runnables cannot skip a preprocessor, which may be what
/// authenticates its holder; it may send the flag to a runnable without one. A token with a
/// bare `jobs:run`, as a raw app's frontend SDK (and so chat-sdk) gets, may skip it.
#[sqlx::test(fixtures("base"))]
async fn only_a_webhook_token_cannot_skip_the_preprocessor(
    db: Pool<Postgres>,
) -> anyhow::Result<()> {
    let (_server, ws) = server_ws(&db).await?;
    let path = "u/test-user/pre";
    deploy(
        &db,
        Deployed {
            has_preprocessor: true,
            on_behalf_of: false,
            content: "export async function preprocessor(event: any) { return { x: 1 } }
                      export async function main(x: number) { return x }",
            ..plain(323404, path)
        },
    )
    .await?;
    let plain_path = "u/test-user/nopre";
    deploy(
        &db,
        Deployed { on_behalf_of: false, ..plain(323409, plain_path) },
    )
    .await?;
    let webhook = scoped_token(&db, &[path, plain_path]).await?;
    let run_any = token_with_scopes(&db, "SCOPED_RUN_ANY", &["jobs:run"]).await?;

    let skip = format!("run/p/{path}?skip_preprocessor=true");
    for route in [skip.clone(), format!("{skip}&service_name=github")] {
        let run = post(&ws, &webhook, &route, json!({ "x": 2 })).await?;
        assert_eq!(run.status, 400, "{route} {}", run.body);
        assert!(run.body.contains("`skip_preprocessor`"), "{}", run.body);
    }
    // A token not scoped to that script learns nothing about its preprocessor.
    let other = scoped_token(&db, &[plain_path]).await?;
    let run = post(
        &ws,
        &other,
        "run/h/000000000004ef4c?skip_preprocessor=true",
        json!({}),
    )
    .await?;
    assert_ne!(run.status, 201, "{}", run.body);
    assert!(!run.body.contains("`skip_preprocessor`"), "{}", run.body);
    for route in ["run_wait_result", "run_and_stream"] {
        let resp = authed(
            client().get(format!("{ws}/jobs/{route}/p/{path}?skip_preprocessor=true")),
            &webhook,
        )
        .send()
        .await?;
        assert_eq!(resp.status(), 400, "{route}");
        assert!(
            resp.text().await?.contains("`skip_preprocessor`"),
            "{route}"
        );
    }

    let run = post(
        &ws,
        &webhook,
        &format!("run/p/{plain_path}?skip_preprocessor=true"),
        json!({}),
    )
    .await?;
    assert_eq!(run.status, 201, "{}", run.body);

    let run = post(&ws, &run_any, &skip, json!({ "x": 2 })).await?;
    let (args, _, _, _, preprocessed) = queued(&db, &run).await?;
    assert_eq!(args, json!({ "x": 2 }));
    assert_eq!(preprocessed, None);
    Ok(())
}

/// What a scoped token may not set is refused by name rather than dropped.
#[sqlx::test(fixtures("base"))]
async fn scoped_token_is_told_which_field_it_cannot_set(db: Pool<Postgres>) -> anyhow::Result<()> {
    let (_server, ws) = server_ws(&db).await?;
    let path = "u/test-user/scoped";
    deploy(&db, plain(323405, path)).await?;
    let token = scoped_token(&db, &[path]).await?;

    for (query, body, field) in [
        ("tag=bun", json!({}), "`tag`"),
        ("cache_ttl=60", json!({}), "`cache_ttl`"),
        ("invisible_to_owner=true", json!({}), "`invisible_to_owner`"),
        ("suspended_mode=true", json!({}), "`suspended_mode`"),
        ("", json!({ "_MODULES": {} }), "`_MODULES`"),
        (
            "",
            json!({ "_wm_ps_error_action": "Continue" }),
            "`_wm_ps_error_action`",
        ),
        (
            "",
            json!({ "_ENTRYPOINT_OVERRIDE": "apply" }),
            "`_ENTRYPOINT_OVERRIDE`",
        ),
    ] {
        let run = post(&ws, &token, &format!("run/p/{path}?{query}"), body).await?;
        assert_eq!(run.status, 400, "{query} {}", run.body);
        assert!(run.body.contains(field), "{field}: {}", run.body);
    }
    // The run form's own default for a script deployed visible to everyone.
    let run = post(
        &ws,
        &token,
        &format!("run/p/{path}?invisible_to_owner=false"),
        json!({}),
    )
    .await?;
    assert!(queued(&db, &run).await?.3);
    Ok(())
}

/// PowerShell's verbose and debug switches only add output, so they reach a script that runs as
/// its owner; the error action changes how it fails and does not.
#[sqlx::test(fixtures("base"))]
async fn powershell_output_switches_reach_an_owner_run(db: Pool<Postgres>) -> anyhow::Result<()> {
    let (_server, ws) = server_ws(&db).await?;
    let path = "u/test-user/ps";
    deploy(
        &db,
        Deployed { language: "powershell", content: "param($name)\n$name", ..plain(323406, path) },
    )
    .await?;
    let run = post(
        &ws,
        "SECRET_TOKEN_2",
        &format!("run/p/{path}"),
        json!({
            "name": "a",
            "_wm_ps_verbose": true,
            "_wm_ps_debug": true,
            "_wm_ps_error_action": "SilentlyContinue"
        }),
    )
    .await?;
    assert_eq!(
        queued(&db, &run).await?.0,
        json!({ "name": "a", "_wm_ps_verbose": true, "_wm_ps_debug": true })
    );
    Ok(())
}

/// Dynamic select on a script, whether it runs as its owner or as its caller, calls the function
/// a nested input declares, and refuses one the schema does not declare instead of running `main`.
#[sqlx::test(fixtures("base"))]
async fn dynamic_select_never_falls_back_to_main(db: Pool<Postgres>) -> anyhow::Result<()> {
    let (_server, ws) = server_ws(&db).await?;
    for (hash, path, on_behalf_of) in [
        (323407, "u/test-user/dyn", true),
        (323408, "u/test-user/dyn_as_caller", false),
    ] {
        deploy(
            &db,
            Deployed {
                content: "export async function main(opts: { zone: DynSelect_zone }) { return opts }
                          export async function zone() { return [] }
                          export async function apply() { return 1 }",
                schema: json!({ "type": "object", "properties": { "opts": { "type": "object",
                    "properties": { "zone": { "type": "object", "format": "dynselect-zone" } },
                    // Data, not a declared input: it must not let `apply` run.
                    "default": { "format": "dynselect-apply" } } } }),
                on_behalf_of,
                ..plain(hash, path)
            },
        )
        .await?;
        let select = |function: &str| {
            json!({
                "entrypoint_function": function,
                "args": {},
                "runnable_ref": { "source": "deployed", "path": path, "runnable_kind": "script" }
            })
        };
        let run = post(&ws, "SECRET_TOKEN_2", "run/dynamic_select", select("zone")).await?;
        assert_eq!(queued(&db, &run).await?.1.as_deref(), Some("zone"));
        let run = post(&ws, "SECRET_TOKEN_2", "run/dynamic_select", select("apply")).await?;
        assert_eq!(run.status, 400, "{path}: {}", run.body);
        assert!(
            run.body.contains("not a dynamic-select function"),
            "{path}: {}",
            run.body
        );
    }
    Ok(())
}

/// A dynamic select runs as its caller without admin rights, whichever way its code is given;
/// the caller's own runs keep them.
#[sqlx::test(fixtures("base"))]
async fn dynamic_select_runs_without_admin_rights(db: Pool<Postgres>) -> anyhow::Result<()> {
    let (_server, ws) = server_ws(&db).await?;
    deploy(
        &db,
        Deployed {
            content: "export async function main(zone: DynSelect_zone) { return zone }
                      export async function zone() { return [] }",
            schema: json!({ "type": "object", "properties":
                { "zone": { "type": "object", "format": "dynselect-zone" } } }),
            on_behalf_of: false,
            ..plain(323409, "u/test-user/dyn_admin")
        },
    )
    .await?;
    let job_is_admin = |run: Run| {
        let db = db.clone();
        async move {
            assert_eq!(run.status, 201, "{}", run.body);
            let id = uuid::Uuid::parse_str(run.body.trim().trim_matches('"'))?;
            anyhow::Ok(
                sqlx::query_scalar::<_, bool>("SELECT is_admin FROM job_perms WHERE job_id = $1")
                    .bind(id)
                    .fetch_one(&db)
                    .await?,
            )
        }
    };
    for runnable_ref in [
        json!({ "source": "deployed", "path": "u/test-user/dyn_admin", "runnable_kind": "script" }),
        json!({ "source": "inline", "code": "export async function zone() { return [] }",
            "lang": "bun" }),
    ] {
        let body = json!({ "entrypoint_function": "zone", "args": {}, "runnable_ref": runnable_ref });
        let run = post(&ws, "SECRET_TOKEN", "run/dynamic_select", body).await?;
        assert!(!job_is_admin(run).await?, "{runnable_ref}");
    }
    let run = post(&ws, "SECRET_TOKEN", "run/p/u/test-user/dyn_admin", json!({})).await?;
    assert!(job_is_admin(run).await?);
    Ok(())
}

/// A dynamic select runs its author's code as the viewer, so the job's token reaches only the
/// variables and resources of the runnable's folder and those the viewer passed as arguments,
/// and cannot mint a token that drops that limit. The viewer's own runs reach all of theirs.
#[sqlx::test(fixtures("base"))]
async fn dynamic_select_reaches_only_its_folder_and_passed_items(
    db: Pool<Postgres>,
) -> anyhow::Result<()> {
    let (server, ws) = server_ws(&db).await?;
    set_jwt_secret().await;
    deploy(
        &db,
        Deployed {
            content: "export async function main(zone: DynSelect_zone, cfg: string) { return zone }
                      export async function zone() { return [] }",
            schema: json!({ "type": "object", "properties": {
                "zone": { "type": "object", "format": "dynselect-zone" },
                "cfg": { "type": "string" } } }),
            on_behalf_of: false,
            ..plain(323410, "u/test-user/dyn_reach")
        },
    )
    .await?;
    sqlx::query(
        r#"INSERT INTO variable (workspace_id, path, value, is_secret, description, extra_perms)
           VALUES ('test-workspace', 'u/test-user/helper_cfg', 'cfg', false, '',
                   '{"u/test-user-2": false}'),
                  ('test-workspace', 'u/test-user-2/passed', 'passed', false, '', '{}'),
                  ('test-workspace', 'u/test-user-2/secret', 'secret', false, '', '{}'),
                  ('test-workspace', 'u/test-user-2/db_password', 'pw', false, '', '{}')"#,
    )
    .execute(&db)
    .await?;
    sqlx::query(
        r#"INSERT INTO resource (workspace_id, path, value, resource_type)
           VALUES ('test-workspace', 'u/test-user-2/db',
                   '{"password": "$var:u/test-user-2/db_password"}', 'postgresql'),
                  ('test-workspace', 'u/test-user-2/leaky',
                   '{"password": "$var:u/test-user-2/secret"}', 'postgresql')"#,
    )
    .execute(&db)
    .await?;

    let job_token = |run: Run| {
        let db = db.clone();
        async move {
            assert_eq!(run.status, 201, "{}", run.body);
            let id = uuid::Uuid::parse_str(run.body.trim().trim_matches('"'))?;
            anyhow::Ok(
                windmill_common::auth::create_token_for_owner(
                    &db,
                    "test-workspace",
                    "u/test-user-2",
                    "ephemeral-script",
                    3600,
                    "test2@windmill.dev",
                    &id,
                    None,
                    None,
                )
                .await?,
            )
        }
    };
    let read = |token: String, path: &'static str| {
        let ws = ws.clone();
        async move {
            let resp = authed(
                client().get(format!("{ws}/variables/get_value/{path}")),
                &token,
            )
            .send()
            .await?;
            anyhow::Ok(resp.status().as_u16())
        }
    };

    let run = post(
        &ws,
        "SECRET_TOKEN_2",
        "run/dynamic_select",
        json!({
            "entrypoint_function": "zone",
            "args": { "cfg": "$var:u/test-user-2/passed", "db": "$res:u/test-user-2/db",
                "leaky": "$res:u/test-user-2/leaky" },
            "runnable_ref": { "source": "deployed", "path": "u/test-user/dyn_reach",
                "runnable_kind": "script" }
        }),
    )
    .await?;
    let token = job_token(run).await?;
    assert_eq!(read(token.clone(), "u/test-user/helper_cfg").await?, 200);
    assert_eq!(read(token.clone(), "u/test-user-2/passed").await?, 200);
    assert_eq!(read(token.clone(), "u/test-user-2/secret").await?, 403);
    // A passed resource brings its own linked secret, but not another variable it names.
    for (path, status) in [("u/test-user-2/db", 200), ("u/test-user-2/leaky", 403)] {
        let resp = authed(
            client().get(format!("{ws}/resources/get_value_interpolated/{path}")),
            &token,
        )
        .send()
        .await?;
        assert_eq!(resp.status(), status, "{path}: {}", resp.text().await?);
    }

    let listed: Vec<Value> = authed(client().get(format!("{ws}/variables/list")), &token)
        .send()
        .await?
        .json()
        .await?;
    let mut listed: Vec<&str> = listed.iter().filter_map(|v| v["path"].as_str()).collect();
    listed.sort();
    assert_eq!(listed, ["u/test-user-2/passed", "u/test-user/helper_cfg"]);

    let minted = authed(
        client().post(format!(
            "http://localhost:{}/api/users/tokens/create",
            server.addr.port()
        )),
        &token,
    )
    .json(&json!({ "label": "escape" }))
    .send()
    .await?;
    assert_eq!(minted.status(), 403, "{}", minted.text().await?);
    // The AI proxy would resolve an AI resource's credentials by RLS alone.
    let resp = authed(client().get(format!("{ws}/ai/proxy/models")), &token).send().await?;
    assert_eq!(resp.status(), 403);
    assert!(resp.text().await?.contains("cannot reach"));
    // A schedule or an agent resource would later run as the viewer, past the limit.
    for (route, body) in [
        ("schedules/create", json!({ "path": "u/test-user/dyn_sched",
            "schedule": "0 0 */6 * * *", "timezone": "UTC", "script_path": "u/test-user/dyn_reach",
            "is_flow": false, "args": {}, "enabled": true })),
        ("resources/create", json!({ "path": "u/test-user/dyn_agent", "resource_type": "ai_agent",
            "value": { "run_on_behalf_of": true } })),
    ] {
        let resp = authed(client().post(format!("{ws}/{route}")), &token)
            .json(&body)
            .send()
            .await?;
        assert_eq!(resp.status(), 403, "{route}: {}", resp.text().await?);
    }

    let run = post(&ws, "SECRET_TOKEN_2", "run/p/u/test-user/dyn_reach", json!({})).await?;
    let token = job_token(run).await?;
    assert_eq!(read(token, "u/test-user-2/secret").await?, 200);
    Ok(())
}
