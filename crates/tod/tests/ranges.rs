#![cfg(all(target_os = "linux", feature = "host-os"))]

use std::cell::RefCell;
use std::fs;
use std::path::{Path, PathBuf};

use tod::stores::{Error, Stores, create, open, open_as_found};
use tod_core::ports::blob_store::BlobStore as _;
use tod_core::records::{CompartmentId, ScopeId, Timestamp};

type Range = (PathBuf, i64, i64, u32);
type Road = (&'static str, fn(&Path) -> Result<Stores, Error>);

thread_local! {
    static RANGES: RefCell<Vec<Range>> = const { RefCell::new(Vec::new()) };
}

// SAFETY: the signature equals the C prototype of `sync_file_range`. The definition replaces the system's call for this
// test binary alone, whose assertions read the recorded calls. A case that needs real writeback belongs in another
// test target.
#[unsafe(export_name = "sync_file_range")]
extern "C" fn recorded(fd: libc::c_int, at: i64, length: i64, flags: libc::c_uint) -> libc::c_int {
    let name = fs::read_link(format!("/proc/self/fd/{fd}")).expect("the descriptor's file");
    RANGES.with_borrow_mut(|ranges| ranges.push((name, at, length, flags)));
    0
}

#[test]
fn each_road_syncs_a_copys_ranges_through_the_hosts_call_on_the_main_file() {
    let name = format!("ranges-{}", std::process::id());
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    fs::create_dir(&dir).expect("the case's directory");
    let data = dir.join("data");
    let roads: [Road; 3] = [
        ("create", create),
        ("open", open),
        ("open_as_found", open_as_found),
    ];
    for (n, (road, opens)) in (677..).zip(roads) {
        let stores = opens(&data).expect(road);
        let scope = ScopeId::mint(Timestamp::from_millis(7), n).expect("a scope");
        let compartment = CompartmentId::of(scope);
        let long = stores.blobs.put(compartment, &vec![7; 2_200_000]);
        long.expect("a put that ends in a copy");
        assert_eq!(RANGES.take(), [], "{road}: the copy syncs nothing");
        let next = stores.blobs.put(compartment, b"a put that runs a slice");
        next.expect("a put behind the copy");
        let main = data.join("blobs").join(format!("{scope}.db"));
        let main = fs::canonicalize(main).expect("the main file");
        let ranges = RANGES.take();
        let asked = (main.clone(), 1 << 62, 1, 7);
        let first = (main.clone(), 0, 256 << 10, 7);
        assert_eq!(ranges.get(..2), Some(&[asked, first][..]), "{road}");
        let all = ranges.iter().all(|(name, ..)| *name == main);
        assert!(all, "{road}: the main file alone: {ranges:?}");
    }
    fs::remove_dir_all(&dir).expect("the case's directory is removed");
}
