/*
 * Author: Ruben Fiszel
 * Copyright: Windmill Labs, Inc 2022
 * This file and its contents are licensed under the AGPLv3 License.
 * Please see the included NOTICE for copyright information and
 * LICENSE-AGPL for a copy of the license.
 */

use axum::{body::Body, extract::OriginalUri, http::Response, response::IntoResponse};

#[cfg(feature = "static_frontend")]
use axum::http::header;
#[cfg(feature = "static_frontend")]
use http::HeaderValue;

use hyper::Uri;
#[cfg(feature = "static_frontend")]
use mime_guess::mime;
#[cfg(feature = "static_frontend")]
use std::{borrow::Cow, sync::OnceLock};
#[cfg(feature = "static_frontend")]
use windmill_common::worker::CLOUD_HOSTED;

// Content Security Policy configuration
#[cfg(feature = "static_frontend")]
lazy_static::lazy_static! {
    static ref CSP_POLICY: String = std::env::var("CSP_POLICY").unwrap_or_default();
}

// static_handler is a handler that serves static files from the
pub async fn static_handler(OriginalUri(original_uri): OriginalUri) -> StaticFile {
    StaticFile(original_uri)
}

/// Looks up a file of the frontend build by path.
#[cfg(feature = "static_frontend")]
pub type FrontendAssets = fn(&str) -> Option<Cow<'static, [u8]>>;

/// This crate must not depend on windmill-frontend-assets: the frontend build changes on every
/// commit, which would recompile this crate each time.
#[cfg(feature = "static_frontend")]
static FRONTEND_ASSETS: OnceLock<FrontendAssets> = OnceLock::new();

/// Sets where the frontend is served from. Until then every frontend path is a 404.
#[cfg(feature = "static_frontend")]
pub fn set_frontend_assets(assets: FrontendAssets) {
    let _ = FRONTEND_ASSETS.set(assets);
}

pub struct StaticFile(Uri);

/// An embedded file's bytes, and whether they are gzipped: image builds embed most files only as
/// `<path>.gz` (`frontend/scripts/compress_for_embed.mjs`), other builds embed them as they are.
#[cfg(feature = "static_frontend")]
fn embedded(path: &str) -> Option<(Cow<'static, [u8]>, bool)> {
    let get = FRONTEND_ASSETS.get()?;
    if let Some(data) = get(path) {
        return Some((data, false));
    }
    Some((get(&format!("{path}.gz"))?, true))
}

/// Whether `path` names a file of the embedded frontend: a path that does not is answered with
/// the SPA shell instead.
pub fn is_embedded_file(path: &str) -> bool {
    #[cfg(feature = "static_frontend")]
    {
        embedded(path.trim_start_matches('/')).is_some()
    }
    #[cfg(not(feature = "static_frontend"))]
    {
        let _ = path;
        false
    }
}

impl IntoResponse for StaticFile {
    fn into_response(self) -> Response<Body> {
        let original_path = self.0.path();
        let query = self.0.query();
        let path = asset_path(original_path);
        serve_path(&path, original_path, query)
    }
}

/// The asset a request path names, with empty and dot segments resolved the way a build
/// served from disk resolves them, and `\` read as `/` as rust-embed reads it, so every
/// check on `path` below sees the file that is served however the request spells it.
fn asset_path(original_path: &str) -> String {
    let mut segments: Vec<&str> = Vec::new();
    for segment in original_path.split(['/', '\\']) {
        match segment {
            "" | "." => {}
            ".." => {
                segments.pop();
            }
            s => segments.push(s),
        }
    }
    let mut path = segments.join("/");
    if !path.is_empty() && original_path.ends_with('/') {
        path.push('/');
    }
    path
}

#[cfg(feature = "static_frontend")]
const TWO_HUNDRED: &str = "200.html";

