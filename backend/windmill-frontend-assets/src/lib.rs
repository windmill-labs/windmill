//! The frontend build, embedded in the binary.
//!
//! It contains the commit it was built from, so every crate depending on this one is recompiled
//! on each commit, whatever the compiler cache holds. Only the `windmill` binary may depend on it:
//! it passes `get` to `windmill_api::set_frontend_assets`.

use rust_embed::RustEmbed;
use std::borrow::Cow;

#[derive(RustEmbed)]
#[folder = "${FRONTEND_BUILD_DIR:-../../frontend/build/}"]
// Source maps are only fetched by browser devtools; the prebuilt ui_builder ships 17 MB of them.
#[exclude = "*.map"]
struct Asset;

pub fn get(path: &str) -> Option<Cow<'static, [u8]>> {
    Some(Asset::get(path)?.data)
}
