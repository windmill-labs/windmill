use std::collections::HashMap;

use axum::{
    extract::{FromRequest, Multipart, Query, Request},
    http::HeaderMap,
    response::{IntoResponse, Response},
};
use base64::{engine::general_purpose::STANDARD as BASE64_STANDARD, Engine as _};
use bytes::Bytes;
use http::header::{AUTHORIZATION, CONTENT_TYPE, COOKIE};
use serde::{Deserialize, Serialize};
use serde_json::value::RawValue;
use sqlx::types::JsonRawValue;
use tower_cookies::Cookie;
use windmill_common::{
    error::Error,
    jobs::WM_TRACEPARENT,
    triggers::{RunnableFormat, RunnableFormatVersion, TriggerKind},
    users::COOKIE_NAME,
    worker::to_raw_value,
    DB, OTEL_TRACING_ENABLED,
};
use windmill_queue::PushArgsOwned;

use crate::{
    db::ApiAuthed,
    jobs::runs_only_named_runnables,
    triggers::trigger_helpers::{get_runnable_format, FlowId, RunnableId, ScriptId},
    utils::check_scopes,
};

#[derive(Debug)]
pub enum RawBody {
    Json(String),
    CEJson(String),
    Text(String),
    Xml(String),
    UrlEncoded(Bytes),
    Multipart(Multipart),
    RawBytes(Bytes),
    Empty,
}

#[derive(Debug, Clone, Serialize)]
#[serde(untagged)]
pub enum Body {
    HashMap(HashMap<String, Box<RawValue>>),
    NoHashMap(Box<RawValue>),
}

#[derive(Debug, Clone, Default)]
pub struct WebhookArgsMetadata {
    pub raw_string: Option<String>,
    pub headers: HeaderMap,
    pub query: Option<String>,
    pub method: http::Method,
    pub query_wrap_body: bool,
    pub query_use_raw: bool,
    pub query_include_header: Option<String>,
    pub query_include_query: Option<String>,
}

pub struct RawWebhookArgs {
    pub body: RawBody,
    pub metadata: WebhookArgsMetadata,
}

#[derive(Debug, Clone)]
pub struct WebhookArgs {
    pub body: Body,
    pub metadata: WebhookArgsMetadata,
}

/// `inline` `Content-Disposition` value naming `filename`, always pure ASCII.
///
/// Raw non-ASCII bytes in the header are stored as-is by the object store, which
/// then fails to read the attribute back (`HeaderValue::to_str`), turning every
/// download of the object into a 500. A name that is not printable ASCII is
/// therefore sent as RFC 6266 `filename*=UTF-8''<percent-encoded>`, after a
/// `filename="..."` fallback where each such character is replaced by `_`.
#[cfg_attr(not(feature = "parquet"), allow(dead_code))]
pub(crate) fn content_disposition_inline(filename: &str) -> String {
    let mut fallback = String::with_capacity(filename.len());
    let mut lossy = false;
    for c in filename.chars() {
        match c {
            '"' | '\\' => {
                fallback.push('\\');
                fallback.push(c);
            }
            ' '..='~' => fallback.push(c),
            _ => {
                fallback.push('_');
                lossy = true;
            }
        }
    }
    if lossy {
        format!(
            "inline; filename=\"{fallback}\"; filename*=UTF-8''{}",
            urlencoding::encode(filename)
        )
    } else {
        format!("inline; filename=\"{fallback}\"")
    }
}

// capture
//

/// One multipart part's value, kept in body order so that repeated field names
/// can be grouped without dropping any of them.
#[cfg(any(feature = "parquet", test))]
enum MultipartValue {
    Text(String),
    File(serde_json::Value),
}

/// Collapse multipart parts into one value per field name: a name sent once
/// stays a scalar, a name sent several times becomes an array of its values in
/// body order. A name that carried a file is always an array, even for a single
/// file, since that is the shape scripts have been typed against since #5002.
#[cfg(any(feature = "parquet", test))]
fn collapse_multipart_fields(
    parts: Vec<(String, MultipartValue)>,
) -> HashMap<String, Box<RawValue>> {
    let mut grouped: HashMap<String, (Vec<serde_json::Value>, bool)> = HashMap::new();

    for (name, value) in parts {
        let (values, has_file) = grouped.entry(name).or_insert_with(|| (vec![], false));
        match value {
            MultipartValue::Text(text) => values.push(serde_json::Value::String(text)),
            MultipartValue::File(file) => {
                values.push(file);
                *has_file = true;
            }
        }
    }

    grouped
        .into_iter()
        .map(|(name, (mut values, has_file))| {
            let value = match (has_file, values.len()) {
                (false, 1) => values.remove(0),
                _ => serde_json::Value::Array(values),
            };
            (name, to_raw_value(&value))
        })
        .collect()
}

impl RawWebhookArgs {
    #[cfg(not(feature = "parquet"))]
    pub async fn process_multipart(
        _multipart: Multipart,
        _authed: &ApiAuthed,
        _db: &DB,
        _w_id: &str,
    ) -> Result<HashMap<String, Box<RawValue>>, Error> {
        return Err(Error::BadRequest(format!(
            "multipart/form-data requires the parquet feature"
        )));
    }

