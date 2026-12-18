//! A model request is a `TraceEntry` of kind `request` whose payload is a manifest blob. Concatenating the
//! referenced parts in manifest order reconstructs the prompt's bytes.

use std::fmt;

use crate::port_error::PortError;
use crate::records::{
    Bounded, CompartmentId, ContentHash, Cost, EvidenceRef, InstructionVersion, Locator,
    ModelVersion, RunId, ScopeId, TaskId, Timestamp, TraceId, TraceKind,
};

/// The format number `Manifest::to_bytes` writes first; `Manifest::from_bytes` refuses a higher one. The number
/// covers the bytes and the accepted values of the four fields and of the types they embed (`EvidenceRef`, the
/// minted ids and `ContentHash`): a change to any of them raises it in the same commit, and the reader then
/// keeps a decoder for each earlier format.
pub const MANIFEST_FORMAT: u64 = 1;

/// The longest manifest, its format number included, that `Manifest::to_bytes` writes and
/// `Manifest::from_bytes` reads: 1 MiB, room for about 30,000 parts. The bound limits the decoder's input, the
/// writer's output and the kernel's read of a stored manifest's blob. It never falls, so
/// every manifest written under it stays readable. A raise changes the manifests a format accepts, so it raises
/// [`MANIFEST_FORMAT`] in the same commit, and a reader of the earlier format refuses the new manifests:
/// `Manifest::from_bytes` returns `ManifestError::NewerFormat`, and the kernel returns
/// `TraceError::MalformedManifest(ManifestError::TooLong)` for a stored blob longer than `MAX_MANIFEST_LEN`.
pub const MAX_MANIFEST_LEN: usize = 1 << 20;

/// Each label has a stable string representation in the digest computed by [`run_entry_id`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TraceLabel {
    /// A model request, whose payload is a manifest.
    Request,
    /// A model's output.
    Output,
    /// A model output whose successor input committed first.
    LateOutput,
    /// A checkpoint. The step's checkpoint entry carries this label through the fenced step commit; a host can
    /// also record a checkpoint of its own through `Kernel::record_trace`, and `Kernel::begin_run` records a
    /// run's checkpoint at position 0.
    Checkpoint,
    /// The bytes a run appended for one model turn.
    Input,
    /// A model turn's fault: the payload is the fault class's fixed name.
    Fault,
}

impl TraceLabel {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Request => "request",
            Self::Output => "output",
            Self::LateOutput => "late-output",
            Self::Checkpoint => "checkpoint",
            Self::Input => "input",
            Self::Fault => "fault",
        }
    }

    /// # Panics
    ///
    /// Never: each `as_str` value satisfies the `TraceKind` label constraints.
    #[must_use]
    pub fn kind(self) -> TraceKind {
        TraceKind::new(self.as_str()).expect("each trace label is a valid kind label")
    }
}

/// The version byte that opens the input of [`run_entry_id`]'s digest. A change of the framing takes a new version.
const RUN_ENTRY_ENCODING: u8 = 1;

/// The id of `run`'s entry under `label` at `position`: `TraceId::mint(t, draw)`, where `t` is the run id's time
/// part (its bytes 0 to 5 as big-endian milliseconds) and `draw` the first 16 bytes, as a big-endian number, of
/// the BLAKE3 digest of the version byte and then each field as its length in 8 little-endian bytes and its
/// bytes: the label's text, the run id's 16 bytes and `position` in 8 little-endian bytes. The id's bytes 0 to 5
/// are the run id's, and its bytes 6 to 15 are the digest's. Positions count from 0, and a model turn's entries
/// share their turn's position, so a second kernel handle finds a run's entries by key.
///
/// # Panics
///
/// Never: six bytes of milliseconds lie inside the 48-bit time range of an id.
#[must_use]
pub fn run_entry_id(run: RunId, label: TraceLabel, position: u64) -> TraceId {
    let run = run.to_bytes();
    let mut frame = [0; 1 + 3 * 8 + TraceKind::MAX_LEN + 16 + 8];
    frame[0] = RUN_ENTRY_ENCODING;
    let mut end = 1;
    for field in [label.as_str().as_bytes(), &run, &position.to_le_bytes()] {
        frame[end..end + 8].copy_from_slice(&(field.len() as u64).to_le_bytes());
        end += 8;
        frame[end..end + field.len()].copy_from_slice(field);
        end += field.len();
    }
    let digest = blake3::hash(&frame[..end]);
    let mut head = [0; 16];
    head.copy_from_slice(&digest.as_bytes()[..16]);
    let mut millis = [0; 8];
    millis[2..].copy_from_slice(&run[..6]);
    let at = Timestamp::from_millis(u64::from_be_bytes(millis));
    TraceId::mint(at, u128::from_be_bytes(head))
        .expect("a run id's time part lies inside the id range")
}

