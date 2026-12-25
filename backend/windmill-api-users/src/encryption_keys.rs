//! A member's sealed-secret identity: an X25519 keypair made in the browser, whose private key the
//! server holds only encrypted under keys derived from the member's passkeys (WebAuthn PRF) or
//! recovery code. See `docs/sealed-secrets.md`. The implementation is in `encryption_keys_ee`.

#[cfg(feature = "private")]
pub use crate::encryption_keys_ee::service;
#[cfg(not(feature = "private"))]
pub use crate::encryption_keys_oss::service;

pub use windmill_common::sealed_secrets::b64;
