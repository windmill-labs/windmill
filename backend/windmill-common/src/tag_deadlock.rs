//! Same-tag wait deadlocks: every live worker serving a tag is executing a job that waits on a
//! job queued on that same tag, so none of those can start until a waiting job gives up.
//!
//! A parent that merely queued a child and carries on (fire-and-forget), or that reads its
//! child's status between other work, looks the same from the queue, and its worker frees up
//! once it finishes. So a holder counts only while it is provably blocked on that very child:
//! the SDK wait helpers say so on each poll (`wait_for_child`), as does a sync `run_wait_result`,
//! and each such check marks the parent's queue row with the child (`extras.waiting_on`). A tag
//! is deadlocked only when every holder is freshly marked as waiting on a job stuck on it, or on
//! another deadlocked tag: workers serving several tags can block each other across them. A
//! parent waiting on a job of a tag some worker can still take is not one.
//!
//! A flow holds no worker while its steps run, so a job waiting on a flow is blocked on the
//! flow's step that cannot start: the mark then also names that step (`waiting_on.stuck`), and
//! the step's tag is the one deadlocked.
//!
//! Everything here reads the queue across workspaces and writes instance-level alerts: it is
//! for the server's own maintenance and wait paths, never a workspace-facing query.

use std::{
    collections::{BTreeSet, HashMap},
    sync::Mutex,
    time::{Duration, Instant},
};

use uuid::Uuid;

use crate::{error, DB};

lazy_static::lazy_static! {
    /// How long a child must have been startable without starting before its tag can be called
    /// deadlocked. It absorbs a worker that is between jobs or a parent that is about to finish.
    pub static ref TAG_DEADLOCK_GRACE_SECS: i64 = std::env::var("TAG_DEADLOCK_GRACE_SECS")
        .ok()
        .and_then(|x| x.parse().ok())
        .unwrap_or(60);

    /// The deadlocks read when a job stuck on each tag was last checked.
    static ref CACHE: Mutex<HashMap<String, (Instant, Vec<TagDeadlock>)>> =
        Mutex::new(HashMap::new());

    /// Held while a deadlock is confirmed. Every waiter of a deadlocked tag gets there at once:
    /// they queue here rather than on the advisory lock, where each would hold a connection.
    static ref CONFIRMING: tokio::sync::Mutex<()> = tokio::sync::Mutex::new(());

    /// The job each waited-on job is held up by ([`stuck_job`]). Reaching a flow's stuck step
    /// walks the flow's children, which a waiter would otherwise repeat on every poll.
    static ref STUCK_CACHE: Mutex<HashMap<Uuid, (Instant, Option<(Uuid, String)>)>> =
        Mutex::new(HashMap::new());
}

/// How deep [`stuck_job`] follows flows nested in flows.
const MAX_FLOW_DEPTH: i32 = 8;

const CACHE_TTL: Duration = Duration::from_secs(5);
/// How long a parent's last wait check on its stuck child counts as it still waiting. Checks
/// mark at most every 5s, so this spans several of them.
const WAITING_MARK_TTL_SECS: f64 = 30.0;

#[derive(Debug, Clone)]
pub struct TagDeadlock {
    pub tag: String,
    /// Live workers serving the tag, all of them held by a blocked parent.
    pub workers: i64,
    /// The jobs holding those workers.
    pub parents: Vec<Uuid>,
}

