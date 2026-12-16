use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use crate::scripts::ScriptLang;

/// Id in the `app_script` table.
#[derive(Serialize, Deserialize, Debug, Copy, Clone, Hash, Eq, PartialEq)]
#[serde(transparent)]
pub struct AppScriptId(pub i64);

#[derive(Deserialize)]
pub struct ListAppQuery {
    pub starred_only: Option<bool>,
    pub path_exact: Option<String>,
    pub path_start: Option<String>,
    pub include_draft_only: Option<bool>,
    pub with_deployment_msg: Option<bool>,
    pub label: Option<String>,
}

#[derive(Deserialize)]
pub struct RawAppValue {
    pub files: HashMap<String, String>,
}

pub struct AppInlineScript {
    pub language: Option<ScriptLang>,
    pub content: String,
    pub lock: Option<String>,
}

/// Who may open an app, and so who its runnables run as: the viewer in `viewer` mode, the
/// policy's `on_behalf_of` in every other.
#[derive(Serialize, Deserialize, Debug, PartialEq, Copy, Clone, Default)]
#[serde(rename_all = "lowercase")]
pub enum ExecutionMode {
    Anonymous,
    /// Login required, workspace membership not: anyone the instance's identity
    /// provider authenticates may open the app, and the runnables execute as the
    /// publisher exactly as in [`ExecutionMode::Publisher`]. Such a viewer holds a
    /// guest session: an identity with no account at all (no `password` row, no `usr`
    /// row anywhere), which is what keeps it off every row-based seat counter; what a
    /// guest costs instead is the allowance in `windmill_common::workspaces`. Widening
    /// an app into it is gated by `RestrictGuestAppDeployment`.
    Guest,
    /// Default for a policy that omits `execution_mode`. It MUST stay a mode
    /// that requires an authenticated viewer: an omitted field must never be
    /// able to publish an app anonymously (publicly executable).
    #[default]
    Publisher,
    Viewer,
}

impl ExecutionMode {
    /// The serialized form, matching this enum's `rename_all = "lowercase"`.
    pub fn as_str(&self) -> &'static str {
        match self {
            ExecutionMode::Anonymous => "anonymous",
            ExecutionMode::Guest => "guest",
            ExecutionMode::Publisher => "publisher",
            ExecutionMode::Viewer => "viewer",
        }
    }
}