    #[cfg(feature = "parquet")]
    async fn process_multipart(
        mut multipart: Multipart,
        authed: &ApiAuthed,
        db: &DB,
        w_id: &str,
    ) -> Result<HashMap<String, Box<RawValue>>, Error> {
        #[cfg(not(feature = "enterprise"))]
        use crate::job_helpers_oss::{
            bump_storage_usage, ce_storage_quota_remaining, spawn_storage_usage_recount_floored,
        };
        use crate::job_helpers_oss::{
            get_random_file_name, get_workspace_s3_resource, upload_file_internal,
        };
        use futures::TryStreamExt;
        use windmill_object_store::fork_store::workspace_object_store;
        use windmill_object_store::object_store_reexports::{Attribute, Attributes};

        let (_, s3_resource) = get_workspace_s3_resource(authed, db, None, w_id, None).await?;

        if let Some(s3_resource) = s3_resource {
            let s3_client = workspace_object_store(db, w_id, None, &s3_resource).await?;

            let mut parts: Vec<(String, MultipartValue)> = Vec::new();

            while let Some(field) = multipart.next_field().await.map_err(|e| {
                Error::BadRequest(format!("Error reading multipart field: {}", e.body_text()))
            })? {
                if let Some(name) = field.name().map(|x| x.to_string()) {
                    if field.file_name().is_some() {
                        let content_type = field
                            .content_type()
                            .unwrap_or("application/octet-stream")
                            .to_string();
                        let ext = field
                            .file_name()
                            .and_then(|x| x.split('.').last())
                            .map(|x| x.to_string());
                        let filename = field.file_name().map(|x| x.to_string());

                        let file_key = get_random_file_name(ext);

                        let options = Attributes::from_iter(vec![
                            (Attribute::ContentType, content_type),
                            (
                                Attribute::ContentDisposition,
                                if let Some(filename) = filename {
                                    content_disposition_inline(&filename)
                                } else {
                                    "inline".to_string()
                                },
                            ),
                        ])
                        .into();

                        let bytes_stream = field
                            .into_stream()
                            .map_err(|err| std::io::Error::new(std::io::ErrorKind::Other, err));

                        // file_key is always freshly random here, so this never
                        // overwrites an existing object; the full size is the delta.
                        #[cfg(not(feature = "enterprise"))]
                        let max_size =
                            Some(ce_storage_quota_remaining(db, w_id, None).await? as usize);
                        #[cfg(feature = "enterprise")]
                        let max_size: Option<usize> = None;

                        match upload_file_internal(
                            s3_client.clone(),
                            &file_key,
                            bytes_stream,
                            options,
                            max_size,
                        )
                        .await
                        {
                            Ok((_, _size)) => {
                                #[cfg(not(feature = "enterprise"))]
                                bump_storage_usage(
                                    db,
                                    w_id,
                                    windmill_object_store::DEFAULT_STORAGE,
                                    _size as i64,
                                )
                                .await;
                            }
                            Err(e) => {
                                #[cfg(not(feature = "enterprise"))]
                                spawn_storage_usage_recount_floored(db, w_id);
                                return Err(e);
                            }
                        }

                        parts.push((
                            name,
                            MultipartValue::File(serde_json::json!({ "s3": &file_key })),
                        ));
                    } else {
                        parts.push((
                            name,
                            MultipartValue::Text(field.text().await.unwrap_or_default()),
                        ));
                    }
                }
            }

            Ok(collapse_multipart_fields(parts))
        } else {
            Err(Error::BadRequest(format!(
                "You need to connect your workspace to an S3 bucket to use multipart/form-data"
            )))
        }
    }

    pub async fn process_args(
        self,
        authed: &ApiAuthed,
        db: &DB,
        w_id: &str,
        force_use_raw: Option<bool>,
    ) -> Result<WebhookArgs, Error> {
        let use_raw = force_use_raw.unwrap_or(self.metadata.query_use_raw);

        match self.body {
            RawBody::Multipart(multipart) => {
                let body = Self::process_multipart(multipart, authed, db, w_id).await?;
                Ok(WebhookArgs { body: Body::HashMap(body), metadata: self.metadata })
            }
            RawBody::Empty => {
                let mut metadata = self.metadata;
                if use_raw {
                    metadata.raw_string = Some("".to_string());
                }
                Ok(WebhookArgs { body: Body::HashMap(HashMap::new()), metadata })
            }
            RawBody::Text(s) | RawBody::Xml(s) => Ok(WebhookArgs {
                body: Body::HashMap(HashMap::new()),
                metadata: WebhookArgsMetadata { raw_string: Some(s), ..self.metadata },
            }),
            RawBody::RawBytes(bytes) => {
                let s = match String::from_utf8(bytes.to_vec()) {
                    Ok(s) => s,
                    Err(e) => BASE64_STANDARD.encode(e.into_bytes()),
                };
                Ok(WebhookArgs {
                    body: Body::HashMap(HashMap::new()),
                    metadata: WebhookArgsMetadata { raw_string: Some(s), ..self.metadata },
                })
            }
            RawBody::UrlEncoded(bytes) => {
                let mut metadata = self.metadata;
                if use_raw {
                    let raw_string = String::from_utf8(bytes.to_vec())
                        .map_err(|e| Error::BadRequest(format!("invalid utf8: {}", e)))?;
                    metadata.raw_string = Some(raw_string);
                }
                let payload: HashMap<String, Option<String>> = serde_urlencoded::from_bytes(&bytes)
                    .map_err(|e| Error::BadRequest(format!("invalid urlencoded data: {}", e)))?;
                let payload = payload
                    .into_iter()
                    .map(|(k, v)| (k, to_raw_value(&v)))
                    .collect::<HashMap<_, _>>();

                Ok(WebhookArgs { body: Body::HashMap(payload), metadata })
            }
            RawBody::Json(s) => WebhookArgs::from_json(self.metadata, use_raw, s).await,
            RawBody::CEJson(s) => WebhookArgs::from_ce_json(self.metadata, use_raw, s).await,
        }
    }

