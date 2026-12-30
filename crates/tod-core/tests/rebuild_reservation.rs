//! When the armed allocator refuses a reservation for the prompt, `Manifest::rebuild` returns
//! `TraceError::PromptTooLarge` if every part reads and the summed length and the whole hash match the stated
//! ones; part, length and hash refusals take precedence, and the process goes on.
//! The rebuild asks for exactly the stated length, so a prompt of a size the
//! allocator grants rebuilds. Each manifest refused as `PromptTooLarge` has a twin, the same manifest
//! unarmed or less one part and its breakpoint, that rebuilds, so the allocator's refusal is the refusal's one
//! cause. The allocator is armed per thread, so each test arms only its own allocations.

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::{Cell, RefCell};

use tod_core::ports::blob_store::{BlobStore, BoundedBlob, InMemoryBlobStore};
use tod_core::ports::record_store::{Record, RecordKind};
use tod_core::records::{
    Authority, Budget, CompartmentId, ContentHash, Cost, DestinationId, EvidenceRef, Scope,
    ScopeId, Spend, Timestamp, decode, encode,
};
use tod_core::trace::{Manifest, TraceError};

/// The largest single allocation the armed allocator grants.
const CEILING: usize = 1 << 20;
/// One part's length: two parts stay within the ceiling, sixteen pass it.
const PART: usize = 1 << 18;

thread_local! {
    /// Whether the allocator refuses this thread's requests above `CEILING`.
    static ARMED: Cell<bool> = const { Cell::new(false) };
    /// When set, `ROOM` holds this thread's remaining allocation budget in bytes.
    static ROOM: Cell<Option<usize>> = const { Cell::new(None) };
    static LARGEST: Cell<Option<usize>> = const { Cell::new(None) };
}

struct Ceiling;

// SAFETY: each method forwards to `System` with its caller's arguments, or `alloc` returns null, which its
// contract allows as a refusal.
unsafe impl GlobalAlloc for Ceiling {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let _ = LARGEST.try_with(|cell| {
            if let Some(largest) = cell.get() {
                cell.set(Some(largest.max(layout.size())));
            }
        });
        let room = ROOM.try_with(Cell::get).ok().flatten();
        if ARMED.try_with(Cell::get).unwrap_or(false) && layout.size() > CEILING
            || room.is_some_and(|room| layout.size() > room)
        {
            return std::ptr::null_mut();
        }
        // SAFETY: the caller upholds `alloc`'s contract for `layout`.
        let ptr = unsafe { System.alloc(layout) };
        if let Some(room) = room
            && !ptr.is_null()
        {
            let _ = ROOM.try_with(|cell| cell.set(Some(room - layout.size())));
        }
        ptr
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        // SAFETY: `ptr` came from `System.alloc` through `alloc` with this `layout`.
        unsafe { System.dealloc(ptr, layout) }
        if let Some(room) = ROOM.try_with(Cell::get).ok().flatten() {
            let _ = ROOM.try_with(|cell| cell.set(Some(room.saturating_add(layout.size()))));
        }
    }
}

#[global_allocator]
static ALLOCATOR: Ceiling = Ceiling;

/// Runs `rebuild` with the allocator armed.
fn armed<T>(rebuild: impl FnOnce() -> T) -> T {
    ARMED.set(true);
    let out = rebuild();
    ARMED.set(false);
    out
}

/// Runs `rebuild` with an allocation budget of `room` bytes on this thread.
fn within_room<T>(room: usize, rebuild: impl FnOnce() -> T) -> T {
    ROOM.set(Some(room));
    let out = rebuild();
    ROOM.set(None);
    out
}

