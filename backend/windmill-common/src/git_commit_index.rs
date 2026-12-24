//! The Git model's commit index and its record of exchanges with the repository. The index is a
//! cache of Git, written when Windmill already knows a commit (a fork's deploy saved, a merge, a
//! commit read from a pull request); history reads it, so it works while the host is down.

use crate::{error::Result, DB};
use sqlx::{Acquire, PgConnection};

#[derive(Debug, Clone)]
pub struct IndexedCommit {
    pub sha: String,
    pub parents: Vec<String>,
    pub author_name: String,
    pub author_email: Option<String>,
    pub windmill_user: Option<String>,
    pub committed_at: chrono::DateTime<chrono::Utc>,
    pub message: String,
    pub pr_number: Option<i64>,
    /// `commit` or `merge`.
    pub kind: &'static str,
    pub approved_by: Vec<String>,
    pub merge_sha: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct IndexedItem {
    pub kind: String,
    pub path: String,
    /// `added`, `modified` or `deleted`.
    pub change: &'static str,
    pub version_id: Option<i64>,
}

/// A host's RFC 3339 commit date, now when it has none.
pub fn commit_date(d: Option<&str>) -> chrono::DateTime<chrono::Utc> {
    d.and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok())
        .map(|t| t.with_timezone(&chrono::Utc))
        .unwrap_or_else(chrono::Utc::now)
}

/// An item kind as the index stores it: the Git sync path type, `raw app` spelled `raw_app`.
pub fn item_kind(kind: &str) -> String {
    kind.trim().replace(' ', "_")
}

/// The items a commit's files belong to, from GitHub's file statuses: an item is added or
/// deleted only when every one of its files was.
pub fn items_of_files(files: &[(String, String)]) -> Vec<IndexedItem> {
    let mut out: Vec<(IndexedItem, bool, bool)> = vec![];
    for (file, status) in files {
        let (kind, path, _) = crate::git_item_paths::item_of_path(file);
        if kind == "file" {
            continue;
        }
        let kind = item_kind(&kind);
        let (added, removed) = (status == "added", status == "removed");
        match out
            .iter_mut()
            .find(|(i, _, _)| i.kind == kind && i.path == path)
        {
            Some((_, a, r)) => {
                *a &= added;
                *r &= removed;
            }
            None => out.push((
                IndexedItem { kind, path, change: "modified", version_id: None },
                added,
                removed,
            )),
        }
    }
    out.into_iter()
        .map(|(mut i, added, removed)| {
            i.change = if added {
                "added"
            } else if removed {
                "deleted"
            } else {
                "modified"
            };
            i
        })
        .collect()
}

/// Writes `c` and its items. An existing row is replaced only with `replace`: Windmill's own
/// record of a commit (who deployed it) wins over what a poll read of it.
pub async fn index_commit(
    conn: &mut PgConnection,
    w_id: &str,
    c: &IndexedCommit,
    items: &[IndexedItem],
    replace: bool,
) -> Result<()> {
    let conflict = if replace {
        "DO UPDATE SET parents = EXCLUDED.parents, author_name = EXCLUDED.author_name,
             author_email = EXCLUDED.author_email, windmill_user = EXCLUDED.windmill_user,
             committed_at = EXCLUDED.committed_at, message = EXCLUDED.message,
             pr_number = COALESCE(EXCLUDED.pr_number, git_commit.pr_number), kind = EXCLUDED.kind,
             approved_by = EXCLUDED.approved_by,
             merge_sha = COALESCE(EXCLUDED.merge_sha, git_commit.merge_sha)"
    } else {
        "DO NOTHING"
    };
    // One transaction: a commit row without its items would count as known and never be read
    // again.
    let mut tx = conn.begin().await?;
    let written = sqlx::query(&format!(
        "INSERT INTO git_commit (workspace_id, sha, parents, author_name, author_email,
             windmill_user, committed_at, message, pr_number, kind, approved_by, merge_sha)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12)
         ON CONFLICT (workspace_id, sha) {conflict}"
    ))
    .bind(w_id)
    .bind(&c.sha)
    .bind(&c.parents)
    .bind(&c.author_name)
    .bind(&c.author_email)
    .bind(&c.windmill_user)
    .bind(c.committed_at)
    .bind(&c.message)
    .bind(c.pr_number)
    .bind(c.kind)
    .bind(&c.approved_by)
    .bind(&c.merge_sha)
    .execute(&mut *tx)
    .await?
    .rows_affected();
    if written == 0 {
        return Ok(());
    }
    sqlx::query("DELETE FROM git_commit_item WHERE workspace_id = $1 AND sha = $2")
        .bind(w_id)
        .bind(&c.sha)
        .execute(&mut *tx)
        .await?;
    sqlx::query(
        "INSERT INTO git_commit_item (workspace_id, sha, kind, path, change, version_id)
         SELECT $1, $2, k, p, ch, v FROM unnest($3::text[], $4::text[], $5::text[], $6::bigint[])
             AS t(k, p, ch, v)
         ON CONFLICT DO NOTHING",
    )
    .bind(w_id)
    .bind(&c.sha)
    .bind(items.iter().map(|i| i.kind.clone()).collect::<Vec<_>>())
    .bind(items.iter().map(|i| i.path.clone()).collect::<Vec<_>>())
    .bind(
        items
            .iter()
            .map(|i| i.change.to_string())
            .collect::<Vec<_>>(),
    )
    .bind(items.iter().map(|i| i.version_id).collect::<Vec<_>>())
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(())
}

