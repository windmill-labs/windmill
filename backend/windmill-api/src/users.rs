/*
 * Author: Ruben Fiszel
 * Copyright: Windmill Labs, Inc 2022
 * This file and its contents are licensed under the AGPLv3 License.
 * Please see the included NOTICE for copyright information and
 * LICENSE-AGPL for a copy of the license.
 */

// Re-export everything from windmill-api-users
pub use windmill_api_users::users::*;

use std::sync::Arc;

use crate::db::{ApiAuthed, OptJobAuthed};
use crate::secret_backend_ext::{
    reject_http_store_refs_under_prefix, rename_vault_secrets_with_prefix,
};
use argon2::Argon2;
use axum::{
    extract::{Extension, Path, Query},
    routing::{get, post},
    Json, Router,
};
use hyper::StatusCode;
use serde::Deserialize;
use windmill_api_auth::{forbid_superadmin_job_token, require_super_admin};
use windmill_api_users::users::revoke_mcp_oauth_grants;
use windmill_audit::audit_oss::audit_log;
use windmill_audit::ActionKind;
use windmill_common::audit::AuditAuthor;
use windmill_common::usernames::{
    validate_username, RESERVED_JOB_USERNAMES, SUPERADMIN_SECRET_USERNAME,
};
use windmill_common::{
    error::{self, Error, Result},
    DB,
};

/// Wraps the subcrate's workspaced_service with offboarding routes.
pub fn workspaced_service() -> Router {
    windmill_api_users::users::workspaced_service()
        .route(
            "/offboard_preview/{user}",
            get(crate::offboarding::offboard_preview),
        )
        .route(
            "/offboard/{user}",
            post(crate::offboarding::offboard_workspace_user),
        )
}

/// Wraps the subcrate's global_service with routes that depend on windmill-api internals.
pub fn global_service() -> Router {
    windmill_api_users::users::global_service()
        .route("/setpassword", post(set_password))
        .route("/set_password_of/{user}", post(set_password_of_user))
        .route("/create", post(create_user))
        .route("/rename/{user}", post(rename_user))
        .route("/onboarding", post(submit_onboarding_data))
        .route("/ext_jwt_tokens", get(list_ext_jwt_tokens))
        .route("/guests", get(list_guests))
        .route(
            "/offboard_preview/{user}",
            get(crate::offboarding::global_offboard_preview),
        )
        .route(
            "/offboard/{user}",
            post(crate::offboarding::offboard_global_user),
        )
}

/// Wraps the subcrate's make_unauthed_service with routes that depend on windmill-api internals.
pub fn make_unauthed_service() -> Router {
    windmill_api_users::users::make_unauthed_service()
        .route("/reset_password", post(reset_password))
}

async fn create_user(
    authed: ApiAuthed,
    OptJobAuthed { job_id, .. }: OptJobAuthed,
    Extension(db): Extension<DB>,
    Extension(webhook): Extension<windmill_common::webhook::WebhookShared>,
    Extension(argon2): Extension<Arc<Argon2<'_>>>,
    Json(nu): Json<NewUser>,
) -> Result<(StatusCode, String)> {
    forbid_superadmin_job_token(&db, &authed.email, job_id).await?;
    if windmill_api_auth::scopes::is_provision_token(&authed) {
        // An instance group can name an address before its account exists, and promotes the
        // account on its next recompute: a role pending there is as privileged as the flag.
        let pending_role = windmill_api_groups::groups::compute_effective_instance_role(
            &nu.email.to_lowercase(),
            &mut db.begin().await?,
        )
        .await?;
        if nu.super_admin || pending_role.is_some() {
            return Err(Error::PermissionDenied(
                "this token cannot create superadmin or devops accounts".to_string(),
            ));
        }
    }
    crate::users_oss::create_user(authed, db, webhook, argon2, nu).await
}

async fn submit_onboarding_data(
    authed: ApiAuthed,
    Extension(db): Extension<DB>,
    Json(data): Json<crate::users_oss::OnboardingData>,
) -> Result<String> {
    crate::users_oss::submit_onboarding_data(authed, Extension(db), Json(data)).await
}

#[derive(serde::Serialize)]
pub struct ExternalJwtToken {
    pub jwt_hash: i64,
    pub email: String,
    pub username: String,
    pub is_admin: bool,
    pub is_operator: bool,
    pub workspace_id: Option<String>,
    pub label: Option<String>,
    pub scopes: Option<Vec<String>>,
    pub last_used_at: chrono::DateTime<chrono::Utc>,
}

#[derive(serde::Deserialize)]
struct ListExtJwtTokensQuery {
    page: Option<usize>,
    per_page: Option<usize>,
    #[serde(default)]
    active_only: bool,
}

async fn list_ext_jwt_tokens(
    authed: ApiAuthed,
    Extension(db): Extension<DB>,
    Query(query): Query<ListExtJwtTokensQuery>,
) -> Result<Json<Vec<ExternalJwtToken>>> {
    require_super_admin(&db, &authed).await?;

    let (per_page, offset) = windmill_common::utils::paginate(windmill_common::utils::Pagination {
        page: query.page,
        per_page: query.per_page,
    });

    let rows = sqlx::query_as!(
        ExternalJwtToken,
        "SELECT jwt_hash, email, username, is_admin, is_operator, workspace_id, label, scopes, last_used_at
         FROM unique_ext_jwt_token
         WHERE NOT $3 OR last_used_at > NOW() - INTERVAL '30 days'
         ORDER BY last_used_at DESC
         LIMIT $1 OFFSET $2",
        per_page as i64,
        offset as i64,
        query.active_only,
    )
    .fetch_all(&db)
    .await?;

    Ok(Json(rows))
}

#[derive(serde::Serialize, sqlx::FromRow)]
pub struct GuestActivity {
    pub email: String,
    pub workspaces: Vec<String>,
    pub first_seen: chrono::NaiveDate,
    pub last_seen: chrono::NaiveDate,
}

#[derive(serde::Serialize)]
pub struct GuestList {
    pub usage: windmill_common::workspaces::GuestUsage,
    pub guests: Vec<GuestActivity>,
}

#[derive(serde::Deserialize)]
struct ListGuestsQuery {
    page: Option<usize>,
    per_page: Option<usize>,
}

/// The distinct guests of the trailing window, the set the allowance is counted on,
/// most recently seen first.
async fn list_guests(
    authed: ApiAuthed,
    Extension(db): Extension<DB>,
    Query(query): Query<ListGuestsQuery>,
) -> Result<Json<GuestList>> {
    require_super_admin(&db, &authed).await?;

    let (per_page, offset) = windmill_common::utils::paginate(windmill_common::utils::Pagination {
        page: query.page,
        per_page: query.per_page,
    });
    let usage = windmill_common::workspaces::guest_usage(&db).await?;
    let guests = sqlx::query_as::<_, GuestActivity>(
        "SELECT email, array_agg(DISTINCT workspace_id) AS workspaces,
                MIN(day) AS first_seen, MAX(day) AS last_seen
         FROM guest_activity
         WHERE day > CURRENT_DATE - $3
         GROUP BY email
         ORDER BY MAX(day) DESC, email
         LIMIT $1 OFFSET $2",
    )
    .bind(per_page as i64)
    .bind(offset as i64)
    .bind(windmill_common::workspaces::GUEST_WINDOW_DAYS)
    .fetch_all(&db)
    .await?;

    Ok(Json(GuestList { usage, guests }))
}

