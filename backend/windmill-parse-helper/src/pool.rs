//! Helper processes kept warm by the parent, the limits it enforces on each request, and the
//! watchdog that kills a helper past them.

use std::collections::HashMap;
use std::io::{BufReader, ErrorKind};
use std::path::PathBuf;
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::atomic::{AtomicU64, AtomicU8, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant};

use crate::config::{config, forwarded_env, Config};
use crate::metrics;
use crate::ops::ParseOp;
use crate::protocol::{read_frame, write_frame, FrameTooLarge, Request, Response};
use crate::ParseCtx;

/// First argument of the windmill binary that starts it as a parse helper.
pub const HELPER_ARG: &str = "parse-helper";

/// Requests one helper serves before it is replaced, so that what a parser's allocator kept
/// from earlier sources is returned to the system.
const MAX_REQUESTS_PER_HELPER: u64 = 2000;

static EXE: OnceLock<PathBuf> = OnceLock::new();

pub(crate) fn enable(exe: PathBuf) {
    let _ = EXE.set(exe);
}

pub(crate) fn isolated() -> bool {
    EXE.get().is_some() && config().pool_size > 0
}

/// Why a request failed without an answer from the parser.
#[derive(Debug)]
pub(crate) enum Failure {
    Timeout,
    Memory,
    Exited(String),
    Busy,
    RequestTooLarge(usize),
    ResponseTooLarge(usize),
    Io(String),
}

impl Failure {
    pub(crate) fn message(&self, c: &Config) -> String {
        use crate::config::*;
        match self {
            Failure::Timeout => format!(
                "parsing took longer than {} s and was stopped (raise the limit with the \
                 {TIMEOUT_ENV} environment variable)",
                c.timeout.as_secs()
            ),
            Failure::Memory => format!(
                "parsing used more than {} MiB of memory and was stopped (raise the limit with \
                 the {MAX_MEMORY_ENV} environment variable)",
                c.max_memory_bytes / (1024 * 1024)
            ),
            Failure::Exited(how) => {
                format!("the parser process {how} while parsing this source; it was not parsed")
            }
            Failure::Busy => format!(
                "every parser process stayed busy for {} s (raise the number with the \
                 {POOL_SIZE_ENV} environment variable, or the wait with {QUEUE_TIMEOUT_ENV})",
                c.queue_timeout.as_secs()
            ),
            Failure::RequestTooLarge(n) => format!(
                "the source to parse is {n} bytes, over the limit of {} bytes (raise it with the \
                 {MAX_REQUEST_ENV} environment variable)",
                c.max_request_bytes
            ),
            Failure::ResponseTooLarge(n) => format!(
                "the parse result is {n} bytes, over the limit of {} bytes (raise it with the \
                 {MAX_RESPONSE_ENV} environment variable)",
                c.max_response_bytes
            ),
            Failure::Io(e) => format!("cannot reach the parser process: {e}"),
        }
    }
}

const KILL_NONE: u8 = 0;
const KILL_TIMEOUT: u8 = 1;
const KILL_MEMORY: u8 = 2;

struct Helper {
    child: Arc<Mutex<Child>>,
    pid: u32,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
    served: u64,
}

impl Helper {
    fn discard(self) {
        let mut child = self.child.lock().unwrap_or_else(|e| e.into_inner());
        let _ = child.kill();
        let _ = child.wait();
    }
}

struct State {
    idle: Vec<Helper>,
    live: usize,
    waiting: usize,
}

struct Pool {
    state: Mutex<State>,
    freed: Condvar,
}

fn pool() -> &'static Pool {
    static POOL: OnceLock<Pool> = OnceLock::new();
    POOL.get_or_init(|| Pool {
        state: Mutex::new(State { idle: Vec::new(), live: 0, waiting: 0 }),
        freed: Condvar::new(),
    })
}

enum Slot {
    Warm(Helper),
    New,
}