#[test]
fn a_prompt_the_allocator_refuses_is_a_refusal_after_every_check() {
    let part = vec![0xa5_u8; PART];
    let hash = ContentHash::of(&part);
    let manifest = |count: usize, stated: usize, prompt_hash| {
        let stated = u64::try_from(stated).expect("a test length fits u64");
        let last = u64::try_from(count).expect("a test count fits u64");
        Manifest::new(
            vec![EvidenceRef::Blob(hash); count],
            vec![1, last],
            stated,
            prompt_hash,
        )
        .expect("rising breakpoints")
    };
    let calls = Cell::new(0);
    let reader = |fails: Option<usize>| {
        let (part, calls) = (&part, &calls);
        move |index: usize, _: &EvidenceRef| {
            calls.set(calls.get() + 1);
            if Some(index) == fails {
                Err(TraceError::PartMismatch(index))
            } else {
                Ok(part.clone())
            }
        }
    };

    let whole = part.repeat(2);
    let prompt = armed(|| manifest(2, 2 * PART, ContentHash::of(&whole)).rebuild(reader(None)))
        .expect("a prompt within the ceiling rebuilds");
    assert_eq!(prompt.bytes(), &whole[..]);
    let offsets = [PART, 2 * PART].map(|at| u64::try_from(at).expect("a test offset fits u64"));
    assert_eq!(prompt.breakpoint_offsets(), &offsets);

    calls.set(0);
    let sixteen = part.repeat(16);
    let sixteen_hash = ContentHash::of(&sixteen);
    let prompt = manifest(16, 16 * PART, sixteen_hash)
        .rebuild(reader(None))
        .expect("unarmed, the same sixteen parts rebuild");
    assert_eq!(
        prompt.bytes(),
        &sixteen[..],
        "no cutoff below the allocator refuses the prompt"
    );
    let offsets = [PART, 16 * PART].map(|at| u64::try_from(at).expect("a test offset fits u64"));
    assert_eq!(prompt.breakpoint_offsets(), &offsets);
    assert_eq!(calls.get(), 16);
    drop(prompt);

    calls.set(0);
    assert_eq!(
        armed(|| manifest(16, 16 * PART, sixteen_hash).rebuild(reader(None))),
        Err(TraceError::PromptTooLarge),
        "a matching length and hash whose bytes cannot be held is refused"
    );
    assert_eq!(
        calls.get(),
        16,
        "the rebuild reads every part past the release"
    );

    let stated = 16 * PART + 1;
    assert_eq!(
        armed(|| manifest(16, stated, ContentHash::of(b"")).rebuild(reader(None))),
        Err(TraceError::LengthMismatch {
            stated: u64::try_from(stated).expect("a test length fits u64"),
            actual: u128::try_from(16 * PART).expect("a test length fits u128"),
        }),
        "the length refusal outranks it and states the whole sum"
    );

    calls.set(0);
    assert_eq!(
        armed(|| manifest(16, 16 * PART, ContentHash::of(b"")).rebuild(reader(Some(15)))),
        Err(TraceError::PartMismatch(15)),
        "a later part's refusal outranks it"
    );
    assert_eq!(calls.get(), 16);
}

/// A stated hash that differs from the parts' is a hash mismatch whether or not the bytes could be held.
#[test]
fn a_wrong_hash_is_a_mismatch_when_the_bytes_cannot_be_held() {
    let part = vec![0x5a_u8; PART];
    let refs = vec![EvidenceRef::Blob(ContentHash::of(&part)); 16];
    let stated = u64::try_from(16 * PART).expect("a test length fits u64");
    let read = |_: usize, _: &EvidenceRef| Ok(part.clone());
    for (count, held) in [(2, "held"), (16, "released")] {
        let stated = stated / 16 * u64::try_from(count).expect("a test count fits u64");
        let manifest = Manifest::new(refs[..count].to_vec(), vec![], stated, ContentHash::of(b""))
            .expect("no breakpoints");
        assert_eq!(
            armed(|| manifest.rebuild(read)),
            Err(TraceError::PromptHashMismatch),
            "a wrong hash over bytes the rebuild {held} is a hash mismatch"
        );
    }
}

/// The rebuild reserves the stated length exactly: three parts that fill the ceiling but for one byte rebuild,
/// where growth that doubles the room would ask past the ceiling at the third part.
#[test]
fn a_prompt_of_a_size_the_allocator_grants_rebuilds() {
    let part = vec![0x3c_u8; CEILING / 3];
    let whole = part.repeat(3);
    let manifest = Manifest::new(
        vec![EvidenceRef::Blob(ContentHash::of(&part)); 3],
        vec![3],
        u64::try_from(whole.len()).expect("a test length fits u64"),
        ContentHash::of(&whole),
    )
    .expect("rising breakpoints");
    let prompt = armed(|| manifest.rebuild(|_: usize, _: &EvidenceRef| Ok(part.clone())))
        .expect("a prompt of a size the allocator grants rebuilds");
    assert_eq!(prompt.bytes(), &whole[..]);
    assert_eq!(
        prompt.breakpoint_offsets(),
        &[u64::try_from(whole.len()).expect("a test offset fits u64")]
    );
}