/// Every tag whose live workers are all held by a running job freshly marked as waiting on a job
/// that has been queued on a deadlocked tag for longer than the grace period (see the module
/// doc). That job is reached through the mark rather than by walking the parent's children,
/// which on a backlog costs a lookup per queued child.
///
/// Instance-wide and unauthorized: the parents it returns belong to any workspace, so they may
/// reach superadmin alerts but not a workspace caller.
///
/// A worker's job is read from `v2_job_queue` (`running`, `worker`), not from
/// `worker_ping.current_job_id`, which keeps naming the last job after the worker went idle.
/// Flow jobs are excluded because they hold no worker while their steps run, and so are
/// parked jobs (a suspended workflow-as-code parent keeps `running` but released its slot).
/// Native-mode workers run several jobs at once, so a tag one of them serves is never reported.
pub async fn deadlocked_tags(db: impl sqlx::PgExecutor<'_>) -> error::Result<Vec<TagDeadlock>> {
    let rows = sqlx::query!(
        r#"
        WITH blocked AS (
            SELECT DISTINCT r.worker, c.tag, r.id AS parent
            FROM v2_job_queue r
                JOIN v2_job rj ON rj.id = r.id
                JOIN v2_job_queue c ON c.id = COALESCE(r.extras->'waiting_on'->>'stuck',
                                                       r.extras->'waiting_on'->>'child')::uuid
            WHERE r.running AND r.worker IS NOT NULL AND r.suspend = 0 AND r.started_at IS NOT NULL
                AND (r.extras->'waiting_on'->>'at')::timestamptz
                    > now() - make_interval(secs => $2)
                AND rj.kind NOT IN ('flow', 'flowpreview', 'singlestepflow', 'flownode',
                                    'unassigned_flow', 'unassigned_singlestepflow')
                AND NOT c.running AND c.suspend = 0
                AND c.scheduled_for <= now() - make_interval(secs => $1::bigint::double precision)
        )
        SELECT p.worker AS "worker!", p.custom_tags AS "tags!", p.native_mode AS "native_mode!",
            b.parent AS "parent?", b.tag AS "stuck_on?"
        FROM worker_ping p LEFT JOIN blocked b ON b.worker = p.worker
        WHERE p.ping_at > now() - interval '60 seconds' AND p.draining IS NOT TRUE
            AND p.custom_tags && (SELECT array_agg(tag::text) FROM blocked)
        "#,
        *TAG_DEADLOCK_GRACE_SECS,
        WAITING_MARK_TTL_SECS,
    )
    .fetch_all(db)
    .await?;

    let mut workers: HashMap<String, LiveWorker> = HashMap::new();
    for r in rows {
        let w = workers.entry(r.worker).or_insert_with(|| LiveWorker {
            tags: r.tags,
            native_mode: r.native_mode,
            blocked: vec![],
        });
        w.blocked.extend(r.parent.zip(r.stuck_on));
    }
    Ok(find_deadlocks(workers.into_values().collect()))
}

struct LiveWorker {
    tags: Vec<String>,
    native_mode: bool,
    /// The waiting jobs it runs, each with the tag of the job holding it up.
    blocked: Vec<(Uuid, String)>,
}

impl LiveWorker {
    /// The job holding this worker until one of `tags` moves.
    fn held_by(&self, tags: &BTreeSet<String>) -> Option<Uuid> {
        if self.native_mode {
            return None;
        }
        self.blocked
            .iter()
            .find(|(_, stuck_on)| tags.contains(stuck_on))
            .map(|(parent, _)| *parent)
    }
}

/// Starts from every tag a waiting job is stuck on and drops those a worker can still take a job
/// of, until none is left to drop: a worker waiting on a dropped tag frees up in turn.
/// `workers` must hold every live worker serving any tag a job is stuck on.
fn find_deadlocks(workers: Vec<LiveWorker>) -> Vec<TagDeadlock> {
    let served: BTreeSet<&String> = workers.iter().flat_map(|w| &w.tags).collect();
    let mut stuck: BTreeSet<String> = workers
        .iter()
        .flat_map(|w| w.blocked.iter().map(|(_, tag)| tag))
        .filter(|tag| served.contains(tag))
        .cloned()
        .collect();
    loop {
        let before = stuck.len();
        for w in &workers {
            if w.held_by(&stuck).is_none() {
                stuck.retain(|tag| !w.tags.contains(tag));
            }
        }
        if stuck.len() == before {
            break;
        }
    }
    stuck
        .iter()
        .map(|tag| {
            let parents: Vec<Uuid> = workers
                .iter()
                .filter(|w| w.tags.contains(tag))
                .filter_map(|w| w.held_by(&stuck))
                .collect();
            TagDeadlock { tag: tag.clone(), workers: parents.len() as i64, parents }
        })
        .collect()
}

