use std::collections::BTreeMap;
use std::ffi::{OsStr, OsString};
use std::fmt::Display;
use std::fs::{self, File, FileType, Metadata, TryLockError};
use std::io::{self, ErrorKind, Write};
use std::os::fd::AsRawFd;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use tod_host_os::cache::{again, pinned};

use super::host::{HostFns, XFS, mount_type};
use crate::link::names::own_table;
use crate::stores::path_of;

const KIND: &str = "it is neither a file nor a directory";
const MOUNT: &str = "a mount stands there";
const OTHER: &str = "the open met another file than the listing";
const CHANGED: &str = "an entry changed under the word";
const YOUNG: &str = "it changes all the time, or its time of change is ahead of the clock";
const LATE: &str = "the clock stands where the times of a filesystem can end";

/// `LAST` is the last second of January 2038 that an XFS filesystem without `bigtime` can store. It gives each later
/// change that same time.
const LAST: i64 = 0x7fff_ffff;

/// `Id` holds the device and the inode number.
type Id = (u64, u64);
/// `Wanted` maps each inode to the first of its listed paths in byte order.
type Wanted = BTreeMap<Id, OsString>;
type Listed = BTreeMap<OsString, Entry>;
type Pinned<'a> = &'a dyn Fn(&Path) -> Result<File, Met>;

#[derive(PartialEq, Eq)]
struct Entry {
    id: Id,
    kind: FileType,
    /// A directory's times of modification and of last change. Each name that comes or goes moves both, and a program
    /// can set the first one back.
    changed: Option<[(i64, i64); 2]>,
}

enum Met {
    Held(String),
    Unread(String),
}

/// `run` writes the answer on `root` to `out`. It returns 0 for `none`, 1 for `held` and 3 for `unread`. `proc` names
/// the procfs that gives the mount table, the switch of the leases and the lists of the processes. `run` reads the
/// type of the filesystem and its own descriptors below `/proc` whatever `proc` names.
///
/// `run` raises the process's soft limit of open files to the hard one and leaves it there. It opens and closes files
/// of `root`, and such a close releases each record lock of `fcntl` that this process holds on the same inode. So a
/// process that holds a store open asks by the command `tod holders`.
///
/// # Errors
///
/// `run` returns the error of a failed write or flush of `out`.
pub fn run(root: &Path, fns: &HostFns, proc: &Path, out: &mut dyn Write) -> io::Result<u8> {
    let mut wanted = Wanted::new();
    let (lines, last, status) = match proof(root, fns, proc, &mut wanted) {
        Ok(()) => (String::new(), "none".to_owned(), 0),
        Err(Met::Held(path)) => (named(proc, &wanted), format!("held: {path}"), 1),
        Err(Met::Unread(text)) => (String::new(), format!("unread: {text}"), 3),
    };
    writeln!(out, "{lines}tod holders: {last}")?;
    out.flush().map(|()| status)
}

