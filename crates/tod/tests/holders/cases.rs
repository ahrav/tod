use std::ffi::{CStr, CString, OsStr};
use std::fs::{self, File};
use std::io::{self, BufRead, BufReader, ErrorKind, Write};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt, symlink};
use std::os::unix::net::UnixStream;
use std::os::unix::process::{CommandExt, parent_id};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
use std::time::Duration;

use libc::{
    BPF_ABS, BPF_JEQ, BPF_JMP, BPF_LD, BPF_RET, SYS_getdents64, SYS_openat, SYS_openat2, SYS_statx,
};
use libc::{SECCOMP_FILTER_FLAG_NEW_LISTENER as NEW_LISTENER, SECCOMP_SET_MODE_FILTER as FILTER};
use libc::{SECCOMP_IOCTL_NOTIF_RECV as NOTIF_RECV, SECCOMP_IOCTL_NOTIF_SEND as NOTIF_SEND};
use libc::{SECCOMP_USER_NOTIF_FLAG_CONTINUE as CONTINUE, c_long, c_ulong};
use libc::{pollfd, seccomp_notif, seccomp_notif_resp};
use tod::serve::host::HostFns;
use tod::stores::{self, Scratch, path_of};
use tod_host_os::cache::pinned;

const ROLE: &str = "TOD_HOLDERS_ROLE";
const TOD: &str = env!("CARGO_BIN_EXE_tod");

const MOUNT: &str = "a mount stands there";
const KIND: &str = "it is neither a file nor a directory";
const OTHER: &str = "the open met another file than the listing";
const OFF: &str = "it stands on no local XFS filesystem";
const YOUNG: &str = "it changes all the time, or its time of change is ahead of the clock";
const LATE: &str = "the clock stands where the times of a filesystem can end";
const CHANGED: &str = "an entry changed under the word";
const CROSSED: &str = "Invalid cross-device link (os error 18)";
const LINKED: &str = "Too many levels of symbolic links (os error 40)";
const FULL: &str = "Too many open files (os error 24)";
const FAILED: &str = "Input/output error (os error 5)";
const MISSING: &str = "Function not implemented (os error 38)";

/// The names that the cases make, each without the digits and the `-` at its end. The first one is empty.
const KNOWN: &str = " a alias b bare c came data data-old f fd fdinfo fs leases-enable mountinfo moved named next odd one \
    outside own proc self status sub sub-d sub.was sys task two";

/// The directory that `root` made last. The hooks of `HostFns` capture nothing, so they read it here.
static CASE: Mutex<PathBuf> = Mutex::new(PathBuf::new());

const CASES: [(&str, fn()); 12] = [
    ("a_second_thread_is_named_behind_its_first_ones_end", thread),
    ("each_use_alone_reads_somebody_or_nobody", alone),
    ("two_holders_stand_in_one_answer", two),
    ("an_open_behind_the_first_lease_is_told", behind),
    ("what_the_word_cannot_judge_reads_unread", unjudged),
    ("each_lease_is_read_back_while_both_locks_stand", each),
    ("what_the_word_cannot_finish_ends_at_status_3", unfinished),
    ("what_moves_under_the_word_reads_unread", moved),
    ("a_name_that_leads_elsewhere_is_not_opened", led),
    ("a_listing_that_fails_reads_unread", listing),
    ("the_directory_above_is_opened_once", swapped),
    ("a_change_at_the_tick_itself_is_waited_for", waits),
];

pub fn main() {
    if let Ok(role) = std::env::var(ROLE) {
        return play(&role, &PathBuf::from(std::env::args_os().nth(1).unwrap()));
    }
    let args: Vec<String> = std::env::args().skip(1).collect();
    let given = |word: &str| args.iter().any(|arg| arg == word);
    let every = args.iter().all(|arg| arg.starts_with('-'));
    for (name, case) in CASES.iter().filter(|_| !given("--ignored")) {
        match given("--list") {
            true => println!("{name}: test"),
            false if every || given(name) => case(),
            false => {}
        }
    }
}

fn hold<T>(mut kept: T, mut each: impl FnMut(&mut T)) {
    let parent = parent_id();
    println!("@held");
    while parent_id() == parent {
        each(&mut kept);
        std::thread::sleep(Duration::from_millis(1));
    }
}

