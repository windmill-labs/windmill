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

/// Runs `write` (which reads the stored settings, checks them with [`check_settings_write`] and
/// writes) under a lock every server takes for it: two concurrent writes, the Client IP page
/// saving the trust and the list as separate requests included, would otherwise each be checked
/// against the other's old value and together store what neither check saw.
pub async fn serialized<T>(
    db: &crate::DB,
    write: impl std::future::Future<Output = crate::error::Result<T>>,
) -> crate::error::Result<T> {
    let mut tx = db.begin().await?;
    sqlx::query("SELECT pg_advisory_xact_lock(hashtext('instance_ip_allowlist_write'))")
        .execute(&mut *tx)
        .await?;
    let out = write.await;
    tx.commit().await?;
    out
}

/// Whether a write to `key` can change whether the stored allowlist may stay in force.
pub fn concerns(key: &str) -> bool {
    key == INSTANCE_IP_ALLOWLIST_SETTING || crate::client_ip::SETTING_KEYS.contains(&key)
}

/// Checks a write of the allowlist or of the client IP trust against what it leaves stored:
/// the list that would be in force, under the trust that would be, with the writing request's
/// address resolved under that trust (`None` for the instance config sync, which has no
/// request). `written` maps each written key to its new value, `None` when it is cleared.
pub async fn check_settings_write(
    db: &crate::DB,
    written: &HashMap<&str, Option<serde_json::Value>>,
    request: Option<&crate::client_ip::RequestPeer>,
) -> crate::error::Result<()> {
    if !written.keys().any(|k| concerns(k)) {
        return Ok(());
    }
    let mut values = HashMap::new();
    for key in [INSTANCE_IP_ALLOWLIST_SETTING]
        .into_iter()
        .chain(crate::client_ip::SETTING_KEYS.iter().copied())
    {
        let value = match written.get(key) {
            Some(v) => v.clone(),
            None => crate::global_settings::load_value_from_global_settings(db, key).await?,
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
    .map_err(|e| crate::error::Error::BadRequest(format!("{INSTANCE_IP_ALLOWLIST_SETTING}: {e}")))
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
