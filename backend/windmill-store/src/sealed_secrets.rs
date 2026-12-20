//! Who holds a sealed secret (`docs/sealed-secrets.md`). Read access to the variable decides who
//! may see it, run jobs that ask for it and ask to hold it; holding it means having a share, which
//! only an existing holder can make. The implementation is in `sealed_secrets_ee`.

#[cfg(feature = "private")]
pub use crate::sealed_secrets_ee::{check_write, service};
#[cfg(not(feature = "private"))]
pub use crate::sealed_secrets_oss::{check_write, service};
