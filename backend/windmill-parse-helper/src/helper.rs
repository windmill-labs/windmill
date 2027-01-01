//! The helper process: answers parse requests read from stdin, one at a time, until stdin closes.

use std::cell::RefCell;
use std::io::{BufReader, BufWriter, StdinLock, StdoutLock};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use crate::config::config;
use crate::ops::{execute, ParseOp, ParseOutput};
use crate::protocol::{read_frame, write_frame, FromHelper, Request, Response};

thread_local! {
    /// The helper's pipes to its parent, there while it serves requests.
    static IO: RefCell<Option<(BufReader<StdinLock<'static>>, BufWriter<StdoutLock<'static>>)>> =
        const { RefCell::new(None) };
}

/// Asks the parent for a value while an operation runs, and waits for its answer. Outside a
/// helper process, or once the parent is gone, the answer is empty.
pub(crate) fn host_call(kind: &str, arg: &str) -> String {
    IO.with_borrow_mut(|io| {
        let Some((input, output)) = io.as_mut() else {
            return String::new();
        };
        let ask = FromHelper::Host { kind: kind.to_string(), arg: arg.to_string() };
        let Ok(bytes) = serde_json::to_vec(&ask) else {
            return String::new();
        };
        if write_frame(output, &bytes).is_err() {
            std::process::exit(0);
        }
        match read_frame(input, config().max_expression_bytes) {
            Ok(Some(frame)) => serde_json::from_slice::<String>(&frame).unwrap_or_default(),
            _ => std::process::exit(0),
        }
    })
}

/// Exit code of a helper that stopped itself because a parse outlived twice its timeout.
pub(crate) const SELF_TIMEOUT_EXIT: i32 = 86;

/// Serves requests until the parent closes stdin, then exits the process.
pub fn run() -> ! {
    #[cfg(unix)]
    crate::sandbox::drop_root();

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

    // A request is checked against its own limit by the parent, before it is sent.
    let max_request = config().max_request_bytes.max(config().max_expression_bytes);
    IO.set(Some((
        BufReader::new(std::io::stdin().lock()),
        BufWriter::new(std::io::stdout().lock()),
    )));
    loop {
        let frame = IO.with_borrow_mut(|io| {
            let (input, _) = io.as_mut().expect("set above");
            read_frame(input, max_request)
        });
        let frame = match frame {
            Ok(Some(frame)) => frame,
            Ok(None) => std::process::exit(0),
            Err(e) => {
                eprintln!("parse helper: cannot read a request: {e}");
                std::process::exit(1);
            }
        };
        let mut is_expression = false;
        let response: Response = match serde_json::from_slice::<Request>(&frame) {
            Ok(req) => {
                drop(frame);
                let grace = req.timeout_ms.saturating_mul(2).max(1000);
                DEADLINE_MS.store(
                    started.elapsed().as_millis() as u64 + grace,
                    Ordering::Relaxed,
                );
                let op = req.op;
                is_expression = matches!(op, ParseOp::Extension { .. });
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
        let max_response = if is_expression {
            config().max_expression_bytes
        } else {
            config().max_response_bytes
        };
        if bytes.len() > max_response {
            bytes = serde_json::to_vec(&Err::<ParseOutput, _>(vec![format!(
                "{} is {} bytes, over the limit of {} bytes",
                if is_expression { "the result" } else { "the parse result" },
                bytes.len(),
                max_response,
            )]))
            .unwrap_or_default();
        }
        let written = IO.with_borrow_mut(|io| {
            let (_, output) = io.as_mut().expect("set above");
            write_frame(output, &bytes)
        });
        if written.is_err() {
            std::process::exit(0);
        }
    }
}
