//! Which Slack team and app a workspace's Slack connection belongs to, and which signing secret
//! verifies the requests that reach it.
//!
//! A connection records the `team_id` Slack answered for its bot token, the app Slack named for
//! it (from the OAuth exchange, or `bots.info` for a pasted token), and its kind:
//! - `instance`: made with the instance's Slack app. Reached by requests the instance's secret
//!   verifies, and only from the app Slack named for its own token.
//! - `own`: made while the workspace had its own Slack app. Reached only by requests its own
//!   signing secret verifies; removed with that app's settings.
//! - `unconfirmed`: connected before kinds were recorded. Reached by nothing until Slack names the
//!   app of its bot token, then `instance` (or `own` when the workspace has its own app).
//!
//! The app of a connection is never taken from a request.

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
/// connected through: one per app in a team, as each app has its own command. The same app may be
/// both the instance's and a workspace's own, so apps Slack named compare across kinds; an `own`
/// connection without one may be any app, so it shares a slot with every `instance` connection of
/// the team, and with an `own` one of the same client id. An `unconfirmed` connection neither
/// holds nor is refused a slot.
pub async fn command_script_taken(conn: &mut sqlx::PgConnection, w_id: &str) -> Result<bool> {
    Ok(sqlx::query_scalar!(
        "SELECT EXISTS (SELECT 1
         FROM workspace_settings o, workspace_settings me
         WHERE me.workspace_id = $1
             AND o.workspace_id <> $1
             AND o.slack_command_script IS NOT NULL
             AND o.slack_team_id = me.slack_team_id
             AND o.slack_connection_kind IN ('instance', 'own')
             AND me.slack_connection_kind IN ('instance', 'own')
             AND (o.slack_app_id = me.slack_app_id
                 OR (o.slack_connection_kind = 'own' AND me.slack_connection_kind = 'own'
                     AND o.slack_oauth_client_id = me.slack_oauth_client_id)
                 OR (o.slack_connection_kind <> me.slack_connection_kind
                     AND (o.slack_app_id IS NULL OR me.slack_app_id IS NULL))))",
        w_id
    )
    .fetch_one(&mut *conn)
    .await?
    .unwrap_or(false))
}