/// The values a trace entry takes from its caller, the host. The kernel copies them into the entry as given:
/// it reads no task record and checks no field against another, so the host supplies a task, a scope and a
/// compartment that belong together.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TraceContext {
    pub task: TaskId,
    pub run: RunId,
    /// What this entry spent.
    pub cost: Cost,
    pub scope: ScopeId,
    /// The compartment whose stores hold the entry's blob and every part a request lists.
    pub compartment: CompartmentId,
    pub model_version: Option<ModelVersion>,
    pub instruction_version: Option<InstructionVersion>,
}

impl TraceContext {
    /// A context with no model version and no instruction version; a caller sets either field after.
    #[must_use]
    pub fn new(
        task: TaskId,
        run: RunId,
        cost: Cost,
        scope: ScopeId,
        compartment: CompartmentId,
    ) -> Self {
        Self {
            task,
            run,
            cost,
            scope,
            compartment,
            model_version: None,
            instruction_version: None,
        }
    }
}

/// A trace entry's payload as the caller gives it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TracePayload {
    /// Bytes the kernel puts in the blob store of the entry's compartment before it commits the entry.
    Bytes(Vec<u8>),
    /// Bytes held elsewhere: the kernel stores the locator and the hash as given, as `PayloadRef::Fetchable`,
    /// and fetches, hashes and checks nothing at recording. `hash` is the hash of the bytes at `locator`.
    Pointer { locator: Locator, hash: ContentHash },
}