fn proof(root: &Path, fns: &HostFns, proc: &Path, wanted: &mut Wanted) -> Result<(), Met> {
    // The locks and the mount table take descriptors too, so the limit rises ahead of them.
    tod_host_os::dumps::raise_files().map_err(unread(root))?;
    let (start, last) = above(root).map_err(unread(root))?;
    let (asked, dir) = (root, fs::read_link(path_of(&start)).map_err(unread(root))?);
    let root = &dir.join(&last);
    // Rust drops `leases`, `own` and `start` in this order, so both locks stand until the last lease is closed.
    let start = lock(start, &dir, wanted)?;
    let found = pinned(Some(&start), last.as_ref()).map_err(|error| match error.kind() {
        ErrorKind::CrossesDevices => unread(root)(MOUNT),
        _ => unread(root)(error),
    })?;
    if found.metadata().map_err(unread(root))?.is_symlink() {
        return Err(unread(root)(KIND));
    }
    let own = lock(found, root, wanted)?;

    let table = fs::read("/proc/self/mountinfo").map_err(unread(root))?;
    let device = own.metadata().map_err(unread(root))?.dev();
    let kind = (fns.file_system)(&path_of(&start).join(&last));
    if [mount_type(&table, device), kind] != [XFS, XFS].map(|kind| Some(kind.to_owned())) {
        return Err(unread(root)("it stands on no local XFS filesystem"));
    }
    let here = &fs::read_link(path_of(&own)).map_err(unread(root))?;
    let both = |dir: &File, own: &File| io::Result::Ok([place(dir)?, place(own)?]);
    let places = both(&start, &own).map_err(unread(root))?;
    // The argument still has to lead to the two locked directories by the mount that they were opened through.
    let leads = || {
        let table = proc.join("self/mountinfo");
        let text = fs::read(&table).map_err(unread(&table))?;
        // The kernel ends each line, so a table with no end at its last byte was cut.
        let lines = text.strip_suffix(b"\n").unwrap_or_default();
        let lines = lines.split(|byte| *byte == b'\n');
        let mut mounts = lines.map(|line| mount_point(line).unwrap_or(here.clone()));
        if let Some(mount) = mounts.find(|mount| mount.starts_with(here)) {
            return Err(unread(&mount)(MOUNT));
        }
        let now = above(asked).and_then(|(dir, name)| {
            let own = pinned(Some(&dir), name.as_ref())?;
            Ok(name == last && both(&dir, &own)? == places)
        });
        match now {
            Ok(true) => Ok(()),
            Err(error) if error.kind() != ErrorKind::NotFound => Err(unread(root)(error)),
            _ => Err(unread(root)(CHANGED)),
        }
    };
    leads()?;
    let switch = proc.join("sys/fs/leases-enable");
    let set = fs::read(&switch).map_err(unread(&switch))?;
    if set.trim_ascii() != b"1" {
        return Err(unread(&switch)("the kernel grants no lease"));
    }

    // `listing` holds an entry by a descriptor that no lease counts. No link leads it out of the locked directory and it
    // crosses no mount.
    let listing = |path: &Path| {
        let below = Path::new(".").join(path.strip_prefix(root).map_err(unread(path))?);
        pinned(Some(&own), &below).map_err(unread(path))
    };
    let listed = entries(root, fns, &listing)?;
    wanted.clear();
    for (path, at) in &listed {
        if at.kind.is_file() {
            wanted.entry(at.id).or_insert(path.clone());
        } else if !at.kind.is_dir() {
            return Err(unread(path)(KIND));
        }
    }
    let same = |path: &OsString, file: File| match id(&file.metadata().map_err(unread(path))?) {
        now if now == listed[path].id => Ok(file),
        _ => Err(unread(path)(OTHER)),
    };
    let refused = |path: &OsString, error: io::Error| match error.kind() {
        ErrorKind::WouldBlock => {
            let now = listing(path.as_ref()).and_then(|now| same(path, now));
            let wrong = now.and_then(|_| leads()).err();
            wrong.unwrap_or_else(|| Met::Held(shown(path)))
        }
        _ => unread(path)(error),
    };
    let mut leases: Vec<(&OsString, File)> = Vec::new();
    let first = |(path, at): &(&OsString, &Entry)| wanted.get(&at.id) == Some(*path);
    for (path, _) in listed.iter().filter(first) {
        let file = same(path, listing(path.as_ref())?)?;
        let lease = (fns.lease)(&file).map_err(|error| refused(path, error))?;
        leases.push((path, same(path, lease)?));
    }
    let stands = |(path, lease): &(&OsString, File)| match (fns.leased)(lease) {
        Ok(true) => Ok(()),
        Ok(false) => Err(refused(path, ErrorKind::WouldBlock.into())),
        Err(error) => Err(unread(path)(error)),
    };
    // A kernel can miss a read-only open that meets the first lease of an inode. The second ask meets that open. It also
    // gives a new lease where the first one ended, so the first is read ahead of it, and `again` tells one that ended
    // between the two.
    for each in &leases {
        stands(each)?;
        again(&each.1).map_err(|error| refused(each.0, error))?;
    }
    let now = entries(root, fns, &listing)?;
    if now != listed {
        let changed = listed.iter().zip(&now).find(|(was, now)| was != now);
        let changed = changed.map_or(root.as_ref(), |(_, (path, _))| path.as_os_str());
        return Err(unread(changed)(CHANGED));
    }
    leads()?;
    leases.iter().try_for_each(stands)
}

