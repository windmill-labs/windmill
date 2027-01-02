//! v2_job no longer cascades to its sparse side tables `dispatch_event`,
//! `flow_conversation_message`, and `zombie_job_counter` — their `ON DELETE CASCADE`
//! foreign keys were dropped (migration `drop_v2_job_side_table_cascades`) to keep bulk
//! retention deletes cheap. Every path that deletes a v2_job must therefore clean those
//! tables explicitly. These tests assert no orphan side rows survive the deletion paths:
//! direct job deletion (`delete_jobs`), schedule clearing, and workspace deletion — plus a
//! regression test that the `/jobs/delete` purge endpoint stays workspace-scoped (a workspace
//! admin must not be able to delete another workspace's side rows by passing foreign job ids).
//!
//! Uses runtime `sqlx::query` (not the compile-time macros) so no offline query cache is
//! needed, matching delete_after_secs.rs.

use sqlx::{Pool, Postgres};
use uuid::Uuid;
use windmill_test_utils::*;

const WS: &str = "test-workspace";

/// Insert one row in each side table that used to cascade from `job_id`, in workspace `ws`.
async fn seed_side_rows(db: &Pool<Postgres>, ws: &str, job_id: Uuid) -> anyhow::Result<()> {
    sqlx::query(
        "INSERT INTO dispatch_event
            (workspace_id, producer_job_id, subscriber_path, asset_kind, asset_path, outcome)
         VALUES ($1, $2, 'f/sub', 'resource', 'f/res', 'dispatched')",
    )
    .bind(ws)
    .bind(job_id)
    .execute(db)
    .await?;

    let conv_id = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO flow_conversation (id, workspace_id, flow_path, created_by)
         VALUES ($1, $2, 'f/flow', 'test-user')",
    )
    .bind(conv_id)
    .bind(ws)
    .execute(db)
    .await?;
    // created_seq is an identity column; supplying a value is rejected.
    sqlx::query(
        "INSERT INTO flow_conversation_message (conversation_id, message_type, content, job_id)
         VALUES ($1, 'assistant', 'hi', $2)",
    )
    .bind(conv_id)
    .bind(job_id)
    .execute(db)
    .await?;

    sqlx::query("INSERT INTO zombie_job_counter (job_id, counter) VALUES ($1, 1)")
        .bind(job_id)
        .execute(db)
        .await?;
    Ok(())
}

async fn count(db: &Pool<Postgres>, sql: &str, job_id: Uuid) -> anyhow::Result<i64> {
    Ok(sqlx::query_scalar::<_, i64>(sql)
        .bind(job_id)
        .fetch_one(db)
        .await?)
}

/// (dispatch_event, flow_conversation_message, zombie_job_counter, v2_job) row counts for `job_id`.
async fn counts(db: &Pool<Postgres>, job_id: Uuid) -> anyhow::Result<(i64, i64, i64, i64)> {
    Ok((
        count(
            db,
            "SELECT count(*) FROM dispatch_event WHERE producer_job_id = $1",
            job_id,
        )
        .await?,
        count(
            db,
            "SELECT count(*) FROM flow_conversation_message WHERE job_id = $1",
            job_id,
        )
        .await?,
        count(
            db,
            "SELECT count(*) FROM zombie_job_counter WHERE job_id = $1",
            job_id,
        )
        .await?,
        count(db, "SELECT count(*) FROM v2_job WHERE id = $1", job_id).await?,
    ))
}

async fn insert_job(db: &Pool<Postgres>, ws: &str, job_id: Uuid) -> anyhow::Result<()> {
    sqlx::query("INSERT INTO v2_job (id, workspace_id, kind) VALUES ($1, $2, 'script')")
        .bind(job_id)
        .bind(ws)
        .execute(db)
        .await?;
    Ok(())
}

#[sqlx::test(fixtures("base"))]
async fn test_delete_jobs_removes_side_rows(db: Pool<Postgres>) -> anyhow::Result<()> {
    initialize_tracing().await;

    let job_id = Uuid::new_v4();
    insert_job(&db, WS, job_id).await?;
    seed_side_rows(&db, WS, job_id).await?;
    assert_eq!(
        counts(&db, job_id).await?,
        (1, 1, 1, 1),
        "seed should create one row per table"
    );

    let mut conn = db.acquire().await?;
    windmill_common::jobs::delete_jobs(&mut conn, &[job_id]).await?;
    drop(conn);

    let (de, fcm, zombie, job) = counts(&db, job_id).await?;
    assert_eq!(
        (de, fcm, zombie, job),
        (0, 0, 0, 0),
        "delete_jobs left orphans: dispatch_event={de} flow_conversation_message={fcm} zombie_job_counter={zombie} v2_job={job}"
    );
    Ok(())
}

