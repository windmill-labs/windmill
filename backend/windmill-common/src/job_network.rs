//! Addresses jobs may not reach, for a worker whose own network position is more trusted than the
//! code it runs.
//!
//! `JOB_NETWORK_DENY` lists the refused ranges and `JOB_NETWORK_ALLOW` the exceptions. Processes
//! started for a job join a cgroup whose egress filter drops packets to a refused address, while
//! the worker itself stays outside it. Code that connects from the worker process on a job's
//! behalf is not covered by the filter and must go through [`JobNetworkPolicy::resolve`]. So must
//! an API server connecting to a database a user configured, which is why servers read the policy.
//! See `docs/job-network.md` for what is covered.

use std::net::{IpAddr, Ipv6Addr, SocketAddr};
use std::sync::OnceLock;

use ipnet::{IpNet, Ipv6Net};

pub const DENY_ENV: &str = "JOB_NETWORK_DENY";
pub const ALLOW_ENV: &str = "JOB_NETWORK_ALLOW";

/// Keeps every jump of the filter within reach of a 16-bit offset.
const MAX_ENTRIES: usize = 128;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Allowed {
    net: IpNet,
    port: Option<u16>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JobNetworkPolicy {
    deny: Vec<IpNet>,
    allow: Vec<Allowed>,
}

fn parse_net(s: &str) -> Option<IpNet> {
    let net = s
        .parse::<IpNet>()
        .ok()
        .or_else(|| s.parse::<IpAddr>().ok().map(IpNet::from))?
        .trunc();
    // Packets to an IPv4-mapped address are IPv4 ones.
    match net {
        IpNet::V6(v6) if v6.prefix_len() >= 96 => match v6.network().to_ipv4_mapped() {
            Some(v4) => IpNet::new(IpAddr::V4(v4), v6.prefix_len() - 96).ok(),
            None => Some(net),
        },
        _ => Some(net),
    }
}

fn loopback() -> [IpNet; 2] {
    let v4 = IpNet::new(IpAddr::from([127, 0, 0, 0]), 8);
    [
        v4.expect("a valid prefix"),
        IpNet::from(IpAddr::V6(Ipv6Addr::LOCALHOST)),
    ]
}

/// `net`, `net:port` or `[v6 net]:port`.
fn parse_allowed(s: &str) -> Option<Allowed> {
    if let Some(net) = parse_net(s) {
        return Some(Allowed { net, port: None });
    }
    let (net, port) = s.rsplit_once(':')?;
    let net = net
        .strip_prefix('[')
        .and_then(|n| n.strip_suffix(']'))
        .unwrap_or(net);
    Some(Allowed { net: parse_net(net)?, port: Some(port.parse().ok()?) })
}

fn entries(value: &str) -> impl Iterator<Item = &str> {
    value.split(',').map(str::trim).filter(|e| !e.is_empty())
}

/// An IPv4 address reached through an IPv6 one (mapped, or NAT64's well-known prefix).
fn embedded_v4(ip: &Ipv6Addr) -> Option<IpAddr> {
    if let Some(v4) = ip.to_ipv4_mapped() {
        return Some(IpAddr::V4(v4));
    }
    let o = ip.octets();
    (o[..12] == [0, 0x64, 0xff, 0x9b, 0, 0, 0, 0, 0, 0, 0, 0])
        .then(|| IpAddr::from([o[12], o[13], o[14], o[15]]))
}

/// `net` without `hole`.
fn subtract(net: &IpNet, hole: &IpNet) -> Vec<IpNet> {
    if hole.contains(net) {
        return vec![];
    }
    if !net.contains(hole) {
        return vec![*net];
    }
    net.subnets(net.prefix_len() + 1)
        .into_iter()
        .flatten()
        .flat_map(|half| subtract(&half, hole))
        .collect()
}

impl JobNetworkPolicy {
    /// `None` when nothing is refused. A malformed entry is an error: skipping it would leave
    /// reachable an address the operator meant to refuse. Loopback, where the jobs of a worker other
    /// than an agent find the Windmill API, is always an exception: refusing it is an error too.
    pub fn parse(deny: &str, allow: &str, nameservers: &[IpAddr]) -> Result<Option<Self>, String> {
        let deny = entries(deny)
            .map(|e| parse_net(e).ok_or_else(|| format!("{DENY_ENV}: invalid range {e:?}")))
            .collect::<Result<Vec<_>, _>>()?;
        let mut allow = entries(allow)
            .map(|e| parse_allowed(e).ok_or_else(|| format!("{ALLOW_ENV}: invalid entry {e:?}")))
            .collect::<Result<Vec<_>, _>>()?;
        if deny.is_empty() {
            return Ok(None);
        }
        if let Some(n) = deny
            .iter()
            .find(|n| loopback().iter().any(|l| l.contains(*n)))
        {
            return Err(format!(
                "{DENY_ENV}: jobs need loopback, {n} cannot be refused"
            ));
        }
        allow.extend(loopback().map(|net| Allowed { net, port: None }));
        allow.extend(
            nameservers
                .iter()
                .map(|ip| Allowed { net: IpNet::from(*ip), port: Some(53) }),
        );
        if deny.len() + allow.len() > MAX_ENTRIES {
            return Err(format!(
                "{DENY_ENV} and {ALLOW_ENV}: more than {MAX_ENTRIES} entries"
            ));
        }
        Ok(Some(Self { deny, allow }))
    }

    /// The refused ranges for a checker that knows no exceptions: what an exception frees on every
    /// port is left out, one limited to a port is not applied. IPv4 ranges come with the NAT64 form
    /// that reaches them; the checker must read an IPv4-mapped address as the IPv4 one.
    pub fn refused_ranges(&self) -> Vec<IpNet> {
        let mut nets = self.deny.clone();
        for a in self.allow.iter().filter(|a| a.port.is_none()) {
            nets = nets.iter().flat_map(|n| subtract(n, &a.net)).collect();
        }
        let nat64: Vec<IpNet> = nets
            .iter()
            .filter_map(|n| match n {
                IpNet::V4(v4) => {
                    let [a, b, c, d] = v4.network().octets();
                    let (hi, lo) = (u16::from_be_bytes([a, b]), u16::from_be_bytes([c, d]));
                    let ip = Ipv6Addr::new(0x64, 0xff9b, 0, 0, 0, 0, hi, lo);
                    Ipv6Net::new(ip, v4.prefix_len() + 96).ok().map(IpNet::V6)
                }
                IpNet::V6(_) => None,
            })
            .collect();
        nets.extend(nat64);
        nets
    }

    pub fn permits(&self, addr: &SocketAddr) -> bool {
        let embedded = match addr.ip() {
            IpAddr::V6(v6) => embedded_v4(&v6),
            IpAddr::V4(_) => None,
        };
        let within =
            |net: &IpNet| net.contains(&addr.ip()) || embedded.is_some_and(|ip| net.contains(&ip));
        self.allow
            .iter()
            .any(|a| within(&a.net) && a.port.map_or(true, |p| p == addr.port()))
            || !self.deny.iter().any(within)
    }

    /// The addresses of `host` a job may connect to. The caller must connect to one of these
    /// rather than to the name, which could resolve differently the second time.
    pub async fn resolve(&self, host: &str, port: u16) -> Result<Vec<SocketAddr>, String> {
        let literal = host
            .strip_prefix('[')
            .and_then(|h| h.strip_suffix(']'))
            .unwrap_or(host);
        let found: Vec<SocketAddr> = tokio::net::lookup_host((literal, port))
            .await
            .map_err(|e| format!("could not resolve {host}: {e}"))?
            .collect();
        let permitted: Vec<SocketAddr> = found.into_iter().filter(|a| self.permits(a)).collect();
        if permitted.is_empty() {
            return Err(format!("jobs may not connect to {host}:{port}"));
        }
        Ok(permitted)
    }
}

fn nameservers() -> Vec<IpAddr> {
    std::fs::read_to_string("/etc/resolv.conf")
        .unwrap_or_default()
        .lines()
        .filter_map(|l| l.trim().strip_prefix("nameserver"))
        .filter_map(|l| l.split_whitespace().next())
        .filter_map(|ip| {
            let parsed = ip.split('%').next().and_then(|ip| ip.parse().ok());
            if parsed.is_none() {
                tracing::warn!("Nameserver {ip} is not an address: jobs may not reach it");
            }
            parsed
        })
        .collect()
}

static POLICY: OnceLock<Option<JobNetworkPolicy>> = OnceLock::new();

/// The policy in force, `None` when jobs are not restricted or [`init`] has not run.
pub fn policy() -> Option<&'static JobNetworkPolicy> {
    POLICY.get().and_then(|p| p.as_ref())
}