    pub async fn to_main_args(
        self,
        authed: &ApiAuthed,
        db: &DB,
        w_id: &str,
    ) -> Result<PushArgsOwned, Error> {
        let args = self.process_args(authed, db, w_id, None).await?;
        args.to_main_args()
    }

    pub async fn to_args_from_runnable(
        self,
        authed: &ApiAuthed,
        db: &DB,
        w_id: &str,
        runnable_id: RunnableId,
        skip_preprocessor: Option<bool>,
    ) -> Result<PushArgsOwned, Error> {
        let args = self.process_args(authed, db, w_id, None).await?;
        args.to_args_from_runnable(authed, db, w_id, runnable_id, skip_preprocessor)
            .await
    }
}

/// A token that may run only named runnables is the credential a webhook caller holds, and a
/// preprocessor or a check on `wm_event_meta` may be what authenticates that caller (a signature
/// check, for instance), so such a token cannot skip either: skipping leaves `wm_event_meta` to the
/// caller instead of the server.
///
/// Reads the runnable without the caller's permissions, so it first refuses a token whose run
/// scopes do not name that runnable: some routes build their args before their own scope check.
pub async fn refuse_preprocessor_skip(
    authed: &ApiAuthed,
    db: &DB,
    w_id: &str,
    runnable_id: &RunnableId,
    skip_preprocessor: Option<bool>,
) -> Result<(), Error> {
    if !skip_preprocessor.unwrap_or(false) || !runs_only_named_runnables(authed) {
        return Ok(());
    }
    let Some(scope) = run_scope(db, w_id, runnable_id).await? else {
        return Ok(());
    };
    check_scopes(authed, || scope)?;
    let format = get_runnable_format(runnable_id.clone(), w_id, db, &TriggerKind::Webhook).await?;
    if format.has_preprocessor || format.takes_wm_event_meta {
        return Err(Error::BadRequest(
            "a token scoped to specific runnables cannot set `skip_preprocessor` on a runnable \
             with a preprocessor or a `wm_event_meta` argument"
                .to_string(),
        ));
    }
    Ok(())
}

/// The `jobs:run:<kind>:<path>` scope a token needs to run `runnable_id`, or `None` for a hub
/// script or a version or hash this workspace does not have (the route refuses those itself).
async fn run_scope(db: &DB, w_id: &str, runnable_id: &RunnableId) -> Result<Option<String>, Error> {
    let (kind, path) = match runnable_id {
        RunnableId::HubScript(_) => return Ok(None),
        RunnableId::FlowId(FlowId::FlowPath(r)) => ("flows", Some(r.path().to_string())),
        RunnableId::ScriptId(ScriptId::ScriptPath(r)) => ("scripts", Some(r.path().to_string())),
        RunnableId::FlowId(FlowId::FlowVersion(version)) => (
            "flows",
            sqlx::query_scalar("SELECT path FROM flow_version WHERE id = $1 AND workspace_id = $2")
                .bind(version)
                .bind(w_id)
                .fetch_optional(db)
                .await?,
        ),
        RunnableId::ScriptId(ScriptId::ScriptHash(hash)) => (
            "scripts",
            sqlx::query_scalar("SELECT path FROM script WHERE hash = $1 AND workspace_id = $2")
                .bind(hash.0)
                .bind(w_id)
                .fetch_optional(db)
                .await?,
        ),
    };
    Ok(path.map(|path| format!("jobs:run:{kind}:{path}")))
}

#[derive(Serialize)]
struct WebhookPreprocessorEvent {
    kind: String,
    body: Box<RawValue>,
    raw_string: Option<String>,
    headers: HashMap<String, Box<RawValue>>,
    query: HashMap<String, Box<RawValue>>,
}

#[derive(Serialize)]
struct WebhookWmEventMeta {
    kind: &'static str,
    headers: HashMap<String, Box<RawValue>>,
    query: HashMap<String, Box<RawValue>>,
}