/// `above` opens the directory above `root` by the text of `root` itself and returns the name of `root` in it. A text that
/// ends in no name, as `..` does, takes the name that the kernel gives the open directory.
fn above(root: &Path) -> io::Result<(File, OsString)> {
    let (dir, name) = match root.parent().zip(root.file_name()) {
        Some((dir, name)) => (Path::new(".").join(dir), name.to_owned()),
        None => {
            let own = fs::read_link(path_of(&pinned(None, root)?))?;
            let name = own.file_name().ok_or(io::Error::other("no parent"))?;
            (root.join(".."), name.to_owned())
        }
    };
    Ok((pinned(None, &dir)?, name))
}

/// `lock` opens the directory of `pinned` once. That open gives the identity for the search and asks for the lock.
fn lock(pinned: File, dir: &Path, wanted: &mut Wanted) -> Result<File, Met> {
    let open = File::open(path_of(&pinned).join(".")).map_err(unread(dir))?;
    let found = open.metadata().map_err(unread(dir))?;
    *wanted = Wanted::from([(id(&found), dir.into())]);
    match open.try_lock() {
        Ok(()) => Ok(open),
        Err(TryLockError::WouldBlock) => Err(Met::Held(shown(dir))),
        Err(TryLockError::Error(error)) => Err(unread(dir)(error)),
    }
}

/// `place` returns the identity of `file` and the id of the mount that it was opened through. An open file keeps its mount,
/// so no other mount gets that id meanwhile.
fn place(file: &File) -> io::Result<(Id, String)> {
    let info = fs::read_to_string(format!("/proc/self/fdinfo/{}", file.as_raw_fd()))?;
    let mount = field(&info, "mnt_id:").ok_or(ErrorKind::Unsupported)?;
    Ok((id(&file.metadata()?), mount.to_owned()))
}

fn field<'a>(info: &'a str, name: &str) -> Option<&'a str> {
    let mut lines = info.lines().filter_map(|line| line.strip_prefix(name));
    lines.next().map(str::trim)
}

fn unread<E: Display>(path: &(impl AsRef<OsStr> + ?Sized)) -> impl FnOnce(E) -> Met {
    move |why| Met::Unread(format!("{}: {why}", shown(path)))
}

fn id(at: &Metadata) -> Id {
    (at.dev(), at.ino())
}

/// `mount_point` reads field 5 of a line of `mountinfo`. The kernel writes some bytes there as `\` and three octal
/// digits. A line yields `None` where one of the three fields behind its `-` is missing or the last of them is empty.
fn mount_point(line: &[u8]) -> Option<PathBuf> {
    let mut fields = line.split(|byte| *byte == b' ');
    let field = fields.nth(4)?;
    let last = fields.skip_while(|field| *field != b"-").nth(3);
    last.filter(|last| !last.is_empty())?;
    let mut parts = field.split(|byte| *byte == b'\\');
    let mut path = parts.next()?.to_vec();
    for part in parts {
        let (octal, rest) = part.split_at_checked(3)?;
        path.push(u8::from_str_radix(str::from_utf8(octal).ok()?, 8).ok()?);
        path.extend(rest);
    }
    Some(OsString::from_vec(path).into())
}

/// `entries` lists a directory only where its time of change lies below the time of the kernel's tick. A kernel that
/// stamps by its tick then gives each change behind that look a different time.
fn entries(root: &Path, fns: &HostFns, pinned: Pinned<'_>) -> Result<Listed, Met> {
    let (mut found, mut left) = (BTreeMap::new(), vec![root.to_owned()]);
    while let Some(path) = left.pop() {
        let (open, mut looks) = (pinned(&path)?, 0..100);
        let at = loop {
            let tick = (fns.tick)().map_err(unread(&path))?;
            if tick.0 >= LAST {
                return Err(unread(&path)(LATE));
            }
            let at = open.metadata().map_err(unread(&path))?;
            if !at.is_dir() || (at.ctime(), at.ctime_nsec()) < tick {
                break at;
            }
            looks.next().ok_or(YOUNG).map_err(unread(&path))?;
            (fns.pause)(std::time::Duration::from_millis(1));
        };
        if at.is_dir() {
            for name in fs::read_dir(path_of(&open)).map_err(unread(&path))? {
                left.push(path.join(name.map_err(unread(&path))?.file_name()));
            }
        }
        let times = [(at.mtime(), at.mtime_nsec()), (at.ctime(), at.ctime_nsec())];
        let changed = at.is_dir().then_some(times);
        let (id, kind) = (id(&at), at.file_type());
        found.insert(path.into(), Entry { id, kind, changed });
    }
    Ok(found)
}

