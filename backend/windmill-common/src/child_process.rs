use std::{
    io,
    process::{Output, Stdio},
    time::Duration,
};

use tokio::{io::AsyncReadExt, process::Command};

/// `Command::output` with a deadline: `Ok(None)` when `timeout` elapsed first.
///
/// `tokio::time::timeout(d, cmd.output())` with `kill_on_drop` is not enough: it
/// kills only the direct child, and whatever that child forked (git's own `git`
/// and `git-remote-https` helpers, say) is reparented to init. When windmill is
/// itself PID 1 in its container nothing ever reaps those, and each timed-out
/// command leaks a zombie until the pid limit is reached and every fork fails
/// with EAGAIN. So the command runs in its own process group, the whole group is
/// killed once the child is done or the deadline passes, and as PID 1 the
/// group's orphans are reaped too (see [`reap_group_orphans`]).
///
/// stdin is null, stdout and stderr are captured, as with `output()`.
///
/// Runs `cmd` as given with the process's own privileges: the caller MUST have
/// authorized the execution and validated every caller-controlled part of it
/// (program, arguments, environment, working directory).
pub async fn output_with_timeout(
    mut cmd: Command,
    timeout: Duration,
) -> io::Result<Option<Output>> {
    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    #[cfg(unix)]
    cmd.process_group(0);
    let mut child = cmd.spawn()?;
    // Dropped on every exit, the caller cancelling this future included, so no
    // path leaves the group's other members running.
    let _group = ProcessGroup(child.id());
    let mut stdout = child.stdout.take();
    let mut stderr = child.stderr.take();

    let run = async {
        let (status, stdout, stderr) = tokio::try_join!(
            child.wait(),
            read_all(stdout.as_mut()),
            read_all(stderr.as_mut())
        )?;
        Ok::<_, io::Error>(Output { status, stdout, stderr })
    };
    match tokio::time::timeout(timeout, run).await {
        Ok(output) => output.map(Some),
        Err(_) => {
            _group.kill();
            let _ = child.kill().await;
            Ok(None)
        }
    }
}

async fn read_all<R: tokio::io::AsyncRead + Unpin>(pipe: Option<&mut R>) -> io::Result<Vec<u8>> {
    let mut buf = Vec::new();
    if let Some(pipe) = pipe {
        pipe.read_to_end(&mut buf).await?;
    }
    Ok(buf)
}

/// The process group a child was spawned at the head of (its pgid is its pid).
/// Dropping it kills whatever is left in the group and, as PID 1, reaps it.
struct ProcessGroup(#[cfg_attr(not(unix), allow(dead_code))] Option<u32>);

impl ProcessGroup {
    fn kill(&self) {
        #[cfg(unix)]
        if let Some(pgid) = self.0 {
            let _ = nix::sys::signal::killpg(
                nix::unistd::Pid::from_raw(pgid as i32),
                nix::sys::signal::Signal::SIGKILL,
            );
        }
    }
}

impl Drop for ProcessGroup {
    fn drop(&mut self) {
        self.kill();
        #[cfg(unix)]
        if let Some(pgid) = self.0 {
            if std::process::id() == 1 {
                if let Ok(rt) = tokio::runtime::Handle::try_current() {
                    rt.spawn(reap_group_orphans(nix::unistd::Pid::from_raw(pgid as i32)));
                }
            }
        }
    }
}

/// Reap the members of a killed process group that were reparented to us, which
/// happens only when we are PID 1. `waitpid(-pgid)` waits on our children in that
/// group alone, so it cannot take the exit status of a child someone else is
/// waiting on: every other child is in another group. A member only becomes ours
/// once its own parent has exited, so this polls until the group is gone.
#[cfg(unix)]
async fn reap_group_orphans(pgid: nix::unistd::Pid) {
    use nix::{
        errno::Errno,
        sys::wait::{waitpid, WaitPidFlag, WaitStatus},
    };
    const ATTEMPTS: u32 = 100;
    for _ in 0..ATTEMPTS {
        loop {
            match waitpid(
                nix::unistd::Pid::from_raw(-pgid.as_raw()),
                Some(WaitPidFlag::WNOHANG),
            ) {
                Ok(WaitStatus::StillAlive) | Err(Errno::ECHILD) => break,
                Ok(_) | Err(Errno::EINTR) => continue,
                Err(_) => return,
            }
        }
        // A zombie still counts as a member, so ESRCH means nothing is left to reap.
        if nix::sys::signal::killpg(pgid, None) == Err(Errno::ESRCH) {
            return;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    tracing::warn!(
        "process group {pgid} still has members {}s after being killed",
        ATTEMPTS / 10
    );
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    /// A grandchild of a timed-out command must not outlive it, neither running
    /// nor as a zombie. Run the test binary as PID 1 (`unshare -rpf --mount-proc`)
    /// to cover the reaping as well.
    #[tokio::test]
    async fn timed_out_command_leaves_no_descendant() {
        let pid_file = std::env::temp_dir().join(format!("wm-grandchild-{}", uuid::Uuid::new_v4()));
        let mut cmd = Command::new("sh");
        cmd.arg("-c").arg(format!(
            "sleep 300 & echo $! > {}; wait",
            pid_file.display()
        ));
        let out = output_with_timeout(cmd, Duration::from_millis(500))
            .await
            .unwrap();
        assert!(out.is_none());

        let grandchild = std::fs::read_to_string(&pid_file).unwrap();
        let _ = std::fs::remove_file(&pid_file);
        let proc_dir = format!("/proc/{}", grandchild.trim());
        for _ in 0..50 {
            if !std::path::Path::new(&proc_dir).exists() {
                return;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        panic!(
            "grandchild {} still exists: {}",
            grandchild.trim(),
            std::fs::read_to_string(format!("{proc_dir}/stat")).unwrap_or_default()
        );
    }

    #[tokio::test]
    async fn completed_command_returns_its_output() {
        let mut cmd = Command::new("sh");
        cmd.arg("-c").arg("echo out; echo err >&2; exit 3");
        let out = output_with_timeout(cmd, Duration::from_secs(10))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(out.stdout, b"out\n");
        assert_eq!(out.stderr, b"err\n");
        assert_eq!(out.status.code(), Some(3));
    }
}
