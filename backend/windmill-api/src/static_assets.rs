/*
 * Author: Ruben Fiszel
 * Copyright: Windmill Labs, Inc 2022
 * This file and its contents are licensed under the AGPLv3 License.
 * Please see the included NOTICE for copyright information and
 * LICENSE-AGPL for a copy of the license.
 */

use axum::{
    body::Body,
    extract::OriginalUri,
    http::{HeaderMap, Response},
};

#[cfg(feature = "static_frontend")]
use axum::{
    body::Bytes,
    http::{header, response::Builder},
};
#[cfg(feature = "static_frontend")]
use http::HeaderValue;

#[cfg(feature = "static_frontend")]
use mime_guess::mime;
#[cfg(feature = "static_frontend")]
use rust_embed::RustEmbed;
#[cfg(feature = "static_frontend")]
use std::{
    borrow::Cow,
    io::{Cursor, Read},
};
#[cfg(feature = "static_frontend")]
use windmill_common::worker::CLOUD_HOSTED;

// Content Security Policy configuration
#[cfg(feature = "static_frontend")]
lazy_static::lazy_static! {
    static ref CSP_POLICY: String = std::env::var("CSP_POLICY").unwrap_or_default();
}

// static_handler is a handler that serves static files from the
pub async fn static_handler(
    OriginalUri(original_uri): OriginalUri,
    headers: HeaderMap,
) -> Response<Body> {
    let original_path = original_uri.path();
    let path = asset_path(original_path);
    serve_path(&path, original_path, original_uri.query(), &headers)
}

#[cfg(feature = "static_frontend")]
#[derive(RustEmbed)]
#[folder = "${FRONTEND_BUILD_DIR:-../../frontend/build/}"]
// Source maps are only fetched by browser devtools; the prebuilt ui_builder ships 17 MB of them.
#[exclude = "*.map"]
struct Asset;

/// An embedded file's bytes, and whether they are brotli-compressed.
#[cfg(feature = "static_frontend")]
struct Embedded {
    data: Cow<'static, [u8]>,
    brotli: bool,
}

/// Image builds embed most files only as `<path>.br` (`frontend/scripts/compress_for_embed.mjs`),
/// other builds embed them as they are.
#[cfg(feature = "static_frontend")]
fn embedded(path: &str) -> Option<Embedded> {
    if let Some(file) = Asset::get(path) {
        return Some(Embedded { data: file.data, brotli: false });
    }
    let file = Asset::get(&format!("{path}.br"))?;
    Some(Embedded { data: file.data, brotli: true })
}

#[cfg(feature = "static_frontend")]
fn accepts_brotli(headers: &HeaderMap) -> bool {
    headers
        .get_all(header::ACCEPT_ENCODING)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(','))
        .any(|coding| {
            let mut parts = coding.split(';').map(str::trim);
            parts.next().is_some_and(|c| c.eq_ignore_ascii_case("br"))
                && !parts.any(|p| {
                    p.strip_prefix("q=")
                        .and_then(|q| q.parse::<f32>().ok())
                        .is_some_and(|q| q == 0.0)
                })
        })
}

/// Decompresses as the client reads, so a slow client holds a chunk and the decoder's window
/// rather than the whole file, and a HEAD request decompresses nothing.
#[cfg(feature = "static_frontend")]
fn decompressed_body(data: Cow<'static, [u8]>) -> Body {
    const CHUNK: usize = 64 * 1024;
    let decoder = brotli_decompressor::Decompressor::new(Cursor::new(data), CHUNK);
    Body::from_stream(futures::stream::try_unfold(
        decoder,
        |mut decoder| async move {
            let mut chunk = vec![0; CHUNK];
            let n = decoder.read(&mut chunk)?;
            chunk.truncate(n);
            std::io::Result::Ok((n > 0).then_some((Bytes::from(chunk), decoder)))
        },
    ))
}

