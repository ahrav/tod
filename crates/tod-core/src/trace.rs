//! A model request is a `TraceEntry` of kind `request` whose payload is a manifest blob. Concatenating the
//! referenced parts in manifest order reconstructs the prompt's bytes.

use std::fmt;

use crate::port_error::PortError;
use crate::records::{
    CompartmentId, ContentHash, Cost, EvidenceRef, InstructionVersion, Locator, ModelVersion,
    RunId, ScopeId, TaskId, TraceKind,
};

/// The format number `Manifest::to_bytes` writes first; `Manifest::from_bytes` refuses a higher one.
pub const MANIFEST_FORMAT: u64 = 1;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TraceLabel {
    Request,
    Output,
    Checkpoint,
}

impl TraceLabel {
    pub const ALL: [Self; 3] = [Self::Request, Self::Output, Self::Checkpoint];

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Request => "request",
            Self::Output => "output",
            Self::Checkpoint => "checkpoint",
        }
    }

    /// # Panics
    ///
    /// Never: each `as_str` value satisfies the `TraceKind` label constraints.
    #[must_use]
    pub fn kind(self) -> TraceKind {
        TraceKind::new(self.as_str()).expect("each trace label is a valid kind label")
    }

    #[must_use]
    pub fn of(kind: &TraceKind) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|label| label.as_str() == kind.as_str())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TraceContext {
    pub task: TaskId,
    pub run: RunId,
    pub cost: Cost,
    pub scope: ScopeId,
    pub compartment: CompartmentId,
    pub model_version: Option<ModelVersion>,
    pub instruction_version: Option<InstructionVersion>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TracePayload {
    Bytes(Vec<u8>),
    Pointer { locator: Locator, hash: ContentHash },
}

/// A model request as references. `parts` lists the prompt's parts in order; `total_len` and `prompt_hash` are the
/// whole prompt's length and `ContentHash`. Each breakpoint counts the parts after which a cached prefix ends: the
/// breakpoints rise strictly, from at least 1 to at most the count of parts.
///
/// The bytes are the varint of [`MANIFEST_FORMAT`] and then the `postcard` encoding of the four fields in their
/// declaration order.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct Manifest {
    parts: Vec<EvidenceRef>,
    breakpoints: Vec<u64>,
    total_len: u64,
    prompt_hash: ContentHash,
}

impl Manifest {
    /// Refuses breakpoints that do not rise strictly from at least 1 with `BreakpointsNotRising`, and a breakpoint
    /// above the count of parts with `BreakpointPastParts`. It stores `total_len` and `prompt_hash` as supplied;
    /// `Manifest::rebuild` checks both against the rebuilt bytes.
    pub fn new(
        parts: Vec<EvidenceRef>,
        breakpoints: Vec<u64>,
        total_len: u64,
        prompt_hash: ContentHash,
    ) -> Result<Self, ManifestError> {
        let mut previous = 0;
        for &breakpoint in &breakpoints {
            if breakpoint <= previous {
                return Err(ManifestError::BreakpointsNotRising);
            }
            previous = breakpoint;
        }
        if previous > parts.len() as u64 {
            return Err(ManifestError::BreakpointPastParts);
        }
        Ok(Self {
            parts,
            breakpoints,
            total_len,
            prompt_hash,
        })
    }

    #[must_use]
    pub fn parts(&self) -> &[EvidenceRef] {
        &self.parts
    }

    #[must_use]
    pub fn breakpoints(&self) -> &[u64] {
        &self.breakpoints
    }

    #[must_use]
    pub const fn total_len(&self) -> u64 {
        self.total_len
    }

    #[must_use]
    pub const fn prompt_hash(&self) -> ContentHash {
        self.prompt_hash
    }

    #[must_use]
    pub fn to_bytes(&self) -> Vec<u8> {
        postcard::to_allocvec(&(MANIFEST_FORMAT, self))
            .expect("a manifest serializes into a growable buffer")
    }

