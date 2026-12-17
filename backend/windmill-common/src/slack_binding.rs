//! Which Slack team and app a workspace's Slack connection belongs to, as Slack itself reports it
//! for the workspace's bot token. A connection is recorded with the `team_id` Slack answered and
//! the `app_id` Slack named for the token. Without one, the workspace's own Slack app signing
//! secret decides which requests reach it, and the app is recorded from the first of them. A
//! connection with neither, made before apps were recorded, is matched on its team alone.

use std::time::Duration;

use crate::{
    error::{Error, Result},
    oauth2::WORKSPACE_SLACK_BOT_TOKEN_PATH,
    utils::{report_critical_error, HTTP_CLIENT},
    variables::get_secret_value_as_admin,
    DB,
};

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

/// The app of the bot `bot_id`, from `bots.info`, which Slack answers only to a token with the
/// `users:read` scope. `None` when Slack does not name it.
pub async fn token_app(token: &str, bot_id: Option<&str>) -> Option<String> {
    let bot_id = bot_id?;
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
    let body = tokio::time::timeout(Duration::from_secs(5), call)
        .await
        .ok()?
        .ok()?;
    body["bot"]["app_id"]
        .as_str()
        .filter(|a| !a.is_empty() && body["bot"]["id"].as_str() == Some(bot_id))
        .map(str::to_string)
}