/// The response's body and encoding headers. The body of a brotli file the client does not
/// accept as such is decompressed.
#[cfg(feature = "static_frontend")]
fn encoded_response(file: Embedded, headers: &HeaderMap) -> (Builder, Body) {
    let res = Response::builder();
    if !file.brotli {
        return (res, Body::from(file.data));
    }
    let res = res.header(header::VARY, "Accept-Encoding");
    if accepts_brotli(headers) {
        (
            res.header(header::CONTENT_ENCODING, "br"),
            Body::from(file.data),
        )
    } else {
        (res, decompressed_body(file.data))
    }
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

/// The asset a request path names, with empty and dot segments resolved the way a build
/// served from disk resolves them, and `\` read as `/` as `Asset::get` reads it, so every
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

/// Case-insensitive because a debug build reads `Asset` from disk, which may not be.
#[cfg(feature = "static_frontend")]
fn is_app_preview(path: &str) -> bool {
    path.eq_ignore_ascii_case("ui_builder/app-preview.html")
}

fn serve_path(
    path: &str,
    original_path: &str,
    query: Option<&str>,
    headers: &HeaderMap,
) -> Response<Body> {
    if path.starts_with("api/") {
        return Response::builder().status(404).body(Body::empty()).unwrap();
    }

    #[cfg(feature = "static_frontend")]
    {
        let (path, file) = match embedded(path) {
            Some(file) => (path, Some(file)),
            None if path.starts_with("_app/") => (path, None),
            None => (TWO_HUNDRED, embedded(TWO_HUNDRED)),
        };
        let Some(file) = file else {
            return Response::builder().status(404).body(Body::empty()).unwrap();
        };
        let (res, body) = encoded_response(file, headers);
        let mime = mime_guess::from_path(path).first_or_octet_stream();
        let mut res = res
            .header(header::CONTENT_TYPE, mime.as_ref())
            .header(header::ACCESS_CONTROL_ALLOW_ORIGIN, "*");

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

    #[cfg(not(feature = "static_frontend"))]
    {
        let _ = (original_path, query, headers); // suppress unused warning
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

    #[test]
    fn test_accepts_brotli() {
        let accepts = |v: &'static str| {
            let mut headers = HeaderMap::new();
            headers.insert(header::ACCEPT_ENCODING, HeaderValue::from_static(v));
            accepts_brotli(&headers)
        };
        assert!(accepts("gzip, deflate, br, zstd"));
        assert!(accepts("gzip;q=0.5, br;q=0.9"));
        assert!(!accepts("gzip, deflate"));
        assert!(!accepts("gzip, br;q=0"));
        assert!(!accepts_brotli(&HeaderMap::new()));
    }

    #[tokio::test]
    async fn test_brotli_files_reach_every_client() {
        const JS: &str = "console.log(1)\n";
        const JS_X20_BR: &[u8] = &[
            27, 43, 1, 248, 141, 148, 170, 219, 163, 86, 72, 137, 97, 211, 40, 46, 103, 111, 170,
            144, 221, 74, 0, 94, 188, 174, 126, 36, 0,
        ];
        let respond = |data: &'static [u8], brotli: bool, accept: &'static str| async move {
            let mut headers = HeaderMap::new();
            headers.insert(header::ACCEPT_ENCODING, HeaderValue::from_static(accept));
            let file = Embedded { data: Cow::Borrowed(data), brotli };
            let (res, body) = encoded_response(file, &headers);
            let res = res.body(()).unwrap();
            let body = axum::body::to_bytes(body, usize::MAX).await.unwrap();
            (
                res.headers().get(header::CONTENT_ENCODING).cloned(),
                res.headers().contains_key(header::VARY),
                body,
            )
        };

        let (encoding, vary, body) = respond(JS_X20_BR, true, "gzip, br").await;
        assert_eq!(
            (encoding.unwrap(), vary),
            (HeaderValue::from_static("br"), true)
        );
        assert_eq!(body, JS_X20_BR);

        let (encoding, vary, body) = respond(JS_X20_BR, true, "gzip").await;
        assert_eq!((encoding, vary), (None, true));
        assert_eq!(body, JS.repeat(20));

        let (encoding, vary, body) = respond(JS.as_bytes(), false, "gzip, br").await;
        assert_eq!((encoding, vary), (None, false));
        assert_eq!(body, JS);
    }
}
