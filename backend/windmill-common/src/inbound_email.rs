//! What the instance settings page needs to tell whether email triggers can work: whether this
//! server listens for mail, and whether a test email sent from outside arrived.

use std::sync::RwLock;

use uuid::Uuid;

use crate::{error::Result, DB};

/// Dashes are refused in a custom trigger's local part, and an address is only acted on while a
/// test is pending for its id, so a test address takes nothing away from triggers.
const TEST_LOCAL_PART_PREFIX: &str = "windmill-setup-test-";

/// Both are `notify_event` channels: any replica may receive the mail another one is polled for,
/// and the table already drops its rows after 10 minutes, which bounds a test.
pub const TEST_PENDING_CHANNEL: &str = "email_domain_test_pending";
pub const TEST_RECEIVED_CHANNEL: &str = "email_domain_test_received";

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
        "INSERT INTO notify_event (channel, payload) VALUES ($1, $2)",
        TEST_PENDING_CHANNEL,
        id.to_string()
    )
    .execute(db)
    .await?;
    Ok(id)
}

/// Anyone can mail any id, so only a pending test is recorded, and once.
pub async fn record_test_email(db: &DB, id: Uuid) -> Result<()> {
    sqlx::query!(
        "INSERT INTO notify_event (channel, payload)
         SELECT $2, $3
         WHERE EXISTS (SELECT 1 FROM notify_event WHERE channel = $1 AND payload = $3)
           AND NOT EXISTS (SELECT 1 FROM notify_event WHERE channel = $2 AND payload = $3)",
        TEST_PENDING_CHANNEL,
        TEST_RECEIVED_CHANNEL,
        id.to_string()
    )
    .execute(db)
    .await?;
    Ok(())
}

pub async fn is_test_received(db: &DB, id: Uuid) -> Result<bool> {
    Ok(sqlx::query_scalar!(
        "SELECT EXISTS(SELECT 1 FROM notify_event WHERE channel = $1 AND payload = $2) AS \"e!\"",
        TEST_RECEIVED_CHANNEL,
        id.to_string()
    )
    .fetch_one(db)
    .await?)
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