/// The job a wait on `child` is held up by, with its tag: `child` itself while it has not
/// started past the grace period, or, while `child` is a running flow, the earliest of its steps
/// (in nested flows included) that has not. A flow holds no worker, so it waits on that step.
/// Only that one: a deadlock on the tag of a later step shows once the earlier one has started.
async fn stuck_job(db: &DB, child: Uuid) -> error::Result<Option<(Uuid, String)>> {
    let cached = STUCK_CACHE
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(&child)
        .filter(|(at, _)| at.elapsed() < CACHE_TTL)
        .map(|(_, s)| s.clone());
    if let Some(stuck) = cached {
        return Ok(stuck);
    }
    let stuck = sqlx::query!(
        r#"WITH RECURSIVE tree AS (
            SELECT j.id, j.kind, q.running, q.suspend, q.scheduled_for, q.tag, 0 AS depth
            FROM v2_job j JOIN v2_job_queue q ON q.id = j.id
            WHERE j.id = $1
            UNION ALL
            SELECT c.id, c.kind, cq.running, cq.suspend, cq.scheduled_for, cq.tag, t.depth + 1
            FROM tree t
                JOIN v2_job c ON c.parent_job = t.id
                JOIN v2_job_queue cq ON cq.id = c.id
            WHERE t.running AND t.depth < $3
                -- a younger flow has no step past the grace period
                AND t.scheduled_for <= now() - make_interval(secs => $2::bigint::double precision)
                AND t.kind IN ('flow', 'flowpreview', 'singlestepflow', 'flownode',
                               'unassigned_flow', 'unassigned_singlestepflow')
        )
        SELECT id AS "id!", tag AS "tag!" FROM tree
        WHERE NOT running AND suspend = 0
            AND scheduled_for <= now() - make_interval(secs => $2::bigint::double precision)
        ORDER BY depth, scheduled_for
        LIMIT 1"#,
        child,
        *TAG_DEADLOCK_GRACE_SECS,
        MAX_FLOW_DEPTH,
    )
    .fetch_optional(db)
    .await?
    .map(|r| (r.id, r.tag));
    let mut cache = STUCK_CACHE.lock().unwrap_or_else(|e| e.into_inner());
    cache.retain(|_, (at, _)| at.elapsed() < CACHE_TTL);
    cache.insert(child, (Instant::now(), stuck.clone()));
    Ok(stuck)
}

/// Whether a wait on `child` has been held up past the grace period by a job that cannot start:
/// until then [`fail_fast_waiting_parent`] does nothing.
pub async fn is_held_up(db: &DB, child: Uuid) -> error::Result<bool> {
    Ok(stuck_job(db, child).await?.is_some())
}

/// The deadlock that the parent waiting on `child` is part of, if any: `child` is held up by a
/// job that has not started past the grace period ([`stuck_job`]), and every worker of that job's
/// tag is held in the same way ([`deadlocked_tags`]), the parent's among them.
///
/// `waiter` is the job known to be waiting, the authenticated caller's own; it need not have
/// queued `child` (a flow preview records no parent) but must be in its workspace. `None` takes
/// `child`'s own `parent_job`. That job is marked as waiting on `child`, which is what lets the
/// other holders' checks count it.
async fn deadlock_for_waiting_parent(
    db: &DB,
    child: Uuid,
    waiter: Option<Uuid>,
) -> error::Result<Option<(TagDeadlock, Uuid, String)>> {
    let Some((stuck, tag)) = stuck_job(db, child).await? else {
        return Ok(None);
    };
    let parent = sqlx::query_scalar!(
        r#"SELECT p.id FROM v2_job c
            JOIN v2_job p ON p.id = COALESCE($2, c.parent_job) AND p.workspace_id = c.workspace_id
        WHERE c.id = $1"#,
        child,
        waiter,
    )
    .fetch_optional(db)
    .await?;
    let Some(parent) = parent else {
        return Ok(None);
    };
    sqlx::query!(
        r#"UPDATE v2_job_queue
        SET extras = jsonb_set(COALESCE(extras, '{}'::jsonb), '{waiting_on}',
            jsonb_build_object('child', $2::uuid, 'stuck', $3::uuid, 'at', now()))
        WHERE id = $1 AND running
            AND (extras->'waiting_on'->>'child' IS DISTINCT FROM $2::uuid::text
                OR extras->'waiting_on'->>'stuck' IS DISTINCT FROM $3::uuid::text
                OR (extras->'waiting_on'->>'at')::timestamptz < now() - interval '5 seconds')"#,
        parent,
        child,
        stuck,
    )
    .execute(db)
    .await?;

    let deadlocks = match cached_deadlocks(&tag) {
        Some(d) => d,
        None => {
            let d = deadlocked_tags(db).await?;
            cache_deadlocks([&tag], &d);
            d
        }
    };
    Ok(holding(deadlocks, parent, &tag).map(|d| (d, parent, tag)))
}

