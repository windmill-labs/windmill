//! An app's icon as a PNG at a URL, and the web app manifest that installs the app with it.
//! Safari draws neither a tab icon nor an installed app's icon from an SVG or a `data:` URL.

use std::{collections::HashMap, sync::LazyLock};

use axum::{
    body::Body,
    extract::{Extension, Path, Query},
    response::Response,
};
use serde::Deserialize;
use serde_json::json;
use windmill_common::{
    db::UserDB,
    error::{Error, Result},
    utils::{not_found_if_none, StripPath},
};

use crate::{
    app_icon::{check_image_side, decode_image, AppIcon},
    db::ApiAuthed,
    utils::check_scopes,
};

/// 64 for a tab, 180 for `apple-touch-icon`, 192 and 512 for a manifest.
const SIZES: &[u32] = &[64, 180, 192, 512];

/// Name to glyph elements, from the lucide-svelte bundle the browser draws the icon with.
static LUCIDE_GLYPHS: LazyLock<HashMap<&'static str, &'static str>> = LazyLock::new(|| {
    let lines = include_str!("lucide_icons.gen.txt")
        .lines()
        .filter(|l| !l.starts_with('#'))
        .filter_map(|l| l.split_once('\t'));
    let mut glyphs: HashMap<_, _> = lines.clone().filter(|(_, g)| !g.starts_with('=')).collect();
    for (alias, target) in lines.filter_map(|(n, g)| Some((n, g.strip_prefix('=')?))) {
        if let Some(glyph) = glyphs.get(target).copied() {
            glyphs.insert(alias, glyph);
        }
    }
    glyphs
});

/// What the icon's URLs carry, so a URL names one drawing of it: the browser keeps the PNG at a
/// URL until the icon changes, and an installed app's icon follows its manifest. The frontend
/// derives the same value from the icon the app list returns (`appIconVersion` in `appIcon.ts`).
pub fn icon_version(icon: &AppIcon) -> Option<String> {
    match icon {
        AppIcon::Lucide { name, color } => {
            Some(format!("{name}.{}", color.trim_start_matches('#')))
        }
        AppIcon::Image { hash, .. } => hash.clone(),
    }
}

/// The icon on the badge's rounded square, as the frontend draws it (`lucideIconSvg` and
/// `roundedFaviconHref`): `rx` 14 of 64.
fn icon_svg(icon: &AppIcon, image_src: Option<&str>) -> Option<String> {
    const SQUARE: &str = r#"<rect width="64" height="64" rx="14""#;
    let inner = match icon {
        AppIcon::Lucide { name, color } => {
            let glyph = LUCIDE_GLYPHS.get(name.as_str())?;
            let valid_color = color.len() == 7
                && color.starts_with('#')
                && color[1..].bytes().all(|b| b.is_ascii_hexdigit());
            if !valid_color {
                return None;
            }
            format!(
                r##"{SQUARE} fill="{color}"/><svg x="12" y="12" width="40" height="40" viewBox="0 0 24 24" fill="none" stroke="#ffffff" stroke-width="2.25" stroke-linecap="round" stroke-linejoin="round">{glyph}</svg>"##
            )
        }
        AppIcon::Image { .. } => {
            // A stored data URL is base64 (`decode_image` in `app_icon.rs`), so it holds no quote.
            let src = image_src.filter(|s| !s.contains('"'))?;
            format!(
                r#"<clipPath id="r">{SQUARE}/></clipPath><image width="64" height="64" preserveAspectRatio="none" clip-path="url(#r)" href="{src}"/>"#
            )
        }
    };
    Some(format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 64 64">{inner}</svg>"#
    ))
}

fn render_png(svg: &str, size: u32) -> Result<Vec<u8>> {
    use resvg::{tiny_skia, usvg};
    // An image href reads only the raster types an icon stores, never a file path, which the
    // default resolver would open from the server's disk.
    let resolvers = usvg::Resolvers {
        image_href: usvg::ImageHrefResolver {
            resolve_data: Box::new(|mime, data, _, _| match mime {
                "image/png" => Some(usvg::ImageKind::PNG(data)),
                "image/jpeg" => Some(usvg::ImageKind::JPEG(data)),
                "image/webp" => Some(usvg::ImageKind::WEBP(data)),
                _ => None,
            }),
            resolve_string: Box::new(|_, _, _| None),
        },
    };
    let tree = usvg::Tree::from_str(svg, &usvg::Options::default(), &resolvers)
        .map_err(|e| Error::internal_err(format!("Could not read the icon: {e}")))?;
    let mut pixmap = tiny_skia::Pixmap::new(size, size)
        .ok_or_else(|| Error::internal_err("Could not allocate the icon".to_string()))?;
    let scale = size as f32 / tree.size().width();
    resvg::render(
        &tree,
        tiny_skia::Transform::from_scale(scale, scale),
        &mut pixmap.as_mut(),
    );
    pixmap
        .encode_png()
        .map_err(|e| Error::internal_err(format!("Could not encode the icon: {e}")))
}

#[derive(Deserialize)]
pub struct IconPngQuery {
    size: Option<u32>,
    /// The icon's version (`icon_version`).
    v: Option<String>,
}