/// Reads the policy and prepares its filter. Must succeed before the process runs a job: an
/// error means the restriction the operator asked for is not in place. With `runs_jobs` false a
/// filter that cannot be installed only logs, as API servers usually lack the privileges for it.
pub fn init(runs_jobs: bool) -> Result<(), String> {
    if POLICY.get().is_some() {
        return Ok(());
    }
    let var = |name| match std::env::var(name) {
        Err(std::env::VarError::NotUnicode(_)) => Err(format!("{name}: not valid UTF-8")),
        value => Ok(value.unwrap_or_default()),
    };
    let parsed = JobNetworkPolicy::parse(&var(DENY_ENV)?, &var(ALLOW_ENV)?, &nameservers())?;
    if let Some(policy) = &parsed {
        #[cfg(target_os = "linux")]
        let installed = linux::install(policy);
        #[cfg(not(target_os = "linux"))]
        let installed = Err::<(), _>(format!("{DENY_ENV} is only supported on Linux"));
        match installed {
            Ok(()) => tracing::info!("Jobs are refused the network ranges {:?}", policy.deny),
            Err(e) if runs_jobs => return Err(e),
            Err(e) => tracing::warn!(
                "Connections to user databases are refused the network ranges {:?}, parser \
                 processes are not: {e}",
                policy.deny
            ),
        }
    }
    let _ = POLICY.set(parsed);
    Ok(())
}

