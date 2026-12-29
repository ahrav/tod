use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use serde_json::Value;
use tod_core::ports::failure_bundles::{BundleError, MAX_BUILD_LEN, MAX_INVARIANT_LEN, finding};

use crate::report::FailureId;

const OTHER_NAMES_MAX: u32 = 64;

/// `Bundle::new` returns `name` as `{finding}.json` for the build, the seed and the invariant that `text` holds.
#[derive(Debug)]
pub struct Bundle {
    /// The file's basename.
    pub name: String,
    /// The file's whole contents.
    pub text: String,
}

impl Bundle {
    /// For the same `build` and `seed`, changing the invariant text `{case} {failure}` gives the bundle a different
    /// finding ID.
    pub fn new(
        build: &str,
        case: &str,
        seed: u64,
        failure: &FailureId,
    ) -> Result<Self, BundleError> {
        if !is_case_name(case) {
            return Err(BundleError::Malformed);
        }
        let invariant = format!("{case} {failure}");
        let name = format!("{}.json", finding(build, seed, &invariant)?);
        let [json_build, json_invariant] = [build, &*invariant].map(Value::from);
        let text = format!(
            r#"{{"build":{json_build},"seed":{seed},"invariant":{json_invariant},"artifacts":[]}}"#
        );
        Ok(Self { name, text })
    }
}

fn is_case_name(case: &str) -> bool {
    !case.is_empty() && !case.contains(' ')
}

pub(crate) struct Bundles {
    directory: PathBuf,
    build: String,
}

impl Bundles {
    pub(crate) fn judged(directory: &str, build: &str, cases: &[&str]) -> Result<Self, String> {
        let named = |byte: u8| byte.is_ascii_alphanumeric() || b"._-".contains(&byte);
        let first = build.starts_with(|c: char| c.is_ascii_alphanumeric());
        if !first || build.len() > MAX_BUILD_LEN || !build.bytes().all(named) {
            return Err(format!(
                "--build {build}: a build is 1 to {MAX_BUILD_LEN} ASCII letters, digits, '.', '_' and '-', \
                 the first a letter or a digit"
            ));
        }
        let found = fs::metadata(directory);
        let found = found.map_err(|error| format!("--bundles {directory}: {error}"))?;
        if !found.is_dir() {
            return Err(format!(
                "--bundles {directory}: the path names no directory"
            ));
        }
        if let Some(case) = cases.iter().find(|case| !is_case_name(case)) {
            return Err(format!(
                "--bundles: the case name {case:?} is empty or holds a space"
            ));
        }
        Ok(Self {
            directory: directory.into(),
            build: build.to_owned(),
        })
    }

    pub(crate) fn write(&self, case: &str, seed: u64, failure: &FailureId) -> Result<(), String> {
        let Bundle { name, text } =
            Bundle::new(&self.build, case, seed, failure).map_err(|error| match error {
                BundleError::TooLong => {
                    format!("not written: the invariant's text is over {MAX_INVARIANT_LEN} bytes")
                }
                other => format!("not written: {other}"),
            })?;
        lay(&self.directory, &name, text.as_bytes(), fs::File::sync_all)
    }
}

fn lay(
    directory: &Path,
    name: &str,
    bytes: &[u8],
    sync: fn(&fs::File) -> io::Result<()>,
) -> Result<(), String> {
    let line = |step, error| format!("{name} not written: {step}: {error}");
    let (mut file, other) = other_file(directory, name).map_err(|error| line("create", error))?;
    let written = file.write_all(bytes).map_err(|error| line("write", error));
    let synced = written.and_then(|()| sync(&file).map_err(|error| line("sync", error)));
    drop(file);
    let laid = synced.and_then(|()| {
        fs::rename(&other, directory.join(name)).map_err(|error| line("rename", error))
    });
    if laid.is_err() {
        let _ = fs::remove_file(&other);
    }
    laid
}

fn other_file(directory: &Path, name: &str) -> io::Result<(fs::File, PathBuf)> {
    let mut taken = io::ErrorKind::AlreadyExists.into();
    for nth in 0..OTHER_NAMES_MAX {
        let other = directory.join(other_name(name, nth));
        match fs::File::create_new(&other) {
            Ok(file) => return Ok((file, other)),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => taken = error,
            Err(error) => return Err(error),
        }
    }
    Err(taken)
}

/// `lay` renames this file to `name` once its bytes are written and `sync` returned `Ok`, so a reader of `*.json`
/// sees a whole bundle or none.
fn other_name(name: &str, nth: u32) -> String {
    format!("{name}.{}-{nth}.tmp", std::process::id())
}

#[cfg(test)]
#[path = "../tests/support/bundle_directory.rs"]
mod bundle_directory;

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::{fs, io};

    use super::{Bundles, lay, other_name};
    use crate::report::FailureId;

    fn scratch() -> PathBuf {
        super::bundle_directory::create(&std::env::temp_dir(), "unsynced")
    }

    #[test]
    fn scratch_directories_with_the_same_process_id_are_independent() {
        let first = scratch();
        let second = scratch();
        assert_ne!(first, second);
        assert!(first.is_dir());
        fs::remove_dir(second).unwrap();
        fs::remove_dir(first).unwrap();
    }

    #[test]
    fn the_other_name_of_a_write_holds_the_process_s_id_and_does_not_end_in_json() {
        let name = "00000000000054f99d4d7da291ef1360.json";
        let other = other_name(name, 0);
        assert_eq!(other, format!("{name}.{}-0.tmp", std::process::id()));
        assert!(!other.ends_with(".json"), "{other}");
    }

    #[test]
    fn a_case_name_that_a_bundle_refuses_does_not_read_as_a_text_over_the_bound() {
        let (directory, build) = ("an absent directory".into(), "b".to_owned());
        let bundles = Bundles { directory, build };
        let reason = bundles.write("a b", 7, &FailureId::Panic);
        let reason = reason.expect_err("a refused case name");
        let own = "not written: a field of the bundle is empty or breaks the wire format";
        assert_eq!(reason, own);
    }

    #[test]
    fn a_sync_that_fails_behind_the_bytes_gives_one_line_and_leaves_the_directory_as_it_stood() {
        fn refused(file: &fs::File) -> io::Result<()> {
            let len = file.metadata()?.len();
            Err(io::Error::other(format!("refused behind {len} bytes")))
        }
        let name = "00000000000054f99d4d7da291ef1360.json";
        let directory = scratch();
        let files = || {
            let entries = fs::read_dir(&directory).expect("the directory lists");
            let paths = entries.map(|entry| entry.expect("an entry").path());
            let read = |path| (fs::read(&path).expect("the entry's bytes"), path);
            paths.map(read).collect::<Vec<_>>()
        };
        let first = (lay(&directory, name, b"whole", refused), files());
        let own = directory.join(name);
        fs::write(&own, "other bytes").expect("a file under the bundle's name");
        let second = (lay(&directory, name, b"whole", refused), files());
        fs::remove_dir_all(&directory).expect("the directory is removed");
        let line = format!("{name} not written: sync: refused behind 5 bytes");
        assert_eq!(first, (Err(line.clone()), vec![]));
        assert_eq!(second, (Err(line), vec![(b"other bytes".to_vec(), own)]));
    }
}
