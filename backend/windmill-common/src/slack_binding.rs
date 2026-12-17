//! Which Slack team and app a workspace's Slack connection belongs to, and which signing secret
//! verifies the requests that reach it.
//!
//! A connection records the `team_id` Slack answered for its bot token, the app Slack named for
//! it (from the OAuth exchange, or `bots.info` for a pasted token), and its kind:
//! - `instance`: made with the instance's Slack app. Reached by requests the instance's secret
//!   verifies, and only from the app Slack named for its own token.
//! - `own`: made while the workspace had its own Slack app. Reached only by requests its own
//!   signing secret verifies; removed with that app's settings.
//! - `unconfirmed`: connected before kinds were recorded. Reached as it was then, on its team, until
//!   Slack shows which app its bot token belongs to (it is then a connection of that app, checked
//!   with the secret it was checked with before) or until `slack_confirm_by`, when it is removed
//!   and the workspace's admins are told to reconnect.
//!
//! The app of a connection is never taken from a request. A bot user belongs to one app in one
//! team, so a token whose bot user (from `auth.test`, which needs no scope) is that of a known app
//! in the team belongs to that app: this confirms tokens without the `users:read` scope that
//! `bots.info` needs.

use std::{
    collections::HashMap,
    sync::Mutex,
    time::{Duration, Instant},
};

use crate::{
    error::{Error, Result},
    oauth2::WORKSPACE_SLACK_BOT_TOKEN_PATH,
    utils::{report_critical_error, HTTP_CLIENT},
    variables::get_secret_value_as_admin,
    DB,
};

pub const KIND_INSTANCE: &str = "instance";
pub const KIND_OWN: &str = "own";
pub const KIND_UNCONFIRMED: &str = "unconfirmed";

/// A Slack Web API method's URL. Debug builds read `SLACK_API_BASE_URL`, to run against a local
/// stand-in for Slack.
pub fn slack_api_url(method: &str) -> String {
    #[cfg(debug_assertions)]
    if let Ok(base) = std::env::var("SLACK_API_BASE_URL") {
        return format!("{}/{method}", base.trim_end_matches('/'));
    }
    format!("https://slack.com/api/{method}")
}

/// Slack's answer to `auth.test` for a bot token. It names the token's team and bot, never its
/// app: [`token_app`] asks for that.
pub enum TokenCheck {
    Owner {
        team_id: String,
        team_name: Option<String>,
        bot_id: Option<String>,
        /// The bot's user in the team.
        bot_user_id: Option<String>,
    },
    /// Slack answered that the token is not, or no longer, valid, with its error code.
    Refused(String),
    /// Slack could not be asked or gave another answer: nothing is known about the token.
    Unconfirmed(String),
}

pub async fn check_bot_token(token: &str) -> TokenCheck {
    let call = async {
        HTTP_CLIENT
            .post(slack_api_url("auth.test"))
            .bearer_auth(token)
            .send()
            .await?
            .json::<serde_json::Value>()
            .await
    };
    let body = match tokio::time::timeout(Duration::from_secs(5), call).await {
        Ok(Ok(body)) => body,
        Ok(Err(e)) => return TokenCheck::Unconfirmed(e.to_string()),
        Err(_) => return TokenCheck::Unconfirmed("Slack did not answer in time".to_string()),
    };
    match (body["ok"].as_bool(), body["team_id"].as_str()) {
        (Some(true), Some(team_id)) => TokenCheck::Owner {
            team_id: team_id.to_string(),
            team_name: body["team"].as_str().map(str::to_string),
            bot_id: body["bot_id"]
                .as_str()
                .filter(|b| !b.is_empty())
                .map(str::to_string),
            bot_user_id: body["user_id"]
                .as_str()
                .filter(|u| !u.is_empty())
                .map(str::to_string),
        },
        (Some(false), _) => {
            let error = body["error"].as_str().unwrap_or("unknown_error");
            // Only these say the token itself is unusable; a connection is removed on no other.
            match error {
                "invalid_auth" | "not_authed" | "token_revoked" | "token_expired"
                | "account_inactive" => TokenCheck::Refused(error.to_string()),
                _ => TokenCheck::Unconfirmed(error.to_string()),
            }
        }
        _ => TokenCheck::Unconfirmed("unexpected answer from auth.test".to_string()),
    }
}

/// What `bots.info` says about the app of a bot token.
pub enum AppCheck {
    Named(String),
    /// Slack answered without naming it: the token is not a bot's, or lacks `users:read`.
    NotNamed(String),
    /// Slack could not be asked: try again later.
    Unreachable(String),
}

/// The app of the bot `bot_id`, from `bots.info`, which Slack answers only to a token with the
/// `users:read` scope.
pub async fn token_app(token: &str, bot_id: Option<&str>) -> AppCheck {
    let Some(bot_id) = bot_id else {
        return AppCheck::NotNamed("the token is not a bot token".to_string());
    };
    let call = async {
        HTTP_CLIENT
            .post(slack_api_url("bots.info"))
            .bearer_auth(token)
            .form(&[("bot", bot_id)])
            .send()
            .await?
            .json::<serde_json::Value>()
            .await
    };
    let body = match tokio::time::timeout(Duration::from_secs(5), call).await {
        Ok(Ok(body)) => body,
        Ok(Err(e)) => return AppCheck::Unreachable(e.to_string()),
        Err(_) => return AppCheck::Unreachable("Slack did not answer in time".to_string()),
    };
    if body["ok"].as_bool() == Some(true) {
        return match body["bot"]["app_id"].as_str() {
            Some(app) if !app.is_empty() && body["bot"]["id"].as_str() == Some(bot_id) => {
                AppCheck::Named(app.to_string())
            }
            _ => AppCheck::NotNamed("bots.info named no app".to_string()),
        };
    }
    match body["error"].as_str().unwrap_or("unknown_error") {
        e @ ("ratelimited"
        | "internal_error"
        | "fatal_error"
        | "service_unavailable"
        | "request_timeout") => AppCheck::Unreachable(e.to_string()),
        e => AppCheck::NotNamed(e.to_string()),
    }
}