/// Moves the calling process into the restricted cgroup; a no-op when jobs are not restricted.
/// For a `pre_exec` hook: async-signal-safe.
#[cfg(target_os = "linux")]
pub fn enter() -> std::io::Result<()> {
    linux::enter()
}

/// Whether a command needs [`enter`]. A `pre_exec` hook costs the fast spawn path, so it is only
/// added when it does something.
#[cfg(target_os = "linux")]
pub fn is_restricted() -> bool {
    linux::PROCS.get().is_some()
}

/// Limits `config`, which connects to `host`, to the addresses a job may reach. The name stays in
/// `config` for TLS, each time with the address to dial.
pub async fn restrict_pg_config(
    config: &mut tokio_postgres::Config,
    host: &str,
    port: u16,
) -> Result<(), crate::error::Error> {
    let Some(policy) = policy() else {
        return Ok(());
    };
    let addrs = policy
        .resolve(host, port)
        .await
        .map_err(crate::error::Error::BadRequest)?;
    for (i, addr) in addrs.iter().enumerate() {
        if i > 0 {
            config.host(host).port(port);
        }
        config.hostaddr(addr.ip());
    }
    Ok(())
}

/// [`restrict_pg_config`] for a libpq program (`psql`, `pg_dump`) told to connect to `host`.
/// libpq wants one host per address, so the `--host` added here replaces the command's own.
pub async fn restrict_pg_cli(
    cmd: &mut tokio::process::Command,
    host: &str,
    port: u16,
) -> Result<(), crate::error::Error> {
    if let Some(policy) = policy() {
        let addrs = policy
            .resolve(host, port)
            .await
            .map_err(crate::error::Error::BadRequest)?;
        let ips: Vec<String> = addrs.iter().map(|a| a.ip().to_string()).collect();
        cmd.env("PGHOSTADDR", ips.join(","));
        cmd.arg("--host").arg(vec![host; ips.len()].join(","));
    }
    Ok(())
}

#[cfg(target_os = "linux")]
mod linux {
    use super::*;
    use nix::libc;
    use std::ffi::CString;
    use std::io::Error as IoError;
    use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
    use std::path::{Path, PathBuf};

    pub(super) static PROCS: OnceLock<CString> = OnceLock::new();

    pub(super) fn enter() -> std::io::Result<()> {
        match PROCS.get() {
            Some(procs) => join(procs),
            None => Ok(()),
        }
    }

    fn join(procs: &CString) -> std::io::Result<()> {
        // SAFETY: plain system calls on a NUL-terminated path that outlives them.
        unsafe {
            let fd = libc::open(procs.as_ptr(), libc::O_WRONLY | libc::O_CLOEXEC);
            if fd < 0 {
                return Err(IoError::last_os_error());
            }
            let written = libc::write(fd, b"0".as_ptr().cast(), 1);
            let err = IoError::last_os_error();
            libc::close(fd);
            if written == 1 {
                Ok(())
            } else {
                Err(err)
            }
        }
    }