fn play(role: &str, path: &Path) {
    let open = |flags| {
        let mut options = File::options();
        options.read(true).custom_flags(flags).open(path).unwrap()
    };
    if role == "hides" {
        tod_host_os::dumps::forbid().unwrap();
    }
    match role {
        "reads" | "hides" => hold(open(0), |_| ()),
        "points" => hold(open(libc::O_PATH), |_| ()),
        "locks" => hold(stores::lock(path).unwrap(), |_| ()),
        "maps" => {
            let (file, null) = (open(0), std::ptr::null_mut());
            let (read, kind) = (libc::PROT_READ, libc::MAP_PRIVATE);
            // SAFETY: At a null address the kernel chooses the place, and the role reads no byte of the mapping.
            let at = unsafe { libc::mmap(null, 1, read, kind, file.as_raw_fd(), 0) };
            assert_ne!(at, libc::MAP_FAILED);
            drop(file);
            hold((), |_| ());
        }
        "sends" => {
            send(&open(0));
            hold((), |_| ());
        }
        "stands" => {
            let shell = ["-c", "echo @held; read line"];
            let error = Command::new("/bin/sh").args(shell).current_dir(path).exec();
            panic!("the shell runs: {error}");
        }
        "writes" => {
            let file = File::options().append(true).open(path).unwrap();
            std::thread::spawn(|| {
                while fs::read_dir("/proc/self/fd").unwrap().count() > 0 {
                    std::thread::yield_now();
                }
                hold(file, |file| file.write_all(b"x").unwrap());
            });
            // SAFETY: `SYS_exit` takes one integer, and the thread that it ends holds no lock.
            unsafe { libc::syscall(libc::SYS_exit, 0) };
        }
        "crosses" => {
            let (sub, proc) = (path.join("sub"), lay(path, "8:1", "-old"));
            let (above, two) = (path.parent().unwrap(), path.with_file_name("two"));
            bind(&sub, &sub);
            let told = heard(path, &system(), &proc);
            assert_eq!(told, unread(&sub, CROSSED), "no table names it");
            bind(path, &two);
            let removed = remove(&File::open(above).unwrap(), "two".as_ref());
            assert_eq!(removed.unwrap_err().kind(), ErrorKind::CrossesDevices);
            // The directory above stands again at the root.
            bind(above, path);
            assert_eq!(word(path), unread(path, MOUNT));
        }
        "covers" => {
            // SAFETY: `unshare` takes one integer.
            assert_eq!(unsafe { libc::unshare(libc::CLONE_NEWNS) }, 0);
            bind(&path.join("data-old"), &path.join("data/sub"));
            hold((), |_| ());
        }
        // The argument leads into the mounts of another process, which has one below the root.
        "looks" => {
            let peer = holder("covers", path);
            let view = format!("/proc/{}/root{}/data", peer.0.id(), path.display());
            assert_eq!(word(view.as_ref()), unread(view.as_ref(), LINKED));
        }
        // The argument moves from one view of `path` to another, which has a mount below the root.
        "views" => {
            let [one, two, alias] = ["one", "two", "alias"].map(|name| path.join(name));
            bind(path, &one);
            bind(path, &two);
            bind(&path.join("data-old"), &two.join("data/sub"));
            symlink("one", &alias).unwrap();
            let mut fns = system();
            fns.file_system = |root| {
                let alias = fs::canonicalize(root)
                    .ok()?
                    .parent()?
                    .with_file_name("alias");
                fs::remove_file(&alias).ok()?;
                symlink("two", alias).ok()?;
                (system().file_system)(root)
            };
            let told = heard(&alias.join("data"), &fns, Path::new("/proc"));
            assert_eq!(told, unread(&one.join("data"), CHANGED));
        }
        other => panic!("no role is named {other}"),
    }
}

fn bind(from: &Path, to: &Path) {
    let _ = fs::create_dir(to);
    let bound = ran(Command::new("mount").arg("--bind").args([from, to]));
    assert_eq!(bound.0, 0);
}

/// `apart` plays `role` in a mount namespace of its own. The role holds each whole answer against the expected one, and it
/// prints nothing and ends at status 0 where each is right.
fn apart(role: &str, path: &Path) {
    let (mut own, test) = (Command::new("unshare"), std::env::current_exe());
    own.arg("-rm").arg(test.unwrap()).arg(path).env(ROLE, role);
    assert_eq!(ran(&mut own), (0, String::new()), "{role}");
}

fn send(file: &File) {
    let (mut byte, mut space) = ([0_u8], [0_u64; 8]);
    let (iov_base, iov_len) = (byte.as_mut_ptr().cast(), 1);
    let mut part = libc::iovec { iov_base, iov_len };
    // SAFETY: All bits zero is a valid `msghdr`. Its pointers name `part` and `space`, which outlive the calls, and
    // `space` is aligned and long enough for the one header with the one descriptor that the lines below write.
    let sent = unsafe {
        let mut message: libc::msghdr = std::mem::zeroed();
        (message.msg_iov, message.msg_iovlen) = (&raw mut part, 1);
        message.msg_control = space.as_mut_ptr().cast();
        message.msg_controllen = libc::CMSG_SPACE(4) as _;
        let head = libc::CMSG_FIRSTHDR(&raw const message);
        (*head).cmsg_level = libc::SOL_SOCKET;
        (*head).cmsg_type = libc::SCM_RIGHTS;
        (*head).cmsg_len = libc::CMSG_LEN(4) as _;
        libc::CMSG_DATA(head).cast::<i32>().write(file.as_raw_fd());
        libc::sendmsg(0, &raw const message, 0)
    };
    assert_eq!(sent, 1, "the message waits in the socket");
}

