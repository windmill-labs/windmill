//! Campaign attribution for accounts created on the managed cloud (app.windmill.dev).
//!
//! www.windmill.dev sets a first-party, first-touch `wm_attr` cookie on `.windmill.dev`: the
//! base64url of a small JSON object holding the visit's utm parameters, landing path and
//! referrer host. The browser sends it along with the OAuth callback that creates the account,
//! and [`record_signup_attribution`] stores it next to the new account. Nothing else from the
//! request is read. Self-hosted instances never record anything.

use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use serde_json::{Map, Value};

use crate::{worker::CLOUD_HOSTED, DB};

/// Name of the cookie set by www.windmill.dev.
pub const SIGNUP_ATTRIBUTION_COOKIE: &str = "wm_attr";

/// Longest cookie value considered. The site writes at most ~600 bytes.
pub const MAX_SIGNUP_ATTRIBUTION_LEN: usize = 1024;

/// Keys of the version 1 payload whose value is a string (or null): utm source, medium,
/// campaign, term and content, landing path and referrer host.
const STRING_KEYS: [&str; 7] = ["s", "m", "c", "t", "n", "l", "r"];

/// Keys of the version 1 payload whose value is a number: the version, the timestamp of the
/// first touch (unix seconds), and the gclid-present flag.
const NUMBER_KEYS: [&str; 3] = ["v", "ts", "g"];

/// Decodes a `wm_attr` cookie value into the object to store, or the reason it is ignored.
/// Only version 1 objects are accepted, and only their known keys with the expected value
/// types are kept.
pub fn parse_signup_attribution(raw: &str) -> Result<Value, &'static str> {
    if raw.len() > MAX_SIGNUP_ATTRIBUTION_LEN {
        return Err("value too long");
    }
    let bytes = URL_SAFE_NO_PAD
        .decode(raw.trim_end_matches('='))
        .map_err(|_| "not base64url")?;
    let value: Value = serde_json::from_slice(&bytes).map_err(|_| "not JSON")?;
    let object = value.as_object().ok_or("not a JSON object")?;
    if object.get("v").and_then(Value::as_u64) != Some(1) {
        return Err("unsupported version");
    }
    let kept: Map<String, Value> = object
        .iter()
        .filter(|(key, value)| {
            (STRING_KEYS.contains(&key.as_str()) && (value.is_string() || value.is_null()))
                || (NUMBER_KEYS.contains(&key.as_str()) && value.is_number())
        })
        .map(|(key, value)| (key.clone(), value.clone()))
        .collect();
    Ok(Value::Object(kept))
}

/// Records the `wm_attr` cookie value of the request that created the account `email`.
/// Cloud only, first write wins, and best effort: a missing or malformed cookie, or a failed
/// insert, is logged at debug level and never fails the signup. Call it once the `password`
/// row is committed.
pub async fn record_signup_attribution(db: &DB, email: &str, raw: Option<&str>) {
    if !*CLOUD_HOSTED {
        return;
    }
    let Some(raw) = raw else {
        return;
    };
    let attribution = match parse_signup_attribution(raw) {
        Ok(attribution) => attribution,
        Err(reason) => {
            tracing::debug!("ignoring {SIGNUP_ATTRIBUTION_COOKIE} cookie at signup: {reason}");
            return;
        }
    };
    if let Err(e) = sqlx::query(
        "INSERT INTO signup_attribution (email, attribution) VALUES ($1, $2)
         ON CONFLICT (email) DO NOTHING",
    )
    .bind(email)
    .bind(attribution)
    .execute(db)
    .await
    {
        tracing::debug!("could not record signup attribution: {e}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn encode(value: &Value) -> String {
        URL_SAFE_NO_PAD.encode(serde_json::to_vec(value).unwrap())
    }

    #[test]
    fn keeps_the_known_keys_of_a_version_1_payload() {
        let payload = json!({
            "v": 1, "s": "google", "m": "cpc", "c": "brand", "t": "windmill", "n": "ad1",
            "g": 1, "l": "/pricing", "r": "www.google.com", "ts": 1765190000
        });
        assert_eq!(parse_signup_attribution(&encode(&payload)), Ok(payload));
    }

    #[test]
    fn drops_unknown_keys_and_mistyped_values() {
        let payload = json!({
            "v": 1, "s": "newsletter", "r": null, "email": "someone@example.com",
            "m": {"nested": true}, "ts": "yesterday", "g": [1]
        });
        assert_eq!(
            parse_signup_attribution(&encode(&payload)),
            Ok(json!({"v": 1, "s": "newsletter", "r": null}))
        );
    }

    #[test]
    fn accepts_padded_base64url() {
        // 16 bytes of JSON, so the encoding ends in padding.
        let payload = json!({"v": 1, "s": "xy"});
        let padded =
            base64::engine::general_purpose::URL_SAFE.encode(serde_json::to_vec(&payload).unwrap());
        assert!(padded.ends_with('='));
        assert_eq!(parse_signup_attribution(&padded), Ok(payload));
    }

    #[test]
    fn rejects_other_versions_and_shapes() {
        assert_eq!(
            parse_signup_attribution(&encode(&json!({"v": 2, "s": "x"}))),
            Err("unsupported version")
        );
        assert_eq!(
            parse_signup_attribution(&encode(&json!({"s": "x"}))),
            Err("unsupported version")
        );
        assert_eq!(
            parse_signup_attribution(&encode(&json!([1]))),
            Err("not a JSON object")
        );
        assert_eq!(
            parse_signup_attribution(&URL_SAFE_NO_PAD.encode(b"not json")),
            Err("not JSON")
        );
        assert_eq!(parse_signup_attribution("%%%"), Err("not base64url"));
    }

    #[test]
    fn rejects_values_over_the_size_cap() {
        let long = "A".repeat(MAX_SIGNUP_ATTRIBUTION_LEN + 1);
        assert_eq!(parse_signup_attribution(&long), Err("value too long"));
    }
}
