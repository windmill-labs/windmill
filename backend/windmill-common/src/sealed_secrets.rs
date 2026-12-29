//! Sealed secrets (`docs/sealed-secrets.md`): secret variables encrypted to the vault of their
//! folder or user namespace, whose private key the server never holds. The stored value is an
//! envelope, `$sealed:v1:<vault_id>:<key_version>:<base64url(enc ‖ ciphertext)>` (HPKE to the
//! vault's public key), that no server code can decrypt; the vault key reaches a member only
//! through their passkey.

use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use uuid::Uuid;

use crate::error::{Error, Result};

pub const SEALED_PREFIX: &str = "$sealed:";
const SEALED_V1: &str = "$sealed:v1:";

pub fn is_sealed_value(value: &str) -> bool {
    value.starts_with(SEALED_PREFIX)
}

/// The vault scope of a variable path: its folder (`f/<name>`) or user namespace (`u/<name>`).
pub fn vault_scope(path: &str) -> Option<&str> {
    let mut parts = path.splitn(3, '/');
    let kind = parts.next()?;
    let name = parts.next().filter(|n| !n.is_empty())?;
    parts.next()?;
    matches!(kind, "f" | "u").then(|| &path[..kind.len() + 1 + name.len()])
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SealedEnvelope {
    /// The vault the value is encrypted to, bound into the ciphertext.
    pub vault_id: Uuid,
    /// The vault's key version, bumped when its key pair is replaced.
    pub key_version: i32,
    pub ciphertext: Vec<u8>,
}

impl SealedEnvelope {
    pub fn parse(path: &str, value: &str) -> Result<Self> {
        let invalid = || Error::BadRequest(format!("Variable {path} has an invalid sealed value"));
        let rest = value.strip_prefix(SEALED_V1).ok_or_else(invalid)?;
        let mut parts = rest.splitn(3, ':');
        let vault_id = parts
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
            // A 32-byte encapsulated key and a 16-byte tag around at least an empty plaintext.
            .filter(|c| c.len() >= 48)
            .ok_or_else(invalid)?;
        Ok(Self { vault_id, key_version, ciphertext })
    }
}

/// A vault's private key, encrypted (HPKE) in a member's browser to `email`'s public key.
#[derive(serde::Serialize, serde::Deserialize, Clone, Debug)]
pub struct VaultCopy {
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
/// it could decrypt it with. A worker recognizes the refusal by `SEALED_REFUSAL` and asks a
/// member instead.
pub fn sealed_read_refused(path: &str) -> Error {
    Error::BadRequest(format!(
        "Variable {path} {SEALED_REFUSAL}: it is encrypted to the members of its vault, and is \
         read only by a job one of them approves with their passkey"
    ))
}

pub const SEALED_REFUSAL: &str = "is a sealed secret";

/// The HPKE info a member's browser seals a value to a job's one-time key with: it binds the
/// response to the request, so it cannot be replayed into another one.
pub fn request_info(request_id: Uuid) -> Vec<u8> {
    format!("windmill/sealed-secrets/v1/request\0{request_id}").into_bytes()
}

/// How a public key is shown to people comparing it: the first 10 bytes of its SHA-256, in hex
/// groups of four. The browser shows the same.
pub fn fingerprint(public_key: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    let hex = hex::encode_upper(&Sha256::digest(public_key)[..10]);
    hex.as_bytes()
        .chunks(4)
        .map(|c| std::str::from_utf8(c).unwrap_or_default())
        .collect::<Vec<_>>()
        .join("-")
}

#[derive(serde::Serialize, serde::Deserialize, Clone, Debug)]
pub struct NewSealedRequest {
    #[serde(with = "b64")]
    pub ephemeral_public_key: Vec<u8>,
}

#[derive(serde::Serialize, serde::Deserialize, Clone, Debug)]
pub struct SealedRequestCreated {
    pub id: Uuid,
    pub expires_at: chrono::DateTime<chrono::Utc>,
}

#[derive(serde::Serialize, serde::Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum SealedRequestStatus {
    Pending,
    Approved,
    Denied,
    Expired,
    /// The job was canceled while it waited.
    Canceled,
}

#[derive(serde::Serialize, serde::Deserialize, Clone, Debug)]
pub struct SealedRequestState {
    pub status: SealedRequestStatus,
    /// Who decided, when someone did.
    pub decided_by: Option<String>,
    /// The value sealed to the job's one-time key, given out once.
    #[serde(default, with = "b64_opt")]
    pub response: Option<Vec<u8>>,
}

pub mod b64_opt {
    use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
    use serde::{de::Error, Deserialize, Deserializer, Serializer};

    pub fn serialize<S: Serializer>(bytes: &Option<Vec<u8>>, s: S) -> Result<S::Ok, S::Error> {
        match bytes {
            Some(b) => s.serialize_some(&URL_SAFE_NO_PAD.encode(b)),
            None => s.serialize_none(),
        }
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Option<Vec<u8>>, D::Error> {
        Option::<String>::deserialize(d)?
            .map(|s| URL_SAFE_NO_PAD.decode(s.trim_end_matches('=')).map_err(D::Error::custom))
            .transpose()
    }
}

/// A job's one-time key pair, held only in the worker's memory: a member's browser seals the
/// value to its public key, and only this process can open it.
pub struct JobKey {
    secret: x25519_dalek::StaticSecret,
    pub public_key: [u8; 32],
}

impl JobKey {
    pub fn generate() -> Self {
        let mut seed = [0u8; 32];
        rand::Rng::fill(&mut rand::rng(), &mut seed);
        let secret = x25519_dalek::StaticSecret::from(seed);
        let public_key = x25519_dalek::PublicKey::from(&secret).to_bytes();
        Self { secret, public_key }
    }

    #[cfg(test)]
    fn from_secret(seed: [u8; 32]) -> Self {
        let secret = x25519_dalek::StaticSecret::from(seed);
        let public_key = x25519_dalek::PublicKey::from(&secret).to_bytes();
        Self { secret, public_key }
    }

    /// Opens `enc ‖ ciphertext ‖ tag`, sealed with HPKE (RFC 9180) base mode,
    /// DHKEM(X25519, HKDF-SHA256), HKDF-SHA256, AES-128-GCM: the suite the browser and the CLI
    /// seal with (`frontend/src/lib/sealedSecrets/crypto.ts`). Change them together.
    pub fn open(&self, info: &[u8], aad: &[u8], sealed: &[u8]) -> Result<Vec<u8>> {
        hpke::open(&self.secret, &self.public_key, info, aad, sealed)
    }
}

mod hpke {
    use aes_gcm::{aead::Aead, aead::Payload, Aes128Gcm, KeyInit, Nonce};
    use hmac::{Hmac, Mac};
    use sha2::Sha256;

    use crate::error::{Error, Result};

    fn i2osp(n: usize, len: usize) -> Vec<u8> {
        (0..len).rev().map(|i| ((n >> (8 * i)) & 0xff) as u8).collect()
    }

    fn hmac(key: &[u8], data: &[&[u8]]) -> Vec<u8> {
        let mut m = <Hmac<Sha256> as Mac>::new_from_slice(key).expect("HMAC takes any key length");
        for d in data {
            m.update(d);
        }
        m.finalize().into_bytes().to_vec()
    }

    fn extract(suite: &[u8], salt: &[u8], label: &str, ikm: &[u8]) -> Vec<u8> {
        hmac(salt, &[b"HPKE-v1", suite, label.as_bytes(), ikm])
    }

    fn expand(suite: &[u8], prk: &[u8], label: &str, info: &[u8], len: usize) -> Vec<u8> {
        let labeled = [&i2osp(len, 2)[..], b"HPKE-v1", suite, label.as_bytes(), info].concat();
        let mut out = Vec::with_capacity(len);
        let mut t = Vec::new();
        let mut i = 1u8;
        while out.len() < len {
            t = hmac(prk, &[&t, &labeled, &[i]]);
            out.extend_from_slice(&t);
            i += 1;
        }
        out.truncate(len);
        out
    }

    pub fn open(
        secret: &x25519_dalek::StaticSecret,
        own_public: &[u8; 32],
        info: &[u8],
        aad: &[u8],
        sealed: &[u8],
    ) -> Result<Vec<u8>> {
        let refused = || Error::BadRequest("The sealed response does not open".to_string());
        if sealed.len() < 32 + 16 {
            return Err(refused());
        }
        let (enc, ct) = sealed.split_at(32);
        let enc: [u8; 32] = enc.try_into().map_err(|_| refused())?;
        let dh = secret.diffie_hellman(&x25519_dalek::PublicKey::from(enc));
        if !dh.was_contributory() {
            return Err(refused());
        }
        let kem_suite = [&b"KEM"[..], &i2osp(0x0020, 2)].concat();
        let hpke_suite = [&b"HPKE"[..], &i2osp(0x0020, 2), &i2osp(1, 2), &i2osp(1, 2)].concat();
        let shared = expand(
            &kem_suite,
            &extract(&kem_suite, &[], "eae_prk", dh.as_bytes()),
            "shared_secret",
            &[&enc[..], own_public].concat(),
            32,
        );
        let context = [
            &[0u8][..],
            &extract(&hpke_suite, &[], "psk_id_hash", &[]),
            &extract(&hpke_suite, &[], "info_hash", info),
        ]
        .concat();
        let secret = extract(&hpke_suite, &shared, "secret", &[]);
        let key = expand(&hpke_suite, &secret, "key", &context, 16);
        let nonce = expand(&hpke_suite, &secret, "base_nonce", &context, 12);
        Aes128Gcm::new_from_slice(&key)
            .map_err(|_| refused())?
            .decrypt(Nonce::from_slice(&nonce), Payload { msg: ct, aad })
            .map_err(|_| refused())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // RFC 9180 A.1.1, the vector the browser's and the CLI's sealing are pinned to.
    #[test]
    fn job_key_opens_the_rfc_vector() {
        let h = |s: &str| hex::decode(s).unwrap();
        let key = JobKey::from_secret(
            h("4612c550263fc8ad58375df3f557aac531d26850903e55a9f23f21d8534e8ac8")
                .try_into()
                .unwrap(),
        );
        assert_eq!(
            key.public_key.to_vec(),
            h("3948cfe0ad1ddb695d780e59077195da6c56506b027329794ab02bca80815c4d")
        );
        let sealed = [
            h("37fda3567bdbd628e88668c3c8d7e97d1d1253b6d4ea6d44c150f741f1bf4431"),
            h("f938558b5d72f1a23810b4be2ab4f84331acc02fc97babc53a52ae8218a355a96d8770ac83d07bea87e13c512a"),
        ]
        .concat();
        let info = h("4f6465206f6e2061204772656369616e2055726e");
        let aad = h("436f756e742d30");
        assert_eq!(
            key.open(&info, &aad, &sealed).unwrap(),
            h("4265617574792069732074727574682c20747275746820626561757479")
        );
        assert!(key.open(&info, b"other", &sealed).is_err());
        assert_eq!(fingerprint(&key.public_key).len(), 24);
    }

    #[test]
    fn parses_v1_envelopes() {
        let id = Uuid::new_v4();
        let ct = URL_SAFE_NO_PAD.encode([7u8; 60]);
        let env = SealedEnvelope::parse("u/a/b", &format!("$sealed:v1:{id}:3:{ct}")).unwrap();
        assert_eq!(env.vault_id, id);
        assert_eq!(env.key_version, 3);
        assert_eq!(env.ciphertext, vec![7u8; 60]);
        for bad in [
            format!("$sealed:v2:{id}:1:{ct}"),
            format!("$sealed:v1:{id}:0:{ct}"),
            format!("$sealed:v1:nope:1:{ct}"),
            format!("$sealed:v1:{id}:1:AAAA"),
        ] {
            assert!(SealedEnvelope::parse("u/a/b", &bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn vault_scopes() {
        assert_eq!(vault_scope("f/payments/stripe"), Some("f/payments"));
        assert_eq!(vault_scope("u/alice/a/b"), Some("u/alice"));
        assert_eq!(vault_scope("f/payments"), None);
        assert_eq!(vault_scope("g/x/y"), None);
        assert_eq!(vault_scope("f//y"), None);
    }
}
