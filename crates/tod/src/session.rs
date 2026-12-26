use std::ffi::OsString;
use std::fs::{self, DirBuilder, File};
use std::io::{self, ErrorKind, Write};
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};

use tod_core::records::TaskId;

use crate::cli;

pub const PROMPT_MAX: usize = 65_536;

#[derive(Debug, Clone)]
pub struct Settings {
    pub sessions: PathBuf,
    pub working: PathBuf,
    pub pairs: Vec<(String, String)>,
    pub program: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unlaunched {
    Prompt,
    WorkingRoot,
    Words,
    Directory(ErrorKind),
}

/// `launch` returns the words of `tod peer` for one session of `task`: `peer`, `<sessions>/<task>`, `<working>/<task>`,
/// each pair of `settings.pairs` as `<name>=<value>`, `--` and `settings.program`.
///
/// `launch` replaces both task directories. `remove_dir_all` deletes a directory there with its whole tree and removes a
/// symbolic link as a link. `launch` then creates each directory with the requested mode 0700, which the process mask
/// can narrow, and writes `prompt` to `<sessions>/<task>/prompt.md`.
///
/// The caller keeps both paths free of mount points at every depth, including bind mounts. `remove_dir_all` can delete
/// the entries of a mounted file system before it fails on the mount point.
///
/// # Errors
///
/// `Unlaunched::Prompt`, `Unlaunched::WorkingRoot` and `Unlaunched::Words` leave both paths unchanged. `launch` returns
/// `Unlaunched::Prompt` if `prompt` exceeds `PROMPT_MAX` bytes or contains invalid UTF-8, and `Unlaunched::WorkingRoot`
/// if `settings.working` contains invalid UTF-8 or is a relative path. It returns `Unlaunched::Words` if
/// `settings.program` is empty or starts with a relative path, or if the name of a pair is empty or contains `=`.
///
/// `Unlaunched::Directory` reports a failed removal, creation or write. A regular file at either path fails the
/// removal. Either directory can then be missing, partly removed or without `prompt.md`.
pub fn launch(
    settings: &Settings,
    task: TaskId,
    prompt: &[u8],
) -> Result<Vec<OsString>, Unlaunched> {
    if prompt.len() > PROMPT_MAX || std::str::from_utf8(prompt).is_err() {
        return Err(Unlaunched::Prompt);
    }
    if settings.working.to_str().is_none() || !settings.working.is_absolute() {
        return Err(Unlaunched::WorkingRoot);
    }
    let name = task.to_string();
    let (session, place) = (settings.sessions.join(&name), settings.working.join(&name));
    let mut words: Vec<OsString> = vec!["peer".into(), (&session).into(), (&place).into()];
    for (name, value) in &settings.pairs {
        if name == "TOD_SESSION_TEST_NO_UNIT" {
            return Err(Unlaunched::Words);
        }
        words.push(format!("{name}={value}").into());
    }
    words.push("--".into());
    words.extend(settings.program.iter().map(OsString::from));
    if cli::link(&words[1..]).is_none_or(|read| read.pairs != settings.pairs) {
        return Err(Unlaunched::Words);
    }
    remade(&session, &place, prompt).map_err(|error| Unlaunched::Directory(error.kind()))?;
    Ok(words)
}

fn remade(session: &Path, place: &Path, prompt: &[u8]) -> io::Result<()> {
    for dir in [session, place] {
        match fs::remove_dir_all(dir) {
            Err(error) if error.kind() != ErrorKind::NotFound => return Err(error),
            _ => {}
        }
    }
    for dir in [session, place] {
        DirBuilder::new().mode(0o700).create(dir)?;
    }
    written(session, prompt)
}

fn written(session: &Path, prompt: &[u8]) -> io::Result<()> {
    File::create_new(session.join("prompt.md"))?.write_all(prompt)
}

#[cfg(all(test, feature = "store-sqlite", feature = "blob-fs"))]
mod tests {
    use std::fs;
    use std::io::ErrorKind;
    use std::os::unix::fs::symlink;

    use super::{Unlaunched, written};
    use crate::stores::Scratch;

    #[test]
    fn a_link_or_a_file_at_the_prompts_name_fails_the_write_and_its_bytes_stay() {
        let binary = std::env::current_exe().expect("the test binary");
        let root = binary.parent().expect("the test binary's directory");
        let case = Scratch::new(root, "session-prompt").expect("a new scratch directory");
        let [linked, stood] = ["linked", "stood"].map(|name| {
            let session = case.path().join(name);
            fs::create_dir(&session).expect("a session directory");
            session
        });
        let (target, file) = (case.path().join("target"), stood.join("prompt.md"));
        for old in [&target, &file] {
            fs::write(old, "old").expect("an old file");
        }
        symlink(&target, linked.join("prompt.md")).expect("a symbolic link");
        let found = [(&linked, &target), (&stood, &file)].map(|(session, kept)| {
            let write = written(session, b"new");
            let failed = write.map_err(|error| Unlaunched::Directory(error.kind()));
            (
                failed,
                fs::read_to_string(kept).expect("the old file reads"),
            )
        });
        let refused = || {
            let failed = Unlaunched::Directory(ErrorKind::AlreadyExists);
            (Err(failed), "old".to_owned())
        };
        assert_eq!(found, [refused(), refused()], "a link, then a file");
        fs::remove_dir_all(case.path()).expect("the scratch directory is removed");
    }
}