/// The exchanges of the forks in the CTE `scope_forks(fork_workspace_id)` that live in the
/// fork's own rows, which go when the fork is deleted. Columns: at, kind, ok, error, actor_email,
/// fork, items, sha, pr_number, branch, job_id, detail, key (unique, the sort's tiebreaker).
pub const FORK_EVENTS: &str = "
    SELECT f.created_at AS at, 'fork_created'::text AS kind, true AS ok, NULL::text AS error,
        f.created_by::text AS actor_email, f.fork_workspace_id::text AS fork, '[]'::jsonb AS items,
        f.base_sha::text AS sha, NULL::bigint AS pr_number, f.branch::text AS branch,
        NULL::uuid AS job_id, f.title::text AS detail, 'f:' || f.fork_workspace_id AS key
    FROM git_fork f JOIN scope_forks s ON s.fork_workspace_id = f.fork_workspace_id
    UNION ALL
    SELECT p.updated_at, CASE p.state WHEN 'saved' THEN 'commit_saved'
            WHEN 'pending' THEN 'commit_pending' ELSE 'commit_superseded' END,
        true, NULL, p.author_email, p.workspace_id, p.items, p.sha, NULL, p.branch, p.job_id,
        split_part(p.message, E'\\n', 1), 'p:' || p.id
    FROM git_push p JOIN scope_forks s ON s.fork_workspace_id = p.workspace_id
    WHERE p.state <> 'failed'
    UNION ALL
    SELECT r.requested_at, 'pr_opened', true, NULL, r.requested_by_email, r.fork_workspace_id,
        '[]'::jsonb, NULL, r.pr_number, NULL, NULL, r.title, 'r:' || r.id
    FROM workspace_fork_deployment_request r
    JOIN scope_forks s ON s.fork_workspace_id = r.fork_workspace_id
    WHERE r.pr_number IS NOT NULL
    UNION ALL
    SELECT c.created_at,
        CASE WHEN c.host_author IS NOT NULL THEN 'comment_from_github' ELSE 'comment_to_github' END,
        true, NULL, NULLIF(c.author_email, ''), r.fork_workspace_id,
        CASE WHEN c.anchor_path IS NOT NULL
             THEN jsonb_build_array(jsonb_build_object('kind', c.anchor_kind, 'path', c.anchor_path))
             ELSE '[]'::jsonb END,
        NULL, r.pr_number, NULL, NULL,
        COALESCE('@' || c.host_author, c.author) || ': ' || left(c.body, 140), 'c:' || c.id
    FROM workspace_fork_deployment_request_comment c
    JOIN workspace_fork_deployment_request r ON r.id = c.request_id
    JOIN scope_forks s ON s.fork_workspace_id = r.fork_workspace_id
    WHERE c.host_id IS NOT NULL AND r.pr_number IS NOT NULL
    UNION ALL
    SELECT a.created_at,
        CASE WHEN a.source = 'host' THEN 'decision_from_github' ELSE 'decision_to_github' END,
        true, NULL, a.email, r.fork_workspace_id, '[]'::jsonb, a.head_sha, r.pr_number, NULL, NULL,
        a.state || COALESCE(' by @' || a.host_login, ''), 'a:' || a.id
    FROM workspace_fork_deployment_request_approval a
    JOIN workspace_fork_deployment_request r ON r.id = a.request_id
    JOIN scope_forks s ON s.fork_workspace_id = r.fork_workspace_id
    WHERE r.pr_number IS NOT NULL";

/// Copies the exchanges of Git model fork `fork` that its own rows record into `git_event`, in
/// the transaction that deletes those rows, so its activity outlives it. No-op for other
/// workspaces.
pub async fn copy_fork_activity(conn: &mut PgConnection, fork: &str) -> Result<()> {
    sqlx::query(&format!(
        "WITH scope_forks AS (
             SELECT fork_workspace_id, parent_workspace_id FROM git_fork
             WHERE fork_workspace_id = $1)
         INSERT INTO git_event (live_workspace_id, fork_workspace_id, kind, ok, error,
             actor_email, items, sha, pr_number, branch, job_id, detail, created_at, updated_at,
             copied)
         SELECT (SELECT parent_workspace_id FROM scope_forks), ev.fork, ev.kind, ev.ok, ev.error,
             ev.actor_email, ev.items, ev.sha, ev.pr_number, ev.branch, ev.job_id, ev.detail,
             ev.at, ev.at, true
         FROM ({FORK_EVENTS}) ev WHERE ev.at IS NOT NULL"
    ))
    .bind(fork)
    .execute(conn)
    .await?;
    Ok(())
}

