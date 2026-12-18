//! Wrong variants of the directory adapter. Each variant runs the adapter's steps with one rule of the port
//! broken. A rule is a sentence of the port's documents: the rustdoc of `BlobStore` in
//! `crates/tod-core/src/ports/blob_store.rs`, and the decisions "A blob is keyed by its compartment and its
//! hash", "One port error, in its own module", "A chunk's new payloads are stored by one batch put" and "The
//! blob store port reads within a bound, and the trace path reads a manifest and its parts within theirs"
//! under `docs/decisions/`. A variant classified as `Rule::Unstated` exercises adapter-defined behavior.
//!
//! For `put` and `get` variants, the `BlobStore` defaults for `put_batch` and `get_within` call the variant's
//! `put` and `get`. The module `newer` holds the `put_batch` and `get_within` bodies of the other variants.

mod newer;

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::Write;
use std::path::PathBuf;
use std::sync::{Mutex, MutexGuard, PoisonError};

use tod_core::port_error::{PortError, PortErrorKind};
use tod_core::ports::blob_store::{BlobStore, BoundedBlob};
use tod_core::records::{CompartmentId, ContentHash, ScopeId, Timestamp};

use crate::{DirBlobStore, Durability, blob_name, compartment_name};

/// `Rule` classifies variants by documented port requirement; `Unstated` marks adapter-defined behavior.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Rule {
    PutReturnsTheHash,
    StoredBytesReadBack,
    RepeatKeepsOneBlob,
    MissingIsNone,
    CompartmentsApart,
    EmptyBytesAreABlob,
    SecondBlobLeavesFirst,
    ErrorKinds,
    BatchStoresEachPayload,
    BatchHashesInOrder,
    BatchOneBlobAHash,
    BatchEmptyIsOk,
    BatchCompartmentsApart,
    WithinAbsentAsGet,
    WithinBytesAtMostBound,
    LongerWithStoredLength,
    WithinZeroBound,
    WithinCompartmentsApart,
    WithinChecksLengthFirst,
    GetKeepsItsAnswers,
    Unstated,
}

impl Rule {
    pub const ALL: [Self; 21] = [
        Self::PutReturnsTheHash,
        Self::StoredBytesReadBack,
        Self::RepeatKeepsOneBlob,
        Self::MissingIsNone,
        Self::CompartmentsApart,
        Self::EmptyBytesAreABlob,
        Self::SecondBlobLeavesFirst,
        Self::ErrorKinds,
        Self::BatchStoresEachPayload,
        Self::BatchHashesInOrder,
        Self::BatchOneBlobAHash,
        Self::BatchEmptyIsOk,
        Self::BatchCompartmentsApart,
        Self::WithinAbsentAsGet,
        Self::WithinBytesAtMostBound,
        Self::LongerWithStoredLength,
        Self::WithinZeroBound,
        Self::WithinCompartmentsApart,
        Self::WithinChecksLengthFirst,
        Self::GetKeepsItsAnswers,
        Self::Unstated,
    ];

    /// `is_newer` selects the rules of `put_batch` and `get_within`.
    #[must_use]
    pub const fn is_newer(self) -> bool {
        matches!(
            self,
            Self::BatchStoresEachPayload
                | Self::BatchHashesInOrder
                | Self::BatchOneBlobAHash
                | Self::BatchEmptyIsOk
                | Self::BatchCompartmentsApart
                | Self::WithinAbsentAsGet
                | Self::WithinBytesAtMostBound
                | Self::LongerWithStoredLength
                | Self::WithinZeroBound
                | Self::WithinCompartmentsApart
                | Self::WithinChecksLengthFirst
                | Self::GetKeepsItsAnswers
        )
    }

