use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use serde_json::Value;
use tod_core::ports::failure_bundles::{BundleError, MAX_BUILD_LEN, MAX_INVARIANT_LEN, finding};

use crate::report::FailureId;

#[derive(Debug)]
pub struct Bundle {
    pub name: String,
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
        let invariant = format!("{case} {failure}");
        let name = format!("{}.json", finding(build, seed, &invariant)?);
        let [build, invariant] = [build, &*invariant].map(|text| Value::from(text).to_string());
        let text =
            format!(r#"{{"build":{build},"seed":{seed},"invariant":{invariant},"artifacts":[]}}"#);
        Ok(Self { name, text })
    }
}

pub(crate) struct Bundles {
    directory: PathBuf,
    build: String,
}

impl Bundles {
    pub(crate) fn judged(directory: &str, build: &str) -> Result<Self, String> {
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
        Ok(Self {
            directory: directory.into(),
            build: build.to_owned(),
        })
    }

    pub(crate) fn write(&self, case: &str, seed: u64, failure: &FailureId) -> Result<(), String> {
        let Bundle { name, text } =
            Bundle::new(&self.build, case, seed, failure).map_err(|_| {
                format!("not written: the invariant's text is over {MAX_INVARIANT_LEN} bytes")
            })?;
        lay(&self.directory, &name, text.as_bytes())
            .map_err(|(step, error)| format!("{name} not written: {step}: {error}"))
    }
}

fn lay(directory: &Path, name: &str, bytes: &[u8]) -> Result<(), (&'static str, io::Error)> {
    let mut nth = 0;
    let (mut file, other) = loop {
        let other = directory.join(other_name(name, nth));
        match fs::File::create_new(&other) {
            Ok(file) => break (file, other),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => nth += 1,
            Err(error) => return Err(("create", error)),
        }
    };
    let written = file.write_all(bytes).map_err(|error| ("write", error));
    drop(file);
    let laid = written
        .and_then(|()| fs::rename(&other, directory.join(name)).map_err(|error| ("rename", error)));
    if laid.is_err() {
        let _ = fs::remove_file(&other);
    }
    laid
}

/// `lay` renames this file to `name` once its bytes are written, so a reader of `*.json` sees a whole bundle or
/// none.
fn other_name(name: &str, nth: u32) -> String {
    format!("{name}.{}-{nth}.tmp", std::process::id())
}

#[cfg(test)]
mod tests {
    use super::other_name;

    #[test]
    fn the_other_name_of_a_write_holds_the_process_s_id_and_does_not_end_in_json() {
        let name = "00000000000054f99d4d7da291ef1360.json";
        let other = other_name(name, 0);
        let own = format!("{name}.{}-", std::process::id());
        assert!(other.starts_with(&own), "{other}");
        assert!(!other.ends_with(".json"), "{other}");
    }
}
