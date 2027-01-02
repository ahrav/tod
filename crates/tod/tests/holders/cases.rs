use std::ffi::{CString, OsStr};
use std::fs::{self, File};
use std::io::{BufRead, BufReader, ErrorKind, Write};
use std::os::fd::{AsRawFd, OwnedFd};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt, symlink};
use std::os::unix::net::UnixStream;
use std::os::unix::process::{CommandExt, parent_id};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Mutex;
use std::time::Duration;

use tod::serve::host::HostFns;
use tod::stores::{self, Scratch};

const ROLE: &str = "TOD_HOLDERS_ROLE";
const TOD: &str = env!("CARGO_BIN_EXE_tod");

const MOUNT: &str = "a mount stands there";
const KIND: &str = "it is neither a file nor a directory";
const OTHER: &str = "the open met another file than the listing";
const OFF: &str = "it stands on no local XFS filesystem";
const YOUNG: &str = "it changes all the time, or its time of change is ahead of the clock";

const CASES: [(&str, fn()); 10] = [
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
            bind(&sub, &sub);
            print!("{}", heard(path, &HostFns::system(), &proc).1);
            assert!(crossed(path.parent().unwrap()));
            // The directory above stands again at the root.
            bind(path.parent().unwrap(), path);
            print!("{}", word(path).1);
        }
        // The argument moves from one view of `path` to another, which has a mount below the root.
        "views" => {
            let [one, two, alias] = ["one", "two", "alias"].map(|name| path.join(name));
            bind(path, &one);
            bind(path, &two);
            bind(&path.join("data-old"), &two.join("data/sub"));
            symlink("one", &alias).unwrap();
            let mut fns = HostFns::system();
            fns.file_system = |root| {
                let alias = fs::canonicalize(root)
                    .ok()?
                    .parent()?
                    .with_file_name("alias");
                fs::remove_file(&alias).ok()?;
                symlink("two", alias).ok()?;
                (HostFns::system().file_system)(root)
            };
            print!("{}", heard(&alias.join("data"), &fns, Path::new("/proc")).1);
        }
        other => panic!("no role is named {other}"),
    }
}

fn bind(from: &Path, to: &Path) {
    let _ = fs::create_dir(to);
    let bound = ran(Command::new("mount").arg("--bind").args([from, to]));
    assert_eq!(bound.0, 0);
}

/// `apart` plays `role` in a mount namespace of its own and returns what it printed.
fn apart(role: &str, path: &Path) -> String {
    let (mut own, test) = (Command::new("unshare"), std::env::current_exe());
    ran(own.arg("-rm").arg(test.unwrap()).arg(path).env(ROLE, role)).1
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
    (above, data)
}

/// `ours` resolves a path that `run` gave a hook. It fails on a path outside the data directory of a case of this
/// process.
fn ours(path: &Path) -> PathBuf {
    let found = fs::read_link(path).or_else(|_| fs::canonicalize(path));
    let (path, own) = (found.unwrap(), format!("-{}-", std::process::id()));
    let base = fs::canonicalize(env!("CARGO_TARGET_TMPDIR")).unwrap();
    let below = path.strip_prefix(base).unwrap().to_str().unwrap();
    let (case, below) = below.split_once('/').unwrap();
    assert!(case.contains(&own), "{path:?}");
    assert_eq!(below.split('/').next(), Some("data"), "{path:?}");
    path
}

/// `crossed` returns true where the mount table of this process names a path below `above`.
fn crossed(above: &Path) -> bool {
    let (table, at) = (fs::read("/proc/self/mountinfo").unwrap(), above.as_os_str());
    table.windows(at.len()).any(|part| part == at.as_bytes())
}

fn clean(above: &Path) {
    assert!(!crossed(above), "a mount stands in {above:?}");
    fs::remove_dir_all(above).unwrap();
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
        let listed = heard(&data, &HostFns::system(), &table(&above, &[&one]));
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
    let listed = proc.join("1/task/1/fd");
    fs::create_dir_all(&listed).unwrap();
    for open in ["3", "4"] {
        symlink(format!("/proc/{}/fd/0", one.0.id()), listed.join(open)).unwrap();
    }
    // The inode number of this entry's `fdinfo` is no listed one, so the file behind it is not asked.
    symlink(&near, listed.join("5")).unwrap();
    fs::create_dir(proc.join("1/task/1/fdinfo")).unwrap();
    fs::write(proc.join("1/task/1/fdinfo/5"), "flags:\t0\nino:\t1\n").unwrap();
    assert_eq!(heard(&data, &HostFns::system(), &proc), unseen(3, &near));
    let lock = holder("locks", &data);
    let (proc, whole) = (table(&above, &[&lock]), unseen(1, &data));
    fs::remove_file(proc.join("self")).unwrap();
    assert_eq!(heard(&data, &HostFns::system(), &proc), whole, "no table");
    fs::create_dir(proc.join("self")).unwrap();
    fs::write(proc.join("self/status"), "NStgid:\t7\t1\n").unwrap();
    assert_eq!(heard(&data, &HostFns::system(), &proc), whole, "another's");
    clean(&above);
}