    /// The rule in the words of the document that states it.
    #[must_use]
    pub const fn text(self) -> &'static str {
        match self {
            Self::PutReturnsTheHash => "`put` [...] returns [`ContentHash::of`] the bytes",
            Self::StoredBytesReadBack => {
                "`put` stores `bytes` in `compartment`; `get` returns `Some(bytes)` for a matching `(compartment, hash)`"
            }
            Self::RepeatKeepsOneBlob => {
                "A second put of the same bytes in the same compartment returns the same hash and keeps one blob"
            }
            Self::MissingIsNone => "`get` returns [...] `None` for a missing key",
            Self::CompartmentsApart => "Each compartment exposes only the blobs stored in it",
            Self::EmptyBytesAreABlob => "empty bytes as a blob",
            Self::SecondBlobLeavesFirst => "a second blob that leaves the first",
            Self::ErrorKinds => {
                "Each kind is defined by what the adapter knows of the call's effect"
            }
            Self::BatchStoresEachPayload => {
                "On `Ok` every payload of the batch is stored as `put` stores it"
            }
            Self::BatchHashesInOrder => "the hashes stand in input order",
            Self::BatchOneBlobAHash => {
                "the compartment keeps one blob a hash; a repeat of the batch is safe"
            }
            Self::BatchEmptyIsOk => "for an empty batch it answers `Ok` with no hash",
            Self::BatchCompartmentsApart => {
                "`put_batch(compartment, payloads)`, for one compartment; each compartment exposes only the blobs stored in it"
            }
            Self::WithinAbsentAsGet => {
                "`get_within` answers `Absent` exactly where `get` answers none"
            }
            Self::WithinBytesAtMostBound => {
                "`Within` with the bytes `get` answers where they are at most `bound` bytes"
            }
            Self::LongerWithStoredLength => "`Longer` with the stored length where they are more",
            Self::WithinZeroBound => "A bound of 0 answers `Within` for the empty blob alone",
            Self::WithinCompartmentsApart => {
                "Each compartment exposes only the blobs stored in it, read within a bound"
            }
            Self::WithinChecksLengthFirst => {
                "Adapters that store payloads must override it and check the stored length before copying bytes"
            }
            Self::GetKeepsItsAnswers => {
                "`get` keeps its signature, its sentence and its answers in every implementer"
            }
            Self::Unstated => "adapter-defined behavior",
        }
    }
}

/// Defines the variants once: each with its name, the rule it breaks and what it does.
macro_rules! mutants {
    ($($name:ident, $rule:ident, $what:literal;)+) => {
        /// One wrong variant of the adapter.
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        pub enum Mutant { $($name),+ }

        impl Mutant {
            pub const ALL: &[Self] = &[$(Self::$name),+];

            #[must_use]
            pub const fn name(self) -> &'static str {
                match self { $(Self::$name => stringify!($name)),+ }
            }

            /// The rule the variant breaks.
            #[must_use]
            pub const fn rule(self) -> Rule {
                match self { $(Self::$name => Rule::$rule),+ }
            }

            /// What the variant does in place of the adapter's step.
            #[must_use]
            pub const fn what(self) -> &'static str {
                match self { $(Self::$name => $what),+ }
            }
        }
    };
}