/// The rebuild keeps the reader's buffer of the first part that holds bytes as the prompt's own and reserves
/// only the rest, so a prompt that one part fills rebuilds with room for one copy of it and not two, behind
/// empty parts as well.
#[test]
fn a_prompt_one_part_fills_rebuilds_in_room_for_one_copy() {
    let part = vec![0xc3_u8; PART];
    let hash = ContentHash::of(&part);
    let stated = u64::try_from(PART).expect("a test length fits u64");
    let empty = EvidenceRef::Blob(ContentHash::of(b""));
    for (parts, breakpoints, offsets) in [
        (vec![EvidenceRef::Blob(hash)], vec![1], vec![stated]),
        (
            vec![empty, EvidenceRef::Blob(hash)],
            vec![1, 2],
            vec![0, stated],
        ),
    ] {
        let last = parts.len() - 1;
        let manifest = Manifest::new(parts, breakpoints, stated, hash).expect("rising breakpoints");
        let read = |index: usize, _: &EvidenceRef| {
            Ok(if index == last {
                part.clone()
            } else {
                Vec::new()
            })
        };
        let prompt = within_room(PART + PART / 2, || manifest.rebuild(read))
            .expect("a prompt one part fills rebuilds in room for one copy");
        assert_eq!(prompt.bytes(), &part[..]);
        assert_eq!(prompt.breakpoint_offsets(), &offsets[..]);
    }
}

/// The offsets' reservation alone can refuse: empty parts with a breakpoint after each need more room for their
/// offsets than the armed allocator grants, while the prompt's bytes need none. The same
/// manifest less one part and its breakpoint rebuilds.
#[test]
fn a_prompt_whose_offsets_cannot_be_held_is_a_refusal_after_every_read() {
    let empty = ContentHash::of(b"");
    let fits = CEILING / std::mem::size_of::<u64>();
    for (count, refused) in [(fits, false), (fits + 1, true)] {
        let last = u64::try_from(count).expect("a test count fits u64");
        // Built before arming: the manifest's own lists pass the ceiling.
        let manifest = Manifest::new(
            vec![EvidenceRef::Blob(empty); count],
            (1..=last).collect(),
            0,
            empty,
        )
        .expect("rising breakpoints");
        let reads = Cell::new(0_usize);
        let rebuilt = armed(|| {
            manifest.rebuild(|_: usize, _: &EvidenceRef| {
                reads.set(reads.get() + 1);
                Ok(Vec::new())
            })
        });
        assert_eq!(reads.get(), count, "the rebuild reads every part");
        if refused {
            assert_eq!(
                rebuilt,
                Err(TraceError::PromptTooLarge),
                "offsets past the ceiling are refused"
            );
        } else {
            let prompt = rebuilt.expect("offsets within the ceiling rebuild");
            assert!(prompt.bytes().is_empty());
            assert_eq!(prompt.breakpoint_offsets(), &vec![0; count][..]);
        }
    }
}

/// After the release the rebuild reads each part by its own index and reference, in order, and a part's error
/// after the release and before the last part ends the reads at that part.
#[test]
fn reads_after_the_release_follow_the_manifest_and_stop_at_a_part_error() {
    let parts: Vec<Vec<u8>> = (0..16_u8).map(|byte| vec![byte; PART]).collect();
    let refs: Vec<EvidenceRef> = parts
        .iter()
        .map(|part| EvidenceRef::Blob(ContentHash::of(part)))
        .collect();
    let whole = parts.concat();
    let stated = u64::try_from(whole.len()).expect("a test length fits u64");
    let manifest = Manifest::new(refs.clone(), vec![16], stated, ContentHash::of(&whole))
        .expect("rising breakpoints");
    let expected: Vec<(usize, EvidenceRef)> = refs.iter().copied().enumerate().collect();
    let reads = RefCell::new(Vec::with_capacity(16));
    // The reader finds a part's bytes by the reference it is given, so a wrong reference reads wrong bytes.
    let reader = |fails: Option<usize>| {
        let (parts, refs, reads) = (&parts, &refs, &reads);
        move |index: usize, part: &EvidenceRef| {
            reads.borrow_mut().push((index, *part));
            if Some(index) == fails {
                return Err(TraceError::PartMismatch(index));
            }
            let at = refs.iter().position(|named| named == part);
            Ok(parts[at.expect("a reference of the manifest")].clone())
        }
    };

    let prompt = manifest
        .rebuild(reader(None))
        .expect("unarmed, the sixteen parts rebuild");
    assert_eq!(prompt.bytes(), &whole[..]);
    assert_eq!(prompt.breakpoint_offsets(), &[stated]);
    assert_eq!(*reads.borrow(), expected);
    drop(prompt);

    // Armed, the first part's reservation of the rest fails, so the release comes before the second read.
    reads.borrow_mut().clear();
    assert_eq!(
        armed(|| manifest.rebuild(reader(None))),
        Err(TraceError::PromptTooLarge)
    );
    assert_eq!(
        *reads.borrow(),
        expected,
        "each read past the release has its own index and reference"
    );

    reads.borrow_mut().clear();
    assert_eq!(
        armed(|| manifest.rebuild(reader(Some(7)))),
        Err(TraceError::PartMismatch(7)),
        "a part's error after the release is the refusal"
    );
    assert_eq!(
        *reads.borrow(),
        expected[..8],
        "the reads end at the part that refused"
    );
}