fn acquire(c: &Config) -> Result<Slot, Failure> {
    let pool = pool();
    let deadline = Instant::now() + c.queue_timeout;
    let mut st = pool.state.lock().unwrap_or_else(|e| e.into_inner());
    // A queue longer than this would only wait out the timeout.
    let max_waiting = c.pool_size.saturating_mul(64);
    loop {
        if let Some(h) = st.idle.pop() {
            return Ok(Slot::Warm(h));
        }
        if st.live < c.pool_size {
            st.live += 1;
            return Ok(Slot::New);
        }
        let now = Instant::now();
        if now >= deadline || st.waiting >= max_waiting {
            return Err(Failure::Busy);
        }
        st.waiting += 1;
        let (guard, _) = pool
            .freed
            .wait_timeout(st, deadline - now)
            .unwrap_or_else(|e| e.into_inner());
        st = guard;
        st.waiting -= 1;
    }
}

fn release(helper: Option<Helper>) {
    let pool = pool();
    let mut st = pool.state.lock().unwrap_or_else(|e| e.into_inner());
    match helper {
        Some(h) => st.idle.push(h),
        None => st.live -= 1,
    }
    drop(st);
    pool.freed.notify_one();
}

/// Starts helpers until `count` are idle, without waiting for them.
pub(crate) fn warm(count: usize) {
    if !isolated() {
        return;
    }
    let c = config();
    let count = count.min(c.pool_size);
    std::thread::Builder::new()
        .name("parse-helper-warm".into())
        .spawn(move || {
            for _ in 0..count {
                {
                    let mut st = pool().state.lock().unwrap_or_else(|e| e.into_inner());
                    if st.idle.len() >= count || st.live >= c.pool_size {
                        return;
                    }
                    st.live += 1;
                }
                match spawn() {
                    Ok(h) => release(Some(h)),
                    Err(e) => {
                        tracing::warn!("cannot start a parse helper: {e}");
                        release(None);
                        return;
                    }
                }
            }
        })
        .ok();
}

/// Sends `op` to a helper and returns its answer, within the limits of [`config`].
pub(crate) fn call(op: ParseOp, ctx: &ParseCtx<'_>) -> Result<Response, Failure> {
    let c = config();
    let op_name = op.name();
    let input_len = op.input_len();
    let request = serde_json::to_vec(&Request { timeout_ms: c.timeout.as_millis() as u64, op })
        .map_err(|e| Failure::Io(e.to_string()))?;
    if request.len() > c.max_request_bytes {
        return Err(Failure::RequestTooLarge(request.len()));
    }

    let queued = Instant::now();
    let slot = acquire(c);
    metrics::queue_wait(queued.elapsed());
    let mut helper = match slot? {
        Slot::Warm(h) => h,
        Slot::New => spawn_or_release()?,
    };

    // A warm helper may have died while idle; that is noticed when writing to it, and one fresh
    // helper is tried before anything was sent to a parser.
    if let Err(e) = write_frame(&mut helper.stdin, &request) {
        tracing::debug!("parse helper {} gone before a request: {e}", helper.pid);
        helper.discard();
        helper = spawn_or_release()?;
        if let Err(e) = write_frame(&mut helper.stdin, &request) {
            helper.discard();
            release(None);
            return Err(Failure::Io(e.to_string()));
        }
    }
    drop(request);

    let killed = Arc::new(AtomicU8::new(KILL_NONE));
    let watch_id = watchdog().watch(Watch {
        deadline: Instant::now() + c.timeout,
        child: helper.child.clone(),
        pid: helper.pid,
        max_rss: c.max_memory_bytes,
        killed: killed.clone(),
    });
    let read = read_frame(&mut helper.stdout, c.max_response_bytes);
    watchdog().unwatch(watch_id);
    helper.served += 1;

    let kill = killed.load(Ordering::SeqCst);
    let outcome = match read {
        Ok(Some(bytes)) if kill == KILL_NONE => serde_json::from_slice::<Response>(&bytes)
            .map_err(|e| Failure::Io(format!("malformed answer from the parser process: {e}"))),
        Ok(_) | Err(_) if kill == KILL_TIMEOUT => Err(Failure::Timeout),
        Ok(_) | Err(_) if kill == KILL_MEMORY => Err(Failure::Memory),
        Err(e)
            if e.kind() == ErrorKind::InvalidData
                && e.get_ref().is_some_and(|i| i.is::<FrameTooLarge>()) =>
        {
            let len = e
                .get_ref()
                .and_then(|i| i.downcast_ref::<FrameTooLarge>())
                .map(|f| f.len)
                .unwrap_or_default();
            Err(Failure::ResponseTooLarge(len))
        }
        Ok(_) | Err(_) => Err(Failure::Exited(exit_description(&helper))),
    };

    let reusable = outcome.is_ok()
        && kill == KILL_NONE
        && helper.served < MAX_REQUESTS_PER_HELPER
        && !rss_over(helper.pid, c.max_memory_bytes / 2);
    if reusable {
        release(Some(helper));
    } else {
        helper.discard();
        release(None);
    }

    match &outcome {
        Ok(_) => metrics::outcome("ok"),
        Err(f) => {
            let kind = match f {
                Failure::Timeout => "timeout",
                Failure::Memory => "memory",
                Failure::Exited(_) => "exited",
                Failure::Busy => "busy",
                Failure::RequestTooLarge(_) | Failure::ResponseTooLarge(_) => "too_large",
                Failure::Io(_) => "io",
            };
            metrics::outcome(kind);
            tracing::warn!(
                workspace = ctx.workspace.unwrap_or(""),
                path = ctx.path.unwrap_or(""),
                parser = op_name,
                input_bytes = input_len,
                "parse helper stopped: {}",
                f.message(c)
            );
        }
    }
    outcome
}