fn cached_deadlocks(tag: &str) -> Option<Vec<TagDeadlock>> {
    CACHE
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(tag)
        .filter(|(at, _)| at.elapsed() < CACHE_TTL)
        .map(|(_, d)| d.clone())
}

fn cache_deadlocks<'a>(tags: impl IntoIterator<Item = &'a String>, deadlocks: &[TagDeadlock]) {
    let mut cache = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    cache.retain(|_, (at, _)| at.elapsed() < CACHE_TTL);
    for tag in tags {
        cache.insert(tag.clone(), (Instant::now(), deadlocks.to_vec()));
    }
}

/// The deadlock `parent` holds a worker of, that of the tag it waits on first.
fn holding(deadlocks: Vec<TagDeadlock>, parent: Uuid, tag: &str) -> Option<TagDeadlock> {
    deadlocks
        .into_iter()
        .filter(|d| d.parents.contains(&parent))
        .max_by_key(|d| d.tag == tag)
}

/// The error to fail a parent's wait on `child` with when it is part of a same-tag deadlock
/// (see [`deadlock_for_waiting_parent`]), after raising the tag's alert.
///
/// One failed parent is enough to start draining: its worker takes a stuck job, that job's
/// waiter completes, and so on. So failing it also clears its waiting mark: until it exits it
/// still holds its worker, and every other parent of the tag would otherwise be failed in that
/// window too. Under an advisory lock the deadlock is read again rather than from the
/// cache, so a check that follows one failure sees that parent no longer waiting.
///
/// `waiter` must be the authenticated caller's own job, or `None` only when the caller created
/// `child` in this request: the check marks that parent as waiting and fails its wait. The caller
/// must be allowed to read `child`, whose tag the error names.
pub async fn fail_fast_waiting_parent(
    db: &DB,
    child: Uuid,
    waiter: Option<Uuid>,
) -> error::Result<Option<error::Error>> {
    let Some((_, parent, tag)) = deadlock_for_waiting_parent(db, child, waiter).await? else {
        return Ok(None);
    };
    let confirming = CONFIRMING.lock().await;
    // The check that held it before this one may have found or left no deadlock.
    if cached_deadlocks(&tag).is_some_and(|d| holding(d, parent, &tag).is_none()) {
        return Ok(None);
    }
    let mut tx = db.begin().await?;
    // One lock for all tags, as one deadlock can span several.
    sqlx::query!("SELECT pg_advisory_xact_lock(hashtext('tag_deadlock'))")
        .fetch_one(&mut *tx)
        .await?;
    let deadlocks = deadlocked_tags(&mut *tx).await?;
    let spared: Vec<Uuid> = deadlocks
        .iter()
        .flat_map(|d| &d.parents)
        .filter(|p| **p != parent)
        .copied()
        .collect();
    let mut tags: Vec<String> = deadlocks.iter().map(|d| d.tag.clone()).collect();
    tags.push(tag.clone());
    let Some(d) = holding(deadlocks.clone(), parent, &tag) else {
        cache_deadlocks(&tags, &deadlocks);
        return Ok(None);
    };
    sqlx::query!(
        "UPDATE v2_job_queue SET extras = extras - 'waiting_on' WHERE id = $1",
        parent
    )
    .execute(&mut *tx)
    .await?;
    // What the other parents wait on gets the priority of a job launched to be waited on, above
    // flow steps: behind the older jobs of its tag, the freed worker would start one more that
    // waits and deadlock again. A low (negative) or higher priority is the user's and is kept.
    sqlx::query!(
        r#"WITH raised AS (
            UPDATE v2_job_queue SET priority = 2
            WHERE id IN (
                    SELECT COALESCE(extras->'waiting_on'->>'stuck',
                                    extras->'waiting_on'->>'child')::uuid
                    FROM v2_job_queue WHERE id = ANY($1)
                )
                AND NOT running AND COALESCE(priority, 0) IN (0, 1)
            RETURNING id
        )
        -- a flow's steps take the priority stored on its job
        UPDATE v2_job SET priority = 2 WHERE id IN (SELECT id FROM raised)"#,
        &spared
    )
    .execute(&mut *tx)
    .await?;
    let left = deadlocked_tags(&mut *tx).await?;
    tx.commit().await?;
    cache_deadlocks(&tags, &left);
    drop(confirming);
    alert_on_fail_fast(db, &d).await;
    Ok(Some(deadlock_error(child, &d)))
}

