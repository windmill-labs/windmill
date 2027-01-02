//! Parsing of text written by workspace members, in helper processes that can be stopped.
//!
//! Parsers recurse with the nesting of their input and some take time or memory that grows
//! faster than its size; a thread cannot be stopped, and a stack overflow or a failed allocation
//! ends the whole process. Every parse of member text therefore goes through this crate: once
//! [`enable`] is called, each request runs in a helper process (the same binary, started with
//! [`HELPER_ARG`]) that the caller kills with `SIGKILL` past a wall-clock and a memory limit, so
//! the worst a source can do is fail its own request. Helpers are kept warm in a small pool per
//! process. Without [`enable`] (tests, tools) the same parsers run in the calling process.

mod api;
mod config;
mod helper;
mod metrics;
mod ops;
mod pool;
mod protocol;
#[cfg(unix)]
mod sandbox;
#[cfg(feature = "nativets")]
mod transpile;
mod wire;

use std::path::PathBuf;

pub use api::*;
pub use config::{config as limits, Config, POOL_SIZE_ENV};
pub use metrics::{stats, Stats};
pub use pool::{set_workspace_payers, EXTENSION_TIME_LIMIT, HELPER_ARG};

/// An operation another crate runs in helper processes: it reads its input, may ask the
/// caller for values with [`host_call`], and returns its output or an error message. An error
/// that starts with [`EXTENSION_TIME_LIMIT`] is counted against the caller's account as a stop
/// at the time limit.
pub type ExtensionFn = fn(input: &str) -> Result<String, String>;

/// In a helper process running an [`ExtensionFn`], asks the caller for a value and waits for
/// it; the caller answers with the `host` it gave [`call_extension_blocking`].
pub fn host_call(kind: &str, arg: &str) -> String {
    helper::host_call(kind, arg)
}

fn extensions() -> &'static std::sync::RwLock<std::collections::HashMap<&'static str, ExtensionFn>> {
    static EXTENSIONS: std::sync::OnceLock<
        std::sync::RwLock<std::collections::HashMap<&'static str, ExtensionFn>>,
    > = std::sync::OnceLock::new();
    EXTENSIONS.get_or_init(Default::default)
}

/// Makes `run` available under `name` to [`call_extension_blocking`]. Register before
/// [`run_as_helper_if_requested`], so that helper processes have it too.
pub fn register_extension(name: &'static str, run: ExtensionFn) {
    extensions()
        .write()
        .unwrap_or_else(|e| e.into_inner())
        .insert(name, run);
}

pub(crate) fn extension(name: &str) -> Option<ExtensionFn> {
    extensions()
        .read()
        .unwrap_or_else(|e| e.into_inner())
        .get(name)
        .copied()
}

/// Where a parse comes from, for the log line written when a helper is stopped. Never carries
/// the source itself.
#[derive(Clone, Copy, Debug, Default)]
pub struct ParseCtx<'a> {
    pub workspace: Option<&'a str>,
    pub path: Option<&'a str>,
}

impl<'a> ParseCtx<'a> {
    pub const NONE: ParseCtx<'static> = ParseCtx { workspace: None, path: None };

    pub fn new(workspace: &'a str, path: &'a str) -> Self {
        ParseCtx { workspace: Some(workspace), path: Some(path) }
    }

    pub fn workspace(workspace: &'a str) -> Self {
        ParseCtx { workspace: Some(workspace), path: None }
    }

    pub(crate) fn owned(self) -> OwnedCtx {
        OwnedCtx {
            workspace: self.workspace.map(str::to_string),
            path: self.path.map(str::to_string),
        }
    }
}

pub(crate) struct OwnedCtx {
    workspace: Option<String>,
    path: Option<String>,
}

impl OwnedCtx {
    pub(crate) fn borrow(&self) -> ParseCtx<'_> {
        ParseCtx { workspace: self.workspace.as_deref(), path: self.path.as_deref() }
    }
}

/// When this process was started as a parse helper, serves parse requests on stdin and exits;
/// otherwise returns. Call it first thing in `main`, before any runtime or connection is set up.
pub fn run_as_helper_if_requested() {
    if std::env::args_os().nth(1).is_some_and(|a| a == HELPER_ARG) {
        helper::run();
    }
}

/// Parses from now on in helper processes started from `exe` with [`HELPER_ARG`], unless
/// `PARSE_HELPER_POOL_SIZE` is 0. The first call wins.
pub fn enable(exe: PathBuf) {
    pool::enable(exe);
}

/// Runs `setup` in every helper between fork and exec, so it must be async-signal-safe; a helper
/// whose setup fails does not start. To be called before [`enable`]. Unix only.
pub fn set_child_setup(setup: fn() -> std::io::Result<()>) {
    let _ = pool::CHILD_SETUP.set(setup);
}

/// [`enable`] with the binary this process runs.
pub fn enable_current_exe() -> std::io::Result<()> {
    // `/proc/self/exe` still opens the running binary after it was replaced on disk.
    #[cfg(target_os = "linux")]
    let exe = PathBuf::from("/proc/self/exe");
    #[cfg(not(target_os = "linux"))]
    let exe = std::env::current_exe()?;
    enable(exe);
    Ok(())
}

/// Starts up to `count` helpers in the background, so that the first parses do not wait for one.
pub fn warm(count: usize) {
    pool::warm(count);
}

/// Whether parses run in helper processes.
pub fn is_isolated() -> bool {
    pool::isolated()
}