/// An app's icon as a square PNG, for a tab, `apple-touch-icon` or a manifest. A URL carrying
/// the icon's current version names that one drawing, so the browser keeps it; any other URL is
/// revalidated on every load.
pub async fn get_app_icon_png(
    authed: ApiAuthed,
    Extension(user_db): Extension<UserDB>,
    Path((w_id, path)): Path<(String, StripPath)>,
    Query(query): Query<IconPngQuery>,
) -> Result<Response> {
    let path = path.to_path();
    check_scopes(&authed, || format!("apps:read:{}", path))?;
    let size = query.size.unwrap_or(64);
    if !SIZES.contains(&size) {
        return Err(Error::BadRequest(format!(
            "Icon size must be one of {SIZES:?}, got {size}"
        )));
    }
    let mut tx = user_db.begin(&authed).await?;
    let row = sqlx::query!(
        "SELECT icon, CASE WHEN icon->>'kind' = 'image' THEN icon_image END AS icon_image
         FROM app WHERE path = $1 AND workspace_id = $2",
        path,
        &w_id
    )
    .fetch_optional(&mut *tx)
    .await?;
    tx.commit().await?;
    let row = not_found_if_none(row, "App", path)?;
    let icon = not_found_if_none(
        row.icon.as_ref().and_then(AppIcon::from_value),
        "App icon",
        path,
    )?;
    // An image stored before its size was checked on write could be too large to decode.
    if let Some(src) = row.icon_image.as_deref() {
        check_image_side(&decode_image(src)?.1)?;
    }
    let svg = not_found_if_none(icon_svg(&icon, row.icon_image.as_deref()), "App icon", path)?;
    let png = tokio::task::spawn_blocking(move || render_png(&svg, size))
        .await
        .map_err(|e| Error::internal_err(e.to_string()))??;
    let cache = if query.v.is_some() && query.v == icon_version(&icon) {
        "private, max-age=31536000, immutable"
    } else {
        "private, no-cache"
    };
    Response::builder()
        .header(http::header::CONTENT_TYPE, "image/png")
        .header(http::header::CACHE_CONTROL, cache)
        .header("X-Content-Type-Options", "nosniff")
        .body(Body::from(png))
        .map_err(|e| Error::internal_err(e.to_string()))
}

fn encode_path(path: &str) -> String {
    path.split('/')
        .map(|s| urlencoding::encode(s).into_owned())
        .collect::<Vec<_>>()
        .join("/")
}

/// The web app manifest that installs an app on its own: it opens the app's page without the
/// workspace menu, and its icons are the app's icon PNGs. A manifest the browser fetches without
/// the session cookie is refused, so the page links it with `crossorigin="use-credentials"`.
pub async fn get_app_manifest(
    authed: ApiAuthed,
    Extension(user_db): Extension<UserDB>,
    Path((w_id, path)): Path<(String, StripPath)>,
) -> Result<Response> {
    let path = path.to_path();
    check_scopes(&authed, || format!("apps:read:{}", path))?;
    let mut tx = user_db.begin(&authed).await?;
    let row = sqlx::query!(
        "SELECT summary, icon FROM app WHERE path = $1 AND workspace_id = $2",
        path,
        &w_id
    )
    .fetch_optional(&mut *tx)
    .await?;
    tx.commit().await?;
    let row = not_found_if_none(row, "App", path)?;
    let app_url = format!("/apps/get/{}", encode_path(path));
    let ws = urlencoding::encode(&w_id);
    let name = if row.summary.trim().is_empty() {
        path
    } else {
        row.summary.trim()
    };
    let icons: Vec<_> = row
        .icon
        .as_ref()
        .and_then(AppIcon::from_value)
        .filter(|icon| match icon {
            AppIcon::Lucide { name, .. } => LUCIDE_GLYPHS.contains_key(name.as_str()),
            AppIcon::Image { .. } => true,
        })
        .map(|icon| {
            let v = icon_version(&icon).unwrap_or_default();
            [192, 512]
                .iter()
                .map(|size| {
                    json!({
                        "src": format!(
                            "/api/w/{ws}/apps/icon_png/{}?size={size}&v={}",
                            encode_path(path),
                            urlencoding::encode(&v)
                        ),
                        "sizes": format!("{size}x{size}"),
                        "type": "image/png",
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    let manifest = json!({
        "id": format!("{app_url}?workspace={ws}"),
        "name": name,
        "short_name": name,
        "start_url": format!("{app_url}?workspace={ws}&nomenubar=true"),
        "scope": app_url,
        "display": "standalone",
        "icons": icons,
    });
    Response::builder()
        .header(http::header::CONTENT_TYPE, "application/manifest+json")
        .header(http::header::CACHE_CONTROL, "private, no-cache")
        .body(Body::from(manifest.to_string()))
        .map_err(|e| Error::internal_err(e.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn draws_a_lucide_icon_and_its_renamed_alias() {
        let icon = |name: &str| AppIcon::Lucide { name: name.into(), color: "#e11d48".into() };
        // `home` is lucide-static 0.367.0's name, which the picker lists; lucide-svelte has `house`.
        assert_eq!(
            icon_svg(&icon("home"), None),
            icon_svg(&icon("house"), None)
        );
        assert!(icon_svg(&icon("not-an-icon"), None).is_none());
        let png = render_png(&icon_svg(&icon("rocket"), None).unwrap(), 192).unwrap();
        assert_eq!(&png[..8], b"\x89PNG\r\n\x1a\n");
    }

    #[test]
    fn draws_an_uploaded_image_on_the_rounded_square() {
        // One opaque red pixel, stretched over the square.
        let src = "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR4nGP4z8DwHwAFAAH/iZk9HQAAAABJRU5ErkJggg==";
        let icon = AppIcon::Image { src: None, hash: None };
        let png = render_png(&icon_svg(&icon, Some(src)).unwrap(), 64).unwrap();
        let pixmap = resvg::tiny_skia::Pixmap::decode_png(&png).unwrap();
        let center = pixmap.pixel(32, 32).unwrap();
        assert_eq!((center.red(), center.alpha()), (255, 255));
        assert_eq!(
            pixmap.pixel(0, 0).unwrap().alpha(),
            0,
            "the corner is clipped"
        );
    }
}