mutants! {
    HashCoversCompartment, PutReturnsTheHash, "put returns the hash of the compartment's bytes and the blob's bytes";
    HashCoversFirst64KiB, PutReturnsTheHash, "put returns the hash of the blob's first 65,536 bytes";
    RepeatReturnsAnotherHash, PutReturnsTheHash, "a second put of the same bytes returns another hash";
    PutStoresNothing, StoredBytesReadBack, "put returns the hash and writes no file";
    PutCutsAtZeroByte, StoredBytesReadBack, "put stores the bytes up to their first zero byte";
    PutStoresText, StoredBytesReadBack, "put stores the bytes as UTF-8 text, each other byte replaced";
    PutTranslatesLineEnds, StoredBytesReadBack, "put stores each carriage return and line feed as a line feed";
    PutCutsAt4096, StoredBytesReadBack, "put stores the first 4,096 bytes";
    PutShowsAtNextPut, StoredBytesReadBack, "put writes its blob's file at the handle's next put";
    GetAnswersOnce, StoredBytesReadBack, "get removes the blob it returns";
    GetAnswersNoneAfterMiss, StoredBytesReadBack, "get answers none for a key that an earlier get of the handle missed";
    ThirdBlobEvictsFirst, StoredBytesReadBack, "a compartment keeps the two blobs a handle put last";
    KeyIsFirstByte, StoredBytesReadBack, "a blob's file is named by the first byte of its hash";
    RepeatRefused, RepeatKeepsOneBlob, "a second put of the same bytes is refused";
    RepeatAppends, RepeatKeepsOneBlob, "a second put of the same bytes appends them to the blob's file";
    RepeatRemoves, RepeatKeepsOneBlob, "a second put of the same bytes removes the blob";
    RepeatOfEmptyRefused, RepeatKeepsOneBlob, "a second put of empty bytes is refused";
    ThirdPutRemoves, RepeatKeepsOneBlob, "a handle's third put of the same bytes removes the blob";
    RepeatKeepsSecondCopy, RepeatKeepsOneBlob, "a second put of the same bytes writes a second file beside the blob's";
    MissingIsEmptyBytes, MissingIsNone, "get answers empty bytes for a missing key";
    MissingIsRefused, MissingIsNone, "get answers `Refused` for a missing key";
    MissingAnswersNeighbour, MissingIsNone, "get answers the compartment's first blob for a missing key";
    OneCompartment, CompartmentsApart, "every call uses one compartment";
    CompartmentIsTimeBits, CompartmentsApart, "a compartment's directory is named by the id's 48 time bits";
    CompartmentIsDrawBits, CompartmentsApart, "a compartment's directory is named by the id's 80 drawn bits";
    CompartmentIsLowTwoBytes, CompartmentsApart, "a compartment's directory is named by the id's last two bytes";
    GetFallsBackToOthers, CompartmentsApart, "get reads a key its compartment lacks from the other compartments";
    PutLeaksToOthers, CompartmentsApart, "put writes its blob into every compartment the root holds";
    RepeatAcrossCompartments, CompartmentsApart, "put writes no file where another compartment holds the bytes";
    EmptyBlobShared, CompartmentsApart, "the empty blob stands once for every compartment";
    NewCompartmentCopiesABlob, CompartmentsApart, "a compartment's first put copies into it the first blob of the compartment the handle made before it";
    PutSkipsEmpty, EmptyBytesAreABlob, "put of empty bytes returns the hash and writes no file";
    EmptyFileIsAbsent, EmptyBytesAreABlob, "get answers none for a blob of no bytes";
    OneBlobACompartment, SecondBlobLeavesFirst, "put removes the compartment's other blobs";
    FaultAnswersRefused, ErrorKinds, "every failed step of a put or a get is answered `Refused`";
    GetSkipsHashCheck, Unstated, "get returns the stored bytes and compares no hash";
    PutWritesInPlace, Unstated, "put writes the bytes into the blob's file in place, in two parts";
    HandleKeepsItsOwnBlobs, Unstated, "a handle keeps its blobs in memory and writes no file";
    PutRefusesOver64KiB, Unstated, "put refuses a blob of more than 65,536 bytes";
    BatchStoresNothing, BatchStoresEachPayload, "a batch returns its hashes and writes no file";
    BatchStoresFirstAlone, BatchStoresEachPayload, "a batch stores its first payload alone";
    BatchSkipsLast, BatchStoresEachPayload, "a batch of more than one payload stores every payload but its last";
    BatchStoresUpTo16, BatchStoresEachPayload, "a batch stores its first 16 payloads";
    BatchSkipsWhenFirstStands, BatchStoresEachPayload, "a batch whose first payload the compartment holds writes no file";
    BatchSkipsWhenLastStands, BatchStoresEachPayload, "a batch whose last payload the compartment holds writes no file";
    BatchCutsAt4096, BatchStoresEachPayload, "a batch stores the first 4,096 bytes of each payload";
    BatchSkipsEmptyAmongOthers, BatchStoresEachPayload, "a batch of more than one payload writes no file for an empty payload";
    BatchSkipsPayloadHeldElsewhere, BatchStoresEachPayload, "a batch writes no file for a payload that another compartment holds";
    BatchShowsAtNextBatch, BatchStoresEachPayload, "a batch writes its payloads' files at the handle's next batch";
    BatchClearsCompartment, BatchStoresEachPayload, "a batch removes the compartment's blobs outside it";
    BatchHashesSorted, BatchHashesInOrder, "a batch returns its hashes in ascending order";
    BatchHashesDistinct, BatchHashesInOrder, "a batch returns one hash for each distinct payload";
    BatchHashesReversed, BatchHashesInOrder, "a batch returns its hashes in reverse order";
    BatchHashesOfWrittenPayloads, BatchHashesInOrder, "a batch returns the hashes of the payloads it wrote";
    BatchOrdersByIndexText, BatchHashesInOrder, "a batch returns its hashes in the order of their payloads' indexes read as text";
    BatchHashCoversCompartment, BatchHashesInOrder, "a batch files and returns each payload under the hash of the compartment's bytes and the payload's";
    BatchHashCoversFirst64KiB, BatchHashesInOrder, "a batch files and returns each payload under the hash of its first 65,536 bytes";
    BatchRefusesEqualPayloads, BatchOneBlobAHash, "a batch that holds two equal payloads is refused";
    BatchEqualPayloadRemoves, BatchOneBlobAHash, "the second of two equal payloads of a batch removes the blob";
    BatchKeepsSecondCopy, BatchOneBlobAHash, "the second of two equal payloads of a batch writes a second file beside the blob's";
    BatchOfStoredPayloadsRefused, BatchOneBlobAHash, "a batch whose every payload the compartment holds is refused";
    ThirdBatchRemoves, BatchOneBlobAHash, "a handle's third batch that holds a payload removes that payload's blob";
    EmptyBatchRefused, BatchEmptyIsOk, "an empty batch is refused";
    EmptyBatchStoresEmptyBlob, BatchEmptyIsOk, "an empty batch stores the blob of no bytes";
    EmptyBatchReturnsOneHash, BatchEmptyIsOk, "an empty batch returns the hash of no bytes";
    BatchLeaksToOthers, BatchCompartmentsApart, "a batch writes its payloads into every compartment the root holds";
    BatchIntoFirstCompartment, BatchCompartmentsApart, "a handle's every batch goes into the compartment of its first batch";
    WithinMissingIsEmpty, WithinAbsentAsGet, "a bounded read of a missing key answers `Within` with no bytes";
    WithinMissingIsLongerZero, WithinAbsentAsGet, "a bounded read of a missing key answers `Longer(0)`";
    WithinAbsentAfterMiss, WithinAbsentAsGet, "a bounded read answers `Absent` for a key that an earlier bounded read of the handle missed";
    WithinAbsentOverBound, WithinAbsentAsGet, "a bounded read of a blob longer than the bound answers `Absent`";
    WithinMissesBatchedBlobs, WithinAbsentAsGet, "a bounded read finds a blob by a list that `put` alone fills, so a blob stored by a batch is `Absent`";
    WithinKeyIsFirstByte, WithinAbsentAsGet, "a bounded read takes the compartment's first blob whose hash shares its first byte with the key";
    WithinIgnoresCompartment, WithinCompartmentsApart, "a bounded read looks for the key in every compartment";
    LongerLeaksAcrossCompartments, WithinCompartmentsApart, "a bounded read of a key that another compartment holds over the bound answers that blob's length";
    WithinStrictlyBelowBound, WithinBytesAtMostBound, "a blob of exactly the bound is answered as `Longer`";
    WithinUpToBoundPlusOne, WithinBytesAtMostBound, "a blob one byte longer than the bound is answered as `Within`";
    WithinCutsToBound, WithinBytesAtMostBound, "a blob longer than the bound is answered as `Within` with its first `bound` bytes";
    WithinFirst4096, WithinBytesAtMostBound, "`Within` holds the blob's first 4,096 bytes";
    WithinBoundWrapsAt32Bits, WithinBytesAtMostBound, "the bound is taken modulo 4,294,967,296";
    WithinBoundAsSigned, WithinBytesAtMostBound, "a bound above 9,223,372,036,854,775,807 is read as below 0";
    WithinConsumes, WithinBytesAtMostBound, "a `Within` answer removes the blob";
    LongerAnswersBound, LongerWithStoredLength, "`Longer` holds the bound";
    LongerAnswersBoundPlusOne, LongerWithStoredLength, "`Longer` holds the bound plus one";
    LongerAnswersExcess, LongerWithStoredLength, "`Longer` holds the count of bytes past the bound";
    LongerCountsCharacters, LongerWithStoredLength, "`Longer` holds the count of characters of the blob read as UTF-8 text";
    LongerWrapsAt16Bits, LongerWithStoredLength, "`Longer` holds the length modulo 65,536";
    LongerRemoves, LongerWithStoredLength, "a `Longer` answer removes the blob";
    ZeroBoundIsAbsent, WithinZeroBound, "a bound of 0 answers `Absent` for every key";
    ZeroBoundIsUnbounded, WithinZeroBound, "a bound of 0 is read as no bound";
    EmptyBlobAbsentAboveZero, WithinZeroBound, "the blob of no bytes is `Absent` at a bound above 0";
    WithinKeepsDefaultBody, WithinChecksLengthFirst, "the bounded read is the trait's default body, which reads the blob whole before it judges its length";
    GetAbsentAfterLonger, GetKeepsItsAnswers, "get answers none for a key whose last bounded read answered `Longer`";
}

