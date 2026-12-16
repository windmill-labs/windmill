//! A git sync job's token resolves to the repository's stored credential only for a
//! running job that runs the code its path resolves to: the path of a preview or an
//! inline step does not qualify it.
#![cfg(all(feature = "enterprise", feature = "private"))]

use sqlx::{Pool, Postgres};
use uuid::Uuid;
use windmill_common::auth::create_jwt_token;
use windmill_common::db::Authed;
use windmill_common::git_sync_ee::{get_github_app_token_internal, set_git_credential};
use windmill_common::workspaces::GitCredentialProvider;

const SYNC_PATH: &str = "hub/1/sync-script-to-git-repo-windmill";

async fn job(
    db: &Pool<Postgres>,
    kind: &str,
    path: &str,
    running: Option<bool>,
) -> anyhow::Result<String> {
    let id = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO v2_job (id, workspace_id, kind, runnable_path, args, permissioned_as)
         VALUES ($1, 'parent-ws', $2::job_kind, $3,
             '{\"repo_url_resource_path\": \"$res:u/admin/repo\"}', 'u/admin')",
    )
    .bind(id)
    .bind(kind)
    .bind(path)
    .execute(db)
    .await?;
    if let Some(running) = running {
        sqlx::query(
            "INSERT INTO v2_job_queue (id, workspace_id, scheduled_for, running)
             VALUES ($1, 'parent-ws', now(), $2)",
        )
        .bind(id)
        .bind(running)
        .execute(db)
        .await?;
    }
    let authed = Authed {
        email: "admin@windmill.dev".to_string(),
        username: "admin".to_string(),
        is_admin: true,
        is_operator: false,
        groups: vec![],
        folders: vec![],
        scopes: None,
        token_prefix: None,
        mcp_client: None,
        capabilities: None,
        extra_scopes: None,
    };
    Ok(create_jwt_token(authed, "parent-ws", 3600, Some(id), None, None, None).await?)
}

#[sqlx::test(fixtures("git_sync_fork_credential"))]
async fn credential_resolves_only_for_running_sync_jobs(db: Pool<Postgres>) -> anyhow::Result<()> {
    windmill_common::jwt::JWT_SECRET.store(std::sync::Arc::new("test-secret".to_string()));
    set_git_credential(
        &db,
        "parent-ws",
        "https://gitlab.com/grp/proj.git",
        "glpat-secret",
        GitCredentialProvider::Gitlab,
    )
    .await?;

    let callback = job(&db, "deploymentcallback", SYNC_PATH, Some(true)).await?;
    assert_eq!(
        get_github_app_token_internal(&db, &callback, None).await?,
        "glpat-secret"
    );
    assert_eq!(
        get_github_app_token_internal(&db, &callback, Some("https://gitlab.com/grp/proj.git"))
            .await?,
        "glpat-secret"
    );
    assert!(
        get_github_app_token_internal(&db, &callback, Some("https://example.com/grp/proj.git"))
            .await
            .is_err(),
        "the credential is issued only for the url the job holds"
    );
    let hub_run = job(&db, "script_hub", SYNC_PATH, Some(true)).await?;
    assert_eq!(
        get_github_app_token_internal(&db, &hub_run, None).await?,
        "glpat-secret"
    );

    sqlx::query(
        "UPDATE workspace_settings SET git_sync = jsonb_set(git_sync, '{repositories,0,script_path}', '\"f/sync/custom\"')
         WHERE workspace_id = 'parent-ws'",
    )
    .execute(&db)
    .await?;
    let own_script = job(&db, "script", "f/sync/custom", Some(true)).await?;
    assert_eq!(
        get_github_app_token_internal(&db, &own_script, None).await?,
        "glpat-secret"
    );

    for (kind, path, running) in [
        ("preview", SYNC_PATH, Some(true)),
        ("flowscript", SYNC_PATH, Some(true)),
        ("preview", "f/sync/custom", Some(true)),
        ("script", "f/sync/other", Some(true)),
        ("deploymentcallback", SYNC_PATH, Some(false)),
        ("deploymentcallback", SYNC_PATH, None),
    ] {
        let token = job(&db, kind, path, running).await?;
        assert!(
            get_github_app_token_internal(&db, &token, None).await.is_err(),
            "a {kind} job at {path} (running: {running:?}) must not resolve the credential"
        );
    }
    Ok(())
}
