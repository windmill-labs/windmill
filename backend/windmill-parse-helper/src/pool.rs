//! Helper processes kept warm by the parent, the limits it enforces on each request, the share
//! of the pool each workspace may hold, and the watchdog that kills a helper past its limits.

use std::collections::{HashMap, VecDeque};
use std::io::{BufReader, ErrorKind};
use std::path::PathBuf;
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicU8, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock, RwLock};
use std::time::{Duration, Instant};

use crate::config::{config, forwarded_env, Config};
use crate::metrics;
use crate::ops::ParseOp;
use crate::protocol::{read_frame, write_frame, FrameTooLarge, FromHelper, Request, Response};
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

/// How fast a tenant's past helper time stops counting against it.
const USAGE_HALF_LIFE: Duration = Duration::from_secs(30);

/// Recent helper time past which a tenant leaves the reserve of the pool to others. An
/// ordinary parse takes milliseconds (the slowest hub script 10 ms), so this is hundreds of
/// them within a half-life, or one parse stopped at the time limit.
const HEAVY_USAGE_SECS: f64 = 2.0;

/// How long a source stopped at the time limit is refused without being parsed again.
const REMEMBER_STOPPED: Duration = Duration::from_secs(300);

/// Most sources remembered as stopped, per process.
const MAX_REMEMBERED: usize = 4096;

/// How fast the time of a parse stopped at the time limit stops counting against its tenant:
/// much slower than ordinary use, and kept after the tenant leaves the pool, so that a tenant
/// coming back after an idle spell does not come back with a clean record.
const LIMIT_HIT_HALF_LIFE: Duration = Duration::from_secs(300);

/// Parses of one account stopped at the time limit within [`REMEMBER_STOPPED`] past which its
/// next parses are refused until the oldest of them is that old.
const MAX_LIMIT_HITS: usize = 3;

/// Most tenants whose record is kept after they leave the pool.
const MAX_RECORDS: usize = 100_000;

/// How long a tenant with a parse that finished within the limit counts as known.
const KNOWN_FOR: Duration = Duration::from_secs(3600);

static EXE: OnceLock<PathBuf> = OnceLock::new();

pub(crate) fn enable(exe: PathBuf) {
    let _ = EXE.set(exe);
}

pub(crate) static CHILD_SETUP: OnceLock<fn() -> std::io::Result<()>> = OnceLock::new();

pub(crate) fn isolated() -> bool {
    EXE.get().is_some() && config().pool_size > 0
}

/// Why a request failed without an answer from the parser.
#[derive(Debug)]
pub(crate) enum Failure {
    /// The parse ran past its wall-clock limit and was stopped.
    Timeout(Duration),
    /// The same source ran past its wall-clock limit a short while ago and was not tried again.
    Remembered(Duration),
    /// The account's parses ran past the limit too often lately.
    Refused(Duration),
    Memory,
    Exited(Exit),
    /// No helper became free within the queue timeout.
    Busy,
    /// So many parses of the caller's share were already waiting that this one was not queued.
    QueueFull,
    /// The caller's time for all the parses of one request ran out.
    Budget,
    /// The operation's time ran out while it waited for values from its caller.
    HostTimeout(Duration),
    RequestTooLarge(TooLarge),
    ResponseTooLarge(TooLarge),
    Io(String),
}

/// How a helper ended while it held a request.
#[derive(Debug)]
pub(crate) struct Exit {
    pub(crate) how: String,
    /// Killed by the system rather than by its own failure on the source (`SIGKILL` that the
    /// watchdog did not send, usually the kernel reclaiming memory for the whole machine).
    pub(crate) by_system: bool,
}