fn spawn_or_release() -> Result<Helper, Failure> {
    spawn().map_err(|e| {
        release(None);
        Failure::Io(format!("cannot start a parser process: {e}"))
    })
}

fn exit_description(helper: &Helper) -> String {
    let mut child = helper.child.lock().unwrap_or_else(|e| e.into_inner());
    // The pipe closes as the process exits; give the kernel a moment to report it.
    let mut status = None;
    for _ in 0..50 {
        match child.try_wait() {
            Ok(Some(s)) => {
                status = Some(s);
                break;
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(10)),
            Err(_) => break,
        }
    }
    let Some(status) = status else {
        return "stopped answering".to_string();
    };
    #[cfg(unix)]
    {
        use std::os::unix::process::ExitStatusExt;
        if let Some(sig) = status.signal() {
            return match sig {
                libc::SIGABRT => "aborted (the source nests too deeply, or parsing ran out of memory)".into(),
                libc::SIGKILL => "was killed (usually out of memory)".into(),
                libc::SIGSEGV => "crashed".into(),
                s => format!("ended on signal {s}"),
            };
        }
    }
    if status.code() == Some(crate::helper::SELF_TIMEOUT_EXIT) {
        return "ran out of time".into();
    }
    format!("exited ({status})")
}

#[cfg(target_os = "linux")]
fn rss_bytes(pid: u32) -> Option<u64> {
    let statm = std::fs::read_to_string(format!("/proc/{pid}/statm")).ok()?;
    let resident: u64 = statm.split_whitespace().nth(1)?.parse().ok()?;
    Some(resident * page_size())
}

#[cfg(target_os = "linux")]
fn page_size() -> u64 {
    static PAGE: OnceLock<u64> = OnceLock::new();
    *PAGE.get_or_init(|| unsafe { libc::sysconf(libc::_SC_PAGESIZE) } as u64)
}

fn rss_over(_pid: u32, _limit: u64) -> bool {
    #[cfg(target_os = "linux")]
    return rss_bytes(_pid).is_some_and(|rss| rss > _limit);
    #[cfg(not(target_os = "linux"))]
    false
}

// ---- spawning ----

/// Linux delivers the parent-death signal when the *thread* that forked exits, so every helper is
/// forked from this one thread, which lives as long as the process.
fn spawner() -> &'static Mutex<mpsc::Sender<mpsc::Sender<std::io::Result<Child>>>> {
    static SPAWNER: OnceLock<Mutex<mpsc::Sender<mpsc::Sender<std::io::Result<Child>>>>> =
        OnceLock::new();
    SPAWNER.get_or_init(|| {
        let (tx, rx) = mpsc::channel::<mpsc::Sender<std::io::Result<Child>>>();
        std::thread::Builder::new()
            .name("parse-helper-spawner".into())
            .spawn(move || {
                for reply in rx {
                    let _ = reply.send(command().and_then(|mut c| c.spawn()));
                }
            })
            .expect("cannot start the parse helper spawner");
        Mutex::new(tx)
    })
}