    /// Refuses a format number above [`MANIFEST_FORMAT`] with `NewerFormat`, and a format of 0, bytes that break
    /// the wire format and trailing bytes with `Malformed`; the decoded fields pass the checks of [`Manifest::new`].
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, ManifestError> {
        let (format, rest) =
            postcard::take_from_bytes::<u64>(bytes).map_err(|_| ManifestError::Malformed)?;
        if format > MANIFEST_FORMAT {
            return Err(ManifestError::NewerFormat {
                stored: format,
                reader: MANIFEST_FORMAT,
            });
        }
        if format == 0 {
            return Err(ManifestError::Malformed);
        }
        match postcard::take_from_bytes::<Fields>(rest) {
            Ok(((parts, breakpoints, total_len, prompt_hash), [])) => {
                Self::new(parts, breakpoints, total_len, prompt_hash)
            }
            _ => Err(ManifestError::Malformed),
        }
    }

    /// `from_blob` returns `NotItsHash` on a `ContentHash` mismatch and reads bytes matching `hash` as
    /// [`Manifest::from_bytes`] does.
    pub fn from_blob(bytes: &[u8], hash: &ContentHash) -> Result<Self, ManifestError> {
        if ContentHash::of(bytes) == *hash {
            Self::from_bytes(bytes)
        } else {
            Err(ManifestError::NotItsHash)
        }
    }

    /// `check_len` returns `TraceError::LengthMismatch` when the summed part length `actual` differs from
    /// `total_len`.
    pub const fn check_len(&self, actual: u64) -> Result<(), TraceError> {
        if actual == self.total_len {
            Ok(())
        } else {
            Err(TraceError::LengthMismatch {
                stated: self.total_len,
                actual,
            })
        }
    }

    /// `rebuild` calls `read` in manifest order with zero-based part indices and concatenates the returned bytes.
    /// `rebuild` stops at the first `read` error. When the rebuilt bytes match `total_len` and `prompt_hash`,
    /// `rebuild` returns the prompt with the ending byte offset of each breakpoint's prefix.
    pub fn rebuild<F>(&self, mut read: F) -> Result<Prompt, TraceError>
    where
        F: FnMut(usize, &EvidenceRef) -> Result<Vec<u8>, TraceError>,
    {
        let mut bytes = Vec::new();
        let mut ends = Vec::with_capacity(self.parts.len());
        for (index, part) in self.parts.iter().enumerate() {
            bytes.extend_from_slice(&read(index, part)?);
            ends.push(bytes.len() as u64);
        }
        self.check_len(bytes.len() as u64)?;
        if ContentHash::of(&bytes) != self.prompt_hash {
            return Err(TraceError::PromptHashMismatch);
        }
        let breakpoints = self
            .breakpoints
            .iter()
            .map(|&count| ends[(count - 1) as usize])
            .collect();
        Ok(Prompt { bytes, breakpoints })
    }
}

type Fields = (Vec<EvidenceRef>, Vec<u64>, u64, ContentHash);

/// A rebuilt prompt: its bytes and, for each breakpoint, the byte offset at which its cached prefix ends.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Prompt {
    bytes: Vec<u8>,
    breakpoints: Vec<u64>,
}

impl Prompt {
    #[must_use]
    pub fn bytes(&self) -> &[u8] {
        &self.bytes
    }

    #[must_use]
    pub fn breakpoint_offsets(&self) -> &[u64] {
        &self.breakpoints
    }
}

#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ManifestError {
    BreakpointsNotRising,
    BreakpointPastParts,
    NewerFormat { stored: u64, reader: u64 },
    Malformed,
    NotItsHash,
}