async fn set_password(
    Extension(db): Extension<DB>,
    Extension(argon2): Extension<Arc<Argon2<'_>>>,
    authed: ApiAuthed,
    Tokened { token }: Tokened,
    Json(ep): Json<EditPassword>,
) -> Result<String> {
    // Logging in with the new password yields a session with every right of the account and
    // no job provenance, so only a credential already holding all of that may choose it.
    windmill_api_auth::require_unrestricted_credentials(&db, &authed, "Setting your password")
        .await?;
    let email = authed.email.clone();
    let res = crate::users_oss::set_password(db.clone(), argon2, authed, &email, ep).await?;
    sqlx::query!(
        "DELETE FROM token WHERE email = $1 AND label = 'session' AND token_hash != $2",
        &email,
        windmill_common::auth::hash_token(&token)
    )
    .execute(&db)
    .await?;
    let mut tx = db.begin().await?;
    revoke_mcp_oauth_grants(&mut *tx, &email, None).await?;
    tx.commit().await?;
    Ok(res)
}

async fn set_password_of_user(
    Extension(db): Extension<DB>,
    Extension(argon2): Extension<Arc<Argon2<'_>>>,
    Path(email): Path<String>,
    authed: ApiAuthed,
    OptJobAuthed { job_id, .. }: OptJobAuthed,
    Json(ep): Json<EditPassword>,
) -> Result<String> {
    require_super_admin(&db, &authed).await?;
    forbid_superadmin_job_token(&db, &authed.email, job_id).await?;
    if email.eq_ignore_ascii_case(&authed.email) {
        windmill_api_auth::require_unrestricted_credentials(&db, &authed, "Setting your password")
            .await?;
    }
    let res = crate::users_oss::set_password(db.clone(), argon2, authed, &email, ep).await?;
    sqlx::query!(
        "DELETE FROM token WHERE email = $1 AND label = 'session'",
        &email
    )
    .execute(&db)
    .await?;
    let mut tx = db.begin().await?;
    revoke_mcp_oauth_grants(&mut *tx, &email, None).await?;
    tx.commit().await?;
    Ok(res)
}

#[derive(Deserialize)]
struct RenameUser {
    new_username: String,
}

async fn rename_user(
    authed: ApiAuthed,
    OptJobAuthed { job_id, .. }: OptJobAuthed,
    Path(user_email): Path<String>,
    Extension(db): Extension<DB>,
    Json(ru): Json<RenameUser>,
) -> Result<String> {
    require_super_admin(&db, &authed).await?;
    forbid_superadmin_job_token(&db, &authed.email, job_id).await?;

    let mut tx = db.begin().await?;

    let username_conflict = sqlx::query_scalar!(
        "SELECT EXISTS(SELECT 1 FROM usr WHERE username = $1 and email != $2 UNION SELECT 1 FROM password WHERE username = $1 UNION SELECT 1 FROM pending_user WHERE username = $1)",
        &ru.new_username,
        &user_email
    )
    .fetch_one(&mut *tx)
    .await?
    .unwrap_or(false);

    if username_conflict {
        return Err(Error::BadRequest(format!(
            "username {} already used by another user",
            &ru.new_username
        )));
    }

    validate_username(&ru.new_username)?;

    let old_instance_account = sqlx::query!(
        "SELECT username, super_admin FROM password WHERE email = $1",
        user_email
    )
    .fetch_optional(&mut *tx)
    .await?;
    let is_super_admin = old_instance_account.as_ref().is_some_and(|a| a.super_admin);
    let old_instance_username = old_instance_account.and_then(|a| a.username);

    sqlx::query!(
        "UPDATE password SET username = $1 WHERE email = $2",
        ru.new_username,
        user_email
    )
    .execute(&mut *tx)
    .await?;

    // The per-workspace sweep below only reaches accounts with a `usr` row. A superadmin acting
    // outside their workspaces has none, yet an app can name them: their principal is
    // `u/{password.username}`, which this rename just moved. Matching on the address as well
    // keeps a like-named member of some other workspace out of it.
    if let Some((old_username, old_principal)) = old_instance_username
        .filter(|u| *u != ru.new_username)
        .and_then(|u| {
            let principal = windmill_common::users::username_to_own_permissioned_as(&u)?;
            Some((u, principal))
        })
    {
        let new_principal = windmill_common::users::username_to_permissioned_as(&ru.new_username);
        // An agent records no address, so a workspace where the name is a member's own is
        // left to the per-workspace sweep: there the principal is that member.
        sqlx::query(
            "UPDATE resource SET value = jsonb_set(value, '{on_behalf_of}', to_jsonb($1::text))
             WHERE resource_type = 'ai_agent' AND value->>'on_behalf_of' = $2
               AND NOT EXISTS (SELECT 1 FROM usr
                               WHERE usr.workspace_id = resource.workspace_id
                                 AND usr.username = $3)",
        )
        .bind(&new_principal)
        .bind(&old_principal)
        .bind(&old_username)
        .execute(&mut *tx)
        .await?;
        // Where no member holds the name, `u/{name}` resolves to the superadmin with that
        // `password.username`, so only a superadmin's rows there are theirs to move.
        if is_super_admin {
            move_run_as_principal(
                &mut tx,
                &old_principal,
                &new_principal,
                RunAsScope::WithoutMember(&old_username),
            )
            .await?;
        }
        sqlx::query!(
            "UPDATE app SET policy = jsonb_set(policy, ARRAY['on_behalf_of'], to_jsonb($1::text))
             WHERE policy->>'on_behalf_of' = $2 AND policy->>'on_behalf_of_email' = $3",
            &new_principal,
            &old_principal,
            user_email
        )
        .execute(&mut *tx)
        .await?;
        sqlx::query!(
            r#"UPDATE draft SET value = to_json(jsonb_set(to_jsonb(value), ARRAY['policy', 'on_behalf_of'], to_jsonb($1::text)))
               WHERE typ IN ('app', 'raw_app')
                 AND value->'policy'->>'on_behalf_of' = $2
                 AND value->'policy'->>'on_behalf_of_email' = $3"#,
            &new_principal,
            &old_principal,
            user_email
        )
        .execute(&mut *tx)
        .await?;
    }

    let workspace_usernames = sqlx::query!(
        "SELECT workspace_id, username FROM usr WHERE email = $1",
        &user_email
    )
    .fetch_all(&mut *tx)
    .await?;

    // Before any workspace is renamed: each moves its external secrets as it goes, which a refusal
    // in a later workspace could not undo.
    for w_u in &workspace_usernames {
        if ru.new_username != w_u.username {
            refuse_sealed_rename_conflict(
                &mut *tx,
                &w_u.workspace_id,
                &w_u.username,
                &ru.new_username,
            )
            .await?;
        }
    }

    for w_u in workspace_usernames {
        if ru.new_username == w_u.username {
            continue;
        }
        update_username_in_workpsace(
            &mut tx,
            &db,
            &user_email,
            &w_u.username,
            &ru.new_username,
            &w_u.workspace_id,
        )
        .await?;
    }

    audit_log(
        &mut *tx,
        &authed,
        "users.rename",
        ActionKind::Update,
        "global",
        Some(&user_email),
        None,
    )
    .await?;
    tx.commit().await?;
    Ok(format!(
        "updated username of user {} to {}",
        &user_email, &ru.new_username
    ))
}

