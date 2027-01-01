#[cfg(all(feature = "enterprise", feature = "private"))]
#[allow(unused)]
pub use crate::git_model_connections_ee::*;

/// Without the enterprise build there are no model forks, so no connection is set for them.
#[cfg(not(all(feature = "enterprise", feature = "private")))]
pub fn workspaced_service() -> axum::Router {
    use axum::{routing::get, Json};
    axum::Router::new()
        .route("/", get(|| async { Json(serde_json::json!([])) }))
        .route(
            "/job/{job_id}",
            get(|| async { Json(serde_json::json!([])) }),
        )
}