/// The role's process and the other end of the socket that stands as its standard input.
struct Holder(Child, #[expect(dead_code)] UnixStream);

impl Drop for Holder {
    fn drop(&mut self) {
        self.0.kill().unwrap();
        self.0.wait().unwrap();
    }
}

fn holder(role: &str, path: &Path) -> Holder {
    let (ours, theirs) = UnixStream::pair().unwrap();
    let mut command = Command::new(std::env::current_exe().unwrap());
    command.arg(path).env(ROLE, role).stdout(Stdio::piped());
    let mut child = command.stdin(OwnedFd::from(theirs)).spawn().unwrap();
    let (out, mut line) = (child.stdout.take().unwrap(), String::new());
    let holder = Holder(child, ours);
    BufReader::new(out).read_line(&mut line).unwrap();
    assert_eq!(line, "@held\n", "{role}");
    holder
}

fn root(name: &str) -> (PathBuf, PathBuf) {
    let scratch = Scratch::new(Path::new(env!("CARGO_TARGET_TMPDIR")), name);
    let above = scratch.unwrap().path().to_owned();
    let data = above.join("data");
    for dir in ["data/sub", "data-old"] {
        fs::create_dir_all(above.join(dir)).unwrap();
    }
    for file in ["data/a", "data/sub/c", "data/sub-d", "data-old/f"] {
        fs::write(above.join(file), "x").unwrap();
    }
    fs::hard_link(data.join("a"), data.join("b")).unwrap();
    above.clone_into(&mut CASE.lock().unwrap());
    (above, data)
}

/// `ours` resolves a path that `run` gave a hook. It fails on a path outside the data directory that `root` made last.
fn ours(path: &Path) -> PathBuf {
    let found = fs::read_link(path)
        .or_else(|_| fs::canonicalize(path))
        .unwrap();
    let data = CASE.lock().unwrap().join("data");
    assert!(found.starts_with(&data), "{found:?} is below {data:?}");
    found
}

/// `at` returns the path of `file`, an open file of the case, where it ends in `name`.
fn at(file: &File, name: &str) -> Option<PathBuf> {
    Some(ours(&path_of(file))).filter(|path| path.ends_with(name))
}

fn system() -> HostFns {
    HostFns::system()
}

/// `remove` removes the entry `name` of `dir` with all below it. It enters no link and no mount, and it stops at a name
/// that no case makes.
fn remove(dir: &File, name: &OsStr) -> io::Result<()> {
    let text = name.to_string_lossy();
    let text = text.trim_end_matches(|end: char| end.is_ascii_digit() || end == '-');
    let known = KNOWN.split(' ').any(|known| known == text) || text.starts_with("holders-");
    assert!(known, "no case makes {name:?}");
    let (found, at) = (pinned(Some(dir), name.as_ref())?, path_of(dir).join(name));
    if !found.metadata()?.is_dir() {
        return fs::remove_file(at);
    }
    for entry in fs::read_dir(path_of(&found))?.collect::<io::Result<Vec<_>>>()? {
        remove(&found, &entry.file_name())?;
    }
    fs::remove_dir(at)
}

fn clean(above: &Path) {
    let base = File::open(above.parent().unwrap()).unwrap();
    remove(&base, above.file_name().unwrap()).unwrap();
}

/// The table lists `holders` alone, each by a link to its directory of `/proc`.
fn table(above: &Path, holders: &[&Holder]) -> PathBuf {
    let proc = Scratch::new(above, "proc").unwrap().path().to_owned();
    let ids = holders.iter().map(|holder| holder.0.id().to_string());
    for id in ids.chain(["self", "sys"].map(str::to_owned)) {
        symlink(Path::new("/proc").join(&id), proc.join(id)).unwrap();
    }
    proc
}

/// `lay` writes the switch of the leases at 1 and a mount table of one line, whose mount point is the path of `data`
/// with `below` behind it.
fn lay(data: &Path, device: &str, below: &str) -> PathBuf {
    let own = data.with_file_name("own");
    let line = format!("9 1 {device} / {}{below} rw - xfs x rw\n", data.display());
    for (file, text) in [("self/mountinfo", &*line), ("sys/fs/leases-enable", "1\n")] {
        fs::create_dir_all(own.join(file).parent().unwrap()).unwrap();
        fs::write(own.join(file), text).unwrap();
    }
    own
}

/// `tree` reads each name below `dir` with its bytes, in the order of the directory.
fn tree(dir: &Path) -> Vec<(PathBuf, Option<Vec<u8>>)> {
    let names = fs::read_dir(dir).unwrap().map(|name| name.unwrap().path());
    let below = names.flat_map(|path| match path.is_dir() && !path.is_symlink() {
        true => [vec![(path.clone(), None)], tree(&path)].concat(),
        false => vec![(path.clone(), fs::read(path).ok())],
    });
    below.collect()
}

type Said = (i32, String);

fn ran(command: &mut Command) -> Said {
    let ran = command.output().unwrap();
    assert!(ran.stderr.is_empty(), "{ran:?}");
    let out = String::from_utf8(ran.stdout).unwrap();
    (ran.status.code().unwrap(), out)
}

fn word(data: &Path) -> Said {
    ran(Command::new(TOD).arg("holders").arg(data))
}

fn heard(data: &Path, fns: &HostFns, proc: &Path) -> Said {
    let mut out = Vec::new();
    let status = tod::serve::holders::run(data, fns, proc, &mut out).unwrap();
    (status.into(), String::from_utf8(out).unwrap())
}

fn none() -> Said {
    (0, "tod holders: none\n".to_owned())
}

fn held(holders: &[(&Holder, &Path)], at: &Path) -> Said {
    let line = |(one, path): &(&Holder, &Path)| (one.0.id(), path.display().to_string());
    let lines: std::collections::BTreeMap<_, _> = holders.iter().map(line).collect();
    let text = |(id, path)| format!("pid={id} path={path}\n");
    let lines: String = lines.iter().map(text).collect();
    (1, format!("{lines}tod holders: held: {}\n", at.display()))
}

fn unseen(count: usize, at: &Path) -> Said {
    let line = held(&[], at).1;
    (1, format!("unseen: {count} lists did not read\n{line}"))
}

fn unread(path: &Path, why: &str) -> Said {
    let line = format!("tod holders: unread: {}: {why}\n", path.display());
    (3, line)
}

fn thread() {
    let (above, data) = root("holders-thread");
    let path = data.join("sub/c");
    let mut writer = holder("writes", &path);
    assert_eq!(word(&data), held(&[(&writer, &path)], &path));
    let length = || fs::metadata(&path).unwrap().len();
    let before = length();
    while length() == before {
        assert_eq!(writer.0.try_wait().unwrap(), None, "the writer lives");
    }
    drop(writer);
    assert_eq!(word(&data), none());
    clean(&above);
}

fn alone() {
    let (above, data) = root("holders-alone");
    let [file, inside] = ["a", "sub/c"].map(|name| data.join(name));
    let [outside, alike] = ["outside", "data-old/f"].map(|name| above.join(name));
    let (raw, spelled) = (OsStr::from_bytes(b"\xc3 \n~\\x0a"), r"\xc3 \x0a~\\x0a");
    let (raw, spelled) = (data.join(raw), data.join(spelled));
    fs::hard_link(&inside, &outside).unwrap();
    fs::write(&raw, "x").unwrap();
    for (role, path, at, named) in [
        ("reads", &file, &file, true),
        ("reads", &outside, &inside, true),
        ("reads", &raw, &spelled, true),
        ("locks", &data, &data, true),
        ("locks", &above, &above, true),
        ("maps", &file, &file, false),
        ("sends", &file, &file, false),
    ] {
        let one = holder(role, path);
        let listed = heard(&data, &system(), &table(&above, &[&one]));
        let (mut whole, mut answer) = (word(&data), held(&[(&one, at)], at));
        if !named {
            // The binary counts the lists of every process of the host, so the number varies.
            let rest = whole.1.strip_prefix("unseen: ").unwrap();
            let (count, rest) = rest.split_once(' ').unwrap();
            assert!(count.parse::<usize>().is_ok(), "{whole:?}");
            (whole.1, answer) = (format!("unseen: 0 {rest}"), unseen(0, at));
        }
        assert_eq!(listed, answer, "{role}, by a table of its own");
        assert_eq!(whole, answer, "{role}, by the binary");
    }
    let start = holder("locks", &above);
    let first = held(&[(&start, &above)], &above);
    assert_eq!(word(&above.join("unpublished")), first);
    drop(start);
    let before = tree(&above);
    for (role, path) in [("stands", &data), ("points", &file), ("reads", &alike)] {
        let _one = holder(role, path);
        assert_eq!(word(&data), none(), "{role}");
    }
    assert_eq!(tree(&above), before);
    fs::remove_file(&raw).unwrap();
    clean(&above);
}

fn two() {
    let (above, data) = root("holders-two");
    let (near, far) = (data.join("sub-d"), data.join("sub/c"));
    let _bystander = holder("points", &near);
    let _alike = holder("reads", &above.join("data-old/f"));
    let [one, other] = [&far, &near].map(|path| holder("reads", path));
    assert_eq!(word(&data), held(&[(&one, &far), (&other, &near)], &near));
    drop(other);
    assert_eq!(word(&data), held(&[(&one, &far)], &far));
    drop(one);
    assert_eq!(word(&data), none());
    let [one, other] = [&far, &near].map(|path| holder("hides", path));
    let proc = table(&above, &[&one, &other]);
    let listed = proc.join("1/task/1");
    for dir in ["fd", "fdinfo"] {
        fs::create_dir_all(listed.join(dir)).unwrap();
    }
    let (hidden, at) = (one.0.id(), near.metadata().unwrap());
    let hidden = PathBuf::from(format!("/proc/{hidden}/fd/0"));
    let (major, minor, number) = (libc::major(at.dev()), libc::minor(at.dev()), at.ino());
    let mounts = format!("9 1 {major}:{minor} / / rw - xfs x rw\n8 1 0:1 / /n rw - nfs x rw\n");
    fs::write(listed.join("mountinfo"), mounts).unwrap();
    // Two descriptors of one list count once. Each row but the first leads to a file that was met, and the search asks it
    // in no row: its inode number is another one, its filesystem is, or no line tells its filesystem.
    for (link, info, count) in [
        (&hidden, "mnt_id:\t9\n".to_owned(), 3),
        (&near, "mnt_id:\t9\nino:\t1\n".to_owned(), 2),
        (&near, format!("mnt_id:\t8\nino:\t{number}\n"), 2),
        (&near, format!("mnt_id:\t7\nino:\t{number}\n"), 3),
        (&near, String::new(), 3),
    ] {
        for open in ["3", "4"] {
            let _ = fs::remove_file(listed.join("fd").join(open));
            symlink(link, listed.join("fd").join(open)).unwrap();
            fs::write(listed.join("fdinfo").join(open), &info).unwrap();
        }
        let told = heard(&data, &system(), &proc);
        assert_eq!(told, unseen(count, &near), "{info:?}");
    }
    let lock = holder("locks", &data);
    let (proc, whole) = (table(&above, &[&lock]), unseen(1, &data));
    // Each list fails behind the entries that it gave.
    let (mut last, named) = (None, held(&[(&lock, &data)], &data));
    let cut = &mut |(call, args): Call| {
        let end = call == SYS_getdents64 && last.take() == Some(args[0]);
        last = (call == SYS_getdents64 && !end).then_some(args[0]);
        i32::from(end) * libc::EIO
    };
    let told = watched(&data, &system(), &proc, cut);
    assert_eq!(told, named, "lists cut short");
    fs::remove_file(proc.join("self")).unwrap();
    assert_eq!(heard(&data, &system(), &proc), whole, "no table");
    fs::create_dir(proc.join("self")).unwrap();
    fs::write(proc.join("self/status"), "NStgid:\t7\t1\n").unwrap();
    assert_eq!(heard(&data, &system(), &proc), whole, "another's");
    fs::write(proc.join("self/status"), b"Name:\t\xff\nNStgid:\t7\n").unwrap();
    assert_eq!(heard(&data, &system(), &proc), named, "no UTF-8");
    clean(&above);
}

/// The kernel refuses an open of the leased file at `path` that does not wait.
fn meets(path: &Path) {
    let mut options = File::options();
    options.read(true).custom_flags(libc::O_NONBLOCK);
    let refused = options.open(path).unwrap_err();
    assert_eq!(refused.kind(), ErrorKind::WouldBlock);
}

/// `set` makes the call `F_SETLEASE` or `F_SETSIG`, which is 10.
fn set(file: &File, call: i32, value: i32) {
    // SAFETY: Each of the two takes one integer, and `file` keeps the descriptor open.
    assert_eq!(unsafe { libc::fcntl(file.as_raw_fd(), call, value) }, 0);
}

fn behind() {
    let (above, data) = root("holders-behind");
    let [file, last] = ["a", "sub/c"].map(|name| data.join(name));
    let mut fns = [system(); 4];
    fns[0].lease = |file| {
        if let Some(path) = at(file, "sub-d") {
            meets(&path.with_file_name("a"));
        }
        (system().lease)(file)
    };
    // The open comes behind the first reading back of its file.
    fns[1].leased = |lease| {
        let stands = (system().leased)(lease);
        at(lease, "a").inspect(|path| meets(path));
        stands
    };
    // The lease ends behind its first reading back, and a writer comes, writes and closes ahead of the second ask.
    fns[2].leased = |lease| {
        let stands = (system().leased)(lease);
        if let Some(path) = at(lease, "a") {
            set(lease, libc::F_SETLEASE, libc::F_UNLCK);
            fs::write(path, "y")?;
        }
        stands
    };
    let proc = table(&above, &[]);
    for fns in &fns[..3] {
        assert_eq!(heard(&data, fns, &proc), unseen(0, &file));
    }
    // The first grants miss the reader of the last file, and the second ask meets it.
    fns[3].lease = |file| {
        let missed = File::open(path_of(file))?;
        set(&missed, 10, libc::SIGURG);
        Ok(missed)
    };
    fns[3].leased = |_| Ok(true);
    let _reader = File::open(&last).unwrap();
    assert_eq!(heard(&data, &fns[3], &proc), unseen(0, &last));
    clean(&above);
}

/// `run` takes one lease for each file at every depth, then reads each back twice while it holds both locks. The last one is
/// lost at the first or at the second of these, or none is.
fn each() {
    static ASKED: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());
    static LOST: AtomicUsize = AtomicUsize::new(0);
    let (above, data) = root("holders-each");
    fs::create_dir(data.join("sub/two")).unwrap();
    fs::write(data.join("sub/two/f"), "x").unwrap();
    let mut fns = system();
    fns.lease = |file| {
        ASKED.lock().unwrap().push(ours(&path_of(file)));
        (system().lease)(file)
    };
    fns.leased = |lease| {
        let path = ours(&path_of(lease));
        let dirs = path.ancestors().skip_while(|dir| !dir.ends_with("data"));
        assert!(dirs.take(2).all(|dir| stores::lock(dir).is_err()));
        let mut asked = ASKED.lock().unwrap();
        asked.push(path);
        Ok(asked.len() != LOST.load(SeqCst))
    };
    let whole = ["a", "sub-d", "sub/c", "sub/two/f"].map(|name| data.join(name));
    let (proc, lost) = (table(&above, &[]), unseen(0, &whole[3]));
    for (at, calls, answer) in [(8, 8, &lost), (12, 12, &lost), (0, 12, &none())] {
        LOST.store(at, SeqCst);
        assert_eq!(&heard(&data, &fns, &proc), answer, "{at}");
        let asked = std::mem::take(&mut *ASKED.lock().unwrap());
        let order = whole.iter().cycle().take(calls);
        assert!(asked.iter().eq(order), "{asked:?}");
    }
    clean(&above);
}

