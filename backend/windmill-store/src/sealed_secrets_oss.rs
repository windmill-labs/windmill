#[cfg(not(feature = "private"))]
use windmill_common::{
    error::{Error, Result},
    sealed_secrets::SealedShare,
};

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
    _shares: Option<&[SealedShare]>,
    _authed: &windmill_api_auth::ApiAuthed,
) -> Result<()> {
    Err(Error::BadRequest(
        "Sealed secrets are an enterprise feature".to_string(),
    ))
}