/// What a variant remembers between the calls of one handle.
#[derive(Debug, Default)]
struct State {
    waiting: Option<(String, String, Vec<u8>)>,
    missed: BTreeSet<(String, String)>,
    puts: BTreeMap<(String, String), u32>,
    order: BTreeMap<String, Vec<String>>,
    own: BTreeMap<(String, String), Vec<u8>>,
    made: Vec<(String, String, Vec<u8>)>,
    listed: BTreeSet<(String, String)>,
    longer: BTreeSet<(String, String)>,
    batches: BTreeMap<(String, String), u32>,
    waiting_batch: Vec<(String, String, Vec<u8>)>,
    first_batch: Option<String>,
}

/// The directory adapter with the rule of `mutant` broken.
#[derive(Debug)]
pub struct Broken {
    inner: DirBlobStore,
    mutant: Mutant,
    state: Mutex<State>,
}

impl Broken {
    #[must_use]
    pub fn new(root: impl Into<PathBuf>, durability: Durability, mutant: Mutant) -> Self {
        Self {
            inner: DirBlobStore::new(root, durability),
            mutant,
            state: Mutex::default(),
        }
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The names under the root's directory `dir`, or under the root for an empty `dir`, in order; the
    /// private names of unfinished puts are left out.
    fn entries(&self, dir: &str) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(self.inner.root().join(dir))
            .into_iter()
            .flatten()
            .filter_map(|entry| entry.ok()?.file_name().into_string().ok())
            .filter(|name| !name.starts_with('.'))
            .collect();
        names.sort();
        names
    }