/// A model request as references. `parts` lists the prompt's parts in order; `total_len` and `prompt_hash` are the
/// whole prompt's length and `ContentHash`. Each breakpoint counts the parts after which a cached prefix ends: the
/// breakpoints rise strictly, from at least 1 to at most the count of parts.
///
/// The bytes are the varint of [`MANIFEST_FORMAT`] and then the `postcard` encoding of the four fields in their
/// declaration order, the shape `from_bytes` decodes for format 1. With at most four breakpoints, `to_bytes` writes
/// at most 160 bytes plus 34 for each part. `from_bytes` also reads longer, non-canonical varints of the same
/// fields: the format number and the integers up to ten bytes, a part's tag up to five, and each list's count as
/// `postcard` reads a `usize`, up to ten bytes on a 64-bit target.
#[derive(Debug, Clone, PartialEq, Eq)]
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

    /// The manifest's bytes at [`MANIFEST_FORMAT`]. The output stops at the first byte past
    /// [`MAX_MANIFEST_LEN`], which is `TooLong`, so the buffer it asks for never passes the bound.
    pub fn to_bytes(&self) -> Result<Vec<u8>, ManifestError> {
        let fields: Fields<&[EvidenceRef], &[u64]> = (
            &self.parts,
            &self.breakpoints,
            self.total_len,
            self.prompt_hash,
        );
        postcard::serialize_with_flavor(&(MANIFEST_FORMAT, fields), Bounded::new(MAX_MANIFEST_LEN))
            .map_err(|error| match error {
                postcard::Error::SerializeBufferFull => ManifestError::TooLong,
                other => unreachable!("a manifest serializes into a bounded buffer: {other}"),
            })
    }

    /// Reads bytes of any format up to [`MANIFEST_FORMAT`]. It refuses, in this order: bytes that hold no
    /// readable format number with `Malformed`, at any length; a format number above [`MANIFEST_FORMAT`] with
    /// `NewerFormat`; a format of 0 with `Malformed`; bytes longer than [`MAX_MANIFEST_LEN`] with `TooLong`; bytes
    /// that break the format's wire shape and trailing bytes with `Malformed`. Decoded fields then go through
    /// [`Manifest::new`], whose breakpoint refusals it returns unchanged.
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
        if bytes.len() > MAX_MANIFEST_LEN {
            return Err(ManifestError::TooLong);
        }
        let fields = match format {
            1 => postcard::take_from_bytes::<Fields>(rest),
            _ => unreachable!("every format from 1 to MANIFEST_FORMAT has its decoder"),
        };
        match fields {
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
    /// `total_len`. A sum past `u64::MAX` differs from every `total_len`.
    pub fn check_len(&self, actual: u128) -> Result<(), TraceError> {
        if actual == u128::from(self.total_len) {
            Ok(())
        } else {
            Err(TraceError::LengthMismatch {
                stated: self.total_len,
                actual,
            })
        }
    }

    /// `rebuild` calls `read` in manifest order with zero-based part indices and concatenates the returned bytes;
    /// it stops at the first `read` error, so a part's refusal comes before the length and hash checks. `read`
    /// returns the verified bytes of the part its reference names: `rebuild` itself checks only the joined
    /// length and then the whole hash, which prove the prompt's bytes and leave the boundaries between parts to
    /// `read`. `Out::join` uses the first nonempty part's `read` buffer as the prompt buffer. When a
    /// reservation fails, or the running sum first passes `total_len`, it releases the bytes it holds, then keeps
    /// reading and summing the parts, and hashing them while the sum stays within `total_len`. A sum
    /// equal to `total_len` whose hash differs from `prompt_hash` is `TraceError::PromptHashMismatch` whether or
    /// not its bytes are held; a matching sum and hash whose bytes it released is `TraceError::PromptTooLarge`.
    /// When the parts match `total_len` and `prompt_hash`, `rebuild` returns the prompt with the ending byte
    /// offset of each breakpoint's prefix. A failed reservation is all the refusal detects: it bounds no other
    /// allocation, and an allocator that overcommits memory can grant a reservation the host cannot back. The
    /// rebuild sets no bound on a prompt's bytes; that bound is set from the runner's measurements of real
    /// requests, in the runner's package.
    pub fn rebuild<F>(&self, read: F) -> Result<Prompt, TraceError>
    where
        F: FnMut(usize, &EvidenceRef) -> Result<Vec<u8>, TraceError>,
    {
        let joined = self.join(read)?;
        self.check_len(joined.actual)?;
        if joined.hash != *self.prompt_hash.as_bytes() {
            return Err(TraceError::PromptHashMismatch);
        }
        let (Some(bytes), Some(breakpoints)) = (joined.bytes, joined.offsets) else {
            return Err(TraceError::PromptTooLarge);
        };
        Ok(Prompt { bytes, breakpoints })
    }

    /// Reads every part in order, sums the lengths and hashes the bytes while the sum stays within `total_len`.
    /// Until the first nonempty part, `Out::Empty` counts the breakpoints passed, each at offset zero. If the
    /// first nonempty part fits within `total_len`, `Out::join` reuses its buffer as the prompt buffer and then
    /// reserves space for `self.breakpoints.len()` offsets, then the remaining bytes up to `total_len`. If every
    /// part is empty, `join` reserves space for all offsets after the last read. A failed reservation or a
    /// running length above `total_len` releases both buffers, and `join` continues reading in manifest order
    /// until a read fails or the parts end.
    fn join<F>(&self, mut read: F) -> Result<Joined, TraceError>
    where
        F: FnMut(usize, &EvidenceRef) -> Result<Vec<u8>, TraceError>,
    {
        let mut out = Out::Empty(0);
        let mut actual: u128 = 0;
        let mut hasher = blake3::Hasher::new();
        let mut breakpoints = self.breakpoints.iter().copied().peekable();
        for (index, part) in self.parts.iter().enumerate() {
            let part = read(index, part)?;
            actual += part.len() as u128;
            out = if actual <= u128::from(self.total_len) {
                hasher.update(&part);
                out.join(part, self.total_len, self.breakpoints.len())
            } else {
                Out::Released
            };
            if breakpoints.next_if_eq(&(index as u64 + 1)).is_some() {
                out.breakpoint(actual as u64);
            }
        }
        let (bytes, offsets) = match out {
            Out::Empty(zeros) => match zero_offsets(zeros, self.breakpoints.len()) {
                Some(offsets) => (Some(Vec::new()), Some(offsets)),
                None => (None, None),
            },
            Out::Held(bytes, offsets) => (Some(bytes), Some(offsets)),
            Out::Released => (None, None),
        };
        Ok(Joined {
            bytes,
            offsets,
            actual,
            hash: *hasher.finalize().as_bytes(),
        })
    }
}

/// `count` is the manifest's total breakpoint count, so one reservation covers all offsets; `zeros` counts the
/// breakpoints already passed at offset zero. `None` is a failed reservation.
fn zero_offsets(zeros: usize, count: usize) -> Option<Vec<u64>> {
    let mut offsets = Vec::new();
    offsets.try_reserve_exact(count).ok()?;
    offsets.resize(zeros, 0);
    Some(offsets)
}

/// The state of `Manifest::join`. `Empty` counts the breakpoints passed before the first nonempty part, each at
/// offset zero. `Held` holds the prompt's bytes and the breakpoint offsets. A reservation failure or a running
/// sum above `total_len` moves `Out` to `Released`.
enum Out {
    Empty(usize),
    Held(Vec<u8>, Vec<u64>),
    Released,
}

