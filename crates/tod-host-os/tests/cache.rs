use std::fs::{self, File, OpenOptions};
use std::io::{BufRead, BufReader, ErrorKind, Write};
use std::os::fd::OwnedFd;
use std::os::unix::fs::{OpenOptionsExt, symlink};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use tod_host_os::cache::{drop_cached, leased, lock_index, read_direct, sole, sync_range};

const CHILD: &str = "cache-open-child";
const LEASE: &str =
    "a_write_lease_stands_alone_is_refused_beside_another_descriptor_and_ends_no_process";

fn scratch(case: &str) -> PathBuf {
    let base = fs::canonicalize(env!("CARGO_TARGET_TMPDIR")).expect("the scratch base resolves");
    let dir = base.join(format!("cache-{case}-{}", std::process::id()));
    fs::create_dir(&dir).expect("a new case directory");
    dir
}

fn nonblocking(path: &Path) -> std::io::Result<File> {
    OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK)
        .open(path)
}

fn child(path: &Path) {
    let first = nonblocking(path).map(drop).map_err(|error| error.kind());
    println!("\n{CHILD} first {first:?}");
    let mut go = String::new();
    std::io::stdin()
        .read_line(&mut go)
        .expect("the parent writes a line");
    let second = nonblocking(path).map(drop).map_err(|error| error.kind());
    println!("\n{CHILD} second {second:?}");
    assert_eq!(second, Ok(()), "the open behind the lease's drop");
}

fn line(lines: &mut impl Iterator<Item = std::io::Result<String>>) -> String {
    let mark = format!("{CHILD} ");
    let found = lines
        .map(|line| line.expect("the child's line"))
        .find_map(|line| line.strip_prefix(&mark).map(str::to_owned));
    found.expect("the child writes its line")
}

#[test]
fn a_write_lease_stands_alone_is_refused_beside_another_descriptor_and_ends_no_process() {
    let mut args = std::env::args().skip_while(|arg| arg != CHILD);
    if let Some(path) = args.nth(1) {
        child(Path::new(&path));
        return;
    }
    let dir = scratch("lease");
    let (file, link) = (dir.join("file"), dir.join("link"));
    fs::write(&file, b"the file's bytes").expect("a regular file of the case");
    symlink(&file, &link).expect("a link to the file");
    if !cfg!(target_os = "linux") {
        for path in [&file, &dir, &link] {
            let answer = sole(path).map(|held| held.is_some());
            assert_eq!(answer.ok(), Some(false), "{path:?}: another system");
        }
        fs::remove_file(&link).expect("the link is removed");
        fs::remove_file(&file).expect("the file is removed");
        fs::remove_dir(&dir).expect("the case's directory is removed");
        return;
    }
    let held = sole(&file)
        .expect("the lease's call")
        .expect("a write lease");
    assert_eq!(leased(&held).ok(), Some(true), "the lease stands");
    let mut opener = Command::new(std::env::current_exe().expect("the test binary"))
        .args(["--exact", LEASE, "--nocapture", "--test-threads=1", CHILD])
        .arg(&file)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .expect("the child starts");
    let out = opener.stdout.take().expect("the child's output");
    let mut lines = BufReader::new(out).lines();
    assert_eq!(
        line(&mut lines),
        "first Err(WouldBlock)",
        "the open beside the lease"
    );
    assert_eq!(
        leased(&held).ok(),
        Some(false),
        "the child's open breaks the lease, and the process goes on"
    );
    drop(held);
    let mut input = opener.stdin.take().expect("the child's input");
    input.write_all(b"go\n").expect("the line to the child");
    assert_eq!(
        line(&mut lines),
        "second Ok(())",
        "the open behind the drop"
    );
    drop(input);
    let ended = opener.wait().expect("the child ends");
    assert_eq!(ended.code(), Some(0), "the child's status");
    let plain = File::open(&file).expect("a plain descriptor");
    assert_eq!(leased(&plain).ok(), Some(false), "a plain descriptor");
    let beside = sole(&file).map(|held| held.is_some());
    assert_eq!(
        beside.map_err(|error| error.kind()),
        Err(ErrorKind::WouldBlock),
        "beside a second descriptor"
    );
    drop(plain);
    #[cfg(target_os = "linux")]
    {
        let path_only = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_PATH)
            .open(&file)
            .expect("a path-only descriptor");
        let held = sole(&file).expect("lease beside a path-only descriptor");
        assert_eq!(held.as_ref().map(leased).transpose().unwrap(), Some(true));
        drop((held, path_only));
    }
    for path in [&dir, &link] {
        let answer = sole(path).map(|held| held.is_some());
        assert_eq!(answer.ok(), Some(false), "{path:?}: nothing proven");
    }
    let again = sole(&file)
        .expect("the lease's call")
        .expect("a write lease");
    assert_eq!(leased(&again).ok(), Some(true), "the file alone again");
    let fd = std::os::fd::AsRawFd::as_raw_fd(&again);
    let info =
        fs::read_to_string(format!("/proc/self/fdinfo/{fd}")).expect("the descriptor's info");
    let flags = info
        .lines()
        .find_map(|line| line.strip_prefix("flags:"))
        .and_then(|flags| i32::from_str_radix(flags.trim(), 8).ok())
        .expect("the descriptor's flags");
    assert_eq!(
        flags & (libc::O_ACCMODE | libc::O_NONBLOCK),
        libc::O_RDONLY | libc::O_NONBLOCK,
        "the lease's descriptor"
    );
    let leased_elsewhere = sole(&file).map(|held| held.is_some());
    assert_eq!(
        leased_elsewhere.map_err(|error| error.kind()),
        Err(ErrorKind::WouldBlock),
        "beside a standing lease"
    );
    drop(again);
    fs::remove_file(&link).expect("the link is removed");
    fs::remove_file(&file).expect("the file is removed");
    fs::remove_dir(&dir).expect("the case's directory is removed");
}

