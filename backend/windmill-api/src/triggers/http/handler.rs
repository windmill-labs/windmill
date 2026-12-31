use super::{
    effective_allowed_origins, http_trigger_args::RawHttpTriggerArgs, match_origin,
    refresh_routers, AuthenticationMethod, HttpMethod, RequestType, TriggerRoute,
    HTTP_ACCESS_CACHE, HTTP_AUTH_CACHE, HTTP_ROUTERS_CACHE,
};
use crate::{
    auth::{AuthCache, OptTokened},
    db::{ApiAuthed, DB},
    jobs::start_job_update_sse_stream,
    triggers::trigger_helpers::{
        get_runnable_format, trigger_runnable, trigger_runnable_and_wait_for_result,
        trigger_runnable_inner, RunnableId,
    },
    utils::{check_scopes, ExpiringCacheEntry},
};
use axum::{
    extract::Path,
    response::{IntoResponse, Response},
    routing::get,
    Extension, Router,
};
use futures::StreamExt;
use http::{HeaderMap, StatusCode};
use std::{collections::HashMap, sync::Arc};
use windmill_common::{
    db::UserDB,
    error::{Error, Result},
    global_settings::HTTP_ROUTE_DEFAULT_ALLOWED_ORIGINS,
    jobs::{ChosenBy, JobTriggerKind},
    runnable_ref::RunnableRef,
    triggers::{TriggerKind, TriggerMetadata},
    utils::{not_found_if_none, StripPath},
};
use windmill_store::resources::try_get_resource_from_db_as;
use windmill_trigger::TriggerMode;

#[cfg(feature = "parquet")]
use crate::job_helpers_oss::get_workspace_s3_resource;

/// Which router a request's CORS decision must be looked up in.
///
/// A preflight names the method it is asking about in
/// `Access-Control-Request-Method`; the routers are keyed by method, so without
/// that header there is nothing to look up.
fn cors_lookup_method(req: &axum::extract::Request) -> Option<HttpMethod> {
    let method = req.method();
    if method == http::Method::OPTIONS {
        req.headers()
            .get(http::header::ACCESS_CONTROL_REQUEST_METHOD)
            .and_then(|method| method.to_str().ok())
            .and_then(|method| http::Method::try_from(method).ok())
            .as_ref()
            .and_then(routable_method)
    } else {
        routable_method(method)
    }
}

/// The router key a request method maps to. `HEAD` resolves the `GET` route it
/// mirrors, and does so for a preflight naming it too: browsers send
/// `Access-Control-Request-Method: HEAD` when the HEAD carries a non-safelisted
/// header, and answering that preflight from a different route than the request
/// itself resolves is how the two come to disagree.
fn routable_method(method: &http::Method) -> Option<HttpMethod> {
    if method == http::Method::HEAD {
        Some(HttpMethod::Get)
    } else {
        HttpMethod::try_from(method).ok()
    }
}

/// The key to look a request up by, matching what `route_job` resolves it to.
///
/// `Path<StripPath>` percent-decodes before `get_http_route_trigger` builds its
/// lookup key, so decoding here is what keeps the two agreeing: on the raw path,
/// `/us%65rs` misses the trigger registered at `/users` that goes on to serve the
/// request, and the response would carry the permissive default instead of that
/// trigger's allowlist.
fn cors_lookup_path(raw_path: &str) -> Option<String> {
    let decoded = urlencoding::decode(raw_path).ok()?;
    // `StripPath::to_path` strips one leading slash and the handler trims
    // trailing ones, before a single `/` is prefixed back on.
    let stripped = decoded.strip_prefix('/').unwrap_or(&decoded);
    Some(format!("/{}", stripped.trim_end_matches('/')))
}

/// What the middleware should stamp, decided while the routers guard is held.
///
/// Deliberately small and owned: the allowlist itself never leaves the guard,
/// so a large one is scanned in place instead of being copied per request onto
/// a path an unauthenticated preflight can reach.
#[derive(Clone)]
enum CorsDecision {
    /// No allowlist applies, so the permissive default stands.
    Unrestricted,
    /// An allowlist applies. `allow_origin` is the value to echo, present only
    /// when the request's own `Origin` is on the list.
    Restricted { route_method: Option<HttpMethod>, allow_origin: Option<http::HeaderValue> },
    /// The routers could not be read, so nothing is known about this path.
    Unavailable,
}

/// Whether static websites of this workspace are served as pages of the instance's own origin,
/// where their scripts act with the session of whoever opens them, rather than in the
/// opaque-origin sandbox a single-file asset always gets. A fork never serves one unsandboxed:
/// whoever creates a fork need not be an admin of the workspace it was forked from.
async fn static_website_on_instance_origin(db: &DB, w_id: &str) -> bool {
    if !windmill_common::global_settings::STATIC_WEBSITES_ON_INSTANCE_ORIGIN
        .load(std::sync::atomic::Ordering::Relaxed)
    {
        return false;
    }
    match windmill_common::workspaces::fork_ancestor_chain(db, w_id).await {
        Ok(chain) => chain.is_empty(),
        Err(e) => {
            tracing::warn!("serving static website of {w_id} sandboxed: {e:#}");
            false
        }
    }
}

/// A browser revalidating a page keeps the headers it stored with it, so the ETag differs
/// between a sandboxed and an unsandboxed copy of the same object: turning the sandbox on
/// must not be answered with a 304 that keeps an unsandboxed page alive.
fn served_etag(e_tag: &str, sandboxed_website: bool) -> String {
    if !sandboxed_website {
        return e_tag.to_string();
    }
    match e_tag.strip_suffix('"') {
        Some(head) => format!("{head}-sandboxed\""),
        None => format!("{e_tag}-sandboxed"),
    }
}