impl Failure {
    /// What the caller is told: what happened and the limit, without the server settings that
    /// change it, which only the operator can set ([`Failure::detail`] names them in the log).
    pub(crate) fn message(&self, c: &Config) -> String {
        match self {
            Failure::Timeout(limit) => format!(
                "parsing took longer than {} s and was stopped",
                limit.as_secs_f64()
            ),
            Failure::Remembered(limit) => format!(
                "parsing this source took longer than {} s when it was tried less than {} min \
                 ago, so it was not parsed again",
                limit.as_secs_f64(),
                REMEMBER_STOPPED.as_secs() / 60
            ),
            Failure::Refused(limit) => format!(
                "{MAX_LIMIT_HITS} parses of this workspace's account took longer than {} s in the \
                 last {} min, so its parses are not run for a few minutes",
                limit.as_secs_f64(),
                REMEMBER_STOPPED.as_secs() / 60
            ),
            Failure::Memory => format!(
                "parsing used more than {} MiB of memory and was stopped",
                c.max_memory_bytes / (1024 * 1024)
            ),
            Failure::Exited(e) => {
                format!("the parser process {} while parsing this source; it was not parsed", e.how)
            }
            Failure::Busy => format!(
                "no parser process became free within {} s; try again in a moment",
                c.queue_timeout.as_secs()
            ),
            Failure::QueueFull => {
                "too many parses from this workspace's account are already waiting for a parser \
                 process; try again in a moment"
                    .to_string()
            }
            Failure::Budget => {
                "the time this request may spend parsing ran out before this parse finished"
                    .to_string()
            }
            Failure::HostTimeout(limit) => format!(
                "reading the values it uses took longer than the limit of {} s",
                limit.as_secs_f64()
            ),
            Failure::RequestTooLarge(t) => format!(
                "{} is {} bytes, over the limit of {} bytes",
                if t.extension { "the input with its values" } else { "the source to parse" },
                t.len,
                t.max
            ),
            Failure::ResponseTooLarge(t) => format!(
                "{} is {} bytes, over the limit of {} bytes",
                if t.extension { "the result" } else { "the parse result" },
                t.len,
                t.max
            ),
            Failure::Io(e) => format!("cannot reach the parser process: {e}"),
        }
    }

    /// [`Failure::message`] for an operation registered by the binary (an expression), where
    /// the parse-worded messages would mislead.
    pub(crate) fn message_for(&self, c: &Config, extension: bool) -> String {
        if !extension {
            return self.message(c);
        }
        match self {
            Failure::Memory => format!(
                "it used more than {} MiB of memory and was stopped",
                c.max_memory_bytes / (1024 * 1024)
            ),
            Failure::Exited(e) => format!("the process evaluating it {}", e.how),
            Failure::Busy => format!(
                "no process became free to evaluate it within {} s; try again in a moment",
                c.queue_timeout.as_secs()
            ),
            Failure::QueueFull => "too many evaluations and parses from this workspace's \
                                   account are already waiting; try again in a moment"
                .to_string(),
            Failure::Refused(_) => format!(
                "{MAX_LIMIT_HITS} evaluations or parses of this workspace's account were stopped \
                 at their time limit in the last {} min, so they are not run for a few minutes",
                REMEMBER_STOPPED.as_secs() / 60
            ),
            _ => self.message(c),
        }
    }

    /// [`Failure::message`] with the setting that raises the limit, for the server log.
    pub(crate) fn detail(&self, c: &Config) -> String {
        use crate::config::*;
        let setting = match self {
            Failure::Timeout(_) | Failure::Remembered(_) | Failure::Refused(_) => TIMEOUT_ENV,
            Failure::Memory => MAX_MEMORY_ENV,
            Failure::Busy | Failure::QueueFull => POOL_SIZE_ENV,
            Failure::RequestTooLarge(t) | Failure::ResponseTooLarge(t) if t.extension => {
                MAX_EXPRESSION_ENV
            }
            Failure::RequestTooLarge(_) => MAX_REQUEST_ENV,
            Failure::ResponseTooLarge(_) => MAX_RESPONSE_ENV,
            Failure::Exited(_) | Failure::Budget | Failure::HostTimeout(_) | Failure::Io(_) => {
                return self.message(c);
            }
        };
        format!("{} (set by {setting})", self.message(c))
    }

    /// Whether the same source could parse when tried again, so that a caller must not keep
    /// the failure for good: the pool was busy, the request ran out of time for other parses,
    /// a helper could not be reached, the clock stopped it (wall-clock time depends on the
    /// machine's load), or the system killed its process. Only a parser's own refusal, its
    /// memory limit and its own crash are what this source does to a parser every time.
    pub(crate) fn is_transient(&self) -> bool {
        match self {
            Failure::Busy
            | Failure::QueueFull
            | Failure::Budget
            | Failure::HostTimeout(_)
            | Failure::Io(_)
            | Failure::Timeout(_)
            | Failure::Remembered(_)
            | Failure::Refused(_) => true,
            Failure::Exited(e) => e.by_system,
            Failure::Memory | Failure::RequestTooLarge(_) | Failure::ResponseTooLarge(_) => false,
        }
    }