/// `tod holders` ends at status 3 for a socket, a mount of the root's device, a failed second listing or failed output.
fn unfinished() {
    let (above, data) = root("holders-unfinished");
    let [sub, odd] = ["sub", "odd"].map(|name| data.join(name));
    let (dir, mut fns) = (File::open(&data).unwrap(), system());
    std::os::unix::net::UnixListener::bind(path_of(&dir).join("odd")).unwrap();
    assert_eq!(word(&data), unread(&odd, KIND));
    fs::remove_file(&odd).unwrap();
    let dev = dir.metadata().unwrap().dev();
    let (dev, minor) = (libc::major(dev), libc::minor(dev));
    let own = lay(&data, &format!("{dev}:{minor}"), "/sub");
    assert_eq!(heard(&data, &fns, &own), unread(&sub, MOUNT));
    fns.leased = |lease| {
        let sub = ours(&path_of(lease)).with_file_name("sub");
        let _ = fs::set_permissions(sub, fs::Permissions::from_mode(0o0));
        Ok(true)
    };
    let answer = heard(&data, &fns, Path::new("/proc"));
    fs::set_permissions(&sub, fs::Permissions::from_mode(0o700)).unwrap();
    assert_eq!(answer, unread(&sub, "Permission denied (os error 13)"));
    let failed = b"tod holders: standard output failed\n";
    for out in [File::create("/dev/full"), File::open("/dev/null")] {
        let mut word = Command::new(TOD);
        let said = word.arg("holders").arg(&data).stdout(out.unwrap()).output();
        let said = said.map(|said| (said.status.code(), said.stderr));
        assert_eq!(said.unwrap(), (Some(3), failed.to_vec()));
    }
    clean(&above);
}