/// Whether a route actually serves a static website, rather than merely saying
/// it does.
///
/// `is_static_website` is a caller-set flag that validation ties to nothing: a
/// route can carry it while having no assets configured and a `script_path`
/// that `route_job` runs regardless. Keying the exemption off the flag alone
/// would let one boolean disable a route's allowlist and hand its runnable back
/// the `wm_headers` escape hatch, so the assets have to be there too.
fn serves_a_static_website(trigger: &TriggerRoute) -> bool {
    trigger.is_static_website && trigger.static_asset_config.is_some()
}

/// A sandboxed page has an opaque origin, so the browser sends no session cookie with the
/// requests it makes for its own files. A website behind Windmill login therefore loads them
/// through this path segment instead: `~<token>`, placed right after the route by a redirect
/// once the visitor's session has been checked, and inherited by every relative URL. The
/// token only opens this route's own files; it never carries the visitor's session.
const STATIC_WEBSITE_ACCESS_PREFIX: char = '~';
const STATIC_WEBSITE_ACCESS_TTL_SECS: i64 = 8 * 60 * 60;

#[derive(serde::Serialize, serde::Deserialize)]
struct StaticWebsiteAccessClaims {
    /// Required, so that no other token signed with the internal secret reads as one.
    wm_static_website: String,
    workspace_id: String,
    exp: i64,
}

async fn static_website_access_token(trigger: &TriggerRoute) -> Result<String> {
    windmill_common::jwt::encode_with_internal_secret(StaticWebsiteAccessClaims {
        wm_static_website: trigger.path.clone(),
        workspace_id: trigger.workspace_id.clone(),
        exp: chrono::Utc::now().timestamp() + STATIC_WEBSITE_ACCESS_TTL_SECS,
    })
    .await
}

/// How a request reached a static website behind Windmill login.
enum StaticWebsiteAccess {
    /// Not such a website: authentication is the route's own.
    NotApplicable,
    /// Through a valid `~<token>` segment, already removed from `wm_subpath`.
    Token,
    /// Without a valid token: the visitor's session decides. `subpath` is `wm_subpath` as
    /// requested, a stale token segment included, to redirect from.
    Session { subpath: Option<String> },
}

async fn take_static_website_access(
    trigger: &TriggerRoute,
    params: &mut HashMap<String, String>,
) -> StaticWebsiteAccess {
    if !serves_a_static_website(trigger)
        || !matches!(
            trigger.authentication_method,
            AuthenticationMethod::Windmill
        )
    {
        return StaticWebsiteAccess::NotApplicable;
    }
    let subpath = params.get("wm_subpath").cloned();
    let Some(token) = subpath
        .as_deref()
        .and_then(|s| s.split('/').next())
        .and_then(|segment| segment.strip_prefix(STATIC_WEBSITE_ACCESS_PREFIX))
    else {
        return StaticWebsiteAccess::Session { subpath };
    };
    let valid =
        windmill_common::jwt::decode_with_internal_secret::<StaticWebsiteAccessClaims>(token)
            .await
            .is_ok_and(|c| {
                c.wm_static_website == trigger.path && c.workspace_id == trigger.workspace_id
            });
    let rest = subpath
        .as_deref()
        .and_then(|s| s.split_once('/'))
        .map(|(_, rest)| rest.to_string())
        .filter(|rest| !rest.is_empty());
    match rest {
        Some(rest) => params.insert("wm_subpath".to_string(), rest),
        None => params.remove("wm_subpath"),
    };
    if valid {
        StaticWebsiteAccess::Token
    } else {
        StaticWebsiteAccess::Session { subpath }
    }
}

/// Request path segments arrive decoded: written back unescaped, a `\\host` or `scheme:`
/// segment would turn the relative redirect into one to another origin, token included.
fn encode_path_segments(path: &str) -> String {
    path.split('/')
        .map(|segment| urlencoding::encode(segment).into_owned())
        .collect::<Vec<_>>()
        .join("/")
}

/// A browser resolves a relative redirect against the path it sent, still encoded, while the
/// redirect is built from the decoded one. An encoded `/`, `\\` or `.` would make them count
/// segments differently, and the token could land outside the route: such a request gets none.
fn path_segments_survive_decoding(encoded_path: &str) -> bool {
    let lower = encoded_path.to_ascii_lowercase();
    !["%2f", "%5c", "%2e"].iter().any(|e| lower.contains(e))
}

/// The relative URL that puts `~<token>` right after the route, keeping the requested file
/// and query. Relative, so it holds behind a proxy serving the API under another prefix.
fn static_website_access_location(
    raw_route_path: &str,
    subpath: Option<&str>,
    token: &str,
    query: Option<&str>,
) -> String {
    let trailing = raw_route_path.ends_with('/');
    let target = subpath
        .map(|s| match s.split_once('/') {
            Some((first, rest)) if first.starts_with(STATIC_WEBSITE_ACCESS_PREFIX) => rest,
            None if s.starts_with(STATIC_WEBSITE_ACCESS_PREFIX) => "",
            _ => s,
        })
        .filter(|s| !s.is_empty())
        .map(|s| {
            format!(
                "{}{}",
                encode_path_segments(s),
                if trailing { "/" } else { "" }
            )
        })
        .unwrap_or_default();
    let location = match subpath {
        // `.../site` resolves relative URLs from the parent directory.
        None if !trailing => {
            let route = raw_route_path.rsplit('/').next().unwrap_or_default();
            format!(
                "./{}/{STATIC_WEBSITE_ACCESS_PREFIX}{token}/{target}",
                urlencoding::encode(route)
            )
        }
        None => format!("{STATIC_WEBSITE_ACCESS_PREFIX}{token}/{target}"),
        Some(s) => format!(
            "{}{STATIC_WEBSITE_ACCESS_PREFIX}{token}/{target}",
            "../".repeat(s.matches('/').count() + usize::from(trailing))
        ),
    };
    match query.filter(|q| !q.is_empty()) {
        Some(q) => format!("{location}?{q}"),
        None => location,
    }
}

