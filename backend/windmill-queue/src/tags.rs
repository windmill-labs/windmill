use sqlx::{Pool, Postgres};
use windmill_common::error::Error;
use windmill_common::worker::{
    dedicated_worker_tag, dev_workspace_tag_suffix, expand_dedicated_workers,
    is_hashed_dedicated_worker_tag, is_isolated_workspace, with_dev_workspace_suffix,
    WorkspacedPath, DEFAULT_TAGS_PER_WORKSPACE, DEFAULT_TAGS_WORKSPACES, DEV_WORKSPACE_TAG_SUFFIX,
    FORK_WORKSPACE_TAG_APPEND_FORK_SUFFIX, MAX_TAG_LEN, WORKER_SERVES_DEV_WORKSPACES,
};
use windmill_common::workspaces::WM_FORK_PREFIX;

const FORK_PARENT_CACHE_TTL_SECS: u64 = 300;

#[derive(Clone)]
struct TagWorkspace {
    /// The workspace id embedded in this workspace's tags.
    id: String,
    /// Whether the `-fork` suffix may apply: the workspace shares an ancestor's id, or carries the
    /// generated prefix itself.
    is_fork: bool,
    /// Whether the workspace's jobs run on the workers serving dev workspaces: it has a parent,
    /// or carries the generated prefix (a fork orphaned by its parent's deletion stays a fork).
    /// `None` when the lookup failed.
    is_dev: Option<bool>,
    /// Whether a dev workspace is on the ancestor chain, the workspace itself included. A fork
    /// orphaned by its parent's deletion counts as one, and so does an archived ancestor with a
    /// parent: archiving a dev workspace clears its flag, so neither shows what the lineage was.
    in_dev_lineage: bool,
}

impl TagWorkspace {
    /// Whether its jobs go to the workers serving dev workspaces, `None` when the lookup failed.
    fn is_isolated(&self) -> Option<bool> {
        self.is_dev
            .map(|is_dev| is_isolated_workspace(is_dev, self.in_dev_lineage))
    }
}

lazy_static::lazy_static! {
    // Cache of workspace id -> (resolved tag workspace, cached_at).
    // The resolution depends on the whole ancestor chain, so attach/detach of a dev workspace
    // invalidates the mutated workspace AND its descendants; a parentless result is still cached
    // briefly so non-forks (the common case) do not hammer the DB.
    static ref FORK_PARENT_CACHE: quick_cache::sync::Cache<String, (TagWorkspace, std::time::Instant)> =
        quick_cache::sync::Cache::new(5000);
}

/// Channel on which a lineage change is broadcast to every server and worker process.
pub const FORK_LINEAGE_CHANGE_CHANNEL: &str = "notify_fork_lineage_change";

/// Payload meaning "drop every entry". A change to the shape of the tree invalidates an unbounded
/// set of descendants, which is not worth enumerating; a change to what a single id denotes is.
const CLEAR_ALL: &str = "*";

/// Drop the lineage-derived caches of one workspace id in THIS process only: the tag workspace
/// here, and the root workspace a job reads as `WM_ROOT_WORKSPACE`. Both answer a walk up the
/// ancestor chain, so every mutation invalidating one invalidates the other, and both are swept
/// together rather than through parallel call sites. Resolution walks ancestors, so a mutation
/// also invalidates every descendant; sweep them here as well. Replicas need a broadcast to match:
/// [`notify_fork_lineage_reset`] when a subtree moved (attach, detach, archive, rename, a delete
/// that orphans), or [`notify_fork_lineage_change`] when a single id changed what it denotes.
pub fn invalidate_fork_parent_cache(workspace_id: &str) {
    FORK_PARENT_CACHE.remove(workspace_id);
    windmill_common::workspaces::invalidate_root_workspace_cache(workspace_id);
    windmill_common::fork_storage::invalidate_fork_storage_keys_cache(workspace_id);
}

/// Apply a broadcast lineage change to this process's caches. The object storage key mapping is
/// among them: a replica keeping a recreated fork's old mapping would write the wrong keys.
pub fn apply_fork_lineage_change(payload: &str) {
    if payload == CLEAR_ALL {
        FORK_PARENT_CACHE.clear();
        windmill_common::workspaces::clear_root_workspace_cache();
        windmill_common::fork_storage::clear_fork_storage_keys_cache();
    } else {
        FORK_PARENT_CACHE.remove(payload);
        windmill_common::workspaces::invalidate_root_workspace_cache(payload);
        windmill_common::fork_storage::invalidate_fork_storage_keys_cache(payload);
    }
}