/// (conversation rows, agent-memory rows) for one conversation.
async fn conversation_and_memory_counts(
    db: &Pool<Postgres>,
    conversation_id: Uuid,
) -> anyhow::Result<(i64, i64)> {
    Ok((
        count(
            db,
            "SELECT count(*) FROM flow_conversation WHERE id = $1",
            conversation_id,
        )
        .await?,
        count(
            db,
            "SELECT count(*) FROM ai_agent_memory WHERE conversation_id = $1",
            conversation_id,
        )
        .await?,
    ))
}

/// A conversation outlives the jobs behind its messages until the last one goes: only then
/// are the row and the agent's memory for it left with nothing, and only then are they
/// deleted. Both halves matter — the surviving half is what a single data-modifying CTE
/// would break, since its emptiness check would read the snapshot from before the delete.
#[sqlx::test(fixtures("base"))]
async fn test_delete_jobs_removes_a_conversation_once_its_last_message_goes(
    db: Pool<Postgres>,
) -> anyhow::Result<()> {
    initialize_tracing().await;

    let first_job = Uuid::new_v4();
    let second_job = Uuid::new_v4();
    insert_job(&db, WS, first_job).await?;
    insert_job(&db, WS, second_job).await?;

    let conv_id = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO flow_conversation (id, workspace_id, flow_path, created_by)
         VALUES ($1, $2, 'f/flow', 'test-user')",
    )
    .bind(conv_id)
    .bind(WS)
    .execute(&db)
    .await?;
    for job_id in [first_job, second_job] {
        sqlx::query(
            "INSERT INTO flow_conversation_message (conversation_id, message_type, content, job_id)
             VALUES ($1, 'assistant', 'hi', $2)",
        )
        .bind(conv_id)
        .bind(job_id)
        .execute(&db)
        .await?;
    }
    sqlx::query(
        "INSERT INTO ai_agent_memory (workspace_id, conversation_id, step_id, messages)
         VALUES ($1, $2, 'a', '[]'::jsonb)",
    )
    .bind(WS)
    .bind(conv_id)
    .execute(&db)
    .await?;

    let mut conn = db.acquire().await?;
    windmill_common::jobs::delete_jobs(&mut conn, &[first_job]).await?;
    drop(conn);
    assert_eq!(
        conversation_and_memory_counts(&db, conv_id).await?,
        (1, 1),
        "a conversation with a message left must survive, memory included"
    );

    let mut conn = db.acquire().await?;
    windmill_common::jobs::delete_jobs(&mut conn, &[second_job]).await?;
    drop(conn);
    assert_eq!(
        conversation_and_memory_counts(&db, conv_id).await?,
        (0, 0),
        "the last message going should take the conversation and its memory"
    );
    Ok(())
}

/// The agent step completes, and so expires, before the flow run that holds the question: its
/// job going must leave the answer in place, and the run going must take the whole turn.
#[sqlx::test(fixtures("base"))]
async fn test_delete_jobs_removes_a_turn_with_its_flow_run(
    db: Pool<Postgres>,
) -> anyhow::Result<()> {
    initialize_tracing().await;

    let flow_job = Uuid::new_v4();
    let step_job = Uuid::new_v4();
    insert_job(&db, WS, flow_job).await?;
    insert_job(&db, WS, step_job).await?;

    let conv_id = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO flow_conversation (id, workspace_id, flow_path, created_by)
         VALUES ($1, $2, 'f/flow', 'test-user')",
    )
    .bind(conv_id)
    .bind(WS)
    .execute(&db)
    .await?;
    let mut tx = db.begin().await?;
    for (job_id, message_type) in [
        (
            flow_job,
            windmill_common::flow_conversations::MessageType::User,
        ),
        (
            step_job,
            windmill_common::flow_conversations::MessageType::Assistant,
        ),
    ] {
        windmill_common::flow_conversations::add_message_to_conversation_tx(
            &mut tx,
            conv_id,
            Some(job_id),
            flow_job,
            "hi",
            message_type,
            None,
            true,
            None,
        )
        .await?;
    }
    tx.commit().await?;

    let messages = "SELECT count(*) FROM flow_conversation_message WHERE conversation_id = $1";
    let mut conn = db.acquire().await?;
    windmill_common::jobs::delete_jobs(&mut conn, &[step_job]).await?;
    drop(conn);
    assert_eq!(
        count(&db, messages, conv_id).await?,
        2,
        "the step's job going must keep the turn"
    );

    let mut conn = db.acquire().await?;
    windmill_common::jobs::delete_jobs(&mut conn, &[flow_job]).await?;
    drop(conn);
    assert_eq!(
        count(&db, messages, conv_id).await?,
        0,
        "the run going must take the turn"
    );
    Ok(())
}

