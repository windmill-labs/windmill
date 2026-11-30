/*
 * Author: Windmill Labs, Inc
 * Copyright: Windmill Labs, Inc 2026
 * This file and its contents are licensed under the AGPLv3 License.
 * Please see the included NOTICE for copyright information and
 * LICENSE-AGPL for a copy of the license.
 */

//! The instance IP allowlist (the `instance_ip_allowlist` setting) is an Enterprise Edition
//! feature. A community build never enforces a stored list and refuses to enable one, but still
//! lets one be turned off or cleared.

use std::collections::HashMap;
use std::sync::LazyLock;

use crate::global_settings::INSTANCE_IP_ALLOWLIST_SETTING;

pub const ENV_DISABLED: &str = "INSTANCE_IP_ALLOWLIST_DISABLED";

/// The escape hatch: with it set the stored list is ignored, so an admin locked out can restart
/// the server with it, sign in and fix the list.
pub static DISABLED_BY_ENV: LazyLock<bool> = LazyLock::new(|| {
    std::env::var(ENV_DISABLED)
        .is_ok_and(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "true" | "1" | "yes"))
});

/// Reads the stored setting and puts it in force.
pub async fn reload(db: &crate::DB) {
    match crate::global_settings::load_value_from_global_settings(db, INSTANCE_IP_ALLOWLIST_SETTING)
        .await
    {
        Ok(v) => apply_setting(v.as_ref()),
        Err(e) => tracing::error!("Error loading {INSTANCE_IP_ALLOWLIST_SETTING}: {e:#}"),
    }
}

/// Whether a write to `key` can change whether the stored allowlist may stay in force.
pub fn concerns(key: &str) -> bool {
    key == INSTANCE_IP_ALLOWLIST_SETTING || crate::client_ip::SETTING_KEYS.contains(&key)
}

/// Moves the allowlist and trust keys out of `diff`, for [`write_checked`] to write.
pub fn take_concerned(
    diff: &mut crate::instance_config::SettingsDiff,
) -> HashMap<String, Option<serde_json::Value>> {
    let mut taken = HashMap::new();
    diff.upserts.retain(|k, v| {
        let c = concerns(k);
        if c {
            taken.insert(k.clone(), Some(v.clone()));
        }
        !c
    });
    diff.deletes.retain(|k| {
        let c = concerns(k);
        if c {
            taken.insert(k.clone(), None);
        }
        !c
    });
    taken
}

/// The only writer of the allowlist and the client IP trust. In one transaction holding a lock
/// every server takes for it, reads what is stored, checks what the write would leave in force
/// (the list, under the trust it would put in force, with `request` resolved under that trust;
/// `None` for the declarative sync, which has no request), and writes. Two writes checked apart,
/// such as the Client IP page saving the trust and the list as separate requests, would each be
/// checked against the other's old value and together store what neither check saw. One
/// connection only: the write holds no second one while it waits for the pool.
/// `written` maps each written key to its new value, `None` when it is cleared.
///
/// AUTHORIZATION: checks nothing about the caller. Callers must have established that it may
/// change instance settings (a superadmin, or the declarative sync) before calling.
pub async fn write_checked(
    db: &crate::DB,
    written: &HashMap<String, Option<serde_json::Value>>,
    request: Option<&crate::client_ip::RequestPeer>,
) -> crate::error::Result<()> {
    if written.is_empty() {
        return Ok(());
    }
    let mut tx = db.begin().await?;
    sqlx::query("SELECT pg_advisory_xact_lock(hashtext('instance_ip_allowlist_write'))")
        .execute(&mut *tx)
        .await?;
    let mut values: HashMap<&str, Option<serde_json::Value>> = HashMap::new();
    for key in [INSTANCE_IP_ALLOWLIST_SETTING]
        .into_iter()
        .chain(crate::client_ip::SETTING_KEYS.iter().copied())
    {
        let value = match written.get(key) {
            Some(v) => v.clone(),
            None => {
                sqlx::query_scalar::<_, serde_json::Value>(
                    "SELECT value FROM global_settings WHERE name = $1",
                )
                .bind(key)
                .fetch_optional(&mut *tx)
                .await?
            }
        };
        values.insert(key, value.filter(|v| !v.is_null()));
    }
    let get = |k: &str| values.get(k).and_then(|v| v.as_ref());
    let trust = crate::client_ip::settings_with(
        get(crate::client_ip::TRUSTED_PROXIES_SETTING),
        get(crate::client_ip::TRUST_CLOUDFLARE_SETTING),
        get(crate::client_ip::CLIENT_IP_HEADER_SETTING),
    )
    .await;
    check_write(
        get(INSTANCE_IP_ALLOWLIST_SETTING),
        &trust,
        request,
        written.contains_key(INSTANCE_IP_ALLOWLIST_SETTING),
    )
    .await
    .map_err(|e| {
        crate::error::Error::BadRequest(format!("{INSTANCE_IP_ALLOWLIST_SETTING}: {e}"))
    })?;
    for (key, value) in written {
        match value {
            Some(v) => {
                sqlx::query(
                    "INSERT INTO global_settings (name, value) VALUES ($1, $2) \
                     ON CONFLICT (name) DO UPDATE SET value = EXCLUDED.value, updated_at = now()",
                )
                .bind(key)
                .bind(v)
                .execute(&mut *tx)
                .await?;
            }
            None => {
                sqlx::query("DELETE FROM global_settings WHERE name = $1")
                    .bind(key)
                    .execute(&mut *tx)
                    .await?;
            }
        }
        tracing::info!("Wrote global setting {key}");
    }
    tx.commit().await?;
    Ok(())
}

#[cfg(all(feature = "private", feature = "enterprise"))]
pub use crate::instance_ip_allowlist_ee::{
    apply_setting, check_write, log_write, parse_setting, refused,
};

#[cfg(not(all(feature = "private", feature = "enterprise")))]
pub use ce::*;

#[cfg(not(all(feature = "private", feature = "enterprise")))]
mod ce {
    use std::net::IpAddr;

    use axum::http::{Extensions, HeaderMap};

    use crate::client_ip::{ClientIpSettings, RequestPeer};

    pub fn apply_setting(_value: Option<&serde_json::Value>) {}

    /// Validates nothing beyond what [`check_write`] refuses: the shape is the edition's.
    pub fn parse_setting(_value: Option<&serde_json::Value>) -> Result<(), String> {
        Ok(())
    }

    pub async fn check_write(
        value: Option<&serde_json::Value>,
        _trust: &ClientIpSettings,
        _request: Option<&RequestPeer>,
        _list_written: bool,
    ) -> Result<(), String> {
        match value.and_then(|v| v.get("enabled")) {
            Some(serde_json::Value::Bool(true)) => Err(
                "the instance IP allowlist is a Windmill Enterprise Edition feature".to_string(),
            ),
            _ => Ok(()),
        }
    }

    pub fn log_write(_value: Option<&serde_json::Value>) {}

    pub async fn refused(
        _path: &str,
        _extensions: &Extensions,
        _headers: &HeaderMap,
    ) -> Option<IpAddr> {
        None
    }
}
