#[cfg(feature = "private")]
#[allow(unused)]
pub use crate::ci_tests_ee::*;

use std::collections::BTreeSet;
use std::time::Duration;

use uuid::Uuid;
use windmill_common::cache::workspace_dependencies::EXISTS_CACHE_TIMEOUT;
use windmill_common::error;
use windmill_common::scripts::ScriptLang;
use windmill_common::workspace_dependencies::WorkspaceDependencies;

use crate::scoped_dependency_map::ScopedDependencyMap;

/// `skip_ci_tests` on a deploy endpoint. A caller deploying several items in a row sets it
/// and queues the CI tests once the whole batch has landed (`trigger_ci_tests_for_batch`): a
/// test run between two of its deploys resolves imports against a half-deployed workspace.
#[derive(serde::Deserialize, Default, Clone, Copy)]
pub struct SkipCiTestsQuery {
    #[serde(default)]
    pub skip_ci_tests: bool,
}

/// How long after a deploy that brings its own lock the scripts importing it are relocked:
/// that deploy queues no dependency job, so until then nothing shows the relock is coming.
pub const LOCKED_DEPLOY_RELOCK_DELAY: Duration = Duration::from_secs(10);

#[derive(serde::Serialize, serde::Deserialize, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct CiTestBatchItem {
    pub kind: String,
    pub path: String,
}

#[derive(serde::Serialize, Default)]
pub struct CiTestBatchOutcome {
    /// Paths with a dependency job still queued or running. When non-empty and the caller
    /// did not ask to ignore it, nothing was queued.
    pub pending: Vec<String>,
    pub job_ids: Vec<Uuid>,
    pub skipped: Vec<CiTestSkip>,
    /// The server queues the batch itself once nothing is pending: the caller is done.
    pub deferred: bool,
}

/// A CI test run that was not queued, and why.
#[derive(serde::Serialize, Clone, Debug)]
pub struct CiTestSkip {
    pub test_script_path: String,
    /// `<kind>/<path>` of the item the run would have tested.
    pub tested_item: String,
    /// Ends with the action that has the test run; rendered after "Not run: ", so it starts
    /// lowercase and has no closing period.
    pub reason: String,
}

/// One run of a CI test: its test script against one tested item.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct CiTestRun {
    pub test_script_path: String,
    pub item_kind: String,
    pub item_path: String,
    /// Named only by a wildcard pattern, not by the item's own path.
    pub by_pattern: bool,
}

/// What admitting a set of runs would do, without queueing any.
#[derive(Default)]
pub struct CiTestRunCheck {
    pub skipped: Vec<CiTestSkip>,
    /// Runs named only by a pattern whose identity cannot write the item: a pattern names the
    /// items its test can write, so these test nothing and are neither queued nor skipped.
    pub untested: Vec<CiTestRun>,
}

#[derive(Default)]
pub struct CiTestRuns {
    pub job_ids: Vec<Uuid>,
    pub skipped: Vec<CiTestSkip>,
}

impl CiTestRuns {
    pub fn extend(&mut self, other: CiTestRuns) {
        self.job_ids.extend(other.job_ids);
        self.skipped.extend(other.skipped);
    }
}

/// The query `require_is_writer` reads an item's own grants with, per kind a CI test can name.
pub fn ci_test_item_perms_query(kind: &str) -> Option<&'static str> {
    match kind {
        "script" => Some(
            "SELECT extra_perms FROM script WHERE path = $1 AND workspace_id = $2 \
             ORDER BY created_at DESC LIMIT 1",
        ),
        "flow" => Some("SELECT extra_perms FROM flow WHERE path = $1 AND workspace_id = $2"),
        "resource" => {
            Some("SELECT extra_perms FROM resource WHERE path = $1 AND workspace_id = $2")
        }
        _ => None,
    }
}

/// The `u/<user>` or `f/<folder>` a wildcard pattern stays within, when its first two
/// segments are literal.
fn ci_test_pattern_namespace(pattern: &str) -> Option<String> {
    let namespace: Vec<&str> = pattern.splitn(3, '/').take(2).collect();
    if namespace.len() < 2 || namespace.iter().any(|s| s.contains('*') || s.is_empty()) {
        return None;
    }
    Some(namespace.join("/"))
}