impl WebhookArgs {
    pub fn to_main_args(self) -> Result<PushArgsOwned, Error> {
        self.to_args_from_format(RunnableFormat {
            has_preprocessor: false,
            version: RunnableFormatVersion::V2,
            takes_wm_event_meta: false,
        })
    }

    pub async fn to_args_from_runnable(
        self,
        authed: &ApiAuthed,
        db: &DB,
        w_id: &str,
        runnable_id: RunnableId,
        skip_preprocessor: Option<bool>,
    ) -> Result<PushArgsOwned, Error> {
        refuse_preprocessor_skip(authed, db, w_id, &runnable_id, skip_preprocessor).await?;
        if skip_preprocessor.unwrap_or(false) {
            self.to_main_args()
        } else {
            let runnable_format =
                get_runnable_format(runnable_id, w_id, db, &TriggerKind::Webhook).await?;

            self.to_args_from_format(runnable_format)
        }
    }

    pub fn to_args_from_format(
        self,
        runnable_format: RunnableFormat,
    ) -> Result<PushArgsOwned, Error> {
        // Capture the inbound W3C `traceparent` before `self.metadata` is
        // consumed below. Read back at root-job completion to link the job's
        // OTLP span to the originating distributed trace. Deliberately bypasses
        // the header whitelist, and is gated to OTel-enabled instances so others
        // don't get a stray `_wm_traceparent` arg key.
        let trace_context = inbound_traceparent(&self.metadata.headers);

        let wm_event_meta = runnable_format.takes_wm_event_meta.then(|| {
            to_raw_value(&WebhookWmEventMeta {
                kind: "webhook",
                headers: build_headers(&self.metadata.headers, None, true, true),
                query: build_query(self.metadata.query.as_deref(), None, true, true),
            })
        });

        // Webhooks are authenticated by Windmill (a webhook capture stands in for one).
        let headers = build_headers(
            &self.metadata.headers,
            self.metadata.query_include_header,
            runnable_format.has_preprocessor,
            true,
        );

        let query = build_query(
            self.metadata.query.as_deref(),
            self.metadata.query_include_query,
            runnable_format.has_preprocessor,
            true,
        );

        let mut push_args = match runnable_format {
            RunnableFormat {
                has_preprocessor: true, version: RunnableFormatVersion::V2, ..
            } => {
                let mut args = HashMap::new();

                args.insert(
                    "event".to_string(),
                    to_raw_value(&WebhookPreprocessorEvent {
                        kind: "webhook".to_string(),
                        body: to_raw_value(&self.body),
                        raw_string: self.metadata.raw_string,
                        headers,
                        query,
                    }),
                );

                PushArgsOwned { args, extra: None }
            }
            RunnableFormat { has_preprocessor, .. } => {
                let mut extra = HashMap::new();

                let WebhookArgsMetadata { query_wrap_body, raw_string, .. } = self.metadata;

                for (k, v) in headers {
                    extra.insert(k, v);
                }

                for (k, v) in query {
                    extra.insert(k, v);
                }

                if let Some(raw_string) = raw_string {
                    extra.insert("raw_string".to_string(), to_raw_value(&raw_string));
                }

                if has_preprocessor {
                    // if has preprocessor, it has to be v1
                    extra.insert(
                        "wm_trigger".to_string(),
                        to_raw_value(&serde_json::json!({
                            "kind": "webhook",
                        })),
                    );
                }

                let extra = if extra.is_empty() { None } else { Some(extra) };

                match self.body {
                    Body::HashMap(mut body) => {
                        if query_wrap_body {
                            body = HashMap::from([("body".to_string(), to_raw_value(&body))]);
                        }
                        PushArgsOwned { args: body, extra }
                    }
                    Body::NoHashMap(args) => {
                        let mut hm = HashMap::new();
                        hm.insert("body".to_string(), args);
                        PushArgsOwned { args: hm, extra }
                    }
                }
            }
        };

        if let Some(wm_event_meta) = wm_event_meta {
            push_args.insert_wm_event_meta(wm_event_meta);
        }

        // `_wm_traceparent` is Windmill-controlled: strip any caller-supplied
        // value (e.g. smuggled through the request body) so only the header we
        // captured above can become the job's inbound trace context. Then stash
        // the captured value as a reserved arg key — it rides the `args` jsonb
        // like `_ENTRYPOINT_OVERRIDE`; normal scripts never see it (args are
        // bound by declared parameter name).
        push_args.args.remove(WM_TRACEPARENT);
        if let Some(ref mut extra) = push_args.extra {
            extra.remove(WM_TRACEPARENT);
        }
        if let Some(trace_context) = trace_context {
            let raw = to_raw_value(&trace_context);
            match push_args.extra {
                Some(ref mut extra) => {
                    extra.insert(WM_TRACEPARENT.to_string(), raw);
                }
                None => {
                    push_args.args.insert(WM_TRACEPARENT.to_string(), raw);
                }
            }
        }

        Ok(push_args)
    }
}

