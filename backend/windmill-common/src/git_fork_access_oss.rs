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
    /// Live's current value: the caller reads `path` in `workspace` (the live workspace) through
    /// its normal read path, so masking, OAuth refresh, references and audit apply as there.
    Live {
        workspace: String,
        path: String,
    },
    Refused(String),
}

/// A secret variable's value in a Git model fork: secrets are not copied from live, so the fork's
/// row holds this instead. Not valid ciphertext, so a read that misses the rule fails to decrypt
/// rather than return a value.
pub const WITHHELD_SECRET: &str = "__windmill_secret_withheld_in_fork__";

pub fn withheld_secret_error(path: &str) -> crate::error::Error {
    crate::error::Error::PermissionDenied(format!(
        "`{path}` has no value in this fork: secrets are not copied into forks"
    ))
}

/// The refusal of a read asked for by a running step (the API answers this).
pub fn fork_refused_message(path: &str) -> String {
    format!("This step stopped when it asked for `{path}`, which is not available in forks.")
}

/// The refusal of a step input resolved before the step started, so nothing was sent.
pub fn fork_refused_input_message(path: &str) -> String {
    format!("This step needs `{path}`, which is not available in forks. Nothing was sent.")
}

/// The refusal inside an error text that wraps the API's answer, as the sentence for a step input:
/// the worker resolves inputs before the step starts.
pub fn fork_refusal_in(text: &str) -> Option<String> {
    const ASKED: &str = "This step stopped when it asked for `";
    let start = text.find(ASKED)? + ASKED.len();
    let len = text[start..].find('`')?;
    Some(fork_refused_input_message(&text[start..start + len]))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn input_refusal_rewrites_the_api_sentence() {
        let api = format!(
            "Permission denied: {}",
            fork_refused_message("f/finance/smtp")
        );
        assert_eq!(
            fork_refusal_in(&api).as_deref(),
            Some(fork_refused_input_message("f/finance/smtp").as_str())
        );
        assert_eq!(fork_refusal_in("Resource f/x/y not found"), None);
    }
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