/// Turns that start while retention is collecting their conversation must land, not fail:
/// the conversation lookup locks the row, so each turn waits for the collector's commit,
/// finds the conversation gone, and creates it again — the first insert wins and the other
/// reads its row. Without the lock a turn's message insert is what waits, on the parent
/// row's key lock, and fails its FK check afterwards.
#[sqlx::test(fixtures("base"))]
async fn test_new_turns_wait_for_conversation_cleanup_and_recreate(
    db: Pool<Postgres>,
) -> anyhow::Result<()> {
    initialize_tracing().await;

    let old_job = Uuid::new_v4();
    let new_jobs = [Uuid::new_v4(), Uuid::new_v4()];
    insert_job(&db, WS, old_job).await?;
    for job in new_jobs {
        insert_job(&db, WS, job).await?;
    }

    let conv_id = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO flow_conversation (id, workspace_id, flow_path, created_by)
         VALUES ($1, $2, 'f/flow', 'test-user')",
    )
    .bind(conv_id)
    .bind(WS)
    .execute(&db)
    .await?;
    sqlx::query(
        "INSERT INTO flow_conversation_message (conversation_id, message_type, content, job_id)
         VALUES ($1, 'user', 'hi', $2)",
    )
    .bind(conv_id)
    .bind(old_job)
    .execute(&db)
    .await?;

    // The collector holds the conversation row locked and deleted, uncommitted.
    let mut cleanup = db.begin().await?;
    windmill_common::jobs::delete_jobs(&mut *cleanup, &[old_job]).await?;

    let turns: Vec<_> = new_jobs
        .into_iter()
        .map(|new_job| {
            let db = db.clone();
            tokio::spawn(async move {
                let mut tx = db.begin().await?;
                windmill_common::flow_conversations::get_or_create_conversation_with_id(
                    &mut tx,
                    WS,
                    "f/flow",
                    "test-user",
                    false,
                    "hi again",
                    conv_id,
                    false,
                )
                .await?;
                windmill_common::flow_conversations::add_message_to_conversation_tx(
                    &mut tx,
                    conv_id,
                    Some(new_job),
                    new_job,
                    "hi again",
                    windmill_common::flow_conversations::MessageType::User,
                    None,
                    true,
                    None,
                )
                .await?;
                tx.commit().await?;
                anyhow::Ok(())
            })
        })
        .collect();
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    cleanup.commit().await?;
    for turn in turns {
        turn.await??;
    }

    assert_eq!(
        conversation_and_memory_counts(&db, conv_id).await?.0,
        1,
        "the turns must have created the conversation again, once"
    );
    assert_eq!(
        count(
            &db,
            "SELECT count(*) FROM flow_conversation_message WHERE conversation_id = $1",
            conv_id,
        )
        .await?,
        2,
        "both turns' messages should be there"
    );
    Ok(())
}

#[sqlx::test(fixtures("base"))]
async fn test_clear_schedule_removes_side_rows(db: Pool<Postgres>) -> anyhow::Result<()> {
    initialize_tracing().await;

    // clear_schedule deletes queued, non-running jobs whose v2_job is a schedule trigger.
    let job_id = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO v2_job (id, workspace_id, kind, trigger_kind, trigger)
         VALUES ($1, $2, 'script', 'schedule', 'f/sched')",
    )
    .bind(job_id)
    .bind(WS)
    .execute(&db)
    .await?;
    sqlx::query(
        "INSERT INTO v2_job_queue (id, workspace_id, scheduled_for, running)
         VALUES ($1, $2, now(), false)",
    )
    .bind(job_id)
    .bind(WS)
    .execute(&db)
    .await?;
    seed_side_rows(&db, WS, job_id).await?;

    let mut tx = db.begin().await?;
    windmill_queue::schedule::clear_schedule(&mut tx, "f/sched", WS).await?;
    tx.commit().await?;

    let (de, fcm, zombie, job) = counts(&db, job_id).await?;
    assert_eq!(
        (de, fcm, zombie, job),
        (0, 0, 0, 0),
        "clear_schedule left orphans: dispatch_event={de} flow_conversation_message={fcm} zombie_job_counter={zombie} v2_job={job}"
    );
    Ok(())
}

