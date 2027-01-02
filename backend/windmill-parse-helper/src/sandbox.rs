//! What a helper gives up before it reads a request.

use crate::config::Config;

#[derive(Clone, Copy)]
pub(crate) struct Limits {
    #[cfg(target_os = "linux")]
    address_space: u64,
}

impl Limits {
    pub(crate) fn for_config(_c: &Config) -> Limits {
        Limits {
            // The parent watches the resident size and kills at the configured limit; this is
            // the kernel's ceiling behind it, set well above that so that what the process only
            // reserves (the binary, allocator arenas, a parser thread's stack sized for the
            // deepest source accepted) does not reach it.
            #[cfg(target_os = "linux")]
            address_space: {
                const DEBUG_FACTOR: u64 = if cfg!(debug_assertions) { 4 } else { 1 };
                let parser_stack = (windmill_parser::max_parser_stack() as u64)
                    .saturating_mul(DEBUG_FACTOR)
                    .saturating_add(windmill_parser::MIN_PARSER_STACK_BYTES as u64);
                _c.max_memory_bytes
                    .saturating_mul(2)
                    .saturating_add(parser_stack)
                    .saturating_add(BASE_ADDRESS_SPACE)
            },
        }
    }
}

/// An idle helper maps about 350 MiB (a debug build, most of it the binary); this leaves room for
/// allocator arenas and larger builds.
#[cfg(target_os = "linux")]
const BASE_ADDRESS_SPACE: u64 = 8 * 1024 * 1024 * 1024;

/// Runs in the forked child, between fork and exec, so it may only make async-signal-safe calls.
pub(crate) fn in_child(_parent: libc::pid_t, _limits: &Limits) -> std::io::Result<()> {
    // SAFETY: plain system calls on values owned by this frame.
    unsafe {
        #[cfg(target_os = "linux")]
        {
            if libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL, 0, 0, 0) != 0 {
                return Err(std::io::Error::last_os_error());
            }
            // The parent may have exited between fork and the call above.
            if libc::getppid() != _parent {
                libc::_exit(0);
            }
            if libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) != 0 {
                return Err(std::io::Error::last_os_error());
            }
            let mut current = libc::rlimit { rlim_cur: 0, rlim_max: 0 };
            libc::getrlimit(libc::RLIMIT_AS, &mut current);
            let limit = (_limits.address_space as libc::rlim_t).min(current.rlim_max);
            let as_limit = libc::rlimit { rlim_cur: limit, rlim_max: limit };
            if libc::setrlimit(libc::RLIMIT_AS, &as_limit) != 0 {
                return Err(std::io::Error::last_os_error());
            }
            // When memory runs out, the kernel stops a helper, whose caller gets an error,
            // before the server or worker that started it. Raising one's own score needs no
            // privilege; where /proc is not writable the helper keeps the parent's score.
            let fd = libc::open(
                c"/proc/self/oom_score_adj".as_ptr(),
                libc::O_WRONLY | libc::O_CLOEXEC,
            );
            if fd >= 0 {
                libc::write(fd, b"1000".as_ptr().cast(), 4);
                libc::close(fd);
            }
        }
        let no_core = libc::rlimit { rlim_cur: 0, rlim_max: 0 };
        libc::setrlimit(libc::RLIMIT_CORE, &no_core);
    }
    Ok(())
}

/// The user and group a helper started by root runs as: `nobody`.
#[cfg(target_os = "linux")]
const UNPRIVILEGED_ID: libc::uid_t = 65534;

/// Whether `pid` may stop a process of another user. Only its effective set answers that: the
/// bounding set, or what a child of it holds after exec, may still list a capability it gave up.
#[cfg(target_os = "linux")]
fn can_kill_other_users(pid: libc::pid_t) -> bool {
    // From `linux/capability.h`; `libc` does not define them.
    const LINUX_CAPABILITY_VERSION_3: u32 = 0x2008_0522;
    const CAP_KILL: u32 = 5;
    #[repr(C)]
    struct Header {
        version: u32,
        pid: libc::c_int,
    }
    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    struct Data {
        effective: u32,
        permitted: u32,
        inheritable: u32,
    }
    let mut header = Header { version: LINUX_CAPABILITY_VERSION_3, pid };
    let mut data = [Data::default(); 2];
    // SAFETY: version 3 writes two `Data`, and both pointers outlive the call.
    let read = unsafe { libc::syscall(libc::SYS_capget, &mut header, data.as_mut_ptr()) };
    read == 0 && data[0].effective & (1 << CAP_KILL) != 0
}

/// Gives up root in a helper started by it. Called once the helper's binary is loaded, before it
/// reads a request. A helper that is not root, that may not change user, or whose parent could no
/// longer stop it, runs as it is.
pub(crate) fn drop_root() {
    #[cfg(target_os = "linux")]
    // SAFETY: plain system calls, made before any other thread is started.
    unsafe {
        if libc::geteuid() != 0 {
            return;
        }
        let parent = libc::getppid();
        if !can_kill_other_users(parent) {
            eprintln!("parse helper: no CAP_KILL to stop it with, it keeps its parent's user");
            return;
        }
        // Leaving uid 0 for good also clears every capability.
        if libc::setgroups(0, std::ptr::null()) != 0
            || libc::setresgid(UNPRIVILEGED_ID, UNPRIVILEGED_ID, UNPRIVILEGED_ID) != 0
            || libc::setresuid(UNPRIVILEGED_ID, UNPRIVILEGED_ID, UNPRIVILEGED_ID) != 0
        {
            eprintln!(
                "parse helper: cannot give up root, it keeps its parent's user: {}",
                std::io::Error::last_os_error()
            );
            return;
        }
        // The kernel forgets the death signal when a process changes user.
        libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL, 0, 0, 0);
        if libc::getppid() != parent {
            libc::_exit(0);
        }
    }
}
