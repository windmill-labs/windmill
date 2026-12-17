use super::{
    validate_authentication_method, HttpConfig, HttpConfigRequest, HttpMethod, HttpTrigger,
    RouteExists, ROUTE_PATH_KEY_RE, VALID_ROUTE_PATH_RE,
};
use async_trait::async_trait;
use axum::{extract::Path, routing::post, Extension, Json, Router};
use http::StatusCode;
use sqlx::PgConnection;
use std::collections::HashSet;
use windmill_api_auth::{check_scopes, ApiAuthed};
use windmill_audit::{audit_oss::audit_log, ActionKind};
use windmill_common::global_settings::{validate_allowed_origins, HTTP_ROUTE_WORKSPACED_ROUTE};
use windmill_common::{
    db::UserDB,
    error::{Error, Result},
    utils::check_proper_path,
    worker::CLOUD_HOSTED,
    DB,
};
use windmill_git_sync::{handle_deployment_metadata, DeployedObject};
use windmill_trigger::{
    handler::{authorize_trigger_runnables, trigger_save_runnables},
    Trigger, TriggerCrud, TriggerData,
};
use windmill_types::s3::S3Object;

pub async fn increase_trigger_version(tx: &mut PgConnection) -> Result<()> {
    sqlx::query!("SELECT nextval('http_trigger_version_seq')")
        .fetch_one(tx)
        .await?;
    Ok(())
}

pub fn generate_route_path_key(route_path: &str) -> String {
    ROUTE_PATH_KEY_RE
        .replace_all(route_path, "${1}${2}key")
        .to_string()
}

pub async fn route_path_key_exists(
    route_path_key: &str,
    http_method: &HttpMethod,
    w_id: &str,
    trigger_path: Option<&str>,
    workspaced_route: Option<bool>,
    db: &DB,
) -> Result<bool> {
    let exists = if *CLOUD_HOSTED {
        sqlx::query_scalar!(
            r#"
            SELECT EXISTS(
                SELECT 1
                FROM http_trigger
                WHERE
                    route_path_key = $1
                    AND workspace_id = $2
                    AND http_method = $3
                    AND ($4::TEXT IS NULL OR path != $4)
            )
            "#,
            &route_path_key,
            w_id,
            http_method as &HttpMethod,
            trigger_path
        )
        .fetch_one(db)
        .await?
        .unwrap_or(false)
    } else {
        let http_route_workspaced =
            HTTP_ROUTE_WORKSPACED_ROUTE.load(std::sync::atomic::Ordering::Relaxed);
        let effective_workspaced = workspaced_route.unwrap_or(false) || http_route_workspaced;
        let route_path_key = if effective_workspaced {
            std::borrow::Cow::Owned(format!("{}/{}", w_id, route_path_key.trim_matches('/')))
        } else {
            std::borrow::Cow::Borrowed(route_path_key)
        };

        // Self-exclusion is by `(workspace_id, path)` not just `path`: workspace
        // forks clone trigger rows verbatim, so the same trigger path can exist
        // in multiple workspaces. Excluding by path alone would silently mask a
        // real collision against the parent's row.
        sqlx::query_scalar!(
            r#"
            SELECT EXISTS(
                SELECT 1
                FROM http_trigger
                WHERE
                    ((workspaced_route IS TRUE AND workspace_id || '/' || route_path_key = $1)
                    OR (workspaced_route IS FALSE AND route_path_key = $1))
                    AND http_method = $2
                    AND ($3::TEXT IS NULL OR NOT (workspace_id = $4 AND path = $3))
            )
            "#,
            &route_path_key,
            http_method as &HttpMethod,
            trigger_path,
            w_id
        )
        .fetch_one(db)
        .await?
        .unwrap_or(false)
    };

    Ok(exists)
}

pub async fn exists_route(
    Extension(db): Extension<DB>,
    Path(w_id): Path<String>,
    Json(RouteExists { route_path, http_method, trigger_path, workspaced_route }): Json<
        RouteExists,
    >,
) -> Result<Json<bool>> {
    let route_path_key = generate_route_path_key(&route_path);

    let exists = route_path_key_exists(
        &route_path_key,
        &http_method,
        &w_id,
        trigger_path.as_deref(),
        workspaced_route,
        &db,
    )
    .await?;

    Ok(Json(exists))
}

