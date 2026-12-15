//! Which Slack team and app a workspace's Slack connection belongs to, as Slack itself reports it
//! for the workspace's bot token. A connection is recorded with the `team_id` and `app_id` Slack
//! answered; one made before the app was recorded has none and is matched on its team alone.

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

/// Slack's answer to `auth.test` for a bot token.
pub enum TokenCheck {
    Owner {
        team_id: String,
        team_name: Option<String>,
        app_id: Option<String>,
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
            app_id: body["app_id"].as_str().filter(|a| !a.is_empty()).map(str::to_string),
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

/// The token's team and app, refusing a token Slack does not report as issued in `team_id` by
/// a named app.
pub async fn token_owner_for_team(token: &str, team_id: &str) -> Result<(String, String)> {
    match check_bot_token(token).await {
        TokenCheck::Owner { team_id: owner, app_id: Some(app_id), .. } if owner == team_id => {
            Ok((owner, app_id))
        }
        TokenCheck::Owner { team_id: owner, app_id: None, .. } if owner == team_id => {
            Err(Error::BadRequest(
                "Slack did not say which app the bot token belongs to. Use the Bot User OAuth \
                 Token (xoxb-…) of the app installed in the team."
                    .to_string(),
            ))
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

/// Removes a connection made before its app was recorded whose bot token Slack reports as issued
/// in another team, and tells the workspace's admins. Such a connection otherwise keeps being
/// matched on its team alone; nothing else about its token removes it.
async fn check_unconfirmed_binding(db: &DB, w_id: &str, team_id: &str, name: &str) -> Result<()> {
    let token = match get_secret_value_as_admin(db, w_id, WORKSPACE_SLACK_BOT_TOKEN_PATH).await {
        Ok(token) => token,
        Err(Error::NotFound(_)) => return Ok(()),
        Err(e) => return Err(e),
    };
    let owner = match check_bot_token(&token).await {
        TokenCheck::Owner { team_id: owner, .. } if owner != team_id => owner,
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
/// recorded: `None` once done. No connection is made without its app any more, so one pass
/// per process start covers them.
static UNCONFIRMED_CURSOR: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(Some(String::new()));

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