/// A static website is never subject to an allowlist, its own included. It has
/// no authentication of its own — the editor does not offer any — so it hands
/// out public files that any non-browser client can already fetch, and
/// restricting which browsers may read them protects nothing while breaking the
/// cross-origin uses that do consult CORS: a webfont, a `crossorigin` asset, a
/// `fetch`.
///
/// A single-file static asset is not exempt. That one can carry an
/// `authentication_method`, so its content need not be public, and an allowlist
/// is what keeps another origin from reading a response its own credentials
/// would not have obtained.
///
/// The CORS verdict for a request, published by whoever resolved its trigger.
///
/// The middleware stamps headers after the handler returns, but only the
/// handler knows which trigger it actually served. Re-deriving that from the
/// routers cache is a second lookup which can disagree with the first when a
/// route is edited, deleted or widened mid-request, and every ordering of the
/// two is wrong in some case. So the verdict travels with the request instead
/// of being worked out twice.
#[derive(Clone, Default)]
struct ResolvedCorsPolicy(std::sync::Arc<std::sync::OnceLock<CorsDecision>>);

impl ResolvedCorsPolicy {
    /// Record what the trigger being served allows. Called once, where the
    /// route is resolved, so the answer cannot drift from the response.
    fn publish(&self, trigger: &TriggerRoute, method: Option<HttpMethod>, headers: &HeaderMap) {
        let decision = if serves_a_static_website(trigger) {
            CorsDecision::Unrestricted
        } else {
            let instance_default = HTTP_ROUTE_DEFAULT_ALLOWED_ORIGINS.load();
            match effective_allowed_origins(
                trigger.allowed_origins.as_deref(),
                instance_default.as_slice(),
            ) {
                None => CorsDecision::Unrestricted,
                Some(allowed_origins) => CorsDecision::Restricted {
                    route_method: method,
                    allow_origin: match_origin(allowed_origins, headers.get(http::header::ORIGIN)),
                },
            }
        };
        let _ = self.0.set(decision);
    }

    fn published(&self) -> Option<CorsDecision> {
        self.0.get().cloned()
    }
}

/// Decide the CORS answer from the routers cache, for a request no handler
/// published a verdict for: a preflight, an unknown path, or any failure ahead
/// of the publish — authentication included, which runs after the route itself
/// resolves.
///
/// Loads the routers when the cache is cold, the way `get_http_route_trigger`
/// does, so a preflight is answered from the same view of the routes as the
/// request that follows it.
async fn resolve_cors_decision(
    db: &DB,
    http_method: HttpMethod,
    requested_path: &str,
    origin: Option<&http::HeaderValue>,
) -> CorsDecision {
    let routers_cache = HTTP_ROUTERS_CACHE.read().await;

    let routers_cache = if routers_cache.routers.is_empty() {
        drop(routers_cache);
        match refresh_routers(db, false).await {
            Ok((_, routers_cache)) => routers_cache,
            Err(err) => {
                tracing::error!("Could not load HTTP routers to resolve CORS: {err:#}");
                return CorsDecision::Unavailable;
            }
        }
    } else {
        routers_cache
    };

    let Some(router) = routers_cache.routers.get(&http_method) else {
        return CorsDecision::Unavailable;
    };

    let route = router.at(requested_path).ok();
    if route
        .as_ref()
        .is_some_and(|trigger| serves_a_static_website(trigger.value))
    {
        return CorsDecision::Unrestricted;
    }
    let route_allowed_origins = route
        .as_ref()
        .and_then(|trigger| trigger.value.allowed_origins.as_deref());

    let instance_default = HTTP_ROUTE_DEFAULT_ALLOWED_ORIGINS.load();
    match effective_allowed_origins(route_allowed_origins, instance_default.as_slice()) {
        None => CorsDecision::Unrestricted,
        Some(allowed_origins) => CorsDecision::Restricted {
            route_method: route.map(|_| http_method),
            allow_origin: match_origin(allowed_origins, origin),
        },
    }
}

