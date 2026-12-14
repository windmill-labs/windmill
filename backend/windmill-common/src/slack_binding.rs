//! Which Slack team and app a workspace's Slack connection belongs to, as Slack itself reports it
//! for the workspace's bot token. Inbound Slack requests reach a workspace only through the app its
//! token belongs to, so a connection is recorded with the `team_id` and `app_id` Slack answered.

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
        /// Empty when Slack names no app for the token.
        app_id: String,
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
            app_id: body["app_id"].as_str().unwrap_or_default().to_string(),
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

/// The token's team and app, refusing a token Slack does not report as issued in `team_id`.
pub async fn token_owner_for_team(token: &str, team_id: &str) -> Result<(String, String)> {
    match check_bot_token(token).await {
        TokenCheck::Owner { team_id: owner, app_id, .. } if owner == team_id => Ok((owner, app_id)),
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

/// The app of `w_id`'s Slack connection, asking Slack for a connection made before it was
/// recorded. A connection Slack does not confirm, its token missing, refused or issued in
/// another team, is removed and the workspace's admins are told. `None` when the workspace is
/// not confirmed, including when Slack could not be asked, which leaves the connection as it is.
pub async fn confirm_binding(db: &DB, w_id: &str) -> Result<Option<String>> {
    let Some(row) = sqlx::query!(
        "SELECT slack_team_id, slack_name, slack_app_id FROM workspace_settings
         WHERE workspace_id = $1",
        w_id
    )
    .fetch_optional(db)
    .await?
    else {
        return Ok(None);
    };
    let Some(team_id) = row.slack_team_id else {
        return Ok(None);
    };
    if row.slack_app_id.is_some() {
        return Ok(row.slack_app_id);
    }
    let check = match get_secret_value_as_admin(db, w_id, WORKSPACE_SLACK_BOT_TOKEN_PATH).await {
        Ok(token) => check_bot_token(&token).await,
        Err(Error::NotFound(_)) => TokenCheck::Refused("no bot token".to_string()),
        Err(e) => TokenCheck::Unconfirmed(e.to_string()),
    };
    let reason = match check {
        TokenCheck::Owner { team_id: owner, app_id, .. } if owner == team_id => {
            sqlx::query!(
                "UPDATE workspace_settings SET slack_app_id = $3
                 WHERE workspace_id = $1 AND slack_team_id = $2 AND slack_app_id IS NULL",
                w_id,
                team_id,
                app_id
            )
            .execute(db)
            .await?;
            return Ok(Some(app_id));
        }
        TokenCheck::Unconfirmed(e) => {
            tracing::warn!(workspace_id = %w_id, "could not confirm the Slack connection: {e}");
            return Ok(None);
        }
        TokenCheck::Owner { team_id: owner, .. } => {
            format!("its bot token belongs to Slack team {owner}")
        }
        TokenCheck::Refused(e) => format!("Slack no longer accepts its bot token ({e})"),
    };
    let name = row.slack_name.unwrap_or_else(|| team_id.clone());
    let notice = format!(
        "The connection to the Slack workspace '{name}' was removed: {reason}. Reconnect Slack to \
         receive commands and messages from it again."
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
    Ok(None)
}

/// Confirms connections made before their app was recorded, a few per call, so that a
/// workspace's first Slack request after an upgrade does not wait on Slack.
pub async fn confirm_pending_bindings(db: &DB) {
    let pending = match sqlx::query_scalar!(
        "SELECT workspace_id FROM workspace_settings
         WHERE slack_team_id IS NOT NULL AND slack_app_id IS NULL
         ORDER BY random() LIMIT 50"
    )
    .fetch_all(db)
    .await
    {
        Ok(pending) => pending,
        Err(e) => {
            tracing::error!("could not list Slack connections to confirm: {e}");
            return;
        }
    };
    for w_id in pending {
        if let Err(e) = confirm_binding(db, &w_id).await {
            tracing::warn!(workspace_id = %w_id, "could not confirm the Slack connection: {e}");
        }
    }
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
