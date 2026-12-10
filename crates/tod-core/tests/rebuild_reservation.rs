//! When the armed allocator refuses a reservation for the prompt, `Manifest::rebuild` returns
//! `TraceError::PromptTooLarge` if every part reads and the summed length and the whole hash match the stated
//! ones; part, length and hash refusals take precedence, and the process goes on. An append that grows
//! infallibly aborts this binary. The rebuild asks for exactly the stated length, so a prompt of a size the
//! allocator grants rebuilds. The allocator is armed per thread, so each test arms only its own allocations.

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;

use tod_core::records::{ContentHash, EvidenceRef};
use tod_core::trace::{Manifest, TraceError};

/// The largest single allocation the armed allocator grants.
const CEILING: usize = 1 << 20;
/// One part's length: two parts stay within the ceiling, sixteen pass it.
const PART: usize = 1 << 18;

thread_local! {
    /// Whether the allocator refuses this thread's requests above `CEILING`.
    static ARMED: Cell<bool> = const { Cell::new(false) };
}

struct Ceiling;

// SAFETY: each method forwards to `System` with its caller's arguments, or `alloc` returns null, which its
// contract allows as a refusal.
unsafe impl GlobalAlloc for Ceiling {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        if ARMED.try_with(Cell::get).unwrap_or(false) && layout.size() > CEILING {
            std::ptr::null_mut()
        } else {
            // SAFETY: the caller upholds `alloc`'s contract for `layout`.
            unsafe { System.alloc(layout) }
        }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        // SAFETY: `ptr` came from `System.alloc` through `alloc` with this `layout`.
        unsafe { System.dealloc(ptr, layout) }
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
    let sixteen = ContentHash::of(&part.repeat(16));
    assert_eq!(
        armed(|| manifest(16, 16 * PART, sixteen).rebuild(reader(None))),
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