impl fmt::Display for ManifestError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::BreakpointsNotRising => {
                f.write_str("the breakpoints do not rise strictly from at least 1")
            }
            Self::BreakpointPastParts => f.write_str("a breakpoint passes the count of parts"),
            Self::NewerFormat { stored, reader } => write!(
                f,
                "the manifest is at format {stored}, above the reader's {reader}"
            ),
            Self::Malformed => f.write_str("the bytes are no manifest"),
            Self::NotItsHash => f.write_str("the manifest's bytes do not match their hash"),
        }
    }
}

impl std::error::Error for ManifestError {}

/// `TraceError` counts part indices from zero across the whole prompt.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TraceError {
    UnknownTrace,
    NotARequest,
    MalformedManifest(ManifestError),
    MissingManifest,
    MissingPart(usize),
    ForeignPart(usize),
    PartMismatch(usize),
    PointerPart(usize),
    LengthMismatch { stated: u64, actual: u64 },
    PromptHashMismatch,
    IdUnavailable,
    Port(PortError),
}

impl fmt::Display for TraceError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnknownTrace => f.write_str("no trace entry has that id"),
            Self::NotARequest => f.write_str("the trace entry is no model request"),
            Self::MalformedManifest(error) => write!(f, "the manifest is malformed: {error}"),
            Self::MissingManifest => f.write_str("the manifest blob is missing"),
            Self::MissingPart(index) => write!(f, "part {index} is missing"),
            Self::ForeignPart(index) => write!(f, "part {index} lies in another compartment"),
            Self::PartMismatch(index) => write!(f, "part {index}'s bytes do not match its hash"),
            Self::PointerPart(index) => write!(f, "part {index} names a pointer payload"),
            Self::LengthMismatch { stated, actual } => write!(
                f,
                "the prompt is {actual} bytes, and the manifest states {stated}"
            ),
            Self::PromptHashMismatch => {
                f.write_str("the prompt's hash differs from the manifest's")
            }
            Self::IdUnavailable => f.write_str("no trace id could be minted"),
            Self::Port(error) => write!(f, "a port failed: {error}"),
        }
    }
}

impl std::error::Error for TraceError {}

impl From<PortError> for TraceError {
    fn from(error: PortError) -> Self {
        Self::Port(error)
    }
}

#[cfg(test)]
mod tests {
    use super::{MANIFEST_FORMAT, Manifest, ManifestError, TraceError, TraceLabel};
    use crate::records::{ContentHash, EventId, EvidenceRef, TraceId, TraceKind};

    const EVENT: [u8; 16] = [
        0x01, 0x02, 0x03, 0x04, 0x05, 0x06, 0x07, 0x08, 0x09, 0x0a, 0x0b, 0x0c, 0x0d, 0x0e, 0x0f,
        0x10,
    ];
    const TRACE: [u8; 16] = [
        0xf0, 0xe1, 0xd2, 0xc3, 0xb4, 0xa5, 0x96, 0x87, 0x78, 0x69, 0x5a, 0x4b, 0x3c, 0x2d, 0x1e,
        0x0f,
    ];
    /// BLAKE3 of `b"blob part"`.
    const BLOB: &str = "7d400b2afb77cd05a9a925716caea799291ba28e9b465054a82792c7f64b5112";
    /// BLAKE3 of `b"the whole prompt"`.
    const PROMPT: &str = "e6db5f12ff1e1913a44ab905f7d38180cbe1d838aa48a3e2048359f231873b69";
    /// BLAKE3 of the golden manifest's bytes.
    const GOLDEN_HASH: &str = "6493a8dd1c92c13a9945fdf082c9bce3e613bf98d6b57a22ea36a2857715f50c";

    fn hex(bytes: &[u8]) -> String {
        bytes.iter().map(|byte| format!("{byte:02x}")).collect()
    }

    fn unhex(text: &str) -> Vec<u8> {
        (0..text.len())
            .step_by(2)
            .map(|at| u8::from_str_radix(&text[at..at + 2], 16).expect("a hex digit pair"))
            .collect()
    }