/// Whether a CI test running as `authed` may name `kind/path`: it must be able to write the
/// item, or, for a wildcard pattern, the user or folder the pattern stays within. Read access
/// to a folder is not enough. A pattern spanning several users or folders is accepted for
/// anyone: what it names is only known per run, and each run is checked against the concrete
/// item it tests. Checked when the test is deployed and again for every run, since grants
/// change after a deploy and a wildcard only names concrete items at run time.
pub async fn can_name_ci_test_target(
    authed: &windmill_api_auth::ApiAuthed,
    db: &sqlx::Pool<sqlx::Postgres>,
    w_id: &str,
    kind: &str,
    path: &str,
) -> error::Result<bool> {
    let Some(perms_query) = ci_test_item_perms_query(kind) else {
        return Ok(false);
    };
    if !path.contains('*') {
        return Ok(windmill_api_auth::require_is_writer(
            authed,
            path,
            w_id,
            db.clone(),
            perms_query,
            kind,
        )
        .await
        .is_ok());
    }
    let Some(namespace) = ci_test_pattern_namespace(path) else {
        return Ok(true);
    };
    Ok(
        windmill_api_auth::require_rename_destination_writer(authed, &namespace, w_id, db)
            .await
            .is_ok(),
    )
}

/// Queue the CI tests of a batch deployed with `skip_ci_tests`, once nothing those tests read
/// is still being locked. The relocks a deployed script causes in the scripts importing it
/// carry the flag too, so those importers' tests are part of the batch.
///
/// Checks no permission of the caller: it must have verified that the caller may deploy each
/// of `items`, as a deploy would. Each test runs as its own script's identity.
pub async fn trigger_ci_tests_for_batch(
    db: &sqlx::Pool<sqlx::Postgres>,
    w_id: &str,
    items: Vec<CiTestBatchItem>,
    ignore_pending: bool,
) -> error::Result<CiTestBatchOutcome> {
    let (items, pending) = expand_ci_test_batch(db, w_id, items).await?;
    if !pending.is_empty() && !ignore_pending {
        return Ok(CiTestBatchOutcome { pending, ..Default::default() });
    }
    let runs = trigger_ci_tests_for_items(db, w_id, &items).await?;
    Ok(CiTestBatchOutcome {
        pending,
        job_ids: runs.job_ids,
        skipped: runs.skipped,
        deferred: false,
    })
}

/// How long a deferred batch waits for its locks. Past it the tests are queued regardless, so
/// a stuck lock job cannot leave the batch untested.
const DEFERRED_BATCH_MAX_WAIT: Duration = Duration::from_secs(10 * 60);

/// How long a server holds a batch while queueing its tests; past it another pass takes the
/// batch over. Longer than a monitor pass may last, so that only a dead claim expires.
const DEFERRED_BATCH_CLAIM: Duration = Duration::from_secs(15 * 60);

/// Hand a batch to `queue_deferred_ci_test_batches`. Same permission contract as
/// `trigger_ci_tests_for_batch`: nothing checks the caller again when the tests are queued.
pub async fn defer_ci_test_batch(
    db: &sqlx::Pool<sqlx::Postgres>,
    w_id: &str,
    items: &[CiTestBatchItem],
) -> error::Result<()> {
    sqlx::query!(
        "INSERT INTO ci_test_batch (workspace_id, items) VALUES ($1, $2)",
        w_id,
        serde_json::to_value(items)?
    )
    .execute(db)
    .await?;
    Ok(())
}

struct DeferredBatch {
    id: i64,
    workspace_id: String,
    items: serde_json::Value,
    overdue: bool,
}

/// Queue the CI tests of every deferred batch whose locks have landed. Run by each server on
/// every monitor pass.
pub async fn queue_deferred_ci_test_batches(db: &sqlx::Pool<sqlx::Postgres>) -> error::Result<()> {
    let batches = sqlx::query_as!(
        DeferredBatch,
        "SELECT id, workspace_id, items, \
         created_at < now() - make_interval(secs => $1) AS \"overdue!\" \
         FROM ci_test_batch \
         WHERE claimed_at IS NULL OR claimed_at < now() - make_interval(secs => $2) ORDER BY id",
        DEFERRED_BATCH_MAX_WAIT.as_secs_f64(),
        DEFERRED_BATCH_CLAIM.as_secs_f64()
    )
    .fetch_all(db)
    .await?;
    for batch in batches {
        let (id, w_id) = (batch.id, batch.workspace_id.clone());
        if let Err(e) = queue_deferred_ci_test_batch(db, batch).await {
            tracing::error!(
                "Error queueing the CI tests of deferred batch {id} in workspace {w_id}: {e:#}"
            );
        }
    }
    Ok(())
}

