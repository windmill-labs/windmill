//! The helper process: answers parse requests read from stdin, one at a time, until stdin closes.

use std::io::{BufReader, BufWriter};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use crate::config::config;
use crate::ops::{execute, ParseOutput};
use crate::protocol::{read_frame, write_frame, Request, Response};

/// Exit code of a helper that stopped itself because a parse outlived twice its timeout.
pub(crate) const SELF_TIMEOUT_EXIT: i32 = 86;

/// Serves requests until the parent closes stdin, then exits the process.
pub fn run() -> ! {
    // Parser panics carry fragments of the source in their message: the message goes back to
    // the caller in the response, and only where it happened is printed.
    std::panic::set_hook(Box::new(|info| {
        let at = info
            .location()
            .map(|l| format!("{}:{}", l.file(), l.line()))
            .unwrap_or_default();
        eprintln!("parse helper: parser panicked at {at}");
    }));

    let started = Instant::now();
    // Milliseconds since `started` past which the current parse has run too long; 0 when idle.
    static DEADLINE_MS: AtomicU64 = AtomicU64::new(0);
    std::thread::Builder::new()
        .name("parse-helper-watchdog".into())
        .spawn(move || {
            #[cfg(unix)]
            let parent = unsafe { libc::getppid() };
            loop {
                std::thread::sleep(Duration::from_millis(250));
                let deadline = DEADLINE_MS.load(Ordering::Relaxed);
                if deadline != 0 && started.elapsed().as_millis() as u64 > deadline {
                    std::process::exit(SELF_TIMEOUT_EXIT);
                }
                // Where the kernel does not kill the helper with its parent.
                #[cfg(unix)]
                if unsafe { libc::getppid() } != parent {
                    std::process::exit(0);
                }
            }
        })
        .expect("cannot start the parse helper watchdog");

    let max_request = config().max_request_bytes;
    let max_response = config().max_response_bytes;
    let mut input = BufReader::new(std::io::stdin().lock());
    let mut output = BufWriter::new(std::io::stdout().lock());
    loop {
        let frame = match read_frame(&mut input, max_request) {
            Ok(Some(frame)) => frame,
            Ok(None) => std::process::exit(0),
            Err(e) => {
                eprintln!("parse helper: cannot read a request: {e}");
                std::process::exit(1);
            }
        };
        let response: Response = match serde_json::from_slice::<Request>(&frame) {
            Ok(req) => {
                drop(frame);
                let grace = req.timeout_ms.saturating_mul(2).max(1000);
                DEADLINE_MS.store(
                    started.elapsed().as_millis() as u64 + grace,
                    Ordering::Relaxed,
                );
                let op = req.op;
                let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| execute(op)))
                    .unwrap_or_else(|payload| {
                        let msg = payload
                            .downcast_ref::<String>()
                            .cloned()
                            .or_else(|| payload.downcast_ref::<&str>().map(|s| s.to_string()))
                            .unwrap_or_default();
                        Err(vec![format!("the parser failed on this source: {msg}")])
                    });
                DEADLINE_MS.store(0, Ordering::Relaxed);
                r
            }
            Err(e) => Err(vec![format!("malformed parse request: {e}")]),
        };
        let mut bytes = serde_json::to_vec(&response).unwrap_or_else(|e| {
            serde_json::to_vec(&Response::Err(vec![format!(
                "cannot encode the parse result: {e}"
            )]))
            .unwrap_or_default()
        });
        if bytes.len() > max_response {
            bytes = serde_json::to_vec(&Err::<ParseOutput, _>(vec![format!(
                "the parse result is {} bytes, over the limit of {} bytes (raise it with the {} \
                 environment variable)",
                bytes.len(),
                max_response,
                crate::config::MAX_RESPONSE_ENV
            )]))
            .unwrap_or_default();
        }
        if write_frame(&mut output, &bytes).is_err() {
            std::process::exit(0);
        }
    }
}
