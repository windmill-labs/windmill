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
    /// The jail's `/tmp` on the worker's disk, removed with the command, once the process
    /// it started has exited.
    tmp_dir: Option<String>,
}

#[cfg(feature = "private")]
impl Drop for DedicatedCommand {
    fn drop(&mut self) {
        let Some(dir) = self.tmp_dir.take() else {
            return;
        };
        let remove = move || {
            if let Err(e) = std::fs::remove_dir_all(&dir) {
                if e.kind() != std::io::ErrorKind::NotFound {
                    tracing::warn!("could not remove the dedicated worker's /tmp at {dir}: {e}");
                }
            }
        };
        match tokio::runtime::Handle::try_current() {
            Ok(rt) => drop(rt.spawn_blocking(remove)),
            Err(_) => remove(),
        }
    }
}

/// With sandboxing on, a dedicated process only ever runs in a jail. Where nsjail cannot run
/// one, none is started and the worker stays up, reporting no nsjail isolation: the jobs it
/// would have handed over run as regular jobs, which need the jail as well and fail.
#[cfg(feature = "private")]
pub(crate) fn dedicated_jail_unavailable() -> bool {
    static LOGGED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    let unavailable =
        cfg!(unix) && crate::is_sandboxing_enabled() && crate::NSJAIL_AVAILABLE.is_none();
    if unavailable && !LOGGED.swap(true, std::sync::atomic::Ordering::Relaxed) {
        tracing::error!(
            "sandboxing is on but nsjail ({}) cannot run a jail on this worker: no dedicated \
             worker process is started, and the jobs of its dedicated scripts and flows run as \
             regular jobs, which fail for the same reason",
            crate::NSJAIL_PATH.as_str()
        );
    }
    unavailable
}

#[cfg(feature = "private")]
impl DedicatedCommand {
    pub fn direct(
        program: &str,
        args: Vec<String>,
        envs: std::collections::HashMap<String, String>,
    ) -> Self {
        Self { program: program.to_string(), args, envs, tmp_dir: None }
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
            tmp_dir: None,
        })
    }

    /// The profile's `/tmp` mount block, kept by this command for removal.
    pub(crate) async fn jail_tmp(&mut self, job_dir: &str) -> String {
        let (block, dir) = crate::common::dedicated_nsjail_tmp(job_dir).await;
        self.tmp_dir = dir;
        block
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

#[cfg(all(test, feature = "private"))]
mod tests {
    use super::DedicatedCommand;

    #[tokio::test]
    async fn dedicated_jail_tmp_is_on_disk_and_removed_with_the_command() {
        let job_dir = tempfile::tempdir().unwrap();
        let job_dir = job_dir.path().to_str().unwrap();
        let mut cmd = DedicatedCommand::direct("python3", vec![], Default::default());
        let block = cmd.jail_tmp(job_dir).await;
        let dir = cmd.tmp_dir.clone().expect("a /tmp on disk");
        assert!(dir.starts_with(&format!("{job_dir}/jail_tmp/")));
        assert!(block.contains(&format!("src: \"{dir}\"")) && block.contains("is_bind: true"));
        std::fs::write(format!("{dir}/left_by_a_job"), "x").unwrap();
        drop(cmd);
        for _ in 0..100 {
            if !std::path::Path::new(&dir).exists() {
                return;
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
        panic!("{dir} was not removed");
    }
}
