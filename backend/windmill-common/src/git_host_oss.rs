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

/// The repository resource and branch of `w_id` when it is a fork made by the Git model.
pub async fn git_model_fork_branch(db: &DB, w_id: &str) -> Result<Option<(String, String)>> {
    Ok(sqlx::query_as::<_, (String, String)>(
        "SELECT repo_resource_path, branch FROM git_fork WHERE fork_workspace_id = $1",
    )
    .bind(w_id)
    .fetch_optional(db)
    .await?)
}
