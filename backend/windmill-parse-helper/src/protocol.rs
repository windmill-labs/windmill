//! Frames between a parent and its helper: a little-endian `u32` length, then that many bytes of
//! JSON. The parent sends a [`Request`], the helper answers with a [`Response`].

use std::io::{self, Read, Write};

use serde::{Deserialize, Serialize};

use crate::ops::{ErrorChain, ParseOp, ParseOutput};

#[derive(Serialize, Deserialize)]
pub(crate) struct Request<Op = ParseOp> {
    /// How long the parent lets this parse run; the helper exits on its own past twice that, in
    /// case the parent is gone and cannot kill it.
    pub timeout_ms: u64,
    pub op: Op,
}

pub(crate) type Response = Result<ParseOutput, ErrorChain>;

/// A frame from the helper that is not its [`Response`]: a request for a value the operation
/// needs from the parent, which answers with one frame holding a JSON string.
#[derive(Serialize, Deserialize)]
pub(crate) enum FromHelper {
    Host { kind: String, arg: String },
}

impl FromHelper {
    /// How a [`FromHelper::Host`] frame starts, which no [`Response`] does.
    pub(crate) const HOST_TAG: &'static [u8] = b"{\"Host\":";
}

pub(crate) fn write_frame(w: &mut impl Write, bytes: &[u8]) -> io::Result<()> {
    let len = u32::try_from(bytes.len())
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "frame over 4 GiB"))?;
    w.write_all(&len.to_le_bytes())?;
    w.write_all(bytes)?;
    w.flush()
}

/// Reads one frame of at most `max` bytes; `None` when the stream ends before a frame starts.
pub(crate) fn read_frame(r: &mut impl Read, max: usize) -> io::Result<Option<Vec<u8>>> {
    let mut len = [0u8; 4];
    match r.read_exact(&mut len) {
        Ok(()) => {}
        Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => return Ok(None),
        Err(e) => return Err(e),
    }
    let len = u32::from_le_bytes(len) as usize;
    if len > max {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            FrameTooLarge { len, max },
        ));
    }
    let mut buf = vec![0u8; len];
    r.read_exact(&mut buf)?;
    Ok(Some(buf))
}

#[derive(Debug)]
pub(crate) struct FrameTooLarge {
    pub len: usize,
    pub max: usize,
}

impl std::fmt::Display for FrameTooLarge {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "frame of {} bytes over the limit of {}",
            self.len, self.max
        )
    }
}

impl std::error::Error for FrameTooLarge {}
