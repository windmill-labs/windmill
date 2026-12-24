#[cfg(all(feature = "enterprise", feature = "private"))]
#[allow(unused)]
pub use crate::git_model_review_ee::*;

/// Without the enterprise build there are no model forks, so no review to poll.
#[cfg(not(all(feature = "enterprise", feature = "private")))]
pub fn spawn_review_poller(_db: &windmill_common::DB) {}