pub(crate) const TRIGGER_TABLES: [&str; 11] = [
    "http_trigger",
    "websocket_trigger",
    "kafka_trigger",
    "postgres_trigger",
    "mqtt_trigger",
    "amqp_trigger",
    "nats_trigger",
    "sqs_trigger",
    "gcp_trigger",
    "azure_trigger",
    "email_trigger",
];

enum RunAsScope<'a> {
    Workspace(&'a str),
    /// Every workspace where no member holds this username.
    WithoutMember(&'a str),
}

/// Moves the run-as principal of schedules, triggers and folder default rules. A row left on
/// the old principal no longer resolves: a schedule is disabled at its next push, a trigger
/// fails when it fires, and a folder rule rejects every runnable it matches.
/// `old_principal` must come from `username_to_own_permissioned_as`, never a group's.
async fn move_run_as_principal(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    old_principal: &str,
    new_principal: &str,
    scope: RunAsScope<'_>,
) -> error::Result<()> {
    debug_assert!(!old_principal.starts_with(windmill_common::users::PERMISSIONED_AS_GROUP_PREFIX));
    let (scope_sql, scope_bind) = match scope {
        RunAsScope::Workspace(w_id) => ("t.workspace_id = $3", w_id),
        RunAsScope::WithoutMember(username) => (
            "NOT EXISTS (SELECT 1 FROM usr WHERE usr.workspace_id = t.workspace_id AND usr.username = $3)",
            username,
        ),
    };
    // SAFETY: `table` comes from a hardcoded list and `scope_sql` from the match above.
    for table in std::iter::once("schedule").chain(TRIGGER_TABLES) {
        sqlx::query(&format!(
            "UPDATE {table} t SET permissioned_as = $1 WHERE t.permissioned_as = $2 AND {scope_sql}"
        ))
        .bind(new_principal)
        .bind(old_principal)
        .bind(scope_bind)
        .execute(&mut **tx)
        .await?;
    }
    // The rules are ordered, first match wins, so the rewrite keeps their order.
    sqlx::query(&format!(
        r#"UPDATE folder t SET default_permissioned_as = (
            SELECT jsonb_agg(
                CASE WHEN rule->>'permissioned_as' = $2
                     THEN jsonb_set(rule, ARRAY['permissioned_as'], to_jsonb($1::text))
                     ELSE rule END
                ORDER BY ord)
            FROM jsonb_array_elements(t.default_permissioned_as) WITH ORDINALITY AS r(rule, ord))
        WHERE t.default_permissioned_as @> jsonb_build_array(jsonb_build_object('permissioned_as', $2::text))
          AND {scope_sql}"#
    ))
    .bind(new_principal)
    .bind(old_principal)
    .bind(scope_bind)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

/// Moves the handlers that name a runnable under `old_prefix` (e.g. `u/alice/`) to the same path
/// under `new_prefix`, in the form each column stores: schedule handlers and the workspace
/// handlers' `path` carry a `script/` or `flow/` kind, a schedule's skip handler and a trigger's
/// error handler are bare script paths. A handler left on the old path fails exactly when it fires.
/// The Slack and Teams command scripts and the workspace's default app move the same way.
pub(crate) async fn move_handler_paths(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    w_id: &str,
    old_prefix: &str,
    new_prefix: &str,
) -> error::Result<()> {
    // `starts_with` rather than `LIKE`/regex: a legacy email-shaped username carries `.` and `_`,
    // which those would treat as wildcards and so rewrite another user's paths.
    let moved = |col: &str| {
        format!(
            "CASE WHEN starts_with({col}, $1) THEN $2 || substr({col}, char_length($1) + 1) ELSE {col} END"
        )
    };
    let moved_kind = |col: &str| {
        format!(
            "CASE WHEN starts_with({col}, 'script/' || $1) THEN 'script/' || $2 || substr({col}, char_length($1) + 8)
                  WHEN starts_with({col}, 'flow/' || $1) THEN 'flow/' || $2 || substr({col}, char_length($1) + 6)
                  ELSE {col} END"
        )
    };
    let names_old = |col: &str| {
        format!("(starts_with({col}, 'script/' || $1) OR starts_with({col}, 'flow/' || $1))")
    };

    // SAFETY: the interpolated column names are literals from this function.
    sqlx::query(&format!(
        "UPDATE schedule SET on_failure = {}, on_recovery = {}, on_success = {}, dynamic_skip = {}
         WHERE workspace_id = $3 AND ({} OR {} OR {} OR starts_with(dynamic_skip, $1))",
        moved_kind("on_failure"),
        moved_kind("on_recovery"),
        moved_kind("on_success"),
        moved("dynamic_skip"),
        names_old("on_failure"),
        names_old("on_recovery"),
        names_old("on_success"),
    ))
    .bind(old_prefix)
    .bind(new_prefix)
    .bind(w_id)
    .execute(&mut **tx)
    .await?;

    // SAFETY: `table` comes from the hardcoded `TRIGGER_TABLES`, not user input.
    for table in TRIGGER_TABLES {
        // A listener keeps the config it started with and its ping does not compare the handler,
        // so clearing `server_id` is what makes it restart on the rewritten path.
        let restart = match table {
            "http_trigger" | "email_trigger" => "",
            _ => ", server_id = NULL",
        };
        sqlx::query(&format!(
            "UPDATE {table} SET error_handler_path = {}{restart}
             WHERE workspace_id = $3 AND starts_with(error_handler_path, $1)",
            moved("error_handler_path"),
        ))
        .bind(old_prefix)
        .bind(new_prefix)
        .bind(w_id)
        .execute(&mut **tx)
        .await?;
    }

    for setting in [
        "error_handler",
        "success_handler",
        "variable_expiration_handler",
    ] {
        let path = format!("({setting}->>'path')");
        sqlx::query(&format!(
            "UPDATE workspace_settings SET {setting} = jsonb_set({setting}, '{{path}}', to_jsonb({}))
             WHERE workspace_id = $3 AND {}",
            moved_kind(&path),
            names_old(&path),
        ))
        .bind(old_prefix)
        .bind(new_prefix)
        .bind(w_id)
        .execute(&mut **tx)
        .await?;
    }

    sqlx::query(&format!(
        "UPDATE workspace_settings SET post_fork_script = {}
         WHERE workspace_id = $3 AND {}",
        moved_kind("post_fork_script"),
        names_old("post_fork_script"),
    ))
    .bind(old_prefix)
    .bind(new_prefix)
    .bind(w_id)
    .execute(&mut **tx)
    .await?;

    // The command scripts are read with `RunnableRef::from_setting`, which takes a bare script
    // path as well as a prefixed one, so both forms are moved.
    let moved_command = |col: &str| {
        format!(
            "CASE WHEN {} THEN {} ELSE {} END",
            names_old(col),
            moved_kind(col),
            moved(col)
        )
    };
    let names_command = |col: &str| format!("({} OR starts_with({col}, $1))", names_old(col));
    sqlx::query(&format!(
        "UPDATE workspace_settings
         SET slack_command_script = {}, teams_command_script = {}, default_app = {}
         WHERE workspace_id = $3 AND ({} OR {} OR starts_with(default_app, $1))",
        moved_command("slack_command_script"),
        moved_command("teams_command_script"),
        moved("default_app"),
        names_command("slack_command_script"),
        names_command("teams_command_script"),
    ))
    .bind(old_prefix)
    .bind(new_prefix)
    .bind(w_id)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

/// A user's vault cannot move onto a name whose vault still holds an earlier user's sealed
/// secrets.
async fn refuse_sealed_rename_conflict(
    conn: &mut sqlx::PgConnection,
    w_id: &str,
    old_username: &str,
    new_username: &str,
) -> error::Result<()> {
    // Sealing holds its vault row FOR SHARE: locking both rows keeps a value from being sealed
    // under either name after this check, until the rename commits.
    sqlx::query!(
        "SELECT scope FROM sealed_vault WHERE workspace_id = $1 AND scope IN ('u/' || $2, 'u/' || $3)
         FOR UPDATE",
        w_id,
        old_username,
        new_username
    )
    .fetch_all(&mut *conn)
    .await?;
    let conflict = sqlx::query_scalar!(
        "SELECT EXISTS(SELECT 1 FROM sealed_vault WHERE workspace_id = $1 AND scope = 'u/' || $2)
            AND EXISTS(SELECT 1 FROM sealed_vault WHERE workspace_id = $1 AND scope = 'u/' || $3)
            AND EXISTS(SELECT 1 FROM variable WHERE workspace_id = $1
                       AND starts_with(path, 'u/' || $3 || '/') AND starts_with(value, '$sealed:'))",
        w_id,
        old_username,
        new_username
    )
    .fetch_one(&mut *conn)
    .await?
    .unwrap_or(false);
    if conflict {
        return Err(Error::BadRequest(format!(
            "u/{new_username} still has sealed secrets of an earlier user in {w_id}: delete them \
             before renaming onto that name"
        )));
    }
    Ok(())
}

async fn update_username_in_workpsace<'c>(
    tx: &mut sqlx::Transaction<'c, sqlx::Postgres>,
    db: &DB,
    email: &str,
    old_username: &str,
    new_username: &str,
    w_id: &str,
) -> error::Result<()> {
    // ---- sealed secret vault ----
    // A sealed value is bound to its vault, not its path: the vault moves with the variables.
    // A vault left under the new name by an earlier user goes if nothing is sealed to it. Decided
    // before this workspace's external secrets are renamed, which a refusal could not undo;
    // `rename_user` checks every workspace first for the same reason.
    sqlx::query!(
        "DELETE FROM sealed_vault WHERE workspace_id = $1 AND scope = 'u/' || $2
         AND NOT EXISTS (SELECT 1 FROM variable WHERE workspace_id = $1
                         AND starts_with(path, 'u/' || $2 || '/') AND starts_with(value, '$sealed:'))",
        w_id,
        new_username
    )
    .execute(&mut **tx)
    .await?;
    let moved = sqlx::query!(
        "UPDATE sealed_vault SET scope = 'u/' || $1 WHERE scope = 'u/' || $2 AND workspace_id = $3
         AND NOT EXISTS (SELECT 1 FROM sealed_vault WHERE workspace_id = $3 AND scope = 'u/' || $1)",
        new_username,
        old_username,
        w_id
    )
    .execute(&mut **tx)
    .await?
    .rows_affected();
    if moved == 0 {
        refuse_sealed_rename_conflict(&mut **tx, w_id, old_username, new_username).await?;
    }

    // ---- data table tenants ----
    // Tenants name the user, so the rename has to follow here too; a list left naming the old
    // username silently drops the access instead of moving it.
    windmill_common::workspaces::rename_datatable_tenant_in_workspace(
        tx,
        w_id,
        &format!("u/{old_username}"),
        &format!("u/{new_username}"),
    )
    .await?;

    // ---- instance and workspace users ----
    sqlx::query!(
        "UPDATE usr SET username = $1 WHERE email = $2",
        new_username,
        email
    )
    .execute(&mut **tx)
    .await?;

    sqlx::query!(
        "UPDATE usr_to_group SET usr = $1 WHERE usr = $2 AND workspace_id = $3",
        new_username,
        old_username,
        w_id
    )
    .execute(&mut **tx)
    .await?;

    // ---- v2_job ----
    sqlx::query!(
        r#"UPDATE v2_job SET runnable_path = REGEXP_REPLACE(runnable_path,'u/' || $2 || '/(.*)','u/' || $1 || '/\1') WHERE starts_with(runnable_path, 'u/' || $2 || '/') AND workspace_id = $3"#,
        new_username,
        old_username,
        w_id
    )
    .execute(&mut **tx)
    .await?;

    sqlx::query!(
        r#"UPDATE v2_job SET trigger = REGEXP_REPLACE(trigger,'u/' || $2 || '/(.*)','u/' || $1 || '/\1') WHERE starts_with(trigger, 'u/' || $2 || '/') AND workspace_id = $3"#,
        new_username,
        old_username,
        w_id
    )
    .execute(&mut **tx)
    .await?;

    // An account still holding a reserved job name shares it with jobs Windmill ran under that
    // name (logged-out visitors, `SUPERADMIN_SECRET`, handlers), which must stay Windmill's:
    // moving them would hand those runs to the account. Of those, only `SUPERADMIN_SECRET` jobs
    // also run as `u/<name>`, so for the others `permissioned_as` is the account's own.
    if old_username != SUPERADMIN_SECRET_USERNAME {
        sqlx::query!(
            "UPDATE v2_job SET permissioned_as = ('u/' || $1) WHERE permissioned_as = ('u/' || $2) AND workspace_id = $3",
            new_username,
            old_username,
            w_id
        )
        .execute(&mut **tx)
        .await?;
    }

    if !RESERVED_JOB_USERNAMES.contains(&old_username) {
        sqlx::query!(
            "UPDATE v2_job SET created_by = $1 WHERE created_by = $2 AND workspace_id = $3",
            new_username,
            old_username,
            w_id
        )
        .execute(&mut **tx)
        .await?;

        // ---- v2_job_queue ----
        sqlx::query!(
            "UPDATE v2_job_queue SET canceled_by = $1 WHERE canceled_by = $2 AND workspace_id = $3",
            new_username,
            old_username,
            w_id
        )
        .execute(&mut **tx)
        .await?;

        // ---- v2_job_completed ----
        sqlx::query!(
            "UPDATE v2_job_completed SET canceled_by = $1 WHERE canceled_by = $2 AND workspace_id = $3",
            new_username,
            old_username,
            w_id
        )
        .execute(&mut **tx)
        .await?;
    }

    // ---- resources----
    sqlx::query!(
        r#"UPDATE resource SET created_by = $1 WHERE created_by = $2 AND workspace_id = $3"#,
        new_username,
        old_username,
        w_id
    )
    .execute(&mut **tx)
    .await?;

    sqlx::query!(
        r#"UPDATE resource_type SET created_by = $1 WHERE created_by = $2 AND workspace_id = $3"#,
        new_username,
        old_username,
        w_id
    )
    .execute(&mut **tx)
    .await?;

    sqlx::query!(
        r#"UPDATE resource SET path = REGEXP_REPLACE(path,'u/' || $2 || '/(.*)','u/' || $1 || '/\1') WHERE starts_with(path, 'u/' || $2 || '/') AND workspace_id = $3"#,
        new_username,
        old_username,
        w_id
    ).execute(&mut **tx)
    .await?;

    sqlx::query!(
        "UPDATE resource SET extra_perms = extra_perms - ('u/' || $2) || jsonb_build_object(('u/' || $1), extra_perms->('u/' || $2)) WHERE extra_perms ? ('u/' || $2) AND workspace_id = $3",
        new_username,
        old_username,
        w_id
    )
    .execute(&mut **tx)
    .await?;

    // Eval datasets are path-addressed like every other object, so a username change moves them
    // too. The foreign keys cascade the rename onto their cases and experiments; the experiment
    // subject (the agent a run was of) is a `u/<user>/` path of its own inside JSONB, so it is
    // rewritten separately or a user's own runs would detach from their renamed agent.
    sqlx::query!(
        r#"UPDATE eval_dataset SET path = REGEXP_REPLACE(path,'u/' || $2 || '/(.*)','u/' || $1 || '/\1') WHERE starts_with(path, 'u/' || $2 || '/') AND workspace_id = $3"#,
        new_username,
        old_username,
        w_id
    ).execute(&mut **tx)
    .await?;

    sqlx::query!(
        "UPDATE eval_dataset SET extra_perms = extra_perms - ('u/' || $2) || jsonb_build_object(('u/' || $1), extra_perms->('u/' || $2)) WHERE extra_perms ? ('u/' || $2) AND workspace_id = $3",
        new_username,
        old_username,
        w_id
    )
    .execute(&mut **tx)
    .await?;

    sqlx::query!(
        r#"UPDATE eval_experiment SET subject = jsonb_set(subject, '{path}', to_jsonb(REGEXP_REPLACE(subject->>'path','u/' || $2 || '/(.*)','u/' || $1 || '/\1'))) WHERE starts_with(subject->>'path', 'u/' || $2 || '/') AND workspace_id = $3"#,
        new_username,
        old_username,
        w_id
    ).execute(&mut **tx)
    .await?;

    sqlx::query!(
        "UPDATE eval_dataset SET created_by = $1 WHERE created_by = $2 AND workspace_id = $3",
        new_username,
        old_username,
        w_id
    )
    .execute(&mut **tx)
    .await?;
    sqlx::query!(
        "UPDATE eval_dataset SET edited_by = $1 WHERE edited_by = $2 AND workspace_id = $3",
        new_username,
        old_username,
        w_id
    )
    .execute(&mut **tx)
    .await?;
    sqlx::query!(
        "UPDATE eval_case SET created_by = $1 WHERE created_by = $2 AND workspace_id = $3",
        new_username,
        old_username,
        w_id
    )
    .execute(&mut **tx)
    .await?;
    sqlx::query!(
        "UPDATE eval_experiment SET created_by = $1 WHERE created_by = $2 AND workspace_id = $3",
        new_username,
        old_username,
        w_id
    )
    .execute(&mut **tx)
    .await?;

    // A dataset's scorers name scripts and agents by path in a JSONB array, which the rewrites
    // above do not reach; those runnables are renamed elsewhere in this transaction, so each
    // scorer path under the old username is rewritten too or the dataset points at a runnable that
    // no longer exists.
    sqlx::query!(
        r#"UPDATE eval_dataset SET scorers = COALESCE((
                SELECT jsonb_agg(
                    CASE WHEN starts_with(elem->>'path', 'u/' || $2 || '/')
                    THEN jsonb_set(elem, '{path}', to_jsonb(REGEXP_REPLACE(elem->>'path','u/' || $2 || '/(.*)','u/' || $1 || '/\1')))
                    ELSE elem END)
                FROM jsonb_array_elements(scorers) elem), '[]'::jsonb)
           WHERE workspace_id = $3
             AND EXISTS (SELECT 1 FROM jsonb_array_elements(scorers) e WHERE starts_with(e->>'path', 'u/' || $2 || '/'))"#,
        new_username,
        old_username,
        w_id
    ).execute(&mut **tx)
    .await?;

    // ---- variables ----

    // Handle Vault secret renames before updating paths in DB
    let old_prefix = format!("u/{}/", old_username);
    let new_prefix = format!("u/{}/", new_username);
    reject_http_store_refs_under_prefix(&mut **tx, w_id, &old_prefix).await?;

    // Fetch all externally-stored secret variables under this user's path
    let vault_secrets: Vec<(String, String)> = sqlx::query!(
        r#"SELECT path, value::text AS "value!" FROM variable
           WHERE starts_with(path, 'u/' || $1 || '/')
           AND workspace_id = $2
           AND is_secret = true
           AND (value LIKE '$vault:%' OR value LIKE '$azure_kv:%')"#,
        old_username,
        w_id
    )
    .fetch_all(&mut **tx)
    .await?
    .into_iter()
    .map(|r| (r.path, r.value))
    .collect();

    // Rename secrets in Vault and get the new values
    let vault_updates =
        rename_vault_secrets_with_prefix(db, w_id, &old_prefix, &new_prefix, vault_secrets).await?;

    // Update the values in the DB for renamed Vault secrets (using OLD path, before path update)
    for (old_path, new_value) in vault_updates {
        sqlx::query!(
            "UPDATE variable SET value = $1 WHERE path = $2 AND workspace_id = $3",
            new_value,
            old_path,
            w_id
        )
        .execute(&mut **tx)
        .await?;
    }

    // Now update the paths in the database
    sqlx::query!(
        r#"UPDATE variable SET path = REGEXP_REPLACE(path,'u/' || $2 || '/(.*)','u/' || $1 || '/\1') WHERE starts_with(path, 'u/' || $2 || '/') AND workspace_id = $3"#,
        new_username,
        old_username,
        w_id
    ).execute(&mut **tx)
    .await?;

    sqlx::query!(
        r#"UPDATE native_trigger SET connection_path = REGEXP_REPLACE(connection_path, 'u/' || $2 || '/(.*)', 'u/' || $1 || '/\1') WHERE starts_with(connection_path, 'u/' || $2 || '/') AND workspace_id = $3"#,
        new_username,
        old_username,
        w_id
    )
    .execute(&mut **tx)
    .await?;

    sqlx::query!(
        r#"UPDATE workspace_integrations SET resource_path = REGEXP_REPLACE(resource_path, 'u/' || $2 || '/(.*)', 'u/' || $1 || '/\1') WHERE starts_with(resource_path, 'u/' || $2 || '/') AND workspace_id = $3"#,
        new_username,
        old_username,
        w_id
    )
    .execute(&mut **tx)
    .await?;

    sqlx::query!(
        "UPDATE variable SET extra_perms = extra_perms - ('u/' || $2) || jsonb_build_object(('u/' || $1), extra_perms->('u/' || $2)) WHERE extra_perms ? ('u/' || $2) AND workspace_id = $3",
        new_username,
        old_username,
        w_id
    )
    .execute(&mut **tx)
    .await?;

    // ---- scripts ----
    sqlx::query!(
        r#"UPDATE script SET path = REGEXP_REPLACE(path,'u/' || $2 || '/(.*)','u/' || $1 || '/\1') WHERE starts_with(path, 'u/' || $2 || '/') AND workspace_id = $3"#,
        new_username,
        old_username,
        w_id
    )
    .execute(&mut **tx)
    .await?;

    sqlx::query!(
        "UPDATE script SET created_by = $1 WHERE created_by = $2 AND workspace_id = $3",
        new_username,
        old_username,
        w_id
    )
    .execute(&mut **tx)
    .await
    .unwrap();

    sqlx::query!(
        "UPDATE flow_version SET created_by = $1 WHERE created_by = $2 AND workspace_id = $3",
        new_username,
        old_username,
        w_id
    )
    .execute(&mut **tx)
    .await?;

    sqlx::query!(
        "UPDATE script SET extra_perms = extra_perms - ('u/' || $2) || jsonb_build_object(('u/' || $1), extra_perms->('u/' || $2)) WHERE extra_perms ? ('u/' || $2) AND workspace_id = $3",
        new_username,
        old_username,
        w_id
    )
    .execute(&mut **tx)
    .await?;

    // ---- flows ----
    sqlx::query!(
        r#"INSERT INTO flow
            (workspace_id, path, summary, description, archived, extra_perms, dependency_job, tag, ws_error_handler_muted, dedicated_worker, timeout, visible_to_runner_only, on_behalf_of, on_behalf_of_email, concurrency_key, versions, value, schema, edited_by, edited_at, job_token_scopes)
        SELECT workspace_id, REGEXP_REPLACE(path,'u/' || $2 || '/(.*)','u/' || $1 || '/\1'), summary, description, archived, extra_perms, dependency_job, tag, ws_error_handler_muted, dedicated_worker, timeout, visible_to_runner_only, on_behalf_of, on_behalf_of_email, concurrency_key, versions, value, schema, edited_by, edited_at, job_token_scopes
            FROM flow
            WHERE starts_with(path, 'u/' || $2 || '/') AND workspace_id = $3"#,
        new_username,
        old_username,
        w_id
    ).execute(&mut **tx)
    .await?;

    sqlx::query!(
        r#"UPDATE flow_version SET path = REGEXP_REPLACE(path,'u/' || $2 || '/(.*)','u/' || $1 || '/\1') WHERE starts_with(path, 'u/' || $2 || '/') AND workspace_id = $3"#,
        new_username,
        old_username,
        w_id
    )
    .execute(&mut **tx)
    .await?;

    sqlx::query!(
        r#"UPDATE workspace_runnable_dependencies SET flow_path = REGEXP_REPLACE(flow_path,'u/' || $2 || '/(.*)','u/' || $1 || '/\1') WHERE starts_with(flow_path, 'u/' || $2 || '/') AND workspace_id = $3"#,
        new_username,
        old_username,
        w_id
    ).execute(&mut **tx)
    .await?;

    // NB: workspace_runnable_dependencies.app_path is intentionally NOT rewritten here.
    // Its FK to app(path, workspace_id) is ON UPDATE CASCADE, so the `UPDATE app SET path`
    // below propagates the new path automatically. Rewriting it manually here (before the
    // app row is renamed) points the row at a not-yet-existing app path and violates
    // fk_workspace_runnable_dependencies_app_path. (flow_path above DOES need the manual
    // rewrite because flows are migrated via INSERT-new + DELETE-old, not UPDATE flow.path,
    // so the cascade never fires for them.)

    sqlx::query!(
        r#"UPDATE workspace_runnable_dependencies SET runnable_path = REGEXP_REPLACE(runnable_path,'u/' || $2 || '/(.*)','u/' || $1 || '/\1') WHERE starts_with(runnable_path, 'u/' || $2 || '/') AND workspace_id = $3"#,
        new_username,
        old_username,
        w_id
    ).execute(&mut **tx)
    .await?;

    sqlx::query!(
        r#"UPDATE asset SET usage_path = REGEXP_REPLACE(usage_path,'u/' || $2 || '/(.*)','u/' || $1 || '/\1') WHERE starts_with(usage_path, 'u/' || $2 || '/') AND workspace_id = $3"#,
        new_username,
        old_username,
        w_id
    )
    .execute(&mut **tx)
    .await?;

    sqlx::query!(
        r#"UPDATE flow_node SET path = REGEXP_REPLACE(path,'u/' || $2 || '/(.*)','u/' || $1 || '/\1') WHERE starts_with(path, 'u/' || $2 || '/') AND workspace_id = $3 AND NOT EXISTS (SELECT 1 FROM flow_node d WHERE d.workspace_id = $3 AND d.hash_v2 = flow_node.hash_v2 AND d.path = REGEXP_REPLACE(flow_node.path,'u/' || $2 || '/(.*)','u/' || $1 || '/\1'))"#,
        new_username,
        old_username,
        w_id
    )
    .execute(&mut **tx)
    .await?;

    sqlx::query!(
        "DELETE FROM flow WHERE starts_with(path, 'u/' || $1 || '/') AND workspace_id = $2",
        old_username,
        w_id
    )
    .execute(&mut **tx)
    .await?;

    sqlx::query!(
        "UPDATE flow SET extra_perms = extra_perms - ('u/' || $2) || jsonb_build_object(('u/' || $1), extra_perms->('u/' || $2)) WHERE extra_perms ? ('u/' || $2) AND workspace_id = $3",
        new_username,
        old_username,
        w_id
    )
    .execute(&mut **tx)
    .await?;

    // ---- draft ----
    sqlx::query!(
        r#"UPDATE draft SET path = REGEXP_REPLACE(path,'u/' || $2 || '/(.*)','u/' || $1 || '/\1') WHERE starts_with(path, 'u/' || $2 || '/') AND workspace_id = $3"#,
        new_username,
        old_username,
        w_id
    )
    .execute(&mut **tx)
    .await?;

    sqlx::query!(
        r#"UPDATE draft SET value = to_json(jsonb_set(to_jsonb(value), ARRAY['path'], to_jsonb(REGEXP_REPLACE(value->>'path','u/' || $2 || '/(.*)','u/' || $1 || '/\1')))) WHERE starts_with(value->>'path', 'u/' || $2 || '/') AND workspace_id = $3"#,
        new_username,
        old_username,
        w_id
    ).execute(&mut **tx)
    .await?;

    // ---- app ----
    sqlx::query!(
        r#"UPDATE app SET path = REGEXP_REPLACE(path,'u/' || $2 || '/(.*)','u/' || $1 || '/\1') WHERE starts_with(path, 'u/' || $2 || '/') AND workspace_id = $3"#,
        new_username,
        old_username,
        w_id
    )
    .execute(&mut **tx)
    .await?;

    sqlx::query!(
        "UPDATE app SET policy = jsonb_set(policy, ARRAY['on_behalf_of'], to_jsonb('u/' || $1)) WHERE policy->>'on_behalf_of' = ('u/' || $2) AND workspace_id = $3",
        new_username,
        old_username,
        w_id
    )
    .execute(&mut **tx)
    .await?;

    sqlx::query(
        "UPDATE resource SET value = jsonb_set(value, '{on_behalf_of}', to_jsonb('u/' || $1))
         WHERE resource_type = 'ai_agent' AND value->>'on_behalf_of' = ('u/' || $2)
           AND workspace_id = $3",
    )
    .bind(new_username)
    .bind(old_username)
    .bind(w_id)
    .execute(&mut **tx)
    .await?;

    // An app draft carries a copy of the deployed policy, so the rename must reach it
    // there too — same reason as the script/flow draft sweep below.
    sqlx::query!(
        r#"UPDATE draft SET value = to_json(jsonb_set(to_jsonb(value), ARRAY['policy', 'on_behalf_of'], to_jsonb('u/' || $1))) WHERE typ IN ('app', 'raw_app') AND value->'policy'->>'on_behalf_of' = ('u/' || $2) AND workspace_id = $3"#,
        new_username,
        old_username,
        w_id
    )
    .execute(&mut **tx)
    .await?;

    sqlx::query!(
        "UPDATE app SET extra_perms = extra_perms - ('u/' || $2) || jsonb_build_object(('u/' || $1), extra_perms->('u/' || $2)) WHERE extra_perms ? ('u/' || $2) AND workspace_id = $3",
        new_username,
        old_username,
        w_id
    )
    .execute(&mut **tx)
    .await?;

    // ---- app_version ----

    sqlx::query!(
        "UPDATE app_version SET created_by = $1 WHERE created_by = $2 AND EXISTS (SELECT 1 FROM app WHERE workspace_id = $3 AND app.id = app_version.app_id)",
        new_username,
        old_username,
        w_id
    )
    .execute(&mut **tx)
    .await?;

    // ---- schedules ----

    sqlx::query!(
        r#"UPDATE schedule SET path = REGEXP_REPLACE(path,'u/' || $2 || '/(.*)','u/' || $1 || '/\1') WHERE starts_with(path, 'u/' || $2 || '/') AND workspace_id = $3"#,
        new_username,
        old_username,
        w_id
    )
    .execute(&mut **tx)
    .await?;

    sqlx::query!(
        r#"UPDATE schedule SET script_path = REGEXP_REPLACE(script_path,'u/' || $2 || '/(.*)','u/' || $1 || '/\1') WHERE starts_with(script_path, 'u/' || $2 || '/') AND workspace_id = $3"#,
        new_username,
        old_username,
        w_id
    )
    .execute(&mut **tx)
    .await?;

    sqlx::query!(
        "UPDATE schedule SET edited_by = $1 WHERE edited_by = $2 AND workspace_id = $3",
        new_username,
        old_username,
        w_id
    )
    .execute(&mut **tx)
    .await
    .unwrap();

    sqlx::query!(
        "UPDATE schedule SET extra_perms = extra_perms - ('u/' || $2) || jsonb_build_object(('u/' || $1), extra_perms->('u/' || $2)) WHERE extra_perms ? ('u/' || $2) AND workspace_id = $3",
        new_username,
        old_username,
        w_id
    )
    .execute(&mut **tx)
    .await?;

    // ---- triggers ----
    // `starts_with` rather than `LIKE`/regex: a legacy email-shaped username carries `.` and `_`,
    // which those would treat as wildcards and so rewrite another user's paths.
    // SAFETY: `table` comes from the hardcoded `TRIGGER_TABLES`, not user input.
    for table in TRIGGER_TABLES {
        sqlx::query(&format!(
            "UPDATE {table} SET
                path = CASE WHEN starts_with(path, 'u/' || $2 || '/')
                    THEN 'u/' || $1 || substr(path, char_length($2) + 3) ELSE path END,
                script_path = CASE WHEN starts_with(script_path, 'u/' || $2 || '/')
                    THEN 'u/' || $1 || substr(script_path, char_length($2) + 3) ELSE script_path END,
                edited_by = CASE WHEN edited_by = $2 THEN $1 ELSE edited_by END,
                extra_perms = CASE WHEN extra_perms ? ('u/' || $2)
                    THEN extra_perms - ('u/' || $2) || jsonb_build_object('u/' || $1, extra_perms->('u/' || $2))
                    ELSE extra_perms END
            WHERE workspace_id = $3
              AND (starts_with(path, 'u/' || $2 || '/') OR starts_with(script_path, 'u/' || $2 || '/')
                   OR edited_by = $2 OR extra_perms ? ('u/' || $2))"
        ))
        .bind(new_username)
        .bind(old_username)
        .bind(w_id)
        .execute(&mut **tx)
        .await?;
    }

    sqlx::query(
        "UPDATE mcp_toolset SET
            path = CASE WHEN starts_with(path, 'u/' || $2 || '/')
                THEN 'u/' || $1 || substr(path, char_length($2) + 3) ELSE path END,
            scripts = ARRAY(SELECT CASE WHEN starts_with(elem, 'u/' || $2 || '/')
                THEN 'u/' || $1 || substr(elem, char_length($2) + 3) ELSE elem END FROM unnest(scripts) AS elem),
            flows = ARRAY(SELECT CASE WHEN starts_with(elem, 'u/' || $2 || '/')
                THEN 'u/' || $1 || substr(elem, char_length($2) + 3) ELSE elem END FROM unnest(flows) AS elem),
            edited_by = CASE WHEN edited_by = $2 THEN $1 ELSE edited_by END,
            extra_perms = CASE WHEN extra_perms ? ('u/' || $2)
                THEN extra_perms - ('u/' || $2) || jsonb_build_object('u/' || $1, extra_perms->('u/' || $2))
                ELSE extra_perms END
        WHERE workspace_id = $3
          AND (starts_with(path, 'u/' || $2 || '/')
               OR EXISTS (SELECT 1 FROM unnest(scripts) AS s WHERE starts_with(s, 'u/' || $2 || '/'))
               OR EXISTS (SELECT 1 FROM unnest(flows) AS f WHERE starts_with(f, 'u/' || $2 || '/'))
               OR edited_by = $2 OR extra_perms ? ('u/' || $2))",
    )
    .bind(new_username)
    .bind(old_username)
    .bind(w_id)
    .execute(&mut **tx)
    .await?;

    // ---- run-as principal ----
    // Canonicalised, not `'u/' || name`: an email-shaped username is stored bare, so the
    // prefixed form would miss those rows and leave them naming a user that no longer exists.
    if let Some(old_principal) =
        windmill_common::users::username_to_own_permissioned_as(old_username)
    {
        let new_principal = windmill_common::users::username_to_permissioned_as(new_username);
        sqlx::query!(
            "UPDATE script SET on_behalf_of = $1 WHERE on_behalf_of = $2 AND workspace_id = $3",
            &new_principal,
            &old_principal,
            w_id
        )
        .execute(&mut **tx)
        .await?;

        sqlx::query!(
            "UPDATE flow SET on_behalf_of = $1 WHERE on_behalf_of = $2 AND workspace_id = $3",
            &new_principal,
            &old_principal,
            w_id
        )
        .execute(&mut **tx)
        .await?;

        // A draft carries the principal in its value: deploying one that still names the old
        // principal would be rejected as a pair naming somebody who no longer exists.
        sqlx::query!(
            r#"UPDATE draft SET value = to_json(jsonb_set(to_jsonb(value), ARRAY['on_behalf_of'], to_jsonb($1::text))) WHERE value->>'on_behalf_of' = $2 AND workspace_id = $3"#,
            &new_principal,
            &old_principal,
            w_id
        ).execute(&mut **tx)
        .await?;

        move_run_as_principal(
            tx,
            &old_principal,
            &new_principal,
            RunAsScope::Workspace(w_id),
        )
        .await?;
    }

    move_handler_paths(tx, w_id, &old_prefix, &new_prefix).await?;

    // ---- group_ ----

    sqlx::query!(
        "UPDATE group_ SET extra_perms = extra_perms - ('u/' || $2) || jsonb_build_object(('u/' || $1), extra_perms->('u/' || $2)) WHERE extra_perms ? ('u/' || $2) AND workspace_id = $3",
        new_username,
        old_username,
        w_id
    )
    .execute(&mut **tx)
    .await?;

    // ---- folders ----

    sqlx::query!(
        "UPDATE folder SET created_by = $1 WHERE created_by = $2 AND workspace_id = $3",
        new_username,
        old_username,
        w_id
    )
    .execute(&mut **tx)
    .await?;

    sqlx::query!(
        "UPDATE folder SET owners = ARRAY_REPLACE(owners, 'u/' || $2, 'u/' || $1) WHERE  ('u/' || $2) = ANY(owners) AND workspace_id = $3",
        new_username,
        old_username,
        w_id
    )
    .execute(&mut **tx)
    .await?;

    sqlx::query!(
        "UPDATE folder SET extra_perms = extra_perms - ('u/' || $2) || jsonb_build_object(('u/' || $1), extra_perms->('u/' || $2)) WHERE extra_perms ? ('u/' || $2) AND workspace_id = $3",
        new_username,
        old_username,
        w_id
    )
    .execute(&mut **tx)
    .await?;

    // ---- input ----

    sqlx::query!(
        "UPDATE input SET created_by = $1 WHERE created_by = $2 AND workspace_id = $3",
        new_username,
        old_username,
        w_id
    )
    .execute(&mut **tx)
    .await
    .unwrap();

    // ---- favorite ----

    sqlx::query!(
        "UPDATE favorite SET usr = $1 WHERE usr = $2 AND workspace_id = $3",
        new_username,
        old_username,
        w_id
    )
    .execute(&mut **tx)
    .await
    .unwrap();

    // ---- capture ----

    sqlx::query!(
        "UPDATE capture SET created_by = $1 WHERE created_by = $2 AND workspace_id = $3",
        new_username,
        old_username,
        w_id
    )
    .execute(&mut **tx)
    .await
    .unwrap();

    // ---- token ----

    sqlx::query!(
        "UPDATE token SET owner = ('u/' || $1) WHERE owner = ('u/' || $2) AND workspace_id = $3",
        new_username,
        old_username,
        w_id
    )
    .execute(&mut **tx)
    .await
    .unwrap();

    sqlx::query!(
        r#"UPDATE token SET scopes = array(select regexp_replace(unnest(scopes), 'run:([^/]+)/u/' || $2 || '/(.+)', 'run:\1/u/' || $1 || '/\2')) WHERE EXISTS (SELECT 1 FROM UNNEST(scopes) scope WHERE scope LIKE ('run:%/u/' || $2 || '/%')) AND workspace_id = $3"#,
        new_username,
        old_username,
        w_id
    )
    .execute(&mut **tx)
    .await?;

    // ---- raw_app ----

    sqlx::query!(
        "UPDATE raw_app SET extra_perms = extra_perms - ('u/' || $2) || jsonb_build_object(('u/' || $1), extra_perms->('u/' || $2)) WHERE extra_perms ? ('u/' || $2) AND workspace_id = $3",
        new_username,
        old_username,
        w_id
    )
    .execute(&mut **tx)
    .await?;

    Ok(())
}