    fn own_cgroup() -> Result<PathBuf, String> {
        let cgroups = std::fs::read_to_string("/proc/self/cgroup")
            .map_err(|e| format!("reading /proc/self/cgroup: {e}"))?;
        let path = cgroups
            .lines()
            .find_map(|l| l.strip_prefix("0::/"))
            .ok_or("restricting the network of jobs requires cgroup v2")?;
        Ok(Path::new("/sys/fs/cgroup").join(path))
    }

    pub(super) fn install(policy: &JobNetworkPolicy) -> Result<(), String> {
        let prefix = "windmill-jobs-";
        let parent = own_cgroup()?;
        // Left by a previous process of this container. One still in use refuses the removal.
        for entry in std::fs::read_dir(&parent).into_iter().flatten().flatten() {
            let name = entry.file_name();
            let owner = name.to_str().and_then(|n| n.strip_prefix(prefix));
            if owner.is_some_and(|pid| !Path::new("/proc").join(pid).exists()) {
                let _ = std::fs::remove_dir(entry.path());
            }
        }
        let dir = parent.join(format!("{prefix}{}", std::process::id()));
        std::fs::create_dir_all(&dir)
            .map_err(|e| format!("creating the cgroup {}: {e}", dir.display()))?;
        let cgroup = std::fs::File::open(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        let program = load(&super::filter::program(policy))?;
        attach(&cgroup, &program)?;
        let procs =
            CString::new(format!("{}/cgroup.procs", dir.display())).map_err(|e| e.to_string())?;
        verify(policy, &procs)?;
        let _ = PROCS.set(procs);
        Ok(())
    }

    const BPF_PROG_LOAD: libc::c_long = 5;
    const BPF_PROG_ATTACH: libc::c_long = 8;
    const BPF_PROG_TYPE_CGROUP_SKB: u32 = 8;
    const BPF_CGROUP_INET_EGRESS: u32 = 1;

    #[repr(C)]
    #[derive(Default)]
    struct LoadAttr {
        prog_type: u32,
        insn_cnt: u32,
        insns: u64,
        license: u64,
        log_level: u32,
        log_size: u32,
        log_buf: u64,
        kern_version: u32,
        prog_flags: u32,
        prog_name: [u8; 16],
        prog_ifindex: u32,
        expected_attach_type: u32,
    }

    #[repr(C)]
    #[derive(Default)]
    struct AttachAttr {
        target_fd: u32,
        attach_bpf_fd: u32,
        attach_type: u32,
        attach_flags: u32,
    }

    fn bpf<T>(cmd: libc::c_long, attr: &T) -> std::io::Result<libc::c_long> {
        // SAFETY: `attr` is a prefix of the kernel's `union bpf_attr`, which takes its size.
        let r = unsafe {
            libc::syscall(
                libc::SYS_bpf,
                cmd,
                attr as *const T,
                std::mem::size_of::<T>(),
            )
        };
        if r < 0 {
            Err(IoError::last_os_error())
        } else {
            Ok(r)
        }
    }

    fn load(insns: &[u64]) -> Result<OwnedFd, String> {
        let mut log = vec![0u8; 64 * 1024];
        let mut attr = LoadAttr {
            prog_type: BPF_PROG_TYPE_CGROUP_SKB,
            insn_cnt: insns.len() as u32,
            insns: insns.as_ptr() as u64,
            license: c"AGPL".as_ptr() as u64,
            expected_attach_type: BPF_CGROUP_INET_EGRESS,
            ..Default::default()
        };
        let fd = bpf(BPF_PROG_LOAD, &attr).or_else(|first| {
            attr.log_level = 1;
            attr.log_size = log.len() as u32;
            attr.log_buf = log.as_mut_ptr() as u64;
            bpf(BPF_PROG_LOAD, &attr).map_err(|_| first)
        });
        match fd {
            // SAFETY: a file descriptor the kernel just returned, owned by nobody else.
            Ok(fd) => Ok(unsafe { OwnedFd::from_raw_fd(fd as i32) }),
            Err(e) => {
                let log = String::from_utf8_lossy(&log);
                Err(format!(
                    "loading the network filter of jobs, which needs CAP_BPF and CAP_NET_ADMIN or \
                     a privileged container: {e} {}",
                    log.trim_end_matches('\0')
                ))
            }
        }
    }

    fn attach(cgroup: &std::fs::File, program: &OwnedFd) -> Result<(), String> {
        bpf(
            BPF_PROG_ATTACH,
            &AttachAttr {
                target_fd: cgroup.as_raw_fd() as u32,
                attach_bpf_fd: program.as_raw_fd() as u32,
                attach_type: BPF_CGROUP_INET_EGRESS,
                // Exclusive: nothing in a cgroup below this one may replace the filter.
                attach_flags: 0,
            },
        )
        .map(|_| ())
        .map_err(|e| format!("attaching the network filter of jobs: {e}"))
    }

    /// Sends a datagram to a refused address from inside the cgroup, and expects the filter to
    /// stop it.
    fn verify(policy: &JobNetworkPolicy, procs: &CString) -> Result<(), String> {
        const DISCARD_PORT: u16 = 9;
        let Some(target) = policy.deny.iter().find_map(|net| {
            let IpNet::V4(net) = net else { return None };
            let addr = net.hosts().next()?;
            (!policy.permits(&SocketAddr::from((addr, DISCARD_PORT)))).then_some(addr)
        }) else {
            tracing::warn!("No IPv4 range is refused: the network filter of jobs was not tested");
            return Ok(());
        };
        let dest = libc::sockaddr_in {
            sin_family: libc::AF_INET as libc::sa_family_t,
            sin_port: DISCARD_PORT.to_be(),
            sin_addr: libc::in_addr { s_addr: u32::from(target).to_be() },
            sin_zero: [0; 8],
        };
        // SAFETY: the child only makes system calls before `_exit`.
        let status = unsafe {
            let pid = libc::fork();
            if pid < 0 {
                return Err(format!("fork: {}", IoError::last_os_error()));
            }
            if pid == 0 {
                if let Err(e) = join(procs) {
                    libc::_exit(e.raw_os_error().unwrap_or(255));
                }
                let fd = libc::socket(libc::AF_INET, libc::SOCK_DGRAM, 0);
                let sent = libc::sendto(
                    fd,
                    b"0".as_ptr().cast(),
                    1,
                    0,
                    (&dest as *const libc::sockaddr_in).cast(),
                    std::mem::size_of_val(&dest) as libc::socklen_t,
                );
                let errno = *libc::__errno_location();
                // 250 and up are outside errno's range.
                libc::_exit(match errno {
                    _ if sent >= 0 => 250,
                    libc::EPERM => 251,
                    libc::ENETUNREACH | libc::EHOSTUNREACH | libc::EACCES | libc::EINVAL => 252,
                    e => e,
                });
            }
            let mut status = 0;
            while libc::waitpid(pid, &mut status, 0) < 0 {
                let e = IoError::last_os_error();
                if e.raw_os_error() != Some(libc::EINTR) {
                    return Err(format!("waitpid: {e}"));
                }
            }
            status
        };
        match libc::WIFEXITED(status).then(|| libc::WEXITSTATUS(status)) {
            Some(251) => Ok(()),
            Some(252) => {
                tracing::warn!(
                    "Cannot send to {target}: the network filter of jobs was not tested"
                );
                Ok(())
            }
            Some(250) => Err(format!("a job could still reach {target}")),
            other => Err(format!(
                "testing the network filter of jobs failed (status {other:?})"
            )),
        }
    }
}

/// The egress filter, as eBPF. Assembled here because its shape follows the policy and the worker
/// images carry no compiler.
#[cfg(target_os = "linux")]
mod filter {
    use super::*;
    use nix::libc;

