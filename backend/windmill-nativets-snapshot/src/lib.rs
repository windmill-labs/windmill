//! The V8 startup snapshot of the nativets runtime, built by build.rs.
//!
//! V8 writes different bytes on every build, so every crate depending on this one is recompiled
//! whenever build.rs runs, whatever the compiler cache holds. Only binaries and tests may depend
//! on it: they pass it to `windmill_runtime_nativets::setup_deno_runtime`.

type LazySources = &'static [(&'static str, &'static str)];

/// The snapshot, then the lazy JS and ESM sources it did not evaluate.
pub static SNAPSHOT: (&[u8], LazySources, LazySources) = (
    include_bytes!(concat!(env!("OUT_DIR"), "/FETCH_SNAPSHOT.bin")),
    RESIDUAL_LAZY_JS,
    RESIDUAL_LAZY_ESM,
);

include!(concat!(env!("OUT_DIR"), "/residual_lazy_sources.rs"));
