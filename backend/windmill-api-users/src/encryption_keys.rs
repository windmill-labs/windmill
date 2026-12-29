//! A member's sealed-secret identity: an X25519 keypair made in the browser, whose private key the
//! server holds only encrypted under keys derived from the member's passkeys (WebAuthn PRF) or
//! recovery code. See `docs/sealed-secrets.md`. The implementation is in `encryption_keys_ee`.

#[cfg(feature = "private")]
pub use crate::encryption_keys_ee::service;
#[cfg(not(feature = "private"))]
pub use crate::encryption_keys_oss::service;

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