/// The app of a bot token, from the message Slack returns when the token schedules one in
/// `channel` of `team_id`. It needs only `chat:write`, which every connection has, and nothing is
/// posted: the message is deleted at once, and set far enough ahead that a failed deletion leaves
/// time to delete it by hand. Slack refuses it where the bot cannot post (a private channel it is
/// not in, a direct message).
pub async fn scheduled_message_app(token: &str, team_id: &str, channel: &str) -> AppCheck {
    let post_at = chrono::Utc::now().timestamp() + 100 * 24 * 3600;
    let call = |method: &'static str, body: serde_json::Value| async move {
        let call = async {
            HTTP_CLIENT
                .post(slack_api_url(method))
                .bearer_auth(token)
                .json(&body)
                .send()
                .await?
                .json::<serde_json::Value>()
                .await
        };
        match tokio::time::timeout(Duration::from_secs(5), call).await {
            Ok(Ok(body)) => Ok(body),
            Ok(Err(e)) => Err(e.to_string()),
            Err(_) => Err("Slack did not answer in time".to_string()),
        }
    };
    let text = "Windmill checked which Slack app this workspace is connected with. This scheduled \
                message should have been deleted right away: you can delete it.";
    let body = match call(
        "chat.scheduleMessage",
        serde_json::json!({ "channel": channel, "text": text, "post_at": post_at }),
    )
    .await
    {
        Ok(body) => body,
        Err(e) => return AppCheck::Unreachable(e),
    };
    if body["ok"].as_bool() != Some(true) {
        return match body["error"].as_str().unwrap_or("unknown_error") {
            e @ ("ratelimited" | "internal_error" | "fatal_error" | "service_unavailable"
            | "request_timeout") => AppCheck::Unreachable(e.to_string()),
            e => AppCheck::NotNamed(e.to_string()),
        };
    }
    if let (Some(id), Some(channel)) = (
        body["scheduled_message_id"].as_str(),
        body["channel"].as_str(),
    ) {
        let deleted = call(
            "chat.deleteScheduledMessage",
            serde_json::json!({ "channel": channel, "scheduled_message_id": id }),
        )
        .await;
        if !deleted.is_ok_and(|d| d["ok"].as_bool() == Some(true)) {
            tracing::warn!(
                channel,
                scheduled_message_id = id,
                "could not delete the Slack message scheduled to confirm a connection's app"
            );
        }
    }
    let message = &body["message"];
    let app = message["app_id"]
        .as_str()
        .or(message["bot_profile"]["app_id"].as_str())
        .filter(|a| !a.is_empty());
    match (app, message["team"].as_str()) {
        (Some(app), Some(team)) if team == team_id => AppCheck::Named(app.to_string()),
        _ => AppCheck::NotNamed("the scheduled message named no app of the team".to_string()),
    }
}

/// The token's team and, when Slack names it, its app, refusing a token Slack does not report as
/// issued in `team_id`.
pub async fn token_owner_for_team(token: &str, team_id: &str) -> Result<(String, Option<String>)> {
    match check_bot_token(token).await {
        TokenCheck::Owner { team_id: owner, bot_id, .. } if owner == team_id => {
            match token_app(token, bot_id.as_deref()).await {
                AppCheck::Named(app) => Ok((owner, Some(app))),
                AppCheck::NotNamed(_) => Ok((owner, None)),
                AppCheck::Unreachable(e) => Err(Error::BadRequest(format!(
                    "Slack could not be asked which app the bot token belongs to ({e}). Try \
                     again in a moment."
                ))),
            }
        }
        TokenCheck::Owner { team_id: owner, .. } => Err(Error::BadRequest(format!(
            "The bot token was issued in Slack team {owner}, not {team_id}. \
             Use the bot token of the app installed in team {team_id}."
        ))),
        TokenCheck::Refused(e) => Err(Error::BadRequest(format!(
            "Slack did not accept the bot token ({e}). Use the app's Bot User OAuth Token (xoxb-…)."
        ))),
        TokenCheck::Unconfirmed(e) => Err(Error::BadRequest(format!(
            "Slack could not confirm the bot token ({e}). Try again in a moment, and check that \
             it is the app's Bot User OAuth Token (xoxb-…)."
        ))),
    }
}