async fn conditional_cors_middleware(
    Extension(db): Extension<DB>,
    mut req: axum::extract::Request,
    next: axum::middleware::Next,
) -> Response {
    let origin = req.headers().get(http::header::ORIGIN).cloned();
    // Owned before `next.run` consumes the request. `&Request` is not `Send`
    // (`Body` is not `Sync`), so nothing borrowed from it can cross the await.
    // The URI is carried rather than the decoded path: cloning it is a refcount
    // bump, while decoding allocates, and only the fallback below ever needs it.
    let lookup_method = cors_lookup_method(&req);
    let uri = req.uri().clone();

    let resolved = ResolvedCorsPolicy::default();
    req.extensions_mut().insert(resolved.clone());

    let mut response = next.run(req).await;

    let decision = match resolved.published() {
        // The handler resolved a trigger and said what it served under. That is
        // the policy this response was produced with, so nothing else can be
        // more authoritative.
        Some(decision) => decision,
        // No verdict was published: a preflight, an unknown path, or a request
        // that failed before reaching the publish, authentication included. No
        // runnable produced this body, so reading the cache cannot contradict
        // anything.
        None => match lookup_method.zip(cors_lookup_path(uri.path())) {
            Some((method, path)) => {
                resolve_cors_decision(&db, method, &path, origin.as_ref()).await
            }
            // Not a preflight, not a routable method, or a path that does not
            // decode.
            None => CorsDecision::Unrestricted,
        },
    };

    let headers = response.headers_mut();

    // Check existing headers first to determine what not to insert
    let mut not_insert_origin = false;
    let mut not_insert_methods = false;
    let mut not_insert_headers = false;

    for key in headers.keys() {
        if !not_insert_origin && key == http::header::ACCESS_CONTROL_ALLOW_ORIGIN {
            not_insert_origin = true;
        }
        if !not_insert_methods && key == http::header::ACCESS_CONTROL_ALLOW_METHODS {
            not_insert_methods = true;
        }
        if !not_insert_headers && key == http::header::ACCESS_CONTROL_ALLOW_HEADERS {
            not_insert_headers = true;
        }

        // Early exit if all headers are already present
        if not_insert_origin && not_insert_methods && not_insert_headers {
            break;
        }
    }

    match &decision {
        CorsDecision::Restricted { allow_origin, .. } => {
            // A configured allowlist decides, overriding any `wm_headers` value
            // the runnable set. The preflight is answered before any code runs,
            // so config is the only thing it can consult; letting the response
            // widen what the preflight advertised would make the two disagree
            // and leave the allowlist bounding nothing. A route escapes a
            // stricter instance default — `wm_headers` included — by setting
            // its own list to `*`.
            match allow_origin {
                Some(value) => {
                    headers.insert(http::header::ACCESS_CONTROL_ALLOW_ORIGIN, value.clone())
                }
                // No match: omit the header entirely so the browser blocks the
                // read, and drop any value the runnable set.
                None => headers.remove(http::header::ACCESS_CONTROL_ALLOW_ORIGIN),
            };
            // Appended, not inserted: the answer now depends on the request's
            // Origin, and a shared cache that ignores it would hand one
            // origin's response to another.
            headers.append(http::header::VARY, http::HeaderValue::from_static("origin"));
        }
        // The routers could not be read, so nothing is known about this path;
        // only a preflight or an unresolved request reaches here. Answering a
        // preflight permissively would let a disallowed origin go on to invoke
        // a runnable whose purpose may be a side effect.
        CorsDecision::Unavailable => {
            headers.remove(http::header::ACCESS_CONTROL_ALLOW_ORIGIN);
        }
        CorsDecision::Unrestricted => {
            if !not_insert_origin {
                headers.insert(
                    http::header::ACCESS_CONTROL_ALLOW_ORIGIN,
                    http::HeaderValue::from_static("*"),
                );
            }
        }
    }

    if !not_insert_methods {
        // A route accepts exactly one method, so advertising all seven
        // overstates it. Only a route under an allowlist gets the narrower
        // answer; an unrestricted one advertises the full supported set, since
        // narrowing it would say something about a route the response is not
        // otherwise willing to disclose.
        let restricted_method = match &decision {
            CorsDecision::Restricted { route_method, .. } => *route_method,
            _ => None,
        };
        headers.insert(
            http::header::ACCESS_CONTROL_ALLOW_METHODS,
            http::HeaderValue::from_static(match restricted_method {
                Some(HttpMethod::Get) => "GET, OPTIONS",
                Some(HttpMethod::Post) => "POST, OPTIONS",
                Some(HttpMethod::Put) => "PUT, OPTIONS",
                Some(HttpMethod::Delete) => "DELETE, OPTIONS",
                Some(HttpMethod::Patch) => "PATCH, OPTIONS",
                None => "GET, POST, PUT, DELETE, PATCH, HEAD, OPTIONS",
            }),
        );
    }

    if !not_insert_headers {
        headers.insert(
            http::header::ACCESS_CONTROL_ALLOW_HEADERS,
            http::HeaderValue::from_static("content-type, authorization"),
        );
    }

    response
}

pub fn http_route_trigger_handler() -> Router {
    Router::new()
        .route(
            "/{*path}",
            get(route_job)
                .post(route_job)
                .delete(route_job)
                .put(route_job)
                .patch(route_job)
                .head(|| async { "" })
                .options(|| async { "" }),
        )
        .layer(axum::middleware::from_fn(conditional_cors_middleware))
}