/// Broadcast that one workspace id now denotes something else, so every process drops just that
/// entry. Ids are reclaimable, so a deleted fork's mapping must not outlive it: the id can be
/// claimed again under a different parent well inside the cache TTL.
pub async fn notify_fork_lineage_change<'e>(
    executor: impl sqlx::Executor<'e, Database = Postgres>,
    workspace_id: &str,
) -> Result<(), sqlx::Error> {
    broadcast(executor, workspace_id).await
}

/// Broadcast that the shape of the tree changed, so every process drops every entry. Used where a
/// mutation moves an unbounded set of descendants; these are rare admin actions.
pub async fn notify_fork_lineage_reset<'e>(
    executor: impl sqlx::Executor<'e, Database = Postgres>,
) -> Result<(), sqlx::Error> {
    broadcast(executor, CLEAR_ALL).await
}

/// Called after the mutation commits, alongside the local invalidation: a lost event only means
/// replicas wait out the cache TTL, which is what they did before the broadcast existed.
async fn broadcast<'e>(
    executor: impl sqlx::Executor<'e, Database = Postgres>,
    payload: &str,
) -> Result<(), sqlx::Error> {
    sqlx::query("INSERT INTO notify_event (channel, payload) VALUES ($1, $2)")
        .bind(FORK_LINEAGE_CHANGE_CHANNEL)
        .bind(payload)
        .execute(executor)
        .await?;
    Ok(())
}

/// The workspace id embedded in a job's tags, for both the default `{lang}-{ws}` tags and explicit
/// tags containing `$workspace`.
///
/// Resolves to the nearest ancestor (possibly the workspace itself) whose id an admin would
/// actually provision workers for. An ephemeral fork is skipped: forks are created and destroyed
/// continuously under generated `wm-fork-*` ids, so a fork-scoped tag would never be served. A dev
/// workspace stops the walk and keeps its own id — it is long-lived and may have had its own
/// workers before it was attached — unless it too carries the generated prefix.
///
/// Unauthenticated helper: reads workspace hierarchy for any `workspace_id`, so callers must
/// already be authorized for that workspace (or run in trusted server-side code).
pub async fn tag_workspace_id(workspace_id: &str, db: &Pool<Postgres>) -> String {
    lookup_tag_workspace(workspace_id, db).await.id
}

/// Returns `Some(effective_workspace_tag_id)` if jobs of `workspace_id` should use workspace-
/// specific default tags. Returns `None` when default (non-workspaced) tags should be used.
///
/// The id is [`tag_workspace_id`], optionally suffixed with `-fork` (controlled by the
/// `FORK_WORKSPACE_TAG_APPEND_FORK_SUFFIX` instance setting) so admins can route fork jobs to
/// dedicated workers.
pub async fn per_workspace_tag(workspace_id: &str, db: &Pool<Postgres>) -> Option<String> {
    // Fast path: global toggle off -> no workspacing at all.
    if !DEFAULT_TAGS_PER_WORKSPACE.load(std::sync::atomic::Ordering::Relaxed) {
        return None;
    }

    let resolved = lookup_tag_workspace(workspace_id, db).await;

    // Whitelist check is against the resolved id so that including a workspace in the whitelist
    // transparently covers every fork that borrows its id.
    let per_workspace_workspaces = DEFAULT_TAGS_WORKSPACES.load();
    let whitelisted = per_workspace_workspaces.is_none()
        || (**per_workspace_workspaces)
            .as_ref()
            .unwrap()
            .contains(&resolved.id);

    if !whitelisted {
        return None;
    }

    // Only meaningful for workspaces sharing an ancestor's id: the suffix is what separates their
    // jobs from that ancestor's own (e.g. `python3-{parent_id}-fork`).
    let append_fork_suffix = resolved.is_fork
        && FORK_WORKSPACE_TAG_APPEND_FORK_SUFFIX.load(std::sync::atomic::Ordering::Relaxed);

    Some(if append_fork_suffix {
        format!("{}-fork", resolved.id)
    } else {
        resolved.id
    })
}

/// `tag`, fully resolved, as a job of `workspace_id` is queued on it: suffixed with the dev
/// workspace tag suffix when isolation is on and the workspace is a dev workspace or a fork, so
/// only the worker groups serving dev workspaces pick it up. A tag no group serves leaves the job
/// queued; it never falls back to the unsuffixed tag. Dedicated worker tags are exempt: they
/// already name the workspace and an admin places each dedicated worker by hand.
pub async fn apply_dev_workspace_suffix(
    tag: String,
    workspace_id: &str,
    db: &Pool<Postgres>,
) -> Result<String, Error> {
    let Some(suffix) = dev_workspace_suffix_for(workspace_id, db).await? else {
        return Ok(tag);
    };
    if is_dedicated_worker_tag_of(workspace_id, &tag, db).await? {
        return Ok(tag);
    }
    let suffixed = with_dev_workspace_suffix(&tag, &suffix);
    if suffixed.len() > MAX_TAG_LEN {
        return Err(Error::BadRequest(format!(
            "tag {tag} of a dev workspace job would be {suffixed} once suffixed with {suffix}, \
             longer than the {MAX_TAG_LEN} characters a job tag holds"
        )));
    }
    Ok(suffixed)
}