fn check_no_duplicates(
    new_http_triggers: &[TriggerData<HttpConfigRequest>],
    route_path_key: &[String],
) -> Result<()> {
    let mut seen = HashSet::with_capacity(new_http_triggers.len());

    for (i, trigger) in new_http_triggers.iter().enumerate() {
        if !seen.insert((
            &route_path_key[i],
            trigger.config.http_method,
            trigger.config.workspaced_route,
        )) {
            return Err(Error::BadRequest(format!(
            "Duplicate HTTP route detected: '{}'. Each HTTP route must have a unique 'route_path'.",
            &trigger.config.route_path
        )));
        }
    }

    Ok(())
}

/// Checks that non-admin users are only creating/editing workspaced HTTP triggers.
/// Returns the effective workspaced value (combining per-trigger flag and global setting).
/// Admins can create both workspaced and instance-wide routes.
async fn require_admin_for_instance_wide_route(
    is_admin: bool,
    workspaced_route: Option<bool>,
) -> Result<bool> {
    let http_route_workspaced =
        HTTP_ROUTE_WORKSPACED_ROUTE.load(std::sync::atomic::Ordering::Relaxed);
    let effective_workspaced = workspaced_route.unwrap_or(false) || http_route_workspaced;
    if !is_admin && !effective_workspaced {
        return Err(Error::NotAuthorized(
            "Non-admin users can only create workspaced HTTP triggers. Enable the workspace prefix for this route.".to_string(),
        ));
    }
    Ok(effective_workspaced)
}

/// The storage and folder a static website serves, normalized so that spellings of the same
/// location compare equal.
fn static_website_folder(
    is_static_website: bool,
    config: Option<&S3Object>,
) -> Option<(Option<&str>, &str)> {
    if !is_static_website {
        return None;
    }
    let config = config?;
    // Only `_default_` names the primary storage when serving; an empty name is looked up as
    // a secondary storage of that name, so it must not compare equal to the primary.
    let storage = config
        .storage
        .as_deref()
        .filter(|s| *s != windmill_types::s3::DEFAULT_STORAGE);
    Some((storage, config.s3.trim_matches('/')))
}

/// A static website runs in the browser of whoever opens it, under the instance's own address,
/// so choosing to serve one, and which folder it serves, is a workspace admin's decision.
/// Everything else on such a route, and turning the website off, stays open to its editors.
pub fn require_admin_to_publish_static_website(
    is_admin: bool,
    w_id: &str,
    current: Option<(bool, Option<&S3Object>)>,
    new: &HttpConfigRequest,
) -> Result<()> {
    if is_admin {
        return Ok(());
    }
    let Some(new_folder) =
        static_website_folder(new.is_static_website, new.static_asset_config.as_deref())
    else {
        return Ok(());
    };
    let current_folder =
        current.and_then(|(is_website, config)| static_website_folder(is_website, config));
    if current_folder == Some(new_folder) {
        return Ok(());
    }
    let what = if current_folder.is_some() {
        "change the folder a static website serves"
    } else {
        "publish a static website"
    };
    Err(Error::PermissionDenied(format!(
        "Only an admin of workspace {w_id} can {what}. Ask an admin to save this route; \
         you can still edit its other settings."
    )))
}

pub async fn insert_new_trigger_into_db(
    authed: &ApiAuthed,
    _db: &DB,
    tx: &mut PgConnection,
    w_id: &str,
    trigger: &TriggerData<HttpConfigRequest>,
    route_path_key: &str,
) -> Result<()> {
    require_admin_to_publish_static_website(authed.is_admin, w_id, None, &trigger.config)?;
    let effective_workspaced =
        require_admin_for_instance_wide_route(authed.is_admin, trigger.config.workspaced_route)
            .await?;

    let request_type = trigger.config.request_type;
    let resolved_edited_by = trigger.base.resolve_edited_by(authed);
    let resolved_permissioned_as = trigger.base.resolve_permissioned_as(authed);

    sqlx::query!(
            r#"
            INSERT INTO http_trigger (
                workspace_id,
                path,
                route_path,
                route_path_key,
                workspaced_route,
                authentication_resource_path,
                wrap_body,
                raw_string,
                allowed_origins,
                script_path,
                summary,
                description,
                is_flow,
                mode,
                request_type,
                authentication_method,
                http_method,
                static_asset_config,
                edited_by,
                permissioned_as,
                edited_at,
                is_static_website,
                error_handler_path,
                error_handler_args,
                retry
            )
            VALUES (
                $1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15, $16, $17, $18, $19, $20, now(), $21, $22, $23, $24
            )
            "#,
            w_id,
            trigger.base.path,
            trigger.config.route_path,
            route_path_key,
            effective_workspaced,
            trigger.config.authentication_resource_path,
            trigger.config.wrap_body.unwrap_or(false),
            trigger.config.raw_string.unwrap_or(false),
            trigger.config.allowed_origins.as_deref(),
            trigger.base.script_path,
            trigger.config.summary,
            trigger.config.description,
            trigger.base.is_flow,
            trigger.base.mode() as _,
            request_type as _,
            trigger.config.authentication_method as _,
            trigger.config.http_method as _,
            trigger.config.static_asset_config as _,
            &resolved_edited_by,
            resolved_permissioned_as,
            trigger.config.is_static_website,
            trigger.error_handling.error_handler_path,
            trigger.error_handling.error_handler_args as _,
            trigger.error_handling.retry as _
        )
        .execute(&mut *tx)
        .await?;
    Ok(())
}