impl Out {
    /// `Manifest::join` calls `Out::join` only when the running sum, including `part`, is at most `total_len`.
    /// The first nonempty `part` becomes the prompt's buffer. After the reader returns `part`, `Out::join`
    /// reserves room for `count` offsets, then grows the buffer by the rest of `total_len` while it holds them.
    /// A failed reservation moves `Out` to `Released`.
    fn join(self, part: Vec<u8>, total_len: u64, count: usize) -> Self {
        match self {
            Self::Empty(zeros) if part.is_empty() => Self::Empty(zeros),
            Self::Empty(zeros) => {
                let mut bytes = part;
                let rest = usize::try_from(total_len)
                    .ok()
                    .and_then(|total| total.checked_sub(bytes.len()));
                if let Some(offsets) = zero_offsets(zeros, count)
                    && rest.is_some_and(|rest| bytes.try_reserve_exact(rest).is_ok())
                {
                    Self::Held(bytes, offsets)
                } else {
                    Self::Released
                }
            }
            Self::Held(mut bytes, offsets) => {
                bytes.extend_from_slice(&part);
                Self::Held(bytes, offsets)
            }
            Self::Released => Self::Released,
        }
    }

    /// `at` is the byte length of the prefix that ends at the breakpoint.
    fn breakpoint(&mut self, at: u64) {
        match self {
            Self::Empty(zeros) => *zeros += 1,
            Self::Held(_, offsets) => offsets.push(at),
            Self::Released => {}
        }
    }
}

/// The parts as `Manifest::join` read them: their bytes and breakpoint offsets while the sum stayed within
/// `total_len` and each reservation succeeded, the sum, and the hash of the parts' bytes in order while the sum
/// stayed within `total_len`, which is the whole prompt's hash when the sum equals it.
struct Joined {
    bytes: Option<Vec<u8>>,
    offsets: Option<Vec<u64>>,
    actual: u128,
    hash: [u8; 32],
}

/// The four fields of format 1 in their stored order: owned lists to read, borrowed ones to write.
type Fields<P = Vec<EvidenceRef>, B = Vec<u64>> = (P, B, u64, ContentHash);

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

/// Why a manifest could not be built, written or read.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ManifestError {
    /// `Manifest::new` or a decode: the breakpoints do not rise strictly from at least 1.
    BreakpointsNotRising,
    /// `Manifest::new` or a decode: a breakpoint is above the count of parts.
    BreakpointPastParts,
    /// A decode: the bytes are at a format above the reader's.
    NewerFormat { stored: u64, reader: u64 },
    /// A decode: a format of 0, a cut or trailing byte, or a field that breaks the wire format.
    Malformed,
    /// `Manifest::from_blob`: the bytes the blob port returned do not match the hash that names them.
    NotItsHash,
    /// `Manifest::to_bytes`, a decode or the kernel's read of a stored manifest: the bytes are longer than
    /// [`MAX_MANIFEST_LEN`].
    TooLong,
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
            Self::TooLong => write!(f, "the manifest is longer than {MAX_MANIFEST_LEN} bytes"),
        }
    }
}

impl std::error::Error for ManifestError {}