#[derive(Deserialize)]
pub struct RequestQuery {
    pub raw: Option<bool>,
    pub wrap_body: Option<bool>,
    pub include_header: Option<String>,
    pub include_query: Option<String>,
}

async fn req_to_string<S: Send + Sync>(
    req: Request<axum::body::Body>,
    _state: &S,
) -> Result<String, Response> {
    let bytes = Bytes::from_request(req, _state)
        .await
        .map_err(IntoResponse::into_response)?;
    String::from_utf8(bytes.to_vec())
        .map_err(|e| Error::BadRequest(format!("invalid utf8: {}", e)).into_response())
}

pub async fn try_from_request_body<S>(
    request: Request,
    _state: &S,
    is_http_trigger: bool,
) -> Result<RawWebhookArgs, Response>
where
    S: Send + Sync,
{
    let (content_type, metadata) = {
        let headers_map = request.headers();
        let content_type_header = headers_map.get(CONTENT_TYPE);
        let content_type = content_type_header.and_then(|value| value.to_str().ok());
        let uri = request.uri();
        let request_query = Query::<RequestQuery>::try_from_uri(uri).unwrap().0;

        let query = uri.query().map(|s| s.to_owned());
        let raw = !is_http_trigger && request_query.raw.unwrap_or(false);
        let wrap_body = !is_http_trigger && request_query.wrap_body.unwrap_or(false);
        (
            content_type,
            WebhookArgsMetadata {
                headers: headers_map.clone(),
                query,
                method: request.method().clone(),
                raw_string: None,
                query_wrap_body: wrap_body,
                query_use_raw: raw,
                query_include_header: request_query.include_header,
                query_include_query: request_query.include_query,
            },
        )
    };

    let no_content_type = content_type.is_none();
    if no_content_type || content_type.unwrap().starts_with("application/json") {
        let bytes = Bytes::from_request(request, _state)
            .await
            .map_err(IntoResponse::into_response)?;
        // A request carries a body only when it signals one with Content-Length or
        // Transfer-Encoding (RFC 9112 §6), yet it may advertise a Content-Type
        // regardless. An empty body is therefore no args, not a malformed document.
        if bytes.is_empty() {
            Ok(RawWebhookArgs { body: RawBody::Empty, metadata })
        } else {
            let str = String::from_utf8(bytes.to_vec())
                .map_err(|e| Error::BadRequest(format!("invalid utf8: {}", e)).into_response())?;
            Ok(RawWebhookArgs { body: RawBody::Json(str), metadata })
        }
    } else if content_type
        .unwrap()
        .starts_with("application/cloudevents+json")
    {
        let str = req_to_string(request, _state).await?;

        Ok(RawWebhookArgs { body: RawBody::CEJson(str), metadata })
    } else if content_type
        .unwrap()
        .starts_with("application/cloudevents-batch+json")
    {
        Err(
            Error::BadRequest(format!("Cloud events batching is not supported yet"))
                .into_response(),
        )
    } else if content_type.unwrap().starts_with("text/plain") {
        let str = req_to_string(request, _state).await?;
        Ok(RawWebhookArgs { body: RawBody::Text(str), metadata })
    } else if content_type
        .unwrap()
        .starts_with("application/x-www-form-urlencoded")
    {
        let bytes = Bytes::from_request(request, _state)
            .await
            .map_err(IntoResponse::into_response)?;

        Ok(RawWebhookArgs { body: RawBody::UrlEncoded(bytes), metadata })
    } else if content_type.unwrap().starts_with("application/xml")
        || content_type.unwrap().starts_with("text/xml")
    {
        let str = req_to_string(request, _state).await?;
        Ok(RawWebhookArgs { body: RawBody::Xml(str), metadata })
    } else if content_type.unwrap().starts_with("multipart/form-data") {
        let multipart = Multipart::from_request(request, _state)
            .await
            .map_err(IntoResponse::into_response)?;

        Ok(RawWebhookArgs { body: RawBody::Multipart(multipart), metadata })
    } else {
        let bytes = Bytes::from_request(request, _state)
            .await
            .map_err(IntoResponse::into_response)?;
        Ok(RawWebhookArgs { body: RawBody::RawBytes(bytes), metadata })
    }
}

impl<S> FromRequest<S> for RawWebhookArgs
where
    S: Send + Sync,
{
    type Rejection = Response;

    async fn from_request(request: Request, _state: &S) -> Result<Self, Self::Rejection> {
        let args = try_from_request_body(request, _state, false).await?;

        Ok(args)
    }
}

lazy_static::lazy_static! {
    static ref INCLUDE_HEADERS: Vec<String> = std::env::var("INCLUDE_HEADERS")
        .ok().map(|x| x
        .split(',')
        .map(|s| s.to_string())
        .collect()).unwrap_or_default();
}

