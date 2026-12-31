use hmac::{Hmac, Mac};
use sha2::Sha256;
use sqlx::{Pool, Postgres};
use uuid::Uuid;
use windmill_test_utils::*;

/// A suspended flow created `days` after now.
async fn suspended_flow(db: &Pool<Postgres>, id: Uuid, days: i32) -> anyhow::Result<()> {
    sqlx::query(
        "INSERT INTO v2_job (id, workspace_id, created_by, permissioned_as, kind, tag, args, created_at)
         VALUES ($1, 'test-workspace', 'test-user', 'u/test-user', 'flow', 'flow', '{}'::jsonb,
                 now() + make_interval(days => $2))",
    )
    .bind(id)
    .bind(days)
    .execute(db)
    .await?;
    sqlx::query(
        "INSERT INTO v2_job_queue (id, workspace_id, scheduled_for, tag, running, suspend)
         VALUES ($1, 'test-workspace', now(), 'flow', true, 1)",
    )
    .bind(id)
    .execute(db)
    .await?;
    Ok(())
}

/// A signature made with the bare workspace key, which the fixture sets to `test-key`.
fn bare_key_signature(job: Uuid, tail: &[u8]) -> String {
    let mut mac = Hmac::<Sha256>::new_from_slice(b"test-key").unwrap();
    mac.update(job.as_bytes());
    mac.update(tail);
    hex::encode(mac.finalize().into_bytes())
}

#[sqlx::test(migrations = "../migrations", fixtures("base"))]
async fn resume_signatures_have_their_own_key(db: Pool<Postgres>) -> anyhow::Result<()> {
    initialize_tracing().await;
    let server = ApiServer::start(db.clone()).await?;
    let base = format!(
        "http://localhost:{}/api/w/test-workspace",
        server.addr.port()
    );
    let client = reqwest::Client::new();
    let resume = async |job: Uuid, resume_id: u32, sig: &str, approver: &str| {
        client
            .post(format!("{base}/jobs_u/resume/{job}/{resume_id}/{sig}"))
            .query(&[("approver", approver)])
            .json(&serde_json::json!({}))
            .send()
            .await
            .unwrap()
            .status()
            .as_u16()
    };

    // The layouts of the other messages the workspace key signs are not resume signatures.
    for (job_prefix, tail) in [
        ("", "view_token"),
        ("", "public_view_token"),
        ("", "approval_token"),
        ("file_key=0123456", "789&exp=4102444800"),
        ("test-workspace:n", "extcloud:1:nonce:user"),
        ("wm-fork-test:nex", "tcloud:1:nonce:user"),
        ("test-workspace:g", "oogle:1:nonce"),
        ("test-workspace:G", "oogle:1:nonce:path:user"),
    ] {
        let job = Uuid::from_slice(job_prefix.as_bytes()).unwrap_or_else(|_| Uuid::new_v4());
        suspended_flow(&db, job, 0).await?;
        let sig = bare_key_signature(job, tail.as_bytes());
        let (resume_id, approver) = tail.split_at(4);
        let resume_id = u32::from_be_bytes(resume_id.as_bytes().try_into()?);
        assert!(
            resume(job, resume_id, &sig, approver).await >= 400,
            "{job_prefix}{tail}"
        );
    }

    // Bare-key URLs already handed out keep working; a job created more than a day after the resume
    // key migration (which has just run here) only takes the new ones.
    for (days, takes_bare_key) in [(0, true), (2, false)] {
        let job = Uuid::new_v4();
        suspended_flow(&db, job, days).await?;
        let bare = bare_key_signature(job, b"\0\0\0\x01bob");
        assert_eq!(resume(job, 1, &bare, "bob").await == 201, takes_bare_key);

        let job = Uuid::new_v4();
        suspended_flow(&db, job, days).await?;
        let sig = client
            .get(format!("{base}/jobs/job_signature/{job}/1?approver=bob"))
            .bearer_auth("SECRET_TOKEN")
            .send()
            .await?
            .error_for_status()?
            .text()
            .await?;
        assert_ne!(sig, bare_key_signature(job, b"\0\0\0\x01bob"));
        assert_eq!(resume(job, 1, &sig, "bob").await, 201);
    }

    server.close().await?;
    Ok(())
}

/// A stale, mistyped or replayed approval link is the caller's error, not the server's.
#[sqlx::test(migrations = "../migrations", fixtures("base"))]
async fn rejected_resume_requests_are_client_errors(db: Pool<Postgres>) -> anyhow::Result<()> {
    initialize_tracing().await;
    let server = ApiServer::start(db.clone()).await?;
    let base = format!(
        "http://localhost:{}/api/w/test-workspace",
        server.addr.port()
    );
    let client = reqwest::Client::new();
    let send = async |action: &str, job: Uuid, sig: &str| {
        client
            .post(format!("{base}/jobs_u/{action}/{job}/1/{sig}"))
            .query(&[("approver", "bob")])
            .json(&serde_json::json!({}))
            .send()
            .await
            .unwrap()
            .status()
            .as_u16()
    };

    let job = Uuid::new_v4();
    suspended_flow(&db, job, 0).await?;
    let wrong = "00".repeat(32);
    for action in ["resume", "cancel"] {
        assert_eq!(send(action, job, "not-hex").await, 400, "{action}");
        assert_eq!(send(action, job, &wrong).await, 401, "{action}");
    }

    let sig = client
        .get(format!("{base}/jobs/job_signature/{job}/1?approver=bob"))
        .bearer_auth("SECRET_TOKEN")
        .send()
        .await?
        .error_for_status()?
        .text()
        .await?;
    assert_eq!(send("resume", job, &sig).await, 201);
    assert_eq!(send("resume", job, &sig).await, 409);
    assert_eq!(send("cancel", job, &sig).await, 409);

    server.close().await?;
    Ok(())
}