/// The kind and app a new connection of `w_id` is recorded with, `app_id` being what Slack named
/// for its token. Made while the workspace has its own Slack app, it is an `own` connection, which
/// may stay without an app when the workspace has that app's signing secret: only requests signed
/// with it reach it. Otherwise it is an `instance` connection, which needs its app.
pub async fn connection_for(
    db: &DB,
    w_id: &str,
    app_id: Option<String>,
) -> Result<(&'static str, Option<String>)> {
    let own = sqlx::query!(
        "SELECT slack_oauth_client_id IS NOT NULL AS \"own_app!\",
                slack_signing_secret IS NOT NULL AS \"own_secret!\"
         FROM workspace_settings WHERE workspace_id = $1",
        w_id
    )
    .fetch_optional(db)
    .await?;
    let (own_app, own_secret) = own.map_or((false, false), |o| (o.own_app, o.own_secret));
    match (own_app, app_id) {
        (true, app_id) if app_id.is_some() || own_secret => Ok((KIND_OWN, app_id)),
        (false, Some(app_id)) => Ok((KIND_INSTANCE, Some(app_id))),
        _ => Err(Error::BadRequest(
            "Slack tells which app a bot token belongs to only when the token has the users:read \
             scope. Add the users:read bot token scope to the app (api.slack.com/apps > OAuth & \
             Permissions), reinstall it to the team and connect with its new Bot User OAuth \
             Token. Or first set this workspace's own Slack app, with its signing secret, in the \
             workspace Slack settings."
                .to_string(),
        )),
    }
}

/// Whether another workspace already holds the command script of the Slack app `w_id` is
/// connected through: one per app in a team, as each app has its own command. A slot is held only
/// against connections proven for the same app: an `instance` one against those Slack named the
/// same app for; an `own` one against those of the same client id, or of the same app when Slack
/// named one. A connection not confirmed yet, within its time to be, holds one against the others
/// not confirmed yet and is held off by an `instance` one, as its app is not known.
pub async fn command_script_taken(conn: &mut sqlx::PgConnection, w_id: &str) -> Result<bool> {
    Ok(sqlx::query_scalar!(
        "SELECT EXISTS (SELECT 1
         FROM workspace_settings o, workspace_settings me
         WHERE me.workspace_id = $1
             AND o.workspace_id <> $1
             AND o.slack_command_script IS NOT NULL
             AND o.slack_team_id = me.slack_team_id
             AND CASE o.slack_connection_kind
                 WHEN 'unconfirmed' THEN o.slack_confirm_by > now()
                     AND COALESCE(me.slack_connection_kind, 'unconfirmed') = 'unconfirmed'
                 WHEN 'own' THEN (me.slack_connection_kind = 'own'
                         AND o.slack_oauth_client_id = me.slack_oauth_client_id)
                     OR o.slack_app_id = me.slack_app_id
                 WHEN 'instance' THEN o.slack_app_id = me.slack_app_id
                     OR COALESCE(me.slack_connection_kind, 'unconfirmed') = 'unconfirmed'
                 ELSE false END)",
        w_id
    )
    .fetch_one(&mut *conn)
    .await?
    .unwrap_or(false))
}

/// Removes the Slack connection `w_id` made with its own Slack app, when it has one: its team, its
/// command script, its agents' channels and its bot token. Called when that app's settings are
/// removed or replaced, as no other app's secret may then verify requests for it. It checks no
/// rights: its callers change the workspace's Slack settings, which only its admins may. Returns
/// whether there was one.
pub async fn remove_own_app_connection(conn: &mut sqlx::PgConnection, w_id: &str) -> Result<bool> {
    let removed = sqlx::query!(
        "UPDATE workspace_settings
         SET slack_team_id = NULL, slack_name = NULL, slack_app_id = NULL,
             slack_connection_kind = NULL, slack_command_script = NULL,
             slack_connection_notice = 'The Slack connection made with this workspace''s own \
                 Slack app was removed with that app''s settings. Connect Slack again, then \
                 choose the command script again.'
         WHERE workspace_id = $1 AND slack_connection_kind = 'own'",
        w_id
    )
    .execute(&mut *conn)
    .await?
    .rows_affected()
        > 0;
    if removed {
        delete_agent_routes(conn, w_id).await?;
        sqlx::query!(
            "DELETE FROM resource WHERE workspace_id = $1 AND path = $2",
            w_id,
            WORKSPACE_SLACK_BOT_TOKEN_PATH
        )
        .execute(&mut *conn)
        .await?;
        sqlx::query!(
            "DELETE FROM variable WHERE workspace_id = $1 AND path = $2",
            w_id,
            WORKSPACE_SLACK_BOT_TOKEN_PATH
        )
        .execute(&mut *conn)
        .await?;
    }
    Ok(removed)
}

async fn delete_agent_routes(conn: &mut sqlx::PgConnection, w_id: &str) -> Result<()> {
    sqlx::query!(
        "DELETE FROM slack_agent_channel WHERE workspace_id = $1",
        w_id
    )
    .execute(&mut *conn)
    .await?;
    sqlx::query!(
        "DELETE FROM slack_thread_agent WHERE workspace_id = $1",
        w_id
    )
    .execute(&mut *conn)
    .await?;
    Ok(())
}

/// An app's bot user in a team, as Slack listed it in the `authorizations` of an event it signed.
#[derive(Clone, Debug, PartialEq)]
pub struct AppBot {
    pub app_id: String,
    pub bot_user_id: String,
}