pub async fn create_many_http_triggers(
    authed: ApiAuthed,
    Extension(db): Extension<DB>,
    Extension(user_db): Extension<UserDB>,
    Path(w_id): Path<String>,
    Json(mut new_http_triggers): Json<Vec<TriggerData<HttpConfigRequest>>>,
) -> Result<(StatusCode, String)> {
    // Admin check for instance-wide routes is done per-trigger in insert_new_trigger_into_db
    windmill_common::workspaces::require_deploy_allowed(
        &w_id,
        &authed.username,
        &authed.groups,
        authed.is_admin,
        &db,
    )
    .await?;

    let handler = HttpTrigger;

    let error_wrapper = |route_path: &str, error: Error| -> Error {
        anyhow::anyhow!(
            "Error occurred for HTTP route at route path: {}, error: {}",
            route_path,
            error
        )
        .into()
    };

    let mut route_path_keys = Vec::with_capacity(new_http_triggers.len());

    for new_http_trigger in new_http_triggers.iter_mut() {
        // Per-item write scope, matching the single-create handler. The bulk
        // endpoint must not let a path-scoped token create triggers outside it.
        check_scopes(&authed, || {
            format!("http_triggers:write:{}", &new_http_trigger.base.path)
        })?;
        require_admin_to_publish_static_website(
            authed.is_admin,
            &w_id,
            None,
            &new_http_trigger.config,
        )
        .map_err(|e| match e {
            Error::PermissionDenied(msg) => Error::PermissionDenied(format!(
                "HTTP route at route path {}: {msg}",
                new_http_trigger.config.route_path
            )),
            e => e,
        })?;
        check_proper_path(&new_http_trigger.base.path)?;

        // This route inserts directly, bypassing the shared create handler.
        // `error_wrapper` would turn the rejection into a 500.
        new_http_trigger.error_handling.validate().map_err(|err| {
            Error::BadRequest(format!(
                "Error occurred for HTTP route at route path: {}, error: {}",
                new_http_trigger.config.route_path, err
            ))
        })?;
        new_http_trigger
            .base
            .normalize_script_path()
            .map_err(|err| {
                Error::BadRequest(format!(
                    "Error occurred for HTTP route at route path: {}, error: {}",
                    new_http_trigger.config.route_path, err
                ))
            })?;

        handler
            .validate_new(&db, &w_id, &new_http_trigger.config)
            .await
            .map_err(|err| error_wrapper(&new_http_trigger.config.route_path, err))?;
        let new = trigger_save_runnables::<HttpTrigger>(new_http_trigger)?;
        let checked = match windmill_api_auth::check_run_scopes(&authed, &new) {
            Ok(()) => {
                windmill_api_auth::composed::check_builder_can_name_hub(&new, &authed, &db, &w_id)
                    .await
            }
            err => err,
        };
        checked.map_err(|err| match err {
            Error::PermissionDenied(msg) => Error::PermissionDenied(format!(
                "Error occurred for HTTP route at route path: {}, error: {msg}",
                new_http_trigger.config.route_path
            )),
            err => err,
        })?;

        let route_path_key =
            check_if_route_exist(&db, &new_http_trigger.config, &w_id, None).await?;

        route_path_keys.push(route_path_key.clone());
    }

    check_no_duplicates(&new_http_triggers, &route_path_keys)?;

    let mut tx = user_db.begin(&authed).await?;

    for (new_http_trigger, route_path_key) in new_http_triggers.iter().zip(route_path_keys.iter()) {
        let new = trigger_save_runnables::<HttpTrigger>(new_http_trigger)?;
        authorize_trigger_runnables(&db, &mut tx, &authed, &w_id, &new, &[])
            .await
            .map_err(|err| match err {
                Error::PermissionDenied(msg) => Error::PermissionDenied(format!(
                    "Error occurred for HTTP route at route path: {}, error: {msg}",
                    new_http_trigger.config.route_path
                )),
                err => err,
            })?;
        insert_new_trigger_into_db(
            &authed,
            &db,
            &mut tx,
            &w_id,
            new_http_trigger,
            route_path_key,
        )
        .await
        .map_err(|err| error_wrapper(&new_http_trigger.config.route_path, err))?;

        if let Some(labels) = &new_http_trigger.base.labels {
            sqlx::query!(
                "UPDATE http_trigger SET labels = $1 WHERE workspace_id = $2 AND path = $3",
                labels as &[String],
                &w_id,
                &new_http_trigger.base.path
            )
            .execute(&mut *tx)
            .await
            .map_err(|err| error_wrapper(&new_http_trigger.config.route_path, err.into()))?;
        }

        // Bulk create is still authoring, so it records like the single-create
        // route rather than being the one way to make a trigger appear with no
        // history behind it.
        let created = windmill_common::trigger_history::snapshot_row(
            &mut *tx,
            "http_trigger",
            &w_id,
            &new_http_trigger.base.path,
        )
        .await
        .map_err(|err| error_wrapper(&new_http_trigger.config.route_path, err))?;
        windmill_common::trigger_history::record(
            &mut *tx,
            windmill_common::trigger_history::TriggerHistoryEvent {
                workspace_id: &w_id,
                trigger_kind: HttpTrigger::TRIGGER_TYPE,
                path: &new_http_trigger.base.path,
                operation: windmill_common::trigger_history::TriggerOperation::Create,
                source: windmill_common::trigger_history::TriggerSource::of_request(
                    authed.is_session_token,
                ),
                username: Some(&authed.username),
                changes: windmill_common::trigger_history::summarize_changes(
                    None,
                    created.as_ref(),
                ),
            },
        )
        .await
        .map_err(|err| error_wrapper(&new_http_trigger.config.route_path, err))?;

        audit_log(
            &mut *tx,
            &authed,
            "http_trigger.create",
            ActionKind::Create,
            &w_id,
            Some(&new_http_trigger.base.path),
            None,
        )
        .await
        .map_err(|err| error_wrapper(&new_http_trigger.config.route_path, err.into()))?;

        increase_trigger_version(&mut tx)
            .await
            .map_err(|err| error_wrapper(&new_http_trigger.config.route_path, err.into()))?;
    }

    tx.commit().await?;

    for http_trigger in new_http_triggers.into_iter() {
        handle_deployment_metadata(
            &authed.email,
            &authed.username,
            &db,
            &w_id,
            DeployedObject::HttpTrigger { path: http_trigger.base.path.clone(), parent_path: None },
            Some(format!("HTTP trigger '{}' created", http_trigger.base.path)),
            true,
            None,
        )
        .await
        .map_err(|err| error_wrapper(&http_trigger.config.route_path, err.into()))?;
    }
    Ok((StatusCode::CREATED, "Created all HTTP routes".to_string()))
}