#[sqlx::test(fixtures("base"))]
async fn test_workspace_delete_removes_side_rows(db: Pool<Postgres>) -> anyhow::Result<()> {
    initialize_tracing().await;

    let job_id = Uuid::new_v4();
    insert_job(&db, WS, job_id).await?;
    seed_side_rows(&db, WS, job_id).await?;

    // SECRET_TOKEN is the base fixture's instance-superadmin token for test@windmill.dev.
    let server = ApiServer::start(db.clone()).await?;
    let port = server.addr.port();
    let resp = reqwest::Client::new()
        .delete(format!(
            "http://localhost:{port}/api/workspaces/delete/{WS}"
        ))
        .header("Authorization", "Bearer SECRET_TOKEN")
        .send()
        .await?;
    let status = resp.status();
    assert!(
        status.is_success(),
        "delete workspace failed: {status} {}",
        resp.text().await?
    );

    let (de, fcm, zombie, job) = counts(&db, job_id).await?;
    assert_eq!(
        (de, fcm, zombie, job),
        (0, 0, 0, 0),
        "workspace deletion left orphans: dispatch_event={de} flow_conversation_message={fcm} zombie_job_counter={zombie} v2_job={job}"
    );
    Ok(())
}

/// The purge endpoint carries its own copy of the emptied-conversation rule, so it gets the
/// same guard: the conversation and its memory go with the last message, and not before.
#[sqlx::test(fixtures("base"))]
async fn test_jobs_export_delete_removes_a_conversation_once_its_last_message_goes(
    db: Pool<Postgres>,
) -> anyhow::Result<()> {
    initialize_tracing().await;

    let first_job = Uuid::new_v4();
    let second_job = Uuid::new_v4();
    insert_job(&db, WS, first_job).await?;
    insert_job(&db, WS, second_job).await?;

    let conv_id = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO flow_conversation (id, workspace_id, flow_path, created_by)
         VALUES ($1, $2, 'f/flow', 'test-user')",
    )
    .bind(conv_id)
    .bind(WS)
    .execute(&db)
    .await?;
    for job_id in [first_job, second_job] {
        sqlx::query(
            "INSERT INTO flow_conversation_message (conversation_id, message_type, content, job_id)
             VALUES ($1, 'assistant', 'hi', $2)",
        )
        .bind(conv_id)
        .bind(job_id)
        .execute(&db)
        .await?;
    }
    sqlx::query(
        "INSERT INTO ai_agent_memory (workspace_id, conversation_id, step_id, messages)
         VALUES ($1, $2, 'a', '[]'::jsonb)",
    )
    .bind(WS)
    .bind(conv_id)
    .execute(&db)
    .await?;

    let server = ApiServer::start(db.clone()).await?;
    let port = server.addr.port();
    let purge = |job_id: Uuid| async move {
        reqwest::Client::new()
            .post(format!("http://localhost:{port}/api/w/{WS}/jobs/delete"))
            .header("Authorization", "Bearer SECRET_TOKEN")
            .json(&[job_id])
            .send()
            .await
    };

    assert!(purge(first_job).await?.status().is_success());
    assert_eq!(
        conversation_and_memory_counts(&db, conv_id).await?,
        (1, 1),
        "a conversation with a message left must survive the purge endpoint too"
    );

    assert!(purge(second_job).await?.status().is_success());
    assert_eq!(
        conversation_and_memory_counts(&db, conv_id).await?,
        (0, 0),
        "the last message going should take the conversation and its memory"
    );
    Ok(())
}