/// Confirms an `unconfirmed` connection of `w_id` once Slack shows which app its bot token belongs
/// to: it then becomes a connection of that app, of the kind whose secret already verifies it
/// (see [`set_confirmed`]). Slack shows it through `bots.info` to a token with `users:read`,
/// through the token's bot user being `seen`'s, or that of the token of a connection in the team
/// whose app is known, or in a message the token schedules in `channel`, where a request of the
/// team came from (see [`scheduled_message_app`]). The connection is removed, and the workspace's admins told to reconnect,
/// when its bot token is missing, refused or of another team, or once `slack_confirm_by` has
/// passed without confirmation. A connection a server predating kinds wrote is classified first
/// (see [`classify_unkinded`]).
pub async fn confirm_connection(
    db: &DB,
    w_id: &str,
    seen: Option<&AppBot>,
    channel: Option<&str>,
) -> Result<()> {
    let Some(row) = sqlx::query!(
        "SELECT slack_team_id AS \"team_id!\", slack_name, slack_connection_kind AS kind,
                COALESCE(slack_confirm_by <= now(), false) AS \"expired!\"
         FROM workspace_settings
         WHERE workspace_id = $1 AND slack_team_id IS NOT NULL
             AND (slack_connection_kind IS NULL OR slack_connection_kind = 'unconfirmed')",
        w_id
    )
    .fetch_optional(db)
    .await?
    else {
        return Ok(());
    };
    let team_id = row.team_id;
    let name = row.slack_name.unwrap_or_else(|| team_id.clone());
    if row.kind.is_none() && classify_unkinded(db, w_id, &team_id).await? {
        return Ok(());
    }
    let Some(token) = bot_token_of(db, w_id).await? else {
        return drop_unconfirmed(db, w_id, &team_id, &name, "it has no bot token").await;
    };
    let reason = match check_bot_token(&token).await {
        TokenCheck::Owner { team_id: owner, bot_id, bot_user_id, .. } if owner == team_id => {
            let app_id = match token_app(&token, bot_id.as_deref()).await {
                AppCheck::Named(app_id) => Some(app_id),
                AppCheck::Unreachable(_) => None,
                AppCheck::NotNamed(_) => {
                    let by_user = match bot_user_id {
                        Some(user) => app_of_bot_user(db, w_id, &team_id, &user, seen).await?,
                        None => None,
                    };
                    match (by_user, channel) {
                        (Some(app_id), _) => Some(app_id),
                        (None, Some(channel)) => {
                            match scheduled_message_app(&token, &team_id, channel).await {
                                AppCheck::Named(app_id) => Some(app_id),
                                AppCheck::NotNamed(e) => {
                                    note_check_refused(db, w_id, &e).await?;
                                    None
                                }
                                AppCheck::Unreachable(_) => None,
                            }
                        }
                        (None, None) => None,
                    }
                }
            };
            if let Some(app_id) = app_id {
                return set_confirmed(db, w_id, &team_id, &app_id).await;
            }
            None
        }
        TokenCheck::Owner { team_id: owner, .. } => {
            Some(format!("its bot token belongs to Slack team {owner}"))
        }
        TokenCheck::Refused(e) => Some(format!("Slack no longer accepts its bot token ({e})")),
        TokenCheck::Unconfirmed(_) => None,
    };
    match reason {
        Some(reason) => drop_unconfirmed(db, w_id, &team_id, &name, &reason).await,
        None if row.expired => {
            let reason = "Windmill could not confirm in time which Slack app it was made with";
            drop_unconfirmed(db, w_id, &team_id, &name, reason).await
        }
        None => Ok(()),
    }
}

/// Tells the workspace's admins why the check a `/windmill` command started did not confirm its
/// connection, with Slack's answer, and what confirms it.
async fn note_check_refused(db: &DB, w_id: &str, slack_error: &str) -> Result<()> {
    sqlx::query!(
        "UPDATE workspace_settings
         SET slack_connection_notice = 'Windmill has not yet confirmed which Slack app this '
             || 'workspace''s Slack connection was made with. Its last check, from a /windmill '
             || 'command, was refused by Slack (' || $2 || '), usually because the bot cannot post '
             || 'in the channel the command was run in. Running /windmill once in a channel the bot '
             || 'can post in, '
             || 'such as a public channel it is a member of, confirms it. Unless it is confirmed, '
             || 'the connection stops receiving commands and messages on '
             || to_char(slack_confirm_by, 'YYYY-MM-DD') || '. Reconnect Slack before then to keep it.'
         WHERE workspace_id = $1 AND slack_connection_kind = 'unconfirmed'
             AND slack_confirm_by IS NOT NULL",
        w_id,
        slack_error
    )
    .execute(db)
    .await?;
    Ok(())
}

/// Records the kind of a connection a server predating kinds wrote after the migration, from
/// what that server recorded: `own` in a workspace with its own Slack app, `instance` when it
/// recorded the app Slack named at connect, which it always did for one made through the
/// instance's app. Returns whether it was recorded; otherwise it is left `unconfirmed`, with the
/// usual time to be confirmed.
async fn classify_unkinded(db: &DB, w_id: &str, team_id: &str) -> Result<bool> {
    let kind = sqlx::query_scalar!(
        "UPDATE workspace_settings
         SET slack_connection_kind = CASE WHEN slack_oauth_client_id IS NOT NULL THEN 'own'
                 WHEN slack_app_id IS NOT NULL THEN 'instance' ELSE 'unconfirmed' END,
             slack_confirm_by = CASE WHEN slack_oauth_client_id IS NULL AND slack_app_id IS NULL
                 THEN now() + interval '30 days' END
         WHERE workspace_id = $1 AND slack_team_id = $2 AND slack_connection_kind IS NULL
         RETURNING slack_connection_kind AS \"kind!\"",
        w_id,
        team_id
    )
    .fetch_optional(db)
    .await?;
    Ok(kind.is_some_and(|k| k != "unconfirmed"))
}

