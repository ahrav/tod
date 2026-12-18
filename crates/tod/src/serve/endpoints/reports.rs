use std::fs::{self, OpenOptions};
use std::io::Read;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::Path;

use tod_listener_https::{Answer, Code};

use super::unavailable;

#[cfg(all(
    target_os = "linux",
    any(
        target_arch = "aarch64",
        target_arch = "arm",
        target_arch = "x86",
        target_arch = "x86_64",
        target_arch = "riscv64"
    )
))]
const NONBLOCK: i32 = 0o4000;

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
const NONBLOCK: i32 = 0;

/// `answer` lists newline-terminated sink lines in file order and preserves the bytes preceding each newline.
#[must_use]
pub(crate) fn answer(sink: &Path) -> Answer {
    let Some(bytes) = sink_bytes(sink) else {
        return unavailable();
    };
    Answer {
        code: Code::Ok,
        body: listed(&bytes),
    }
}

/// `sink_bytes` reads only when the path at lookup and the descriptor after open identify the same regular file.
fn sink_bytes(sink: &Path) -> Option<Vec<u8>> {
    let named = fs::symlink_metadata(sink).ok()?;
    let mut file = OpenOptions::new()
        .read(true)
        .custom_flags(NONBLOCK)
        .open(sink)
        .ok()?;
    let opened = file.metadata().ok()?;
    let same = named.dev() == opened.dev() && named.ino() == opened.ino();
    if !(named.is_file() && opened.is_file() && same) {
        return None;
    }
    let mut bytes = Vec::with_capacity(usize::try_from(opened.len()).unwrap_or(0));
    file.read_to_end(&mut bytes).ok()?;
    Some(bytes)
}

/// `listed` includes only newline-terminated lines.
#[must_use]
pub(crate) fn listed(sink: &[u8]) -> Vec<u8> {
    let mut lines: Vec<&[u8]> = sink.split(|byte| *byte == b'\n').collect();
    lines.pop();
    let mut body = Vec::with_capacity(sink.len() + 20);
    body.extend_from_slice(br#"{"v":1,"reports":["#);
    for (at, line) in lines.into_iter().enumerate() {
        if at > 0 {
            body.push(b',');
        }
        body.extend_from_slice(line);
    }
    body.extend_from_slice(b"]}");
    body
}

#[cfg(test)]
mod tests {
    use super::listed;

    #[test]
    fn the_list_holds_the_complete_lines_alone() {
        let empty = br#"{"v":1,"reports":[]}"#;
        assert_eq!(listed(b""), empty);
        assert_eq!(listed(br#"{"key":"a"}"#), empty, "one line with no newline");
        assert_eq!(listed(b"{}\n"), br#"{"v":1,"reports":[{}]}"#);
        assert_eq!(
            listed(b"{\"a\":1}\n{ \"b\" : 2 }\n{\"torn\""),
            br#"{"v":1,"reports":[{"a":1},{ "b" : 2 }]}"#
        );
    }
}