fn spawn() -> std::io::Result<Helper> {
    let started = Instant::now();
    let (tx, rx) = mpsc::channel();
    spawner()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .send(tx)
        .map_err(|_| std::io::Error::other("the parse helper spawner is gone"))?;
    let mut child = rx
        .recv()
        .map_err(|_| std::io::Error::other("the parse helper spawner is gone"))??;
    metrics::spawned(started.elapsed());
    let stdin = child.stdin.take().expect("piped stdin");
    let stdout = BufReader::new(child.stdout.take().expect("piped stdout"));
    let pid = child.id();
    Ok(Helper { child: Arc::new(Mutex::new(child)), pid, stdin, stdout, served: 0 })
}

fn command() -> std::io::Result<Command> {
    let exe = EXE
        .get()
        .ok_or_else(|| std::io::Error::other("parse helpers are not enabled"))?;
    let mut cmd = Command::new(exe);
    cmd.arg(HELPER_ARG)
        .env_clear()
        .envs(forwarded_env())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit());
    #[cfg(unix)]
    {
        cmd.current_dir("/");
        let parent = std::process::id() as libc::pid_t;
        let limits = crate::sandbox::Limits::for_config(config());
        use std::os::unix::process::CommandExt;
        cmd.arg0("windmill");
        // SAFETY: only async-signal-safe calls between fork and exec.
        unsafe {
            cmd.pre_exec(move || crate::sandbox::in_child(parent, &limits));
        }
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    Ok(cmd)
}

// ---- watchdog ----

struct Watch {
    deadline: Instant,
    child: Arc<Mutex<Child>>,
    pid: u32,
    max_rss: u64,
    killed: Arc<AtomicU8>,
}

struct Watchdog {
    watches: Mutex<HashMap<u64, Watch>>,
    changed: Condvar,
    next_id: AtomicU64,
}

/// How often the resident size of a busy helper is read.
#[cfg(target_os = "linux")]
const RSS_POLL: Duration = Duration::from_millis(20);

fn watchdog() -> &'static Watchdog {
    static WATCHDOG: OnceLock<&'static Watchdog> = OnceLock::new();
    WATCHDOG.get_or_init(|| {
        let w: &'static Watchdog = Box::leak(Box::new(Watchdog {
            watches: Mutex::new(HashMap::new()),
            changed: Condvar::new(),
            next_id: AtomicU64::new(1),
        }));
        std::thread::Builder::new()
            .name("parse-helper-watchdog".into())
            .spawn(move || w.run())
            .expect("cannot start the parse helper watchdog");
        w
    })
}

impl Watchdog {
    fn watch(&self, w: Watch) -> u64 {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        self.watches
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(id, w);
        self.changed.notify_one();
        id
    }

    fn unwatch(&self, id: u64) {
        self.watches
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&id);
    }

    fn run(&self) {
        let mut watches = self.watches.lock().unwrap_or_else(|e| e.into_inner());
        loop {
            let now = Instant::now();
            for w in watches.values() {
                if w.killed.load(Ordering::SeqCst) != KILL_NONE {
                    continue;
                }
                let reason = if now >= w.deadline {
                    KILL_TIMEOUT
                } else if rss_over(w.pid, w.max_rss) {
                    KILL_MEMORY
                } else {
                    continue;
                };
                w.killed.store(reason, Ordering::SeqCst);
                // SIGKILL on unix, TerminateProcess on Windows.
                let _ = w.child.lock().unwrap_or_else(|e| e.into_inner()).kill();
            }
            let next_deadline = watches
                .values()
                .filter(|w| w.killed.load(Ordering::SeqCst) == KILL_NONE)
                .map(|w| w.deadline)
                .min();
            watches = match next_deadline {
                None => self
                    .changed
                    .wait(watches)
                    .unwrap_or_else(|e| e.into_inner()),
                Some(d) => {
                    let wait = d.saturating_duration_since(Instant::now());
                    #[cfg(target_os = "linux")]
                    let wait = wait.min(RSS_POLL);
                    self.changed
                        .wait_timeout(watches, wait)
                        .unwrap_or_else(|e| e.into_inner())
                        .0
                }
            };
        }
    }
}
