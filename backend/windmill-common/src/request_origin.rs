//! Where the request being served came from, as recorded on the audit entries it writes: the
//! client's address in the attributed view (`client_ip.rs`), its user agent, and, because a
//! private peer can name any address in that view, the connection's own peer and the forwarding
//! header as received.

use std::net::IpAddr;
use std::sync::Arc;

use http::HeaderMap;

use crate::utils::truncate_chars;

const USER_AGENT_MAX_CHARS: usize = 512;
const FORWARDED_FOR_MAX_CHARS: usize = 512;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RequestOrigin {
    pub client_ip: Option<IpAddr>,
    pub user_agent: Option<String>,
    /// The connection's peer, when it is not `client_ip`.
    pub peer_ip: Option<IpAddr>,
    /// The forwarding header as received, believed or not.
    pub forwarded_for: Option<String>,
}

tokio::task_local! {
    static REQUEST_ORIGIN: Arc<RequestOrigin>;
}

/// Run `f` with `origin` as the origin of every audit entry it writes. Task-locals do not
/// cross `tokio::spawn`, so an entry written from a spawned task records no origin.
pub async fn scope<F: std::future::Future>(origin: RequestOrigin, f: F) -> F::Output {
    REQUEST_ORIGIN.scope(Arc::new(origin), f).await
}

/// The origin of the request being served, `None` outside a request.
pub fn current() -> Option<Arc<RequestOrigin>> {
    REQUEST_ORIGIN.try_with(|o| o.clone()).ok()
}

impl RequestOrigin {
    /// `peer` is the address the connection came from; `None` when the request did not arrive
    /// over a socket, and then no header is believed either.
    pub fn from_request(peer: Option<IpAddr>, headers: &HeaderMap) -> Self {
        let peer = peer.map(crate::client_ip::canonical);
        let client_ip = peer.map(|p| crate::client_ip::attributed_client_ip(p, headers));
        if let Some(p) = peer {
            crate::client_ip::note_forwarder(p, headers);
        }
        Self {
            client_ip,
            peer_ip: peer.filter(|p| Some(*p) != client_ip),
            forwarded_for: peer.and(crate::client_ip::forwarding_header(headers)).map(|f| {
                truncate_chars(&f, FORWARDED_FOR_MAX_CHARS).to_string()
            }),
            user_agent: headers
                .get(http::header::USER_AGENT)
                .and_then(|v| v.to_str().ok())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(|s| truncate_chars(s, USER_AGENT_MAX_CHARS).to_string()),
        }
    }
}