async fn get_http_route_trigger(
    route_path: &str,
    auth_cache: &Arc<AuthCache>,
    token: Option<&String>,
    client_ip: Option<std::net::IpAddr>,
    db: &DB,
    user_db: UserDB,
    method: &http::Method,
) -> Result<(
    TriggerRoute,
    String,
    HashMap<String, String>,
    ApiAuthed,
    StaticWebsiteAccess,
)> {
    let http_method: HttpMethod = method.try_into()?;

    let requested_path = format!("/{}", route_path);

    let routers_cache = HTTP_ROUTERS_CACHE.read().await;

    let routers_cache = if routers_cache.routers.is_empty() {
        tracing::info!("HTTP routers are not loaded, loading from db");
        // refresh_routers takes the write lock, so holding this read guard across it deadlocks.
        drop(routers_cache);
        let (_, routers_cache) = refresh_routers(db, false).await?;
        routers_cache
    } else {
        routers_cache
    };

    let router = routers_cache
        .routers
        .get(&http_method)
        .ok_or(Error::internal_err(
            "HTTP routers could not be loaded".to_string(),
        ))?;

    let trigger_match = router.at(requested_path.as_str()).ok();

    let matchit::Match { value: trigger, params } =
        not_found_if_none(trigger_match, "Trigger", requested_path.as_str())?;

    let mut params: HashMap<String, String> = params
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect();
    let static_website_access = take_static_website_access(trigger, &mut params).await;

    let username_override = if matches!(static_website_access, StaticWebsiteAccess::Token) {
        None
    } else if let AuthenticationMethod::Windmill = trigger.authentication_method {
        let opt_authed = if let Some(token) = token {
            auth_cache
                .get_authed(Some(trigger.workspace_id.clone()), token, client_ip)
                .await
        } else {
            None
        };
        if let Some(authed) = opt_authed {
            // `/r/*` bypasses the `ApiAuthed` read-only check, and a route without static
            // assets runs its runnable whatever the method, so a read-only token is refused.
            if authed.read_only && trigger.static_asset_config.is_none() {
                return Err(Error::PermissionDenied(
                    "Token is read-only. Triggering HTTP routes is not allowed.".to_string(),
                ));
            }
            check_scopes(&authed, || format!("http_triggers:read:{}", &trigger.path))?;

            // check that the user has access to the trigger
            let cache_key = (
                trigger.workspace_id.clone(),
                trigger.path.clone(),
                authed.clone(),
            );
            let exists = match HTTP_ACCESS_CACHE.get(&cache_key) {
                Some(cache_entry) if cache_entry.expiry > std::time::Instant::now() => {
                    tracing::debug!("HTTP access cache hit for route {}", trigger.path);
                    true
                }
                _ => {
                    tracing::debug!("HTTP access cache miss for route {}", trigger.path);
                    let mut tx = user_db.begin(&authed).await?;
                    let exists = sqlx::query_scalar!(
                        r#"
                        SELECT EXISTS(
                            SELECT 1
                            FROM
                                http_trigger
                            WHERE
                                workspace_id = $1 AND
                                path = $2
                        )
                        "#,
                        trigger.workspace_id,
                        trigger.path
                    )
                    .fetch_one(&mut *tx)
                    .await?
                    .unwrap_or(false);
                    if exists {
                        HTTP_ACCESS_CACHE.insert(
                            cache_key,
                            ExpiringCacheEntry {
                                value: (),
                                expiry: std::time::Instant::now()
                                    + std::time::Duration::from_secs(10),
                            },
                        );
                    }
                    exists
                }
            };
            if exists {
                Some((authed.display_username().to_owned(), authed.token_prefix))
            } else {
                return Err(Error::NotAuthorized("Unauthorized".to_string()));
            }
        } else {
            return Err(Error::NotAuthorized("Requires authentication".to_string()));
        }
    } else {
        None
    };

    // The route's caller is told that the owner cannot be resolved, not who the owner is.
    let owner_unresolved = |e: Error| match e {
        Error::NotFound(_) | Error::NotAuthorized(_) | Error::PermissionDenied(_) => {
            tracing::warn!(
                workspace_id = %trigger.workspace_id,
                route = %trigger.path,
                "HTTP route owner cannot be resolved: {e}"
            );
            Error::PermissionDenied(
                "The owner of this route can no longer run it. A workspace admin can reassign it."
                    .to_string(),
            )
        }
        e => e,
    };
    let email = windmill_common::users::get_email_from_permissioned_as(
        &trigger.permissioned_as,
        &trigger.workspace_id,
        db,
    )
    .await
    .map_err(owner_unresolved)?;
    let (username_override, caller_token_prefix) = username_override.unzip();
    let mut authed = windmill_api_auth::fetch_api_authed_from_permissioned_as(
        trigger.permissioned_as.clone(),
        email,
        &trigger.workspace_id,
        &db,
        Some(username_override.unwrap_or(format!("HTTP-{}", trigger.path))),
    )
    .await
    .map_err(owner_unresolved)?;
    // The run executes as the route's owner, but the caller's token is what started it.
    authed.token_prefix = caller_token_prefix.flatten();

    Ok((
        trigger.clone(),
        route_path.to_string(),
        params,
        authed,
        static_website_access,
    ))
}

/// On the cloud, refuses a route with an authentication on the public app domain, where only what
/// anyone can reach belongs. `Ok(true)` for an open route called on the main host, whose response
/// must go through [`refuse_page_on_main_host`].
fn check_route_host(trigger: &TriggerRoute) -> Result<bool> {
    if windmill_common::apps::anonymous_app_domain().is_none() {
        return Ok(false);
    }
    let on_public_domain = crate::public_app_layer::on_public_app_domain();
    let open = trigger.authentication_method.is_open();
    if on_public_domain && !open {
        return Err(Error::NotFound(
            "This HTTP route is not served from this domain. Its URL is in the route's settings \
             in Windmill."
                .to_string(),
        ));
    }
    Ok(open && !on_public_domain)
}

/// Off until open routes have had time to move to the public app domain: meanwhile, each page
/// served on the main host is only logged, so that their owners can be found.
const REFUSE_PAGES_ON_MAIN_HOST: bool = false;

/// Keeps pages anyone can publish off the main host. Only the response says what a route serves,
/// so the job has run by the time it is refused.
fn refuse_page_on_main_host(workspace_id: &str, route: &str, response: Response) -> Response {
    if !crate::jobs::serves_more_than_data(&response) {
        return response;
    }
    if !REFUSE_PAGES_ON_MAIN_HOST {
        tracing::warn!(
            workspace_id,
            route,
            "an open HTTP route served a page, redirect or download on the main host"
        );
        return response;
    }
    tracing::warn!(
        workspace_id,
        route,
        "refused a page, redirect or download of an open HTTP route on the main host"
    );
    // Plain text naming only the domain, never a link: the main host must not lead to it.
    Error::BadRequest(format!(
        "The route ran, but its response was refused: without authentication, web pages, \
         redirects, downloads and XML are served only from {}. Open the same path there.",
        windmill_common::apps::anonymous_app_domain().unwrap_or("the public app domain")
    ))
    .into_response()
}

