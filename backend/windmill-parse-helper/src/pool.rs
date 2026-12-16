//! Helper processes kept warm by the parent, the limits it enforces on each request, the share
//! of the pool each workspace may hold, and the watchdog that kills a helper past its limits.

use std::collections::{HashMap, VecDeque};
use std::io::{BufReader, ErrorKind};
use std::path::PathBuf;
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::atomic::{AtomicU64, AtomicU8, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock};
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

/// How long a workspace counts as active after its last parse, for the share of the pool each
/// active workspace may hold. Long enough that one whose parses come a minute apart still finds
/// a helper free while another keeps the pool busy.
const ACTIVE_WINDOW: Duration = Duration::from_secs(60);

/// How often a waiting caller looks again at the shares, which change as workspaces stop being
/// active without any helper being released.
const RECHECK: Duration = Duration::from_millis(500);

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
    /// The caller's time for all the parses of one request ran out.
    Budget,
    RequestTooLarge(usize),
    ResponseTooLarge(usize),
    Io(String),
}

impl Failure {
    /// What the caller is told: what happened and the limit, without the server settings that
    /// change it, which only the operator can set ([`Failure::detail`] names them in the log).
    pub(crate) fn message(&self, c: &Config) -> String {
        match self {
            Failure::Timeout => format!(
                "parsing took longer than {} s and was stopped",
                c.timeout.as_secs()
            ),
            Failure::Memory => format!(
                "parsing used more than {} MiB of memory and was stopped",
                c.max_memory_bytes / (1024 * 1024)
            ),
            Failure::Exited(how) => {
                format!("the parser process {how} while parsing this source; it was not parsed")
            }
            Failure::Busy => format!(
                "no parser process became free within {} s; try again in a moment",
                c.queue_timeout.as_secs()
            ),
            Failure::Budget => {
                "the time this request may spend parsing ran out before this parse finished"
                    .to_string()
            }
            Failure::RequestTooLarge(n) => format!(
                "the source to parse is {n} bytes, over the limit of {} bytes",
                c.max_request_bytes
            ),
            Failure::ResponseTooLarge(n) => format!(
                "the parse result is {n} bytes, over the limit of {} bytes",
                c.max_response_bytes
            ),
            Failure::Io(e) => format!("cannot reach the parser process: {e}"),
        }
    }

    /// [`Failure::message`] with the setting that raises the limit, for the server log.
    pub(crate) fn detail(&self, c: &Config) -> String {
        use crate::config::*;
        let setting = match self {
            Failure::Timeout => TIMEOUT_ENV,
            Failure::Memory => MAX_MEMORY_ENV,
            Failure::Busy => POOL_SIZE_ENV,
            Failure::RequestTooLarge(_) => MAX_REQUEST_ENV,
            Failure::ResponseTooLarge(_) => MAX_RESPONSE_ENV,
            Failure::Exited(_) | Failure::Budget | Failure::Io(_) => {
                return self.message(c);
            }
        };
        format!("{} (set by {setting})", self.message(c))
    }