    fn metric(&self) -> &'static str {
        match self {
            Failure::Timeout(_) => "timeout",
            Failure::Remembered(_) => "remembered",
            Failure::Refused(_) => "refused",
            Failure::Memory => "memory",
            Failure::Exited(_) => "exited",
            Failure::Busy => "busy",
            Failure::QueueFull => "queue_full",
            Failure::Budget => "budget",
            Failure::HostTimeout(_) => "host_timeout",
            Failure::RequestTooLarge(_) | Failure::ResponseTooLarge(_) => "too_large",
            Failure::Io(_) => "io",
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct TooLarge {
    pub(crate) len: usize,
    pub(crate) max: usize,
    /// For an operation registered by the binary, which has its own limit.
    pub(crate) extension: bool,
}

/// Most bytes of a request for `op`, and of its answer.
fn size_limits(c: &Config, op: &ParseOp) -> (usize, usize, bool) {
    match op {
        ParseOp::Extension { .. } => (c.max_expression_bytes, c.max_expression_bytes, true),
        _ => (c.max_request_bytes, c.max_response_bytes, false),
    }
}

const KILL_NONE: u8 = 0;
const KILL_TIMEOUT: u8 = 1;
const KILL_MEMORY: u8 = 2;
/// The deadline passed while the helper was waiting for a value from its parent.
const KILL_HOST: u8 = 3;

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

/// Who a parse is charged to: the account that pays for its workspace (see
/// [`set_workspace_payers`]), the workspace itself when no account is known for it, or one
/// bucket shared by every parse that names no workspace.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Tenant {
    Payer(Arc<str>),
    Unattributed,
}

fn payers() -> &'static RwLock<Arc<HashMap<String, Arc<str>>>> {
    static PAYERS: OnceLock<RwLock<Arc<HashMap<String, Arc<str>>>>> = OnceLock::new();
    PAYERS.get_or_init(Default::default)
}

/// Sets, for each workspace, the account its parses are charged to, replacing the previous
/// map. Workspaces of one account then share one part of the pool, so opening more
/// workspaces does not give an account more of it.
pub fn set_workspace_payers(map: HashMap<String, String>) {
    let map = map
        .into_iter()
        .map(|(w, p)| (w, Arc::from(format!("account:{p}"))))
        .collect();
    *payers().write().unwrap_or_else(|e| e.into_inner()) = Arc::new(map);
}

/// The tenant of workspaces not yet attributed to an account: shared by workspaces of many
/// accounts, so never refused for its stops.
const NEW_WORKSPACES: &str = "new-workspaces";

/// Starts the error of an operation that stopped itself at its time limit, followed by the
/// limit in milliseconds.
pub const EXTENSION_TIME_LIMIT: &str = "\u{0}time-limit:";

fn groups_by_account() -> bool {
    !payers().read().unwrap_or_else(|e| e.into_inner()).is_empty()
}

pub(crate) fn tenant_of(workspace: Option<&str>) -> Tenant {
    match workspace {
        None => Tenant::Unattributed,
        Some(w) => {
            let map = payers().read().unwrap_or_else(|e| e.into_inner()).clone();
            match map.get(w) {
                Some(p) => Tenant::Payer(p.clone()),
                // Created since the map was read: one tenant for all of them, so that creating
                // workspaces does not make new tenants.
                None if !map.is_empty() => Tenant::Payer(Arc::from(NEW_WORKSPACES)),
                None => Tenant::Payer(Arc::from(format!("workspace:{w}"))),
            }
        }
    }
}

struct TenantState {
    /// When each of the tenant's parses now holding a helper started.
    running: Vec<Instant>,
    /// Waiters, by id, in arrival order.
    queue: VecDeque<u64>,
    last_seen: Instant,
    /// Helper time used by finished parses, in seconds, halved every [`USAGE_HALF_LIFE`] since
    /// `used_at`.
    used: f64,
    used_at: Instant,
    record: Record,
}

/// What the pool keeps of a tenant after it leaves.
#[derive(Clone, Default)]
struct Record {
    /// Time of parses stopped at the limit, in seconds, halved every [`LIMIT_HIT_HALF_LIFE`]
    /// since `penalty_at`.
    penalty: f64,
    penalty_at: Option<Instant>,
    /// When its parses were stopped at the time limit, within [`REMEMBER_STOPPED`].
    hits: VecDeque<Instant>,
    /// Until when it counts as known, having had a parse finish within the limit.
    known_until: Option<Instant>,
}

