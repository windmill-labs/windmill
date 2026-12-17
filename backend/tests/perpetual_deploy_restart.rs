//! A deploy stops the perpetual runs at its path and starts them again on the version it made
//! runnable, unless that version no longer loops.

use serde_json::{json, Value};
use sqlx::{Pool, Postgres};
use uuid::Uuid;
use windmill_queue::restart_perpetual_runs_on_new_version;

const W_ID: &str = "test-workspace";

// Paths are distinct across tests: a path resolves to its deployed version through a
// process-wide cache, while each test runs against its own database.
async fn insert_version(
    db: &Pool<Postgres>,
    path: &str,
    hash: i64,
    age_s: f64,
    perpetual: bool,
) -> anyhow::Result<()> {
    insert_tagged_version(db, path, hash, age_s, perpetual, None).await
}

async fn insert_tagged_version(
    db: &Pool<Postgres>,
    path: &str,
    hash: i64,
    age_s: f64,
    perpetual: bool,
    tag: Option<&str>,
) -> anyhow::Result<()> {
    sqlx::query(
        "INSERT INTO script (workspace_id, hash, path, summary, description, content, created_by, \
            language, lock, restart_unless_cancelled, tag, created_at) \
         VALUES ($1, $2, $3, '', '', 'echo', 'test-user', 'bash', '', $4, $5, \
            now() - make_interval(secs => $6))",
    )
    .bind(W_ID)
    .bind(hash)
    .bind(path)
    .bind(perpetual)
    .bind(tag)
    .bind(age_s)
    .execute(db)
    .await?;
    Ok(())
}

/// A run of `hash` a worker has started.
async fn start_run(db: &Pool<Postgres>, path: &str, hash: i64) -> anyhow::Result<Uuid> {
    start_run_as(db, path, hash, "test-user", "test@windmill.dev").await
}

/// `username` and `email` name one identity, as they do on a real run, so what the replacement
/// inherits can be told apart from what the deployed version names.
async fn start_run_as(
    db: &Pool<Postgres>,
    path: &str,
    hash: i64,
    username: &str,
    email: &str,
) -> anyhow::Result<Uuid> {
    let id = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO v2_job (id, workspace_id, created_by, created_at, permissioned_as, \
            permissioned_as_email, kind, runnable_id, runnable_path, script_lang, tag, args, \
            visible_to_owner) \
         VALUES ($1, $2, $6, now(), 'u/' || $6, $5, 'script', $3, \
            $4, 'bash', 'bash', '{\"n\": 1}', true)",
    )
    .bind(id)
    .bind(W_ID)
    .bind(hash)
    .bind(path)
    .bind(email)
    .bind(username)
    .execute(db)
    .await?;
    sqlx::query(
        "INSERT INTO v2_job_queue (id, workspace_id, scheduled_for, running, started_at, tag) \
         VALUES ($1, $2, now(), true, now(), 'bash')",
    )
    .bind(id)
    .bind(W_ID)
    .execute(db)
    .await?;
    Ok(id)
}

#[sqlx::test(fixtures("base"))]
async fn a_deploy_restarts_the_runs_of_earlier_versions(db: Pool<Postgres>) -> anyhow::Result<()> {
    let path = "u/test-user/restarted";
    insert_version(&db, path, 101, 60.0, true).await?;
    let running = start_run(&db, path, 101).await?;
    insert_version(&db, path, 102, 0.0, true).await?;

    restart_perpetual_runs_on_new_version(&db, W_ID, path, "test-user").await;

    let canceled: Option<String> =
        sqlx::query_scalar("SELECT canceled_reason FROM v2_job_queue WHERE id = $1")
            .bind(running)
            .fetch_one(&db)
            .await?;
    assert!(
        canceled.is_some_and(|reason| reason.contains(path)),
        "the run of the earlier version is canceled"
    );

    // Joined on the queue: a row in `v2_job` that never reached it would run nothing.
    let (hash, args): (i64, Value) = sqlx::query_as(
        "SELECT j.runnable_id, j.args FROM v2_job j JOIN v2_job_queue q USING (id) \
         WHERE j.workspace_id = $1 AND j.runnable_path = $2 AND j.id <> $3 \
         AND q.canceled_by IS NULL",
    )
    .bind(W_ID)
    .bind(path)
    .bind(running)
    .fetch_one(&db)
    .await?;
    assert_eq!(hash, 102, "the next run is queued on the deployed version");
    assert_eq!(
        args,
        json!({ "n": 1 }),
        "with the arguments of the run it replaces"
    );
    Ok(())
}

