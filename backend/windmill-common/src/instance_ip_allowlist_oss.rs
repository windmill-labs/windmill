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

use std::sync::LazyLock;

pub const ENV_DISABLED: &str = "INSTANCE_IP_ALLOWLIST_DISABLED";

/// The escape hatch: with it set the stored list is ignored, so an admin locked out can restart
/// the server with it, sign in and fix the list.
pub static DISABLED_BY_ENV: LazyLock<bool> = LazyLock::new(|| {
    std::env::var(ENV_DISABLED)
        .is_ok_and(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "true" | "1" | "yes"))
});

#[cfg(all(feature = "private", feature = "enterprise"))]
pub use crate::instance_ip_allowlist_ee::{
    apply_setting, check_enable, check_write, log_write, parse_setting, refused,
};

#[cfg(not(all(feature = "private", feature = "enterprise")))]
pub use ce::*;

#[cfg(not(all(feature = "private", feature = "enterprise")))]
mod ce {
    use std::net::IpAddr;

    use axum::http::{Extensions, HeaderMap};

    pub fn apply_setting(_value: Option<&serde_json::Value>) {}

    /// Validates nothing beyond what [`check_enable`] refuses: the shape is the edition's.
    pub fn parse_setting(_value: Option<&serde_json::Value>) -> Result<(), String> {
        Ok(())
    }

    pub fn check_enable(value: Option<&serde_json::Value>) -> Result<(), String> {
        match value.and_then(|v| v.get("enabled")) {
            Some(serde_json::Value::Bool(true)) => Err(
                "the instance IP allowlist is a Windmill Enterprise Edition feature".to_string(),
            ),
            _ => Ok(()),
        }
    }

    pub fn check_write(
        value: Option<&serde_json::Value>,
        _saver: Option<IpAddr>,
    ) -> Result<(), String> {
        check_enable(value)
    }

    pub fn log_write(_value: Option<&serde_json::Value>) {}

    pub async fn refused(
        _path: &str,
        _query: Option<&str>,
        _extensions: &Extensions,
        _headers: &HeaderMap,
    ) -> Option<IpAddr> {
        None
    }
}