/// Extract the inbound W3C `traceparent` header so the enqueued job can be
/// linked back to the originating distributed trace. Returns `None` when OTel
/// tracing is disabled (so non-tracing instances don't accumulate a stray
/// reserved arg key) or when no `traceparent` header is present. The W3C format
/// is not validated here — it is checked later at use time
/// (`valid_w3c_traceparent` for the env, EE `span_cx_from_traceparent` for the
/// span).
fn inbound_traceparent(headers: &HeaderMap) -> Option<String> {
    if !OTEL_TRACING_ENABLED.load(std::sync::atomic::Ordering::Relaxed) {
        return None;
    }
    headers
        .get("traceparent")
        .and_then(|v| v.to_str().ok())
        .map(|s| s.to_string())
}

/// A header's value as a runnable or a capture sees it, `None` to withhold it.
///
/// Windmill's session cookie is never forwarded: browsers attach it on their own, so it would hand
/// the visitor's session to whoever wrote the runnable. Other cookies are kept. When the request
/// was authenticated by Windmill (`windmill_authed`), its bearer token is withheld as well.
fn forwarded_header_value(
    name: &str,
    value: &http::HeaderValue,
    windmill_authed: bool,
) -> Option<String> {
    let value = value.to_str().unwrap_or("");
    if name.eq_ignore_ascii_case(COOKIE.as_str()) {
        // Parsed the way `extract_token` reads it, so an encoded name is caught too.
        let other_cookies = value
            .split(';')
            .filter(|c| !Cookie::parse_encoded(*c).is_ok_and(|c| c.name() == COOKIE_NAME))
            .map(str::trim)
            .collect::<Vec<_>>();
        return (!other_cookies.is_empty()).then(|| other_cookies.join("; "));
    }
    if windmill_authed
        && name.eq_ignore_ascii_case(AUTHORIZATION.as_str())
        && value.starts_with("Bearer ")
    {
        return None;
    }
    Some(value.to_string())
}

/// `windmill_authed`: the caller was authenticated by Windmill, so `Authorization: Bearer` carries
/// their Windmill token. See `forwarded_header_value`.
pub fn build_headers(
    headers: &HeaderMap,
    include_header: Option<String>,
    include_all_headers: bool,
    windmill_authed: bool,
) -> HashMap<String, Box<RawValue>> {
    let mut selected_headers = HashMap::new();

    if include_all_headers {
        for (k, v) in headers.iter() {
            if let Some(v) = forwarded_header_value(k.as_str(), v, windmill_authed) {
                selected_headers.insert(k.to_string(), to_raw_value(&v));
            }
        }
    } else {
        let whitelist = include_header
            .map(|s| s.split(",").map(|s| s.to_string()).collect::<Vec<_>>())
            .unwrap_or_default();
        whitelist
            .iter()
            .chain(INCLUDE_HEADERS.iter())
            .for_each(|h| {
                if let Some(v) = headers
                    .get(h)
                    .and_then(|v| forwarded_header_value(h, v, windmill_authed))
                {
                    selected_headers.insert(
                        h.to_string().to_lowercase().replace('-', "_"),
                        to_raw_value(&v),
                    );
                }
            });
    }
    selected_headers
}

pub fn build_query(
    query: Option<&str>,
    include_query: Option<String>,
    include_all_query: bool,
    windmill_authed: bool,
) -> HashMap<String, Box<RawValue>> {
    let Some(query) = query else {
        return HashMap::new();
    };
    // `?token=` is a Windmill credential when Windmill authenticated the request.
    let withheld = |k: &str| windmill_authed && k == "token";

    if include_all_query {
        let queries =
            serde_urlencoded::from_str::<HashMap<String, String>>(&query).unwrap_or_default();
        queries
            .into_iter()
            .filter(|(k, _)| !withheld(k))
            .map(|(k, v)| (k, to_raw_value(&v)))
            .collect()
    } else {
        let parse_query_args = include_query
            .map(|s| s.split(",").map(|p| p.to_string()).collect::<Vec<_>>())
            .unwrap_or_default();
        let mut args = HashMap::new();
        if !parse_query_args.is_empty() {
            let queries =
                serde_urlencoded::from_str::<HashMap<String, String>>(&query).unwrap_or_default();
            parse_query_args
                .iter()
                .filter(|h| !withheld(h))
                .for_each(|h| {
                    if let Some(v) = queries.get(h) {
                        args.insert(h.to_string(), to_raw_value(v));
                    }
                });
        }
        args
    }
}

fn restructure_cloudevents_metadata(
    mut p: HashMap<String, Box<RawValue>>,
) -> Result<HashMap<String, Box<RawValue>>, Error> {
    let data = p
        .remove("data")
        .unwrap_or_else(|| to_raw_value(&serde_json::Value::Null));
    let str = data.to_string();

    let wrap_body = str.len() > 0 && str.chars().next().unwrap() != '{';

    if wrap_body {
        let args = serde_json::from_str::<Option<Box<RawValue>>>(&str)
            .map_err(|e| Error::BadRequest(format!("invalid json: {}", e)))?
            .unwrap_or_else(|| to_raw_value(&serde_json::Value::Null));
        let mut hm = HashMap::new();
        hm.insert("body".to_string(), args);
        hm.insert("WEBHOOK__METADATA__".to_string(), to_raw_value(&p));
        Ok(hm)
    } else {
        let mut hm = serde_json::from_str::<Option<HashMap<String, Box<JsonRawValue>>>>(&str)
            .map_err(|e| Error::BadRequest(format!("invalid json: {}", e)))?
            .unwrap_or_else(HashMap::new);
        hm.insert("WEBHOOK__METADATA__".to_string(), to_raw_value(&p));
        Ok(hm)
    }
}

