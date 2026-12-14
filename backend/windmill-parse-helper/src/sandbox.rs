//! What a helper gives up between fork and exec. Everything here runs in the forked child, so it
//! may only make async-signal-safe calls.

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

/// Address space of an idle helper is about 1.2 GiB in a release build with every language (most
/// of it the mapped binary and allocator reservations); this leaves room for unoptimized builds.
#[cfg(target_os = "linux")]
const BASE_ADDRESS_SPACE: u64 = 8 * 1024 * 1024 * 1024;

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
        }
        let no_core = libc::rlimit { rlim_cur: 0, rlim_max: 0 };
        libc::setrlimit(libc::RLIMIT_CORE, &no_core);
    }
    Ok(())
}
