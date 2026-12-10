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

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum AppIcon {
    Lucide {
        name: String,
        color: String,
    },
    /// A whole read and a new image carry `src`, a base64 data URL. The app list carries only
    /// `hash`, and a write carrying only `hash` keeps the image the app stores under it.
    Image {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        src: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        hash: Option<String>,
    },
}

impl AppIcon {
    /// An icon in either shape, or `None` for anything else (`asAppIcon` in `appIcon.ts`).
    pub fn from_value(value: &serde_json::Value) -> Option<Self> {
        match serde_json::from_value(value.clone()).ok()? {
            AppIcon::Image { src: None, hash: None } => None,
            icon => Some(icon),
        }
    }
}

/// The icon a draft gives its app, as JSON (`null` for none), from the draft's `icon` key. A draft
/// stores a removed icon as `null`, and one without the key predates icons and keeps the deployed
/// icon (`draftIcon` in `appIcon.ts`).
pub fn draft_icon(
    drafted: Option<&serde_json::Value>,
    deployed: Option<&serde_json::Value>,
) -> serde_json::Value {
    drafted
        .or(deployed)
        .and_then(AppIcon::from_value)
        .and_then(|icon| serde_json::to_value(icon).ok())
        .unwrap_or(serde_json::Value::Null)
}

/// An icon as a model reads it: an image's data URL, up to 64 KB of base64, becomes its hash,
/// which still tells two images apart.
pub fn icon_for_model(icon: &serde_json::Value) -> serde_json::Value {
    match AppIcon::from_value(icon) {
        Some(AppIcon::Image { src: Some(src), .. }) => {
            serde_json::json!({ "kind": "image", "hash": image_hash(&src) })
        }
        _ => icon.clone(),
    }
}

/// The icon a whole read returns, an image with its data URL, for a query that reads `app`.
pub const WHOLE_ICON_SQL: &str = "CASE WHEN app.icon->>'kind' = 'image' \
     THEN jsonb_build_object('kind', 'image', 'src', app.icon_image) ELSE app.icon END";

/// What a write sets `app.icon_image` to.
#[derive(Debug, PartialEq)]
pub enum IconImage {
    Set(String),
    Clear,
    /// Kept when the app switches to a Lucide icon, so it can switch back to the image by hash.
    Keep,
    /// The stored image, which must be the one this hash names (`check_stored_image`).
    Stored(String),
}

/// The `app.icon` and `app.icon_image` a write sets. `app.icon` is what the app list returns: for
/// an image, the hash its URL carries instead of the image.
pub fn icon_columns(icon: Option<&AppIcon>) -> Result<(Option<serde_json::Value>, IconImage)> {
    match icon {
        None => Ok((None, IconImage::Clear)),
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
                IconImage::Keep,
            ))
        }
        Some(AppIcon::Image { src: Some(src), .. }) => {
            if src.len() > MAX_IMAGE_DATA_URL_LEN {
                return Err(Error::BadRequest(format!(
                    "Icon image is over {} KB",
                    MAX_IMAGE_DATA_URL_LEN / 1024
                )));
            }
            check_image_side(&decode_image(src)?.1)?;
            Ok((
                Some(json!({ "kind": "image", "hash": image_hash(src) })),
                IconImage::Set(src.clone()),
            ))
        }
        Some(AppIcon::Image { src: None, hash: Some(hash) }) => Ok((
            Some(json!({ "kind": "image", "hash": hash })),
            IconImage::Stored(hash.clone()),
        )),
        Some(AppIcon::Image { src: None, hash: None }) => Err(Error::BadRequest(
            "An image icon needs its src or the hash of the stored image".to_string(),
        )),
    }
}

fn image_hash(src: &str) -> String {
    hex::encode(&Sha256::digest(src.as_bytes())[..8])
}

/// Refuses a write naming an image by a hash the app does not store.
pub async fn check_stored_image(
    tx: &mut sqlx::PgConnection,
    w_id: &str,
    path: &str,
    hash: &str,
) -> Result<()> {
    let stored: Option<String> =
        sqlx::query_scalar("SELECT icon_image FROM app WHERE path = $1 AND workspace_id = $2")
            .bind(path)
            .bind(w_id)
            .fetch_optional(&mut *tx)
            .await?
            .flatten();
    if stored.as_deref().map(image_hash).as_deref() != Some(hash) {
        return Err(Error::BadRequest(format!(
            "The app stores no icon image with hash {hash}; send the image as src"
        )));
    }
    Ok(())
}

/// The editor stores a 512 px square (`ICON_SIDE` in `appIcon.ts`).
const MAX_IMAGE_SIDE: usize = 1024;

/// Refuses an image whose header declares more than `MAX_IMAGE_SIDE` pixels a side. The icon PNG
/// route decodes it whole, and a few hundred bytes of WebP can declare 16383×16383, about 1 GB
/// decoded.
pub(crate) fn check_image_side(bytes: &[u8]) -> Result<()> {
    let size = imagesize::blob_size(bytes)
        .map_err(|_| Error::BadRequest("Could not read the icon image's size".to_string()))?;
    if size.width > MAX_IMAGE_SIDE || size.height > MAX_IMAGE_SIDE {
        return Err(Error::BadRequest(format!(
            "Icon image is over {MAX_IMAGE_SIDE} px a side, got {}×{}",
            size.width, size.height
        )));
    }
    Ok(())
}

pub(crate) fn decode_image(src: &str) -> Result<(&str, Vec<u8>)> {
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
        let image = |src: &str| {
            icon_columns(Some(&AppIcon::Image {
                src: Some(src.to_string()),
                hash: None,
            }))
        };
        assert!(image("data:image/svg+xml;base64,PHN2Zy8+").is_err());
        assert!(image("https://example.com/icon.png").is_err());
        // A header alone declaring 2000×2000: the PNG route would decode it at that size.
        assert!(image(
            "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAB9AAAAfQCAYAAACaOMR5AAAAAElFTkSuQmCC"
        )
        .is_err());
        let (icon, stored) = image(PIXEL_PNG).unwrap();
        assert_eq!(icon.unwrap()["kind"], "image");
        assert_eq!(stored, IconImage::Set(PIXEL_PNG.to_string()));
    }

    const PIXEL_PNG: &str = "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAAC0lEQVR4nGNgAAIAAAUAAXpeqz8AAAAASUVORK5CYII=";

    #[test]
    fn a_lucide_icon_keeps_the_stored_image_and_removal_clears_it() {
        let lucide = AppIcon::Lucide { name: "rocket".into(), color: "#e11d48".into() };
        assert_eq!(icon_columns(Some(&lucide)).unwrap().1, IconImage::Keep);
        assert_eq!(icon_columns(None).unwrap().1, IconImage::Clear);
    }

    #[test]
    fn a_model_reads_an_image_icon_by_its_hash() {
        let src = "data:image/png;base64,iVBORw0KGgo=";
        let read = icon_for_model(&serde_json::json!({ "kind": "image", "src": src }));
        assert_eq!(
            read,
            serde_json::json!({ "kind": "image", "hash": image_hash(src) })
        );
        let lucide = serde_json::json!({ "kind": "lucide", "name": "rocket", "color": "#e11d48" });
        assert_eq!(icon_for_model(&lucide), lucide);
    }
}
