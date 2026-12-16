#![cfg(all(feature = "enterprise", feature = "private"))]

use sqlx::{Pool, Postgres};
use windmill_common::{ee::get_global_slack_token, oauth2::GLOBAL_SLACK_BOT_TOKEN_PATH};

async fn set_token(db: &Pool<Postgres>, workspace_id: &str, value: &str) {
    sqlx::query(
        "INSERT INTO variable (workspace_id, path, value, is_secret, description, extra_perms)
         VALUES ($1, $2, $3, false, '', '{}')",
    )
    .bind(workspace_id)
    .bind(GLOBAL_SLACK_BOT_TOKEN_PATH)
    .bind(value)
    .execute(db)
    .await
    .unwrap();
}

#[sqlx::test(fixtures("base"))]
async fn slack_bot_token_resolves_from_admins_only(db: Pool<Postgres>) {
    set_token(&db, "test-workspace", "xoxb-workspace").await;
    assert!(get_global_slack_token(&db).await.is_err());

    set_token(&db, "admins", "xoxb-admins").await;
    assert_eq!(get_global_slack_token(&db).await.unwrap(), "xoxb-admins");
}
