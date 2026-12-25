#[cfg(not(feature = "private"))]
use windmill_common::error::{Error, Result};

#[cfg(not(feature = "private"))]
pub fn service() -> axum::Router {
    axum::Router::new()
}

#[cfg(not(feature = "private"))]
#[allow(clippy::too_many_arguments)]
pub async fn check_write(
    _tx: &mut sqlx::PgConnection,
    _w_id: &str,
    _path: &str,
    _old_value: Option<&str>,
    _new_value: &str,
    _is_secret: bool,
    _authed: &windmill_api_auth::ApiAuthed,
) -> Result<()> {
    Err(Error::BadRequest(
        "This build of Windmill does not support sealed secrets".to_string(),
    ))
}