    const R0: u8 = 0;
    const R1: u8 = 1;
    const R2: u8 = 2;
    const R3: u8 = 3;
    const R4: u8 = 4;
    const SKB: u8 = 6;
    const ADDR: u8 = 7;
    const PORT: u8 = 8;
    const FP: u8 = 10;

    const LDX_W: u8 = 0x61;
    const LDX_H: u8 = 0x69;
    const LDX_B: u8 = 0x71;
    const MOV_K: u8 = 0xb7;
    const MOV_X: u8 = 0xbf;
    const MOV32_X: u8 = 0xbc;
    const ADD_K: u8 = 0x07;
    const AND32_K: u8 = 0x54;
    const LSH_K: u8 = 0x67;
    const TO_BE: u8 = 0xdc;
    const JA: u8 = 0x05;
    const JEQ32_K: u8 = 0x16;
    const JNE32_K: u8 = 0x56;
    const CALL: u8 = 0x85;
    const EXIT: u8 = 0x95;
    const SKB_LOAD_BYTES: i32 = 26;

    /// `__sk_buff.protocol`
    const SKB_PROTOCOL: i16 = 16;
    const HEADER: i16 = -40;
    const PORT_BYTES: i16 = -48;

    #[derive(Clone, Copy)]
    struct Label(usize);

