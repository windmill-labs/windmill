/*
 * Author: Ruben Fiszel
 * Copyright: Windmill Labs, Inc 2022
 * This file and its contents are licensed under the AGPLv3 License.
 * Please see the included NOTICE for copyright information and
 * LICENSE-AGPL for a copy of the license.
 */

use axum::extract::FromRequestParts;
use axum::http::{header, request::Parts, Method};
use axum::Extension;
use windmill_api_auth::request_site::{self, Foreign};
use windmill_common::error::Error;
use windmill_common::users::COOKIE_NAME;

/// Whether a request is a GET from a page of another origin authenticating on the session
/// cookie alone. Every GET handler that starts a run calls [`Self::check`] first, which refuses
/// such a request whatever it runs.
///
/// The cookie is `SameSite=Lax`, so browsers attach it to top-level GET navigations from any
/// site, and to every request from a same-site page (a sibling subdomain). Arguments written
/// `$var:<path>` or `$res:<path>` are resolved as the caller before the job sees them, so such a
/// GET would let any page run a deployed script or flow, or any public Hub script, as the
/// signed-in user with arguments it chose. What counts as another origin is decided by
/// [`request_site::foreign_request`], so `SESSION_COOKIE_TRUSTED_ORIGINS` admits named sites.
///
/// The cookie is the only ambient credential. A bearer header is explicit, and so is the
/// `token` query parameter the webhook URLs carry — a cross-origin `EventSource` has no other
/// way to authenticate, since it cannot set headers. The checks run in `extract_token`'s
/// order, header before cookie, because that is the order it resolves them in: a request
/// carrying both a cookie and `token=` authenticates on the cookie and is therefore still
/// ambient, which is also why a valid `token=` link opened from another site while signed in
/// is refused. Other methods never get here with the cookie: `extract_token` sets it aside on
/// a state-changing request from another origin.
pub struct CrossSiteGetGuard(Option<Foreign>);

impl CrossSiteGetGuard {
    pub fn check(&self) -> windmill_common::error::Result<()> {
        let Some(signal) = &self.0 else {
            return Ok(());
        };
        signal.log("refusing a GET run on the session cookie");
        Err(Error::PermissionDenied(format!(
            "a GET request from another site cannot start a run with the session cookie, \
             which takes precedence over a `token` query parameter: pass the token in the \
             `Authorization` header, or open the link from the instance itself or from a browser \
             with no Windmill session. {}",
            request_site::TRUSTED_ORIGINS_HINT
        )))
    }
}

impl<S: Send + Sync> FromRequestParts<S> for CrossSiteGetGuard {
    type Rejection = std::convert::Infallible;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &S,
    ) -> std::result::Result<Self, Self::Rejection> {
        if parts.method != Method::GET {
            return Ok(CrossSiteGetGuard(None));
        }
        let Some(signal) = request_site::foreign_request(&parts.headers, &parts.uri) else {
            return Ok(CrossSiteGetGuard(None));
        };

        let has_bearer = parts
            .headers
            .get(header::AUTHORIZATION)
            .and_then(|v| v.to_str().ok())
            .is_some_and(|v| v.starts_with("Bearer "));
        if has_bearer {
            return Ok(CrossSiteGetGuard(None));
        }

        let has_session_cookie =
            Extension::<tower_cookies::Cookies>::from_request_parts(parts, state)
                .await
                .is_ok_and(|Extension(cookies)| cookies.get(COOKIE_NAME).is_some());
        Ok(CrossSiteGetGuard(has_session_cookie.then_some(signal)))
    }
}