/// Check if the original path requires cross-origin isolation headers.
///
/// CANONICAL COEP RATIONALE (the dev-server mirror in `frontend/vite.config.js`
/// points here). Only public apps (`/public/` and custom paths `/a/`) ever get
/// them, and only when they opt in via the `wm_coep` query param: a public (raw)
/// app must set COEP to be embeddable as an iframe inside a cross-origin-isolated
/// page (which requires the embedded document to also set COEP). It is opt-in
/// rather than always-on because COEP `require-corp` blocks subresources without
/// CORP (external image URLs, embeds), and since headers stick to the document,
/// isolating an SPA route leaks into every page reached from it client-side.
#[cfg(feature = "static_frontend")]
fn needs_cross_origin_isolation(original_path: &str, query: Option<&str>) -> bool {
    (original_path.starts_with("/public/") || original_path.starts_with("/a/"))
        && query_has_flag(query, "wm_coep")
}

/// Returns true if `query` contains the given flag key (with or without a
/// value), e.g. `?wm_coep`, `?wm_coep=on`, `?foo=1&wm_coep=1`.
#[cfg(feature = "static_frontend")]
fn query_has_flag(query: Option<&str>, flag: &str) -> bool {
    query.is_some_and(|q| q.split('&').any(|kv| kv.split('=').next() == Some(flag)))
}

/// Paths served with `X-Robots-Tag: noindex, nofollow`. The app is client-rendered,
/// so a meta tag only exists after a render pass; the header is seen on the first
/// fetch.
///
/// Login and its siblings carry a different `rd` on every page that links to them,
/// so a crawler meets thousands of URLs for one form. On cloud, public apps
/// (`/public/` and custom paths `/a/`) are published by anyone with a paid
/// workspace; spam apps get linked from outside and indexed under our domain. A
/// self-hoster may want a public app indexed, so that rule is cloud-only.
#[cfg(feature = "static_frontend")]
fn needs_noindex(original_path: &str, cloud_hosted: bool) -> bool {
    original_path.starts_with("/user/")
        || (cloud_hosted
            && (original_path.starts_with("/public/") || original_path.starts_with("/a/")))
}

/// The raw app editor's documents (the editor page and VS Code's frames) run on this origin.
/// Scripts load from it alone, and connections go to it and to the fixed hosts the editor uses:
/// unpkg and the npm registry for package installs, unpkg for the svelte language server's wasm,
/// schemastore for JSON schemas. Mirrors `EXTENSION_HOST_CONNECT_HOSTS` in the UI builder's
/// `vite.config.ts`. Inline scripts are left to each frame's own hash-pinned meta policy.
#[cfg(feature = "static_frontend")]
const UI_BUILDER_CSP: &str = "script-src 'self' 'unsafe-inline' 'unsafe-eval' \
     'wasm-unsafe-eval' data: blob: extension-file:; \
     connect-src 'self' data: blob: extension-file: https://unpkg.com \
     https://registry.npmjs.org https://www.schemastore.org https://json.schemastore.org; \
     worker-src 'self' data: blob:";

/// `app-preview.html` runs the app's own code and gets its sandbox policy instead.
#[cfg(feature = "static_frontend")]
fn is_ui_builder_document(path: &str) -> bool {
    path.starts_with("ui_builder/") && path.ends_with(".html") && !is_app_preview(path)
}

/// Case-insensitive because a debug build reads the assets from disk, which may not be.
#[cfg(feature = "static_frontend")]
fn is_app_preview(path: &str) -> bool {
    path.eq_ignore_ascii_case("ui_builder/app-preview.html")
}