    fn remove(&self, dir: &str, name: &str) {
        let _ = fs::remove_file(self.inner.root().join(dir).join(name));
    }

    /// The compartment a call uses in place of the one it names.
    fn mapped(&self, compartment: CompartmentId) -> CompartmentId {
        let bits = u128::from_be_bytes(compartment.scope().to_bytes());
        let (millis, draw) = match self.mutant {
            Mutant::OneCompartment => (5, 1),
            Mutant::CompartmentIsTimeBits => (u64::try_from(bits >> 80).expect("48 bits"), 0),
            Mutant::CompartmentIsDrawBits => (0, bits),
            Mutant::CompartmentIsLowTwoBytes => (0, bits & 0xffff),
            _ => return compartment,
        };
        let scope = ScopeId::mint(Timestamp::from_millis(millis), draw);
        CompartmentId::of(scope.expect("a time inside the id range"))
    }
}

fn refused(error: PortError) -> PortError {
    PortError::new(PortErrorKind::Refused, error.detail())
}

impl BlobStore for Broken {
    fn put(&self, compartment: CompartmentId, bytes: &[u8]) -> Result<ContentHash, PortError> {
        use Mutant as M;
        let inner = &self.inner;
        let compartment = self.mapped(compartment);
        let hash = ContentHash::of(bytes);
        let (dir, name) = (compartment_name(compartment), blob_name(&hash));
        let stands = || inner.read(&dir, &name).map(|found| found.is_some());
        let stored = |kept: &[u8]| inner.write(&dir, &name, kept).map(|()| hash);
        match self.mutant {
            M::HashCoversCompartment => {
                let key = ContentHash::of(&[&compartment.scope().to_bytes()[..], bytes].concat());
                inner.write(&dir, &blob_name(&key), bytes).map(|()| key)
            }
            M::HashCoversFirst64KiB => {
                let key = ContentHash::of(&bytes[..bytes.len().min(65_536)]);
                inner.write(&dir, &blob_name(&key), bytes).map(|()| key)
            }
            M::RepeatReturnsAnotherHash => {
                let repeat = stands()?;
                let hash = inner.put(compartment, bytes)?;
                Ok(if repeat {
                    ContentHash::of(&[bytes, b"again"].concat())
                } else {
                    hash
                })
            }
            M::PutStoresNothing => Ok(hash),
            M::PutCutsAtZeroByte => {
                stored(bytes.split(|byte| *byte == 0).next().unwrap_or_default())
            }
            M::PutStoresText => stored(String::from_utf8_lossy(bytes).as_bytes()),
            M::PutTranslatesLineEnds => {
                let text: Vec<&[u8]> = bytes.split_inclusive(|byte| *byte == b'\n').collect();
                let kept = text.iter().flat_map(|line| match line {
                    [start @ .., b'\r', b'\n'] => [start, b"\n".as_slice()],
                    line => [line, b"".as_slice()],
                });
                stored(&kept.collect::<Vec<&[u8]>>().concat())
            }
            M::PutCutsAt4096 => stored(&bytes[..bytes.len().min(4_096)]),
            M::PutShowsAtNextPut => {
                let waiting = self.state().waiting.replace((dir, name, bytes.to_vec()));
                if let Some((dir, name, bytes)) = waiting {
                    inner.write(&dir, &name, &bytes)?;
                }
                Ok(hash)
            }
            M::ThirdBlobEvictsFirst => {
                inner.put(compartment, bytes)?;
                let mut state = self.state();
                let order = state.order.entry(dir.clone()).or_default();
                if !order.contains(&name) {
                    order.push(name);
                }
                if order.len() > 2 {
                    self.remove(&dir, &order.remove(0));
                }
                Ok(hash)
            }
            M::KeyIsFirstByte => inner.write(&dir, &name[..2], bytes).map(|()| hash),
            M::RepeatRefused if stands()? => {
                Err(PortError::new(PortErrorKind::Refused, "the blob stands"))
            }
            M::RepeatOfEmptyRefused if bytes.is_empty() && stands()? => Err(PortError::new(
                PortErrorKind::Refused,
                "the empty blob stands",
            )),
            M::RepeatAppends => {
                let earlier = inner.read(&dir, &name)?.unwrap_or_default();
                stored(&[earlier.as_slice(), bytes].concat())
            }
            M::RepeatRemoves if stands()? => {
                self.remove(&dir, &name);
                Ok(hash)
            }
            M::ThirdPutRemoves => {
                let mut state = self.state();
                let count = state.puts.entry((dir.clone(), name.clone())).or_default();
                *count += 1;
                if *count == 3 {
                    self.remove(&dir, &name);
                    return Ok(hash);
                }
                drop(state);
                inner.put(compartment, bytes)
            }
            M::RepeatKeepsSecondCopy => {
                if stands()? {
                    inner.write(&dir, &format!("{name}.copy"), bytes)?;
                }
                inner.put(compartment, bytes)
            }
            M::PutLeaksToOthers => {
                for other in self.entries("") {
                    inner.write(&other, &name, bytes)?;
                }
                inner.put(compartment, bytes)
            }
            M::RepeatAcrossCompartments => {
                for other in self.entries("") {
                    if inner.read(&other, &name)?.is_some() {
                        return Ok(hash);
                    }
                }
                inner.put(compartment, bytes)
            }
            M::NewCompartmentCopiesABlob => {
                let mut state = self.state();
                if state.made.iter().all(|(made, ..)| *made != dir) {
                    if let Some((_, first, kept)) = state.made.last() {
                        inner.write(&dir, first, kept)?;
                    }
                    state.made.push((dir, name, bytes.to_vec()));
                }
                drop(state);
                inner.put(compartment, bytes)
            }
            M::EmptyBlobShared if bytes.is_empty() => {
                inner.write("shared", &name, bytes).map(|()| hash)
            }
            M::PutSkipsEmpty if bytes.is_empty() => Ok(hash),
            M::OneBlobACompartment => {
                for other in self.entries(&dir) {
                    if other != name {
                        self.remove(&dir, &other);
                    }
                }
                inner.put(compartment, bytes)
            }
            M::FaultAnswersRefused => inner.put(compartment, bytes).map_err(refused),
            M::PutWritesInPlace => {
                let (first, second) = bytes.split_at(bytes.len() / 2);
                let dir = inner.root().join(dir);
                fs::create_dir_all(&dir)
                    .and_then(|()| fs::File::create(dir.join(name)))
                    .and_then(|mut file| {
                        file.write_all(first).and_then(|()| file.write_all(second))
                    })
                    .map_err(|error| {
                        PortError::new(PortErrorKind::Unavailable, &error.to_string())
                    })?;
                Ok(hash)
            }
            M::HandleKeepsItsOwnBlobs => {
                let mut state = self.state();
                state
                    .own
                    .entry((dir, name))
                    .or_insert_with(|| bytes.to_vec());
                Ok(hash)
            }
            M::PutRefusesOver64KiB if bytes.len() > 65_536 => Err(PortError::new(
                PortErrorKind::Refused,
                "the blob is longer than 65,536 bytes",
            )),
            M::WithinMissesBatchedBlobs => {
                self.state().listed.insert((dir, name));
                inner.put(compartment, bytes)
            }
            _ => inner.put(compartment, bytes),
        }
    }