fn unjudged() {
    let (above, data) = root("holders-unjudged");
    let [file, sub, last, odd] = ["a", "sub", "sub/c", "odd"].map(|name| data.join(name));
    let other = PathBuf::from(format!("/proc/{}/task", std::process::id()));
    assert_eq!(word(&other), unread(&other, OFF));

    let pipe = |path: &Path| {
        let name = CString::new(path.as_os_str().as_bytes()).unwrap();
        // SAFETY: `name` ends in a zero byte and outlives the call.
        assert_eq!(unsafe { libc::mkfifo(name.as_ptr(), 0o600) }, 0);
    };
    let link = |path: &Path| symlink("a", path).unwrap();
    for lay in [&pipe as &dyn Fn(&Path), &link] {
        lay(&odd);
        assert_eq!(word(&data), unread(&odd, KIND));
        fs::remove_file(&odd).unwrap();
    }
    let named = above.join("named");
    symlink("data", &named).unwrap();
    for spelled in [&named, &named.join("")] {
        assert_eq!(word(spelled), unread(&named, KIND));
    }
    let mode =
        |path: &Path, mode| fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
    for path in [&last, &sub] {
        mode(path, 0);
        assert_eq!(word(&data), unread(path, "Permission denied (os error 13)"));
        mode(path, 0o700);
    }

    let limited = |limit: &str| {
        let closed = "exec 3<&- 4<&- 5<&- 6<&- 7<&- 8<&- 9<&-";
        let line = format!("{closed}; {limit}; exec \"$0\" holders \"$1\"");
        ran(Command::new("/bin/sh").args(["-c", &line, TOD]).arg(&data))
    };
    assert_eq!(limited("ulimit -n 8"), unread(&last, FULL));
    // The runtime opens a closed standard input as `/dev/null`, so the three descriptors are in use.
    assert_eq!(limited("exec <&-; ulimit -n 3"), unread(&data, FULL));
    assert_eq!(limited("ulimit -S -n 5"), none());

    let mounted = |below: &str| heard(&data, &system(), &lay(&data, "8:1", below));
    assert_eq!(mounted(""), unread(&data, MOUNT));
    assert_eq!(mounted(r"/m\0401"), unread(&data.join("m 1"), MOUNT));
    let cut = "-old rw - xfs x rw\n9 1 8:1 / /srv\n9 1 8:1 / /srv";
    for below in [r"\04", cut, "-old rw - xfs x \n9 1 8:1 / /srv"] {
        assert_eq!(mounted(below), unread(&data, MOUNT), "{below:?}");
    }
    assert_eq!(mounted("-old"), none());
    let (own, line) = (above.join("own"), "9 1 8:1 / /srv rw - xfs x r");
    fs::write(own.join("self/mountinfo"), line).unwrap();
    let endless = heard(&data, &system(), &own);
    assert_eq!(endless, unread(&data, MOUNT), "a line with no end");
    apart("crosses", &data);
    let bare = above.join("bare");
    let switch = own.join("sys/fs/leases-enable");
    fs::create_dir(&bare).unwrap();
    fs::write(&switch, "0\n").unwrap();
    let refused = unread(&switch, "the kernel grants no lease");
    assert_eq!(heard(&bare, &system(), &own), refused);

    let mut fns = [system(); 8];
    fns[0].lease = |_| Err(io::Error::from_raw_os_error(libc::EMFILE));
    fns[1].leased = |_| Err(ErrorKind::Unsupported.into());
    fns[2].lease = |file| {
        let other = ours(&path_of(file)).with_file_name("sub/c");
        (system().lease)(&pinned(None, &other)?)
    };
    fns[3].file_system = |_| Some("tmpfs".to_owned());
    fns[4].lease = |_| Err(ErrorKind::PermissionDenied.into());
    fns[5].tick = || Ok((0, 0));
    fns[5].pause = |_| ();
    fns[6].tick = || Ok((i32::MAX.into(), 0));
    fns[7].file_system = |_| Some("xfs".to_owned());
    let odd = heard(&other, &fns[7], Path::new("/proc"));
    assert_eq!(odd, unread(&other, OFF));
    for (fns, (path, why)) in fns.iter().zip([
        (&file, FULL),
        (&file, "unsupported"),
        (&file, OTHER),
        (&data, OFF),
        (&file, "permission denied"),
        (&data, YOUNG),
        (&data, LATE),
    ]) {
        assert_eq!(heard(&data, fns, Path::new("/proc")), unread(path, why));
    }
    clean(&above);
}

