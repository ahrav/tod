use std::ffi::{CString, OsStr};
use std::fs::{self, File};
use std::io::{BufRead, BufReader, ErrorKind, Write};
use std::os::fd::{AsRawFd, OwnedFd};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt, symlink};
use std::os::unix::net::UnixStream;
use std::os::unix::process::{CommandExt, parent_id};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, UNIX_EPOCH};

use tod::serve::host::HostFns;
use tod::stores::{self, Scratch};

const ROLE: &str = "TOD_HOLDERS_ROLE";
const TOD: &str = env!("CARGO_BIN_EXE_tod");

const CASES: [(&str, fn()); 7] = [
    ("a_second_thread_is_named_behind_its_first_ones_end", thread),
    ("each_use_alone_reads_somebody_or_nobody", alone),
    ("two_holders_stand_in_one_answer", two),
    ("an_open_behind_the_first_lease_is_told", behind),
    ("what_the_word_cannot_judge_reads_unread", unjudged),
    ("each_lease_is_read_back_while_both_locks_stand", each),
    ("what_the_word_cannot_finish_ends_at_status_3", unfinished),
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
        other => panic!("no role is named {other}"),
    }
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
    fs::create_dir_all(data.join("sub")).unwrap();
    for file in ["a", "sub/c", "sub-d"] {
        fs::write(data.join(file), "x").unwrap();
    }
    fs::hard_link(data.join("a"), data.join("b")).unwrap();
    let dir = File::open(&data);
    dir.unwrap().set_modified(UNIX_EPOCH).unwrap();
    (above, data)
}

/// The table lists `holders` alone, each by a link to its directory of `/proc`.
fn table(above: &Path, holders: &[&Holder]) -> PathBuf {
    let proc = Scratch::new(above, "proc").unwrap().path().to_owned();
    let ids = holders.iter().map(|holder| holder.0.id().to_string());
    for id in ids.chain(["self".to_owned()]) {
        symlink(Path::new("/proc").join(&id), proc.join(id)).unwrap();
    }
    proc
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
    fs::remove_dir_all(above).unwrap();
}

fn alone() {
    let (above, data) = root("holders-alone");
    let [file, inside] = ["a", "sub/c"].map(|name| data.join(name));
    let [outside, alike] = ["outside", "data-old"].map(|name| above.join(name));
    let (raw, spelled) = (OsStr::from_bytes(b"\xc3 \n~"), r"\xc3 \x0a~");
    let (raw, spelled) = (data.join(raw), data.join(spelled));
    fs::hard_link(&inside, &outside).unwrap();
    fs::write(&alike, "x").unwrap();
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
        let (answer, whole) = match named {
            true => (held(&[(&one, at)], at), word(&data)),
            false => (unseen(0, at), unseen(0, at)),
        };
        let listed = heard(&data, &HostFns::system(), &table(&above, &[&one]));
        assert_eq!([&listed, &whole], [&answer; 2], "{role}");
    }
    for (role, path) in [("stands", &data), ("points", &file), ("reads", &alike)] {
        let _one = holder(role, path);
        assert_eq!(word(&data), none(), "{role}");
    }
    fs::remove_dir_all(above).unwrap();
}

fn two() {
    let (above, data) = root("holders-two");
    let (near, far) = (data.join("sub-d"), data.join("sub/c"));
    let _bystander = holder("points", &near);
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
    assert_eq!(heard(&data, &HostFns::system(), &proc), unseen(3, &near));
    fs::remove_dir_all(above).unwrap();
}

fn behind() {
    let (above, data) = root("holders-behind");
    let mut fns = HostFns::system();
    fns.sole = |path| {
        if path.ends_with("sub-d") {
            let mut options = File::options();
            options.read(true).custom_flags(libc::O_NONBLOCK);
            let refused = options.open(path.with_file_name("a")).unwrap_err();
            assert_eq!(refused.kind(), ErrorKind::WouldBlock);
        }
        (HostFns::system().sole)(path)
    };
    let answer = heard(&data, &fns, &table(&above, &[]));
    assert_eq!(answer, unseen(0, &data.join("a")));
    fs::remove_dir_all(above).unwrap();
}

/// `run` reads back the lease of each file at every depth while it holds both locks.
fn each() {
    let (above, data) = root("holders-each");
    fs::create_dir(data.join("sub/two")).unwrap();
    fs::write(data.join("sub/two/f"), "x").unwrap();
    let mut fns = HostFns::system();
    fns.leased = |lease| {
        let path = fs::read_link(stores::path_of(lease))?;
        let dirs = path.ancestors().skip_while(|dir| !dir.ends_with("data"));
        assert!(dirs.take(2).all(|dir| stores::lock(dir).is_err()));
        Ok(!path.ends_with("two/f"))
    };
    let answer = heard(&data, &fns, &table(&above, &[]));
    assert_eq!(answer, unseen(0, &data.join("sub/two/f")));
    fs::remove_dir_all(above).unwrap();
}