/// The kernel refuses an open of the leased file at `path` that does not wait.
fn meets(path: &Path) {
    let mut options = File::options();
    options.read(true).custom_flags(libc::O_NONBLOCK);
    let refused = options.open(path).unwrap_err();
    assert_eq!(refused.kind(), ErrorKind::WouldBlock);
}

fn behind() {
    let (above, data) = root("holders-behind");
    let mut fns = [HostFns::system(); 3];
    fns[0].sole = |path| {
        if path.ends_with("sub-d") {
            meets(&path.with_file_name("a"));
        }
        (HostFns::system().sole)(path)
    };
    // The open comes behind the first reading back of its file.
    fns[1].leased = |lease| {
        let (stands, path) = ((HostFns::system().leased)(lease), stores::path_of(lease));
        if fs::read_link(&path)?.ends_with("a") {
            meets(&path);
        }
        stands
    };
    let proc = table(&above, &[]);
    for fns in &fns[..2] {
        assert_eq!(heard(&data, fns, &proc), unseen(0, &data.join("a")));
    }
    // The first grants miss the reader, and the second ask meets it.
    fns[2].sole = |path| File::open(path).map(Some);
    fns[2].leased = |_| Ok(true);
    let _reader = File::open(data.join("a")).unwrap();
    assert_eq!(heard(&data, &fns[2], &proc), unseen(0, &data.join("a")));
    clean(&above);
}

/// `run` reads back the lease of each file at every depth while it holds both locks.
fn each() {
    static READ: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());
    let (above, data) = root("holders-each");
    fs::create_dir(data.join("sub/two")).unwrap();
    fs::write(data.join("sub/two/f"), "x").unwrap();
    let mut fns = HostFns::system();
    fns.leased = |lease| {
        let path = fs::read_link(stores::path_of(lease))?;
        let dirs = path.ancestors().skip_while(|dir| !dir.ends_with("data"));
        assert!(dirs.take(2).all(|dir| stores::lock(dir).is_err()));
        READ.lock().unwrap().push(path.clone());
        Ok(!path.ends_with("two/f"))
    };
    let answer = heard(&data, &fns, &table(&above, &[]));
    let whole = ["a", "sub-d", "sub/c", "sub/two/f"].map(|name| data.join(name));
    assert_eq!(*READ.lock().unwrap(), whole);
    assert_eq!(answer, unseen(0, &whole[3]));
    clean(&above);
}