/// A name comes and goes once beside `path`, and the directory's time of modification is set back.
fn once(path: &Path) -> io::Result<()> {
    let came = path.with_file_name("came");
    let dir = File::open(path.parent().unwrap())?;
    let was = dir.metadata()?.modified()?;
    fs::write(&came, "x").and_then(|()| fs::remove_file(&came))?;
    dir.set_modified(was)
}

/// The argument's own name leads to another directory.
fn elsewhere() -> io::Result<()> {
    let alias = CASE.lock().unwrap().join("alias");
    fs::remove_file(&alias).and_then(|()| symlink("data-old", alias))
}

/// Each hook of `fns` changes the tree or a name of it behind the two locks of `run`.
fn moved() {
    let (above, data) = root("holders-moved");
    let [file, sub] = ["a", "sub"].map(|name| data.join(name));
    let alias = above.join("alias");
    let mut fns = [system(); 10];
    // A name comes and goes inside the kernel's tick at the first look, and once more behind the listing.
    fns[0].file_system = |root| {
        once(&ours(root).join("a")).ok()?;
        (system().file_system)(root)
    };
    fns[0].lease = |file| {
        if let Some(path) = at(file, "a") {
            let at = fs::metadata(path.parent().unwrap())?;
            assert!((at.ctime(), at.ctime_nsec()) < (system().tick)()?);
            once(&path)?;
        }
        (system().lease)(file)
    };
    // Another file takes the listed name, and a reader has the listed one open.
    fns[1].lease = |file| {
        let path = &ours(&path_of(file));
        let (next, _reader) = (path.with_file_name("next"), File::open(path)?);
        fs::write(&next, "x")?;
        fs::rename(&next, path)?;
        (system().lease)(file)
    };
    fns[2].leased = |lease| {
        let path = ours(&path_of(lease));
        let data = path.ancestors().find(|dir| dir.ends_with("data"));
        lay(data.unwrap(), "8:1", "/sub");
        Ok(true)
    };
    fns[3].file_system = |root| {
        elsewhere().ok()?;
        (system().file_system)(root)
    };
    // The locked data directory stands below a directory whose lock is free.
    fns[4].file_system = |root| {
        let data = ours(root);
        let (above, old) = (data.parent()?, data.parent()?.with_extension("old"));
        fs::rename(above, &old).ok()?;
        fs::create_dir(above).ok()?;
        fs::rename(old.join("data"), &data).ok()?;
        (system().file_system)(&data)
    };
    fns[5].file_system = fns[3].file_system;
    // The lease of a file is broken, and its name leads to another listed file.
    fns[6].leased = |lease| {
        let path = ours(&path_of(lease));
        fs::rename(path.with_file_name("sub-d"), path)?;
        Ok(false)
    };
    fns[9].file_system = |root| {
        let root = &ours(root);
        fs::rename(root, root.with_file_name("moved")).ok()?;
        fs::create_dir(root).ok()?;
        (system().file_system)(root)
    };
    // A lease is refused in the tree that the argument led to, and the argument leads elsewhere by then.
    fns[7].lease = |file| {
        let _reader = File::open(ours(&path_of(file)))?;
        elsewhere()?;
        (system().lease)(file)
    };
    // A lease is refused, and the look for its name fails.
    fns[8].lease = |file| {
        let path = ours(&path_of(file));
        let _reader = File::open(&path)?;
        fs::remove_file(path)?;
        (system().lease)(file)
    };
    let own = lay(&data, "8:1", "-old");
    for (fns, (root, path, why)) in fns.iter().zip([
        (&data, &data, CHANGED),
        (&data, &file, OTHER),
        (&data, &sub, MOUNT),
        (&alias.join("data"), &data, CHANGED),
        (&data, &data, CHANGED),
        (&alias.join("data/sub/.."), &data, CHANGED),
        (&data, &file, OTHER),
        (&alias.join("data"), &data, CHANGED),
        (&data, &file, "No such file or directory (os error 2)"),
        (&data, &data, CHANGED),
    ]) {
        let _ = fs::remove_file(&alias);
        symlink(".", &alias).unwrap();
        let proc = [Path::new("/proc"), &own][usize::from(why == MOUNT)];
        assert_eq!(heard(root, fns, proc), unread(path, why), "{root:?}");
    }
    clean(&above.with_extension("old"));
    clean(&above);
}

