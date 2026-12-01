//! What ran recently in a workspace, one entry per runnable: the workspace home's "Recently run"
//! panel. Statuses and counts are settled here so the page only displays them.

use std::collections::{HashMap, HashSet};

use axum::{
    extract::{Path, Query},
    Extension, Json,
};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use windmill_common::{
    db::{UserDB, DB},
    error::{Error, JsonResult, Result},
};

use crate::{db::ApiAuthed, users::get_scope_tags};

const WINDOW_HOURS: i32 = 24;
/// Newest root runs read from the window. A workspace running more than this in the window
/// gets counts over these runs only, and `capped` says so.
const SCAN_LIMIT: i64 = 5000;
/// Newest completions examined, flow steps included, to find those root runs. Each costs a
/// `v2_job` lookup, so this bounds a read where steps outnumber root runs; the counts then cover
/// a shorter span than the window, and `capped` says so.
const EXAMINE_LIMIT: i64 = 50_000;
const MAX_ITEMS: usize = 50;
const RUNS_PER_ITEM: usize = 10;

/// The root runs the panel lists, on `j` (`v2_job`). An agent's run is filed under the agent's
/// path as a raw flow; an editor's flow preview also carries a path, so only a raw flow whose
/// path names a saved agent counts.
const LISTED_ROOT_RUN: &str = "j.workspace_id = $1
    AND j.parent_job IS NULL
    AND j.runnable_path IS NOT NULL
    AND ($3::text IS NULL OR starts_with(j.runnable_path, $3))
    AND ($5::text[] IS NULL OR j.tag = ANY($5))
    AND (j.kind IN ('script', 'singlestepflow', 'flow')
         OR (j.kind = 'flowpreview' AND EXISTS (
             SELECT 1 FROM resource res
             WHERE res.workspace_id = j.workspace_id AND res.path = j.runnable_path
               AND res.resource_type = 'ai_agent')))";

#[derive(Deserialize)]
pub(crate) struct RecentRunsQuery {
    folder: Option<String>,
    /// With `failed_ids_path`: list that item's unresolved failures in `failed_run_ids`. Only on
    /// request, since a constantly failing item would put thousands of ids in every poll.
    failed_ids_kind: Option<String>,
    failed_ids_path: Option<String>,
}

#[derive(Serialize)]
pub(crate) struct RecentRuns {
    window_hours: i32,
    capped: bool,
    total_runs: i64,
    failed_runs: i64,
    failing_items: i64,
    running_items: i64,
    items: Vec<RecentRunItem>,
    /// The items the caller hid, within the folder, whether or not they ran in the window. Their
    /// runs are left out of `items` and of every count.
    hidden_items: Vec<HiddenRunItem>,
}

#[derive(Serialize, Deserialize, sqlx::FromRow)]
pub(crate) struct HiddenRunItem {
    kind: String,
    path: String,
    #[serde(default, skip_deserializing, skip_serializing_if = "Option::is_none")]
    #[sqlx(skip)]
    summary: Option<String>,
}

#[derive(Serialize)]
pub(crate) struct RecentRunItem {
    path: String,
    kind: String,
    summary: Option<String>,
    /// The status of the item's newest run.
    status: String,
    /// Unresolved failures over the whole window, not only the runs listed.
    failed_runs: i64,
    /// Their ids, for the item named by the query's `failed_ids_*` only.
    #[serde(skip_serializing_if = "Option::is_none")]
    failed_run_ids: Option<Vec<uuid::Uuid>>,
    /// Newest first.
    runs: Vec<RecentRun>,
}

#[derive(Serialize, sqlx::FromRow)]
pub(crate) struct RecentRun {
    id: uuid::Uuid,
    #[serde(skip)]
    path: String,
    #[serde(skip)]
    kind: String,
    status: String,
    /// When the run started, or was created for one that has not reported a start.
    ran_at: DateTime<Utc>,
    duration_ms: Option<i64>,
    #[serde(skip)]
    examine_capped: bool,
}