/// Why a trace method refused. Part indices count from zero across the whole prompt. Recording and rebuilding
/// read a part the same way, so each part refusal comes from both. `Kernel::record_model_request` returns
/// `MalformedManifest` and each part and length refusal before it writes anything, so such a refusal leaves no
/// blob and no record of this call. `IdUnavailable` and `Port` can follow the put of a payload's blob.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TraceError {
    /// A rebuild: no trace entry has the id.
    UnknownTrace,
    /// A rebuild: the entry's kind is other than `request`, or its payload is a pointer.
    NotARequest,
    /// Recording: `Manifest::to_bytes` refuses the supplied manifest as `TooLong`. A rebuild: the stored bytes
    /// do not match their hash, are at a newer format, are longer than the bound or do not decode.
    /// The kernel returns `TooLong` for a stored blob longer than `MAX_MANIFEST_LEN` before `Manifest::from_blob`
    /// runs.
    MalformedManifest(ManifestError),
    /// A rebuild: the entry's compartment holds no blob of the manifest's hash.
    MissingManifest,
    /// The part's event or trace record is absent, or the entry's compartment holds no blob of the part's hash,
    /// which covers a blob that only another compartment holds.
    MissingPart(usize),
    /// The part's event or trace record belongs to another compartment.
    ForeignPart(usize),
    /// The bytes the blob port returned for the part do not match the part's hash.
    PartMismatch(usize),
    /// The part names a trace entry whose payload is a pointer.
    PointerPart(usize),
    /// The parts' summed length differs from the stated `total_len`.
    LengthMismatch { stated: u64, actual: u128 },
    /// A rebuild: the whole prompt's hash differs from the stated `prompt_hash`, which recording trusts.
    PromptHashMismatch,
    /// Recording: no trace id can be minted at the clock's time. A payload of bytes is already put.
    IdUnavailable,
    /// A port failed. A read, the blob put and the store clock give the adapter's `PortError` unchanged, so
    /// `OutcomeUnknown` can come from a failed read or put that submitted no entry. An adapter that checks a
    /// blob's hash on read and refuses the read gives this, with no part index. The entry's commit gives a
    /// `PortError` the kernel builds, its detail the commit's result: `Conflict`, `Fenced` and `Invalid`, which
    /// commit nothing, are `Refused`; `Unavailable` and any later result, which may have applied, are
    /// `OutcomeUnknown`.
    /// When a read returns `BoundedBlob::Longer(len)` with `len <= bound`, the kernel builds an `OutcomeUnknown`.
    Port(PortError),
    /// A rebuild: every part read and the summed length and the whole hash matched, but reserving room for the
    /// prompt's bytes or its breakpoint offsets failed, so no prompt is held. Recording holds one part at a time,
    /// so a request it recorded, such as a small manifest that repeats a large blob, can be refused so at
    /// rebuild. It stands for a failed reservation alone: no bound on a prompt's bytes stands here, and that
    /// bound is set from the runner's measurements of real requests, in the runner's package.
    PromptTooLarge,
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
            Self::PromptTooLarge => f.write_str(
                "room for the prompt's bytes or its breakpoint offsets could not be reserved",
            ),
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
    use super::{
        MANIFEST_FORMAT, MAX_MANIFEST_LEN, Manifest, ManifestError, TraceError, TraceLabel,
    };
    use crate::port_error::{PortError, PortErrorKind};
    use crate::records::{ContentHash, EventId, EvidenceRef, TraceId};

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

    fn bytes_of(manifest: &Manifest) -> Vec<u8> {
        manifest
            .to_bytes()
            .expect("the manifest is within its bound")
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

    /// The golden manifest at format 1, built from a literal for each field. These bytes stay as they are when
    /// the format is raised: a later reader reads them still.
    fn format_1_bytes() -> Vec<u8> {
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
        expected
    }

    #[test]
    fn the_reader_reads_the_format_1_golden_bytes() {
        let literal = format_1_bytes();
        assert_eq!(hex(ContentHash::of(&literal).as_bytes()), GOLDEN_HASH);
        assert_eq!(Manifest::from_bytes(&literal), Ok(golden()));
        assert_eq!(
            Manifest::from_blob(&literal, &ContentHash::of(&literal)),
            Ok(golden())
        );
        let mut flipped = literal.clone();
        flipped[1] ^= 1;
        assert_eq!(
            Manifest::from_blob(&flipped, &ContentHash::of(&literal)),
            Err(ManifestError::NotItsHash)
        );
    }

    /// The writer's pin: at a raised format this test moves to the new format's bytes, and the reader's test
    /// above keeps format 1.
    #[test]
    fn the_writer_writes_the_golden_bytes() {
        assert_eq!(MANIFEST_FORMAT, 1);
        assert_eq!(hex(&bytes_of(&golden())), hex(&format_1_bytes()));
    }

    /// Padding is read as the value it pads, and a part's tag that format 1 never wrote is malformed.
    #[test]
    fn the_format_1_reader_reads_padded_varints_and_refuses_an_unused_tag() {
        let literal = format_1_bytes();
        let padded_format = [&[0x81, 0x00][..], &literal[1..]].concat();
        let padded_count = [&[0x01, 0x84, 0x00][..], &literal[2..]].concat();
        for padded in [padded_format, padded_count] {
            assert_eq!(Manifest::from_bytes(&padded), Ok(golden()));
        }
        let mut unused = literal.clone();
        unused[2] = 0x03; // the first part's tag
        assert_eq!(Manifest::from_bytes(&unused), Err(ManifestError::Malformed));
    }

    #[test]
    fn multibyte_varints_have_golden_bytes() {
        let event = EvidenceRef::Event(EventId::from_bytes(EVENT));
        let prompt = ContentHash::of(b"the whole prompt");
        let manifest = Manifest::new(vec![event; 128], vec![128], 1 << 32, prompt)
            .expect("one breakpoint at the part count");
        let mut expected = vec![0x01, 0x80, 0x01]; // the format number, 1; 128 parts
        for _ in 0..128 {
            expected.push(0x00); // an event
            expected.extend_from_slice(&EVENT);
        }
        expected.extend_from_slice(&[0x01, 0x80, 0x01]); // one breakpoint: 128
        expected.extend_from_slice(&[0x80, 0x80, 0x80, 0x80, 0x10]); // total_len 2^32
        expected.extend_from_slice(&unhex(PROMPT));
        assert_eq!(hex(&bytes_of(&manifest)), hex(&expected));
        assert_eq!(Manifest::from_bytes(&expected), Ok(manifest));
    }

    /// The match has no wildcard arm, so a new kind of part fails to build here, beside the format number that
    /// its stored form raises.
    #[test]
    fn each_kind_of_part_has_its_format_1_tag() {
        assert_eq!(MANIFEST_FORMAT, 1);
        for part in [
            EvidenceRef::Event(EventId::from_bytes(EVENT)),
            EvidenceRef::Trace(TraceId::from_bytes(TRACE)),
            EvidenceRef::Blob(ContentHash::of(b"blob part")),
        ] {
            let tag = match part {
                EvidenceRef::Event(_) => 0x00,
                EvidenceRef::Trace(_) => 0x01,
                EvidenceRef::Blob(_) => 0x02,
            };
            let manifest =
                Manifest::new(vec![part], vec![], 0, ContentHash::of(b"")).expect("no breakpoints");
            assert_eq!(bytes_of(&manifest)[..3], [0x01, 0x01, tag]);
        }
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
            assert_eq!(Manifest::from_bytes(&bytes_of(&manifest)), Ok(manifest));
        }
    }

    #[test]
    fn a_format_above_the_binarys_is_refused_as_newer() {
        let fields = format_1_bytes()[1..].to_vec();
        let newer = |stored| ManifestError::NewerFormat {
            stored,
            reader: MANIFEST_FORMAT,
        };
        for (format, stored) in [(&[0x02][..], 2), (&[0x80, 0x01][..], 128)] {
            let bytes = [format, &fields].concat();
            assert_eq!(Manifest::from_bytes(&bytes), Err(newer(stored)));
        }
        let max = [&[0xff; 9][..], &[0x01], &fields].concat();
        assert_eq!(Manifest::from_bytes(&max), Err(newer(u64::MAX)));
        // A newer format's body need not read as format 1: the format number alone decides.
        for body in [&[][..], &[0xff][..], &[0x04, 0x07]] {
            let bytes = [&[0x02][..], body].concat();
            assert_eq!(Manifest::from_bytes(&bytes), Err(newer(2)));
        }
    }

    #[test]
    fn bytes_that_are_no_manifest_are_malformed() {
        let bytes = format_1_bytes();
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
        // A list count far past the bytes that follow is refused, for the parts and for the breakpoints.
        let huge = [0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0x01];
        let parts = [&[0x01][..], &huge].concat();
        let breakpoints = [&[0x01, 0x00][..], &huge].concat();
        for bad in [parts, breakpoints] {
            assert_eq!(Manifest::from_bytes(&bad), Err(ManifestError::Malformed));
        }
    }

    /// A manifest of exactly `MAX_MANIFEST_LEN` bytes with `total_len` 0: the format byte, a 3-byte count of
    /// parts, the events and blobs, an empty breakpoint list, `total_len` and the 32-byte hash.
    fn at_the_bound() -> Manifest {
        let body = MAX_MANIFEST_LEN - (1 + 3 + 1 + 1 + 32);
        let blobs = (0..17)
            .find(|blobs| (body - 33 * blobs).is_multiple_of(17))
            .expect("17 and 33 are coprime");
        let events = (body - 33 * blobs) / 17;
        let mut parts = vec![EvidenceRef::Event(EventId::from_bytes(EVENT)); events];
        parts.extend(vec![
            EvidenceRef::Blob(ContentHash::of(b"blob part"));
            blobs
        ]);
        Manifest::new(parts, vec![], 0, ContentHash::of(b"")).expect("no breakpoints")
    }

    #[test]
    fn a_manifest_past_its_bound_is_neither_written_nor_read() {
        assert_eq!(MAX_MANIFEST_LEN, 1_048_576, "format 1 reads 1 MiB");
        let exact = at_the_bound();
        let bytes = bytes_of(&exact);
        assert_eq!(bytes.len(), MAX_MANIFEST_LEN);
        assert!(
            bytes.capacity() <= MAX_MANIFEST_LEN,
            "the writer never asks for more than the bound"
        );
        assert_eq!(Manifest::from_bytes(&bytes), Ok(exact.clone()));
        // The same parts with a total_len of 128, a varint of two bytes: one byte past the bound.
        let over = Manifest::new(exact.parts().to_vec(), vec![], 128, exact.prompt_hash())
            .expect("no breakpoints");
        assert_eq!(over.to_bytes(), Err(ManifestError::TooLong));
        let hash_at = bytes.len() - 32;
        let longer = [&bytes[..hash_at - 1], &[0x80, 0x01], &bytes[hash_at..]].concat();
        assert_eq!(longer.len(), MAX_MANIFEST_LEN + 1);
        assert_eq!(Manifest::from_bytes(&longer), Err(ManifestError::TooLong));
        assert_eq!(
            Manifest::from_blob(&longer, &ContentHash::of(&bytes)),
            Err(ManifestError::NotItsHash),
            "the hash is checked before the length"
        );
        assert_eq!(
            Manifest::from_blob(&longer, &ContentHash::of(&longer)),
            Err(ManifestError::TooLong)
        );
        // The format checks come first.
        let mut newer = longer.clone();
        newer[0] = 0x02;
        assert_eq!(
            Manifest::from_bytes(&newer),
            Err(ManifestError::NewerFormat {
                stored: 2,
                reader: MANIFEST_FORMAT
            })
        );
        newer[0] = 0x00;
        assert_eq!(Manifest::from_bytes(&newer), Err(ManifestError::Malformed));
        // A list of one-byte breakpoints past the bound is refused before any field is decoded.
        let count = u32::try_from(MAX_MANIFEST_LEN).expect("the bound fits u32");
        let mut breakpoints = vec![0x01, 0x00];
        breakpoints.extend(postcard::to_allocvec(&count).expect("a varint"));
        breakpoints.resize(MAX_MANIFEST_LEN + 1, 0x00);
        assert_eq!(
            Manifest::from_bytes(&breakpoints),
            Err(ManifestError::TooLong)
        );
    }

    #[test]
    fn a_manifest_gives_back_the_fields_it_was_built_from() {
        let manifest = golden();
        assert_eq!(manifest.parts().len(), 4);
        let event = EvidenceRef::Event(EventId::from_bytes(EVENT));
        let parts = [
            event,
            EvidenceRef::Trace(TraceId::from_bytes(TRACE)),
            EvidenceRef::Blob(ContentHash::of(b"blob part")),
            event,
        ];
        assert_eq!(
            manifest.parts(),
            parts,
            "the parts by identity, in the order given"
        );
        assert_eq!(manifest.breakpoints(), [1, 3, 4]);
        assert_eq!(manifest.total_len(), 300);
        assert_eq!(hex(manifest.prompt_hash().as_bytes()), PROMPT);
    }

    #[test]
    fn each_refusal_has_its_text() {
        let newer = ManifestError::NewerFormat {
            stored: 2,
            reader: 1,
        };
        for (error, text) in [
            (
                ManifestError::BreakpointsNotRising,
                "the breakpoints do not rise strictly from at least 1",
            ),
            (
                ManifestError::BreakpointPastParts,
                "a breakpoint passes the count of parts",
            ),
            (newer, "the manifest is at format 2, above the reader's 1"),
            (ManifestError::Malformed, "the bytes are no manifest"),
            (
                ManifestError::NotItsHash,
                "the manifest's bytes do not match their hash",
            ),
            (
                ManifestError::TooLong,
                "the manifest is longer than 1048576 bytes",
            ),
        ] {
            assert_eq!(error.to_string(), text);
        }
        let port = PortError::new(PortErrorKind::Refused, "busy");
        let length = TraceError::LengthMismatch {
            stated: 3,
            actual: 1 << 64,
        };
        for (error, text) in [
            (TraceError::UnknownTrace, "no trace entry has that id"),
            (
                TraceError::NotARequest,
                "the trace entry is no model request",
            ),
            (
                TraceError::MalformedManifest(ManifestError::Malformed),
                "the manifest is malformed: the bytes are no manifest",
            ),
            (TraceError::MissingManifest, "the manifest blob is missing"),
            (TraceError::MissingPart(2), "part 2 is missing"),
            (
                TraceError::ForeignPart(3),
                "part 3 lies in another compartment",
            ),
            (
                TraceError::PartMismatch(4),
                "part 4's bytes do not match its hash",
            ),
            (TraceError::PointerPart(5), "part 5 names a pointer payload"),
            (
                length,
                "the prompt is 18446744073709551616 bytes, and the manifest states 3",
            ),
            (
                TraceError::PromptHashMismatch,
                "the prompt's hash differs from the manifest's",
            ),
            (TraceError::IdUnavailable, "no trace id could be minted"),
            (TraceError::Port(port), "a port failed: refused: busy"),
            (
                TraceError::PromptTooLarge,
                "room for the prompt's bytes or its breakpoint offsets could not be reserved",
            ),
        ] {
            assert_eq!(error.to_string(), text);
        }
    }

    #[test]
    fn the_labels_are_kind_labels() {
        for (label, text) in [
            (TraceLabel::Request, "request"),
            (TraceLabel::Output, "output"),
            (TraceLabel::Checkpoint, "checkpoint"),
        ] {
            assert_eq!(label.as_str(), text);
            assert_eq!(label.kind().as_str(), text);
        }
    }

    #[test]
    fn the_run_labels_are_kind_labels() {
        for (label, text) in [
            (TraceLabel::Input, "input"),
            (TraceLabel::Fault, "fault"),
            (TraceLabel::LateOutput, "late-output"),
        ] {
            assert_eq!(label.as_str(), text);
            assert_eq!(label.kind().as_str(), text);
        }
    }

    #[test]
    fn an_empty_manifest_rebuilds_an_empty_prompt_and_reads_nothing() {
        let empty = Manifest::new(vec![], vec![], 0, ContentHash::of(b"")).expect("no breakpoints");
        assert_eq!(Manifest::from_bytes(&bytes_of(&empty)), Ok(empty.clone()));
        let prompt = empty
            .rebuild(|_: usize, _: &EvidenceRef| panic!("no part is read"))
            .expect("the empty prompt rebuilds");
        assert_eq!(prompt.bytes(), b"");
        assert_eq!(prompt.breakpoint_offsets(), &[] as &[u64]);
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
        for (stated, hash) in [(6, ContentHash::of(&whole)), (6, ContentHash::of(b"abc"))] {
            assert_eq!(
                manifest(stated, hash).rebuild(read),
                Err(TraceError::LengthMismatch {
                    stated: 6,
                    actual: 5
                }),
                "the length is checked before the whole hash"
            );
        }
        assert_eq!(
            manifest(5, ContentHash::of(b"abc")).rebuild(read),
            Err(TraceError::PromptHashMismatch)
        );
        // A stated length below the first part's: the rebuild reads on, and states the whole sum.
        assert_eq!(
            manifest(1, ContentHash::of(&whole)).rebuild(read),
            Err(TraceError::LengthMismatch {
                stated: 1,
                actual: 5
            })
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
        for stated in [5, 1] {
            calls.set(0);
            assert_eq!(
                manifest(stated, ContentHash::of(&whole)).rebuild(failing),
                Err(TraceError::MissingPart(2)),
                "a part's refusal outranks the length check"
            );
            assert_eq!(calls.get(), 3, "the rebuild stops at the first refusal");
        }
    }

    #[test]
    fn a_sum_past_u64_is_compared_and_stated_whole() {
        let stated =
            |len| Manifest::new(vec![], vec![], len, ContentHash::of(b"")).expect("no breakpoints");
        let past = u128::from(u64::MAX) + 1;
        assert_eq!(stated(u64::MAX).check_len(u128::from(u64::MAX)), Ok(()));
        for (len, actual) in [(u64::MAX, past), (5, past + 5), (0, past)] {
            assert_eq!(
                stated(len).check_len(actual),
                Err(TraceError::LengthMismatch {
                    stated: len,
                    actual
                }),
                "the sum's high bits count"
            );
        }
    }

    /// Past `total_len`, the join releases the bytes and offsets it held and still sums every part; within it,
    /// the join hashes every part.
    #[test]
    fn a_join_past_total_len_holds_no_bytes() {
        let parts: [&[u8]; 4] = [b"ab", b"", b"\xff\xfe", b"c"];
        let refs = vec![EvidenceRef::Blob(ContentHash::of(b"x")); 4];
        let read = |index: usize, _: &EvidenceRef| Ok(parts[index].to_vec());
        for (stated, held) in [(5, true), (3, false), (0, false)] {
            let manifest = Manifest::new(refs.clone(), vec![1, 2, 4], stated, ContentHash::of(b""))
                .expect("rising breakpoints");
            let joined = manifest.join(read).expect("every part reads");
            assert_eq!(joined.actual, 5);
            if held {
                assert_eq!(joined.hash, *ContentHash::of(&parts.concat()).as_bytes());
            }
            assert_eq!(joined.bytes.is_some(), held);
            assert_eq!(joined.offsets.is_some(), held);
        }
    }
}