#[test]
fn drop_cached_answers_the_systems_word() {
    let dir = scratch("advice");
    let path = dir.join("file");
    let bytes = b"the bytes that stay".to_vec();
    fs::write(&path, &bytes).expect("a regular file of the case");
    let file = File::open(&path).expect("the file opens");
    let (read, write) = std::io::pipe().expect("a pipe");
    let pipe = File::from(OwnedFd::from(read));
    let (on_file, on_pipe) = (drop_cached(&file), drop_cached(&pipe));
    if cfg!(target_os = "linux") {
        assert_eq!(on_file.ok(), Some(true), "a regular file");
        assert_eq!(fs::read(&path).expect("the file reads"), bytes);
        let refused = on_pipe.map_err(|error| error.raw_os_error());
        assert_eq!(refused, Err(Some(29)), "the read end of a pipe");
    } else {
        assert_eq!((on_file.ok(), on_pipe.ok()), (Some(false), Some(false)));
    }
    drop((file, pipe, write));
    fs::remove_file(&path).expect("the file is removed");
    fs::remove_dir(&dir).expect("the case's directory is removed");
}

#[cfg(target_os = "linux")]
#[test]
fn lock_index_locks_byte_128_alone_for_writing_and_fails_on_a_descriptor_that_writes_nothing() {
    let dir = scratch("index-lock");
    let path = dir.join("index");
    fs::write(&path, [7; 200]).expect("an index of the case");
    let index = OpenOptions::new().write(true).open(&path);
    let index = index.expect("the index opens for writing");
    lock_index(&index).expect("the lock");
    let fd = std::os::fd::AsRawFd::as_raw_fd(&index);
    let info = fs::read_to_string(format!("/proc/self/fdinfo/{fd}"));
    let info = info.expect("the descriptor's info");
    let locks: Vec<Vec<&str>> = info
        .lines()
        .filter_map(|line| line.strip_prefix("lock:"))
        .map(|line| line.split_whitespace().collect())
        .collect();
    assert_eq!(locks.len(), 1, "one lock: {info}");
    let [kind, range] = [&locks[0][1..4], &locks[0][6..]];
    assert_eq!(kind, ["POSIX", "ADVISORY", "WRITE"], "{info}");
    assert_eq!(range, ["128", "128"], "{info}");
    let reader = File::open(&path).expect("the index opens for reading");
    let refused = lock_index(&reader).map_err(|error| error.raw_os_error());
    assert_eq!(refused, Err(Some(libc::EBADF)), "a descriptor of a reader");
    drop((index, reader));
    assert_eq!(fs::read(&path).expect("the index"), [7; 200]);
    fs::remove_file(&path).expect("the index is removed");
    fs::remove_dir(&dir).expect("the case's directory is removed");
}