    #[derive(Default)]
    struct Asm {
        code: Vec<(u8, u8, u8, i16, i32)>,
        labels: Vec<Option<usize>>,
        jumps: Vec<(usize, Label)>,
    }

    impl Asm {
        fn op(&mut self, code: u8, dst: u8, src: u8, off: i16, imm: i32) {
            self.code.push((code, dst, src, off, imm));
        }
        fn label(&mut self) -> Label {
            self.labels.push(None);
            Label(self.labels.len() - 1)
        }
        fn place(&mut self, l: Label) {
            self.labels[l.0] = Some(self.code.len());
        }
        fn jump(&mut self, code: u8, reg: u8, imm: i32, to: Label) {
            self.jumps.push((self.code.len(), to));
            self.op(code, reg, 0, 0, imm);
        }
        /// Loads `len` bytes of the packet at `at` (+ the register `plus`) to the stack.
        fn load_bytes(&mut self, at: i32, plus: Option<u8>, to: i16, len: i32, fail: Label) {
            self.op(MOV_X, R1, SKB, 0, 0);
            match plus {
                Some(r) => {
                    self.op(MOV_X, R2, r, 0, 0);
                    self.op(ADD_K, R2, 0, 0, at);
                }
                None => self.op(MOV_K, R2, 0, 0, at),
            }
            self.op(MOV_X, R3, FP, 0, 0);
            self.op(ADD_K, R3, 0, 0, to as i32);
            self.op(MOV_K, R4, 0, 0, len);
            self.op(CALL, 0, 0, 0, SKB_LOAD_BYTES);
            self.jump(JNE32_K, R0, 0, fail);
        }
        /// Sets PORT to the destination port of a TCP or UDP packet and to 0 for any other, which
        /// matches no exception limited to a port. ADDR holds the offset of its header.
        fn load_port(&mut self, protocol_at: i16, fail: Label) {
            let (ports, done) = (self.label(), self.label());
            self.op(LDX_B, PORT, FP, HEADER + protocol_at, 0);
            self.jump(JEQ32_K, PORT, libc::IPPROTO_TCP, ports);
            self.jump(JEQ32_K, PORT, libc::IPPROTO_UDP, ports);
            self.op(MOV_K, PORT, 0, 0, 0);
            self.jump(JA, 0, 0, done);
            self.place(ports);
            self.load_bytes(2, Some(ADDR), PORT_BYTES, 2, fail);
            self.op(LDX_H, PORT, FP, PORT_BYTES, 0);
            self.op(TO_BE, PORT, 0, 0, 16);
            self.place(done);
        }
        /// Falls through when the destination, at `addr_at` of the header, is in `net`.
        fn match_net(&mut self, net: &[u8], prefix: u8, addr_at: i16, no: Label) {
            for (i, word) in net.chunks_exact(4).enumerate() {
                let bits = (prefix as u32).saturating_sub(32 * i as u32).min(32);
                if bits == 0 {
                    break;
                }
                let mask = u32::MAX << (32 - bits);
                let word = u32::from_be_bytes([word[0], word[1], word[2], word[3]]);
                self.op(LDX_W, R2, FP, HEADER + addr_at + 4 * i as i16, 0);
                self.op(TO_BE, R2, 0, 0, 32);
                self.op(MOV32_X, R2, R2, 0, 0);
                self.op(AND32_K, R2, 0, 0, mask as i32);
                self.jump(JNE32_K, R2, (word & mask) as i32, no);
            }
        }
        /// A rule matching every address ends the list: the verifier refuses unreachable code.
        fn rules(
            &mut self,
            allow: &[(Vec<u8>, u8, Option<u16>)],
            deny: &[(Vec<u8>, u8)],
            addr_at: i16,
            pass: Label,
            drop: Label,
        ) {
            for (net, prefix, port) in allow {
                let next = self.label();
                self.match_net(net, *prefix, addr_at, next);
                if let Some(port) = port {
                    self.jump(JNE32_K, PORT, *port as i32, next);
                }
                self.jump(JA, 0, 0, pass);
                if *prefix == 0 && port.is_none() {
                    return;
                }
                self.place(next);
            }
            for (net, prefix) in deny {
                let next = self.label();
                self.match_net(net, *prefix, addr_at, next);
                self.jump(JA, 0, 0, drop);
                if *prefix == 0 {
                    return;
                }
                self.place(next);
            }
            self.jump(JA, 0, 0, pass);
        }
        fn finish(mut self) -> Vec<u64> {
            for (at, to) in &self.jumps {
                let target = self.labels[to.0].expect("every label is placed");
                self.code[*at].3 = (target as isize - *at as isize - 1) as i16;
            }
            self.code
                .iter()
                .map(|(code, dst, src, off, imm)| {
                    let mut b = [0u8; 8];
                    b[0] = *code;
                    b[1] = if cfg!(target_endian = "little") {
                        dst | (src << 4)
                    } else {
                        (dst << 4) | src
                    };
                    b[2..4].copy_from_slice(&off.to_ne_bytes());
                    b[4..8].copy_from_slice(&imm.to_ne_bytes());
                    u64::from_ne_bytes(b)
                })
                .collect()
        }
    }