impl WebhookArgs {
    async fn from_json(
        mut metadata: WebhookArgsMetadata,
        use_raw: bool,
        str: String,
    ) -> Result<Self, Error> {
        if use_raw {
            metadata.raw_string = Some(str.clone());
        }

        let no_hashmap = str.len() > 0 && str.chars().next().unwrap() != '{';

        if no_hashmap {
            let args = serde_json::from_str::<Option<Box<RawValue>>>(&str)
                .map_err(|e| Error::BadRequest(format!("invalid json: {}", e)))?
                .unwrap_or_else(|| to_raw_value(&serde_json::Value::Null));

            Ok(Self { body: Body::NoHashMap(args), metadata })
        } else {
            let hm = serde_json::from_str::<Option<HashMap<String, Box<JsonRawValue>>>>(&str)
                .map_err(|e| Error::BadRequest(format!("invalid json: {}", e)))?
                .unwrap_or_else(HashMap::new);
            Ok(Self { body: Body::HashMap(hm), metadata })
        }
    }

    async fn from_ce_json(
        mut metadata: WebhookArgsMetadata,
        use_raw: bool,
        str: String,
    ) -> Result<Self, Error> {
        if use_raw {
            metadata.raw_string = Some(str.clone());
        }

        let hm = serde_json::from_str::<HashMap<String, Box<RawValue>>>(&str)
            .map_err(|e| Error::BadRequest(format!("invalid cloudevents+json: {}", e)))?;
        let hm = restructure_cloudevents_metadata(hm)?;
        Ok(Self { body: Body::HashMap(hm), metadata })
    }
}

#[cfg(test)]
mod tests {

    use super::*;

    #[test]
    fn test_webhook_wm_event_meta_is_the_servers_and_withholds_credentials() {
        let args = WebhookArgs {
            body: Body::HashMap(HashMap::from([
                ("msg".to_string(), to_raw_value(&"hi")),
                ("wm_event_meta".to_string(), to_raw_value(&"forged")),
            ])),
            metadata: WebhookArgsMetadata {
                raw_string: None,
                headers: HeaderMap::from_iter([
                    (AUTHORIZATION, "Bearer s".parse().unwrap()),
                    ("x-custom".parse().unwrap(), "abc".parse().unwrap()),
                ]),
                query: Some("a=1".to_string()),
                method: http::Method::POST,
                query_wrap_body: false,
                query_use_raw: false,
                query_include_header: None,
                query_include_query: None,
            },
        };
        let args = args
            .to_args_from_format(RunnableFormat {
                has_preprocessor: false,
                version: RunnableFormatVersion::V2,
                takes_wm_event_meta: true,
            })
            .unwrap();
        let job_args: serde_json::Value = serde_json::to_value(&windmill_queue::PushArgs {
            args: &args.args,
            extra: args.extra.clone(),
        })
        .unwrap();

        assert_eq!(job_args["msg"], "hi");
        assert_eq!(
            job_args["wm_event_meta"],
            serde_json::json!({"kind": "webhook", "headers": {"x-custom": "abc"}, "query": {"a": "1"}})
        );
    }