    fn golden() -> Manifest {
        let blob = ContentHash::of(b"blob part");
        assert_eq!(hex(blob.as_bytes()), BLOB);
        let prompt = ContentHash::of(b"the whole prompt");
        assert_eq!(hex(prompt.as_bytes()), PROMPT);
        let parts = vec![
            EvidenceRef::Event(EventId::from_bytes(EVENT)),
            EvidenceRef::Trace(TraceId::from_bytes(TRACE)),
            EvidenceRef::Blob(blob),
            EvidenceRef::Event(EventId::from_bytes(EVENT)),
        ];
        Manifest::new(parts, vec![1, 3, 4], 300, prompt)
            .expect("rising breakpoints within the parts")
    }

    #[test]
    fn a_manifest_has_golden_bytes() {
        let mut expected = vec![0x01]; // the format number, 1
        expected.push(0x04); // four parts
        expected.push(0x00); // an event
        expected.extend_from_slice(&EVENT);
        expected.push(0x01); // a trace entry
        expected.extend_from_slice(&TRACE);
        expected.push(0x02); // a blob
        expected.extend_from_slice(&unhex(BLOB));
        expected.push(0x00); // the same event again
        expected.extend_from_slice(&EVENT);
        expected.extend_from_slice(&[0x03, 0x01, 0x03, 0x04]); // three breakpoints: 1, 3, 4
        expected.extend_from_slice(&[0xac, 0x02]); // total_len 300 as a varint
        expected.extend_from_slice(&unhex(PROMPT));
        let bytes = golden().to_bytes();
        assert_eq!(hex(&bytes), hex(&expected));
        assert_eq!(hex(blake3::hash(&expected).as_bytes()), GOLDEN_HASH);
        assert_eq!(hex(ContentHash::of(&bytes).as_bytes()), GOLDEN_HASH);
        assert_eq!(Manifest::from_bytes(&bytes), Ok(golden()));
        assert_eq!(
            Manifest::from_blob(&bytes, &ContentHash::of(&bytes)),
            Ok(golden())
        );
        let mut flipped = bytes.clone();
        flipped[1] ^= 1;
        assert_eq!(
            Manifest::from_blob(&flipped, &ContentHash::of(&bytes)),
            Err(ManifestError::NotItsHash)
        );
        assert!(
            bytes.len() <= 160 + 34 * 4,
            "the manifest stays within its bound"
        );
    }

    #[test]
    fn breakpoints_that_do_not_rise_or_pass_the_parts_are_refused() {
        let parts = || vec![EvidenceRef::Blob(ContentHash::of(b"p")); 3];
        let hash = ContentHash::of(b"");
        for breakpoints in [vec![0], vec![0, 1], vec![2, 2], vec![3, 1], vec![1, 3, 2]] {
            assert_eq!(
                Manifest::new(parts(), breakpoints, 3, hash),
                Err(ManifestError::BreakpointsNotRising)
            );
        }
        for breakpoints in [vec![4], vec![1, 2, 3, 4], vec![u64::MAX]] {
            assert_eq!(
                Manifest::new(parts(), breakpoints, 3, hash),
                Err(ManifestError::BreakpointPastParts)
            );
        }
        assert_eq!(
            Manifest::new(vec![], vec![1], 0, hash),
            Err(ManifestError::BreakpointPastParts)
        );
        for breakpoints in [vec![], vec![3], vec![1, 2, 3], vec![2, 3]] {
            let manifest = Manifest::new(parts(), breakpoints.clone(), 3, hash)
                .expect("rising breakpoints within the parts");
            assert_eq!(manifest.breakpoints(), breakpoints);
            assert_eq!(Manifest::from_bytes(&manifest.to_bytes()), Ok(manifest));
        }
    }

