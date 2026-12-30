use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use rustls::pki_types::CertificateDer;
use rustls::pki_types::pem::PemObject;
use rustls::{CertificateError, Error, RootCertStore};

use crate::http::Head;
use crate::server::ListenerError;

const REFUSAL: &[u8] = b"HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";

/// The TLS library reports `CaUsedAsEndEntity` as the text of a `CertificateError::Other` when a CA certificate
/// serves as a leaf.
const AUTHORITY: &str = "CaUsedAsEndEntity";
const EMPTY_EKU: &str = "EmptyEkuExtension";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Intake,
    Health,
    Reports,
    Operator,
    /// The first index in the `words` of [`Gate::for_projects`] whose path matches the request's path, which is the target
    /// up to its first `?`.
    ProjectIntake(usize),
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

    /// The greatest body length in bytes that a request of the action may declare.
    #[must_use]
    pub const fn bound(self) -> u64 {
        match self {
            Self::Intake | Self::ProjectIntake(_) => 1_048_576,
            Self::Operator => 4_096,
            Self::Health | Self::Reports => 0,
        }
    }
}

/// [`ANCHOR_BYTES`] limits the PEM bundle size, in bytes, for [`Gate::anchored`].
pub const ANCHOR_BYTES: usize = 16 * 1024;

/// The greatest length in bytes of the principal's one value.
pub const PRINCIPAL_BYTES: usize = 2_048;

/// The name of the header that carries the principal, matched in any ASCII case.
pub const PRINCIPAL_HEADER: &str = "x-tod-principal";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Connection {
    /// A connection whose handshake presented no client certificate, or one whose bytes equal no certificate of
    /// the gate's trust anchor.
    Direct,
    /// A connection whose handshake's client certificate passed the TLS library's verifier against the gate's
    /// trust anchor and whose bytes equal a certificate of that anchor.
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
    /// A wired gate's request arrived on a [`Connection::Direct`].
    Direct,
    Framing(Framing),
    Pair,
    /// The head holds no [`PRINCIPAL_HEADER`], more than one, or one whose value lies outside 1 to [`PRINCIPAL_BYTES`]
    /// bytes of 0x21 to 0x7E with no comma.
    Principal,
    /// The declared length passes the action's [`Action::bound`], or a request of an action with a bound above
    /// 0 declares no length.
    Bound,
}