fn serve_path(path: &str, original_path: &str, query: Option<&str>) -> Response<Body> {
    if path.starts_with("api/") {
        return Response::builder().status(404).body(Body::empty()).unwrap();
    }

    #[cfg(feature = "static_frontend")]
    match embedded(path) {
        Some((data, gzipped)) => {
            let body = Body::from(data);
            let mime = mime_guess::from_path(path).first_or_octet_stream();
            let mut res = Response::builder()
                .header(header::CONTENT_TYPE, mime.as_ref())
                .header(header::ACCESS_CONTROL_ALLOW_ORIGIN, "*");

            // Whatever the client accepts: decompressing here for one that doesn't take gzip
            // would let unauthenticated requests burn CPU, and every browser and proxy takes it.
            if gzipped {
                res = res.header(header::CONTENT_ENCODING, "gzip");
            }

            if needs_cross_origin_isolation(original_path, query) {
                res = res
                    .header("Cross-Origin-Opener-Policy", "same-origin")
                    .header("Cross-Origin-Embedder-Policy", "require-corp")
                    .header("Cross-Origin-Resource-Policy", "cross-origin");
            }

            if needs_noindex(original_path, *CLOUD_HOSTED) {
                res = res.header("X-Robots-Tag", "noindex, nofollow");
            }

            // The raw-app preview shell evaluates whatever js is posted to it, so it is
            // only ever served opaque-origin, with the deployed app wrapper's exact flags
            // (`get_raw_app_data`). Matched on the normalised asset path, not the request
            // path, so `//ui_builder/...` and `ui_builder/./...` are covered. A sandboxed
            // app's editor preview loads it
            // as served, framed with the same flags (`RAW_APP_SANDBOX_FLAGS` in the
            // frontend); an unsandboxed one loads a same-origin blob: copy.
            if is_app_preview(path) {
                res = res.header(
                    header::CONTENT_SECURITY_POLICY,
                    "sandbox allow-scripts allow-forms allow-popups \
                     allow-popups-to-escape-sandbox allow-downloads allow-modals \
                     allow-top-navigation-by-user-activation",
                );
            }

            // Add Content-Security-Policy header for static assets when policy is set
            if !CSP_POLICY.is_empty() {
                if let Ok(header_value) = HeaderValue::try_from(CSP_POLICY.as_str()) {
                    res = res.header("Content-Security-Policy", header_value);
                }
            } else if is_ui_builder_document(path) {
                res = res.header(header::CONTENT_SECURITY_POLICY, UI_BUILDER_CSP);
            }
            if mime.as_ref() == mime::APPLICATION_JAVASCRIPT
                || mime.as_ref() == mime::TEXT_JAVASCRIPT
                || path.ends_with(".wasm")
            {
                res = res.header(header::CACHE_CONTROL, "max-age=31536000");
            } else if (mime.type_(), mime.subtype()) == (mime::TEXT, mime::CSS) {
                res = res.header(header::CACHE_CONTROL, "max-age=31536000");
            } else if (mime.type_()) == (mime::IMAGE) || (mime.type_()) == (mime::FONT) {
                res = res.header(header::CACHE_CONTROL, "max-age=31536000");
            } else {
                res = res.header(header::CACHE_CONTROL, "no-cache, no-store, must-revalidate");
            }

            res.body(body).unwrap()
        }
        None if path.starts_with("_app/") || path == TWO_HUNDRED => {
            Response::builder().status(404).body(Body::empty()).unwrap()
        }
        None => serve_path(TWO_HUNDRED, original_path, query),
    }

    #[cfg(not(feature = "static_frontend"))]
    {
        let _ = (original_path, query); // suppress unused warning
        Response::builder().status(404).body(Body::empty()).unwrap()
    }
}

#[cfg(test)]
mod asset_path_tests {
    use super::asset_path;

    #[test]
    fn asset_path_resolves_dot_and_empty_segments() {
        for p in [
            "/ui_builder/app-preview.html",
            "//ui_builder/app-preview.html",
            "/ui_builder/./app-preview.html",
            "/ui_builder//app-preview.html",
            "/x/../ui_builder/app-preview.html",
            "/../ui_builder/app-preview.html",
            "/ui_builder\\app-preview.html",
        ] {
            assert_eq!(asset_path(p), "ui_builder/app-preview.html", "{p}");
        }
        assert_eq!(asset_path("/_app/../api/version"), "api/version");
        assert_eq!(asset_path("/api/"), "api/");
        assert_eq!(asset_path("/apps/get/u/a/b/"), "apps/get/u/a/b/");
        assert_eq!(asset_path("/"), "");
    }
}

#[cfg(all(test, feature = "static_frontend"))]
mod tests {
    use super::*;