    /// Whether the same source could parse when tried again: the pool was busy, the request ran
    /// out of time for other parses, or a helper could not be reached. Every other failure is
    /// what this source does to a parser.
    pub(crate) fn is_transient(&self) -> bool {
        matches!(self, Failure::Busy | Failure::Budget | Failure::Io(_))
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

enum Slot {
    Warm(Helper),
    New,
}

/// Who a parse is counted against: its workspace, or `None` for parses no workspace asked for.
type Tenant = Option<String>;

struct TenantState {
    in_flight: usize,
    /// Waiters, by id, in arrival order.
    queue: VecDeque<u64>,
    last_seen: Instant,
}

struct State {
    /// Idle helpers with when they became idle, the most recently used last.
    idle: Vec<(Helper, Instant)>,
    live: usize,
    waiting: usize,
    tenants: HashMap<Tenant, TenantState>,
    /// Tenants with waiters, in the order they are served.
    turns: VecDeque<Tenant>,
    /// Helpers handed to a waiter that has not woken up yet, by waiter id.
    grants: HashMap<u64, Slot>,
    wakers: HashMap<u64, Arc<Condvar>>,
    next_waiter: u64,
}

/// How much of the pool one workspace may hold.
///
/// A workspace alone in the pool may use every helper. Once others have parsed within
/// [`ACTIVE_WINDOW`], each is guaranteed an equal part of the pool (at least one helper and
/// never all of them) and a share of the queue. Past its part it may still take a helper no one
/// else waits for, as long as one stays free, so a workspace whose parses take the full time
/// limit cannot hold every helper when another one's parse arrives.
struct Shares {
    helpers: usize,
    queue: usize,
}

impl State {
    fn has_free(&self, c: &Config) -> bool {
        self.free(c) > 0
    }

    fn free(&self, c: &Config) -> usize {
        self.idle.len() + c.pool_size.saturating_sub(self.live)
    }

    /// Whether `tenant`, holding `in_flight` helpers, may take a free one now.
    fn may_take(&self, c: &Config, shares: &Shares, in_flight: usize) -> bool {
        in_flight < shares.helpers || (shares.helpers < c.pool_size && self.free(c) > 1)
    }

    fn take_free(&mut self, c: &Config) -> Option<Slot> {
        if let Some((h, _)) = self.idle.pop() {
            return Some(Slot::Warm(h));
        }
        if self.live < c.pool_size {
            self.live += 1;
            return Some(Slot::New);
        }
        None
    }

    fn forget_inactive(&mut self, now: Instant) {
        self.tenants.retain(|_, t| {
            t.in_flight > 0
                || !t.queue.is_empty()
                || now.duration_since(t.last_seen) < ACTIVE_WINDOW
        });
    }

    fn shares(&self, c: &Config) -> Shares {
        let max_waiting = c.pool_size.saturating_mul(64);
        let active = self.tenants.len();
        if active <= 1 || c.pool_size <= 1 {
            return Shares { helpers: c.pool_size, queue: max_waiting };
        }
        Shares {
            helpers: c.pool_size.div_ceil(active).clamp(1, c.pool_size - 1),
            queue: (max_waiting / 2).max(1),
        }
    }

    /// Hands free helpers to waiters, one tenant at a time in turn: first to those under their
    /// share, then to those past it while [`State::may_take`] allows.
    fn dispatch(&mut self, c: &Config) {
        let shares = self.shares(c);
        let mut skipped = 0;
        while skipped < self.turns.len() && self.has_free(c) {
            let Some(tenant) = self.turns.pop_front() else {
                break;
            };
            let Some(in_flight) = self.tenants.get(&tenant).map(|t| t.in_flight) else {
                continue;
            };
            let under_share_waiting = || {
                self.turns.iter().any(|o| {
                    self.tenants
                        .get(o)
                        .is_some_and(|t| t.in_flight < shares.helpers)
                })
            };
            if in_flight >= shares.helpers
                && (!self.may_take(c, &shares, in_flight) || under_share_waiting())
            {
                self.turns.push_back(tenant);
                skipped += 1;
                continue;
            }
            let t = self.tenants.get_mut(&tenant).expect("looked up above");
            let Some(id) = t.queue.pop_front() else {
                continue;
            };
            t.in_flight += 1;
            if !t.queue.is_empty() {
                self.turns.push_back(tenant);
            }
            let slot = self.take_free(c).expect("a free helper was checked for");
            self.grants.insert(id, slot);
            if let Some(waker) = self.wakers.get(&id) {
                waker.notify_one();
            }
            skipped = 0;
        }
    }

    fn leave_queue(&mut self, tenant: &Tenant, id: u64) {
        self.waiting -= 1;
        self.wakers.remove(&id);
        if let Some(t) = self.tenants.get_mut(tenant) {
            t.queue.retain(|w| *w != id);
            if t.queue.is_empty() {
                self.turns.retain(|x| x != tenant);
            }
        }
    }
}

struct Pool {
    state: Mutex<State>,
}

fn pool() -> &'static Pool {
    static POOL: OnceLock<Pool> = OnceLock::new();
    POOL.get_or_init(|| Pool {
        state: Mutex::new(State {
            idle: Vec::new(),
            live: 0,
            waiting: 0,
            tenants: HashMap::new(),
            turns: VecDeque::new(),
            grants: HashMap::new(),
            wakers: HashMap::new(),
            next_waiter: 0,
        }),
    })
}

fn lock_state() -> MutexGuard<'static, State> {
    pool().state.lock().unwrap_or_else(|e| e.into_inner())
}

