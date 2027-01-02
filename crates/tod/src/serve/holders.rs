use std::collections::{BTreeMap, BTreeSet};
use std::ffi::{OsStr, OsString};
use std::fmt::Display;
use std::fs::{self, File, FileType, Metadata};
use std::io::{self, ErrorKind, Write};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use super::host::{HostFns, XFS, mount_type};
use crate::link::names::own_table;
use crate::stores::{self, Unlocked};

const KIND: &str = "it is neither a file nor a directory";
const MOUNT: &str = "a mount stands there";
const OTHER: &str = "the open met another file than the listing";
const YOUNG: &str = "it changes all the time, or its time of change is ahead of the clock";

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
    let asked = stores::resolve(root).map_err(unread(root))?;
    let at = match asked.file_name() {
        Some(_) => asked.clone(),
        None => fs::canonicalize(root).map_err(unread(root))?,
    };
    let parts = at.parent().zip(at.file_name());
    let (dir, name) = parts.ok_or("no parent").map_err(unread(root))?;
    let above = &fs::canonicalize(dir).map_err(unread(root))?;
    let root = &above.join(name);
    let mut lock = |at: &Path, dir: &Path| {
        let found = fs::metadata(at).map_err(unread(dir))?;
        if wanted.contains_key(&id(&found)) {
            return Err(unread(dir)(MOUNT));
        }
        *wanted = Wanted::from([(id(&found), dir.into())]);
        stores::lock(at).map_err(|unlocked| match unlocked {
            Unlocked::Held => Met::Held(shown(dir)),
            Unlocked::Failed(kind) => unread(dir)(kind),
        })
    };
    // Rust drops `leases`, `own` and `start` in this order, so both locks stand until the last lease is closed.
    let start = lock(above, above)?;
    let beneath = start.path().join(name);
    let found = fs::symlink_metadata(&beneath).map_err(unread(root))?;
    if found.is_symlink() {
        return Err(unread(root)(KIND));
    }
    let own = lock(&beneath, root)?;

    let table = fs::read("/proc/self/mountinfo").map_err(unread(root))?;
    let device = fs::metadata(own.path()).map_err(unread(root))?.dev();
    let kinds = [mount_type(&table, device), (fns.file_system)(&beneath)];
    if kinds.iter().any(|kind| kind.as_deref() != Some(XFS)) {
        return Err(unread(root)("it stands on no local XFS filesystem"));
    }
    let here = &fs::read_link(own.path()).map_err(unread(root))?;
    let unmounted = || {
        let table = proc.join("self/mountinfo");
        let table = fs::read(&table).map_err(unread(&table))?;
        let lines = table.trim_ascii_end().split(|byte| *byte == b'\n');
        let mut mounts = lines.map(|line| mount_point(line).unwrap_or(here.clone()));
        let mount = mounts.find(|mount| mount.starts_with(here));
        mount.map_or(Ok(()), |at| Err(unread(&at)(MOUNT)))
    };
    unmounted()?;
    let switch = proc.join("sys/fs/leases-enable");
    let set = fs::read(&switch).map_err(unread(&switch))?;
    if set.trim_ascii() != b"1" {
        return Err(unread(&switch)("the kernel grants no lease"));
    }

    // `pinned` holds an entry by a descriptor that no lease counts. No link leads it out of the locked directory and it
    // crosses no mount.
    let tree = File::open(own.path()).map_err(unread(root))?;
    let pinned = |path: &Path| {
        let below = Path::new(".").join(path.strip_prefix(root).unwrap_or(path));
        tod_host_os::cache::beneath(&tree, &below).map_err(unread(path))
    };
    let listed = entries(root, fns, &pinned)?;
    wanted.clear();
    for (path, at) in &listed {
        if at.kind.is_file() {
            wanted.entry(at.id).or_insert(path.clone());
        } else if !at.kind.is_dir() {
            return Err(unread(path)(KIND));
        }
    }
    let same = |path: &OsString| {
        let now = pinned(path.as_ref()).ok();
        let now = now.and_then(|now| now.metadata().ok());
        now.is_some_and(|now| id(&now) == listed[path].id)
    };
    let refused = |path: &OsString, error: io::Error| match error.kind() {
        ErrorKind::WouldBlock if same(path) => Met::Held(shown(path)),
        ErrorKind::WouldBlock => unread(path)(OTHER),
        _ => unread(path)(error),
    };
    let mut leases: Vec<(&OsString, File)> = Vec::new();
    let first = |(path, at): &(&OsString, &Entry)| wanted.get(&at.id) == Some(*path);
    for (path, at) in listed.iter().filter(first) {
        let file: &Path = path.as_ref();
        let now = pinned(file)?.metadata().map_err(unread(path))?;
        if id(&now) != at.id {
            return Err(unread(path)(OTHER));
        }
        let dir = pinned(file.parent().unwrap_or(root))?;
        let open = stores::path_of(&dir).join(file.file_name().unwrap_or_default());
        let lease = (fns.sole)(&open).map_err(|error| refused(path, error))?;
        let lease = lease.ok_or("it took no lease").map_err(unread(path))?;
        if id(&lease.metadata().map_err(unread(path))?) != at.id {
            return Err(unread(path)(OTHER));
        }
        leases.push((path, lease));
    }
    let stand = || {
        for (path, lease) in &leases {
            if !(fns.leased)(lease).map_err(unread(path))? {
                return Err(refused(path, ErrorKind::WouldBlock.into()));
            }
        }
        Ok(())
    };
    stand()?;
    // A kernel can miss a read-only open that meets the first lease of an inode. The second ask meets that open.
    for (path, lease) in &leases {
        tod_host_os::cache::again(lease).map_err(|error| refused(path, error))?;
    }
    let again = entries(root, fns, &pinned)?;
    unmounted()?;
    // The argument still has to lead to the two locked directories.
    let leads = fs::canonicalize(&asked).is_ok_and(|now| now == *here) && own.stands(&at);
    if again != listed || !leads || at.is_symlink() || !start.stands(dir) {
        let changed = listed.iter().zip(&again).find(|(was, now)| was != now);
        let changed = changed.map_or(root.as_ref(), |(_, (path, _))| path.as_os_str());
        return Err(unread(changed)("an entry changed under the word"));
    }
    stand()
}