/// `items` (`[{kind, path, ...}]`) with each item once, the first occurrence kept.
pub fn dedup_items(items: serde_json::Value) -> serde_json::Value {
    let serde_json::Value::Array(items) = items else {
        return serde_json::json!([]);
    };
    let mut seen = std::collections::HashSet::new();
    serde_json::Value::Array(
        items
            .into_iter()
            .filter(|i| {
                seen.insert((
                    i.get("kind")
                        .and_then(|k| k.as_str())
                        .unwrap_or("")
                        .to_string(),
                    i.get("path")
                        .and_then(|p| p.as_str())
                        .unwrap_or("")
                        .to_string(),
                ))
            })
            .collect(),
    )
}

/// The live workspace `w_id` belongs to under the Git model, with the fork when `w_id` is one.
pub async fn model_live_of(db: &DB, w_id: &str) -> Result<Option<(String, Option<String>)>> {
    if let Some(parent) = sqlx::query_scalar::<_, String>(
        "SELECT parent_workspace_id FROM git_fork WHERE fork_workspace_id = $1",
    )
    .bind(w_id)
    .fetch_optional(db)
    .await?
    {
        return Ok(Some((parent, Some(w_id.to_string()))));
    }
    let live: bool =
        sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM git_model WHERE workspace_id = $1)")
            .bind(w_id)
            .fetch_one(db)
            .await?;
    Ok(live.then(|| (w_id.to_string(), None)))
}

/// One exchange with the repository that no other row records.
#[derive(Debug, Clone, Default)]
pub struct GitEvent {
    pub live: String,
    pub fork: Option<String>,
    pub review_id: Option<i64>,
    pub kind: &'static str,
    pub ok: bool,
    pub error: Option<String>,
    pub actor_email: Option<String>,
    pub items: serde_json::Value,
    pub sha: Option<String>,
    pub pr_number: Option<i64>,
    pub branch: Option<String>,
    pub job_id: Option<uuid::Uuid>,
    pub detail: Option<String>,
}

/// Best effort: a lost event only leaves a gap on the activity page.
pub async fn record_git_event(db: &DB, e: GitEvent) {
    let items = dedup_items(e.items);
    if let Err(err) = sqlx::query(
        "INSERT INTO git_event (live_workspace_id, fork_workspace_id, review_id, kind, ok, error,
             actor_email, items, sha, pr_number, branch, job_id, detail)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13)",
    )
    .bind(&e.live)
    .bind(&e.fork)
    .bind(e.review_id)
    .bind(e.kind)
    .bind(e.ok)
    .bind(&e.error)
    .bind(&e.actor_email)
    .bind(&items)
    .bind(&e.sha)
    .bind(e.pr_number)
    .bind(&e.branch)
    .bind(e.job_id)
    .bind(&e.detail)
    .execute(db)
    .await
    {
        tracing::warn!(
            "git model: event {} of {} not recorded: {err:#}",
            e.kind,
            e.live
        );
    }
}

/// A failed read of review `review_id`: the first of a streak (`streak_start`) opens a row, the
/// next ones update it with their error, so a review failing for hours is one row.
pub async fn record_poll_failure(db: &DB, review_id: i64, streak_start: bool, error: &str) {
    let written = async {
        if !streak_start {
            let updated = sqlx::query(
                "UPDATE git_event SET error = $2, failures = failures + 1, updated_at = now()
                 WHERE id = (SELECT id FROM git_event WHERE review_id = $1 AND kind = 'poll_failed'
                             ORDER BY id DESC LIMIT 1)",
            )
            .bind(review_id)
            .bind(error)
            .execute(db)
            .await?
            .rows_affected();
            if updated > 0 {
                return Ok::<_, crate::error::Error>(());
            }
        }
        sqlx::query(
            "INSERT INTO git_event (live_workspace_id, fork_workspace_id, review_id, kind, ok,
                 error, pr_number)
             SELECT source_workspace_id, fork_workspace_id, id, 'poll_failed', false, $2, pr_number
             FROM workspace_fork_deployment_request WHERE id = $1",
        )
        .bind(review_id)
        .bind(error)
        .execute(db)
        .await?;
        Ok(())
    }
    .await;
    if let Err(e) = written {
        tracing::warn!("git model: failed read of review {review_id} not recorded: {e:#}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files_group_into_items() {
        let files = vec![
            ("f/x/a.ts".to_string(), "added".to_string()),
            ("f/x/a.script.yaml".to_string(), "added".to_string()),
            (
                "f/x/flow__flow/flow.yaml".to_string(),
                "modified".to_string(),
            ),
            (
                "f/x/flow__flow/b.inline_script.ts".to_string(),
                "added".to_string(),
            ),
            ("f/x/gone.ts".to_string(), "removed".to_string()),
            ("README.md".to_string(), "modified".to_string()),
        ];
        let items = items_of_files(&files);
        let got: Vec<(&str, &str, &str)> = items
            .iter()
            .map(|i| (i.kind.as_str(), i.path.as_str(), i.change))
            .collect();
        assert_eq!(
            got,
            vec![
                ("script", "f/x/a", "added"),
                ("flow", "f/x/flow", "modified"),
                ("script", "f/x/gone", "deleted"),
            ]
        );
    }
}