/// `tod holders` ends at status 3 for a socket, a mount of the root's device, a failed second listing or failed output.
fn unfinished() {
    let (above, data) = root("holders-unfinished");
    let [sub, odd] = ["sub", "odd"].map(|name| data.join(name));
    let (dir, mut fns) = (File::open(&data).unwrap(), HostFns::system());
    std::os::unix::net::UnixListener::bind(stores::path_of(&dir).join("odd")).unwrap();
    assert_eq!(word(&data), unread(&odd, KIND));
    fs::remove_file(&odd).unwrap();
    let dev = dir.metadata().unwrap().dev();
    let (dev, minor) = (libc::major(dev), libc::minor(dev));
    let own = lay(&data, &format!("{dev}:{minor}"), "/sub");
    assert_eq!(heard(&data, &fns, &own), unread(&sub, MOUNT));
    fns.leased = |lease| {
        let sub = ours(&stores::path_of(lease)).with_file_name("sub");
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
    let mode = |mode| fs::set_permissions(&sub, fs::Permissions::from_mode(mode)).unwrap();
    mode(0);
    assert_eq!(word(&data), unread(&sub, "Permission denied (os error 13)"));
    mode(0o700);

    let limited = |limit: &str| {
        let closed = "exec 3<&- 4<&- 5<&- 6<&- 7<&- 8<&- 9<&-";
        let line = format!("{closed}; ulimit {limit}; exec \"$0\" holders \"$1\"");
        ran(Command::new("/bin/sh").args(["-c", &line, TOD]).arg(&data))
    };
    assert_eq!(limited("-n 9"), unread(&last, "it took no lease"));
    assert_eq!(limited("-S -n 5"), none());

    let system = HostFns::system();
    let mounted = |below: &str| heard(&data, &system, &lay(&data, "8:1", below));
    assert_eq!(mounted(""), unread(&data, MOUNT));
    assert_eq!(mounted(r"/m\0401"), unread(&data.join("m 1"), MOUNT));
    assert_eq!(mounted(r"\04"), unread(&data, MOUNT), "a torn line");
    let cut = "-old rw - xfs x rw\n9 1 8:1 / /srv\n9 1 8:1 / /srv";
    assert_eq!(mounted(cut), unread(&data, MOUNT), "a line cut short");
    assert_eq!(mounted("-old"), none());
    let crossed = unread(&sub, "Invalid cross-device link (os error 18)");
    let both = crossed.1 + &unread(&data, MOUNT).1;
    assert_eq!(apart("crosses", &data), both, "no table names the first");
    let (bare, own) = (above.join("bare"), above.join("own"));
    let switch = own.join("sys/fs/leases-enable");
    fs::create_dir(&bare).unwrap();
    fs::write(&switch, "0\n").unwrap();
    let refused = unread(&switch, "the kernel grants no lease");
    assert_eq!(heard(&bare, &system, &own), refused);

    let mut fns = [system; 7];
    fns[0].sole = |_| Ok(None);
    fns[1].leased = |_| Err(ErrorKind::Unsupported.into());
    fns[2].sole = |path| (HostFns::system().sole)(&path.with_file_name("sub/c"));
    fns[3].file_system = |_| Some("tmpfs".to_owned());
    fns[4].sole = |_| Err(ErrorKind::PermissionDenied.into());
    fns[5].tick = || Ok((0, 0));
    fns[5].pause = |_| ();
    fns[6].file_system = |_| Some("xfs".to_owned());
    let odd = heard(&other, &fns[6], Path::new("/proc"));
    assert_eq!(odd, unread(&other, OFF));
    for (fns, (path, why)) in fns.iter().zip([
        (&file, "it took no lease"),
        (&file, "unsupported"),
        (&file, OTHER),
        (&data, OFF),
        (&file, "permission denied"),
        (&data, YOUNG),
    ]) {
        assert_eq!(heard(&data, fns, Path::new("/proc")), unread(path, why));
    }
    clean(&above);
}

/// A name comes and goes once beside `path`, and the directory's time of modification is set back.
fn once(path: &Path) -> std::io::Result<()> {
    let (dir, came) = (
        File::open(path.parent().unwrap())?,
        path.with_file_name("came"),
    );
    let was = dir.metadata()?.modified()?;
    fs::write(&came, "x").and_then(|()| fs::remove_file(&came))?;
    dir.set_modified(was)
}

/// Each hook of `fns` changes the tree or a name of it behind the two locks of `run`.
fn moved() {
    let (above, data) = root("holders-moved");
    let [file, sub] = ["a", "sub"].map(|name| data.join(name));
    let alias = above.join("alias");
    let mut fns = [HostFns::system(); 8];
    // A name comes and goes inside the kernel's tick at the first look, and once more behind the listing.
    fns[0].file_system = |root| {
        once(&ours(root).join("a")).ok()?;
        (HostFns::system().file_system)(root)
    };
    fns[0].sole = |path| {
        if path.ends_with("a") {
            let at = fs::metadata(path.parent().unwrap())?;
            assert!((at.ctime(), at.ctime_nsec()) < (HostFns::system().tick)()?);
            once(&ours(path))?;
        }
        (HostFns::system().sole)(path)
    };
    // Another file, which a reader has open, takes the listed name.
    fns[1].sole = |path| {
        let path = &ours(path);
        let next = path.with_file_name("next");
        fs::write(&next, "x")?;
        let _reader = File::open(&next)?;
        fs::rename(&next, path)?;
        (HostFns::system().sole)(path)
    };
    fns[2].leased = |lease| {
        let path = ours(&stores::path_of(lease));
        let data = path.ancestors().find(|dir| dir.ends_with("data"));
        lay(data.unwrap(), "8:1", "/sub");
        Ok(true)
    };
    // The argument's own name leads to another directory.
    fns[3].file_system = |root| {
        let alias = ours(root).with_file_name("alias");
        fs::remove_file(&alias).ok()?;
        symlink("data-old", alias).ok()?;
        (HostFns::system().file_system)(root)
    };
    // The locked data directory stands below a directory whose lock is free.
    fns[4].file_system = |root| {
        let data = ours(root);
        let (above, old) = (data.parent()?, data.parent()?.with_extension("old"));
        fs::rename(above, &old).ok()?;
        fs::create_dir(above).ok()?;
        fs::rename(old.join("data"), &data).ok()?;
        (HostFns::system().file_system)(&data)
    };
    fns[5].file_system = fns[3].file_system;
    // The lease of a file is broken, and its name leads to another listed file.
    fns[6].leased = |lease| {
        let path = ours(&stores::path_of(lease));
        fs::rename(path.with_file_name("sub-d"), path)?;
        Ok(false)
    };
    fns[7].file_system = |root| {
        let root = &ours(root);
        fs::rename(root, root.with_file_name("moved")).ok()?;
        fs::create_dir(root).ok()?;
        (HostFns::system().file_system)(root)
    };
    let (own, changed) = (lay(&data, "8:1", "-old"), "an entry changed under the word");
    for (fns, (root, path, why)) in fns.iter().zip([
        (&data, &data, changed),
        (&data, &file, OTHER),
        (&data, &sub, MOUNT),
        (&alias.join("data"), &data, changed),
        (&data, &data, changed),
        (&alias.join("data/sub/.."), &data, changed),
        (&data, &file, OTHER),
        (&data, &data, changed),
    ]) {
        let _ = fs::remove_file(&alias);
        symlink(".", &alias).unwrap();
        let proc = [Path::new("/proc"), &own][usize::from(why == MOUNT)];
        assert_eq!(heard(root, fns, proc), unread(path, why));
    }
    clean(&above.with_extension("old"));
    clean(&above);
}

/// A listed name leads to a file outside the root ahead of its lease. `run` answers `unread` and opens nothing there.
fn led() {
    let (above, data) = root("holders-led");
    let changed = unread(&above.join("one/data"), "an entry changed under the word");
    assert_eq!(apart("views", &above), changed.1);
    let far = above.join("data-old/f");
    fs::hard_link(&far, above.join("data-old/c")).unwrap();
    let mut fns = [HostFns::system(); 2];
    fns[0].sole = |path| {
        if path.ends_with("a") {
            let (near, far) = (ours(path).with_file_name("sub-d"), "../data-old/f");
            fs::remove_file(&near)?;
            fs::hard_link(near.with_file_name(far), near)?;
        }
        (HostFns::system().sole)(path)
    };
    fns[1].sole = |path| {
        if path.ends_with("a") {
            let sub = ours(path).with_file_name("sub");
            fs::rename(&sub, sub.with_extension("was"))?;
            symlink("../data-old", sub)?;
        }
        (HostFns::system().sole)(path)
    };
    let lease = (HostFns::system().sole)(&far).unwrap().unwrap();
    let link = "Too many levels of symbolic links (os error 40)";
    for (fns, (path, why)) in fns.iter().zip([("sub-d", OTHER), ("sub/c", link)]) {
        let answer = heard(&data, fns, Path::new("/proc"));
        assert_eq!(answer, unread(&data.join(path), why));
        assert!((HostFns::system().leased)(&lease).unwrap(), "{path}");
        let _ = fs::remove_file(data.join("sub-d"));
    }
    clean(&above);
}

/// `run` answers `unread` where the read of an open directory fails, and on a kernel without `openat2`.
fn listing() {
    let (above, data) = root("holders-listing");
    let proc = table(&above, &[]);
    for (call, error, why) in [
        (libc::SYS_getdents64, libc::EIO, "Input/output error"),
        (libc::SYS_openat2, libc::ENOSYS, "Function not implemented"),
    ] {
        let said = std::thread::scope(|scope| {
            let filtered = || {
                refuse(call, error);
                heard(&data, &HostFns::system(), &proc)
            };
            scope.spawn(filtered).join().unwrap()
        });
        assert_eq!(said, unread(&data, &format!("{why} (os error {error})")));
    }
    clean(&above);
}

/// `refuse` makes each later `call` of this thread fail with `error`.
fn refuse(call: i64, error: i32) {
    let refusal = libc::SECCOMP_RET_ERRNO | u32::try_from(error).unwrap();
    let filter = [
        (libc::BPF_LD | libc::BPF_ABS, 0, 0),
        (libc::BPF_JMP | libc::BPF_JEQ, 1, call),
        (libc::BPF_RET, 0, refusal.into()),
        (libc::BPF_RET, 0, libc::SECCOMP_RET_ALLOW.into()),
    ]
    .map(|(code, jf, k)| {
        let (code, k) = (u16::try_from(code).unwrap(), u32::try_from(k).unwrap());
        libc::sock_filter { code, jt: 0, jf, k }
    });
    let (len, filter) = (4, filter.as_ptr().cast_mut());
    let program = libc::sock_fprog { len, filter };
    let (on, off): (libc::c_ulong, libc::c_ulong) = (1, 0);
    let mode = libc::c_ulong::from(libc::SECCOMP_MODE_FILTER);
    // SAFETY: `program` names four initialized steps, and both outlive the calls. Each call passes the five words that
    // `prctl` reads.
    let installed = unsafe {
        libc::prctl(libc::PR_SET_NO_NEW_PRIVS, on, off, off, off) == 0
            && libc::prctl(libc::PR_SET_SECCOMP, mode, &raw const program, off, off) == 0
    };
    assert!(installed, "the host installs a filter");
}