/// Waits for a helper the tenant may use until `deadline`.
fn acquire(c: &Config, tenant: &Tenant, deadline: Instant) -> Result<Slot, Failure> {
    let mut st = lock_state();
    let now = Instant::now();
    st.forget_inactive(now);
    st.tenants
        .entry(tenant.clone())
        .or_insert_with(|| TenantState { in_flight: 0, queue: VecDeque::new(), last_seen: now })
        .last_seen = now;
    st.dispatch(c);
    let shares = st.shares(c);
    let t = st.tenants.get(tenant).expect("inserted above");
    let under_share_waiting = st.turns.iter().any(|o| {
        o != tenant
            && st
                .tenants
                .get(o)
                .is_some_and(|t| t.in_flight < shares.helpers)
    });
    if t.queue.is_empty()
        && st.has_free(c)
        && (t.in_flight < shares.helpers
            || (st.may_take(c, &shares, t.in_flight) && !under_share_waiting))
    {
        st.tenants
            .get_mut(tenant)
            .expect("inserted above")
            .in_flight += 1;
        return Ok(st.take_free(c).expect("a free helper was checked for"));
    }
    if now >= deadline
        || st.waiting >= c.pool_size.saturating_mul(64)
        || t.queue.len() >= shares.queue
    {
        return Err(Failure::Busy);
    }

    let id = st.next_waiter;
    st.next_waiter += 1;
    let waker = Arc::new(Condvar::new());
    st.wakers.insert(id, waker.clone());
    st.waiting += 1;
    let t = st.tenants.get_mut(tenant).expect("inserted above");
    t.queue.push_back(id);
    if t.queue.len() == 1 {
        st.turns.push_back(tenant.clone());
    }
    loop {
        if let Some(slot) = st.grants.remove(&id) {
            st.waiting -= 1;
            st.wakers.remove(&id);
            return Ok(slot);
        }
        let now = Instant::now();
        if now >= deadline {
            st.leave_queue(tenant, id);
            return Err(Failure::Busy);
        }
        st = waker
            .wait_timeout(st, (deadline - now).min(RECHECK))
            .unwrap_or_else(|e| e.into_inner())
            .0;
        if !st.grants.contains_key(&id) {
            st.forget_inactive(Instant::now());
            st.dispatch(c);
        }
    }
}

fn release(tenant: &Tenant, helper: Option<Helper>) {
    let c = config();
    let mut st = lock_state();
    let now = Instant::now();
    if let Some(t) = st.tenants.get_mut(tenant) {
        t.in_flight = t.in_flight.saturating_sub(1);
        t.last_seen = now;
    }
    match helper {
        Some(h) => st.idle.push((h, now)),
        None => st.live -= 1,
    }
    st.dispatch(c);
}

/// Stops helpers idle for longer than the idle timeout, keeping the most recently used one.
fn reap_idle() {
    let c = config();
    let mut stale = Vec::new();
    {
        let mut st = lock_state();
        let now = Instant::now();
        while st.idle.len() > 1 && now.duration_since(st.idle[0].1) >= c.idle_timeout {
            let (h, _) = st.idle.remove(0);
            st.live -= 1;
            stale.push(h);
        }
    }
    for h in stale {
        h.discard();
    }
}

fn start_reaper() {
    static STARTED: OnceLock<()> = OnceLock::new();
    STARTED.get_or_init(|| {
        let period = config().idle_timeout.min(Duration::from_secs(30));
        let _ = std::thread::Builder::new()
            .name("parse-helper-reaper".into())
            .spawn(move || loop {
                std::thread::sleep(period);
                reap_idle();
            });
    });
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
                    let mut st = lock_state();
                    if st.idle.len() >= count || st.live >= c.pool_size {
                        return;
                    }
                    st.live += 1;
                }
                match spawn() {
                    Ok(h) => {
                        let mut st = lock_state();
                        st.idle.push((h, Instant::now()));
                        st.dispatch(c);
                    }
                    Err(e) => {
                        tracing::warn!("cannot start a parse helper: {e}");
                        let mut st = lock_state();
                        st.live -= 1;
                        st.dispatch(c);
                        return;
                    }
                }
            }
        })
        .ok();
}