/// Reset password using a token
async fn reset_password(
    windmill_common::client_ip::ClientIp(client_ip): windmill_common::client_ip::ClientIp,
    Extension(db): Extension<DB>,
    Extension(argon2): Extension<Arc<Argon2<'_>>>,
    Json(req): Json<ResetPassword>,
) -> Result<Json<PasswordResetResponse>> {
    if windmill_common::global_settings::DISABLE_PASSWORD_LOGIN
        .load(std::sync::atomic::Ordering::Relaxed)
    {
        return Err(Error::BadRequest(
            "Password login is disabled on this instance".to_string(),
        ));
    }

    windmill_common::auth_rate_limit::check(
        windmill_common::auth_rate_limit::AuthLimit::TokenRedeem,
        client_ip,
    )?;

    let mut tx = db.begin().await?;

    // Find the token and verify it's not expired
    let magic_link = sqlx::query!(
        "SELECT email FROM magic_link WHERE token = $1 AND expiration > NOW()",
        &req.token
    )
    .fetch_optional(&mut *tx)
    .await?;

    let email = match magic_link {
        Some(link) => link.email,
        None => {
            return Err(Error::BadRequest(
                "Invalid or expired password reset token".to_string(),
            ))
        }
    };

    // Hash the new password
    let password_hash = crate::users_oss::hash_password(argon2, req.new_password)?;

    // Update the password
    let rows_updated = sqlx::query!(
        "UPDATE password SET password_hash = $1 WHERE email = $2 AND login_type = 'password'",
        &password_hash,
        &email
    )
    .execute(&mut *tx)
    .await?
    .rows_affected();

    if rows_updated == 0 {
        return Err(Error::BadRequest(
            "Unable to update password. User may not exist or may use a different login method."
                .to_string(),
        ));
    }

    // Delete the used token and any other tokens for this email
    sqlx::query!("DELETE FROM magic_link WHERE email = $1", &email)
        .execute(&mut *tx)
        .await?;

    // Invalidate all existing sessions for this user
    sqlx::query!(
        "DELETE FROM token WHERE email = $1 AND label = 'session'",
        &email
    )
    .execute(&mut *tx)
    .await?;
    revoke_mcp_oauth_grants(&mut *tx, &email, None).await?;

    // Audit log
    let audit_author = AuditAuthor {
        email: email.clone(),
        username: email.clone(),
        username_override: None,
        token_prefix: None,
    };

    audit_log(
        &mut *tx,
        &audit_author,
        "users.password_reset",
        ActionKind::Update,
        "global",
        Some(&email),
        None,
    )
    .await?;

    tx.commit().await?;

    Ok(Json(PasswordResetResponse {
        message: "Password has been reset successfully. You can now log in with your new password."
            .to_string(),
    }))
}