fn deadlock_error(child: Uuid, d: &TagDeadlock) -> error::Error {
    error::Error::Generic(
        hyper::StatusCode::CONFLICT,
        format!(
            "job {child} cannot complete: every worker serving tag `{}` ({} worker{}) is running \
             a job that waits on a queued job, or on a flow with a queued step, that none of them is \
             free to start, this one included. Run what it waits on on a tag served by other \
             workers (a flow run with a custom tag runs its steps there), add workers to `{}`, or \
             use workflow-as-code so the parent releases its worker while it waits.",
            d.tag,
            d.workers,
            if d.workers == 1 { "" } else { "s" },
            d.tag,
        ),
    )
}

const ALERT_RESOURCE_PREFIX: &str = "tag_deadlock:";

/// Tag deadlock alerts still open: their latest row is the alert, not its recovery. Read from
/// `alerts` so every server agrees and a restart does not re-alert.
async fn open_alerts(db: &DB) -> error::Result<Vec<String>> {
    Ok(sqlx::query_scalar!(
        r#"SELECT resource AS "resource!" FROM (
            SELECT DISTINCT ON (resource) resource, alert_type
            FROM alerts
            WHERE resource LIKE 'tag_deadlock:%' AND created_at > now() - interval '7 days'
            ORDER BY resource, created_at DESC, id DESC
        ) latest WHERE alert_type = 'critical_error'"#
    )
    .fetch_all(db)
    .await?)
}

async fn alert_unless_open(db: &DB, d: &TagDeadlock, open: &[String]) {
    let resource = format!("{ALERT_RESOURCE_PREFIX}{}", d.tag);
    if open.contains(&resource) {
        return;
    }
    crate::utils::report_critical_error(
        format!(
            "Tag `{}` is deadlocked: all {} of its workers are running a job waiting on a job, or \
             a flow step, that has been queued for over {}s and that none of them is free to start. \
             One waiting job is failed to break it. Jobs holding the workers: {}",
            d.tag,
            d.workers,
            *TAG_DEADLOCK_GRACE_SECS,
            d.parents
                .iter()
                .map(|p| p.to_string())
                .collect::<Vec<_>>()
                .join(", "),
        ),
        db.clone(),
        None,
        Some(&resource),
    )
    .await;
}

/// Alerts on a deadlock a waiting parent is about to be failed for. This is the only place a tag
/// deadlock alert is raised: a deadlock counts only while its parents are polling with a fresh
/// waiting mark, and such a poll reaches this path within seconds.
async fn alert_on_fail_fast(db: &DB, d: &TagDeadlock) {
    match open_alerts(db).await {
        Ok(open) => alert_unless_open(db, d, &open).await,
        Err(e) => tracing::warn!("could not read open tag deadlock alerts: {e}"),
    }
}