    #[test]
    fn test_query_has_flag() {
        assert!(query_has_flag(Some("wm_coep"), "wm_coep"));
        assert!(query_has_flag(Some("wm_coep=on"), "wm_coep"));
        assert!(query_has_flag(Some("foo=1&wm_coep=1"), "wm_coep"));
        assert!(query_has_flag(Some("wm_coep&foo=1"), "wm_coep"));
        assert!(!query_has_flag(Some("wm_coepx=1"), "wm_coep"));
        assert!(!query_has_flag(Some("foo=wm_coep"), "wm_coep"));
        assert!(!query_has_flag(Some(""), "wm_coep"));
        assert!(!query_has_flag(None, "wm_coep"));
    }

    #[test]
    fn test_needs_cross_origin_isolation() {
        // the raw app editor, its UI builder frames and the viewer are never isolated
        assert!(!needs_cross_origin_isolation("/apps_raw/edit/foo", None));
        assert!(!needs_cross_origin_isolation("/apps_raw/add", None));
        assert!(!needs_cross_origin_isolation(
            "/ui_builder/index.html",
            None
        ));
        assert!(!needs_cross_origin_isolation(
            "/apps_raw/get/u/foo/bar",
            None
        ));

        // public apps (and custom paths) are isolated only when they opt in via wm_coep
        assert!(needs_cross_origin_isolation(
            "/public/ws/secret",
            Some("wm_coep")
        ));
        assert!(needs_cross_origin_isolation(
            "/public/ws/secret",
            Some("wm_coep=on")
        ));
        assert!(needs_cross_origin_isolation(
            "/a/ws/my/path",
            Some("wm_coep=on")
        ));
        assert!(!needs_cross_origin_isolation("/public/ws/secret", None));
        assert!(!needs_cross_origin_isolation("/a/ws/my/path", None));
        assert!(!needs_cross_origin_isolation(
            "/public/ws/secret",
            Some("foo=1")
        ));

        // unrelated paths never get the headers
        assert!(!needs_cross_origin_isolation(
            "/apps/get/foo",
            Some("wm_coep")
        ));
        // `/api/` must not be caught by the `/a/` prefix
        assert!(!needs_cross_origin_isolation(
            "/api/version",
            Some("wm_coep")
        ));
        assert!(!needs_cross_origin_isolation("/", None));
    }

    #[test]
    fn test_needs_noindex() {
        // login and its siblings are noindex on every instance
        for cloud in [false, true] {
            assert!(needs_noindex("/user/login", cloud));
            assert!(needs_noindex("/user/logout", cloud));
        }

        // public apps and custom paths are noindex on cloud only
        assert!(needs_noindex("/public/ws/secret", true));
        assert!(needs_noindex("/a/my/path", true));
        assert!(!needs_noindex("/public/ws/secret", false));
        assert!(!needs_noindex("/a/my/path", false));

        // other pages are never noindex
        for cloud in [false, true] {
            assert!(!needs_noindex("/scripts/get/u/foo/bar", cloud));
            assert!(!needs_noindex("/apps/get/u/foo/bar", cloud));
            assert!(!needs_noindex("/", cloud));
            // `/api/` must not be caught by the `/a/` prefix
            assert!(!needs_noindex("/api/version", cloud));
            // nor `/users...` by `/user/`
            assert!(!needs_noindex("/users", cloud));
        }
    }

    #[test]
    fn test_ui_builder_documents_get_the_editor_policy() {
        assert!(is_ui_builder_document("ui_builder/index.html"));
        assert!(is_ui_builder_document(
            "ui_builder/assets/webWorkerExtensionHostIframe-abc.html"
        ));
        assert!(!is_ui_builder_document("ui_builder/app-preview.html"));
        assert!(!is_ui_builder_document("ui_builder/assets/index-abc.js"));
        assert!(!is_ui_builder_document("200.html"));
        assert!(!UI_BUILDER_CSP.contains("https:;") && !UI_BUILDER_CSP.contains("https: "));
    }
}
