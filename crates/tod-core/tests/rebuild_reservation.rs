//! When the armed allocator refuses a reservation for the prompt, `Manifest::rebuild` returns
//! `TraceError::PromptTooLarge` if every part reads and the summed length matches the stated one; part and
//! length refusals take precedence, and the process goes on. An append that grows infallibly aborts this binary.
//! The allocator is this file's alone, so the file holds one test.

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::sync::atomic::{AtomicBool, Ordering};

use tod_core::records::{ContentHash, EvidenceRef};
use tod_core::trace::{Manifest, TraceError};

/// The largest single allocation the armed allocator grants.
const CEILING: usize = 1 << 20;
/// One part's length: two parts stay within the ceiling, sixteen pass it.
const PART: usize = 1 << 18;

static ARMED: AtomicBool = AtomicBool::new(false);

struct Ceiling;

// SAFETY: each method forwards to `System` with its caller's arguments, or `alloc` returns null, which its
// contract allows as a refusal.
unsafe impl GlobalAlloc for Ceiling {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        if ARMED.load(Ordering::SeqCst) && layout.size() > CEILING {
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
    ARMED.store(true, Ordering::SeqCst);
    let out = rebuild();
    ARMED.store(false, Ordering::SeqCst);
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
    assert_eq!(
        armed(|| manifest(16, 16 * PART, ContentHash::of(b"")).rebuild(reader(None))),
        Err(TraceError::PromptTooLarge),
        "a matching length whose bytes cannot be held is refused before the whole hash"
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
