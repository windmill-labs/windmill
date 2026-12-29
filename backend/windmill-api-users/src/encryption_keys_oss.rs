#[cfg(not(feature = "private"))]
pub fn service() -> axum::Router {
    axum::Router::new()
}