async fn queue_deferred_ci_test_batch(
    db: &sqlx::Pool<sqlx::Postgres>,
    batch: DeferredBatch,
) -> error::Result<()> {
    let DeferredBatch { id, workspace_id: w_id, items, overdue } = batch;
    let expanded = match serde_json::from_value(items) {
        Ok(items) => expand_ci_test_batch(db, &w_id, items).await,
        Err(e) => Err(e.into()),
    };
    if !overdue && !matches!(&expanded, Ok((_, pending)) if pending.is_empty()) {
        return expanded.map(|_| ());
    }
    // Two servers never queue the same batch. A claim rather than a row lock, which can
    // deadlock with a workspace deletion when held across the pushes, and rather than a
    // delete, which loses the tests of a server that stops before it has queued them.
    let archived = sqlx::query_scalar!(
        "UPDATE ci_test_batch b SET claimed_at = now() FROM workspace w \
         WHERE b.id = $1 AND w.id = b.workspace_id \
           AND (b.claimed_at IS NULL OR b.claimed_at < now() - make_interval(secs => $2)) \
         RETURNING w.deleted",
        id,
        DEFERRED_BATCH_CLAIM.as_secs_f64()
    )
    .fetch_optional(db)
    .await?;
    let queued = match archived {
        None => return Ok(()),
        Some(true) => Ok(()),
        Some(false) => match expanded {
            Ok((items, _)) => trigger_ci_tests_for_items(db, &w_id, &items)
                .await
                .map(|runs| {
                    tracing::info!(
                        "Queued {} CI test(s) of deferred batch {id} in workspace {w_id}",
                        runs.job_ids.len()
                    )
                }),
            Err(e) => Err(e),
        },
    };
    if queued.is_err() && !overdue {
        // An error means that none of the tests was queued: the next pass tries again.
        sqlx::query!(
            "UPDATE ci_test_batch SET claimed_at = NULL WHERE id = $1",
            id
        )
        .execute(db)
        .await?;
    } else {
        sqlx::query!("DELETE FROM ci_test_batch WHERE id = $1", id)
            .execute(db)
            .await?;
    }
    queued
}

/// The batch with the scripts its deploys relock, and the paths its tests read that are still
/// being locked. Both are empty when no CI test covers the batch.
async fn expand_ci_test_batch(
    db: &sqlx::Pool<sqlx::Postgres>,
    w_id: &str,
    items: Vec<CiTestBatchItem>,
) -> error::Result<(Vec<CiTestBatchItem>, Vec<String>)> {
    let mut items: BTreeSet<CiTestBatchItem> = items
        .into_iter()
        .filter(|i| matches!(i.kind.as_str(), "script" | "flow" | "resource"))
        .collect();

    let mut frontier: Vec<String> = items
        .iter()
        .filter(|i| i.kind == "script")
        .map(|i| i.path.clone())
        .collect();
    let mut relocks: Vec<(String, String)> = vec![];
    while let Some(path) = frontier.pop() {
        for d in ScopedDependencyMap::get_dependents(&path, w_id, db).await? {
            if d.importer_kind != "script" {
                continue;
            }
            relocks.push((path.clone(), d.importer_path.clone()));
            if items.insert(CiTestBatchItem {
                kind: "script".to_string(),
                path: d.importer_path.clone(),
            }) {
                frontier.push(d.importer_path);
            }
        }
    }

    let refs = sqlx::query!(
        "SELECT test_script_path, tested_item_path, tested_item_kind, has_wildcard AS \"has_wildcard!\" \
         FROM ci_test_reference WHERE workspace_id = $1",
        w_id
    )
    .fetch_all(db)
    .await?;
    // What a test run reads: the tested item, the test script and everything either imports.
    // Any of them still being locked would have the test run on its previous lock.
    let mut watched: BTreeSet<String> = BTreeSet::new();
    let mut visited: BTreeSet<String> = BTreeSet::new();
    let mut to_visit: Vec<String> = vec![];
    for r in refs {
        let mut tested = items
            .iter()
            .filter(|i| {
                i.kind == r.tested_item_kind
                    && if r.has_wildcard {
                        windmill_common::schema::ci_test_path_matches(&i.path, &r.tested_item_path)
                    } else {
                        i.path == r.tested_item_path
                    }
            })
            .peekable();
        if tested.peek().is_none() {
            continue;
        }
        for i in tested {
            watched.insert(i.path.clone());
            if i.kind == "script" && visited.insert(i.path.clone()) {
                to_visit.push(i.path.clone());
            }
        }
        if visited.insert(r.test_script_path.clone()) {
            to_visit.push(r.test_script_path);
        }
    }
    // Waiting on the batch's locks is only worth it when there is a test to run after them.
    if to_visit.is_empty() {
        return Ok((vec![], vec![]));
    }
    while let Some(path) = to_visit.pop() {
        let imported = sqlx::query_scalar!(
            "SELECT DISTINCT imported_path FROM dependency_map \
             WHERE workspace_id = $1 AND importer_path = $2 AND importer_kind = 'script'",
            w_id,
            &path
        )
        .fetch_all(db)
        .await?;
        for p in imported {
            if visited.insert(p.clone()) {
                to_visit.push(p);
            }
        }
    }
    watched.extend(visited);

    let watched: Vec<String> = watched.into_iter().collect();
    let mut pending = sqlx::query_scalar!(
        "SELECT DISTINCT j.runnable_path AS \"path!\" FROM v2_job_queue q
         JOIN v2_job j ON j.id = q.id
         WHERE q.workspace_id = $1
           AND j.kind IN ('dependencies', 'flowdependencies')
           AND j.runnable_path = ANY($2)",
        w_id,
        &watched
    )
    .fetch_all(db)
    .await?;
    // A relock still waiting out its delay is in no queue yet: count its source as pending.
    let relocking: Vec<String> = relocks
        .into_iter()
        .filter(|(_, importer)| watched.contains(importer))
        .map(|(source, _)| source)
        .collect();
    let recently_deployed = sqlx::query_scalar!(
        "SELECT DISTINCT path FROM script WHERE workspace_id = $1 AND path = ANY($2) \
         AND created_at > now() - make_interval(secs => $3)",
        w_id,
        &relocking,
        (LOCKED_DEPLOY_RELOCK_DELAY + Duration::from_secs(5)).as_secs_f64()
    )
    .fetch_all(db)
    .await?;
    // Workspace dependencies queue their dependents' relocks in a task that outlives the push
    // (after `EXISTS_CACHE_TIMEOUT` for a workspace's first unnamed ones): until it has run,
    // no queue shows them, so a recent version of one the tests read is pending. Archiving or
    // deleting one queues them the same way but leaves no row dated by it, so is not covered.
    let recent_dependencies = sqlx::query!(
        "SELECT DISTINCT name, language AS \"language: ScriptLang\" FROM workspace_dependencies \
         WHERE workspace_id = $1 AND created_at > now() - make_interval(secs => $2)",
        w_id,
        (*EXISTS_CACHE_TIMEOUT + Duration::from_secs(5)).as_secs_f64()
    )
    .fetch_all(db)
    .await?;
    let recently_deployed = recently_deployed.into_iter().chain(
        recent_dependencies
            .into_iter()
            .filter_map(|d| WorkspaceDependencies::to_path(&d.name, d.language).ok())
            .filter(|p| watched.contains(p)),
    );
    for path in recently_deployed {
        if !pending.contains(&path) {
            pending.push(path);
        }
    }
    Ok((items.into_iter().collect(), pending))
}

