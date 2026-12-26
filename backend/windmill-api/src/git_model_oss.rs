#[cfg(all(feature = "enterprise", feature = "private"))]
#[allow(unused)]
pub use crate::git_model_ee::*;

/// Without the enterprise build the Git model is never on: every workspace reads as off.
#[cfg(not(all(feature = "enterprise", feature = "private")))]
pub fn workspaced_service() -> axum::Router {
    use axum::{routing::get, Json};
    axum::Router::new().route(
        "/",
        get(|| async {
            Json(serde_json::json!({ "enabled": false, "repository": null, "fork": null }))
        }),
    )
}
