use std::fs::{self, File, OpenOptions};
use std::os::fd::{AsRawFd, OwnedFd};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt, symlink};
use std::os::unix::net::UnixListener;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use rusqlite::hooks::{AuthAction, AuthContext, Authorization};

pub const FILE: &str = "a file of 16 bytes";
pub const PIPE: &str = "a named pipe";
pub const OTHERS: [&str; 5] = [
    "a link to a file",
    "a link to nothing",
    "a directory",
    PIPE,
    "a socket",
];

const NO_WAIT: u32 = 0o4000;
const NO_FOLLOW: u32 = if cfg!(any(target_arch = "aarch64", target_arch = "arm")) {
    0o100_000
} else {
    0o400_000
};
const CLOSED_ON_EXEC: u32 = 0o2_000_000;
pub const HELD: u32 = NO_WAIT | NO_FOLLOW | CLOSED_ON_EXEC;

pub fn lay(kind: &str, log: &Path) {
    let name = log.file_name().and_then(|name| name.to_str());
    let name = name.expect("the log's name");
    match kind {
        FILE => {
            let mut options = OpenOptions::new();
            let file = options.write(true).create_new(true).mode(0o600).open(log);
            file.and_then(|file| file.set_len(16)).expect(kind);
        }
        "a link to a file" => {
            let main = name.strip_suffix("-wal").expect("a log's suffix");
            symlink(main, log).expect(kind);
        }
        "a link to nothing" => symlink("nothing", log).expect(kind),
        "a directory" => fs::create_dir(log).expect(kind),
        PIPE => {
            let program = ["/usr/bin/mkfifo", "/bin/mkfifo"].map(Path::new);
            let program = program.into_iter().find(|program| program.is_file());
            let program = program.expect("mkfifo stands at a fixed system path");
            let made = std::process::Command::new(program).arg(log).status();
            assert!(made.expect("run mkfifo").success(), "{kind}");
        }
        "a socket" => {
            let dir = File::open(log.parent().expect("a parent")).expect("open the directory");
            let through = format!("/proc/self/fd/{}/{name}", dir.as_raw_fd());
            drop(UnixListener::bind(through).expect(kind));
        }
        _ => panic!("no entry of the kind {kind}"),
    }
}

pub fn unlay(kind: &str, log: &Path) {
    match kind {
        "a directory" => fs::remove_dir(log).expect(kind),
        _ => fs::remove_file(log).expect(kind),
    }
}

pub fn held_by_a_writer(kind: &str, log: &Path) -> Option<File> {
    let mut both = OpenOptions::new();
    let both = both.read(true).write(true);
    (kind == PIPE).then(|| both.open(log).expect(kind))
}

pub fn with_no_mode_bit(log: &Path, judge: impl FnOnce(bool)) {
    fs::set_permissions(log, fs::Permissions::from_mode(0o000)).expect("take its bits");
    let refused = match File::open(log) {
        Ok(_) => {
            eprintln!("unexercised: this runner opens a log that has no mode bit");
            false
        }
        Err(error) => {
            assert_eq!(error.raw_os_error(), Some(13), "the plain open's refusal");
            true
        }
    };
    judge(refused);
    fs::set_permissions(log, fs::Permissions::from_mode(0o600)).expect("give them");
}

pub fn end_of_a_pipe() -> File {
    let (read, _) = std::io::pipe().expect("make a pipe");
    File::from(OwnedFd::from(read))
}

pub fn passes(
    mode: &'static str,
) -> (
    Arc<AtomicU64>,
    impl for<'c> FnMut(AuthContext<'c>) -> Authorization + Send + 'static,
) {
    let passes = Arc::new(AtomicU64::new(0));
    let seen = Arc::clone(&passes);
    let hook = move |context: AuthContext<'_>| {
        if let AuthAction::Pragma {
            pragma_name: "wal_checkpoint",
            pragma_value: Some(value),
        } = context.action
            && value == mode
        {
            seen.fetch_add(1, Ordering::Relaxed);
        }
        Authorization::Allow
    };
    (passes, hook)
}

pub fn read_only(log: &Path) -> Vec<u32> {
    let dir = log.parent().expect("a parent").canonicalize();
    let dir = dir.expect("the log's directory");
    let name = dir.join(log.file_name().expect("the log's name"));
    let gone = format!("{} (deleted)", name.display());
    let table = fs::read_dir("/proc/self/fd").expect("the descriptor table");
    let on_the_log = table.filter_map(|entry| {
        let entry = entry.expect("a descriptor");
        let target = fs::read_link(entry.path()).ok()?;
        (target == name || target == Path::new(&gone)).then(|| entry.file_name())
    });
    let flags = on_the_log.map(|number| {
        let info = fs::read_to_string(Path::new("/proc/self/fdinfo").join(number));
        let info = info.expect("the descriptor's flags");
        let flags = info.lines().find_map(|line| line.strip_prefix("flags:"));
        u32::from_str_radix(flags.expect("a flags line").trim(), 8).expect("octal flags")
    });
    let read_only = flags.filter(|flags| flags & 0o3 == 0);
    read_only.map(|flags| flags & HELD).collect()
}

#[allow(
    dead_code,
    reason = "the record store's cases and the blob store's read it"
)]
pub fn places(log: &Path) -> Vec<u64> {
    let dir = log.parent().expect("a parent").canonicalize();
    let dir = dir.expect("the log's directory");
    let name = dir.join(log.file_name().expect("the log's name"));
    let table = fs::read_dir("/proc/self/fd").expect("the descriptor table");
    let on_the_log = table.filter_map(|entry| {
        let entry = entry.expect("a descriptor");
        (fs::read_link(entry.path()).ok()? == name).then(|| entry.file_name())
    });
    let places = on_the_log.filter_map(|number| {
        let info = fs::read_to_string(Path::new("/proc/self/fdinfo").join(number));
        let info = info.expect("the descriptor's place");
        let field = |key: &str| info.lines().find_map(|line| line.strip_prefix(key));
        let flags = field("flags:").expect("a flags line").trim();
        let flags = u32::from_str_radix(flags, 8).expect("octal flags");
        let place = field("pos:").expect("a place line").trim().parse::<u64>();
        (flags & 0o3 == 0).then(|| place.expect("a place"))
    });
    places.collect()
}
