//! What every uv resolution and install shares, whichever runtime asks for it:
//! the pip index settings and the nsjail profile uv runs under. Not behind the
//! `python` feature, because dbt-core 1.x builds its venv with uv too.

use std::env::var;

use uuid::Uuid;
use windmill_common::error;
use windmill_common::worker::{write_file, Connection};

use crate::common::{resolve_nsjail_tmp_mount_block, DEV_CONF_NSJAIL};
use crate::{
    read_ee_registry, DISABLE_NUSER, INDEX_CERT, PIP_EXTRA_INDEX_URL, PIP_INDEX_URL,
    PY_INSTALL_DIR, TRACING_PROXY_CA_CERT_PATH,
};

const NSJAIL_CONFIG_LOCK_PY_CONTENT: &str = include_str!("../nsjail/lock.py.config.proto");

lazy_static::lazy_static! {
    static ref EPHEMERAL_TOKEN_CMD: Option<String> = var("EPHEMERAL_TOKEN_CMD").ok();
}

pub fn handle_ephemeral_token(x: String) -> String {
    #[cfg(feature = "enterprise")]
    {
        if let Some(full_cmd) = EPHEMERAL_TOKEN_CMD.as_ref() {
            let mut splitted = full_cmd.split(" ");
            let cmd = splitted.next().unwrap();
            let args = splitted.collect::<Vec<&str>>();
            let output = std::process::Command::new(cmd)
                .args(args)
                .output()
                .map(|x| String::from_utf8(x.stdout).unwrap())
                .unwrap_or_else(|e| panic!("failed to execute  replace_ephemeral command: {}", e));
            let r = x.replace("EPHEMERAL_TOKEN", &output.trim());
            tracing::debug!("replaced ephemeral token: '{}'", r);
            return r;
        }
    }
    x
}

/// Writes `conf_dir/conf_name`, the nsjail profile a uv resolution or install runs
/// under: network to the index, `staging` writable and its cwd, the managed
/// interpreters read-only, and nothing else of the worker's.
pub(crate) async fn write_uv_jail_profile(
    conf_dir: &str,
    conf_name: &str,
    staging: &str,
    tmp_dir: &str,
    nsjail_timeout: &str,
) -> error::Result<()> {
    let index_cert_mount = INDEX_CERT
        .as_ref()
        .map(|p| {
            format!(
                "mount {{\n    src: \"{p}\"\n    dst: \"{p}\"\n    is_bind: true\n    mandatory: false\n}}\n"
            )
        })
        .unwrap_or_default();
    write_file(
        conf_dir,
        conf_name,
        NSJAIL_CONFIG_LOCK_PY_CONTENT
            .replace("{TIMEOUT}", nsjail_timeout)
            .replace("{STAGING_DIR}", staging)
            .replace("{PY_INSTALL_DIR}", &*PY_INSTALL_DIR)
            .replace("{CLONE_NEWUSER}", &(!*DISABLE_NUSER).to_string())
            .replace("{INDEX_CERT_MOUNT}", &index_cert_mount)
            .replace("{TRACING_PROXY_CA_CERT_PATH}", &*TRACING_PROXY_CA_CERT_PATH)
            .replace("#{DEV}", DEV_CONF_NSJAIL)
            .replace(
                "{TMP_MOUNT_BLOCK}",
                &resolve_nsjail_tmp_mount_block(tmp_dir).await,
            )
            .as_str(),
    )?;
    Ok(())
}

/// The pip index settings a job resolves and installs from, and the workspace whose registry
/// overrides they come under, if any.
///
/// Both come from one snapshot of the workspace's overrides: read separately, a settings
/// reload in between could file an install from an overridden index under a shared cache name.
pub(crate) struct PipIndexes {
    extra_index_url: Option<String>,
    index_url: Option<String>,
    /// Caches filled through these URLs are named after this workspace, so that one with
    /// other registries does not read them.
    pub(crate) ws_scope: Option<String>,
}

impl PipIndexes {
    pub(crate) async fn snapshot(w_id: &str, conn: &Connection) -> Self {
        let overrides = crate::workspace_registry_overrides(w_id, conn).await;
        let ws_value = |key: &str| overrides.get_str(key).map(str::to_string);
        // An empty value means unset, and an empty workspace override unsets the global one.
        Self {
            extra_index_url: ws_value("pip_extra_index_url")
                .or(PIP_EXTRA_INDEX_URL.read().await.clone())
                .filter(|s| !s.trim().is_empty()),
            index_url: ws_value("pip_index_url")
                .or(PIP_INDEX_URL.read().await.clone())
                .filter(|s| !s.trim().is_empty()),
            ws_scope: overrides.cache_scope,
        }
    }

    /// The `(extra index, index)` URLs to hand uv. Kept apart from [`Self::snapshot`]: it runs
    /// `EPHEMERAL_TOKEN_CMD`, which a caller served from a cache has no reason to pay for.
    pub(crate) async fn urls(
        self,
        job_id: &Uuid,
        w_id: &str,
        conn: &Connection,
    ) -> (Option<String>, Option<String>) {
        (
            read_ee_registry(
                self.extra_index_url,
                "pip extra index url",
                job_id,
                w_id,
                conn,
            )
            .await
            .map(handle_ephemeral_token),
            read_ee_registry(self.index_url, "pip index url", job_id, w_id, conn)
                .await
                .map(handle_ephemeral_token),
        )
    }
}
