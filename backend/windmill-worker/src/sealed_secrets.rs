//! Reading a sealed secret (`docs/sealed-secrets.md`): the server cannot decrypt it, so the job
//! asks the members of its vault. An approving member's browser seals the value to a key pair
//! this process makes and keeps in memory, and the value exists in clear only here.

use windmill_common::{
    client::AuthedClient,
    error::{Error, Result},
    sealed_secrets::{
        fingerprint, request_info, vault_scope, JobKey, NewSealedRequest, SealedRequestStatus,
        SEALED_REFUSAL,
    },
    worker::Connection,
    workspaces::InterpolationBudget,
};
use windmill_queue::{append_logs, MiniPulledJob};

/// A variable's value for `name`, asking a vault member for it when it is sealed. `None` when it
/// is sealed and `budget` defers sealed values to the job that reads them.
pub async fn get_variable_value(
    client: &AuthedClient,
    path: &str,
    name: &str,
    job: &MiniPulledJob,
    conn: &Connection,
    budget: &InterpolationBudget,
) -> Result<Option<String>> {
    if let Some(v) = budget.sealed_opened(path) {
        return Ok(Some(v));
    }
    match client.get_variable_value(path).await {
        Ok(v) => Ok(Some(v)),
        Err(e) if format!("{e:#}").contains(SEALED_REFUSAL) => {
            if budget.defers_sealed() {
                return Ok(None);
            }
            let v = read_sealed(client, path, job, conn).await?;
            budget.remember_sealed_opened(path, &v);
            Ok(Some(v))
        }
        Err(e) => Err(Error::NotFound(format!(
            "Variable {path} not found for `{name}`: {e:#}"
        ))),
    }
}

/// Consecutive failed waits tolerated before giving up, a few seconds apart.
const MAX_WAIT_ERRORS: u32 = 5;

async fn read_sealed(
    client: &AuthedClient,
    path: &str,
    job: &MiniPulledJob,
    conn: &Connection,
) -> Result<String> {
    let key = JobKey::generate();
    let req = NewSealedRequest { ephemeral_public_key: key.public_key.to_vec() };
    let created = client
        .create_sealed_request(path, &req)
        .await
        .map_err(|e| Error::ExecutionErr(format!("Could not ask to read {path}: {e:#}")))?;
    let base_url = windmill_common::BASE_URL.load();
    let link = if base_url.is_empty() {
        String::new()
    } else {
        format!(
            " at {base_url}/sealed_requests?workspace={}",
            job.workspace_id
        )
    };
    append_logs(
        &job.id,
        &job.workspace_id,
        format!(
            "\nWaiting for a member of the vault of {} to approve reading the sealed secret \
             {path}{link}, until {} (request {}, key fingerprint {})\n",
            vault_scope(path).unwrap_or(path),
            created.expires_at.format("%H:%M:%S UTC"),
            created.id,
            fingerprint(&key.public_key),
        ),
        conn,
    )
    .await;

    let mut errors = 0;
    loop {
        let state = match client.wait_sealed_request(created.id).await {
            Ok(state) => {
                errors = 0;
                state
            }
            Err(e) => {
                errors += 1;
                if errors >= MAX_WAIT_ERRORS {
                    return Err(Error::ExecutionErr(format!(
                        "Lost the request to read {path}: {e:#}"
                    )));
                }
                tokio::time::sleep(std::time::Duration::from_secs(2)).await;
                continue;
            }
        };
        let by = state.decided_by.as_deref().unwrap_or("a vault member");
        match state.status {
            SealedRequestStatus::Pending => continue,
            SealedRequestStatus::Approved => {
                let sealed = state.response.ok_or_else(|| {
                    Error::ExecutionErr(format!("The approval of {path} carried no value"))
                })?;
                let value = key.open(&request_info(created.id), &[], &sealed)?;
                let value = String::from_utf8(value)
                    .map_err(|_| Error::ExecutionErr(format!("The value of {path} is not text")))?;
                windmill_common::sensitive_log_masks::register_secret_and_fields_for_job(
                    job.id, &value,
                );
                append_logs(
                    &job.id,
                    &job.workspace_id,
                    format!("{by} approved reading {path}\n"),
                    conn,
                )
                .await;
                return Ok(value);
            }
            SealedRequestStatus::Denied => {
                return Err(Error::ExecutionErr(format!("{by} denied reading {path}")))
            }
            SealedRequestStatus::Expired => {
                return Err(Error::ExecutionErr(format!(
                    "No vault member approved reading {path} before the request expired"
                )))
            }
            SealedRequestStatus::Canceled => {
                return Err(Error::ExecutionErr(format!(
                    "The job was canceled while waiting to read {path}"
                )))
            }
        }
    }
}