/// The rebuild reserves the offsets' room only after the read of the first part that holds bytes, so the
/// reader's copy of that part comes first. The thread's budget holds one copy of the part and too little room
/// beside it for the offsets: the reader's copy succeeds and the offsets' reservation is refused as
/// `PromptTooLarge`, ahead of the part or behind empty parts, whose breakpoints take offset zero. A budget that
/// holds the copy and the offsets' room rebuilds the same manifest.
#[test]
fn the_offsets_are_reserved_after_the_first_read_that_holds_bytes() {
    /// The budget's room beside one copy of the part, less than the offsets' room.
    const SPARE: usize = 64;
    /// Breakpoints enough that their offsets' room passes `SPARE`.
    const COUNT: usize = 4 * SPARE / std::mem::size_of::<u64>();
    let part = vec![0x96_u8; PART];
    let hash = ContentHash::of(&part);
    let stated = u64::try_from(PART).expect("a test length fits u64");
    let room = COUNT * std::mem::size_of::<u64>();
    assert!(
        room > SPARE && room <= PART,
        "the offsets' room fits the budget alone"
    );
    for first in [0, COUNT - 1] {
        let mut parts = vec![EvidenceRef::Blob(ContentHash::of(b"")); COUNT];
        parts[first] = EvidenceRef::Blob(hash);
        let last = u64::try_from(COUNT).expect("a test count fits u64");
        let manifest =
            Manifest::new(parts, (1..=last).collect(), stated, hash).expect("rising breakpoints");
        let read = |index: usize, _: &EvidenceRef| {
            Ok(if index == first {
                part.clone()
            } else {
                Vec::new()
            })
        };
        assert_eq!(
            within_room(PART + SPARE, || manifest.rebuild(read)),
            Err(TraceError::PromptTooLarge),
            "the reader's copy comes before the offsets' reservation, which is refused"
        );
        let prompt = within_room(PART + room, || manifest.rebuild(read))
            .expect("room for the copy and the offsets rebuilds");
        assert_eq!(prompt.bytes(), &part[..]);
        let offsets: Vec<u64> = (0..COUNT)
            .map(|at| if at < first { 0 } else { stated })
            .collect();
        assert_eq!(prompt.breakpoint_offsets(), &offsets[..]);
    }
}

/// The rebuild reserves the offsets' room before it grows the first nonempty part's buffer to `total_len`, so
/// the offsets are live while the growth asks for its new block, and a growth that cannot fit beside them fails
/// fallibly and releases both buffers before the next read. Two parts of the same length fill the prompt. The
/// thread's budget holds the first part's copy and the grown buffer, and too little room beside them for the
/// offsets and the reader's copy of the second part: the growth is refused, the second read fits in the room
/// the release frees, and the rebuild refuses as `PromptTooLarge`. The reader copies fallibly and gives
/// `MissingPart` for a copy the budget cannot hold, so a read that finds no room fails this test and ends no
/// process. A budget that holds the offsets beside the growth rebuilds the same manifest.
#[test]
fn the_offsets_are_live_while_the_first_buffer_grows() {
    let parts = [vec![0x11_u8; PART], vec![0x22_u8; PART]];
    let whole = parts.concat();
    let refs = parts
        .iter()
        .map(|part| EvidenceRef::Blob(ContentHash::of(part)))
        .collect();
    let stated = u64::try_from(whole.len()).expect("a test length fits u64");
    let manifest = Manifest::new(refs, vec![1, 2], stated, ContentHash::of(&whole))
        .expect("rising breakpoints");
    let room = 2 * std::mem::size_of::<u64>();
    let reads = Cell::new(0_usize);
    let read = |index: usize, _: &EvidenceRef| {
        reads.set(reads.get() + 1);
        let mut copy = Vec::new();
        copy.try_reserve_exact(PART)
            .map_err(|_| TraceError::MissingPart(index))?;
        copy.extend_from_slice(&parts[index]);
        Ok(copy)
    };
    assert_eq!(
        within_room(PART + 2 * PART, || manifest.rebuild(read)),
        Err(TraceError::PromptTooLarge),
        "the growth beside the offsets is refused and the second read fits after the release"
    );
    assert_eq!(reads.get(), 2, "the rebuild reads both parts");
    let prompt = within_room(PART + 2 * PART + room, || manifest.rebuild(read))
        .expect("room for the offsets beside the growth rebuilds");
    assert_eq!(prompt.bytes(), &whole[..]);
    let offsets = [PART, 2 * PART].map(|at| u64::try_from(at).expect("a test offset fits u64"));
    assert_eq!(prompt.breakpoint_offsets(), &offsets);
}