/// The token's team and, when Slack names it, its app, refusing a token Slack does not report as
/// issued in `team_id`.
pub async fn token_owner_for_team(token: &str, team_id: &str) -> Result<(String, Option<String>)> {
    match check_bot_token(token).await {
        TokenCheck::Owner { team_id: owner, bot_id, .. } if owner == team_id => {
            let app_id = token_app(token, bot_id.as_deref()).await;
            Ok((owner, app_id))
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

/// The app a new connection of `w_id` is recorded with. A connection must not be matched on its
/// team alone, so without an app Slack named for the token it is accepted only when the workspace
/// has its own Slack app's signing secret: then only requests signed with that secret reach it.
pub async fn connection_app(db: &DB, w_id: &str, app_id: Option<String>) -> Result<Option<String>> {
    if app_id.is_some() {
        return Ok(app_id);
    }
    let own_secret = sqlx::query_scalar!(
        "SELECT slack_oauth_client_id IS NOT NULL AND slack_signing_secret IS NOT NULL
         FROM workspace_settings WHERE workspace_id = $1",
        w_id
    )
    .fetch_optional(db)
    .await?
    .flatten()
    .unwrap_or(false);
    if own_secret {
        return Ok(None);
    }
    Err(Error::BadRequest(
        "Slack tells which app a bot token belongs to only when the token has the users:read \
         scope. Add the users:read bot token scope to the app (api.slack.com/apps > OAuth & \
         Permissions), reinstall it to the team and connect with its new Bot User OAuth Token. \
         Or first set this workspace's own Slack app, with its signing secret, in the workspace \
         Slack settings."
            .to_string(),
    ))
}

/// Checks a connection made before its app was recorded. When Slack names the app of its bot
/// token, the app is recorded and the connection stops being matched on its team alone. When Slack
/// reports the token as issued in another team, the connection is removed and the workspace's
/// admins are told; nothing else about its token removes it.
async fn check_unconfirmed_binding(db: &DB, w_id: &str, team_id: &str, name: &str) -> Result<()> {
    let token = match get_secret_value_as_admin(db, w_id, WORKSPACE_SLACK_BOT_TOKEN_PATH).await {
        Ok(token) => token,
        Err(Error::NotFound(_)) => return Ok(()),
        Err(e) => return Err(e),
    };
    let owner = match check_bot_token(&token).await {
        TokenCheck::Owner { team_id: owner, bot_id, .. } if owner == team_id => {
            if let Some(app_id) = token_app(&token, bot_id.as_deref()).await {
                sqlx::query!(
                    "UPDATE workspace_settings SET slack_app_id = $3
                     WHERE workspace_id = $1 AND slack_team_id = $2 AND slack_app_id IS NULL",
                    w_id,
                    team_id,
                    app_id
                )
                .execute(db)
                .await?;
            }
            return Ok(());
        }
        TokenCheck::Owner { team_id: owner, .. } => owner,
        _ => return Ok(()),
    };
    let notice = format!(
        "The connection to the Slack workspace '{name}' was removed: its bot token belongs to \
         Slack team {owner}. Reconnect Slack to receive commands and messages from it again."
    );
    let mut tx = db.begin().await?;
    let dropped = sqlx::query!(
        "UPDATE workspace_settings
         SET slack_team_id = NULL, slack_name = NULL, slack_connection_notice = $3
         WHERE workspace_id = $1 AND slack_team_id = $2 AND slack_app_id IS NULL",
        w_id,
        team_id,
        notice
    )
    .execute(&mut *tx)
    .await?
    .rows_affected()
        > 0;
    if dropped {
        sqlx::query!(
            "DELETE FROM slack_agent_channel WHERE workspace_id = $1",
            w_id
        )
        .execute(&mut *tx)
        .await?;
        sqlx::query!(
            "DELETE FROM slack_thread_agent WHERE workspace_id = $1",
            w_id
        )
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await?;
    if dropped {
        report_critical_error(notice, db.clone(), Some(w_id), None).await;
    }
    Ok(())
}

/// Where this process is in its single pass over connections made before their app was
/// recorded: `None` once done. Only one guarded by its workspace's own signing secret is made
/// without its app now, so one pass per process start covers them.
static UNCONFIRMED_CURSOR: std::sync::Mutex<Option<String>> =
    std::sync::Mutex::new(Some(String::new()));

/// Checks the next few connections made before their app was recorded (see
/// [`check_unconfirmed_binding`]).
pub async fn check_unconfirmed_bindings(db: &DB) {
    let Some(after) = UNCONFIRMED_CURSOR.lock().unwrap().clone() else {
        return;
    };
    let batch = match sqlx::query!(
        "SELECT workspace_id, slack_team_id AS \"slack_team_id!\", slack_name
         FROM workspace_settings
         WHERE slack_team_id IS NOT NULL AND slack_app_id IS NULL AND workspace_id > $1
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
    let next = batch.last().map(|w| w.workspace_id.clone());
    for w in batch {
        let name = w.slack_name.as_deref().unwrap_or(&w.slack_team_id);
        if let Err(e) = check_unconfirmed_binding(db, &w.workspace_id, &w.slack_team_id, name).await
        {
            tracing::warn!(workspace_id = %w.workspace_id, "could not check the Slack connection: {e}");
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

    #[sqlx::test(migrations = "../migrations")]
    async fn slack_connection_app_from_bots_info_or_own_secret(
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
            "INSERT INTO workspace (id, name, owner) VALUES ('w-plain', 'w-plain', 'o'),
                 ('w-own', 'w-own', 'o'), ('w-old', 'w-old', 'o'), ('w-old-plain', 'w-old-plain', 'o');
             INSERT INTO workspace_settings (workspace_id, slack_oauth_client_id, slack_signing_secret,
                 slack_team_id, slack_app_id)
             VALUES ('w-plain', NULL, NULL, NULL, NULL), ('w-own', 'client', 'secret', NULL, NULL),
                 ('w-old', NULL, NULL, 'T1', NULL), ('w-old-plain', NULL, NULL, 'T1', NULL);
             INSERT INTO variable (workspace_id, path, value, is_secret, description)
             VALUES ('w-old', 'f/slack_bot/bot_token', 'xoxb-users-read', false, ''),
                 ('w-old-plain', 'f/slack_bot/bot_token', 'xoxb-plain', false, '')",
        )
        .execute(&db)
        .await?;

        assert_eq!(
            super::connection_app(&db, "w-plain", Some("A1".into())).await?,
            Some("A1".into())
        );
        assert!(super::connection_app(&db, "w-plain", None).await.is_err());
        assert_eq!(super::connection_app(&db, "w-own", None).await?, None);

        super::check_unconfirmed_bindings(&db).await;
        let rows: Vec<(String, Option<String>, Option<String>)> = sqlx::query_as(
            "SELECT workspace_id, slack_team_id, slack_app_id FROM workspace_settings
             WHERE workspace_id LIKE 'w-old%' ORDER BY workspace_id",
        )
        .fetch_all(&db)
        .await?;
        assert_eq!(
            rows,
            vec![
                ("w-old".into(), Some("T1".into()), Some("A1".into())),
                ("w-old-plain".into(), Some("T1".into()), None),
            ]
        );
        Ok(())
    }
}