    #[test]
    fn a_format_above_the_binarys_is_refused_as_newer() {
        let fields = golden().to_bytes()[1..].to_vec();
        for (format, stored) in [(&[0x02][..], 2), (&[0x80, 0x01][..], 128)] {
            let bytes = [format, &fields].concat();
            assert_eq!(
                Manifest::from_bytes(&bytes),
                Err(ManifestError::NewerFormat {
                    stored,
                    reader: MANIFEST_FORMAT
                })
            );
        }
        let max = [&[0xff; 9][..], &[0x01], &fields].concat();
        assert_eq!(
            Manifest::from_bytes(&max),
            Err(ManifestError::NewerFormat {
                stored: u64::MAX,
                reader: MANIFEST_FORMAT
            })
        );
    }

    #[test]
    fn bytes_that_are_no_manifest_are_malformed() {
        let bytes = golden().to_bytes();
        let zero_format = [&[0x00][..], &bytes[1..]].concat();
        let trailing = [&bytes[..], &[0x00]].concat();
        for bad in [
            &[][..],
            &zero_format,
            &trailing,
            &bytes[..bytes.len() - 1],
            &[0x01],
        ] {
            assert_eq!(Manifest::from_bytes(bad), Err(ManifestError::Malformed));
        }
        // Breakpoints 3 then 1 at the place of 1, 3, 4: the decoded fields pass through the constructor's checks.
        let mut falling = bytes.clone();
        let at = falling.len() - 32 - 2 - 3;
        falling[at..at + 3].copy_from_slice(&[0x03, 0x01, 0x04]);
        assert_eq!(
            Manifest::from_bytes(&falling),
            Err(ManifestError::BreakpointsNotRising)
        );
    }

    #[test]
    fn the_labels_are_kind_labels() {
        for (label, text) in [
            (TraceLabel::Request, "request"),
            (TraceLabel::Output, "output"),
            (TraceLabel::Checkpoint, "checkpoint"),
        ] {
            assert_eq!(label.kind().as_str(), text);
            assert_eq!(TraceLabel::of(&label.kind()), Some(label));
        }
        let other = TraceKind::new("tool").expect("a lowercase label");
        assert_eq!(TraceLabel::of(&other), None);
        assert_eq!(TraceLabel::ALL.len(), 3);
    }

    #[test]
    fn rebuild_joins_the_parts_and_checks_length_and_hash() {
        let parts: [&[u8]; 4] = [b"ab", b"", b"\xff\xfe", b"c"];
        let whole = parts.concat();
        let refs = vec![EvidenceRef::Blob(ContentHash::of(b"x")); 4];
        let manifest = |len, hash| {
            Manifest::new(refs.clone(), vec![1, 2, 4], len, hash).expect("rising breakpoints")
        };
        let read = |index: usize, _: &EvidenceRef| Ok(parts[index].to_vec());
        let prompt = manifest(5, ContentHash::of(&whole))
            .rebuild(read)
            .expect("the parts make the prompt");
        assert_eq!(prompt.bytes(), &whole[..]);
        assert_eq!(prompt.breakpoint_offsets(), &[2, 2, 5]);
        assert_eq!(
            manifest(6, ContentHash::of(&whole)).rebuild(read),
            Err(TraceError::LengthMismatch {
                stated: 6,
                actual: 5
            })
        );
        assert_eq!(
            manifest(5, ContentHash::of(b"abc")).rebuild(read),
            Err(TraceError::PromptHashMismatch)
        );
        let calls = std::cell::Cell::new(0);
        let failing = |index: usize, _: &EvidenceRef| {
            calls.set(calls.get() + 1);
            if index == 2 {
                Err(TraceError::MissingPart(index))
            } else {
                Ok(parts[index].to_vec())
            }
        };
        assert_eq!(
            manifest(5, ContentHash::of(&whole)).rebuild(failing),
            Err(TraceError::MissingPart(2))
        );
        assert_eq!(calls.get(), 3, "the rebuild stops at the first refusal");
    }
}
