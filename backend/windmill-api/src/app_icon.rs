//! The icon an app's author picks for it: a Lucide icon on a color, or an uploaded image.

use axum::{
    body::Body,
    extract::{Extension, Path, Query},
    response::Response,
};
use base64::{engine::general_purpose::STANDARD as BASE64_STANDARD, Engine as _};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sha2::{Digest, Sha256};
use windmill_common::{
    db::UserDB,
    error::{Error, Result},
    utils::{not_found_if_none, StripPath},
};

use crate::{db::ApiAuthed, utils::check_scopes};

/// SVG is not one: the image is served from the API's own origin, where an SVG opened on its own
/// runs its scripts.
const IMAGE_TYPES: &[&str] = &["image/png", "image/jpeg", "image/webp"];
/// The editor lowers its encoding quality to fit (`MAX_ICON_DATA_URL_LENGTH` in `appIcon.ts`);
/// this bounds what any other client stores.
const MAX_IMAGE_DATA_URL_LEN: usize = 64 * 1024;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum AppIcon {
    Lucide {
        name: String,
        color: String,
    },
    /// `src` is a base64 data URL.
    Image {
        src: String,
    },
}

/// The `app.icon` and `app.icon_image` values for an icon, both `None` for no icon. `app.icon` is
/// what the app list returns: for an image, the hash its URL carries instead of the image.
pub fn icon_columns(icon: Option<&AppIcon>) -> Result<(Option<serde_json::Value>, Option<String>)> {
    match icon {
        None => Ok((None, None)),
        Some(AppIcon::Lucide { name, color }) => {
            let valid_name = !name.is_empty()
                && name.len() <= 64
                && name
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-');
            if !valid_name {
                return Err(Error::BadRequest(format!("Not a Lucide icon name: {name}")));
            }
            let valid_color = color.len() == 7
                && color.starts_with('#')
                && color[1..].bytes().all(|b| b.is_ascii_hexdigit());
            if !valid_color {
                return Err(Error::BadRequest(format!(
                    "Icon color must be #rrggbb, got {color}"
                )));
            }
            Ok((
                Some(json!({ "kind": "lucide", "name": name, "color": color })),
                None,
            ))
        }
        Some(AppIcon::Image { src }) => {
            if src.len() > MAX_IMAGE_DATA_URL_LEN {
                return Err(Error::BadRequest(format!(
                    "Icon image is over {} KB",
                    MAX_IMAGE_DATA_URL_LEN / 1024
                )));
            }
            decode_image(src)?;
            let hash = hex::encode(&Sha256::digest(src.as_bytes())[..8]);
            Ok((
                Some(json!({ "kind": "image", "hash": hash })),
                Some(src.clone()),
            ))
        }
    }
}

fn decode_image(src: &str) -> Result<(&str, Vec<u8>)> {
    let invalid =
        || Error::BadRequest("Icon image must be a base64 PNG, JPEG or WebP data URL".to_string());
    let (header, data) = src
        .strip_prefix("data:")
        .and_then(|s| s.split_once(','))
        .ok_or_else(invalid)?;
    let content_type = header
        .strip_suffix(";base64")
        .filter(|t| IMAGE_TYPES.contains(t))
        .ok_or_else(invalid)?;
    let bytes = BASE64_STANDARD.decode(data).map_err(|_| invalid())?;
    Ok((content_type, bytes))
}

#[derive(Deserialize)]
pub struct IconQuery {
    /// The hash the app list returns for the image.
    v: Option<String>,
}

/// An app's uploaded icon image. A URL carrying the image's current hash names that one image, so
/// the browser keeps it; any other URL is revalidated on every load.
pub async fn get_app_icon(
    authed: ApiAuthed,
    Extension(user_db): Extension<UserDB>,
    Path((w_id, path)): Path<(String, StripPath)>,
    Query(query): Query<IconQuery>,
) -> Result<Response> {
    let path = path.to_path();
    check_scopes(&authed, || format!("apps:read:{}", path))?;
    let mut tx = user_db.begin(&authed).await?;
    let row = sqlx::query!(
        "SELECT icon->>'hash' AS hash, icon_image FROM app WHERE path = $1 AND workspace_id = $2",
        path,
        &w_id
    )
    .fetch_optional(&mut *tx)
    .await?;
    tx.commit().await?;
    let (hash, src) = row.map(|r| (r.hash, r.icon_image)).unwrap_or_default();
    let src = not_found_if_none(src, "App icon", path)?;
    let (content_type, bytes) = decode_image(&src)?;
    let cache = if query.v.is_some() && query.v == hash {
        "private, max-age=31536000, immutable"
    } else {
        "private, no-cache"
    };
    Response::builder()
        .header(http::header::CONTENT_TYPE, content_type)
        .header(http::header::CACHE_CONTROL, cache)
        .header("X-Content-Type-Options", "nosniff")
        .body(Body::from(bytes))
        .map_err(|e| Error::internal_err(e.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stores_only_raster_data_urls() {
        let image = |src: &str| icon_columns(Some(&AppIcon::Image { src: src.to_string() }));
        assert!(image("data:image/svg+xml;base64,PHN2Zy8+").is_err());
        assert!(image("https://example.com/icon.png").is_err());
        let (icon, stored) = image("data:image/png;base64,iVBORw0KGgo=").unwrap();
        assert_eq!(icon.unwrap()["kind"], "image");
        assert_eq!(
            stored.as_deref(),
            Some("data:image/png;base64,iVBORw0KGgo=")
        );
    }
}