fn halved(value: f64, since: Option<Instant>, half_life: Duration, now: Instant) -> f64 {
    let Some(since) = since else {
        return value;
    };
    let age = now.saturating_duration_since(since).as_secs_f64();
    value * 0.5f64.powf(age / half_life.as_secs_f64())
}

impl Record {
    fn penalty(&self, now: Instant) -> f64 {
        halved(self.penalty, self.penalty_at, LIMIT_HIT_HALF_LIFE, now)
    }

    fn is_known(&self, now: Instant) -> bool {
        self.known_until.is_some_and(|u| u > now)
    }

    fn recent_hits(&mut self, now: Instant) -> usize {
        while self.hits.front().is_some_and(|h| now.duration_since(*h) >= REMEMBER_STOPPED) {
            self.hits.pop_front();
        }
        self.hits.len()
    }

    fn worth_keeping(&mut self, now: Instant) -> bool {
        self.penalty(now) > 0.01 || self.recent_hits(now) > 0 || self.is_known(now)
    }
}

impl TenantState {
    /// A tenant entering the pool starts at `start` usage, so that it is not served ahead of
    /// those already there for having no history.
    fn new(now: Instant, start: f64, record: Record) -> Self {
        TenantState {
            running: Vec::new(),
            queue: VecDeque::new(),
            last_seen: now,
            used: start,
            used_at: now,
            record,
        }
    }

    fn decayed(&self, now: Instant) -> f64 {
        halved(self.used, Some(self.used_at), USAGE_HALF_LIFE, now)
    }

    /// Helper time used recently, the parses still running and those stopped at the limit
    /// included.
    fn usage(&self, now: Instant) -> f64 {
        self.decayed(now)
            + self.record.penalty(now)
            + self
                .running
                .iter()
                .map(|s| now.saturating_duration_since(*s).as_secs_f64())
                .sum::<f64>()
    }

    /// Heavy tenants together leave the reserve to the others. A tenant without a parse that
    /// finished within the limit lately counts as one, so tenants new to the pool cannot hold
    /// every helper between them.
    fn is_heavy(&self, now: Instant) -> bool {
        self.usage(now) > HEAVY_USAGE_SECS || !self.record.is_known(now)
    }
}

struct State {
    /// Idle helpers with when they became idle, the most recently used last.
    idle: Vec<(Helper, Instant)>,
    live: usize,
    tenants: HashMap<Tenant, TenantState>,
    /// What is kept of tenants that left the pool.
    records: HashMap<Tenant, Record>,
    /// Helpers handed to a waiter that has not woken up yet, by waiter id.
    grants: HashMap<u64, (Slot, Instant)>,
    wakers: HashMap<u64, Arc<Condvar>>,
    next_waiter: u64,
}

/// How much of the pool each tenant may hold while others are active.
///
/// A tenant alone in the pool may use every helper. Once others have parsed within
/// [`ACTIVE_WINDOW`], each is guaranteed an equal part of the pool and of the queue; parses
/// that name no workspace share a smaller part. Free helpers go to the waiting tenant that
/// used the least helper time lately, so one whose parses run to the time limit waits behind
/// those whose parses take milliseconds. Tenants past [`HEAVY_USAGE_SECS`] together leave
/// `reserve` helpers to the others, so an ordinary parse finds one free however many slow
/// parses are submitted.
struct Shares {
    helpers: usize,
    unattributed_helpers: usize,
    reserve: usize,
    queue: usize,
}

impl State {
    fn free(&self, c: &Config) -> usize {
        self.idle.len() + c.pool_size.saturating_sub(self.live)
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
        let mut left = Vec::new();
        self.tenants.retain(|k, t| {
            let active = !t.running.is_empty()
                || !t.queue.is_empty()
                || now.duration_since(t.last_seen) < ACTIVE_WINDOW;
            if !active {
                left.push((k.clone(), std::mem::take(&mut t.record)));
            }
            active
        });
        for (k, mut r) in left {
            if r.worth_keeping(now) {
                self.records.insert(k, r);
            }
        }
        if self.records.len() > MAX_RECORDS {
            self.records.retain(|_, r| r.worth_keeping(now));
        }
    }