async fn route_job(
    Extension(db): Extension<DB>,
    Extension(user_db): Extension<UserDB>,
    Extension(auth_cache): Extension<Arc<AuthCache>>,
    Extension(cors_policy): Extension<ResolvedCorsPolicy>,
    OptTokened { token }: OptTokened,
    windmill_common::client_ip::ClientIp(client_ip): windmill_common::client_ip::ClientIp,
    axum::extract::OriginalUri(original_uri): axum::extract::OriginalUri,
    Path(route_path): Path<StripPath>,
    headers: HeaderMap,
    args: RawHttpTriggerArgs,
) -> std::result::Result<impl IntoResponse, Response> {
    let raw_route_path = route_path.to_path();
    let route_path = raw_route_path.trim_end_matches("/");

    let (trigger, called_path, params, authed, static_website_access) = get_http_route_trigger(
        route_path,
        &auth_cache,
        token.as_ref(),
        client_ip,
        &db,
        user_db.clone(),
        &args.0.metadata.method,
    )
    .await
    .map_err(|e| e.into_response())?;

    // Publish before anything else can fail: the CORS middleware stamps this
    // response either way, and it must reflect the trigger actually served.
    cors_policy.publish(&trigger, routable_method(&args.0.metadata.method), &headers);

    let open_on_main_host = check_route_host(&trigger).map_err(|e| e.into_response())?;

    if let StaticWebsiteAccess::Session { subpath } = &static_website_access {
        let navigation = headers
            .get("sec-fetch-mode")
            .is_some_and(|mode| mode == "navigate");
        if navigation
            && args.0.metadata.method == http::Method::GET
            && path_segments_survive_decoding(original_uri.path())
            && !static_website_on_instance_origin(&db, &trigger.workspace_id).await
        {
            let token = static_website_access_token(&trigger)
                .await
                .map_err(|e| e.into_response())?;
            let location = static_website_access_location(
                raw_route_path,
                subpath.as_deref(),
                &token,
                args.0.metadata.query.as_deref(),
            );
            return Ok((
                StatusCode::FOUND,
                [
                    (http::header::LOCATION, location),
                    (http::header::CACHE_CONTROL, "no-store".to_string()),
                ],
            )
                .into_response());
        }
    }

    if trigger.script_path.is_empty() && trigger.static_asset_config.is_none() {
        return Err(Error::NotFound(format!(
            "Runnable path of HTTP route at path: {}",
            trigger.path
        ))
        .into_response());
    }

    let use_raw = match trigger.authentication_method {
        AuthenticationMethod::CustomScript | AuthenticationMethod::Signature => true,
        _ => trigger.raw_string,
    };

    let authentication_method = match trigger.authentication_method {
        AuthenticationMethod::None
        | AuthenticationMethod::Windmill
        | AuthenticationMethod::CustomScript => None,
        _ => {
            let resource_path = match trigger.authentication_resource_path {
                Some(resource_path) => resource_path,
                None => {
                    return Err(Error::BadRequest(
                        "Missing authentication resource path".to_string(),
                    )
                    .into_response())
                }
            };

            let cache_key = (
                trigger.workspace_id.clone(),
                resource_path.clone(),
                authed.clone(),
            );

            let authentication_method = match HTTP_AUTH_CACHE.get(&cache_key) {
                Some(cache_entry) if cache_entry.expiry > std::time::Instant::now() => {
                    tracing::debug!("HTTP auth method cache hit for route {}", trigger.path);
                    cache_entry.value
                }
                _ => {
                    tracing::debug!("HTTP auth method cache miss for route {}", trigger.path);
                    let auth_method = try_get_resource_from_db_as::<
                        super::http_trigger_auth::AuthenticationMethod,
                    >(
                        &authed,
                        Some(user_db.clone()),
                        &db,
                        &resource_path,
                        &trigger.workspace_id,
                    )
                    .await
                    .map_err(|e| e.into_response())?;
                    HTTP_AUTH_CACHE.insert(
                        cache_key,
                        ExpiringCacheEntry {
                            value: auth_method.clone(),
                            expiry: std::time::Instant::now() + std::time::Duration::from_secs(60),
                        },
                    );
                    auth_method
                }
            };
            Some(authentication_method)
        }
    };

    // A route serving files has no runnable to hand an upload to, and a request holding only
    // a website's access link must not write to storage as the route's owner.
    if trigger.static_asset_config.is_some()
        && matches!(args.0.body, crate::args::RawBody::Multipart(_))
    {
        return Err(Error::BadRequest(
            "This route serves files and does not accept uploads".to_string(),
        )
        .into_response());
    }

    // Processing a multipart body writes its files to workspace storage, so the route's
    // credentials are checked first. Only a signature needs the body, and a multipart body
    // has no raw form to verify one against.
    use super::http_trigger_auth::AuthenticationMethod as RouteAuth;
    let signature_auth = match authentication_method {
        Some(auth @ RouteAuth::Signature(_)) => {
            if matches!(args.0.body, crate::args::RawBody::Multipart(_)) {
                return Err(
                    super::http_trigger_auth::AuthenticationError::InvalidPayload.into_response(),
                );
            }
            Some(auth)
        }
        Some(auth) => {
            auth.authenticate_http_request(&headers, None)
                .map_err(|e| e.into_response())?;
            None
        }
        None => None,
    };

    let args = args
        .process_args(&authed, &db, &trigger.workspace_id, use_raw)
        .await
        .map_err(|e| e.into_response())?;

    if let Some(auth) = signature_auth {
        let response = auth
            .authenticate_http_request(&headers, args.0.metadata.raw_string.as_ref())
            .map_err(|e| e.into_response())?;
        if let Some(response) = response {
            return Ok(response);
        }
    }

    #[cfg(not(feature = "parquet"))]
    if trigger.static_asset_config.is_some() {
        return Err(Error::internal_err(
            "Static asset configuration is not supported in this build".to_string(),
        )
        .into_response());
    }

    #[cfg(feature = "parquet")]
    if let Some(sqlx::types::Json(config)) = trigger.static_asset_config {
        let build_static_response_f = async {
            let (_, s3_resource_opt) = get_workspace_s3_resource(
                &authed,
                &db,
                None,
                &trigger.workspace_id,
                config.storage.clone(),
            )
            .await?;
            let s3_resource = s3_resource_opt.ok_or_else(|| {
                windmill_object_store::workspace_storage_misconfigured(config.storage.as_deref())
            })?;
            let s3_client = windmill_object_store::fork_store::workspace_object_store(
                &db,
                &trigger.workspace_id,
                config.storage.as_deref(),
                &s3_resource,
            )
            .await?;

            let path = if trigger.is_static_website {
                let subpath = params
                    .get("wm_subpath")
                    .cloned()
                    .unwrap_or("index.html".to_string());
                tracing::info!("subpath: {}", subpath);
                format!("{}/{}", config.s3.trim_end_matches('/'), subpath)
            } else {
                config.s3.clone()
            };
            let path = windmill_object_store::object_store_reexports::Path::from(path);
            let s3_object = s3_client.get(&path).await;

            let s3_object = match s3_object {
                Err(
                    windmill_object_store::object_store_reexports::ObjectStoreError::NotFound {
                        ..
                    },
                ) if trigger.is_static_website => {
                    // fallback to index.html if the file is not found
                    let path = windmill_object_store::object_store_reexports::Path::from(format!(
                        "{}/index.html",
                        config.s3.trim_end_matches('/')
                    ));
                    s3_client.get(&path).await
                }
                r => r,
            };

            let s3_object = s3_object.map_err(|err| {
                tracing::warn!("Error retrieving file from S3: {:?}", err);
                let mut msg = format!("Error retrieving file: {err}");
                let mut source = std::error::Error::source(&err);
                while let Some(e) = source {
                    msg.push_str(&format!("\n  caused by: {e}"));
                    source = e.source();
                }
                Error::internal_err(msg)
            })?;

            let sandboxed = !trigger.is_static_website
                || !static_website_on_instance_origin(&db, &trigger.workspace_id).await;
            let mut response_headers = http::HeaderMap::new();
            if sandboxed {
                response_headers.insert(
                    "content-security-policy",
                    "sandbox allow-scripts allow-forms allow-popups allow-modals allow-downloads"
                        .parse()
                        .unwrap(),
                );
            }
            if !matches!(trigger.authentication_method, AuthenticationMethod::None) {
                response_headers.insert("cache-control", "private, no-cache".parse().unwrap());
            }
            if !matches!(static_website_access, StaticWebsiteAccess::NotApplicable) {
                // The page's address carries its access token.
                response_headers.insert("referrer-policy", "no-referrer".parse().unwrap());
            }
            if let Some(ref e_tag) = s3_object.meta.e_tag {
                let e_tag = served_etag(e_tag, trigger.is_static_website && sandboxed);
                if let Some(if_none_match) = headers.get(http::header::IF_NONE_MATCH) {
                    if if_none_match == e_tag.as_str() {
                        return Ok::<_, Error>((
                            StatusCode::NOT_MODIFIED,
                            response_headers,
                            axum::body::Body::empty(),
                        ));
                    }
                }
                if let Ok(e_tag) = e_tag.parse() {
                    response_headers.insert("etag", e_tag);
                }
            }
            response_headers.insert(
                "content-type",
                s3_object
                    .attributes
                    .get(&windmill_object_store::object_store_reexports::Attribute::ContentType)
                    .map(|s| s.parse().ok())
                    .flatten()
                    .unwrap_or("application/octet-stream".parse().unwrap()),
            );
            response_headers.insert("x-content-type-options", "nosniff".parse().unwrap());
            if !trigger.is_static_website {
                response_headers.insert(
                    "content-disposition",
                    config.filename.as_ref().map_or_else(
                        || {
                            s3_object
                                .attributes
                                .get(&windmill_object_store::object_store_reexports::Attribute::ContentDisposition)
                                .map(|s| s.parse().ok())
                                .flatten()
                                .unwrap_or("inline".parse().unwrap())
                        },
                        |filename| {
                            crate::args::content_disposition_inline(filename)
                                .parse()
                                .unwrap_or("inline".parse().unwrap())
                        },
                    ),
                );
            }

            let body_stream = axum::body::Body::from_stream(s3_object.into_stream());
            Ok::<_, Error>((StatusCode::OK, response_headers, body_stream))
        };
        match build_static_response_f.await {
            Ok((status, headers, body_stream)) => {
                let response = (status, headers, body_stream).into_response();
                return Ok(if open_on_main_host {
                    refuse_page_on_main_host(&trigger.workspace_id, &trigger.path, response)
                } else {
                    response
                });
            }
            Err(e) => return Err(e.into_response()),
        }
    }

    let runnable = RunnableRef::from_path(&trigger.script_path, trigger.is_flow)
        .map_err(|e| e.into_response())?;
    let runnable_format = get_runnable_format(
        RunnableId::from_ref(&runnable),
        &trigger.workspace_id,
        &db,
        &TriggerKind::Http,
    )
    .await
    .map_err(|e| e.into_response())?;

    let args = args
        .to_args_from_format(
            &trigger.route_path,
            &called_path,
            &trigger.path,
            &params,
            runnable_format,
            trigger.wrap_body,
            matches!(
                trigger.authentication_method,
                AuthenticationMethod::Windmill
            ),
        )
        .map(windmill_queue::PushArgsOwned::omit_untrusted_interpolation)
        .map_err(|e| e.into_response())?;

    let trigger_info = TriggerMetadata::new(Some(trigger.path.clone()), JobTriggerKind::Http);
    if trigger.mode == TriggerMode::Suspended {
        let _ = trigger_runnable(
            &db,
            Some(user_db),
            authed,
            ChosenBy::Deployed,
            &trigger.workspace_id,
            &runnable,
            args,
            trigger.retry.as_ref(),
            trigger.error_handler_path.as_deref(),
            trigger.error_handler_args.as_ref(),
            format!("http_trigger/{}", trigger.path),
            None,
            true,
            trigger_info,
        )
        .await
        .map_err(|e| e.into_response())?;

        return Ok((
            StatusCode::OK,
            format!(
                "Trigger {} is in suspended mode, jobs are added to the queue but suspended",
                &trigger.path
            ),
        )
            .into_response());
    }

    // Handle execution based on the execution mode
    match trigger.request_type {
        RequestType::SyncSse => {
            // Trigger the job (always async when streaming)
            let (uuid, _, early_return, has_failure_module, _) = trigger_runnable_inner(
                &db,
                None,
                Some(user_db.clone()),
                authed.clone(),
                ChosenBy::Deployed,
                &trigger.workspace_id,
                &runnable,
                args,
                trigger.retry.as_ref(),
                trigger.error_handler_path.as_deref(),
                trigger.error_handler_args.as_ref(),
                format!("http_trigger/{}", trigger.path),
                None,
                trigger_info,
                None,
            )
            .await
            .map_err(|e| e.into_response())?;

            // Set up SSE stream
            let opt_authed = Some(authed.clone());
            let opt_tokened = OptTokened { token: None };
            let (tx, rx) = tokio::sync::mpsc::channel(32);

            let stream = tokio_stream::wrappers::ReceiverStream::new(rx).map(|x| {
                format!(
                    "data: {}\n\n",
                    serde_json::to_string(&x).unwrap_or_default()
                )
            });

            start_job_update_sse_stream(
                opt_authed,
                opt_tokened,
                db.clone(),
                trigger.workspace_id.clone(),
                uuid,
                None,
                None,
                None,
                None,
                Some(true),
                Some(true),
                None,
                None,
                tx,
                None,
                early_return,
                has_failure_module,
                false,
            );

            let body = axum::body::Body::from_stream(
                stream.map(std::result::Result::<_, std::convert::Infallible>::Ok),
            );

            Ok(Response::builder()
                .status(200)
                .header("Content-Type", "text/event-stream")
                .header("Cache-Control", "no-cache")
                .body(body)
                .map_err(|e| Error::internal_err(e.to_string()).into_response())?)
        }
        RequestType::Async => trigger_runnable(
            &db,
            Some(user_db),
            authed,
            ChosenBy::Deployed,
            &trigger.workspace_id,
            &runnable,
            args,
            trigger.retry.as_ref(),
            trigger.error_handler_path.as_deref(),
            trigger.error_handler_args.as_ref(),
            format!("http_trigger/{}", trigger.path),
            None,
            false,
            trigger_info,
        )
        .await
        .map_err(|e| e.into_response()),
        RequestType::Sync => trigger_runnable_and_wait_for_result(
            &db,
            Some(user_db),
            authed,
            ChosenBy::Deployed,
            &trigger.workspace_id,
            &runnable,
            args,
            trigger.retry.as_ref(),
            trigger.error_handler_path.as_deref(),
            trigger.error_handler_args.as_ref(),
            format!("http_trigger/{}", trigger.path),
            trigger_info,
        )
        .await
        .map(|response| {
            if open_on_main_host {
                refuse_page_on_main_host(&trigger.workspace_id, &trigger.path, response)
            } else {
                response
            }
        })
        .map_err(|e| e.into_response()),
    }
}

