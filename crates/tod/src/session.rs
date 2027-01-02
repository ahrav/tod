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

pub type Launched = Result<Vec<OsString>, Unlaunched>;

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
    launched(settings, task, prompt, true)
}

pub fn launch_into_absent(settings: &Settings, task: TaskId, prompt: &[u8]) -> Launched {
    launched(settings, task, prompt, false)
}

fn launched(settings: &Settings, task: TaskId, prompt: &[u8], clear: bool) -> Launched {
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
    remade(&session, &place, prompt, clear).map_err(|error| Unlaunched::Directory(error.kind()))?;
    Ok(words)
}

fn remade(session: &Path, place: &Path, prompt: &[u8], clear: bool) -> io::Result<()> {
    for dir in [session, place].into_iter().filter(|_| clear) {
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

    fn scratch(name: &str) -> Scratch {
        let binary = std::env::current_exe().expect("the test binary");
        let root = binary.parent().expect("the test binary's directory");
        Scratch::new(root, name).expect("a new scratch directory")
    }

    #[test]
    fn the_prompts_bytes_go_through_the_creates_handle() {
        use std::os::unix::fs::PermissionsExt;
        const MASKED: &str = "masked-222";
        if !std::env::args().any(|word| word == MASKED) {
            let module = module_path!()
                .split_once("tod::")
                .expect("a module of the crate");
            let case = format!(
                "{}::the_prompts_bytes_go_through_the_creates_handle",
                module.1
            );
            let child = std::process::Command::new("/bin/sh")
                .args(["-c", "umask 222 && exec \"$0\" \"$@\""])
                .arg(std::env::current_exe().expect("the test binary"))
                .args(["--exact", &case, "--nocapture", MASKED])
                .output()
                .expect("the masked case runs");
            let out = String::from_utf8_lossy(&child.stdout);
            let err = String::from_utf8_lossy(&child.stderr);
            assert!(child.status.success(), "{out} {err}");
            assert!(out.contains("masked-222 to its end\n"), "{out} {err}");
            return;
        }
        let case = scratch("session-handle");
        let session = case.path().join("session");
        fs::create_dir(&session).expect("a session directory");
        fs::set_permissions(&session, fs::Permissions::from_mode(0o700))
            .expect("an owner's directory");
        let write = written(&session, b"new").map_err(|error| error.kind());
        let file = session.join("prompt.md");
        let masked = fs::metadata(&file).map(|found| found.permissions().mode() & 0o222);
        assert_eq!(
            masked.ok(),
            Some(0),
            "the mask leaves the new file no write bit"
        );
        assert_eq!(
            (write, fs::read(&file).ok()),
            (Ok(()), Some(b"new".to_vec()))
        );
        fs::remove_dir_all(case.path()).expect("the scratch directory is removed");
        println!("{MASKED} to its end");
    }

    #[test]
    fn a_dangling_link_at_the_prompts_name_fails_the_write_and_gains_no_target() {
        let case = scratch("session-dangling");
        let (session, target) = (case.path().join("session"), case.path().join("target"));
        fs::create_dir(&session).expect("a session directory");
        symlink(&target, session.join("prompt.md")).expect("a symbolic link");
        let write = written(&session, b"new").map_err(|error| error.kind());
        let stands = fs::symlink_metadata(&target).map(|_| ());
        assert_eq!(
            (write, stands.map_err(|error| error.kind())),
            (Err(ErrorKind::AlreadyExists), Err(ErrorKind::NotFound))
        );
        fs::remove_dir_all(case.path()).expect("the scratch directory is removed");
    }

    #[test]
    fn the_prompt_is_made_under_a_filter_that_refuses_each_create_with_no_exclusive_flag() {
        use libc::{BPF_ABS, BPF_ALU, BPF_AND, BPF_JEQ, BPF_JMP, BPF_K, BPF_LD, BPF_RET, BPF_W};
        let case = scratch("session-exclusive");
        let session = case.path().join("session");
        fs::create_dir(&session).expect("a session directory");
        let step = |code: u32, jf: u8, k: u32| libc::sock_filter {
            code: u16::try_from(code).expect("a code of sixteen bits"),
            jt: 0,
            jf,
            k,
        };
        let word = |flag: libc::c_long| u32::try_from(flag).expect("a word of 32 bits");
        let flags = if cfg!(target_endian = "big") { 36 } else { 32 };
        let both = libc::c_long::from(libc::O_CREAT | libc::O_EXCL);
        let refusal = libc::SECCOMP_RET_ERRNO | word(libc::EXDEV.into());
        let filter = [
            step(BPF_LD | BPF_W | BPF_ABS, 0, 0),
            step(BPF_JMP | BPF_JEQ | BPF_K, 4, word(libc::SYS_openat)),
            step(BPF_LD | BPF_W | BPF_ABS, 0, flags),
            step(BPF_ALU | BPF_AND | BPF_K, 0, word(both)),
            step(BPF_JMP | BPF_JEQ | BPF_K, 1, word(libc::O_CREAT.into())),
            step(BPF_RET | BPF_K, 0, refusal),
            step(BPF_RET | BPF_K, 0, libc::SECCOMP_RET_ALLOW),
        ];
        let program = libc::sock_fprog {
            len: 7,
            filter: filter.as_ptr().cast_mut(),
        };
        let installed = unsafe {
            libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) == 0
                && libc::prctl(
                    libc::PR_SET_SECCOMP,
                    libc::SECCOMP_MODE_FILTER,
                    &raw const program,
                ) == 0
        };
        assert!(installed, "the host installs a filter");
        let plain = fs::File::create(case.path().join("plain")).map(|_| ());
        let write = written(&session, b"new").map_err(|error| error.raw_os_error());
        assert_eq!(
            (plain.map_err(|error| error.raw_os_error()), write),
            (Err(Some(libc::EXDEV)), Ok(()))
        );
        assert_eq!(
            fs::read(session.join("prompt.md")).ok(),
            Some(b"new".to_vec())
        );
        fs::remove_dir_all(case.path()).expect("the scratch directory is removed");
    }

    #[test]
    fn a_failed_create_of_the_prompt_ends_the_launch_as_a_directory_failure() {
        use tod_core::records::{TaskId, Timestamp};
        let case = scratch("session-ending");
        let task = TaskId::mint(Timestamp::from_millis(5), 1).expect("a time inside the id range");
        let most = usize::try_from(libc::PATH_MAX).expect("a positive bound") - 1;
        let aim = most - 1 - task.to_string().len();
        let mut sessions = case.path().to_path_buf();
        while sessions.as_os_str().len() + "/prompt.md".len() <= aim {
            let room = aim - sessions.as_os_str().len() - 1;
            sessions.push("s".repeat(room.min(255)));
        }
        let working = case.path().join("working");
        for root in [&sessions, &working] {
            fs::create_dir_all(root).expect("a root");
        }
        let settings = super::Settings {
            sessions,
            working,
            pairs: Vec::new(),
            program: vec!["/bin/p".into()],
        };
        let failed = super::launch(&settings, task, b"new");
        let session = settings.sessions.join(task.to_string());
        let entries = fs::read_dir(&session).map(Iterator::count);
        assert_eq!(
            (failed, entries.map_err(|error| error.kind())),
            (
                Err(Unlaunched::Directory(ErrorKind::InvalidFilename)),
                Ok(0)
            )
        );
        fs::remove_dir_all(case.path()).expect("the scratch directory is removed");
    }
}