/// Whether `tag` is a dedicated worker tag of `workspace_id`. A hashed one keeps only a prefix of
/// the workspace id, which another workspace may share, so it counts only when a worker group's
/// dedicated config for this workspace produces it.
async fn is_dedicated_worker_tag_of(
    workspace_id: &str,
    tag: &str,
    db: &Pool<Postgres>,
) -> Result<bool, Error> {
    if tag.starts_with(&format!("{workspace_id}:")) {
        return Ok(true);
    }
    if !is_hashed_dedicated_worker_tag(tag) {
        return Ok(false);
    }
    let configs = sqlx::query_scalar!("SELECT config FROM config WHERE name LIKE 'worker\\_\\_%'")
        .fetch_all(db)
        .await?;
    let of_workspace = |entry: &serde_json::Value| {
        let (ws, path) = entry.as_str()?.split_once(':')?;
        (ws == workspace_id).then(|| WorkspacedPath::dedicated(ws, path))
    };
    let mut single = vec![];
    let mut many = vec![];
    for config in configs.into_iter().flatten() {
        single.extend(config.get("dedicated_worker").and_then(of_workspace));
        if let Some(entries) = config.get("dedicated_workers").and_then(|v| v.as_array()) {
            many.extend(entries.iter().filter_map(of_workspace));
        }
    }
    // Only the list takes patterns, as in `load_worker_config`.
    many = expand_dedicated_workers(db, &many).await?;
    Ok(single
        .iter()
        .chain(many.iter())
        .any(|wp| dedicated_worker_tag(&wp.workspace_id, &wp.path) == tag))
}

/// Gives `new_id` the lineage of `old_id` before a rename commits: the rename re-pushes the
/// workspace's schedules in its own transaction, where the new row is not yet visible to the
/// lookup, and a job queued then would keep a tag resolved without its parent for good.
pub async fn carry_lineage_over_rename(
    old_id: &str,
    new_id: &str,
    db: &Pool<Postgres>,
) -> Result<(), Error> {
    let old = lookup_tag_workspace(old_id, db).await;
    if old.is_dev.is_none() {
        return Err(Error::internal_err(format!(
            "could not resolve the lineage of {old_id}"
        )));
    }
    let new = TagWorkspace {
        id: if old.id == old_id {
            new_id.to_string()
        } else {
            old.id
        },
        ..old
    };
    FORK_PARENT_CACHE.insert(new_id.to_string(), (new, std::time::Instant::now()));
    Ok(())
}

/// The suffix to strip from a flow job's tag to compare it with the generic flow tags: that of a
/// dev workspace's flow, isolation on or off, so a flow started before isolation was turned off
/// still routes its steps by their own tags.
pub async fn dev_flow_tag_suffix(
    workspace_id: &str,
    flow_tag: &str,
    db: &Pool<Postgres>,
) -> Result<Option<String>, Error> {
    let suffix = DEV_WORKSPACE_TAG_SUFFIX.load();
    if !flow_tag.ends_with(suffix.as_str()) {
        return Ok(None);
    }
    match lookup_tag_workspace(workspace_id, db).await.is_dev {
        Some(true) => Ok(Some(suffix.to_string())),
        Some(false) => Ok(None),
        None => Err(Error::internal_err(format!(
            "could not resolve whether {workspace_id} is a dev workspace"
        ))),
    }
}

/// The suffix the jobs of `workspace_id` are queued with: `Some` while isolation is on and the
/// workspace is a dev workspace or a fork, unless it is a fork of a non-dev workspace and the
/// instance does not isolate those. A lineage that cannot be read is an error rather than
/// a guess, as either guess queues a job on the wrong pool for good.
pub async fn dev_workspace_suffix_for(
    workspace_id: &str,
    db: &Pool<Postgres>,
) -> Result<Option<String>, Error> {
    let Some(suffix) = dev_workspace_tag_suffix() else {
        return Ok(None);
    };
    match lookup_tag_workspace(workspace_id, db).await.is_isolated() {
        Some(true) => Ok(Some(suffix)),
        Some(false) => Ok(None),
        None => Err(Error::internal_err(format!(
            "could not resolve whether {workspace_id} is a dev workspace, which decides the \
             workers its jobs run on"
        ))),
    }
}

