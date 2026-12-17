use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use rustls::pki_types::CertificateDer;

use crate::http::Head;

const REFUSAL: &[u8] = b"HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Intake,
    Health,
    Reports,
    Operator,
}

impl Action {
    #[must_use]
    pub fn select(method: &str, target: &str) -> Option<Self> {
        match (method, target) {
            ("POST", "/v1/intake") => Some(Self::Intake),
            ("GET", "/v1/health") => Some(Self::Health),
            ("GET", "/v1/reports") => Some(Self::Reports),
            ("POST", "/v1/operator") => Some(Self::Operator),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Connection {
    /// The peer is unauthenticated at the TLS layer.
    Direct,
    /// A connection whose handshake verified a client certificate.
    Verified,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Framing {
    Target,
    TransferEncoding,
    RepeatedLength,
    Length,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cause {
    /// The gate's trust anchor is empty.
    Unwired,
    Framing(Framing),
    Pair,
}

/// `refusal` returns identical bytes for every `Cause` and `Connection`.
#[must_use]
pub const fn refusal(cause: Cause, connection: Connection) -> &'static [u8] {
    match (cause, connection) {
        (
            Cause::Unwired
            | Cause::Pair
            | Cause::Framing(
                Framing::Target
                | Framing::TransferEncoding
                | Framing::RepeatedLength
                | Framing::Length,
            ),
            Connection::Direct | Connection::Verified,
        ) => REFUSAL,
    }
}

/// `framing` returns the parsed `Content-Length` value for a single such header, or 0 for a head with zero
/// such headers.
///
/// # Errors
///
/// `framing` returns the first [`Framing`] error in this order: `Target`, `TransferEncoding`,
/// `RepeatedLength`, `Length`.
pub fn framing(head: &Head) -> Result<u64, Framing> {
    let mut target = head.target().bytes();
    if target.next() != Some(b'/') {
        return Err(Framing::Target);
    }
    while let Some(byte) = target.next() {
        match byte {
            b'%' if (0..2).all(|_| target.next().is_some_and(|b| b.is_ascii_hexdigit())) => {}
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' => {}
            b if b"-._~!$&'()*+,;=:@/?".contains(&b) => {}
            _ => return Err(Framing::Target),
        }
    }
    if head.values("transfer-encoding").next().is_some() {
        return Err(Framing::TransferEncoding);
    }
    let mut lengths = head.values("content-length");
    match (lengths.next(), lengths.next()) {
        (None, _) => Ok(0),
        (Some(value), None) => digits(value).ok_or(Framing::Length),
        (Some(_), Some(_)) => Err(Framing::RepeatedLength),
    }
}

fn digits(value: &[u8]) -> Option<u64> {
    let digits = value.iter().all(u8::is_ascii_digit);
    digits
        .then(|| std::str::from_utf8(value).ok()?.parse().ok())
        .flatten()
}

/// Handlers obtain an `Admission` only through `Gate::admit`.
///
/// ```compile_fail
/// use tod_listener_https::Admission;
///
/// fn admitted(given: Admission) -> Admission {
///     Admission { ..given }
/// }
/// ```
///
/// ```
/// use tod_listener_https::Admission;
///
/// fn admitted(given: Admission) -> Admission {
///     given
/// }
/// ```
pub struct Admission {
    action: Action,
    length: u64,
}

impl Admission {
    #[must_use]
    pub fn action(&self) -> Action {
        self.action
    }

    /// The body's length that the head declares.
    #[must_use]
    pub fn length(&self) -> u64 {
        self.length
    }
}

/// A reading of the gate's two counts of refusals, one for each kind of [`Connection`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Refused {
    pub direct: u64,
    pub verified: u64,
}

/// Clones share the gate's refusal counters.
#[derive(Clone)]
pub struct Refusals(Arc<Counts>);

#[derive(Default)]
struct Counts {
    direct: AtomicU64,
    verified: AtomicU64,
}

impl Refusals {
    #[must_use]
    pub fn read(&self) -> Refused {
        Refused {
            direct: self.0.direct.load(Ordering::SeqCst),
            verified: self.0.verified.load(Ordering::SeqCst),
        }
    }
}

/// A gate with an empty trust anchor refuses admission with [`Cause::Unwired`].
pub struct Gate {
    anchor: Vec<CertificateDer<'static>>,
    refusals: Refusals,
}

impl Gate {
    #[must_use]
    pub fn unwired() -> Self {
        Self {
            anchor: Vec::new(),
            refusals: Refusals(Arc::default()),
        }
    }

    #[must_use]
    pub fn wired(&self) -> bool {
        !self.anchor.is_empty()
    }

    #[must_use]
    pub fn refusals(&self) -> Refusals {
        self.refusals.clone()
    }

    /// `admit` increments the refusal count for the connection's kind before returning a refusal.
    pub(crate) fn admit(&self, connection: Connection, head: &Head) -> Result<Admission, Cause> {
        let judged = self.judge(head);
        if judged.is_err() {
            let count = match connection {
                Connection::Direct => &self.refusals.0.direct,
                Connection::Verified => &self.refusals.0.verified,
            };
            count.fetch_add(1, Ordering::SeqCst);
        }
        judged
    }

    fn judge(&self, head: &Head) -> Result<Admission, Cause> {
        if !self.wired() {
            return Err(Cause::Unwired);
        }
        let length = framing(head).map_err(Cause::Framing)?;
        let action = Action::select(head.method(), head.target()).ok_or(Cause::Pair)?;
        Ok(Admission { action, length })
    }
}