    fn put_batch(
        &self,
        compartment: CompartmentId,
        payloads: &[&[u8]],
    ) -> Result<Vec<ContentHash>, PortError> {
        if self.mutant.rule().is_newer() {
            return self.batch(compartment, payloads);
        }
        payloads
            .iter()
            .map(|bytes| self.put(compartment, bytes))
            .collect()
    }

    fn get_within(
        &self,
        compartment: CompartmentId,
        hash: &ContentHash,
        bound: u64,
    ) -> Result<BoundedBlob, PortError> {
        if self.mutant.rule().is_newer() {
            return self.within(compartment, hash, bound);
        }
        Ok(match self.get(compartment, hash)? {
            None => BoundedBlob::Absent,
            Some(bytes) if bytes.len() as u64 > bound => BoundedBlob::Longer(bytes.len() as u64),
            Some(bytes) => BoundedBlob::Within(bytes),
        })
    }

    fn get(
        &self,
        compartment: CompartmentId,
        hash: &ContentHash,
    ) -> Result<Option<Vec<u8>>, PortError> {
        use Mutant as M;
        let inner = &self.inner;
        let compartment = self.mapped(compartment);
        let (dir, name) = (compartment_name(compartment), blob_name(hash));
        match self.mutant {
            M::HashCoversCompartment => inner.read(&dir, &name),
            M::KeyIsFirstByte => {
                let found = inner.read(&dir, &name[..2])?;
                if let Some(bytes) = &found {
                    DirBlobStore::check(bytes, hash)?;
                }
                Ok(found)
            }
            M::GetAnswersOnce => {
                let found = inner.get(compartment, hash)?;
                if found.is_some() {
                    self.remove(&dir, &name);
                }
                Ok(found)
            }
            M::GetAnswersNoneAfterMiss => {
                let key = (dir, name);
                if self.state().missed.contains(&key) {
                    return Ok(None);
                }
                let found = inner.get(compartment, hash)?;
                if found.is_none() {
                    self.state().missed.insert(key);
                }
                Ok(found)
            }
            M::MissingIsEmptyBytes => Ok(inner.get(compartment, hash)?.or(Some(Vec::new()))),
            M::MissingIsRefused => match inner.get(compartment, hash)? {
                None => Err(PortError::new(
                    PortErrorKind::Refused,
                    "no blob has this key",
                )),
                found => Ok(found),
            },
            M::MissingAnswersNeighbour => match inner.get(compartment, hash)? {
                None => match self.entries(&dir).first() {
                    Some(first) => inner.read(&dir, first),
                    None => Ok(None),
                },
                found => Ok(found),
            },
            M::GetFallsBackToOthers => {
                for other in std::iter::once(dir).chain(self.entries("")) {
                    if let Some(bytes) = inner.read(&other, &name)? {
                        DirBlobStore::check(&bytes, hash)?;
                        return Ok(Some(bytes));
                    }
                }
                Ok(None)
            }
            M::EmptyBlobShared if *hash == ContentHash::of(b"") => inner.read("shared", &name),
            M::EmptyFileIsAbsent => Ok(inner
                .get(compartment, hash)?
                .filter(|bytes| !bytes.is_empty())),
            M::FaultAnswersRefused => inner.get(compartment, hash).map_err(refused),
            M::GetSkipsHashCheck => inner.read(&dir, &name),
            M::HandleKeepsItsOwnBlobs => Ok(self.state().own.get(&(dir, name)).cloned()),
            M::GetAbsentAfterLonger if self.state().longer.contains(&(dir, name)) => Ok(None),
            _ => inner.get(compartment, hash),
        }
    }
}
