/*
 * Author: Ruben Fiszel
 * Copyright: Windmill Labs, Inc 2022
 * This file and its contents are licensed under the AGPLv3 License.
 * Please see the included NOTICE for copyright information and
 * LICENSE-AGPL for a copy of the license.
 */

use axum::extract::FromRequestParts;
use axum::http::{header, request::Parts, HeaderMap, Method};
use axum::Extension;
use windmill_api_auth::request_site::{self, Foreign};
use windmill_common::error::Error;
use windmill_common::users::COOKIE_NAME;

/// Whether a GET authenticating on the session cookie alone may act. Every GET handler that
/// starts a run calls [`Self::check`] first; the signed approval links call
/// [`Self::check_intent`].
///
/// The cookie is `SameSite=Lax`, so browsers attach it to top-level GET navigations from any
/// site, and to every request from a same-site page (a sibling subdomain). Arguments written
/// `$var:<path>` or `$res:<path>` are resolved as the caller before the job sees them, so such a
/// GET would let any page run a deployed script or flow, or any public Hub script, as the
/// signed-in user with arguments it chose. What counts as another origin is decided by
/// [`request_site::foreign_request`], so `SESSION_COOKIE_TRUSTED_ORIGINS` admits named sites.
///
/// A page of the instance itself also makes the browser send cookie GETs it never chose: an
/// image, a frame or a stylesheet in rendered markdown or in an html result. So the request must
/// also be one the user or the application's script made, as its Fetch Metadata states
/// ([`intent_refusal`]).
///
/// The cookie is the only ambient credential. A bearer header is explicit, and so is the
/// `token` query parameter the webhook URLs carry — a cross-origin `EventSource` has no other
/// way to authenticate, since it cannot set headers. The checks run in `extract_token`'s
/// order, header before cookie, because that is the order it resolves them in: a request
/// carrying both a cookie and `token=` authenticates on the cookie and is therefore still
/// ambient, which is also why a valid `token=` link opened from another site while signed in
/// is refused. Other methods never get here with the cookie: `extract_token` sets it aside on
/// a state-changing request from another origin.
pub struct CrossSiteGetGuard {
    foreign: Option<Foreign>,
    intent: Option<FetchMetadata>,
}

impl CrossSiteGetGuard {
    /// For a handler called directly by the server rather than for a browser request.
    pub const SERVER_CALL: Self = CrossSiteGetGuard { foreign: None, intent: None };

    /// Refuses a cookie GET from another site, or one the browser sent as a subresource.
    pub fn check(&self) -> windmill_common::error::Result<()> {
        if let Some(signal) = &self.foreign {
            signal.log("refusing a GET run on the session cookie");
            return Err(Error::PermissionDenied(format!(
                "a GET request from another site cannot start a run with the session cookie, \
                 which takes precedence over a `token` query parameter: pass the token in the \
                 `Authorization` header, or open the link from the instance itself or from a \
                 browser with no Windmill session. {}",
                request_site::TRUSTED_ORIGINS_HINT
            )));
        }
        self.check_intent()
    }

    /// Refuses only a cookie GET the browser sent as a subresource; a link followed from
    /// another site is accepted.
    pub fn check_intent(&self) -> windmill_common::error::Result<()> {
        let Some(metadata) = &self.intent else {
            return Ok(());
        };
        tracing::info!(
            sec_fetch_dest = %metadata.dest,
            sec_fetch_mode = %metadata.mode,
            sec_fetch_user = %metadata.user,
            "refusing a GET on the session cookie that is neither a navigation by the user nor a \
             request from a script"
        );
        Err(Error::PermissionDenied(format!(
            "this GET request acts with the session cookie, so it must be opened by the user or \
             sent by a script (`fetch`, `EventSource`), and the browser sent it with \
             Sec-Fetch-Dest `{}` and Sec-Fetch-Mode `{}`. Open the URL directly, send a POST, \
             or pass a token in the `Authorization` header.",
            metadata.dest, metadata.mode
        )))
    }
}

/// The Fetch Metadata of a request refused by [`intent_refusal`], for the error and the log.
#[derive(Debug, PartialEq)]
pub struct FetchMetadata {
    dest: String,
    mode: String,
    user: String,
}