/// A run carries what started it until its own completion swaps in what the preprocessor returned,
/// so a replacement pushed without one would hand `main` the raw arguments, and every iteration
/// after it the same.
#[sqlx::test(fixtures("base"))]
async fn a_replacement_preprocesses_arguments_the_replaced_run_had_not(
    db: Pool<Postgres>,
) -> anyhow::Result<()> {
    let path = "u/test-user/preprocessed";
    insert_version(&db, path, 501, 60.0, true).await?;
    let running = start_run(&db, path, 501).await?;
    insert_version(&db, path, 502, 0.0, true).await?;
    sqlx::query(
        "UPDATE script SET has_preprocessor = true WHERE hash = ANY('{501,502}') AND workspace_id = $1",
    )
    .bind(W_ID)
    .execute(&db)
    .await?;
    sqlx::query("UPDATE v2_job SET preprocessed = false WHERE id = $1")
        .bind(running)
        .execute(&db)
        .await?;

    restart_perpetual_runs_on_new_version(&db, W_ID, path, "test-user").await;

    let preprocessed: Option<bool> = sqlx::query_scalar(
        "SELECT preprocessed FROM v2_job \
         WHERE workspace_id = $1 AND runnable_path = $2 AND id <> $3",
    )
    .bind(W_ID)
    .bind(path)
    .bind(running)
    .fetch_one(&db)
    .await?;
    assert_eq!(
        preprocessed,
        Some(false),
        "the replacement is queued to go through the preprocessor"
    );
    Ok(())
}

/// A version that names an identity runs as it, like any run of that version by path, rather than
/// as whoever started the loop.
#[sqlx::test(fixtures("base"))]
async fn a_replacement_runs_as_the_identity_the_deployed_version_names(
    db: Pool<Postgres>,
) -> anyhow::Result<()> {
    let path = "u/test-user/on-behalf-of";
    insert_version(&db, path, 601, 60.0, true).await?;
    let running = start_run_as(&db, path, 601, "test-user-2", "test2@windmill.dev").await?;
    insert_version(&db, path, 602, 0.0, true).await?;
    sqlx::query(
        "UPDATE script SET on_behalf_of = 'u/test-user' WHERE hash = 602 AND workspace_id = $1",
    )
    .bind(W_ID)
    .execute(&db)
    .await?;

    restart_perpetual_runs_on_new_version(&db, W_ID, path, "test-user").await;

    let (permissioned_as, email): (String, String) = sqlx::query_as(
        "SELECT permissioned_as, permissioned_as_email FROM v2_job \
         WHERE workspace_id = $1 AND runnable_path = $2 AND id <> $3",
    )
    .bind(W_ID)
    .bind(path)
    .bind(running)
    .fetch_one(&db)
    .await?;
    assert_eq!(permissioned_as, "u/test-user");
    assert_eq!(
        email, "test@windmill.dev",
        "resolved from the identity the version names, not the one the replaced run had"
    );
    Ok(())
}

/// The identity an earlier version names stays with that version's code: a version deployed by
/// someone else without one does not take it over.
#[sqlx::test(fixtures("base"))]
async fn a_run_keeps_its_version_when_the_deployed_one_drops_its_identity(
    db: Pool<Postgres>,
) -> anyhow::Result<()> {
    let path = "u/test-user/named-identity";
    insert_version(&db, path, 801, 60.0, true).await?;
    sqlx::query(
        "UPDATE script SET on_behalf_of = 'u/test-user' WHERE hash = 801 AND workspace_id = $1",
    )
    .bind(W_ID)
    .execute(&db)
    .await?;
    let running = start_run(&db, path, 801).await?;
    insert_version(&db, path, 802, 0.0, true).await?;

    restart_perpetual_runs_on_new_version(&db, W_ID, path, "test-user-2").await;

    let queued: Vec<(Uuid, Option<String>)> = sqlx::query_as(
        "SELECT q.id, q.canceled_reason FROM v2_job_queue q JOIN v2_job j USING (id) \
         WHERE j.workspace_id = $1 AND j.runnable_path = $2",
    )
    .bind(W_ID)
    .bind(path)
    .fetch_all(&db)
    .await?;
    assert_eq!(queued, vec![(running, None)]);

    restart_perpetual_runs_on_new_version(&db, W_ID, path, "test-user").await;

    let hash: i64 = sqlx::query_scalar(
        "SELECT j.runnable_id FROM v2_job j JOIN v2_job_queue q USING (id) \
         WHERE j.workspace_id = $1 AND j.runnable_path = $2 AND q.canceled_by IS NULL",
    )
    .bind(W_ID)
    .bind(path)
    .fetch_one(&db)
    .await?;
    assert_eq!(hash, 802, "a deploy by that identity itself moves the run");
    Ok(())
}

