//! The worker count autoscaling decides from, driven through `apply_all_autoscaling` with a
//! dry-run integration against planted `worker_ping` rows.

#![cfg(all(feature = "enterprise", feature = "private"))]

use sqlx::{Pool, Postgres};
use windmill_autoscaling::apply_all_autoscaling;

async fn setup(db: &Pool<Postgres>) -> anyhow::Result<()> {
    sqlx::query(
        r#"UPDATE config SET config = config || '{"autoscaling": {"enabled": true, "min_workers": 2,
             "max_workers": 12, "integration": {"type": "dryrun"}}}'::jsonb
           WHERE name = 'worker__default'"#,
    )
    .execute(db)
    .await?;
    Ok(())
}

async fn plant_workers(db: &Pool<Postgres>, n: i32, draining: bool) -> anyhow::Result<()> {
    sqlx::query(
        "INSERT INTO worker_ping (worker, worker_instance, worker_group, started_at, draining)
         SELECT 'wk-' || $2::text || '-' || i, 'pod-' || $2::text || '-' || i, 'default',
                now() - interval '1 hour', $2
         FROM generate_series(1, $1) AS i",
    )
    .bind(n)
    .bind(draining)
    .execute(db)
    .await?;
    Ok(())
}

/// `apply_all_autoscaling` runs only for the holder of a 15s lock, so each tick backdates it.
async fn tick(db: &Pool<Postgres>) -> anyhow::Result<()> {
    sqlx::query(
        "INSERT INTO concurrency_locks (id, last_locked_at) VALUES ('autoscaling', now() - interval '1 hour')
         ON CONFLICT (id) DO UPDATE SET last_locked_at = EXCLUDED.last_locked_at",
    )
    .execute(db)
    .await?;
    apply_all_autoscaling(db).await
}

async fn events(db: &Pool<Postgres>) -> anyhow::Result<Vec<(i32, String)>> {
    Ok(sqlx::query_as(
        "SELECT desired_workers, reason FROM autoscaling_event WHERE worker_group = 'default' ORDER BY id",
    )
    .fetch_all(db)
    .await?)
}

#[sqlx::test(migrations = "./migrations")]
async fn draining_workers_are_not_counted(db: Pool<Postgres>) -> anyhow::Result<()> {
    setup(&db).await?;
    plant_workers(&db, 12, false).await?;
    plant_workers(&db, 2, true).await?;

    tick(&db).await?;

    assert_eq!(events(&db).await?, vec![]);
    Ok(())
}

#[sqlx::test(migrations = "./migrations")]
async fn above_max_applies_max_once_per_cooldown(db: Pool<Postgres>) -> anyhow::Result<()> {
    setup(&db).await?;
    plant_workers(&db, 14, false).await?;

    tick(&db).await?;
    tick(&db).await?;

    let events = events(&db).await?;
    assert_eq!(events.len(), 1, "{events:?}");
    assert_eq!(events[0].0, 12);

    sqlx::query("UPDATE autoscaling_event SET applied_at = applied_at - interval '10 minutes'")
        .execute(&db)
        .await?;
    tick(&db).await?;
    assert_eq!(self::events(&db).await?.len(), 2);
    Ok(())
}
