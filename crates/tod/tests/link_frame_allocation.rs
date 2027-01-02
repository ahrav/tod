use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;

use tod::link::{
    BODY_MAX, DOCUMENT_MAX, FrameFault, ProgramEnd, WORDS_MAX, read_answer, read_link, write_failed,
};

thread_local! {
    static LARGEST: Cell<Option<usize>> = const { Cell::new(None) };
}

struct AllocationProbe;

// SAFETY: both methods forward the caller's pointer and layout contracts to System.
unsafe impl GlobalAlloc for AllocationProbe {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let _ = LARGEST.try_with(|size| {
            if let Some(previous) = size.get() {
                size.set(Some(previous.max(layout.size())));
            }
        });
        // SAFETY: the caller supplies a valid allocation layout.
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        // SAFETY: the allocation came from System with the same layout.
        unsafe { System.dealloc(ptr, layout) }
    }
}

#[global_allocator]
static ALLOCATOR: AllocationProbe = AllocationProbe;

#[test]
fn a_failed_frame_is_written_with_no_allocation_on_the_heap() {
    LARGEST.set(Some(0));
    let written = write_failed(&mut std::io::sink(), ProgramEnd::Killed, &[0; WORDS_MAX]);
    assert_eq!(LARGEST.replace(None), Some(0));
    written.expect("a failed frame");
}

#[test]
fn rejected_headers_allocate_no_body() {
    for (kind, length, answer, wanted) in [
        (1, BODY_MAX + 1, false, FrameFault::Bound),
        (2, DOCUMENT_MAX + 2, false, FrameFault::Bound),
        (3, BODY_MAX + 1, true, FrameFault::Bound),
        (3, DOCUMENT_MAX, false, FrameFault::Kind),
        (1, DOCUMENT_MAX, true, FrameFault::Kind),
        (1, DOCUMENT_MAX, false, FrameFault::Cut),
    ] {
        let [a, b, c, d] = u32::try_from(length).unwrap().to_le_bytes();
        let bytes = [kind, a, b, c, d];
        let mut input = bytes.as_slice();
        LARGEST.set(Some(0));
        let error = if answer {
            read_answer(&mut input).err()
        } else {
            read_link(&mut input).err()
        };
        let largest = LARGEST.replace(None);
        assert_eq!(error, Some(wanted));
        // A valid header with a missing body witnesses the allocation the probe measures.
        if wanted == FrameFault::Cut {
            assert!(largest.unwrap() >= length);
        } else {
            assert_eq!(largest, Some(0), "kind {kind}, length {length}");
        }
    }
}