/// Refuses running code of `workspace_id` in this process, as the inline routes do, when its
/// jobs are isolated on dev workers and this process's group does not serve dev workspaces.
pub async fn check_inline_run_allowed(
    workspace_id: &str,
    db: &Pool<Postgres>,
) -> Result<(), Error> {
    windmill_common::workspaces::check_free_jobs_not_paused(db, workspace_id).await?;
    if dev_workspace_suffix_for(workspace_id, db).await?.is_some()
        && !WORKER_SERVES_DEV_WORKSPACES.load(std::sync::atomic::Ordering::Relaxed)
    {
        return Err(Error::BadRequest(format!(
            "{workspace_id} is a dev workspace or a fork, whose code runs only on worker groups \
             serving dev workspaces, and this worker's group does not: run it as a job instead"
        )));
    }
    Ok(())
}

/// Backed by a short-TTL cache to avoid a DB round-trip per job push. A transient DB error resolves
/// to the workspace's own id for this call but is NOT cached, so the next push retries instead of
/// misrouting for the whole TTL. Whether the workspace is dev is then unknown.
async fn lookup_tag_workspace(workspace_id: &str, db: &Pool<Postgres>) -> TagWorkspace {
    if let Some((resolved, cached_at)) = FORK_PARENT_CACHE.get(workspace_id) {
        if cached_at.elapsed().as_secs() < FORK_PARENT_CACHE_TTL_SECS {
            return resolved;
        }
    }

    // Walk up to the first ancestor that keeps its own id: a root, or a dev workspace that is not
    // itself under a generated fork id. The depth bound mirrors the other chain walkers as a
    // cycle-safety backstop. A `wm-fork-` workspace orphaned by `ON DELETE SET NULL` has no parent
    // left to borrow from, so it ends the walk on itself.
    let resolved = match sqlx::query!(
        r#"
            WITH RECURSIVE chain AS (
                SELECT id, parent_workspace_id, is_dev_workspace, deleted, 0 AS depth
                FROM workspace WHERE id = $1
                UNION ALL
                SELECT w.id, w.parent_workspace_id, w.is_dev_workspace, w.deleted, chain.depth + 1
                FROM workspace w
                JOIN chain ON w.id = chain.parent_workspace_id
                WHERE chain.depth < 20
            )
            SELECT
                (SELECT id FROM chain
                 WHERE parent_workspace_id IS NULL
                    OR (is_dev_workspace AND id NOT LIKE 'wm-fork-%')
                 ORDER BY depth LIMIT 1) AS id,
                (SELECT parent_workspace_id IS NOT NULL FROM chain WHERE depth = 0) AS has_parent,
                (SELECT bool_or(is_dev_workspace
                                OR (parent_workspace_id IS NULL AND id LIKE 'wm-fork-%')
                                OR (deleted AND parent_workspace_id IS NOT NULL))
                 FROM chain) AS in_dev_lineage
        "#,
        workspace_id
    )
    .fetch_one(db)
    .await
    {
        Ok(row) => match row.id {
            Some(id) => TagWorkspace {
                is_fork: id != workspace_id || workspace_id.starts_with(WM_FORK_PREFIX),
                is_dev: Some(
                    row.has_parent == Some(true) || workspace_id.starts_with(WM_FORK_PREFIX),
                ),
                in_dev_lineage: row.in_dev_lineage != Some(false),
                id,
            },
            // No id means the workspace does not exist yet, or its chain is broken: both are "we
            // cannot resolve this", so fall back to its own id for this call WITHOUT caching.
            // Caching it would pin a fork to its own unserved id for the whole TTL — a rename
            // resolves the new id before the row lands, and every job pushed until the TTL
            // expires would queue.
            None => {
                return TagWorkspace {
                    id: workspace_id.to_string(),
                    is_fork: workspace_id.starts_with(WM_FORK_PREFIX),
                    is_dev: Some(
                        row.has_parent == Some(true) || workspace_id.starts_with(WM_FORK_PREFIX),
                    ),
                    in_dev_lineage: true,
                }
            }
        },
        Err(e) => {
            tracing::warn!("failed to resolve tag workspace for {workspace_id}: {e:#}");
            return TagWorkspace {
                id: workspace_id.to_string(),
                is_fork: workspace_id.starts_with(WM_FORK_PREFIX),
                is_dev: None,
                in_dev_lineage: true,
            };
        }
    };

    FORK_PARENT_CACHE.insert(
        workspace_id.to_string(),
        (resolved.clone(), std::time::Instant::now()),
    );
    resolved
}