fn unread<E: Display>(path: &(impl AsRef<OsStr> + ?Sized)) -> impl FnOnce(E) -> Met {
    move |why| Met::Unread(format!("{}: {why}", shown(path)))
}

fn id(at: &Metadata) -> Id {
    (at.dev(), at.ino())
}

/// `mount_point` reads field 5 of a line of `mountinfo`. The kernel writes some bytes there as `\` and three octal
/// digits. A line that ends ahead of the three fields behind its `-` yields `None`.
fn mount_point(line: &[u8]) -> Option<PathBuf> {
    let mut fields = line.split(|byte| *byte == b' ');
    let field = fields.nth(4)?;
    fields.skip_while(|field| *field != b"-").nth(3)?;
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
            let at = open.metadata().map_err(unread(&path))?;
            if !at.is_dir() || (at.ctime(), at.ctime_nsec()) < tick {
                break at;
            }
            looks.next().ok_or(YOUNG).map_err(unread(&path))?;
            (fns.pause)(std::time::Duration::from_millis(1));
        };
        if at.is_dir() {
            for name in fs::read_dir(stores::path_of(&open)).map_err(unread(&path))? {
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
    let status = fs::read_to_string(proc.join("self/status"));
    if !status.is_ok_and(|status| own_table(&status)) {
        return "unseen: 1 lists did not read\n".to_owned();
    }
    let numbers: BTreeSet<u64> = wanted.keys().map(|(_, number)| *number).collect();
    let (mut found, mut unread) = (BTreeMap::new(), 0);
    for (pid, process) in numbered(proc, &mut unread) {
        for (_, thread) in numbered(&process.join("task"), &mut unread) {
            let opens = numbered(&thread.join("fd"), &mut unread);
            let whole = unread + 1;
            for (number, open) in opens {
                // `fdinfo` gives the inode number, so the filesystem of a file with another number is not asked.
                let info = fs::read_to_string(thread.join(format!("fdinfo/{number}")));
                let info = info.unwrap_or_default();
                let mut lines = info.lines().filter_map(|line| line.strip_prefix("ino:"));
                let number = lines.find_map(|number| number.trim().parse().ok());
                // The link of a descriptor from `O_PATH` holds neither its read bit nor its write bit.
                let link = fs::symlink_metadata(&open).map(|link| link.mode() & 0o600);
                if matches!(link, Ok(0)) || number.is_some_and(|number| !numbers.contains(&number))
                {
                    continue;
                }
                match link.and_then(|_| Ok(id(&fs::metadata(&open)?))) {
                    Ok(id) if wanted.contains_key(&id) => {
                        found.entry(pid).or_insert_with(|| shown(&wanted[&id]));
                    }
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

fn numbered(dir: &Path, unread: &mut usize) -> Vec<(u32, PathBuf)> {
    let names = fs::read_dir(dir).and_then(Iterator::collect::<io::Result<Vec<_>>>);
    *unread += usize::from(names.as_ref().is_err_and(|error| !gone(error)));
    let number = |path: PathBuf| Some((path.file_name()?.to_str()?.parse().ok()?, path));
    let names = names.unwrap_or_default().into_iter();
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
