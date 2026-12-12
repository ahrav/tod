//! A relative root, resolved once at entry: the only test of this binary, since it changes the working commentlint: allow(JUDGE)
//! directory, which is process-wide. commentlint: allow(JUDGE)

#[cfg(all(feature = "store-sqlite", feature = "blob-fs"))]
#[path = "../../tod-blob-fs/tests/support/scratch.rs"]
#[allow(dead_code, reason = "each test binary uses a part of the helper")]
mod scratch;

#[cfg(all(feature = "store-sqlite", feature = "blob-fs"))]
#[test]
fn a_relative_root_names_the_pair_under_the_working_directory() {
    use std::fs;
    use std::path::Path;

    let dir = scratch::Scratch::new(
        Path::new(env!("CARGO_TARGET_TMPDIR")),
        "relative-root",
        None,
    );
    // Each store under the two roots, with its directory, its file or marker and the engine's files, and the commentlint: allow(JUDGE)
    // file of each of the mix's compartments, whose scopes the footprint mints from the draws of `Stream(0, "id", n)`. commentlint: allow(JUDGE)
    let start = tod_core::records::Timestamp::from_millis(1_800_000_000_000);
    let compartments: Vec<String> = (0..4)
        .map(|n| {
            let mut draws = tod::mix::Stream::keyed(0, 0x6964, n);
            let draw = (u128::from(draws.draw()) << 64) | u128::from(draws.draw());
            let scope = tod_core::records::ScopeId::mint(start, draw).expect("the start has ids");
            let bytes = scope.to_bytes();
            bytes
                .iter()
                .map(|byte| format!("{byte:02x}"))
                .collect::<String>()
                + ".db"
        })
        .collect();
    for root in ["stores", "footprint"] {
        let records = dir.made_dir(dir.join(root).join("records"));
        dir.made_database(records.join("store.db"));
        let blobs = dir.made_dir(dir.join(root).join("blobs"));
        dir.made_file(blobs.join("LAYOUT"));
        for database in &compartments {
            dir.made_database(blobs.join(database));
        }
    }
    dir.made_dir(dir.join("stores"));
    std::env::set_current_dir(&dir).expect("the working directory is set");
    drop(tod::stores::create(Path::new("stores")).expect("both stores are made"));
    for made in ["stores", "stores/records", "stores/blobs"] {
        dir.made_dir(dir.join(made));
    }
    drop(tod::stores::open(Path::new("stores")).expect("both stores open again"));
    let mut names: Vec<String> = fs::read_dir(dir.join("stores"))
        .expect("the root reads")
        .map(|entry| {
            entry
                .expect("the entry reads")
                .file_name()
                .to_string_lossy()
                .into_owned()
        })
        .collect();
    names.sort();
    assert_eq!(names, ["blobs", "records"]);
    dir.owner_dir(dir.join("footprint"));
    let taken = tod::footprint::take_in(Path::new("footprint"), 30).expect("the take-in runs");
    for made in ["footprint/records", "footprint/blobs"] {
        dir.made_dir(dir.join(made));
    }
    assert_eq!(taken.events, 30);
    std::env::set_current_dir(env!("CARGO_TARGET_TMPDIR")).expect("the working directory is set");
    dir.finish();
}
