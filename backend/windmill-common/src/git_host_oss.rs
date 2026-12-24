#[cfg(feature = "private")]
#[allow(unused)]
pub use crate::git_host_ee::*;

use crate::{error::Result, DB};

/// Without the enterprise build there are no model forks, so deleting one leaves nothing on a host.
#[cfg(not(all(feature = "private", feature = "enterprise")))]
pub struct ForkTeardown;

#[cfg(not(all(feature = "private", feature = "enterprise")))]
impl ForkTeardown {
    pub async fn run(self) {}
}

#[cfg(not(all(feature = "private", feature = "enterprise")))]
pub async fn git_model_fork_teardown(_db: &DB, _w_id: &str) -> Option<ForkTeardown> {
    None
}

/// Without the enterprise build there are no model forks to archive.
#[cfg(not(all(feature = "private", feature = "enterprise")))]
pub async fn git_model_fork_archived(_db: &DB, _w_id: &str, _delete_branch: bool) -> Result<()> {
    Ok(())
}

/// Git sync settings name a repository resource as `$res:<path>`, the Git model's tables store
/// `<path>`: compare the two only through this.
pub fn repo_resource_path(path: &str) -> &str {
    path.strip_prefix("$res:").unwrap_or(path)
}

/// The repository resource of `w_id` when the Git model is on for it.
///
/// Read through plain queries on every build: the guards that switch the automatic pull off and
/// keep a model fork's branch apart from `wm-fork/**` sit in code compiled without `private`.
pub async fn git_model_repo(db: &DB, w_id: &str) -> Result<Option<String>> {
    Ok(sqlx::query_scalar::<_, String>(
        "SELECT repo_resource_path FROM git_model WHERE workspace_id = $1",
    )
    .bind(w_id)
    .fetch_optional(db)
    .await?)
}

/// Whether any workspace has the Git model on. Each background pass of the model starts with
/// this and returns when false, so an instance without the model runs none of their queries.
pub async fn git_model_in_use(db: &DB) -> bool {
    match sqlx::query_scalar::<_, bool>("SELECT EXISTS(SELECT 1 FROM git_model)")
        .fetch_one(db)
        .await
    {
        Ok(on) => on,
        Err(e) => {
            tracing::error!("git model: could not read whether it is in use: {e:#}");
            false
        }
    }
}

/// Records, in the caller's transaction and after its write, a person's write of the resources
/// `paths` in a Git model fork, with the value the write left (none for a delete): a merge carries
/// a resource only through these. A job's write is never recorded. No-op outside model forks,
/// where the cached fork lookup of the reads spares the write its statement.
pub async fn record_fork_person_edit(
    db: &DB,
    conn: &mut sqlx::PgConnection,
    w_id: &str,
    paths: &[&str],
    job_id: Option<uuid::Uuid>,
    edited_by: &str,
) -> Result<()> {
    if job_id.is_some()
        || paths.is_empty()
        || !crate::git_fork_access_oss::is_model_fork(db, w_id).await?
    {
        return Ok(());
    }
    sqlx::query(
        "INSERT INTO git_fork_person_edit
             (workspace_id, path, edited_by, deleted, value, description, resource_type)
         SELECT f.fork_workspace_id, p.path, $3, r.path IS NULL, r.value, r.description,
                r.resource_type
         FROM git_fork f
         CROSS JOIN unnest($2::text[]) AS p(path)
         LEFT JOIN resource r ON r.workspace_id = f.fork_workspace_id AND r.path = p.path
         WHERE f.fork_workspace_id = $1 AND f.state = 'active'",
    )
    .bind(w_id)
    .bind(paths)
    .bind(edited_by)
    .execute(conn)
    .await?;
    Ok(())
}

/// The repository resource and branch of `w_id` when it is a fork made by the Git model.
pub async fn git_model_fork_branch(db: &DB, w_id: &str) -> Result<Option<(String, String)>> {
    Ok(sqlx::query_as::<_, (String, String)>(
        "SELECT repo_resource_path, branch FROM git_fork WHERE fork_workspace_id = $1",
    )
    .bind(w_id)
    .fetch_optional(db)
    .await?)
}