/// Removes the Slack connection `w_id` made with its own Slack app, when it has one: its team, its
/// command script, its agents' channels and its bot token. Called when that app's settings are
/// removed or replaced, as no other app's secret may then verify requests for it. An
/// `unconfirmed` connection goes too while the workspace has its own app, as confirming it would
/// make it an `own` one. Run it before changing those settings. It checks no rights: callers
/// change the workspace's Slack settings, which only its admins may. Returns whether there was one.
pub async fn remove_own_app_connection(conn: &mut sqlx::PgConnection, w_id: &str) -> Result<bool> {
    let removed = sqlx::query!(
        "UPDATE workspace_settings
         SET slack_team_id = NULL, slack_name = NULL, slack_app_id = NULL,
             slack_connection_kind = NULL, slack_command_script = NULL,
             slack_connection_notice = 'The Slack connection made with this workspace''s own \
                 Slack app was removed with that app''s settings. Connect Slack again, then \
                 choose the command script again.'
         WHERE workspace_id = $1 AND slack_team_id IS NOT NULL
             AND (slack_connection_kind = 'own'
                 OR ((slack_connection_kind IS NULL OR slack_connection_kind = 'unconfirmed')
                     AND slack_oauth_client_id IS NOT NULL))",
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

/// Confirms an `unconfirmed` connection of `w_id` (or one a server predating kinds wrote) by asking
/// Slack which app its bot token belongs to, then recording it as `connection_for` records a new
/// one: `own` when the workspace has its own Slack app (without asking Slack when it also has that
/// app's signing secret), otherwise `instance` with the app Slack named. When Slack
/// cannot name it (no token, a refused token, a token of another team or without `users:read`),
/// the connection is removed and the workspace's admins are told to reconnect. When Slack cannot
/// be reached, it stays as it is, for a later try.
pub async fn confirm_connection(db: &DB, w_id: &str) -> Result<()> {
    let Some(row) = sqlx::query!(
        "SELECT slack_team_id AS \"team_id!\", slack_name,
                slack_oauth_client_id IS NOT NULL AS \"own_app!\",
                slack_oauth_client_id IS NOT NULL AND slack_signing_secret IS NOT NULL
                    AS \"own_secret!\"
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
    if row.own_secret {
        set_confirmed(db, w_id, &team_id, KIND_OWN, None).await?;
        return Ok(());
    }
    let token = match get_secret_value_as_admin(db, w_id, WORKSPACE_SLACK_BOT_TOKEN_PATH).await {
        Ok(token) => token,
        Err(Error::NotFound(_)) => {
            return drop_unconfirmed(db, w_id, &team_id, &name, "it has no bot token").await;
        }
        Err(e) => return Err(e),
    };
    let reason = match check_bot_token(&token).await {
        TokenCheck::Owner { team_id: owner, bot_id, .. } if owner == team_id => {
            match token_app(&token, bot_id.as_deref()).await {
                AppCheck::Named(app_id) => {
                    let kind = if row.own_app { KIND_OWN } else { KIND_INSTANCE };
                    set_confirmed(db, w_id, &team_id, kind, Some(&app_id)).await?;
                    return Ok(());
                }
                AppCheck::NotNamed(_) => {
                    "Slack names the app of its bot token only when the token has the users:read \
                     scope"
                        .to_string()
                }
                AppCheck::Unreachable(_) => return Ok(()),
            }
        }
        TokenCheck::Owner { team_id: owner, .. } => {
            format!("its bot token belongs to Slack team {owner}")
        }
        TokenCheck::Refused(e) => format!("Slack no longer accepts its bot token ({e})"),
        TokenCheck::Unconfirmed(_) => return Ok(()),
    };
    drop_unconfirmed(db, w_id, &team_id, &name, &reason).await
}

async fn set_confirmed(
    db: &DB,
    w_id: &str,
    team_id: &str,
    kind: &str,
    app_id: Option<&str>,
) -> Result<()> {
    sqlx::query!(
        "UPDATE workspace_settings
         SET slack_connection_kind = $3, slack_app_id = COALESCE($4, slack_app_id)
         WHERE workspace_id = $1 AND slack_team_id = $2
             AND (slack_connection_kind IS NULL OR slack_connection_kind = 'unconfirmed')",
        w_id,
        team_id,
        kind,
        app_id
    )
    .execute(db)
    .await?;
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
        "The connection to the Slack workspace '{name}' was removed: Slack could not confirm \
         which Slack app it was made with, as {reason}. Reconnect Slack to receive commands and \
         messages from it again, then choose the command script again."
    );
    let mut tx = db.begin().await?;
    let dropped = sqlx::query!(
        "UPDATE workspace_settings
         SET slack_team_id = NULL, slack_name = NULL, slack_app_id = NULL,
             slack_connection_kind = NULL, slack_command_script = NULL,
             slack_connection_notice = $3
         WHERE workspace_id = $1 AND slack_team_id = $2
             AND (slack_connection_kind IS NULL OR slack_connection_kind = 'unconfirmed')",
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

/// Confirms these connections in the background, each at most once per [`CONFIRM_RETRY`]: a
/// request from their team reached them while unconfirmed.
pub fn confirm_soon(db: &DB, w_ids: Vec<String>) {
    let now = Instant::now();
    let due: Vec<String> = {
        let mut confirming = CONFIRMING.lock().unwrap();
        let confirming = confirming.get_or_insert_with(HashMap::new);
        confirming.retain(|_, at| now.duration_since(*at) < CONFIRM_RETRY);
        w_ids
            .into_iter()
            .filter(|w| {
                let due = !confirming.contains_key(w);
                if due {
                    confirming.insert(w.clone(), now);
                }
                due
            })
            .collect()
    };
    for w_id in due {
        let db = db.clone();
        tokio::spawn(async move {
            if let Err(e) = confirm_connection(&db, &w_id).await {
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
        if let Err(e) = confirm_connection(db, &w_id).await {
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

    /// Answers as Slack does: `auth.test` names the team and bot but never an app, and
    /// `bots.info` names the bot's app only to a token with `users:read`.
    async fn start_slack_stand_in() {
        fn token(headers: &HeaderMap) -> String {
            headers["authorization"].to_str().unwrap()["Bearer ".len()..].to_string()
        }
        let app = Router::new()
            .route(
                "/auth.test",
                post(|headers: HeaderMap| async move {
                    let team = if token(&headers) == "xoxb-other" {
                        "T2"
                    } else {
                        "T1"
                    };
                    Json(json!({
                        "ok": true, "url": "https://t.slack.com/", "team": "Team",
                        "user": "windmill", "team_id": team, "user_id": "U1", "bot_id": "B1",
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
                 ('w-own', 'w-own', 'o'), ('w-old', 'w-old', 'o'),
                 ('w-old-plain', 'w-old-plain', 'o'), ('w-old-own', 'w-old-own', 'o'),
                 ('w-old-own-app', 'w-old-own-app', 'o'), ('w-pending', 'w-pending', 'o');
             INSERT INTO workspace_settings (workspace_id, slack_oauth_client_id,
                 slack_signing_secret, slack_team_id, slack_app_id, slack_connection_kind)
             VALUES ('w-plain', NULL, NULL, NULL, NULL, NULL),
                 ('w-own', 'client', 'secret', 'T1', NULL, 'own'),
                 ('w-old', NULL, NULL, 'T1', NULL, 'unconfirmed'),
                 ('w-old-plain', NULL, NULL, 'T1', 'A1', 'unconfirmed'),
                 ('w-old-own', 'client', 'secret', 'T1', NULL, NULL),
                 ('w-old-own-app', 'client', NULL, 'T1', NULL, 'unconfirmed'),
                 ('w-pending', 'client', NULL, 'T1', NULL, 'unconfirmed');
             UPDATE workspace_settings SET slack_command_script = 'f/cmd'
             WHERE workspace_id IN ('w-old', 'w-old-plain');
             INSERT INTO variable (workspace_id, path, value, is_secret, description)
             VALUES ('w-old', 'f/slack_bot/bot_token', 'xoxb-users-read', false, ''),
                 ('w-old-own-app', 'f/slack_bot/bot_token', 'xoxb-users-read', false, ''),
                 ('w-old-plain', 'f/slack_bot/bot_token', 'xoxb-plain', false, ''),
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
        assert!(super::remove_own_app_connection(&mut conn, "w-pending").await?);
        super::check_unconfirmed_bindings(&db).await;
        assert_eq!(
            rows(&db).await?,
            vec![
                row("w-old", Some("T1"), Some("A1"), Some("instance")),
                row("w-old-own", Some("T1"), None, Some("own")),
                row("w-old-own-app", Some("T1"), Some("A1"), Some("own")),
                row("w-old-plain", None, None, None),
                row("w-own", Some("T1"), None, Some("own")),
                row("w-pending", None, None, None),
                row("w-plain", None, None, None),
            ]
        );
        let scripts: Vec<String> = sqlx::query_scalar(
            "SELECT workspace_id FROM workspace_settings WHERE slack_command_script IS NOT NULL",
        )
        .fetch_all(&db)
        .await?;
        assert_eq!(scripts, vec!["w-old".to_string()]);
        // The same app, once the instance's and once w-old-own-app's own: one command between them.
        assert!(super::command_script_taken(&mut conn, "w-old-own-app").await?);
        assert!(!super::command_script_taken(&mut conn, "w-old").await?);
        assert!(super::command_script_taken(&mut conn, "w-old-own").await?);

        assert!(super::remove_own_app_connection(&mut conn, "w-own").await?);
        assert!(!super::remove_own_app_connection(&mut conn, "w-old").await?);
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
