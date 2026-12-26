#[cfg(all(feature = "enterprise", feature = "private"))]
#[allow(unused)]
pub use crate::git_model_merge_ee::*;

// Without the enterprise build there are no model forks, so no review to merge: the merge routes
// are mounted only by the enterprise review routes.