async fn check_if_route_exist(
    db: &DB,
    config: &HttpConfigRequest,
    workspace_id: &str,
    trigger_path: Option<&str>,
) -> Result<String> {
    let route_path_key = generate_route_path_key(&config.route_path);

    let exists = route_path_key_exists(
        &route_path_key,
        &config.http_method,
        workspace_id,
        trigger_path,
        config.workspaced_route,
        db,
    )
    .await?;

    if exists {
        return Err(Error::BadRequest(
            "A route already exists with this path".to_string(),
        ));
    }

    Ok(route_path_key)
}

#[async_trait]
impl TriggerCrud for HttpTrigger {
    type TriggerConfig = HttpConfig;
    type Trigger = Trigger<Self::TriggerConfig>;
    type TriggerConfigRequest = HttpConfigRequest;
    type TestConnectionConfig = ();

    const TABLE_NAME: &'static str = "http_trigger";
    const TRIGGER_TYPE: &'static str = "http";
    const DRAFT_KIND: windmill_common::user_drafts::UserDraftItemKind =
        windmill_common::user_drafts::UserDraftItemKind::TriggerHttp;
    const SUPPORTS_SERVER_STATE: bool = false;
    const SUPPORTS_TEST_CONNECTION: bool = false;
    const ROUTE_PREFIX: &'static str = "/http_triggers";
    const DEPLOYMENT_NAME: &'static str = "HTTP trigger";
    const IS_ALLOWED_ON_CLOUD: bool = true;
    // Cloned HTTP triggers are always workspaced (the clone filter excludes
    // workspaced_route=false rows), so fork and parent live at distinct URLs
    // and never collide.
    const FORK_CONFLICT_ON_ENABLE: bool = false;
    const ADDITIONAL_SELECT_FIELDS: &[&'static str] = &[
        "route_path",
        "route_path_key",
        "request_type",
        "authentication_method",
        "http_method",
        "summary",
        "description",
        "static_asset_config",
        "is_static_website",
        "authentication_resource_path",
        "workspaced_route",
        "wrap_body",
        "raw_string",
        "allowed_origins",
    ];

