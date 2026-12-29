use std::fs;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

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
        let other = self.directory.join(other_name(&name));
        let mut step = "write";
        let written = fs::write(&other, text).and_then(|()| {
            step = "rename";
            fs::rename(&other, self.directory.join(&name))
        });
        written.map_err(|error| {
            let _ = fs::remove_file(&other);
            format!("{name} not written: {step}: {error}")
        })
    }
}

/// `write` renames this file to `name` once its bytes are written, so a reader of `*.json` sees a whole bundle or
/// none.
fn other_name(name: &str) -> String {
    let since = SystemTime::now().duration_since(UNIX_EPOCH);
    let nanos = since.unwrap_or_default().as_nanos();
    format!("{name}.{}-{nanos}.tmp", std::process::id())
}

#[cfg(test)]
mod tests {
    use super::other_name;

    #[test]
    fn the_other_name_of_a_write_holds_the_process_s_id_and_does_not_end_in_json() {
        let name = "00000000000054f99d4d7da291ef1360.json";
        let other = other_name(name);
        let own = format!("{name}.{}-", std::process::id());
        assert!(other.starts_with(&own), "{other}");
        assert!(!other.ends_with(".json"), "{other}");
    }
}