    fn octets(ip: IpAddr) -> Vec<u8> {
        match ip {
            IpAddr::V4(ip) => ip.octets().to_vec(),
            IpAddr::V6(ip) => ip.octets().to_vec(),
        }
    }

    /// The IPv6 range that reaches `net` through NAT64.
    fn nat64(net: &IpNet) -> Option<IpNet> {
        let IpNet::V4(v4) = net else { return None };
        let mut o = [0, 0x64, 0xff, 0x9b, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
        o[12..].copy_from_slice(&v4.network().octets());
        Ipv6Net::new(Ipv6Addr::from(o), 96 + v4.prefix_len())
            .ok()
            .map(IpNet::V6)
    }

    pub(super) fn program(policy: &JobNetworkPolicy) -> Vec<u64> {
        let is_v4 = |n: &IpNet| matches!(n, IpNet::V4(_));
        let allow = |v4: bool| -> Vec<_> {
            policy
                .allow
                .iter()
                .flat_map(|a| [Some(a.net), nat64(&a.net)].map(|n| n.map(|n| (n, a.port))))
                .flatten()
                .filter(|(n, _)| is_v4(n) == v4)
                .map(|(n, port)| (octets(n.network()), n.prefix_len(), port))
                .collect()
        };
        let deny = |v4: bool| -> Vec<_> {
            policy
                .deny
                .iter()
                .flat_map(|n| [Some(*n), nat64(n)])
                .flatten()
                .filter(|n| is_v4(n) == v4)
                .map(|n| (octets(n.network()), n.prefix_len()))
                .collect()
        };

        let mut a = Asm::default();
        let (v4, v6, pass, drop) = (a.label(), a.label(), a.label(), a.label());
        a.op(MOV_X, SKB, R1, 0, 0);
        a.op(LDX_W, ADDR, SKB, SKB_PROTOCOL, 0);
        a.jump(JEQ32_K, ADDR, 0x0800u16.to_be() as i32, v4);
        a.jump(JEQ32_K, ADDR, 0x86ddu16.to_be() as i32, v6);
        a.jump(JA, 0, 0, pass);

        a.place(v4);
        a.load_bytes(0, None, HEADER, 20, drop);
        // The header's length, which options set by the job can extend.
        a.op(LDX_B, ADDR, FP, HEADER, 0);
        a.op(AND32_K, ADDR, 0, 0, 0xf);
        a.op(LSH_K, ADDR, 0, 0, 2);
        a.load_port(9, drop);
        a.rules(&allow(true), &deny(true), 16, pass, drop);

        a.place(v6);
        a.load_bytes(0, None, HEADER, 40, drop);
        a.op(MOV_K, ADDR, 0, 0, 40);
        a.load_port(6, drop);
        a.rules(&allow(false), &deny(false), 24, pass, drop);

        a.place(pass);
        a.op(MOV_K, R0, 0, 0, 1);
        a.op(EXIT, 0, 0, 0, 0);
        a.place(drop);
        a.op(MOV_K, R0, 0, 0, 0);
        a.op(EXIT, 0, 0, 0, 0);
        a.finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn policy(deny: &str, allow: &str) -> JobNetworkPolicy {
        JobNetworkPolicy::parse(deny, allow, &["10.100.0.10".parse().unwrap()])
            .unwrap()
            .unwrap()
    }

    #[test]
    fn exceptions_win_over_refused_ranges() {
        let p = policy(
            "10.0.0.0/8, fc00::/7",
            "10.1.2.3:8000,10.9.0.0/16,[fd00::1]:80",
        );
        for (addr, permitted) in [
            ("10.2.0.5:5432", false),
            ("10.1.2.3:8000", true),
            ("10.1.2.3:5432", false),
            ("10.9.4.4:5432", true),
            ("10.100.0.10:53", true),
            ("10.100.0.10:443", false),
            ("93.184.215.14:5432", true),
            ("127.0.0.1:8000", true),
            ("[fd00::1]:80", true),
            ("[fd00::2]:80", false),
            ("[::ffff:10.2.0.5]:5432", false),
            ("[64:ff9b::a02:5]:5432", false),
        ] {
            assert_eq!(p.permits(&addr.parse().unwrap()), permitted, "{addr}");
        }
    }

    #[test]
    fn everything_but_exceptions_can_be_refused() {
        let p = policy("0.0.0.0/0,::/0", "93.184.215.14:443");
        for (addr, permitted) in [
            ("93.184.215.14:443", true),
            ("93.184.215.14:80", false),
            ("1.1.1.1:443", false),
            ("0.0.0.0:8000", false),
            ("127.0.0.1:8000", true),
            ("[::1]:8000", true),
            ("[2606:4700::1]:443", false),
        ] {
            assert_eq!(p.permits(&addr.parse().unwrap()), permitted, "{addr}");
        }
        assert!(JobNetworkPolicy::parse("127.0.0.1", "", &[]).is_err());
        assert!(JobNetworkPolicy::parse("::ffff:127.0.0.0/104", "", &[]).is_err());
    }

    /// The kernel refuses a program with unreachable code, so a worker would not start.
    #[cfg(target_os = "linux")]
    #[test]
    fn the_filter_has_no_unreachable_code() {
        for (deny, allow) in [
            ("10.0.0.0/8,fc00::/7", "10.1.2.3:80"),
            ("0.0.0.0/0,::/0", "10.0.0.0/8"),
            ("10.0.0.0/8", "0.0.0.0/0,::/0,10.0.0.1"),
            ("0.0.0.0/0,10.0.0.0/8", "0.0.0.0/0:443"),
        ] {
            let code = filter::program(&policy(deny, allow));
            let mut reached = vec![false; code.len()];
            let mut todo = vec![0usize];
            while let Some(at) = todo.pop() {
                if std::mem::replace(&mut reached[at], true) {
                    continue;
                }
                let b = code[at].to_ne_bytes();
                let target = (at as i64 + 1 + i16::from_ne_bytes([b[2], b[3]]) as i64) as usize;
                match b[0] {
                    0x95 => {}
                    0x05 => todo.push(target),
                    0x16 | 0x56 => todo.extend([at + 1, target]),
                    _ => todo.push(at + 1),
                }
            }
            assert!(reached.iter().all(|r| *r), "{deny} {allow}");
        }
    }

    #[test]
    fn refused_ranges_leave_out_whole_exceptions() {
        let p = policy("10.0.0.0/8", "10.128.0.0/9,10.0.0.1:80");
        let refused: Vec<String> = p.refused_ranges().iter().map(|n| n.to_string()).collect();
        assert_eq!(refused, ["10.0.0.0/9", "64:ff9b::a00:0/105"]);
    }

    #[test]
    fn a_malformed_entry_is_refused() {
        assert!(JobNetworkPolicy::parse("10.0.0.0/8,10.0.0", "", &[]).is_err());
        assert!(JobNetworkPolicy::parse("10.0.0.0/8", "10.0.0.1:http", &[]).is_err());
        assert_eq!(JobNetworkPolicy::parse(" ", "", &[]), Ok(None));
    }
}