async fn bot_token_of(db: &DB, w_id: &str) -> Result<Option<String>> {
    match get_secret_value_as_admin(db, w_id, WORKSPACE_SLACK_BOT_TOKEN_PATH).await {
        Ok(token) => Ok(Some(token)),
        Err(Error::NotFound(_)) => Ok(None),
        Err(e) => Err(e),
    }
}

/// The app whose bot in `team_id` is `bot_user`: `seen`'s, or that of a connection of another
/// workspace in the team whose app Slack named, when its own token has that bot user.
async fn app_of_bot_user(
    db: &DB,
    w_id: &str,
    team_id: &str,
    bot_user: &str,
    seen: Option<&AppBot>,
) -> Result<Option<String>> {
    if let Some(seen) = seen.filter(|s| s.bot_user_id == bot_user) {
        return Ok(Some(seen.app_id.clone()));
    }
    let known = sqlx::query!(
        "SELECT DISTINCT ON (slack_app_id) workspace_id, slack_app_id AS \"app_id!\"
         FROM workspace_settings
         WHERE slack_team_id = $1 AND workspace_id <> $2 AND slack_app_id IS NOT NULL
             AND slack_connection_kind IN ('instance', 'own')
         ORDER BY slack_app_id, workspace_id
         LIMIT 20",
        team_id,
        w_id
    )
    .fetch_all(db)
    .await?;
    for k in known {
        let Some(token) = bot_token_of(db, &k.workspace_id).await? else {
            continue;
        };
        if let TokenCheck::Owner { team_id: owner, bot_user_id: Some(user), .. } =
            check_bot_token(&token).await
        {
            if owner == team_id && user == bot_user {
                return Ok(Some(k.app_id));
            }
        }
    }
    Ok(None)
}