/// `far` gives the name `near` to a file outside the root.
fn far(near: &Path) -> io::Result<()> {
    fs::remove_file(near)?;
    fs::hard_link(near.with_file_name("../data-old/f"), near)
}

/// A listed name leads to a file outside the root ahead of its lease. `run` answers `unread` and opens nothing there.
fn led() {
    let (above, data) = root("holders-led");
    apart("views", &above);
    apart("looks", &above);
    fs::hard_link(above.join("data-old/f"), above.join("data-old/c")).unwrap();
    let mut fns = [system(); 3];
    // The name of `file` itself leads elsewhere behind the last look at it.
    fns[0].lease = |file| {
        at(file, "sub-d").map_or(Ok(()), |near| far(&near))?;
        (system().lease)(file)
    };
    fns[1].lease = |file| {
        let next = at(file, "a").map(|path| path.with_file_name("sub-d"));
        next.map_or(Ok(()), |near| far(&near))?;
        (system().lease)(file)
    };
    fns[2].lease = |file| {
        if let Some(path) = at(file, "a") {
            let sub = path.with_file_name("sub");
            fs::rename(&sub, sub.with_extension("was"))?;
            symlink("../data-old", sub)?;
        }
        (system().lease)(file)
    };
    let lease = (system().sole)(&above.join("data-old/f")).unwrap().unwrap();
    let [near, inner] = ["sub-d", "sub/c"].map(|name| data.join(name));
    let rows = [(&data, CHANGED), (&near, OTHER), (&inner, LINKED)];
    for (fns, (path, why)) in fns.iter().zip(rows) {
        let answer = heard(&data, fns, Path::new("/proc"));
        assert!((system().leased)(&lease).unwrap(), "{path:?}");
        assert_eq!(answer, unread(path, why));
        fs::remove_file(&near).unwrap();
        fs::write(&near, "x").unwrap();
    }
    clean(&above);
}

/// `run` answers `unread` where the read of an open directory fails, on a kernel without `openat2`, and where the last look
/// at the root fails.
fn listing() {
    static READ: AtomicUsize = AtomicUsize::new(0);
    let (above, data) = root("holders-listing");
    let (proc, mut fns) = (table(&above, &[]), system());
    for (call, error, why) in [
        (SYS_getdents64, libc::EIO, FAILED),
        (SYS_openat2, libc::ENOSYS, MISSING),
    ] {
        let fail = &mut |(now, _): Call| i32::from(now == call) * error;
        assert_eq!(watched(&data, &fns, &proc, fail), unread(&data, why));
    }
    fns.leased = |lease| {
        READ.fetch_add(1, SeqCst);
        (system().leased)(lease)
    };
    let fail = &mut |call: Call| {
        let looks = READ.load(SeqCst) > 0 && [SYS_openat2, SYS_statx].contains(&call.0);
        i32::from(looks && asked(call).as_os_str().as_bytes().ends_with(b"data")) * libc::EIO
    };
    assert_eq!(watched(&data, &fns, &proc, fail), unread(&data, FAILED));
    let dir = File::open(&data).unwrap();
    for out in [Path::new("../data-old"), &above] {
        let met = pinned(Some(&dir), out).unwrap_err();
        assert_eq!(met.kind(), ErrorKind::CrossesDevices, "{out:?}");
    }
    clean(&above);
}