/// `None` when the request's Fetch Metadata shows a request the user or the application chose:
/// - a script's `fetch`, XHR or `EventSource`: destination `empty`, mode `cors` or
///   `same-origin` (a `no-cors` fetch is what a page uses to fire a request it cannot read);
/// - a top-level navigation (destination `document`, mode `navigate`) the user made: a link
///   clicked or a URL typed (`Sec-Fetch-User: ?1`), or one the browser itself started
///   (`Sec-Fetch-Site: none`: a bookmark, the address bar, a link from another application).
///
/// Everything else is refused: images, frames, embeds, stylesheets, scripts, and navigations a
/// page made without the user. A request with neither `Sec-Fetch-Dest` nor `Sec-Fetch-Mode` is
/// not refused: browsers send them only to potentially trustworthy URLs (so never on plain
/// http) and non-browser clients never do.
pub fn intent_refusal(headers: &HeaderMap) -> Option<FetchMetadata> {
    let value = |name: &str| {
        headers
            .get(name)
            .map(|v| String::from_utf8_lossy(v.as_bytes()).to_ascii_lowercase())
    };
    let (dest, mode) = (value("sec-fetch-dest"), value("sec-fetch-mode"));
    if dest.is_none() && mode.is_none() {
        return None;
    }
    let (dest, mode) = (dest.unwrap_or_default(), mode.unwrap_or_default());
    let user = value("sec-fetch-user").unwrap_or_default();
    let deliberate = match (dest.as_str(), mode.as_str()) {
        ("empty", "cors" | "same-origin") => true,
        ("document", "navigate") => {
            user == "?1" || value("sec-fetch-site").as_deref() == Some("none")
        }
        _ => false,
    };
    (!deliberate).then_some(FetchMetadata { dest, mode, user })
}

impl<S: Send + Sync> FromRequestParts<S> for CrossSiteGetGuard {
    type Rejection = std::convert::Infallible;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &S,
    ) -> std::result::Result<Self, Self::Rejection> {
        let pass = Self::SERVER_CALL;
        if parts.method != Method::GET {
            return Ok(pass);
        }
        let foreign = request_site::foreign_request(&parts.headers, &parts.uri);
        let intent = intent_refusal(&parts.headers);
        if foreign.is_none() && intent.is_none() {
            return Ok(pass);
        }

        let has_bearer = parts
            .headers
            .get(header::AUTHORIZATION)
            .and_then(|v| v.to_str().ok())
            .is_some_and(|v| v.starts_with("Bearer "));
        if has_bearer {
            return Ok(pass);
        }

        let has_session_cookie =
            Extension::<tower_cookies::Cookies>::from_request_parts(parts, state)
                .await
                .is_ok_and(|Extension(cookies)| cookies.get(COOKIE_NAME).is_some());
        if !has_session_cookie {
            return Ok(pass);
        }
        Ok(CrossSiteGetGuard { foreign, intent })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn headers(pairs: &[(&'static str, &'static str)]) -> HeaderMap {
        let mut h = HeaderMap::new();
        for (k, v) in pairs {
            h.insert(*k, v.parse().unwrap());
        }
        h
    }

    #[test]
    fn requests_the_user_or_a_script_made_are_accepted() {
        for pairs in [
            &[][..],
            &[("sec-fetch-site", "same-origin")][..],
            &[("sec-fetch-dest", "empty"), ("sec-fetch-mode", "cors")][..],
            &[("sec-fetch-dest", "empty"), ("sec-fetch-mode", "same-origin")][..],
            &[("sec-fetch-dest", "document"), ("sec-fetch-mode", "navigate"), ("sec-fetch-user", "?1")][..],
            &[("sec-fetch-dest", "document"), ("sec-fetch-mode", "navigate"), ("sec-fetch-site", "none")][..],
        ] {
            assert_eq!(intent_refusal(&headers(pairs)), None, "{pairs:?}");
        }
    }

    #[test]
    fn subresources_and_unprompted_navigations_are_refused() {
        for pairs in [
            &[("sec-fetch-dest", "image"), ("sec-fetch-mode", "no-cors")][..],
            &[("sec-fetch-dest", "iframe"), ("sec-fetch-mode", "navigate"), ("sec-fetch-user", "?1")][..],
            &[("sec-fetch-dest", "empty"), ("sec-fetch-mode", "no-cors")][..],
            &[("sec-fetch-dest", "document"), ("sec-fetch-mode", "navigate"), ("sec-fetch-site", "same-origin")][..],
            &[("sec-fetch-mode", "navigate")][..],
        ] {
            assert!(intent_refusal(&headers(pairs)).is_some(), "{pairs:?}");
        }
    }
}