/// Queue the CI tests a script's new lock affects, once its dependency job has committed it:
/// the tests of the script, and, when the lock is a relock caused by something the script
/// imports (`relocked_by_import`), the script's own runs as a test script. A run is pinned to
/// the test script's version when queued, so a run queued when the tested item landed used the
/// test's previous lock if the test was still being relocked: its relock queues it again.
///
/// Every CI test runs as its test script's own identity (its on-behalf-of identity, else its
/// last deployer), as a schedule of that script would, never as whoever deployed the tested
/// item. A run whose identity is no longer an active member, or cannot write the tested item,
/// is skipped and reported in `skipped`.
#[cfg(not(feature = "private"))]
pub async fn trigger_ci_tests_after_lock(
    _db: &sqlx::Pool<sqlx::Postgres>,
    _w_id: &str,
    _script_path: &str,
    _relocked_by_import: bool,
) -> error::Result<CiTestRuns> {
    Ok(CiTestRuns::default())
}

#[cfg(not(feature = "private"))]
pub async fn trigger_ci_tests_for_items(
    _db: &sqlx::Pool<sqlx::Postgres>,
    _w_id: &str,
    _items: &[CiTestBatchItem],
) -> error::Result<CiTestRuns> {
    Ok(CiTestRuns::default())
}

#[cfg(not(feature = "private"))]
pub async fn trigger_ci_tests_for_item(
    _db: &sqlx::Pool<sqlx::Postgres>,
    _w_id: &str,
    _item_path: &str,
    _item_kind: &str,
) -> error::Result<CiTestRuns> {
    Ok(CiTestRuns::default())
}

/// Without the enterprise build no CI test is ever queued, so none is reported as skipped.
#[cfg(not(feature = "private"))]
pub async fn check_ci_test_runs(
    _db: &sqlx::Pool<sqlx::Postgres>,
    _w_id: &str,
    _runs: Vec<CiTestRun>,
) -> error::Result<CiTestRunCheck> {
    Ok(CiTestRunCheck::default())
}

#[cfg(not(feature = "private"))]
pub async fn trigger_all_ci_tests(
    _db: &sqlx::Pool<sqlx::Postgres>,
    _w_id: &str,
) -> error::Result<CiTestRuns> {
    Ok(CiTestRuns::default())
}