#[cfg(test)]
mod tests {
    use super::static_website_access_location as location;

    /// Each case resolves, against the requested URL, to `<route>/~T/<file>`.
    #[test]
    fn access_redirect_keeps_the_requested_file() {
        assert_eq!(location("ws/site", None, "T", None), "./site/~T/");
        // Decoded segments are written back escaped, so the target stays under the route.
        assert_eq!(
            location("ws/site/\\\\evil.test", None, "T", None),
            "./%5C%5Cevil.test/~T/"
        );
        assert_eq!(
            location("ws/site/a", Some("\\\\evil.test/x?y#z"), "T", None),
            "../~T/%5C%5Cevil.test/x%3Fy%23z"
        );
        assert_eq!(location("ws/site/", None, "T", None), "~T/");
        assert_eq!(location("ws/site/app", Some("app"), "T", None), "~T/app");
        assert_eq!(
            location("ws/site/a/b.html", Some("a/b.html"), "T", Some("x=1")),
            "../~T/a/b.html?x=1"
        );
        assert_eq!(location("ws/site/a/", Some("a"), "T", None), "../~T/a/");
        assert!(super::path_segments_survive_decoding(
            "/api/r/ws/site/a/b%20c.html"
        ));
        for encoded in [
            "/api/r/ws/site/a%2Fb",
            "/api/r/ws/site/%5Cx",
            "/api/r/ws/site/%2E%2E/x",
        ] {
            assert!(!super::path_segments_survive_decoding(encoded), "{encoded}");
        }
        // Resolved by a browser against the URL it sent, the redirect stays under the route.
        for (sent, raw, subpath) in [
            ("site", "ws/site", None),
            ("site/", "ws/site/", None),
            (
                "site/a/b%20c.html",
                "ws/site/a/b c.html",
                Some("a/b c.html"),
            ),
            ("site/%3F/x", "ws/site/?/x", Some("?/x")),
            ("site/~old/a/", "ws/site/~old/a/", Some("~old/a")),
        ] {
            let base = url::Url::parse(&format!("https://h/api/r/ws/{sent}")).unwrap();
            assert!(super::path_segments_survive_decoding(base.path()));
            let target = base.join(&location(raw, subpath, "T", None)).unwrap();
            assert!(
                target.path().starts_with("/api/r/ws/site/~T/"),
                "{sent} -> {target}"
            );
        }
        // A stale token is replaced, not nested.
        assert_eq!(location("ws/site/~old", Some("~old"), "T", None), "~T/");
        assert_eq!(
            location("ws/site/~old/a/b.html", Some("~old/a/b.html"), "T", None),
            "../../~T/a/b.html"
        );
    }
}
