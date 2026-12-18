use std::fs::{self, Metadata, OpenOptions};
use std::io::Read;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

use tod_listener_https::{Answer, Code};

use super::unavailable;

#[cfg(all(target_os = "linux", any(target_arch = "aarch64", target_arch = "arm")))]
const OPEN: Option<i32> = Some(0o4000 | 0o100000);

#[cfg(all(
    target_os = "linux",
    any(target_arch = "x86", target_arch = "x86_64", target_arch = "riscv64")
))]
const OPEN: Option<i32> = Some(0o4000 | 0o400000);

#[cfg(not(all(
    target_os = "linux",
    any(
        target_arch = "aarch64",
        target_arch = "arm",
        target_arch = "x86",
        target_arch = "x86_64",
        target_arch = "riscv64"
    )
)))]
const OPEN: Option<i32> = None;

/// `Sink` binds reads at `path` to the file identity admitted by `Sink::new`.
pub struct Sink {
    path: PathBuf,
    admitted: Option<(u64, u64, u32)>,
}

impl Sink {
    #[must_use]
    pub fn new(path: &Path) -> Self {
        let uid = crate::stores::run_user().ok();
        let found = fs::symlink_metadata(path).ok();
        let admitted = uid
            .zip(found)
            .and_then(|(uid, found)| private(&found, uid).then(|| (found.dev(), found.ino(), uid)));
        Self {
            path: path.to_path_buf(),
            admitted,
        }
    }
}

fn private(found: &Metadata, uid: u32) -> bool {
    found.is_file() && found.nlink() == 1 && found.uid() == uid && found.mode() & 0o077 == 0
}

/// `answer` lists newline-terminated sink lines in file order and preserves the bytes preceding each newline.
#[must_use]
pub(crate) fn answer(sink: &Sink) -> Answer {
    let Some(body) = sink_bytes(sink).and_then(|bytes| listed(&bytes)) else {
        return unavailable();
    };
    Answer {
        code: Code::Ok,
        body,
    }
}

/// `sink_bytes` reads only when the path at lookup and the descriptor after open identify the admitted file.
fn sink_bytes(sink: &Sink) -> Option<Vec<u8>> {
    let (flags, (dev, ino, uid)) = (OPEN?, sink.admitted?);
    let admitted =
        |found: &Metadata| private(found, uid) && (found.dev(), found.ino()) == (dev, ino);
    let named = fs::symlink_metadata(&sink.path).ok()?;
    if !admitted(&named) {
        return None;
    }
    let mut options = OpenOptions::new();
    let mut file = options
        .read(true)
        .custom_flags(flags)
        .open(&sink.path)
        .ok()?;
    if !admitted(&file.metadata().ok()?) {
        return None;
    }
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes).ok()?;
    Some(bytes)
}

/// `listed` includes only newline-terminated lines, and returns `None` where its body cannot be reserved.
#[must_use]
pub(crate) fn listed(sink: &[u8]) -> Option<Vec<u8>> {
    let end = sink.iter().rposition(|byte| *byte == b'\n');
    let complete = end.map_or(&sink[..0], |end| &sink[..end]);
    let mut body = Vec::new();
    body.try_reserve_exact(complete.len() + 20).ok()?;
    body.extend_from_slice(br#"{"v":1,"reports":["#);
    if end.is_some() {
        for (at, line) in complete.split(|byte| *byte == b'\n').enumerate() {
            if at > 0 {
                body.push(b',');
            }
            body.extend_from_slice(line);
        }
    }
    body.extend_from_slice(b"]}");
    Some(body)
}

#[cfg(test)]
mod tests {
    use super::listed;

    #[test]
    fn the_list_holds_the_complete_lines_alone() {
        let empty = br#"{"v":1,"reports":[]}"#.to_vec();
        assert_eq!(listed(b""), Some(empty.clone()));
        assert_eq!(
            listed(br#"{"key":"a"}"#),
            Some(empty),
            "one line with no newline"
        );
        assert_eq!(listed(b"{}\n"), Some(br#"{"v":1,"reports":[{}]}"#.to_vec()));
        let body = listed(b"{\"a\":1}\n{ \"b\" : 2 }\n{\"torn\"");
        assert_eq!(
            body,
            Some(br#"{"v":1,"reports":[{"a":1},{ "b" : 2 }]}"#.to_vec())
        );
    }

    #[test]
    fn the_body_reserves_the_complete_lines_and_its_frame_alone() {
        let complete = b"{\"a\":1}\n{\"b\":2}\n".to_vec();
        let short = listed(&complete).expect("a body");
        let torn = listed(&[&complete[..], &[b'x'; 4096][..]].concat()).expect("a body");
        assert_eq!(short, torn, "the torn tail is left out");
        assert_eq!(
            torn.capacity(),
            complete.len() - 1 + 20,
            "no room for the tail"
        );
    }
}
