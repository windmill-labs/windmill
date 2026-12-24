//! What a job in a Git model fork gets when it reads a resource or a secret variable: the live
//! workspace's "In forks" rule, applied at the read and never written into the fork.

#[cfg(all(feature = "enterprise", feature = "private"))]
#[allow(unused)]
pub use crate::git_fork_access_ee::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ForkItemKind {
    Resource,
    Variable,
}

impl ForkItemKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            ForkItemKind::Resource => "resource",
            ForkItemKind::Variable => "variable",
        }
    }
}

/// The job reading, taken from its authenticated token, never from a caller-supplied id.
#[derive(Debug, Clone, Copy)]
pub struct JobContext {
    pub job_id: uuid::Uuid,
}

#[derive(Debug, Clone)]
pub enum Override {
    /// Not a model fork, or not a read the rule covers: read as usual.
    NotAFork,
    /// The test value an admin set in live, to be resolved in the fork like the fork's own value.
    Value(serde_json::Value),
    /// Live's current value, its references already resolved in live.
    Live(serde_json::Value),
    Refused(String),
}

pub fn fork_refused_message(path: &str) -> String {
    format!("This step needs `{path}`, which is not available in forks. Nothing was sent.")
}

/// The refusal sentence inside an error text that wraps it (an API error body read by a worker).
pub fn fork_refusal_in(text: &str) -> Option<String> {
    let start = text.find("This step needs `")?;
    let rest = &text[start..];
    let end = rest.find("Nothing was sent.")? + "Nothing was sent.".len();
    Some(rest[..end].to_string())
}

#[cfg(not(all(feature = "enterprise", feature = "private")))]
pub async fn fork_override(
    _db: &crate::DB,
    _w_id: &str,
    _kind: ForkItemKind,
    _path: &str,
    _job: Option<JobContext>,
) -> crate::error::Result<Override> {
    Ok(Override::NotAFork)
}

/// Whether `w_id` is a Git model fork, for reads that cannot be applied one item at a time.
#[cfg(not(all(feature = "enterprise", feature = "private")))]
pub async fn is_model_fork(_db: &crate::DB, _w_id: &str) -> crate::error::Result<bool> {
    Ok(false)
}