    fn get_deployed_object(path: String, parent_path: Option<String>) -> DeployedObject {
        DeployedObject::HttpTrigger { path, parent_path }
    }

    fn additional_routes(&self) -> Router {
        Router::new()
            .route("/create_many", post(create_many_http_triggers))
            .route("/route_exists", post(exists_route))
    }

    async fn validate_new(
        &self,
        _db: &DB,
        _workspace_id: &str,
        new: &Self::TriggerConfigRequest,
    ) -> Result<()> {
        if *CLOUD_HOSTED && (new.is_static_website || new.static_asset_config.is_some()) {
            return Err(Error::BadRequest(
                "Static website and static asset are not supported on cloud".to_string(),
            ));
        }

        if !VALID_ROUTE_PATH_RE.is_match(&new.route_path) {
            return Err(Error::BadRequest("Invalid route path".to_string()));
        }

        validate_authentication_method(new.authentication_method, new.raw_string)?;

        validate_allowed_origins(new.allowed_origins.as_deref().unwrap_or_default())?;

        Ok(())
    }

    async fn validate_edit(
        &self,
        _db: &DB,
        _workspace_id: &str,
        edit: &Self::TriggerConfigRequest,
        _path: &str,
    ) -> Result<()> {
        if *CLOUD_HOSTED && (edit.is_static_website || edit.static_asset_config.is_some()) {
            return Err(Error::BadRequest(
                "Static website and static asset are not supported on cloud".to_string(),
            ));
        }

        validate_authentication_method(edit.authentication_method, edit.raw_string)?;

        validate_allowed_origins(edit.allowed_origins.as_deref().unwrap_or_default())?;

        Ok(())
    }

    async fn create_trigger(
        &self,
        db: &DB,
        tx: &mut PgConnection,
        authed: &ApiAuthed,
        w_id: &str,
        trigger: TriggerData<Self::TriggerConfigRequest>,
    ) -> Result<()> {
        let route_path_key = check_if_route_exist(db, &trigger.config, &w_id, None).await?;

        insert_new_trigger_into_db(authed, db, tx, w_id, &trigger, &route_path_key).await?;

        increase_trigger_version(tx).await?;

        Ok(())
    }