    #[test]
    fn test_build_headers_withholds_windmill_credentials() {
        let headers = HeaderMap::from_iter([
            (COOKIE, "a=1; token=s; %74oken=s; b=2".parse().unwrap()),
            (AUTHORIZATION, "Bearer s".parse().unwrap()),
        ]);
        let get =
            |h: &HashMap<String, Box<RawValue>>, k: &str| h.get(k).map(|v| v.get().to_string());

        for windmill_authed in [false, true] {
            let auth = (!windmill_authed).then(|| r#""Bearer s""#.to_string());
            let all = build_headers(&headers, None, true, windmill_authed);
            assert_eq!(get(&all, "cookie").as_deref(), Some(r#""a=1; b=2""#));
            assert_eq!(get(&all, "authorization"), auth);

            let listed = build_headers(
                &headers,
                Some("cookie,authorization".into()),
                false,
                windmill_authed,
            );
            assert_eq!(get(&listed, "cookie").as_deref(), Some(r#""a=1; b=2""#));
            assert_eq!(get(&listed, "authorization"), auth);

            let query = build_query(Some("token=s&a=1"), None, true, windmill_authed);
            assert_eq!(query.contains_key("token"), !windmill_authed);
            assert!(query.contains_key("a"));
            let listed = build_query(
                Some("token=s&a=1"),
                Some("token,a".into()),
                false,
                windmill_authed,
            );
            assert_eq!(listed.contains_key("token"), !windmill_authed);
            assert!(listed.contains_key("a"));
        }

        let only_session = HeaderMap::from_iter([(COOKIE, "token=s".parse().unwrap())]);
        assert!(build_headers(&only_session, None, true, false).is_empty());
    }

    #[tokio::test]
    async fn test_bodyless_request_with_json_content_type() {
        let request = Request::builder()
            .method(http::Method::GET)
            .uri("/api/r/customer/test")
            .header(CONTENT_TYPE, "application/json")
            .body(axum::body::Body::empty())
            .unwrap();

        let args = try_from_request_body(request, &(), true)
            .await
            .unwrap_or_else(|_| panic!("bodyless GET should be accepted"));

        assert!(
            matches!(args.body, RawBody::Empty),
            "bodyless GET should carry no args, got {:?}",
            args.body
        );
    }

    #[tokio::test]
    async fn test_cloudevents_json_payload() {
        let r1 = r#"
        {
            "specversion" : "1.0",
            "type" : "com.example.someevent",
            "source" : "/mycontext",
            "subject": null,
            "id" : "C234-1234-1234",
            "time" : "2018-04-05T17:31:00Z",
            "comexampleextension1" : "value",
            "comexampleothervalue" : 5,
            "datacontenttype" : "application/json",
            "data" : {
                "appinfoA" : "abc",
                "appinfoB" : 123,
                "appinfoC" : true
            }
        }
        "#;
        let r2 = r#"
        {
            "specversion" : "1.0",
            "type" : "com.example.someevent",
            "source" : "/mycontext",
            "subject": null,
            "id" : "C234-1234-1234",
            "time" : "2018-04-05T17:31:00Z",
            "comexampleextension1" : "value",
            "comexampleothervalue" : 5,
            "datacontenttype" : "application/json",
            "data" : 1.5
        }
        "#;
        let metadata = WebhookArgsMetadata::default();

        let a1 = WebhookArgs::from_ce_json(metadata.clone(), false, r1.to_string())
            .await
            .expect("Failed to parse the cloudevent");
        let a2 = WebhookArgs::from_ce_json(metadata.clone(), false, r2.to_string())
            .await
            .expect("Failed to parse the cloudevent");

        match a1.body {
            Body::HashMap(body) => {
                body.get("WEBHOOK__METADATA__").expect(
                    "CloudEvents should generate a neighboring `webhook-metadata` field in PushArgs",
                );
            }
            _ => panic!("Expected a HashMap"),
        }

        match a2.body {
            Body::HashMap(body) => {
                assert_eq!(
                    body
                        .get("body")
                        .expect("Cloud events with a data field with no wrapping curly brackets should be inside of a `body` field in PushArgs")
                        .to_string(),
                    "1.5"
                );
            }
            _ => panic!("Expected a HashMap"),
        }
    }

    #[test]
    fn test_collapse_multipart_fields() {
        let file = |key: &str| MultipartValue::File(serde_json::json!({ "s3": key }));
        let body = collapse_multipart_fields(vec![
            ("single".to_string(), MultipartValue::Text("a".to_string())),
            (
                "repeated".to_string(),
                MultipartValue::Text("a".to_string()),
            ),
            (
                "repeated".to_string(),
                MultipartValue::Text("b".to_string()),
            ),
            ("one_file".to_string(), file("k1")),
            ("many_files".to_string(), file("k2")),
            ("many_files".to_string(), file("k3")),
            ("mixed".to_string(), MultipartValue::Text("a".to_string())),
            ("mixed".to_string(), file("k4")),
        ]);

        let get = |k: &str| body.get(k).expect(k).get().to_string();

        assert_eq!(get("single"), r#""a""#);
        assert_eq!(get("repeated"), r#"["a","b"]"#);
        // A lone file stays wrapped in an array: scripts are typed against it.
        assert_eq!(get("one_file"), r#"[{"s3":"k1"}]"#);
        assert_eq!(get("many_files"), r#"[{"s3":"k2"},{"s3":"k3"}]"#);
        // A name used by both a text and a file part keeps both, in body order.
        assert_eq!(get("mixed"), r#"["a",{"s3":"k4"}]"#);
    }

    #[test]
    fn test_content_disposition_inline() {
        assert_eq!(
            content_disposition_inline("report 2024.md"),
            r#"inline; filename="report 2024.md""#
        );
        assert_eq!(
            content_disposition_inline(r#"a"b\c.txt"#),
            r#"inline; filename="a\"b\\c.txt""#
        );
        assert_eq!(
            content_disposition_inline("这是测试.md"),
            r#"inline; filename="____.md"; filename*=UTF-8''%E8%BF%99%E6%98%AF%E6%B5%8B%E8%AF%95.md"#
        );
        assert_eq!(
            content_disposition_inline("a\r\nb\"'*.txt"),
            r#"inline; filename="a__b\"'*.txt"; filename*=UTF-8''a%0D%0Ab%22%27%2A.txt"#
        );
        for name in ["这是测试.md", "Москва \"x\".pdf", "a\nb", ""] {
            let v = content_disposition_inline(name);
            assert!(
                axum::http::HeaderValue::from_str(&v)
                    .unwrap()
                    .to_str()
                    .is_ok(),
                "{v}"
            );
        }
    }
}