/// Raises a recovered alert for each tag with an open deadlock alert that is no longer
/// deadlocked. Instance maintenance, run by the server monitor. The queue is only read while an
/// alert is open, so the monitor costs one read of `alerts` the rest of the time.
pub async fn recover_tag_deadlock_alerts(db: &DB) -> error::Result<()> {
    let open = open_alerts(db).await?;
    if open.is_empty() {
        return Ok(());
    }
    let deadlocks = deadlocked_tags(db).await?;
    for resource in open {
        let tag = &resource[ALERT_RESOURCE_PREFIX.len()..];
        if !deadlocks.iter().any(|d| d.tag == tag) {
            crate::utils::report_recovered_critical_error(
                format!("Tag `{tag}` is no longer deadlocked"),
                db.clone(),
                None,
                Some(&resource),
            )
            .await;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A live worker serving `tag`. Tests run in one process and share the per-tag cache, so
    /// each test uses its own tag.
    async fn live_worker(db: &DB, worker: &str, tag: &str) -> anyhow::Result<()> {
        sqlx::query(
            "INSERT INTO worker_ping (worker, worker_instance, ping_at, custom_tags)
             VALUES ($1, 'test', now(), ARRAY[$2])",
        )
        .bind(worker)
        .bind(tag)
        .execute(db)
        .await?;
        Ok(())
    }

    /// A job of `kind` running on `worker`, with one child queued on `t1` for two minutes.
    async fn parent_with_stuck_child(
        db: &DB,
        worker: &str,
        kind: &str,
    ) -> anyhow::Result<(Uuid, Uuid)> {
        let (parent, child) = (Uuid::new_v4(), Uuid::new_v4());
        sqlx::query("INSERT INTO v2_job (id, workspace_id, kind, tag) VALUES ($1, 'admins', $2::job_kind, 't1')")
            .bind(parent)
            .bind(kind)
            .execute(db)
            .await?;
        sqlx::query(
            "INSERT INTO v2_job_queue (id, workspace_id, scheduled_for, running, started_at, worker, tag)
             VALUES ($1, 'admins', now(), true, now(), $2, 't1')",
        )
        .bind(parent)
        .bind(worker)
        .execute(db)
        .await?;
        sqlx::query(
            "INSERT INTO v2_job (id, workspace_id, kind, tag, parent_job) VALUES ($1, 'admins', 'script', 't1', $2)",
        )
        .bind(child)
        .bind(parent)
        .execute(db)
        .await?;
        sqlx::query(
            "INSERT INTO v2_job_queue (id, workspace_id, scheduled_for, running, tag)
             VALUES ($1, 'admins', now() - interval '2 minutes', false, 't1')",
        )
        .bind(child)
        .execute(db)
        .await?;
        Ok((parent, child))
    }

    async fn mark_waiting(db: &DB, parent: Uuid, child: Uuid) -> anyhow::Result<()> {
        sqlx::query(
            "UPDATE v2_job_queue SET extras = jsonb_build_object('waiting_on',
                jsonb_build_object('child', $2::uuid, 'at', now())) WHERE id = $1",
        )
        .bind(parent)
        .bind(child)
        .execute(db)
        .await?;
        Ok(())
    }

    #[sqlx::test(migrations = "../migrations")]
    async fn a_tag_is_deadlocked_only_when_every_worker_holds_a_blocked_parent(
        db: DB,
    ) -> anyhow::Result<()> {
        live_worker(&db, "w1", "t1").await?;
        live_worker(&db, "w2", "t1").await?;
        let (p1, c1) = parent_with_stuck_child(&db, "w1", "script").await?;
        mark_waiting(&db, p1, c1).await?;
        assert!(deadlocked_tags(&db).await?.is_empty(), "w2 is free");

        // A flow holds no worker while its step waits, nor does a parked workflow-as-code parent.
        let (p2, c2) = parent_with_stuck_child(&db, "w2", "flow").await?;
        mark_waiting(&db, p2, c2).await?;
        assert!(deadlocked_tags(&db).await?.is_empty());
        sqlx::query("UPDATE v2_job SET kind = 'script' WHERE id = $1")
            .bind(p2)
            .execute(&db)
            .await?;
        sqlx::query("UPDATE v2_job_queue SET suspend = 1, started_at = NULL WHERE id = $1")
            .bind(p2)
            .execute(&db)
            .await?;
        assert!(deadlocked_tags(&db).await?.is_empty());

        sqlx::query("UPDATE v2_job_queue SET suspend = 0, started_at = now() WHERE id = $1")
            .bind(p2)
            .execute(&db)
            .await?;
        let d = deadlocked_tags(&db).await?;
        assert_eq!(d.len(), 1);
        assert_eq!(d[0].workers, 2);
        assert!(d[0].parents.contains(&p1) && d[0].parents.contains(&p2));
        sqlx::query("UPDATE v2_job_queue SET extras = extras - 'waiting_on'")
            .execute(&db)
            .await?;

        // p2 has not polled for its child, so it may be about to finish: no wait is failed yet.
        assert!(deadlock_for_waiting_parent(&db, c1, Some(p1))
            .await?
            .is_none());
        // Nor while p2 waits on a child of another tag: once that one runs, p2 frees its worker.
        let other = Uuid::new_v4();
        sqlx::query(
            "INSERT INTO v2_job (id, workspace_id, kind, tag, parent_job)
             VALUES ($1, 'admins', 'script', 't2', $2)",
        )
        .bind(other)
        .bind(p2)
        .execute(&db)
        .await?;
        sqlx::query(
            "INSERT INTO v2_job_queue (id, workspace_id, scheduled_for, running, tag)
             VALUES ($1, 'admins', now() - interval '2 minutes', false, 't2')",
        )
        .bind(other)
        .execute(&db)
        .await?;
        assert!(deadlock_for_waiting_parent(&db, other, Some(p2))
            .await?
            .is_none());
        CACHE.lock().unwrap().clear();
        assert!(deadlock_for_waiting_parent(&db, c1, Some(p1))
            .await?
            .is_none());
        CACHE.lock().unwrap().clear();
        // Once p2 waits too, the polling parent of a stuck child is part of the deadlock.
        assert!(deadlock_for_waiting_parent(&db, c2, Some(p2))
            .await?
            .is_some());
        assert!(deadlock_for_waiting_parent(&db, c1, None).await?.is_some());
        assert!(
            deadlock_for_waiting_parent(&db, c1, Some(p2))
                .await?
                .is_some(),
            "a job waiting on a stuck job it did not queue holds its worker all the same"
        );

        assert!(deadlock_for_waiting_parent(&db, c2, Some(p2))
            .await?
            .is_some());

        // One failed parent drains the tag. It stops counting as waiting, so the other holder
        // is spared while the failed one still holds its worker, whichever process it polls.
        assert!(fail_fast_waiting_parent(&db, c1, Some(p1)).await?.is_some());
        assert!(fail_fast_waiting_parent(&db, c2, Some(p2)).await?.is_none());
        // The freed worker is to start what the spared parent waits on, not what no one does.
        for (child, expected) in [(c1, None), (c2, Some(2))] {
            let priorities: (Option<i16>, Option<i16>) = sqlx::query_as(
                "SELECT q.priority, j.priority FROM v2_job_queue q JOIN v2_job j USING (id)
                 WHERE id = $1",
            )
            .bind(child)
            .fetch_one(&db)
            .await?;
            assert_eq!(priorities, (expected, expected));
        }
        Ok(())
    }

    async fn job(
        db: &DB,
        kind: &str,
        tag: &str,
        parent: Option<Uuid>,
        worker: Option<&str>,
    ) -> anyhow::Result<Uuid> {
        let id = Uuid::new_v4();
        sqlx::query(
            "INSERT INTO v2_job (id, workspace_id, kind, tag, parent_job)
             VALUES ($1, 'admins', $2::job_kind, $3, $4)",
        )
        .bind(id)
        .bind(kind)
        .bind(tag)
        .bind(parent)
        .execute(db)
        .await?;
        sqlx::query(
            "INSERT INTO v2_job_queue (id, workspace_id, scheduled_for, running, started_at, worker, tag)
             VALUES ($1, 'admins', now() - interval '2 minutes', $2, CASE WHEN $2 THEN now() END, $3, $4)",
        )
        .bind(id)
        .bind(worker.is_some())
        .bind(worker)
        .bind(tag)
        .execute(db)
        .await?;
        Ok(id)
    }

    #[sqlx::test(migrations = "../migrations")]
    async fn a_job_waiting_on_a_flow_is_blocked_on_its_stuck_step(db: DB) -> anyhow::Result<()> {
        live_worker(&db, "w1", "tf").await?;
        // A test script on `tf` waits on a flow preview it launched, which records no parent;
        // the preview runs a sub-flow whose step is queued on `tf` too.
        let test = job(&db, "script", "tf", None, Some("w1")).await?;
        let preview = job(&db, "flowpreview", "flow", None, Some("wf")).await?;
        let subflow = job(&db, "flow", "flow", Some(preview), Some("wf")).await?;
        let step = job(&db, "script", "tf", Some(subflow), None).await?;

        let (d, parent, _) = deadlock_for_waiting_parent(&db, preview, Some(test))
            .await?
            .expect("deadlocked through the preview's step");
        assert_eq!((d.tag.as_str(), d.workers, parent), ("tf", 1, test));

        // A job cannot act on another workspace's by polling on its id.
        sqlx::query("UPDATE v2_job SET workspace_id = 'other' WHERE id = $1")
            .bind(test)
            .execute(&db)
            .await?;
        assert!(deadlock_for_waiting_parent(&db, preview, Some(test))
            .await?
            .is_none());
        sqlx::query("UPDATE v2_job SET workspace_id = 'admins' WHERE id = $1")
            .bind(test)
            .execute(&db)
            .await?;

        // A step queued on a tag of other workers starts once they are free.
        sqlx::query("UPDATE v2_job_queue SET tag = 'tf2' WHERE id = $1")
            .bind(step)
            .execute(&db)
            .await?;
        STUCK_CACHE.lock().unwrap().clear();
        CACHE.lock().unwrap().clear();
        assert!(deadlock_for_waiting_parent(&db, preview, Some(test))
            .await?
            .is_none());

        sqlx::query("UPDATE v2_job_queue SET tag = 'tf' WHERE id = $1")
            .bind(step)
            .execute(&db)
            .await?;
        STUCK_CACHE.lock().unwrap().clear();
        CACHE.lock().unwrap().clear();
        let err = fail_fast_waiting_parent(&db, preview, Some(test))
            .await?
            .expect("the waiting test is failed");
        assert!(err.to_string().contains("tag `tf`"), "{err}");

        // Once the step runs, the flow is no longer held up.
        sqlx::query("UPDATE v2_job_queue SET running = true, started_at = now(), worker = 'w1' WHERE id = $1")
            .bind(step)
            .execute(&db)
            .await?;
        STUCK_CACHE.lock().unwrap().clear();
        assert!(stuck_job(&db, preview).await?.is_none());
        Ok(())
    }

    #[test]
    fn workers_can_block_each_other_across_tags() {
        let worker = |tags: &[&str], stuck_on: Option<&str>| LiveWorker {
            tags: tags.iter().map(|t| t.to_string()).collect(),
            native_mode: false,
            blocked: stuck_on
                .map(|t| (Uuid::new_v4(), t.to_string()))
                .into_iter()
                .collect(),
        };
        let tags = |workers| {
            find_deadlocks(workers)
                .into_iter()
                .map(|d| (d.tag, d.workers))
                .collect::<Vec<_>>()
        };
        let both = ["bun", "flow"];
        assert_eq!(
            tags(vec![
                worker(&both, Some("bun")),
                worker(&both, Some("flow"))
            ]),
            [("bun".to_string(), 2), ("flow".to_string(), 2)]
        );
        // One worker free to take flows frees the job waiting on one, whose worker takes the rest.
        assert!(tags(vec![
            worker(&both, Some("bun")),
            worker(&both, Some("flow")),
            worker(&["flow"], None),
        ])
        .is_empty());
        // A tag no live worker serves is not a deadlock: failing the waiter would not free it.
        assert!(tags(vec![worker(&["bun"], Some("gone"))]).is_empty());
    }
}