    async fn update_trigger(
        &self,
        db: &DB,
        tx: &mut PgConnection,
        authed: &ApiAuthed,
        workspace_id: &str,
        path: &str,
        trigger: TriggerData<Self::TriggerConfigRequest>,
    ) -> Result<()> {
        if !authed.is_admin {
            let current = sqlx::query_as::<_, (bool, Option<sqlx::types::Json<S3Object>>)>(
                "SELECT is_static_website, static_asset_config FROM http_trigger \
                 WHERE workspace_id = $1 AND path = $2",
            )
            .bind(workspace_id)
            .bind(path)
            .fetch_optional(&mut *tx)
            .await?;
            require_admin_to_publish_static_website(
                false,
                workspace_id,
                current
                    .as_ref()
                    .map(|(is_website, config)| (*is_website, config.as_deref())),
                &trigger.config,
            )?;
        }

        let resolved_edited_by = trigger.base.resolve_edited_by(authed);
        let resolved_permissioned_as = trigger.base.resolve_permissioned_as(authed);

        let http_route_workspaced =
            HTTP_ROUTE_WORKSPACED_ROUTE.load(std::sync::atomic::Ordering::Relaxed);
        let effective_workspaced =
            trigger.config.workspaced_route.unwrap_or(false) || http_route_workspaced;

        if authed.is_admin || effective_workspaced {
            if trigger.config.route_path.is_empty() {
                return Err(Error::BadRequest("route_path is required".to_string()));
            };

            let route_path = &trigger.config.route_path;
            if !VALID_ROUTE_PATH_RE.is_match(route_path) {
                return Err(Error::BadRequest("Invalid route path".to_string()));
            }

            let route_path_key =
                check_if_route_exist(db, &trigger.config, workspace_id, Some(path)).await?;

            let request_type = trigger.config.request_type;

            sqlx::query!(
                r#"
            UPDATE
                http_trigger
            SET
                route_path = $1,
                route_path_key = $2,
                workspaced_route = $3,
                wrap_body = $4,
                raw_string = $5,
                allowed_origins = $6,
                authentication_resource_path = $7,
                script_path = $8,
                path = $9,
                is_flow = $10,
                mode = $11,
                http_method = $12,
                static_asset_config = $13,
                edited_by = $14,
                permissioned_as = $15,
                request_type = $16,
                authentication_method = $17,
                summary = $18,
                description = $19,
                edited_at = now(),
                is_static_website = $20,
                error_handler_path = $21,
                error_handler_args = $22,
                retry = $23
            WHERE
                workspace_id = $24 AND
                path = $25
            "#,
                route_path,
                &route_path_key,
                Some(effective_workspaced),
                trigger.config.wrap_body.unwrap_or(false),
                trigger.config.raw_string.unwrap_or(false),
                trigger.config.allowed_origins.as_deref(),
                trigger.config.authentication_resource_path,
                trigger.base.script_path,
                trigger.base.path,
                trigger.base.is_flow,
                trigger.base.mode() as _,
                trigger.config.http_method as _,
                trigger.config.static_asset_config as _,
                &resolved_edited_by,
                resolved_permissioned_as,
                request_type as _,
                trigger.config.authentication_method as _,
                trigger.config.summary,
                trigger.config.description,
                trigger.config.is_static_website,
                trigger.error_handling.error_handler_path,
                trigger.error_handling.error_handler_args as _,
                trigger.error_handling.retry as _,
                workspace_id,
                path,
            )
            .execute(&mut *tx)
            .await?;
        } else {
            let request_type = trigger.config.request_type;

            sqlx::query!(
                r#"
            UPDATE
                http_trigger
            SET
                wrap_body = $1,
                raw_string = $2,
                allowed_origins = $3,
                authentication_resource_path = $4,
                script_path = $5,
                path = $6,
                is_flow = $7,
                mode = $8,
                http_method = $9,
                static_asset_config = $10,
                edited_by = $11,
                permissioned_as = $12,
                request_type = $13,
                authentication_method = $14,
                summary = $15,
                description = $16,
                edited_at = now(),
                is_static_website = $17,
                error_handler_path = $18,
                error_handler_args = $19,
                retry = $20
            WHERE
                workspace_id = $21 AND
                path = $22
            "#,
                trigger.config.wrap_body.unwrap_or(false),
                trigger.config.raw_string.unwrap_or(false),
                trigger.config.allowed_origins.as_deref(),
                trigger.config.authentication_resource_path,
                trigger.base.script_path,
                trigger.base.path,
                trigger.base.is_flow,
                trigger.base.mode() as _,
                trigger.config.http_method as _,
                trigger.config.static_asset_config as _,
                &resolved_edited_by,
                resolved_permissioned_as,
                request_type as _,
                trigger.config.authentication_method as _,
                trigger.config.summary,
                trigger.config.description,
                trigger.config.is_static_website,
                trigger.error_handling.error_handler_path,
                trigger.error_handling.error_handler_args as _,
                trigger.error_handling.retry as _,
                workspace_id,
                path,
            )
            .execute(&mut *tx)
            .await?;
        }

        increase_trigger_version(tx).await?;

        Ok(())
    }

    async fn set_trigger_mode_extra_action(&self, tx: &mut PgConnection) -> Result<()> {
        increase_trigger_version(tx).await
    }

    async fn delete_by_path(
        &self,
        tx: &mut PgConnection,
        workspace_id: &str,
        path: &str,
    ) -> Result<bool> {
        // SAFETY: Self::TABLE_NAME is a compile-time constant, not user input.
        let deleted = sqlx::query(&format!(
            "DELETE FROM {} WHERE workspace_id = $1 AND path = $2",
            Self::TABLE_NAME
        ))
        .bind(workspace_id)
        .bind(path)
        .execute(&mut *tx)
        .await?
        .rows_affected();

        increase_trigger_version(tx).await?;

        Ok(deleted > 0)
    }
}