/// `tod holders` ends at status 3 for a socket, a mount of the root's device, a failed second listing or failed output.
fn unfinished() {
    let (above, data) = root("holders-unfinished");
    let [sub, odd, own] = ["data/sub", "data/odd", "own"].map(|name| above.join(name));
    let (dir, mut fns) = (File::open(&data).unwrap(), HostFns::system());
    std::os::unix::net::UnixListener::bind(stores::path_of(&dir).join("odd")).unwrap();
    let kind = "it is neither a file nor a directory";
    assert_eq!(word(&data), unread(&odd, kind));
    fs::remove_file(&odd).unwrap();
    let dev = std::os::unix::fs::MetadataExt::dev(&dir.metadata().unwrap());
    let (dev, minor) = (libc::major(dev), libc::minor(dev));
    let line = format!("9 1 {dev}:{minor} / {} rw - xfs x rw\n", sub.display());
    fs::create_dir_all(own.join("self")).unwrap();
    fs::write(own.join("self/mountinfo"), line).unwrap();
    let mount = "a mount stands there";
    assert_eq!(heard(&data, &fns, &own), unread(&sub, mount));
    fns.leased = |lease| {
        let sub = fs::read_link(stores::path_of(lease))?.with_file_name("sub");
        let _ = fs::set_permissions(sub, fs::Permissions::from_mode(0o0));
        Ok(true)
    };
    let answer = heard(&data, &fns, Path::new("/proc"));
    fs::set_permissions(&sub, fs::Permissions::from_mode(0o700)).unwrap();
    assert_eq!(answer, unread(&sub, "Permission denied (os error 13)"));
    let (full, mut word) = (File::create("/dev/full"), Command::new(TOD));
    word.arg("holders").arg(&data).stdout(full.unwrap());
    assert_eq!(word.output().unwrap().status.code(), Some(3));
    fs::remove_dir_all(above).unwrap();
}

fn unjudged() {
    let (above, data) = root("holders-unjudged");
    let [file, sub, last, odd] = ["a", "sub", "sub/c", "odd"].map(|name| data.join(name));
    let off = "it stands on no local XFS filesystem";
    let other = Path::new("/proc/sys/fs");
    assert_eq!(word(other), unread(other, off));

    let pipe = |path: &Path| {
        let name = CString::new(path.as_os_str().as_bytes()).unwrap();
        // SAFETY: `name` ends in a zero byte and outlives the call.
        assert_eq!(unsafe { libc::mkfifo(name.as_ptr(), 0o600) }, 0);
    };
    let link = |path: &Path| symlink("a", path).unwrap();
    for lay in [&pipe as &dyn Fn(&Path), &link] {
        lay(&odd);
        let kind = "it is neither a file nor a directory";
        assert_eq!(word(&data), unread(&odd, kind));
        fs::remove_file(&odd).unwrap();
    }
    let mode = |mode| fs::set_permissions(&sub, fs::Permissions::from_mode(mode)).unwrap();
    mode(0);
    assert_eq!(word(&data), unread(&sub, "Permission denied (os error 13)"));
    mode(0o700);

    let limited = |limit: &str| {
        let closed = "exec 3<&- 4<&- 5<&- 6<&- 7<&- 8<&- 9<&-";
        let line = format!("{closed}; ulimit {limit} 7; exec \"$0\" holders \"$1\"");
        ran(Command::new("/bin/sh").args(["-c", &line, TOD]).arg(&data))
    };
    assert_eq!(limited("-n"), unread(&last, "it took no lease"));
    assert_eq!(limited("-S -n"), none());

    let (system, proc) = (HostFns::system(), above.join("own"));
    fs::create_dir_all(proc.join("self")).unwrap();
    let mounted = |below: &str| {
        let line = format!("9 1 8:1 / {}{below} rw - xfs /dev/x rw\n", data.display());
        fs::write(proc.join("self/mountinfo"), line).unwrap();
        heard(&data, &system, &proc)
    };
    let mount = "a mount stands there";
    assert_eq!(mounted("-old"), none());
    assert_eq!(mounted(""), unread(&data, mount));
    assert_eq!(mounted(r"/m\0401"), unread(&data.join("m 1"), mount));
    assert_eq!(mounted(r"\04"), unread(&data, mount), "a torn line");

    let mut fns = [system; 6];
    fns[0].sole = |_| Ok(None);
    fns[1].leased = |_| Err(ErrorKind::Unsupported.into());
    fns[2].sole = |path| (HostFns::system().sole)(&path.with_file_name("sub/c"));
    fns[3].file_system = |_| Some("tmpfs".to_owned());
    fns[4].sole = |path| {
        let came = path.with_file_name("came");
        fs::write(&came, "x").and_then(|()| fs::remove_file(&came))?;
        (HostFns::system().sole)(path)
    };
    fns[5].file_system = |root| {
        fs::rename(root, root.with_file_name("moved")).ok()?;
        fs::create_dir(root).ok()?;
        (HostFns::system().file_system)(root)
    };
    for (fns, (path, why)) in fns.iter().zip([
        (&file, "it took no lease"),
        (&file, "unsupported"),
        (&file, "the open met another file than the listing"),
        (&data, off),
        (&data, "an entry changed under the word"),
        (&data, "an entry changed under the word"),
    ]) {
        assert_eq!(heard(&data, fns, Path::new("/proc")), unread(path, why));
    }
    fs::remove_dir_all(above).unwrap();
}