/// Sends `op` to a helper and returns its answer, within the limits of [`config`] and, when
/// given, before `deadline`.
pub(crate) fn call(
    op: ParseOp,
    ctx: &ParseCtx<'_>,
    deadline: Option<Instant>,
) -> Result<Response, Failure> {
    let c = config();
    let op_name = op.name();
    let input_len = op.input_len();
    let tenant: Tenant = ctx.workspace.map(str::to_string);
    let outcome = call_as(c, &tenant, op, deadline);
    match &outcome {
        Ok(_) => metrics::outcome("ok"),
        Err(f) => {
            let kind = match f {
                Failure::Timeout => "timeout",
                Failure::Memory => "memory",
                Failure::Exited(_) => "exited",
                Failure::Busy => "busy",
                Failure::Budget => "budget",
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
                f.detail(c)
            );
        }
    }
    outcome
}

fn call_as(
    c: &Config,
    tenant: &Tenant,
    op: ParseOp,
    deadline: Option<Instant>,
) -> Result<Response, Failure> {
    let encode = |timeout: Duration, op: &ParseOp| {
        serde_json::to_vec(&Request { timeout_ms: timeout.as_millis() as u64, op })
            .map_err(|e| Failure::Io(e.to_string()))
    };
    let mut request = encode(c.timeout, &op)?;
    if request.len() > c.max_request_bytes {
        return Err(Failure::RequestTooLarge(request.len()));
    }
    let queued = Instant::now();
    if deadline.is_some_and(|d| d <= queued) {
        return Err(Failure::Budget);
    }
    // A request's deadline shortens both the wait and the parse; running past it is reported
    // as the request's budget, not as this source's limit.
    let queue_deadline = match deadline {
        Some(d) => d.min(queued + c.queue_timeout),
        None => queued + c.queue_timeout,
    };
    let slot = acquire(c, tenant, queue_deadline);
    metrics::queue_wait(queued.elapsed());
    let slot = match slot {
        Err(Failure::Busy) if deadline.is_some_and(|d| d <= Instant::now()) => {
            return Err(Failure::Budget)
        }
        s => s?,
    };
    start_reaper();
    let timeout = match deadline {
        Some(d) => c.timeout.min(d.saturating_duration_since(Instant::now())),
        None => c.timeout,
    };
    let budget_bound = timeout < c.timeout;
    if budget_bound {
        match encode(timeout, &op) {
            Ok(r) => request = r,
            Err(e) => {
                release(
                    tenant,
                    match slot {
                        Slot::Warm(h) => Some(h),
                        Slot::New => None,
                    },
                );
                return Err(e);
            }
        }
    }
    drop(op);
    let mut helper = match slot {
        Slot::Warm(h) => h,
        Slot::New => spawn_or_release(tenant)?,
    };

    // A warm helper may have died while idle; that is noticed when writing to it, and one fresh
    // helper is tried before anything was sent to a parser.
    if let Err(e) = write_frame(&mut helper.stdin, &request) {
        tracing::debug!("parse helper {} gone before a request: {e}", helper.pid);
        helper.discard();
        helper = spawn_or_release(tenant)?;
        if let Err(e) = write_frame(&mut helper.stdin, &request) {
            helper.discard();
            release(tenant, None);
            return Err(Failure::Io(e.to_string()));
        }
    }
    drop(request);

    let killed = Arc::new(AtomicU8::new(KILL_NONE));
    let watch_id = watchdog().watch(Watch {
        deadline: Instant::now() + timeout,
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
        Ok(_) | Err(_) if kill == KILL_TIMEOUT && budget_bound => Err(Failure::Budget),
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
        release(tenant, Some(helper));
    } else {
        helper.discard();
        release(tenant, None);
    }
    outcome
}

fn spawn_or_release(tenant: &Tenant) -> Result<Helper, Failure> {
    spawn().map_err(|e| {
        release(tenant, None);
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
                libc::SIGABRT => {
                    "aborted (the source nests too deeply, or parsing ran out of memory)".into()
                }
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
