//! Sealed secrets (`docs/sealed-secrets.md`): secret variables encrypted in a member's browser
//! under a data key the server never holds. The stored value is an envelope,
//! `$sealed:v1:<secret_id>:<key_version>:<base64url(nonce ‖ ciphertext)>`, that no server code can
//! decrypt; the data key reaches a reader only through a holder's passkey.

use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use uuid::Uuid;

use crate::error::{Error, Result};

pub const SEALED_PREFIX: &str = "$sealed:";
const SEALED_V1: &str = "$sealed:v1:";

pub fn is_sealed_value(value: &str) -> bool {
    value.starts_with(SEALED_PREFIX)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SealedEnvelope {
    /// Stable across value changes and renames, and bound into the ciphertext.
    pub secret_id: Uuid,
    /// Bumped each time the data key is replaced, which is when holders are removed.
    pub key_version: i32,
    pub ciphertext: Vec<u8>,
}

impl SealedEnvelope {
    pub fn parse(path: &str, value: &str) -> Result<Self> {
        let invalid = || Error::BadRequest(format!("Variable {path} has an invalid sealed value"));
        let rest = value.strip_prefix(SEALED_V1).ok_or_else(invalid)?;
        let mut parts = rest.splitn(3, ':');
        let secret_id = parts
            .next()
            .and_then(|s| Uuid::parse_str(s).ok())
            .ok_or_else(invalid)?;
        let key_version = parts
            .next()
            .and_then(|s| s.parse::<i32>().ok())
            .filter(|v| *v >= 1)
            .ok_or_else(invalid)?;
        let ciphertext = parts
            .next()
            .and_then(|s| URL_SAFE_NO_PAD.decode(s).ok())
            // A 12-byte nonce and a 16-byte tag around at least an empty plaintext.
            .filter(|c| c.len() >= 28)
            .ok_or_else(invalid)?;
        Ok(Self { secret_id, key_version, ciphertext })
    }
}

/// The data key of a sealed secret, encrypted (HPKE) in a holder's browser to `email`'s public
/// key. Its key version is the envelope's.
#[derive(serde::Serialize, serde::Deserialize, Clone, Debug)]
pub struct SealedShare {
    pub email: String,
    #[serde(with = "b64")]
    pub wrapped_key: Vec<u8>,
}

/// Bytes carried in JSON as unpadded base64url, the encoding WebAuthn uses for credential ids.
pub mod b64 {
    use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
    use serde::{de::Error, Deserialize, Deserializer, Serializer};

    pub fn serialize<S: Serializer>(bytes: &[u8], s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&URL_SAFE_NO_PAD.encode(bytes))
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<u8>, D::Error> {
        let s = String::deserialize(d)?;
        URL_SAFE_NO_PAD
            .decode(s.trim_end_matches('='))
            .map_err(D::Error::custom)
    }
}

/// Every route that would decrypt a secret on the server refuses a sealed one: there is nothing
/// it could decrypt it with.
pub fn sealed_read_refused(path: &str) -> Error {
    Error::BadRequest(format!(
        "Variable {path} is a sealed secret: it is encrypted to the members who hold it, and is \
         read only by a job one of them approves with their passkey"
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_v1_envelopes() {
        let id = Uuid::new_v4();
        let ct = URL_SAFE_NO_PAD.encode([7u8; 40]);
        let env = SealedEnvelope::parse("u/a/b", &format!("$sealed:v1:{id}:3:{ct}")).unwrap();
        assert_eq!(env.secret_id, id);
        assert_eq!(env.key_version, 3);
        assert_eq!(env.ciphertext, vec![7u8; 40]);
        for bad in [
            format!("$sealed:v2:{id}:1:{ct}"),
            format!("$sealed:v1:{id}:0:{ct}"),
            format!("$sealed:v1:nope:1:{ct}"),
            format!("$sealed:v1:{id}:1:AAAA"),
        ] {
            assert!(SealedEnvelope::parse("u/a/b", &bad).is_err(), "{bad}");
        }
    }
}