/// `named` reads the list of each thread. The list of a process reads empty behind the end of its first thread. The ids
/// of a procfs of another process namespace name other processes here, so that table counts as one list not read.
fn named(proc: &Path, wanted: &Wanted) -> String {
    let status = fs::read(proc.join("self/status"));
    // The name of a program can hold any byte, and the line that `own_table` reads is ASCII.
    if !status.is_ok_and(|status| own_table(&String::from_utf8_lossy(&status))) {
        return "unseen: 1 lists did not read\n".to_owned();
    }
    let (mut found, mut unread) = (BTreeMap::new(), 0);
    for (pid, process) in numbered(proc, &mut unread) {
        for (_, thread) in numbered(&process.join("task"), &mut unread) {
            let opens = numbered(&thread.join("fd"), &mut unread);
            let mounts = fs::read(thread.join("mountinfo")).unwrap_or_default();
            let whole = unread + 1;
            for (number, open) in opens {
                let info = fs::read_to_string(thread.join(format!("fdinfo/{number}")));
                match info.and_then(|info| sought(&open, &info, &mounts, wanted)) {
                    Ok(Some(path)) => drop(found.entry(pid).or_insert(path)),
                    Err(error) if !gone(&error) => unread = whole,
                    _ => {}
                }
            }
        }
    }
    if found.is_empty() {
        return format!("unseen: {unread} lists did not read\n");
    }
    let line = |(pid, path)| format!("pid={pid} path={path}\n");
    found.iter().map(line).collect()
}

/// `sought` returns the path of `wanted` that the descriptor at `open` leads to. Any filesystem but that of `wanted` can
/// leave a read of its metadata without an answer. So `sought` asks a file alone whose mount stands on the device of
/// `wanted` in `mounts`, the mount table of the same thread. A mount that is not in that table is an error.
fn sought(open: &Path, info: &str, mounts: &[u8], wanted: &Wanted) -> io::Result<Option<String>> {
    let dev = wanted.keys().next().map_or(0, |(dev, _)| *dev);
    let number = field(info, "ino:").and_then(|number| number.parse().ok());
    let other = number.is_some_and(|number| !wanted.contains_key(&(dev, number)));
    // The link of a descriptor from `O_PATH` holds neither its read bit nor its write bit.
    if other || fs::symlink_metadata(open)?.mode() & 0o600 == 0 {
        return Ok(None);
    }
    let mount = format!("{} ", field(info, "mnt_id:").unwrap_or_default());
    let mut lines = mounts.split(|byte| *byte == b'\n');
    let line = lines.find(|line| line.starts_with(mount.as_bytes()));
    match mount_type(line.ok_or(ErrorKind::Unsupported)?, dev) {
        Some(_) => Ok(wanted.get(&id(&fs::metadata(open)?)).map(shown)),
        None => Ok(None),
    }
}

/// `numbered` returns the entries that it read ahead of a failed read too, and counts the list once.
fn numbered(dir: &Path, unread: &mut usize) -> Vec<(u32, PathBuf)> {
    let names = fs::read_dir(dir).map_or_else(|error| vec![Err(error)], Iterator::collect);
    let failed = |name: &io::Result<_>| name.as_ref().is_err_and(|error| !gone(error));
    *unread += usize::from(names.iter().any(failed));
    let number = |path: PathBuf| Some((path.file_name()?.to_str()?.parse().ok()?, path));
    let names = names.into_iter().flatten();
    names.filter_map(|name| number(name.path())).collect()
}

/// `gone` returns true for `ENOENT` (2) and `ESRCH` (3), which a read below `/proc` meets behind an end or a close.
fn gone(error: &io::Error) -> bool {
    matches!(error.raw_os_error(), Some(2 | 3))
}

fn shown(path: &(impl AsRef<OsStr> + ?Sized)) -> String {
    let byte = |byte: &u8| match byte {
        b'\\' => r"\\".to_owned(),
        b' '..=b'~' => char::from(*byte).to_string(),
        _ => format!("\\x{byte:02x}"),
    };
    path.as_ref().as_bytes().iter().map(byte).collect()
}