#[cfg(target_os = "linux")]
fn resident(file: &File, len: usize) -> usize {
    use std::os::fd::AsRawFd;
    let mut pages = vec![0_u8; len];
    let (fd, null) = (file.as_raw_fd(), std::ptr::null_mut());
    // SAFETY: a null `addr` lets the kernel choose the mapping's address, and `mmap` returns a new mapping of `len`
    // bytes or `MAP_FAILED`; the descriptor stays open across the call, since `file` is borrowed for it.
    let map = unsafe { libc::mmap(null, len, libc::PROT_READ, libc::MAP_SHARED, fd, 0) };
    assert_ne!(map, libc::MAP_FAILED, "the mapping");
    // SAFETY: `map` is a standing mapping of `len` bytes, and `mincore` writes one byte for each page of it into
    // `pages`, which holds `len` bytes.
    let read = unsafe { libc::mincore(map, len, pages.as_mut_ptr()) };
    let failed = (read != 0).then(std::io::Error::last_os_error);
    // SAFETY: `map` and `len` name the whole mapping that `mmap` returned, and this call is the last use of `map`.
    let unmapped = unsafe { libc::munmap(map, len) };
    assert_eq!((read, unmapped), (0, 0), "mincore and munmap: {failed:?}");
    pages.iter().filter(|page| **page & 1 == 1).count()
}

#[cfg(target_os = "linux")]
#[test]
fn drop_cached_leaves_no_page_of_a_synced_file_resident() {
    use std::io::Read;
    const LEN: usize = 16 * 65_536;
    let dir = scratch("resident");
    let path = dir.join("file");
    let bytes = vec![0xa5_u8; LEN];
    let mut writer = File::create(&path).expect("a regular file of the case");
    writer.write_all(&bytes).expect("the file's bytes");
    writer.sync_all().expect("the file syncs");
    drop(writer);
    let mut file = File::open(&path).expect("the file opens");
    let mut read = Vec::new();
    file.read_to_end(&mut read).expect("the file reads");
    assert!(read == bytes, "the file reads whole");
    let before = resident(&file, LEN);
    assert_ne!(before, 0, "the control: pages resident ahead of the advice");
    assert_eq!(drop_cached(&file).ok(), Some(true), "the advice");
    assert_eq!(resident(&file, LEN), 0, "pages resident behind the advice");
    drop(file);
    fs::remove_file(&path).expect("the file is removed");
    fs::remove_dir(&dir).expect("the case's directory is removed");
}

#[cfg(target_os = "linux")]
#[test]
fn sync_range_leaves_no_dirty_page_in_its_range_and_answers_the_systems_error() {
    const LEN: usize = 16 * 65_536;
    let dir = scratch("range");
    let path = dir.join("file");
    let mut writer = File::create(&path).expect("a regular file of the case");
    writer
        .write_all(&vec![0xa5_u8; LEN])
        .expect("the file's bytes");
    let file = File::open(&path).expect("the file opens");
    assert_ne!(resident(&file, LEN / 2), 0, "the control: resident pages");
    let half = u64::try_from(LEN / 2).expect("a length");
    assert_eq!(sync_range(&file, 1 << 43, 1).ok(), Some(()), "past the end");
    let long = file.metadata().expect("the file's length").len();
    assert_eq!(long, 2 * half, "a range past the end adds no byte");
    assert_eq!(drop_cached(&file).ok(), Some(true), "the advice");
    assert_ne!(resident(&file, LEN / 2), 0, "it writes no dirty page");
    assert_eq!(sync_range(&file, 0, half).ok(), Some(()), "the range");
    assert_eq!(drop_cached(&file).ok(), Some(true), "the advice");
    let left = resident(&file, LEN / 2);
    assert_eq!(left, 0, "the advice drops clean pages alone");
    let (read, write) = std::io::pipe().expect("a pipe");
    let pipe = File::from(OwnedFd::from(read));
    let refused = sync_range(&pipe, 0, half).map_err(|error| error.raw_os_error());
    assert_eq!(refused, Err(Some(libc::ESPIPE)), "the read end of a pipe");
    for (at, length) in [(u64::MAX, 1), (0, u64::MAX)] {
        let refused = sync_range(&file, at, length).map_err(|error| error.kind());
        assert_eq!(refused, Err(ErrorKind::InvalidInput), "{at}, {length}");
    }
    drop((file, writer, pipe, write));
    fs::remove_file(&path).expect("the file is removed");
    fs::remove_dir(&dir).expect("the case's directory is removed");
}

