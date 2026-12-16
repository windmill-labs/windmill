//! A job pushed on the request of a confined job keeps its extra scopes whatever identity `push`
//! resolves for it, and a confined identity holds neither admin rights nor `wm_deployers`.

use std::collections::HashMap;

use sqlx::{Pool, Postgres};
use windmill_common::{
    jobs::{JobPayload, RawCode},
    runnable_settings::{ConcurrencySettings, DebouncingSettings},
    scopes::ScopeCeiling,
    scripts::ScriptLang,
};
use windmill_queue::{PushArgs, PushIsolationLevel};

fn code() -> JobPayload {
    JobPayload::Code(RawCode {
        hash: None,
        content: "export function main() {}".to_string(),
        path: None,
        language: ScriptLang::Bun,
        lock: None,
        cache_ttl: None,
        cache_ignore_s3_path: None,
        dedicated_worker: None,
        concurrency_settings: ConcurrencySettings::default().into(),
        debouncing_settings: DebouncingSettings::default(),
        modules: None,
        tag: None,
    })
}

async fn push_as(
    db: &Pool<Postgres>,
    username: &str,
    email: &str,
    ceiling: Option<&ScopeCeiling>,
) -> (Option<Vec<String>>, bool, Vec<String>) {
    let args = HashMap::new();
    let (id, tx) = windmill_queue::push(
        db,
        PushIsolationLevel::IsolatedRoot(db.clone()),
        "test-workspace",
        code(),
        PushArgs { args: &args, extra: None },
        username,
        email,
        format!("u/{username}"),
        None,
        None,
        None,
        None,
        None,
        None,
        None,
        None,
        false,
        false,
        None,
        true,
        None,
        None,
        None,
        None,
        // No caller identity: `push` reads it from the database.
        None,
        false,
        None,
        None,
        None,
        ceiling,
    )
    .await
    .expect("push must succeed");
    tx.commit().await.unwrap();
    sqlx::query_as::<_, (Option<Vec<String>>, bool, Vec<String>)>(
        "SELECT extra_scopes, is_admin, groups FROM job_perms WHERE job_id = $1",
    )
    .bind(id)
    .fetch_one(db)
    .await
    .unwrap()
}

#[sqlx::test(fixtures("base"))]
async fn pushed_job_keeps_the_ceiling_extra_scopes(db: Pool<Postgres>) {
    sqlx::query(
        "INSERT INTO group_ (workspace_id, name, summary, extra_perms)
            VALUES ('test-workspace', 'wm_deployers', '', '{}')",
    )
    .execute(&db)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO usr_to_group (workspace_id, group_, usr) VALUES
            ('test-workspace', 'wm_deployers', 'test-user')",
    )
    .execute(&db)
    .await
    .unwrap();
    let confined: Vec<String> = ["confined", "variables:none", "resources:none"]
        .iter()
        .map(|s| s.to_string())
        .collect();
    let ceiling = ScopeCeiling { job_token_scopes: None, extra_scopes: Some(confined.clone()) };

    let (extra, is_admin, groups) =
        push_as(&db, "test-user", "test@windmill.dev", Some(&ceiling)).await;
    assert_eq!(extra, Some(confined));
    assert!(!is_admin);
    assert!(!groups.iter().any(|g| g == "wm_deployers"));

    // Without a ceiling the identity keeps what it holds.
    let (extra, is_admin, groups) = push_as(&db, "test-user", "test@windmill.dev", None).await;
    assert_eq!(extra, None);
    assert!(is_admin);
    assert!(groups.iter().any(|g| g == "wm_deployers"));
}
