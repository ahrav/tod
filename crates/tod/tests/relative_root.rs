//! A relative root, resolved once at entry: the only test of this binary, since it changes the working commentlint: allow(JUDGE)
//! directory, which is process-wide. commentlint: allow(JUDGE)

#[cfg(all(feature = "store-sqlite", feature = "blob-fs"))]
#[test]
fn a_relative_root_names_the_pair_under_the_working_directory() {
    use std::fs;
    use std::os::unix::fs::PermissionsExt;
    use std::path::Path;

    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("relative-root");
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("the scratch directory is made");
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o700)).expect("the mode is set");
    std::env::set_current_dir(&dir).expect("the working directory is set");
    drop(tod::stores::create(Path::new("stores")).expect("both stores are made"));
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
    fs::create_dir(dir.join("footprint")).expect("the footprint's directory is made");
    fs::set_permissions(dir.join("footprint"), fs::Permissions::from_mode(0o700))
        .expect("the mode is set");
    let taken = tod::footprint::take_in(Path::new("footprint"), 30).expect("the take-in runs");
    assert_eq!(taken.events, 30);
    std::env::set_current_dir(env!("CARGO_TARGET_TMPDIR")).expect("the working directory is set");
    fs::remove_dir_all(&dir).expect("the scratch directory is removed");
}
