#[cfg(all(feature = "enterprise", feature = "private"))]
#[allow(unused)]
pub use crate::git_model_history_ee::*;

// Without the enterprise build the Git model is never on: history is the versions list alone, and
// the history and activity routes are mounted only by the enterprise Git model routes.