pub(crate) async fn list_recent_runs(
    authed: ApiAuthed,
    Extension(db): Extension<DB>,
    Extension(user_db): Extension<UserDB>,
    Path(w_id): Path<String>,
    Query(q): Query<RecentRunsQuery>,
) -> JsonResult<RecentRuns> {
    let folder = q
        .folder
        .filter(|f| !f.is_empty())
        .map(|f| format!("f/{f}/"));
    let failed_ids_of = q.failed_ids_kind.zip(q.failed_ids_path);
    let mut hidden_items = sqlx::query_as::<_, HiddenRunItem>(
        "SELECT kind, path FROM recent_run_hidden_item
         WHERE workspace_id = $1 AND email = $2 AND ($3::text IS NULL OR starts_with(path, $3))
         ORDER BY hidden_at",
    )
    .bind(&w_id)
    .bind(&authed.email)
    .bind(&folder)
    .fetch_all(&db)
    .await?;
    let hidden: HashSet<(&str, &str)> = hidden_items
        .iter()
        .map(|i| (i.kind.as_str(), i.path.as_str()))
        .collect();
    let mut tx = user_db.begin_in_workspace(&authed, &w_id).await?;

    // A run counts when it completed in the window or is running now, whenever it was queued:
    // a schedule is queued a full period ahead of its run. The completed side walks the
    // (workspace_id, completed_at) index newest first, no further back than the EXAMINE_LIMIT-th
    // completion (`since`, read index-only). Its root check is a per-row `v2_job` lookup:
    // `OFFSET 0` keeps the planner from turning it into a join over every root run the
    // workspace ever had, which grows with its history rather than with the window.
    // A `singlestepflow` wraps a script or a flow.
    let scope_tags =
        get_scope_tags(&authed).map(|v| v.into_iter().map(str::to_string).collect::<Vec<_>>());
    let runs = sqlx::query_as::<_, RecentRun>(&format!(
        "WITH bound AS (
            SELECT (SELECT c.completed_at FROM v2_job_completed c
                    WHERE c.workspace_id = $1
                      AND c.completed_at > now() - make_interval(hours => $2)
                    ORDER BY c.completed_at DESC
                    OFFSET $6 - 1 LIMIT 1) AS since
         ), ran AS (
            (SELECT c.id, c.status::text AS status, c.started_at,
                    c.duration_ms::bigint AS duration_ms, c.completed_at
             FROM v2_job_completed c
             CROSS JOIN LATERAL (SELECT FROM v2_job j
                                 WHERE j.id = c.id AND {LISTED_ROOT_RUN} OFFSET 0) root
             WHERE c.workspace_id = $1 AND c.completed_at > now() - make_interval(hours => $2)
               AND c.completed_at >= COALESCE((SELECT since FROM bound), '-infinity')
             ORDER BY c.completed_at DESC
             LIMIT $4)
            UNION ALL
            (SELECT q.id,
                    -- `suspend` also parks a workflow as code on its children or a sleep: only
                    -- a wait on an approval is one.
                    CASE WHEN q.suspend > 0 AND (
                        s.flow_status->'modules'->((s.flow_status->>'step')::int)->>'type'
                            = 'WaitingForEvents'
                        OR s.workflow_as_code_status->'_checkpoint'->'pending_steps'->>'mode'
                            = 'approval'
                    ) THEN 'suspended' END,
                    q.started_at, NULL, NULL
             FROM v2_job_queue q
             JOIN v2_job j ON j.id = q.id
             LEFT JOIN v2_job_status s ON s.id = q.id
             WHERE q.workspace_id = $1 AND q.running AND {LISTED_ROOT_RUN}
               AND NOT EXISTS (SELECT 1 FROM v2_job_completed c WHERE c.id = q.id))
         )
         SELECT j.id, j.runnable_path AS path,
            CASE WHEN j.kind = 'flow' THEN 'flow'
                 WHEN j.kind = 'flowpreview' THEN 'agent'
                 WHEN j.kind = 'singlestepflow' AND COALESCE(
                        (SELECT m->'value'->>'type'
                            FROM jsonb_array_elements(j.raw_flow->'modules') m
                            WHERE m->>'id' IN ('a', 'main')
                            LIMIT 1),
                        'script') = 'flow' THEN 'flow'
                 ELSE 'script' END AS kind,
            CASE WHEN r.status IS NULL THEN 'running'
                 WHEN r.status = 'suspended' THEN 'suspended'
                 WHEN r.status IN ('success', 'skipped') THEN 'success'
                 WHEN r.status = 'canceled' THEN 'canceled'
                 WHEN EXISTS (SELECT 1 FROM job_resolution jr WHERE jr.job_id = r.id) THEN 'resolved'
                 ELSE 'failure' END AS status,
            COALESCE(r.started_at, j.created_at) AS ran_at,
            r.duration_ms,
            (SELECT since FROM bound) IS NOT NULL AS examine_capped
         FROM ran r
         JOIN v2_job j ON j.id = r.id
         ORDER BY r.completed_at DESC NULLS FIRST, ran_at DESC
         LIMIT $4"
    ))
    .bind(&w_id)
    .bind(WINDOW_HOURS)
    .bind(&folder)
    .bind(SCAN_LIMIT)
    .bind(&scope_tags)
    .bind(EXAMINE_LIMIT)
    .fetch_all(&mut *tx)
    .await?;

    let capped = runs.len() as i64 == SCAN_LIMIT || runs.first().is_some_and(|r| r.examine_capped);
    // Dropped before counting, not after `MAX_ITEMS` cuts the list: a hidden item past the cut
    // would otherwise still add its runs to the counts.
    let runs: Vec<RecentRun> = runs
        .into_iter()
        .filter(|r| !hidden.contains(&(r.kind.as_str(), r.path.as_str())))
        .collect();
    let total_runs = runs.len() as i64;
    let failed_runs = runs.iter().filter(|r| r.status == "failure").count() as i64;

    // A script and a flow can share a path: they are two items.
    let mut items: Vec<RecentRunItem> = vec![];
    let mut index: HashMap<(String, String), usize> = HashMap::new();
    for run in runs {
        let failed = run.status == "failure";
        let wanted = failed_ids_of
            .as_ref()
            .is_some_and(|(k, p)| *k == run.kind && *p == run.path);
        match index.get(&(run.kind.clone(), run.path.clone())) {
            Some(&i) => {
                items[i].failed_runs += failed as i64;
                if failed && wanted {
                    items[i]
                        .failed_run_ids
                        .get_or_insert_with(Vec::new)
                        .push(run.id);
                }
                if items[i].runs.len() < RUNS_PER_ITEM {
                    items[i].runs.push(run);
                }
            }
            None => {
                index.insert((run.kind.clone(), run.path.clone()), items.len());
                items.push(RecentRunItem {
                    path: run.path.clone(),
                    kind: run.kind.clone(),
                    summary: None,
                    status: run.status.clone(),
                    failed_runs: failed as i64,
                    failed_run_ids: wanted.then(|| if failed { vec![run.id] } else { vec![] }),
                    runs: vec![run],
                });
            }
        }
    }
    let failing_items = items.iter().filter(|i| i.status == "failure").count() as i64;
    let running_items = items.iter().filter(|i| i.status == "running").count() as i64;
    items.truncate(MAX_ITEMS);

    let kinds: Vec<String> = items
        .iter()
        .map(|i| i.kind.clone())
        .chain(hidden_items.iter().map(|i| i.kind.clone()))
        .collect();
    let paths: Vec<String> = items
        .iter()
        .map(|i| i.path.clone())
        .chain(hidden_items.iter().map(|i| i.path.clone()))
        .collect();
    let summaries: HashMap<(String, String), String> =
        sqlx::query_as::<_, (String, String, Option<String>)>(
            "SELECT p.kind, p.path, CASE p.kind
                WHEN 'script' THEN (SELECT NULLIF(s.summary, '') FROM script s
                    WHERE s.workspace_id = $1 AND s.path = p.path AND NOT s.archived
                    ORDER BY s.created_at DESC LIMIT 1)
                WHEN 'flow' THEN (SELECT NULLIF(f.summary, '') FROM flow f
                    WHERE f.workspace_id = $1 AND f.path = p.path)
                ELSE (SELECT NULLIF(r.description, '') FROM resource r
                    WHERE r.workspace_id = $1 AND r.path = p.path AND r.resource_type = 'ai_agent')
             END
             FROM unnest($2::text[], $3::text[]) AS p(kind, path)",
        )
        .bind(&w_id)
        .bind(&kinds)
        .bind(&paths)
        .fetch_all(&mut *tx)
        .await?
        .into_iter()
        .filter_map(|(k, p, s)| s.map(|s| ((k, p), s)))
        .collect();
    tx.commit().await?;

    for item in items.iter_mut() {
        item.summary = summaries
            .get(&(item.kind.clone(), item.path.clone()))
            .cloned();
    }
    for item in hidden_items.iter_mut() {
        item.summary = summaries
            .get(&(item.kind.clone(), item.path.clone()))
            .cloned();
    }

    Ok(Json(RecentRuns {
        window_hours: WINDOW_HOURS,
        capped,
        total_runs,
        failed_runs,
        failing_items,
        running_items,
        items,
        hidden_items,
    }))
}

