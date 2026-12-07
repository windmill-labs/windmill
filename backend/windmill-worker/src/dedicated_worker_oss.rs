#[cfg(feature = "private")]
// #[allow(unused)]
pub use crate::dedicated_worker_ee::*;

/// What a dedicated worker's long-lived process is started with: the runtime itself, or,
/// with sandboxing on, nsjail running the runtime under the language's run profile, built
/// once for the process and kept for its whole life. `envs` is the worker's env for the
/// launcher; a jailed process gets it through the profile instead.
#[cfg(feature = "private")]
pub struct DedicatedCommand {
    pub program: String,
    pub args: Vec<String>,
    pub envs: std::collections::HashMap<String, String>,
}

#[cfg(feature = "private")]
impl DedicatedCommand {
    pub fn direct(
        program: &str,
        args: Vec<String>,
        envs: std::collections::HashMap<String, String>,
    ) -> Self {
        Self { program: program.to_string(), args, envs }
    }

    /// `run.config.proto` in `job_dir` is the profile. A sandboxed worker never starts the
    /// process unjailed: without a working nsjail it does not start it at all.
    pub fn jailed(program: &str, args: Vec<String>) -> windmill_common::error::Result<Self> {
        if crate::NSJAIL_AVAILABLE.is_none() {
            return Err(windmill_common::error::Error::ExecutionErr(format!(
                "sandboxing is on but nsjail ({}) cannot run a jail on this worker: the \
                 dedicated worker is not started",
                crate::NSJAIL_PATH.as_str()
            )));
        }
        // nsjail runs the program without a PATH lookup.
        let program = if program.contains('/') {
            program.to_string()
        } else {
            std::env::split_paths(crate::PATH_ENV.as_str())
                .map(|dir| dir.join(program))
                .find(|p| p.is_file())
                .map(|p| p.to_string_lossy().to_string())
                .unwrap_or_else(|| program.to_string())
        };
        let mut nsjail_args = vec![
            "--config".to_string(),
            "run.config.proto".to_string(),
            "--".to_string(),
            program,
        ];
        nsjail_args.extend(args);
        Ok(Self {
            program: crate::NSJAIL_PATH.to_string(),
            args: nsjail_args,
            envs: Default::default(),
        })
    }

    pub fn args(&self) -> Vec<&str> {
        self.args.iter().map(String::as_str).collect()
    }
}

/// The worker's `envs` as `envar:` lines of a dedicated jail's profile. A key the launcher
/// also sets (`launcher_envs`) keeps the launcher's value.
#[cfg(feature = "private")]
pub(crate) fn dedicated_envars<'a>(
    envs: &std::collections::HashMap<String, String>,
    launcher_envs: impl IntoIterator<Item = &'a std::collections::HashMap<String, String>>,
) -> String {
    let mut launcher = tokio::process::Command::new(crate::NSJAIL_PATH.as_str());
    for e in launcher_envs {
        launcher.envs(e);
    }
    launcher.envs(crate::job_proxy_envs());
    crate::common::script_envars(envs, &launcher, &[])
}

/// The run profiles bind these job dir files read-write, so they must exist, though a
/// dedicated process exchanges its jobs over stdin and stdout.
#[cfg(feature = "private")]
pub(crate) fn touch_job_io_files(job_dir: &str) -> windmill_common::error::Result<()> {
    for f in ["args.json", "result.json"] {
        let p = std::path::Path::new(job_dir).join(f);
        if !p.exists() {
            std::fs::write(&p, "{}")?;
        }
    }
    Ok(())
}

#[cfg(not(feature = "private"))]
pub async fn spawn_flow_module_runners(
    _job: &windmill_queue::MiniPulledJob,
    _module: &windmill_common::flows::FlowModule,
    _failure_module: Option<&Box<windmill_common::flows::FlowModule>>,
    _killpill_rx: &tokio::sync::broadcast::Receiver<()>,
    _db: &windmill_common::db::DB,
    _worker_dir: &str,
    _base_internal_url: &str,
    _worker_name: &str,
    _job_completed_tx: &crate::JobCompletedSender,
) -> windmill_common::error::Result<(
    std::collections::HashMap<
        String,
        tokio::sync::mpsc::Sender<windmill_queue::DedicatedWorkerJob>,
    >,
    Vec<tokio::task::JoinHandle<()>>,
)> {
    Err(windmill_common::error::Error::internal_err(
        "Squashing flow loops is not available in OSS".to_string(),
    ))
}

#[cfg(not(feature = "private"))]
pub async fn delete_dedicated_worker_tokens(
    _db: &windmill_common::db::DB,
) -> windmill_common::error::Result<(u64, bool)> {
    Ok((0, false))
}