/// The `/jobs/delete` purge endpoint must scope every side-table delete to the path
/// workspace. A `test-workspace` admin passing a job id from another workspace must not be
/// able to delete that workspace's job or side rows (the side tables no longer cascade, so
/// the scoping has to live in each explicit delete).
#[sqlx::test(fixtures("base"))]
async fn test_jobs_export_delete_is_workspace_scoped(db: Pool<Postgres>) -> anyhow::Result<()> {
    initialize_tracing().await;

    // A job with side rows living in a *different* workspace.
    sqlx::query(
        "INSERT INTO workspace (id, name, owner) VALUES ('ws-other', 'ws-other', 'test-user')",
    )
    .execute(&db)
    .await?;
    let other_job = Uuid::new_v4();
    insert_job(&db, "ws-other", other_job).await?;
    seed_side_rows(&db, "ws-other", other_job).await?;
    // A queued flow's per-job tables, which carry no workspace_id of their own.
    for sql in [
        "INSERT INTO v2_job_queue (id, workspace_id, scheduled_for) VALUES ($1, 'ws-other', now())",
        "INSERT INTO v2_job_runtime (id) VALUES ($1)",
        "INSERT INTO v2_job_status (id) VALUES ($1)",
        "INSERT INTO resume_job (id, job, flow) VALUES (gen_random_uuid(), $1, $1)",
        "INSERT INTO concurrency_key (key, job_id) VALUES ('k', $1)",
    ] {
        sqlx::query(sql).bind(other_job).execute(&db).await?;
    }

    // A test-workspace admin calls the purge endpoint with the FOREIGN job id.
    let server = ApiServer::start(db.clone()).await?;
    let port = server.addr.port();
    let resp = reqwest::Client::new()
        .post(format!("http://localhost:{port}/api/w/{WS}/jobs/delete"))
        .header("Authorization", "Bearer SECRET_TOKEN")
        .json(&[other_job])
        .send()
        .await?;
    assert!(
        resp.status().is_success(),
        "purge request failed: {} {}",
        resp.status(),
        resp.text().await?
    );

    // The other workspace's job and all its side rows must survive untouched.
    let (de, fcm, zombie, job) = counts(&db, other_job).await?;
    assert_eq!(
        (de, fcm, zombie, job),
        (1, 1, 1, 1),
        "jobs_export purge crossed workspaces: dispatch_event={de} flow_conversation_message={fcm} zombie_job_counter={zombie} v2_job={job}"
    );
    for table_col in [
        "v2_job_queue WHERE id",
        "v2_job_runtime WHERE id",
        "v2_job_status WHERE id",
        "resume_job WHERE job",
        "concurrency_key WHERE job_id",
    ] {
        let n = count(
            &db,
            &format!("SELECT count(*) FROM {table_col} = $1"),
            other_job,
        )
        .await?;
        assert_eq!(n, 1, "jobs_export purge crossed workspaces: {table_col}");
    }
    Ok(())
}

/// A large workspace takes longer to delete than a proxy keeps the request open: the deletion
/// must not be rolled back with it.
#[sqlx::test(fixtures("base"))]
async fn test_delete_workspace_outlives_its_request(db: Pool<Postgres>) -> anyhow::Result<()> {
    initialize_tracing().await;
    let server = ApiServer::start(db.clone()).await?;
    let delete = || {
        reqwest::Client::new()
            .delete(format!(
                "http://localhost:{}/api/workspaces/delete/{WS}",
                server.addr.port()
            ))
            .bearer_auth("SECRET_TOKEN")
    };
    let exists = || {
        sqlx::query_scalar::<_, bool>("SELECT EXISTS (SELECT 1 FROM workspace WHERE id = $1)")
            .bind(WS)
            .fetch_one(&db)
    };

    let mut blocker = db.begin().await?;
    sqlx::query("SELECT 1 FROM usr WHERE workspace_id = $1 FOR UPDATE")
        .bind(WS)
        .execute(&mut *blocker)
        .await?;
    let gave_up = delete()
        .timeout(std::time::Duration::from_secs(2))
        .send()
        .await;
    assert!(gave_up.is_err_and(|e| e.is_timeout()));
    assert!(exists().await?, "the deletion waits on the blocker");
    blocker.rollback().await?;

    for _ in 0..100 {
        if !exists().await? {
            let again = delete().send().await?;
            assert_eq!(again.status().as_u16(), 404, "nothing left to delete");
            return Ok(());
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    panic!("the deletion was dropped with its request");
}