#[sqlx::test(fixtures("base"))]
async fn a_run_stays_on_its_version_when_it_may_not_use_the_deployed_tag(
    db: Pool<Postgres>,
) -> anyhow::Result<()> {
    let path = "u/test-user/tagged";
    insert_version(&db, path, 301, 60.0, true).await?;
    // Runs as the fixture's user who is no superadmin, and no workspace tag allows this one.
    let running = start_run_as(&db, path, 301, "test-user-2", "test2@windmill.dev").await?;
    insert_tagged_version(&db, path, 302, 0.0, true, Some("restricted")).await?;

    restart_perpetual_runs_on_new_version(&db, W_ID, path, "test-user").await;

    let queued: Vec<(Uuid, Option<String>)> = sqlx::query_as(
        "SELECT q.id, q.canceled_reason FROM v2_job_queue q JOIN v2_job j USING (id) \
         WHERE j.workspace_id = $1 AND j.runnable_path = $2",
    )
    .bind(W_ID)
    .bind(path)
    .fetch_all(&db)
    .await?;
    assert_eq!(
        queued,
        vec![(running, None)],
        "a tag the run's identity may not use leaves it as it is"
    );
    Ok(())
}

/// A `$args[...]` tag names a worker group only once the run's arguments fill it in, so it is
/// checked the way a push checks one rather than as the literal the version carries.
#[sqlx::test(fixtures("base"))]
async fn a_deployed_dynamic_tag_is_checked_against_what_it_resolves_to(
    db: Pool<Postgres>,
) -> anyhow::Result<()> {
    use windmill_common::worker::{CustomTags, CUSTOM_TAGS_PER_WORKSPACE};

    let path = "u/test-user/dynamic-tag";
    insert_version(&db, path, 701, 60.0, true).await?;
    // Runs as the fixture's user who is no superadmin, so only an allowed tag moves it.
    let running = start_run_as(&db, path, 701, "test-user-2", "test2@windmill.dev").await?;
    sqlx::query("UPDATE v2_job SET args = '{\"region\": \"eu\"}'::jsonb WHERE id = $1")
        .bind(running)
        .execute(&db)
        .await?;
    insert_tagged_version(&db, path, 702, 0.0, true, Some("$args[region]")).await?;
    CUSTOM_TAGS_PER_WORKSPACE.store(std::sync::Arc::new(CustomTags::from(
        vec!["eu".to_string()],
    )));

    restart_perpetual_runs_on_new_version(&db, W_ID, path, "test-user").await;

    let replacement: Option<String> = sqlx::query_scalar(
        "SELECT j.tag FROM v2_job j JOIN v2_job_queue q USING (id) \
         WHERE j.workspace_id = $1 AND j.runnable_path = $2 AND j.id <> $3 \
         AND q.canceled_by IS NULL",
    )
    .bind(W_ID)
    .bind(path)
    .bind(running)
    .fetch_optional(&db)
    .await?;
    CUSTOM_TAGS_PER_WORKSPACE.store(std::sync::Arc::new(CustomTags::default()));
    assert_eq!(
        replacement.as_deref(),
        Some("eu"),
        "the run moves, on the tag its arguments resolve to"
    );
    Ok(())
}

#[sqlx::test(fixtures("base"))]
async fn a_deploy_that_stops_looping_leaves_the_runs_alone(
    db: Pool<Postgres>,
) -> anyhow::Result<()> {
    let path = "u/test-user/untouched";
    insert_version(&db, path, 201, 60.0, true).await?;
    let running = start_run(&db, path, 201).await?;
    insert_version(&db, path, 202, 0.0, false).await?;

    restart_perpetual_runs_on_new_version(&db, W_ID, path, "test-user").await;

    let queued: Vec<(Uuid, Option<String>)> = sqlx::query_as(
        "SELECT q.id, q.canceled_reason FROM v2_job_queue q JOIN v2_job j USING (id) \
         WHERE j.workspace_id = $1 AND j.runnable_path = $2",
    )
    .bind(W_ID)
    .bind(path)
    .fetch_all(&db)
    .await?;
    assert_eq!(
        queued,
        vec![(running, None)],
        "turning perpetual off leaves the run as it is"
    );
    Ok(())
}