    fn recent_hits(&mut self, tenant: &Tenant, now: Instant) -> usize {
        match self.tenants.get_mut(tenant) {
            Some(t) => t.record.recent_hits(now),
            None => self.records.get_mut(tenant).map_or(0, |r| r.recent_hits(now)),
        }
    }

    /// Adds `tenant` to the pool if it is not in it, at the median usage of those in it.
    fn enter(&mut self, tenant: &Tenant, now: Instant) {
        if !self.tenants.contains_key(tenant) {
            let mut usages: Vec<f64> = self.tenants.values().map(|t| t.decayed(now)).collect();
            usages.sort_by(f64::total_cmp);
            let start = usages.get(usages.len() / 2).copied().unwrap_or(0.0);
            let record = self.records.remove(tenant).unwrap_or_default();
            self.tenants.insert(tenant.clone(), TenantState::new(now, start, record));
        }
        self.tenants.get_mut(tenant).expect("inserted above").last_seen = now;
    }

    fn shares(&self, c: &Config) -> Shares {
        let max_waiting = c.pool_size.saturating_mul(64);
        let active = self.tenants.len();
        if active <= 1 || c.pool_size <= 1 {
            return Shares {
                helpers: c.pool_size,
                unattributed_helpers: c.pool_size,
                reserve: 0,
                queue: max_waiting,
            };
        }
        let small = (c.pool_size / 4).max(1);
        let queue = (max_waiting / active).max(1);
        // Workspace-less parses come with ordinary jobs, so they neither halve one account's
        // part of the pool nor make it leave a reserve: an instance with one account uses
        // every helper, and those parses take the next one to come free.
        let payers = self
            .tenants
            .keys()
            .filter(|t| matches!(t, Tenant::Payer(_)))
            .count();
        if payers <= 1 {
            return Shares { helpers: c.pool_size, unattributed_helpers: small, reserve: 0, queue };
        }
        let helpers = c.pool_size.div_ceil(payers).clamp(1, c.pool_size - 1);
        Shares { helpers, unattributed_helpers: helpers.min(small), reserve: small, queue }
    }

    fn share_of(shares: &Shares, tenant: &Tenant) -> usize {
        match tenant {
            Tenant::Unattributed => shares.unattributed_helpers,
            Tenant::Payer(_) => shares.helpers,
        }
    }

    /// Hands free helpers to waiters, the least used tenant first, while each stays within its
    /// share (or past it, while two helpers are free and no one under their share waits) and
    /// heavy tenants leave the reserve.
    fn dispatch(&mut self, c: &Config) {
        let now = Instant::now();
        while self.free(c) > 0 {
            let shares = self.shares(c);
            let heavy_running: usize = self
                .tenants
                .values()
                .filter(|t| t.is_heavy(now))
                .map(|t| t.running.len())
                .sum();
            let under_share_waiting = self.tenants.iter().any(|(k, t)| {
                !t.queue.is_empty() && t.running.len() < Self::share_of(&shares, k)
            });
            let free = self.free(c);
            let pick = self
                .tenants
                .iter()
                .filter(|(_, t)| !t.queue.is_empty())
                .filter(|(k, t)| {
                    let share = Self::share_of(&shares, k);
                    let within = t.running.len() < share
                        || (share < c.pool_size && free > 1 && !under_share_waiting);
                    within
                        && !(t.is_heavy(now)
                            && heavy_running + shares.reserve >= c.pool_size)
                })
                .min_by(|(_, a), (_, b)| {
                    a.usage(now)
                        .total_cmp(&b.usage(now))
                        .then(a.queue.front().cmp(&b.queue.front()))
                })
                .map(|(k, _)| k.clone());
            let Some(tenant) = pick else {
                break;
            };
            let t = self.tenants.get_mut(&tenant).expect("picked above");
            let id = t.queue.pop_front().expect("picked with a waiter");
            t.running.push(now);
            let slot = self.take_free(c).expect("a free helper was checked for");
            self.grants.insert(id, (slot, now));
            if let Some(waker) = self.wakers.get(&id) {
                waker.notify_one();
            }
        }
    }

    fn leave_queue(&mut self, tenant: &Tenant, id: u64) {
        self.wakers.remove(&id);
        if let Some(t) = self.tenants.get_mut(tenant) {
            t.queue.retain(|w| *w != id);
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
            tenants: HashMap::new(),
            records: HashMap::new(),
            grants: HashMap::new(),
            wakers: HashMap::new(),
            next_waiter: 0,
        }),
    })
}