/// `refusal` returns identical bytes for every `Cause` and `Connection`.
#[must_use]
pub const fn refusal(cause: Cause, connection: Connection) -> &'static [u8] {
    match (cause, connection) {
        (
            Cause::Unwired
            | Cause::Direct
            | Cause::Pair
            | Cause::Principal
            | Cause::Bound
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

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Query {
    pub limit: Option<u64>,
    pub offset: Option<u64>,
    pub cutoff: Option<Cutoff>,
}

/// In `cursor=offset.bytes.lines`, the caller supplies both [`Cutoff`] fields.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Cutoff {
    pub bytes: u64,
    pub lines: u64,
}

impl Query {
    fn read(text: &str) -> Option<Self> {
        let mut query = Self::default();
        for pair in text.split('&') {
            let (name, value) = pair.split_once('=')?;
            let numbers = value.split('.').map(number).collect::<Option<Vec<_>>>()?;
            match (name, &numbers[..]) {
                ("limit", &[limit]) if query.limit.is_none() => query.limit = Some(limit),
                ("cursor", &[offset]) if query.offset.is_none() => query.offset = Some(offset),
                ("cursor", &[offset, bytes, lines]) if query.offset.is_none() => {
                    query.offset = Some(offset);
                    query.cutoff = Some(Cutoff { bytes, lines });
                }
                _ => return None,
            }
        }
        Some(query)
    }
}

fn number(text: &str) -> Option<u64> {
    let number = text.parse().ok();
    number.filter(|number: &u64| number.to_string() == text)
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
    query: Query,
    length: u64,
    principal: String,
}

impl Admission {
    #[must_use]
    pub fn action(&self) -> Action {
        self.action
    }

    /// `query` returns the parsed `limit` and `cursor` parameters for `GET /v1/reports`. It returns `Query::default()` for
    /// a target with no query.
    #[must_use]
    pub fn query(&self) -> Query {
        self.query
    }

    /// The body's length that the head declares.
    #[must_use]
    pub fn length(&self) -> u64 {
        self.length
    }

    /// The one value of the head's [`PRINCIPAL_HEADER`].
    #[must_use]
    pub fn principal(&self) -> &str {
        &self.principal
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
    roots: Arc<RootCertStore>,
    refusals: Refusals,
    intakes: Vec<String>,
}

impl Gate {
    #[must_use]
    pub fn unwired() -> Self {
        Self {
            anchor: Vec::new(),
            roots: Arc::new(RootCertStore::empty()),
            refusals: Refusals(Arc::default()),
            intakes: Vec::new(),
        }
    }

    /// `anchored` parses a bundle of one or more PEM certificates as the trust anchor.
    ///
    /// # Errors
    ///
    /// `anchored` returns [`ListenerError::Anchor`] if the PEM bundle exceeds [`ANCHOR_BYTES`] bytes.
    ///
    /// `anchored` returns [`ListenerError::Anchor`] if PEM parsing fails, the bundle contains no certificates,
    /// or the TLS library refuses a certificate of the bundle as a trust anchor.
    pub fn anchored(bundle: &str) -> Result<Self, ListenerError> {
        if bundle.len() > ANCHOR_BYTES || nested(bundle) {
            return Err(ListenerError::Anchor);
        }
        let anchor =
            CertificateDer::pem_slice_iter(bundle.as_bytes()).collect::<Result<Vec<_>, _>>();
        let anchor = anchor.ok().filter(|anchor| !anchor.is_empty());
        let anchor = anchor.ok_or(ListenerError::Anchor)?;
        let mut roots = RootCertStore::empty();
        for certificate in &anchor {
            roots
                .add(certificate.clone())
                .map_err(|_| ListenerError::Anchor)?;
        }
        Ok(Self {
            anchor,
            roots: Arc::new(roots),
            refusals: Refusals(Arc::default()),
            intakes: Vec::new(),
        })
    }

    /// `for_projects` anchors the gate as [`Gate::anchored`] does and builds one intake path for each entry of `words`.
    /// `Some(word)` maps to `/v1/intake/<word>` with `word` inserted verbatim, and `None` maps to `/v1/intake`.
    ///
    /// For a `POST` whose target, up to its first `?`, matches an intake path byte for byte, the gate selects
    /// [`Action::ProjectIntake`] with the first matching index in `words`, and it refuses the request where the target holds
    /// a `?`. A `?` in `word` makes the corresponding intake path unreachable. When `words` is empty, the gate selects by
    /// [`Action::select`]. When `words` contains one or more entries, the gate suppresses [`Action::Intake`] results from
    /// [`Action::select`].
    ///
    /// # Errors
    ///
    /// `for_projects` propagates errors from [`Gate::anchored`].
    pub fn for_projects(bundle: &str, words: &[Option<&str>]) -> Result<Self, ListenerError> {
        let path = |word: &Option<&str>| match word {
            Some(word) => format!("/v1/intake/{word}"),
            None => "/v1/intake".to_owned(),
        };
        let intakes = words.iter().map(path).collect();
        Ok(Self {
            intakes,
            ..Self::anchored(bundle)?
        })
    }

    fn select(&self, method: &str, target: &str) -> Option<Action> {
        if let Some(place) = self.intakes.iter().position(|path| path == target) {
            return (method == "POST").then_some(Action::ProjectIntake(place));
        }
        let action = Action::select(method, target)?;
        (action != Action::Intake || self.intakes.is_empty()).then_some(action)
    }

    #[must_use]
    pub fn wired(&self) -> bool {
        !self.anchor.is_empty()
    }

    #[must_use]
    pub fn refusals(&self) -> Refusals {
        self.refusals.clone()
    }

    pub(crate) fn roots(&self) -> Arc<RootCertStore> {
        Arc::clone(&self.roots)
    }

    /// `presentable` treats each pinned certificate as a candidate client leaf unless `verify` reports a CA used
    /// as a leaf, an invalid purpose, or a validity-period error.
    pub(crate) fn presentable<V>(
        &self,
        verify: impl Fn(&CertificateDer<'static>) -> Result<V, Error>,
    ) -> bool {
        use CertificateError::{Expired, ExpiredContext, NotValidYet, NotValidYetContext};
        use CertificateError::{InvalidPurpose, InvalidPurposeContext, Other};
        let leaf = |pinned| match verify(pinned) {
            Err(Error::InvalidCertificate(Expired | ExpiredContext { .. })) => false,
            Err(Error::InvalidCertificate(NotValidYet | NotValidYetContext { .. })) => false,
            Err(Error::InvalidCertificate(InvalidPurpose | InvalidPurposeContext { .. })) => false,
            Err(Error::InvalidCertificate(Other(other))) => {
                !matches!(other.to_string().as_str(), AUTHORITY | EMPTY_EKU)
            }
            _ => true,
        };
        self.anchor.iter().any(leaf)
    }

    /// `connection` returns [`Connection::Verified`] when the verified chain begins with a certificate whose
    /// bytes equal a certificate of the trust anchor.
    pub(crate) fn connection(&self, verified: Option<&[CertificateDer<'_>]>) -> Connection {
        let leaf = verified.and_then(<[_]>::first);
        match leaf {
            Some(leaf) if self.anchor.iter().any(|certificate| certificate == leaf) => {
                Connection::Verified
            }
            _ => Connection::Direct,
        }
    }

    /// `admit` increments the refusal count for the connection's kind before returning a refusal.
    pub(crate) fn admit(&self, connection: Connection, head: &Head) -> Result<Admission, Cause> {
        let judged = self.judge(connection, head);
        if judged.is_err() {
            let count = match connection {
                Connection::Direct => &self.refusals.0.direct,
                Connection::Verified => &self.refusals.0.verified,
            };
            count.fetch_add(1, Ordering::SeqCst);
        }
        judged
    }

    fn judge(&self, connection: Connection, head: &Head) -> Result<Admission, Cause> {
        if !self.wired() {
            return Err(Cause::Unwired);
        }
        if connection == Connection::Direct {
            return Err(Cause::Direct);
        }
        let length = framing(head).map_err(Cause::Framing)?;
        let (path, query) = match head.target().split_once('?') {
            Some((path, query)) => (path, Some(query)),
            None => (head.target(), None),
        };
        let action = self.select(head.method(), path).ok_or(Cause::Pair)?;
        let query = match query {
            None => Query::default(),
            Some(text) if action == Action::Reports => Query::read(text).ok_or(Cause::Pair)?,
            Some(_) => return Err(Cause::Pair),
        };
        let principal = principal(head).ok_or(Cause::Principal)?;
        let declared = head.values("content-length").next().is_some();
        if length > action.bound() || (!declared && action.bound() > 0) {
            return Err(Cause::Bound);
        }
        Ok(Admission {
            action,
            query,
            length,
            principal,
        })
    }
}

/// `nested` returns `true` for a PEM text in which a `-----BEGIN ` line stands inside an open block. Lines end
/// at `\n` and at `\r`. A `-----BEGIN ` line opens a block under its label, the text up to the first `-` of the
/// line's closing run of `-` and spaces. A line that starts with `-----END `, that label and `-----` closes the
/// block.
pub(crate) fn nested(text: &str) -> bool {
    let mut open = None;
    for line in text.split(['\n', '\r']) {
        if let Some(rest) = line.strip_prefix("-----BEGIN ") {
            if open.is_some() {
                return true;
            }
            let body = rest.trim_end_matches(['-', ' ']).len();
            open = Some(&rest[..body + rest[body..].find('-').unwrap_or(0)]);
        } else if open.is_some_and(|label| line.starts_with(&format!("-----END {label}-----"))) {
            open = None;
        }
    }
    false
}

fn principal(head: &Head) -> Option<String> {
    let mut values = head.values(PRINCIPAL_HEADER);
    let (Some(value), None) = (values.next(), values.next()) else {
        return None;
    };
    let visible = |byte: &u8| matches!(byte, 0x21..=0x7E) && *byte != b',';
    let held = (1..=PRINCIPAL_BYTES).contains(&value.len()) && value.iter().all(visible);
    held.then(|| String::from_utf8(value.to_vec()).ok())
        .flatten()
}