#[cfg(target_os = "linux")]
#[test]
fn read_direct_gives_a_dirty_page_whole_caches_nothing_and_leaves_the_flag_off() {
    use std::os::fd::AsRawFd;
    use std::os::unix::fs::FileExt;
    let dir = scratch("direct");
    let path = dir.join("file");
    let mut bytes: Vec<u8> = (0..3 * 65_536 + 700_u32)
        .map(|n| n.to_le_bytes()[1])
        .collect();
    fs::write(&path, &bytes).expect("a regular file of the case");
    let writer = OpenOptions::new().write(true).open(&path);
    let writer = writer.expect("the file opens for writing");
    writer.sync_all().expect("the file syncs");
    let file = nonblocking(&path).expect("the file opens");
    let flags = |file: &File| {
        // SAFETY: `fcntl` with `F_GETFL` takes no further argument and reads no memory of the caller; the descriptor
        // stays open across the call, since `file` is borrowed for it.
        unsafe { libc::fcntl(file.as_raw_fd(), libc::F_GETFL) }
    };
    let before = flags(&file);
    assert_eq!(drop_cached(&file).ok(), Some(true), "the advice");
    let block = |at: usize| {
        let read = read_direct(&file, at as u64);
        assert_eq!(flags(&file), before, "the flags behind a read at {at}");
        read.map_err(|error| error.raw_os_error())
    };
    assert_eq!(block(8_192), Ok(bytes[8_192..12_288].to_vec()));
    assert_eq!(resident(&file, bytes.len()), 0, "a read past the cache");
    bytes[9_000..9_100].fill(0xee);
    writer
        .write_all_at(&bytes[9_000..9_100], 9_000)
        .expect("a dirty page");
    assert_ne!(
        resident(&file, bytes.len()),
        0,
        "the control: a cached page"
    );
    assert_eq!(block(8_192), Ok(bytes[8_192..12_288].to_vec()), "dirty");
    let last = bytes.len() / 4_096 * 4_096;
    assert_eq!(block(last), Ok(bytes[last..].to_vec()), "the last block");
    assert_eq!(block(1), Err(Some(libc::EINVAL)), "a read that fails");
    let status = File::open("/proc/self/status").expect("a file with no direct read");
    let refused = read_direct(&status, 0).map_err(|error| error.raw_os_error());
    assert_eq!(refused, Err(Some(libc::EINVAL)), "a refused flag");
    drop((file, writer));
    fs::remove_file(&path).expect("the file is removed");
    fs::remove_dir(&dir).expect("the case's directory is removed");
}

#[cfg(not(target_os = "linux"))]
#[test]
fn read_direct_answers_unsupported_off_linux() {
    let file = File::open(".").expect("a directory opens");
    let refused = read_direct(&file, 0).map_err(|error| error.kind());
    assert_eq!(refused, Err(ErrorKind::Unsupported));
}

#[cfg(not(target_os = "linux"))]
#[test]
fn sync_range_answers_unsupported_off_linux() {
    let file = File::open(".").expect("a directory opens");
    let refused = sync_range(&file, 0, 1).map_err(|error| error.kind());
    assert_eq!(refused, Err(ErrorKind::Unsupported));
}
