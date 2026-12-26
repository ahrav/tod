use std::fs::{self, DirBuilder, File};
use std::io::ErrorKind;
use std::os::fd::AsRawFd;
use std::os::unix::fs::{DirBuilderExt, symlink};
use std::path::PathBuf;
use std::process;

use super::{ENDED, PARTS, RESULT, SENT, line, mark, open_parts, regular};

const NONBLOCK: u32 = 0o4000;

fn case_dir(name: &str) -> PathBuf {
    let parent = std::env::temp_dir();
    let mut private = DirBuilder::new();
    private.mode(0o700);
    (0..16)
        .map(|count| parent.join(format!("unit-store-{name}-{}-{count}", process::id())))
        .find(|dir| match private.create(dir) {
            Ok(()) => true,
            Err(error) if error.kind() == ErrorKind::AlreadyExists => false,
            Err(error) => panic!("make {dir:?}: {error}"),
        })
        .expect("one of 16 names is free")
}

#[test]
fn a_mark_is_made_through_no_link_and_over_no_directory() {
    let dir = case_dir("mark");
    let outside = dir.join("outside");
    symlink(&outside, dir.join(SENT)).expect("link the mark");
    assert!(mark(&dir, SENT).is_err(), "a link to no file");
    assert!(!outside.exists(), "mark makes no target");
    fs::write(&outside, b"kept").expect("write the target");
    assert!(mark(&dir, SENT).is_err(), "a link to a file");
    assert_eq!(fs::read(&outside).expect("read the target"), b"kept");

    fs::create_dir(dir.join(ENDED)).expect("put a directory in the place of the mark");
    assert!(mark(&dir, ENDED).is_err(), "a directory");
    fs::remove_dir(dir.join(ENDED)).expect("remove the directory");
    assert_eq!([mark(&dir, ENDED), mark(&dir, ENDED)], [Ok(()), Ok(())]);
    assert_eq!(fs::read(dir.join(ENDED)).expect("read the mark"), b"");
    fs::remove_dir_all(dir).expect("remove the case's directory");
}

#[test]
fn a_file_is_read_through_no_link_and_by_the_kind_of_its_descriptor() {
    let dir = case_dir("regular");
    let file = dir.join("file");
    fs::write(&file, b"bytes").expect("write a file");
    assert_eq!(line(&file).expect("a file reads"), b"bytes");
    let opened = regular(&file).expect("a file opens");
    let info = fs::read_to_string(format!("/proc/self/fdinfo/{}", opened.as_raw_fd()));
    let info = info.expect("read the descriptor's flags");
    let flags = info.lines().find_map(|line| line.strip_prefix("flags:"));
    let flags = u32::from_str_radix(flags.expect("a line of flags").trim(), 8);
    assert_eq!(flags.expect("octal flags") & NONBLOCK, NONBLOCK);

    let link = dir.join(RESULT);
    symlink(&file, &link).expect("link to the file");
    assert!(regular(&link).is_err(), "a link to a file");
    assert!(line(&link).is_err(), "a link to a file");
    assert!(File::open(&dir).is_ok(), "a directory opens");
    let error = regular(&dir).expect_err("a directory is no file");
    assert_eq!(error.kind(), ErrorKind::InvalidData);
    fs::remove_dir_all(dir).expect("remove the case's directory");
}

#[test]
fn open_makes_no_part_on_a_target_whose_open_flags_are_unknown() {
    let root = case_dir("target");
    let error = open_parts(&root, None).expect_err("a target with no flags");
    assert_eq!(error.kind(), ErrorKind::Unsupported);
    let made = || fs::read_dir(&root).expect("list the root").count();
    assert_eq!(made(), 0, "a refused open makes no part");
    open_parts(&root, Some(0)).expect("available flags permit setup");
    assert_eq!(made(), PARTS.len());
    fs::remove_dir_all(root).expect("remove the case's directory");
}

#[test]
fn a_private_directory_is_refused_for_a_user_that_does_not_own_it() {
    let dir = case_dir("owner");
    let owner = super::run_user().expect("read this process's user");
    super::check_private_dir(&dir, owner).expect("the owner's private directory");
    for other in [owner ^ 1, owner.wrapping_add(1), u32::MAX - owner] {
        let error = super::check_private_dir(&dir, other).expect_err("another user's directory");
        assert_eq!(error.kind(), ErrorKind::PermissionDenied, "{other}");
    }
    fs::remove_dir_all(dir).expect("remove the case's directory");
}

#[test]
fn a_root_that_a_group_reaches_fails_setup_with_its_name_and_the_kind_of_the_check() {
    use std::os::unix::fs::PermissionsExt;
    let root = case_dir("kind");
    fs::set_permissions(&root, fs::Permissions::from_mode(0o750)).expect("loosen the root");
    let error = open_parts(&root, Some(0)).expect_err("a root that a group reaches");
    assert_eq!(error.kind(), ErrorKind::PermissionDenied);
    assert!(error.to_string().starts_with("the root: "), "{error}");
    let made = fs::read_dir(&root).expect("list the root").count();
    assert_eq!(made, 0, "a refused root gains no part");
    fs::remove_dir_all(root).expect("remove the case's directory");
}