/// Another directory, whose lock is held, takes the name of the directory above ahead of the open of that name. The answer
/// names its holder, and not a process that has the first one open.
fn swapped() {
    let ((next, other), (above, data)) = (root("holders-next"), root("holders-swapped"));
    let stray = std::panic::catch_unwind(|| ours(&other));
    assert!(stray.is_err(), "a hook changes its own case alone");
    let (locks, _reads) = (holder("locks", &next), holder("reads", &above));
    let old = above.with_extension("old");
    let swap = &mut |call: Call| {
        let opens = [SYS_openat, SYS_openat2].contains(&call.0);
        if opens && asked(call) == above && !old.exists() {
            fs::rename(&above, &old).unwrap();
            fs::rename(&next, &above).unwrap();
        }
        0
    };
    let said = watched(&data, &system(), Path::new("/proc"), swap);
    assert_eq!(said, held(&[(&locks, &above)], &above));
    clean(&old);
    clean(&above);
}

/// A directory whose last change is the time of the tick is not listed ahead of a pause and a later tick.
fn waits() {
    static TICKS: AtomicUsize = AtomicUsize::new(0);
    let (above, data) = root("holders-waits");
    let mut fns = system();
    fns.tick = || {
        let at = fs::metadata(CASE.lock().unwrap().join("data"))?;
        let ticks = [(at.ctime(), at.ctime_nsec()), (i64::from(i32::MAX) - 1, 0)];
        Ok(ticks[TICKS.fetch_add(1, SeqCst).min(1)])
    };
    fns.pause = |_| symlink("a", CASE.lock().unwrap().join("data/odd")).unwrap();
    let answer = heard(&data, &fns, Path::new("/proc"));
    assert_eq!(answer, unread(&data.join("odd"), KIND));
    fs::remove_file(data.join("odd")).unwrap();
    assert_eq!(heard(&data, &fns, Path::new("/proc")), none());
    clean(&above);
}

/// `Call` holds the number of a system call and its arguments.
type Call = (c_long, [u64; 6]);

/// `asked` reads the path of a call of `openat`, `openat2` or `statx` that `watched` holds.
fn asked(call: Call) -> PathBuf {
    // SAFETY: The second argument points to a string of this process that ends in a zero byte. The thread that gave it waits
    // in its call, so the string stays.
    let path = unsafe { CStr::from_ptr(call.1[1] as *const libc::c_char) };
    OsStr::from_bytes(path.to_bytes()).into()
}

/// `watched` runs the word on a thread of its own. Each call that `listener` names waits there for `answer`. At 0 the call
/// runs on, and else it fails with that error.
fn watched(data: &Path, fns: &HostFns, proc: &Path, answer: &mut dyn FnMut(Call) -> i32) -> Said {
    let (give, take) = std::sync::mpsc::channel();
    std::thread::scope(|scope| {
        let word = scope.spawn(move || give.send(listener()).map(|()| heard(data, fns, proc)));
        let listener: OwnedFd = take.recv().unwrap();
        let fd = listener.as_raw_fd();
        loop {
            // SAFETY: Each field of the three records is an integer, so all bits zero is a valid value.
            let (mut wait, mut call, mut told): (pollfd, seccomp_notif, seccomp_notif_resp) =
                unsafe { std::mem::zeroed() };
            (wait.fd, wait.events) = (fd, libc::POLLIN);
            // SAFETY: `wait` is an initialized record that outlives the call.
            assert_eq!(unsafe { libc::poll(&raw mut wait, 1, -1) }, 1);
            if wait.revents & libc::POLLIN == 0 {
                return word.join().unwrap().unwrap();
            }
            // SAFETY: `call` is a zeroed record that outlives the call.
            assert_eq!(unsafe { libc::ioctl(fd, NOTIF_RECV, &raw mut call) }, 0);
            (told.id, told.error) = (call.id, -answer((call.data.nr.into(), call.data.args)));
            told.flags = u32::from(told.error == 0) * CONTINUE as u32;
            // SAFETY: `told` is an initialized record that outlives the call.
            assert_eq!(unsafe { libc::ioctl(fd, NOTIF_SEND, &raw const told) }, 0);
        }
    })
}

/// `listener` installs the filter of `watched` on this thread and returns the descriptor that gives its calls.
fn listener() -> OwnedFd {
    let (load, jump) = (BPF_LD | BPF_ABS, BPF_JMP | BPF_JEQ);
    let filter = [
        (load, 0, 0),
        (jump, 4, SYS_getdents64),
        (jump, 3, SYS_openat),
        (jump, 2, SYS_openat2),
        (jump, 1, SYS_statx),
        (BPF_RET, 0, libc::SECCOMP_RET_ALLOW as c_long),
        (BPF_RET, 0, libc::SECCOMP_RET_USER_NOTIF as c_long),
    ];
    let filter = filter.map(|(code, jt, k): (u32, u8, c_long)| {
        let (code, jf, k) = (code as u16, 0, k as u32);
        libc::sock_filter { code, jt, jf, k }
    });
    let (len, filter) = (7, filter.as_ptr().cast_mut());
    let program = libc::sock_fprog { len, filter };
    let (on, off): (c_ulong, c_ulong) = (1, 0);
    // SAFETY: `program` names seven initialized steps, and both outlive the calls. The last call returns a new descriptor,
    // and the returned value is its only owner.
    unsafe {
        assert_eq!(libc::prctl(libc::PR_SET_NO_NEW_PRIVS, on, off, off, off), 0);
        let fd = libc::syscall(libc::SYS_seccomp, FILTER, NEW_LISTENER, &raw const program);
        assert!(fd >= 0, "the host installs a filter");
        OwnedFd::from_raw_fd(fd as i32)
    }
}
