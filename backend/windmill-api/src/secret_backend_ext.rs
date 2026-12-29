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

/// External secrets a bulk path move (user rename, offboarding) carries along. They are recorded
/// while the transaction updates their references and moved by [`Self::commit`], its last step
/// before commit: a refusal earlier in the transaction leaves the backend untouched, and since
/// the transaction then holds both paths' rows, a variable created at either path meanwhile waits
/// for the commit and stores its own secret only after this move is done.
#[cfg_attr(not(all(feature = "private", feature = "enterprise")), allow(dead_code))]
pub struct ExternalSecretMoves {
    db: DB,
    moves: Vec<ExternalSecretMove>,
}

#[cfg_attr(not(all(feature = "private", feature = "enterprise")), allow(dead_code))]
struct ExternalSecretMove {
    workspace_id: String,
    old_path: String,
    new_path: String,
    /// The reference before the move, put back if the secret cannot be moved.
    old_value: String,
}

impl ExternalSecretMoves {
    pub fn new(db: &DB) -> Self {
        Self { db: db.clone(), moves: vec![] }
    }

    /// Moves each secret, then commits the transaction that moved the variables. The two run in
    /// a task of their own: once an old secret is deleted only the commit keeps its reference
    /// readable, so a caller hanging up must not cancel one without the other.
    pub async fn commit(self, mut tx: sqlx::Transaction<'static, sqlx::Postgres>) -> Result<()> {
        tokio::spawn(async move {
            self.apply(&mut *tx).await?;
            tx.commit().await?;
            Ok(())
        })
        .await
        .map_err(|e| {
            windmill_common::error::Error::InternalErr(format!("Moving external secrets: {e}"))
        })?
    }

    #[cfg(not(all(feature = "private", feature = "enterprise")))]
    async fn apply(self, _tx: &mut sqlx::PgConnection) -> Result<()> {
        Ok(())
    }

    #[cfg(all(feature = "private", feature = "enterprise"))]
    async fn apply(self, tx: &mut sqlx::PgConnection) -> Result<()> {
        if self.moves.is_empty() {
            return Ok(());
        }
        let backend = get_secret_backend(&self.db).await?;
        for m in self.moves {
            let copied = match backend.get_secret(&m.workspace_id, &m.old_path).await {
                // Nothing stored: only the reference moves.
                Err(Error::NotFound(_)) => continue,
                Err(e) => Err(e),
                Ok(v) => backend.set_secret(&m.workspace_id, &m.new_path, &v).await,
            };
            if let Err(e) = copied {
                tracing::error!(
                    "Failed to move the external secret {} to {} in {}: {e}",
                    m.old_path,
                    m.new_path,
                    m.workspace_id
                );
                sqlx::query("UPDATE variable SET value = $1 WHERE workspace_id = $2 AND path = $3")
                    .bind(&m.old_value)
                    .bind(&m.workspace_id)
                    .bind(&m.new_path)
                    .execute(&mut *tx)
                    .await?;
                continue;
            }
            if let Err(e) = backend.delete_secret(&m.workspace_id, &m.old_path).await {
                tracing::warn!(
                    "Failed to delete old secret at {} after rename: {e}",
                    m.old_path
                );
            }
        }
        Ok(())
    }
}

/// Bulk rename secrets in Vault when a path prefix changes (e.g., user rename)
/// EE only feature.
///
/// Records each move in `moves`, applied before commit, and returns the (old_path, new_value)
/// pairs to write to the database.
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

        updates.push((old_path.clone(), format!("{}{}", marker_prefix, new_path)));
        moves.moves.push(ExternalSecretMove {
            workspace_id: workspace_id.to_string(),
            old_path,
            new_path,
            old_value: value,
        });
    }

    Ok(updates)
}