#[derive(Deserialize)]
pub(crate) struct HiddenRunItems {
    items: Vec<HiddenRunItem>,
}

/// Hides items from the caller's "Recently run" panel in the workspace.
pub(crate) async fn hide_recent_run_items(
    authed: ApiAuthed,
    Extension(db): Extension<DB>,
    Path(w_id): Path<String>,
    Json(body): Json<HiddenRunItems>,
) -> Result<String> {
    if let Some(i) = body
        .items
        .iter()
        .find(|i| !matches!(i.kind.as_str(), "script" | "flow" | "agent"))
    {
        return Err(Error::BadRequest(format!(
            "unknown item kind `{}`: expected script, flow or agent",
            i.kind
        )));
    }
    if body.items.iter().any(|i| i.path.chars().count() > 255) {
        return Err(Error::BadRequest(
            "item path is longer than 255 characters".to_string(),
        ));
    }
    let (kinds, paths): (Vec<String>, Vec<String>) =
        body.items.into_iter().map(|i| (i.kind, i.path)).unzip();
    sqlx::query(
        "INSERT INTO recent_run_hidden_item (workspace_id, email, kind, path)
         SELECT $1, $2, p.kind, p.path FROM unnest($3::text[], $4::text[]) AS p(kind, path)
         ON CONFLICT DO NOTHING",
    )
    .bind(&w_id)
    .bind(&authed.email)
    .bind(&kinds)
    .bind(&paths)
    .execute(&db)
    .await?;
    Ok("hidden".to_string())
}

/// Brings items back to the caller's "Recently run" panel in the workspace.
pub(crate) async fn unhide_recent_run_items(
    authed: ApiAuthed,
    Extension(db): Extension<DB>,
    Path(w_id): Path<String>,
    Json(body): Json<HiddenRunItems>,
) -> Result<String> {
    let (kinds, paths): (Vec<String>, Vec<String>) =
        body.items.into_iter().map(|i| (i.kind, i.path)).unzip();
    sqlx::query(
        "DELETE FROM recent_run_hidden_item h
         USING unnest($3::text[], $4::text[]) AS p(kind, path)
         WHERE h.workspace_id = $1 AND h.email = $2 AND h.kind = p.kind AND h.path = p.path",
    )
    .bind(&w_id)
    .bind(&authed.email)
    .bind(&kinds)
    .bind(&paths)
    .execute(&db)
    .await?;
    Ok("unhidden".to_string())
}