/// Records the app of an unconfirmed connection, keeping the secret that verifies its requests:
/// in a workspace with its own Slack app, that app's secret (or `SLACK_SIGNING_SECRET`), so it is
/// an `own` connection; otherwise the instance's, so an `instance` one. The notice asking to
/// reconnect before the deadline goes with it. Its command script goes too when another workspace
/// already holds that app's, as each app has one command.
async fn set_confirmed(db: &DB, w_id: &str, team_id: &str, app_id: &str) -> Result<()> {
    let mut tx = db.begin().await?;
    // One confirmation of the team at a time, so two cannot each keep their command script.
    sqlx::query!(
        "SELECT workspace_id FROM workspace_settings WHERE slack_team_id = $1
         ORDER BY workspace_id FOR UPDATE",
        team_id
    )
    .fetch_all(&mut *tx)
    .await?;
    let confirmed = sqlx::query!(
        "UPDATE workspace_settings
         SET slack_connection_kind = CASE WHEN slack_oauth_client_id IS NOT NULL THEN 'own'
                 ELSE 'instance' END,
             slack_app_id = $3, slack_confirm_by = NULL, slack_connection_notice = NULL
         WHERE workspace_id = $1 AND slack_team_id = $2 AND slack_connection_kind = 'unconfirmed'",
        w_id,
        team_id,
        app_id
    )
    .execute(&mut *tx)
    .await?
    .rows_affected()
        > 0;
    if confirmed && command_script_taken(&mut tx, w_id).await? {
        sqlx::query!(
            "UPDATE workspace_settings
             SET slack_command_script = NULL, slack_connection_notice = $2
             WHERE workspace_id = $1 AND slack_command_script IS NOT NULL",
            w_id,
            "The /windmill command script of this workspace was cleared: another workspace \
             connected through the same Slack app already has one, and each Slack app has a \
             single /windmill command."
        )
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await?;
    Ok(())
}

async fn drop_unconfirmed(
    db: &DB,
    w_id: &str,
    team_id: &str,
    name: &str,
    reason: &str,
) -> Result<()> {
    let notice = format!(
        "The connection to the Slack workspace '{name}' was removed: {reason}. Reconnect Slack \
         to receive commands and messages from it again, then choose the command script again."
    );
    let mut tx = db.begin().await?;
    let dropped = sqlx::query!(
        "UPDATE workspace_settings
         SET slack_team_id = NULL, slack_name = NULL, slack_app_id = NULL,
             slack_connection_kind = NULL, slack_confirm_by = NULL, slack_command_script = NULL,
             slack_connection_notice = $3
         WHERE workspace_id = $1 AND slack_team_id = $2 AND slack_connection_kind = 'unconfirmed'",
        w_id,
        team_id,
        notice
    )
    .execute(&mut *tx)
    .await?
    .rows_affected()
        > 0;
    if dropped {
        delete_agent_routes(&mut *tx, w_id).await?;
    }
    tx.commit().await?;
    if dropped {
        report_critical_error(notice, db.clone(), Some(w_id), None).await;
    }
    Ok(())
}

/// When each workspace's connection was last sent to [`confirm_connection`] on use.
static CONFIRMING: Mutex<Option<HashMap<String, Instant>>> = Mutex::new(None);
const CONFIRM_RETRY: Duration = Duration::from_secs(5 * 60);

/// Confirms these connections in the background, at most once per [`CONFIRM_RETRY`] each, and
/// once more for each app bot `seen` in that time: a request from their team reached them while
/// unconfirmed.
pub fn confirm_soon(db: &DB, w_ids: Vec<String>, seen: Option<AppBot>, channel: Option<String>) {
    let now = Instant::now();
    let seen_key = format!(
        "{}/{}",
        seen.as_ref().map_or("", |s| s.bot_user_id.as_str()),
        channel.as_deref().unwrap_or("")
    );
    let due: Vec<String> = {
        let mut confirming = CONFIRMING.lock().unwrap();
        let confirming = confirming.get_or_insert_with(HashMap::new);
        confirming.retain(|_, at| now.duration_since(*at) < CONFIRM_RETRY);
        w_ids
            .into_iter()
            .filter(|w| {
                let key = format!("{w}/{seen_key}");
                let due = !confirming.contains_key(&key);
                if due {
                    confirming.insert(key, now);
                }
                due
            })
            .collect()
    };
    for w_id in due {
        let db = db.clone();
        let (seen, channel) = (seen.clone(), channel.clone());
        tokio::spawn(async move {
            if let Err(e) =
                confirm_connection(&db, &w_id, seen.as_ref(), channel.as_deref()).await
            {
                tracing::warn!(workspace_id = %w_id, "could not confirm the Slack connection: {e}");
            }
        });
    }
}

/// Where this process is in its single pass over unconfirmed connections: `None` once done. New
/// connections always record their kind, and those found unconfirmed on use are confirmed then,
/// so one pass per process start covers them.
static UNCONFIRMED_CURSOR: Mutex<Option<String>> = Mutex::new(Some(String::new()));

/// Confirms the next few unconfirmed connections (see [`confirm_connection`]).
pub async fn check_unconfirmed_bindings(db: &DB) {
    let Some(after) = UNCONFIRMED_CURSOR.lock().unwrap().clone() else {
        return;
    };
    let batch = match sqlx::query_scalar!(
        "SELECT workspace_id FROM workspace_settings
         WHERE slack_team_id IS NOT NULL
             AND (slack_connection_kind IS NULL OR slack_connection_kind = 'unconfirmed')
             AND workspace_id > $1
         ORDER BY workspace_id LIMIT 50",
        after
    )
    .fetch_all(db)
    .await
    {
        Ok(batch) => batch,
        Err(e) => {
            tracing::error!("could not list Slack connections to check: {e}");
            return;
        }
    };
    let next = batch.last().cloned();
    for w_id in batch {
        if let Err(e) = confirm_connection(db, &w_id, None, None).await {
            tracing::warn!(workspace_id = %w_id, "could not check the Slack connection: {e}");
        }
    }
    *UNCONFIRMED_CURSOR.lock().unwrap() = next;
}

/// Tells the admins of `w_ids`, once, that a request their Slack team sent through another app
/// reached no workspace: they are connected with a bot token of a different app than the one
/// their team's members use.
pub async fn note_other_app(db: &DB, w_ids: &[String]) -> Result<()> {
    let noted = sqlx::query!(
        "UPDATE workspace_settings SET slack_connection_notice =
             'Slack commands and messages from ''' || COALESCE(slack_name, slack_team_id) ||
             ''' come through another Slack app than the one this workspace is connected with, \
              so they do not reach it. Reconnect Slack to connect through that app.'
         WHERE workspace_id = ANY($1) AND slack_connection_notice IS NULL
         RETURNING workspace_id, slack_connection_notice AS \"notice!\"",
        w_ids
    )
    .fetch_all(db)
    .await?;
    for row in noted {
        report_critical_error(row.notice, db.clone(), Some(&row.workspace_id), None).await;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use axum::{http::HeaderMap, routing::post, Json, Router};
    use serde_json::json;

    static DELETED: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

    /// Answers as Slack does: `auth.test` names the team and bot user but never an app,
    /// `bots.info` names the bot's app only to a token with `users:read`, and a scheduled message
    /// names it where the bot can post. `xoxb-plain` has the bot
    /// user of `xoxb-users-read`, of app A1; `xoxb-unknown` and `xoxb-seen` are other apps' bots.
    async fn start_slack_stand_in() {
        fn token(headers: &HeaderMap) -> String {
            headers["authorization"].to_str().unwrap()["Bearer ".len()..].to_string()
        }
        let app = Router::new()
            .route(
                "/auth.test",
                post(|headers: HeaderMap| async move {
                    let (team, user) = match token(&headers).as_str() {
                        "xoxb-other" => ("T2", "U9"),
                        "xoxb-unknown" => ("T1", "U2"),
                        "xoxb-seen" => ("T1", "U3"),
                        _ => ("T1", "U1"),
                    };
                    Json(json!({
                        "ok": true, "url": "https://t.slack.com/", "team": "Team",
                        "user": "windmill", "team_id": team, "user_id": user, "bot_id": "B1",
                    }))
                }),
            )
            .route(
                "/bots.info",
                post(|headers: HeaderMap| async move {
                    Json(if token(&headers) == "xoxb-users-read" {
                        json!({"ok": true, "bot": {"id": "B1", "app_id": "A1", "user_id": "U1"}})
                    } else {
                        json!({"ok": false, "error": "missing_scope", "needed": "users:read"})
                    })
                }),
            )
            .route(
                "/chat.scheduleMessage",
                post(
                    |headers: HeaderMap, Json(body): Json<serde_json::Value>| async move {
                        Json(match (token(&headers).as_str(), body["channel"].as_str()) {
                            ("xoxb-unknown", Some("CPUBLIC")) => json!({
                                "ok": true, "channel": "CPUBLIC", "scheduled_message_id": "Q1",
                                "message": {"bot_id": "B2", "app_id": "A4", "team": "T1",
                                    "bot_profile": {"app_id": "A4"}},
                            }),
                            _ => json!({"ok": false, "error": "not_in_channel"}),
                        })
                    },
                ),
            )
            .route(
                "/chat.deleteScheduledMessage",
                post(|Json(body): Json<serde_json::Value>| async move {
                    if body["scheduled_message_id"] == "Q1" {
                        DELETED.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                    }
                    Json(json!({"ok": true}))
                }),
            );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        std::env::set_var(
            "SLACK_API_BASE_URL",
            format!("http://{}", listener.local_addr().unwrap()),
        );
        tokio::spawn(async move { axum::serve(listener, app).await });
    }

    type Row = (String, Option<String>, Option<String>, Option<String>);

    async fn rows(db: &sqlx::Pool<sqlx::Postgres>) -> anyhow::Result<Vec<Row>> {
        Ok(sqlx::query_as(
            "SELECT workspace_id, slack_team_id, slack_app_id, slack_connection_kind
             FROM workspace_settings ORDER BY workspace_id",
        )
        .fetch_all(db)
        .await?)
    }

    fn row(w: &str, team: Option<&str>, app: Option<&str>, kind: Option<&str>) -> Row {
        let s = |v: Option<&str>| v.map(str::to_string);
        (w.to_string(), s(team), s(app), s(kind))
    }

    #[sqlx::test(migrations = "../migrations")]
    async fn slack_connection_kind_and_app_come_from_slack(
        db: sqlx::Pool<sqlx::Postgres>,
    ) -> anyhow::Result<()> {
        start_slack_stand_in().await;

        assert_eq!(
            super::token_owner_for_team("xoxb-users-read", "T1").await?,
            ("T1".to_string(), Some("A1".to_string()))
        );
        assert_eq!(
            super::token_owner_for_team("xoxb-plain", "T1").await?,
            ("T1".to_string(), None)
        );
        assert!(super::token_owner_for_team("xoxb-other", "T1")
            .await
            .is_err());

        sqlx::raw_sql(
            "DELETE FROM workspace_settings;
             INSERT INTO workspace (id, name, owner) VALUES ('w-plain', 'w-plain', 'o'),
                 ('w-own', 'w-own', 'o'), ('w-known', 'w-known', 'o'), ('w-old', 'w-old', 'o'),
                 ('w-old-unknown', 'w-old-unknown', 'o'), ('w-old-seen', 'w-old-seen', 'o'),
                 ('w-old-own', 'w-old-own', 'o'), ('w-old-team', 'w-old-team', 'o'),
                 ('w-old-no-token', 'w-old-no-token', 'o'), ('w-old-own-app', 'w-old-own-app', 'o'),
                 ('w-old-late', 'w-old-late', 'o'), ('w-unkinded', 'w-unkinded', 'o'),
                 ('w-old-cmd', 'w-old-cmd', 'o');
             INSERT INTO workspace_settings (workspace_id, slack_oauth_client_id,
                 slack_signing_secret, slack_team_id, slack_app_id, slack_connection_kind)
             VALUES ('w-plain', NULL, NULL, NULL, NULL, NULL),
                 ('w-own', 'client', 'secret', 'T1', NULL, 'own'),
                 ('w-known', NULL, NULL, 'T1', 'A1', 'instance'),
                 ('w-old', NULL, NULL, 'T1', NULL, 'unconfirmed'),
                 ('w-old-unknown', 'client', NULL, 'T1', NULL, 'unconfirmed'),
                 ('w-old-seen', NULL, NULL, 'T1', NULL, 'unconfirmed'),
                 ('w-old-own', 'client', 'secret', 'T1', NULL, NULL),
                 ('w-old-team', NULL, NULL, 'T1', NULL, 'unconfirmed'),
                 ('w-old-no-token', NULL, NULL, 'T1', NULL, 'unconfirmed'),
                 ('w-old-own-app', 'client', NULL, 'T1', NULL, 'unconfirmed'),
                 ('w-old-late', NULL, NULL, 'T1', NULL, 'unconfirmed'),
                 ('w-unkinded', NULL, NULL, 'T1', 'A2', NULL),
                 ('w-old-cmd', NULL, NULL, 'T1', NULL, 'unconfirmed');
             UPDATE workspace_settings SET slack_confirm_by = now() + interval '1 day'
             WHERE slack_connection_kind = 'unconfirmed';
             UPDATE workspace_settings SET slack_confirm_by = now() - interval '1 day'
             WHERE workspace_id = 'w-old-late';
             UPDATE workspace_settings SET slack_command_script = 'f/cmd'
             WHERE workspace_id IN ('w-old', 'w-own', 'w-known');
             INSERT INTO variable (workspace_id, path, value, is_secret, description)
             VALUES ('w-known', 'f/slack_bot/bot_token', 'xoxb-users-read', false, ''),
                 ('w-old', 'f/slack_bot/bot_token', 'xoxb-plain', false, ''),
                 ('w-old-unknown', 'f/slack_bot/bot_token', 'xoxb-unknown', false, ''),
                 ('w-old-seen', 'f/slack_bot/bot_token', 'xoxb-seen', false, ''),
                 ('w-old-team', 'f/slack_bot/bot_token', 'xoxb-other', false, ''),
                 ('w-old-own-app', 'f/slack_bot/bot_token', 'xoxb-plain', false, ''),
                 ('w-old-late', 'f/slack_bot/bot_token', 'xoxb-unknown', false, ''),
                 ('w-old-cmd', 'f/slack_bot/bot_token', 'xoxb-unknown', false, ''),
                 ('w-own', 'f/slack_bot/bot_token', 'xoxb-plain', false, '')",
        )
        .execute(&db)
        .await?;

        assert_eq!(
            super::connection_for(&db, "w-plain", Some("A1".into())).await?,
            ("instance", Some("A1".into()))
        );
        assert!(super::connection_for(&db, "w-plain", None).await.is_err());
        assert_eq!(
            super::connection_for(&db, "w-own", None).await?,
            ("own", None)
        );

        let mut conn = db.acquire().await?;
        // Before confirmation, w-old's command script holds the slot of the other unconfirmed
        // connections only, and w-own's, of an app Slack has not named, none of another app.
        assert!(!super::command_script_taken(&mut conn, "w-known").await?);
        assert!(super::command_script_taken(&mut conn, "w-old-no-token").await?);
        super::check_unconfirmed_bindings(&db).await;
        let seen = super::AppBot { app_id: "A3".into(), bot_user_id: "U3".into() };
        super::confirm_connection(&db, "w-old-seen", Some(&seen), None).await?;
        super::confirm_connection(&db, "w-old-unknown", Some(&seen), None).await?;
        // A message its token schedules where its bot can post names its app; a channel where it
        // cannot leaves it as it is, telling why.
        super::confirm_connection(&db, "w-old-cmd", None, Some("CPRIVATE")).await?;
        let notice: Option<String> = sqlx::query_scalar(
            "SELECT slack_connection_notice FROM workspace_settings WHERE workspace_id = 'w-old-cmd'",
        )
        .fetch_one(&db)
        .await?;
        assert!(notice.is_some_and(|n| n.contains("(not_in_channel)")));
        super::confirm_connection(&db, "w-old-cmd", None, Some("CPUBLIC")).await?;
        assert_eq!(DELETED.load(std::sync::atomic::Ordering::SeqCst), 1);
        assert_eq!(
            rows(&db).await?,
            vec![
                row("w-known", Some("T1"), Some("A1"), Some("instance")),
                // The bot user of w-known's token, without users:read.
                row("w-old", Some("T1"), Some("A1"), Some("instance")),
                row("w-old-cmd", Some("T1"), Some("A4"), Some("instance")),
                row("w-old-late", None, None, None),
                row("w-old-no-token", None, None, None),
                row("w-old-own", Some("T1"), None, Some("own")),
                // Its own app's secret, or SLACK_SIGNING_SECRET, still verifies it.
                row("w-old-own-app", Some("T1"), Some("A1"), Some("own")),
                row("w-old-seen", Some("T1"), Some("A3"), Some("instance")),
                row("w-old-team", None, None, None),
                // Not confirmed yet, within its time to be.
                row("w-old-unknown", Some("T1"), None, Some("unconfirmed")),
                row("w-own", Some("T1"), None, Some("own")),
                row("w-plain", None, None, None),
                row("w-unkinded", Some("T1"), Some("A2"), Some("instance")),
            ]
        );
        let told: Vec<String> = sqlx::query_scalar(
            "SELECT workspace_id FROM workspace_settings
             WHERE slack_connection_notice LIKE '%Reconnect Slack%' ORDER BY workspace_id",
        )
        .fetch_all(&db)
        .await?;
        assert_eq!(told, vec!["w-old-late", "w-old-no-token", "w-old-team"]);
        // One app's command: w-old's app is w-known's, which keeps the command script it held.
        let w_old: (Option<String>, Option<String>) = sqlx::query_as(
            "SELECT slack_command_script, slack_connection_notice FROM workspace_settings
             WHERE workspace_id = 'w-old'",
        )
        .fetch_one(&db)
        .await?;
        assert_eq!(w_old.0, None);
        assert!(w_old.1.is_some_and(|n| n.contains("command script")));
        assert!(super::command_script_taken(&mut conn, "w-old").await?);
        assert!(!super::command_script_taken(&mut conn, "w-known").await?);
        assert!(!super::command_script_taken(&mut conn, "w-old-seen").await?);

        assert!(super::remove_own_app_connection(&mut conn, "w-own").await?);
        assert!(!super::remove_own_app_connection(&mut conn, "w-old-unknown").await?);
        let (team, token): (Option<String>, i64) = sqlx::query_as(
            "SELECT slack_team_id, (SELECT count(*) FROM variable WHERE workspace_id = 'w-own')
             FROM workspace_settings WHERE workspace_id = 'w-own'",
        )
        .fetch_one(&db)
        .await?;
        assert_eq!((team, token), (None, 0));
        Ok(())
    }
}