fn lock_state() -> MutexGuard<'static, State> {
    pool().state.lock().unwrap_or_else(|e| e.into_inner())
}

/// Waits for a helper the tenant may use until `deadline`. Returns the helper and when the
/// tenant started being charged for it.
fn acquire(c: &Config, tenant: &Tenant, deadline: Instant) -> Result<(Slot, Instant), Failure> {
    let mut st = lock_state();
    let now = Instant::now();
    st.forget_inactive(now);
    // Only where workspaces are grouped by account, which is where they belong to many
    // organizations; refused before it enters the pool, so that it does not lower the others'
    // share.
    if matches!(tenant, Tenant::Payer(p) if &**p != NEW_WORKSPACES)
        && groups_by_account()
        && st.recent_hits(tenant, now) >= MAX_LIMIT_HITS
    {
        return Err(Failure::Refused(c.timeout));
    }
    st.enter(tenant, now);
    let shares = st.shares(c);
    let t = st.tenants.get(tenant).expect("inserted above");
    // Only a tenant past its own share of the queue is refused, so others filling the queue
    // cannot refuse its parses; one with nothing queued always gets a place.
    if !t.queue.is_empty() && t.queue.len() >= shares.queue {
        return Err(Failure::QueueFull);
    }

    let id = st.next_waiter;
    st.next_waiter += 1;
    let waker = Arc::new(Condvar::new());
    st.wakers.insert(id, waker.clone());
    st.tenants
        .get_mut(tenant)
        .expect("inserted above")
        .queue
        .push_back(id);
    st.dispatch(c);
    loop {
        if let Some(granted) = st.grants.remove(&id) {
            st.wakers.remove(&id);
            return Ok(granted);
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

/// How a parse that held a helper ended, for its tenant's record.
#[derive(Clone, Copy, PartialEq)]
enum Ended {
    /// Within the limit.
    Finished,
    /// At the time limit.
    LimitHit,
    Other,
}

/// Gives the helper back and charges the tenant for the time it held it since `started`.
fn release(tenant: &Tenant, started: Instant, helper: Option<Helper>, ended: Ended) {
    let c = config();
    let mut st = lock_state();
    let now = Instant::now();
    if let Some(t) = st.tenants.get_mut(tenant) {
        if let Some(i) = t.running.iter().position(|s| *s == started) {
            t.running.swap_remove(i);
        } else {
            t.running.pop();
        }
        let held = now.saturating_duration_since(started).as_secs_f64();
        if ended == Ended::LimitHit {
            t.record.penalty = t.record.penalty(now) + held;
            t.record.penalty_at = Some(now);
            t.record.hits.push_back(now);
        } else {
            t.used = t.decayed(now) + held;
            t.used_at = now;
        }
        if ended == Ended::Finished {
            t.record.known_until = Some(now + KNOWN_FOR);
        }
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

/// What a caller adds to a request beyond the operation.
#[derive(Default)]
pub(crate) struct CallOpts<'a> {
    /// The wall-clock limit of this operation, in place of the parse timeout.
    pub(crate) limit: Option<Duration>,
    /// Answers the values the helper asks for while it runs (`kind`, `argument`).
    pub(crate) host: Option<&'a mut (dyn FnMut(&str, &str) -> String + Send)>,
}

/// Sends `op` to a helper and returns its answer, within the limits of [`config`] and, when
/// given, before `deadline`.
pub(crate) fn call(
    op: ParseOp,
    ctx: &ParseCtx<'_>,
    deadline: Option<Instant>,
    opts: CallOpts<'_>,
) -> Result<Response, Failure> {
    let c = config();
    let op_name = op.name();
    let input_len = op.input_len();
    let tenant = tenant_of(ctx.workspace);
    let outcome = call_as(c, &tenant, op, deadline, opts);
    match &outcome {
        Ok(_) => metrics::outcome("ok"),
        Err(f) => {
            metrics::outcome(f.metric());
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

/// Sources stopped at the time limit lately, by hash of the request, with when each may be
/// tried again.
fn stopped_sources() -> &'static Mutex<HashMap<u64, Instant>> {
    static STOPPED: OnceLock<Mutex<HashMap<u64, Instant>>> = OnceLock::new();
    STOPPED.get_or_init(Default::default)
}

fn request_hash(request: &[u8]) -> u64 {
    use std::hash::BuildHasher;
    static KEYS: OnceLock<std::collections::hash_map::RandomState> = OnceLock::new();
    KEYS.get_or_init(Default::default).hash_one(request)
}

fn was_stopped(hash: u64) -> bool {
    let mut stopped = stopped_sources().lock().unwrap_or_else(|e| e.into_inner());
    match stopped.get(&hash) {
        Some(until) if *until > Instant::now() => true,
        Some(_) => {
            stopped.remove(&hash);
            false
        }
        None => false,
    }
}

fn remember_stopped(hash: u64) {
    let now = Instant::now();
    let mut stopped = stopped_sources().lock().unwrap_or_else(|e| e.into_inner());
    if stopped.len() >= MAX_REMEMBERED {
        stopped.retain(|_, until| *until > now);
    }
    if stopped.len() >= MAX_REMEMBERED {
        if let Some(oldest) = stopped.iter().min_by_key(|(_, u)| **u).map(|(k, _)| *k) {
            stopped.remove(&oldest);
        }
    }
    stopped.insert(hash, now + REMEMBER_STOPPED);
}

fn call_as(
    c: &Config,
    tenant: &Tenant,
    op: ParseOp,
    deadline: Option<Instant>,
    mut opts: CallOpts<'_>,
) -> Result<Response, Failure> {
    let limit = opts.limit.unwrap_or(c.timeout);
    let encode = |timeout: Duration, op: &ParseOp| {
        serde_json::to_vec(&Request { timeout_ms: timeout.as_millis() as u64, op })
            .map_err(|e| Failure::Io(e.to_string()))
    };
    let mut request = encode(limit, &op)?;
    let (max_request, max_response, extension) = size_limits(c, &op);
    if request.len() > max_request {
        return Err(Failure::RequestTooLarge(TooLarge {
            len: request.len(),
            max: max_request,
            extension,
        }));
    }
    let hash = request_hash(&request);
    if was_stopped(hash) {
        return Err(Failure::Remembered(limit));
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
    let acquired = acquire(c, tenant, queue_deadline);
    metrics::queue_wait(queued.elapsed());
    let (slot, started) = match acquired {
        Err(Failure::Busy) if deadline.is_some_and(|d| d <= Instant::now()) => {
            return Err(Failure::Budget)
        }
        s => s?,
    };
    start_reaper();
    let timeout = match deadline {
        Some(d) => limit.min(d.saturating_duration_since(Instant::now())),
        None => limit,
    };
    let budget_bound = timeout < limit;
    if budget_bound {
        match encode(timeout, &op) {
            Ok(r) => request = r,
            Err(e) => {
                release(
                    tenant,
                    started,
                    match slot {
                        Slot::Warm(h) => Some(h),
                        Slot::New => None,
                    },
                    Ended::Other,
                );
                return Err(e);
            }
        }
    }
    drop(op);
    let mut helper = match slot {
        Slot::Warm(h) => h,
        Slot::New => spawn_or_release(tenant, started)?,
    };

    // A warm helper may have died while idle; that is noticed when writing to it, and one fresh
    // helper is tried before anything was sent to a parser.
    if let Err(e) = write_frame(&mut helper.stdin, &request) {
        tracing::debug!("parse helper {} gone before a request: {e}", helper.pid);
        helper.discard();
        helper = spawn_or_release(tenant, started)?;
        if let Err(e) = write_frame(&mut helper.stdin, &request) {
            helper.discard();
            release(tenant, started, None, Ended::Other);
            return Err(Failure::Io(e.to_string()));
        }
    }
    drop(request);

    let killed = Arc::new(AtomicU8::new(KILL_NONE));
    let in_host = Arc::new(AtomicBool::new(false));
    let watch_id = watchdog().watch(Watch {
        deadline: Instant::now() + timeout,
        child: helper.child.clone(),
        pid: helper.pid,
        max_rss: c.max_memory_bytes,
        killed: killed.clone(),
        in_host: in_host.clone(),
    });
    let mut asked_host = false;
    let read = loop {
        let frame = read_frame(&mut helper.stdout, max_response);
        let Ok(Some(bytes)) = &frame else {
            break frame;
        };
        if !bytes.starts_with(FromHelper::HOST_TAG) {
            break frame;
        }
        let call = match serde_json::from_slice::<FromHelper>(bytes) {
            Ok(FromHelper::Host { kind, arg }) => (kind, arg),
            Err(_) => break frame,
        };
        // While the helper waits for a value it uses no time of its own: a deadline passing
        // now is the host's, not the operation's.
        asked_host = true;
        in_host.store(true, Ordering::SeqCst);
        let answer = match opts.host.as_mut() {
            Some(host) => host(&call.0, &call.1),
            None => String::new(),
        };
        in_host.store(false, Ordering::SeqCst);
        let written = serde_json::to_vec(&answer)
            .map_err(std::io::Error::other)
            .and_then(|b| write_frame(&mut helper.stdin, &b));
        if let Err(e) = written {
            break Err(e);
        }
    };
    watchdog().unwatch(watch_id);
    helper.served += 1;

    let kill = killed.load(Ordering::SeqCst);
    let outcome = match read {
        Ok(Some(bytes)) if kill == KILL_NONE => serde_json::from_slice::<Response>(&bytes)
            .map_err(|e| Failure::Io(format!("malformed answer from the parser process: {e}"))),
        Ok(_) | Err(_) if kill == KILL_TIMEOUT && budget_bound => Err(Failure::Budget),
        Ok(_) | Err(_) if kill == KILL_HOST => Err(Failure::HostTimeout(timeout)),
        Ok(_) | Err(_) if kill == KILL_TIMEOUT => Err(Failure::Timeout(limit)),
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
            Err(Failure::ResponseTooLarge(TooLarge { len, max: max_response, extension }))
        }
        Ok(_) | Err(_) => match exit_of(&helper) {
            ExitOf::SelfTimeout => Err(Failure::Timeout(limit)),
            ExitOf::Exit(e) => Err(Failure::Exited(e)),
        },
    };
    // Each run to the limit is of a different source, the same one being refused for a while;
    // not one that read values from its caller, which may differ the next time.
    let stopped_itself = matches!(&outcome, Ok(Err(chain))
        if chain.first().is_some_and(|m| m.starts_with(EXTENSION_TIME_LIMIT)));
    let ended = match &outcome {
        Ok(_) if !stopped_itself => Ended::Finished,
        Ok(_) | Err(Failure::Timeout(_)) => {
            if !asked_host {
                remember_stopped(hash);
            }
            Ended::LimitHit
        }
        Err(_) => Ended::Other,
    };

    let reusable = outcome.is_ok()
        && kill == KILL_NONE
        && helper.served < MAX_REQUESTS_PER_HELPER
        && !rss_over(helper.pid, c.max_memory_bytes / 2);
    if reusable {
        release(tenant, started, Some(helper), ended);
    } else {
        helper.discard();
        release(tenant, started, None, ended);
    }
    outcome
}

fn spawn_or_release(tenant: &Tenant, started: Instant) -> Result<Helper, Failure> {
    spawn().map_err(|e| {
        release(tenant, started, None, Ended::Other);
        Failure::Io(format!("cannot start a parser process: {e}"))
    })
}

enum ExitOf {
    /// The helper stopped itself past its own deadline.
    SelfTimeout,
    Exit(Exit),
}

fn exit_of(helper: &Helper) -> ExitOf {
    let exit = |how: &str, by_system: bool| ExitOf::Exit(Exit { how: how.into(), by_system });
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
        return exit("stopped answering", true);
    };
    #[cfg(unix)]
    {
        use std::os::unix::process::ExitStatusExt;
        if let Some(sig) = status.signal() {
            return match sig {
                libc::SIGABRT => exit(
                    "aborted (the source nests too deeply, or parsing ran out of memory)",
                    false,
                ),
                // The watchdog's own kills are told apart above; this one came from elsewhere,
                // usually the kernel freeing memory for the whole machine.
                libc::SIGKILL => exit("was stopped by the system (usually low memory)", true),
                libc::SIGSEGV => exit("crashed", false),
                s => exit(&format!("ended on signal {s}"), true),
            };
        }
    }
    if status.code() == Some(crate::helper::SELF_TIMEOUT_EXIT) {
        return ExitOf::SelfTimeout;
    }
    exit(&format!("exited ({status})"), false)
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
            if let Some(setup) = CHILD_SETUP.get() {
                cmd.pre_exec(setup);
            }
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
    in_host: Arc<AtomicBool>,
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
                let reason = if now >= w.deadline && w.in_host.load(Ordering::SeqCst) {
                    KILL_HOST
                } else if now >= w.deadline {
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
