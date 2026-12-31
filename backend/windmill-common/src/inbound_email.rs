//! What the instance settings page needs to tell whether email triggers can work: whether this
//! server listens for mail, and whether a test email sent from outside arrived.

use std::sync::RwLock;

use chrono::{DateTime, Utc};
use serde::Serialize;
use uuid::Uuid;

use crate::{error::Result, DB};

/// Dashes are refused in a custom trigger's local part, and an address is only acted on when it
/// carries the id of the last test, so a test address takes nothing away from triggers.
const TEST_LOCAL_PART_PREFIX: &str = "windmill-setup-test-";

/// The `background_task_state` row holding the last test, as `{ id }` until its first email adds
/// `{ from, received_at }`: any replica may receive the mail another one is polled for. A new
/// test replaces the previous one.
const TEST_STATE_NAME: &str = "email_domain_test";

#[derive(Clone, Debug, PartialEq)]
pub enum ListenerStatus {
    /// The server found no email domain when it started.
    NotStarted,
    Listening,
    Failed(String),
}

static LISTENER_STATUS: RwLock<ListenerStatus> = RwLock::new(ListenerStatus::NotStarted);

pub fn set_listener_status(status: ListenerStatus) {
    *LISTENER_STATUS.write().unwrap_or_else(|e| e.into_inner()) = status;
}

pub fn listener_status() -> ListenerStatus {
    LISTENER_STATUS
        .read()
        .unwrap_or_else(|e| e.into_inner())
        .clone()
}

pub fn test_address(id: Uuid, domain: &str) -> String {
    format!("{TEST_LOCAL_PART_PREFIX}{}@{domain}", id.simple())
}

pub fn parse_test_address(rcpt: &str) -> Option<Uuid> {
    let (local_part, _) = rcpt.split_once('@')?;
    let id = local_part
        .to_ascii_lowercase()
        .strip_prefix(TEST_LOCAL_PART_PREFIX)
        .map(Uuid::try_parse)?;
    id.ok()
}

pub async fn start_test(db: &DB) -> Result<Uuid> {
    let id = Uuid::new_v4();
    sqlx::query!(
        "INSERT INTO background_task_state (name, value) VALUES ($1, $2)
         ON CONFLICT (name) DO UPDATE SET value = EXCLUDED.value, updated_at = now()",
        TEST_STATE_NAME,
        serde_json::json!({ "id": id })
    )
    .execute(db)
    .await?;
    Ok(id)
}

/// Anyone can mail any id, so only the first email to the last test is recorded.
pub async fn record_test_email(db: &DB, id: Uuid, from: &str) -> Result<()> {
    sqlx::query!(
        "UPDATE background_task_state
         SET value = value || jsonb_build_object('from', $3::text, 'received_at', now()),
             updated_at = now()
         WHERE name = $1 AND value->>'id' = $2 AND NOT value ? 'received_at'",
        TEST_STATE_NAME,
        id.to_string(),
        from
    )
    .execute(db)
    .await?;
    Ok(())
}

#[derive(Serialize)]
pub struct TestEmail {
    pub from: String,
    pub received_at: DateTime<Utc>,
}

pub async fn get_test_email(db: &DB, id: Uuid) -> Result<Option<TestEmail>> {
    let row = sqlx::query!(
        "SELECT value->>'from' AS \"from!\", (value->>'received_at')::timestamptz AS \"received_at!\"
         FROM background_task_state
         WHERE name = $1 AND value->>'id' = $2 AND value ? 'received_at'",
        TEST_STATE_NAME,
        id.to_string()
    )
    .fetch_optional(db)
    .await?;
    Ok(row.map(|r| TestEmail { from: r.from, received_at: r.received_at }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_address_round_trips() {
        let id = Uuid::new_v4();
        let address = test_address(id, "mail.example.com");
        assert_eq!(parse_test_address(&address), Some(id));
        // Relays may change the case of the local part.
        assert_eq!(parse_test_address(&address.to_uppercase()), Some(id));
        assert_eq!(
            parse_test_address("windmill-setup-test-x@example.com"),
            None
        );
        assert_eq!(parse_test_address("alerts@mail.example.com"), None);
    }
}
