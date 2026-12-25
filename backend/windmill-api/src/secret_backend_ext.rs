/*
 * Author: Ruben Fiszel
 * Copyright: Windmill Labs, Inc 2024
 * This file and its contents are licensed under the AGPLv3 License.
 * Please see the included NOTICE for copyright information and
 * LICENSE-AGPL for a copy of the license.
 */

//! Secret backend extension for the API layer
//!
//! Backend resolution and read helpers live in
//! `windmill_common::secret_backend`; this module keeps the API-specific bulk
//! rename helper used when renaming users.
//!
//! Note: HashiCorp Vault integration requires Enterprise Edition.
//! The OSS version only supports the database backend.

use windmill_common::{db::DB, error::Result};

/// Refuses a bulk path move (user rename, offboarding) that would carry HTTP secret store
/// references along: their store key is derived from the path, so moved references would read
/// other keys.
pub async fn reject_http_store_refs_under_prefix(
    conn: &mut sqlx::PgConnection,
    workspace_id: &str,
    prefix: &str,
) -> Result<()> {
    let paths: Vec<String> = sqlx::query_scalar(
        "SELECT path FROM variable WHERE workspace_id = $1 AND is_secret \
         AND left(path, length($2)) = $2 AND starts_with(value, '$http_store:') \
         ORDER BY path LIMIT 5",
    )
    .bind(workspace_id)
    .bind(prefix)
    .fetch_all(conn)
    .await?;
    if paths.is_empty() {
        return Ok(());
    }
    Err(windmill_common::error::Error::BadRequest(format!(
        "Secret variables under {prefix} reference the external HTTP secret store by their path \
         and cannot be moved: {}. Delete them, then recreate the references at their new paths \
         once this is done.",
        paths.join(", ")
    )))
}

#[cfg(all(feature = "private", feature = "enterprise"))]
use windmill_common::{
    error::Error,
    secret_backend::{
        get_secret_backend, is_aws_sm_stored_value, is_azure_kv_stored_value,
        is_external_stored_value, is_vault_backend_configured,
    },
};

/// External secrets copied to new paths inside a database transaction. The old copies are deleted
/// only once it commits ([`Self::committed`]) and the new ones if it does not (on drop), so a
/// rename rolled back after its secrets were copied leaves every reference reading its secret.
pub struct ExternalSecretMoves {
    db: DB,
    /// (workspace_id, old_path, new_path)
    moves: Vec<(String, String, String)>,
}

impl ExternalSecretMoves {
    pub fn new(db: &DB) -> Self {
        Self { db: db.clone(), moves: vec![] }
    }

    /// Call right after the transaction that took the new paths commits.
    pub async fn committed(mut self) {
        let moves = std::mem::take(&mut self.moves);
        delete_external_secrets(&self.db, moves.into_iter().map(|(w, old, _)| (w, old))).await;
    }
}

impl Drop for ExternalSecretMoves {
    fn drop(&mut self) {
        if self.moves.is_empty() {
            return;
        }
        let db = self.db.clone();
        let copies: Vec<_> = std::mem::take(&mut self.moves)
            .into_iter()
            .map(|(w, _, new)| (w, new))
            .collect();
        match tokio::runtime::Handle::try_current() {
            Ok(rt) => {
                rt.spawn(async move { delete_external_secrets(&db, copies.into_iter()).await });
            }
            Err(_) => tracing::error!(
                "Could not delete the external secret copies of a rolled back rename: {copies:?}"
            ),
        }
    }
}

#[cfg(not(all(feature = "private", feature = "enterprise")))]
async fn delete_external_secrets(_db: &DB, _paths: impl Iterator<Item = (String, String)>) {}

#[cfg(all(feature = "private", feature = "enterprise"))]
async fn delete_external_secrets(db: &DB, paths: impl Iterator<Item = (String, String)>) {
    let paths: Vec<_> = paths.collect();
    if paths.is_empty() {
        return;
    }
    let backend = match get_secret_backend(db).await {
        Ok(b) => b,
        Err(e) => {
            tracing::error!("Could not delete external secrets {paths:?}: {e}");
            return;
        }
    };
    for (w_id, path) in paths {
        if let Err(e) = backend.delete_secret(&w_id, &path).await {
            tracing::warn!("Failed to delete external secret at {path} in {w_id}: {e}");
        }
    }
}

/// Bulk rename secrets in Vault when a path prefix changes (e.g., user rename)
/// EE only feature.
///
/// This is used when renaming users where many secrets need their paths updated.
/// Returns a list of (old_path, new_value) pairs for updating the database.
#[cfg(not(all(feature = "private", feature = "enterprise")))]
pub async fn rename_vault_secrets_with_prefix(
    _db: &DB,
    _workspace_id: &str,
    _old_prefix: &str,
    _new_prefix: &str,
    _variables: Vec<(String, String)>,
    _moves: &mut ExternalSecretMoves,
) -> Result<Vec<(String, String)>> {
    // OSS: No Vault support, return empty
    Ok(vec![])
}

#[cfg(all(feature = "private", feature = "enterprise"))]
pub async fn rename_vault_secrets_with_prefix(
    db: &DB,
    workspace_id: &str,
    old_prefix: &str,
    new_prefix: &str,
    variables: Vec<(String, String)>, // (path, value) pairs
    moves: &mut ExternalSecretMoves,
) -> Result<Vec<(String, String)>> {
    // Only process if an external secret backend is configured
    if !is_vault_backend_configured(db).await? {
        return Ok(vec![]);
    }

    let backend = get_secret_backend(db).await?;
    let mut updates = Vec::new();

    for (old_path, value) in variables {
        // Only handle externally-stored values
        if !is_external_stored_value(&value) {
            continue;
        }

        // Determine the marker prefix from the stored value
        let marker_prefix = if is_azure_kv_stored_value(&value) {
            "$azure_kv:"
        } else if is_aws_sm_stored_value(&value) {
            "$aws_sm:"
        } else {
            "$vault:"
        };

        // Calculate new path by replacing prefix
        let new_path = if old_path.starts_with(old_prefix) {
            format!("{}{}", new_prefix, &old_path[old_prefix.len()..])
        } else {
            continue; // Path doesn't match prefix, skip
        };

        // Read from old path
        let secret_value = match backend.get_secret(workspace_id, &old_path).await {
            Ok(v) => v,
            Err(Error::NotFound(_)) => {
                // Just update DB reference
                updates.push((old_path, format!("{}{}", marker_prefix, new_path)));
                continue;
            }
            Err(e) => {
                tracing::error!(
                    "Failed to read secret at {} during bulk rename: {}",
                    old_path,
                    e
                );
                continue;
            }
        };

        // Write to new path
        if let Err(e) = backend
            .set_secret(workspace_id, &new_path, &secret_value)
            .await
        {
            tracing::error!(
                "Failed to write secret to {} during bulk rename: {}",
                new_path,
                e
            );
            continue;
        }

        updates.push((old_path.clone(), format!("{}{}", marker_prefix, new_path)));
        moves
            .moves
            .push((workspace_id.to_string(), old_path, new_path));
    }

    Ok(updates)
}
