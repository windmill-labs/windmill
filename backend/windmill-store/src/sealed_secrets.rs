//! Vaults of sealed secrets (`docs/sealed-secrets.md`). Read access to a folder or user path
//! decides who may hold its vault's key; holding it means having a copy, which only a member can
//! make. The implementation is in `sealed_secrets_ee`.

#[cfg(feature = "private")]
pub use crate::sealed_secrets_ee::{check_write, service};
#[cfg(not(feature = "private"))]
pub use crate::sealed_secrets_oss::{check_write, service};