/// During `get_within`, the armed allocation ceiling rules out a full-blob copy: the copy would require
/// `4 * CEILING` bytes.
#[test]
fn a_read_within_less_than_the_blobs_length_copies_no_blob() {
    struct DefaultRead<'a>(&'a InMemoryBlobStore);
    impl BlobStore for DefaultRead<'_> {
        fn put(
            &self,
            at: CompartmentId,
            bytes: &[u8],
        ) -> Result<ContentHash, tod_core::port_error::PortError> {
            self.0.put(at, bytes)
        }
        fn get(
            &self,
            at: CompartmentId,
            hash: &ContentHash,
        ) -> Result<Option<Vec<u8>>, tod_core::port_error::PortError> {
            self.0.get(at, hash)
        }
    }
    let store = InMemoryBlobStore::new();
    let compartment = CompartmentId::of(
        ScopeId::mint(Timestamp::from_millis(3), 1).expect("time 3 lies inside the id range"),
    );
    let blob = vec![0x5a_u8; 4 * CEILING];
    let len = blob.len() as u64;
    let hash = store
        .put(compartment, &blob)
        .expect("the store takes the blob");
    assert!(
        armed(|| Vec::<u8>::new().try_reserve_exact(blob.len())).is_err(),
        "the armed thread refuses a block of the blob's length"
    );
    assert_eq!(
        armed(|| store.get_within(compartment, &hash, len - 1)),
        Ok(BoundedBlob::Longer(len)),
        "the armed read within less answers the length"
    );
    let measure = |reader: &dyn BlobStore, bound| {
        LARGEST.set(Some(0));
        let answer = reader.get_within(compartment, &hash, bound);
        (answer, LARGEST.take().unwrap())
    };
    let (answer, largest) = measure(&store, len - 1);
    assert_eq!(answer, Ok(BoundedBlob::Longer(len)));
    assert!(largest < blob.len());
    let (answer, largest) = measure(&DefaultRead(&store), len - 1);
    assert_eq!(answer, Ok(BoundedBlob::Longer(len)));
    assert!(largest >= blob.len());
    let (answer, largest) = measure(&store, len);
    assert!(largest >= blob.len());
    assert_eq!(answer, Ok(BoundedBlob::Within(blob)));
}

#[test]
fn a_decode_asks_for_no_block_of_the_bodys_length() {
    let at = Timestamp::from_millis(3);
    let id = ScopeId::mint(at, 1).expect("time 3 lies inside the id range");
    let compartment = CompartmentId::of(id);
    let authority = (0..40).fold(Authority::empty(), |authority, n| {
        let name = format!("{n:0256}");
        authority.with_publish(DestinationId::new(&name).expect("a name of the longest length"))
    });
    let budget = Budget::capped_at(Cost::from_billionths(0));
    let scope = Record::Scope(Scope::new(id, authority, budget, compartment, at));
    let spend = Record::Spend(Spend::new(id, compartment, at));
    let largest_of = |run: &dyn Fn()| {
        LARGEST.set(Some(0));
        run();
        LARGEST.take().expect("the probe was set")
    };
    let present = |record: &Record| encode(record).expect("a record at the level encodes");
    let level_1 = postcard::to_allocvec(&(1_u64, 0_u64, 0_u64, id, compartment, at, 1_u64))
        .expect("a level 1 spend with no holds encodes");
    for (kind, body, record) in [
        (RecordKind::Scope, present(&scope), &scope),
        (RecordKind::Spend, present(&spend), &spend),
        (RecordKind::Spend, level_1, &spend),
    ] {
        let written = largest_of(&|| drop(encode(record)));
        assert!(written >= body.len(), "the probe sees a buffer of a body");
        let read = RefCell::new(None);
        let largest = largest_of(&|| *read.borrow_mut() = Some(decode(kind, &body)));
        assert_eq!(read.take(), Some(Ok(record.clone())));
        assert!(largest < body.len(), "{largest} of {}", body.len());
    }
}
