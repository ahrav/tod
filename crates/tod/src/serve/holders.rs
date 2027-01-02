use std::collections::BTreeMap;
use std::ffi::{OsStr, OsString};
use std::fmt::Display;
use std::fs::{self, File, FileType, Metadata};
use std::io::{self, Write};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use super::host::{HostFns, XFS};
use crate::stores::{self, Unlocked};

const KIND: &str = "it is neither a file nor a directory";
const OTHER: &str = "the open met another file than the listing";

/// `Id` holds the device and the inode number.
type Id = (u64, u64);
/// `Wanted` maps each inode to the first of its listed paths in byte order.
type Wanted = BTreeMap<Id, OsString>;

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
/// the procfs that it reads.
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
    let mut asked = stores::resolve(root).map_err(unread(root))?;
    if asked.file_name().is_none() {
        asked = fs::canonicalize(root).map_err(unread(root))?;
    }
    let parts = asked.parent().zip(asked.file_name());
    let (dir, name) = parts.ok_or("no parent").map_err(unread(root))?;
    let above = &fs::canonicalize(dir).map_err(unread(root))?;
    let root = &above.join(name);
    let mut lock = |at: &Path, dir: &Path| {
        let found = fs::metadata(at).map_err(unread(dir))?;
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

    if (fns.file_system)(&beneath).as_deref() != Some(XFS) {
        return Err(unread(root)("it stands on no local XFS filesystem"));
    }
    let unmounted = || {
        let here = fs::read_link(own.path()).map_err(unread(root))?;
        let table = proc.join("self/mountinfo");
        let table = fs::read(&table).map_err(unread(&table))?;
        let lines = table.trim_ascii_end().split(|byte| *byte == b'\n');
        let mut mounts = lines.map(|line| mount_point(line).unwrap_or(here.clone()));
        let mount = mounts.find(|mount| mount.starts_with(&here));
        mount.map_or(Ok(()), |at| Err(unread(&at)("a mount stands there")))
    };
    unmounted()?;
    let switch = proc.join("sys/fs/leases-enable");
    let set = fs::read(&switch).map_err(unread(&switch))?;
    if set.trim_ascii() != b"1" {
        return Err(unread(&switch)("the kernel grants no lease"));
    }

    // `inside` reaches an entry through the descriptor of the locked directory.
    let inside = |path: &Path| own.path().join(path.strip_prefix(root).unwrap_or(path));
    let listed = entries(root, &inside)?;
    wanted.clear();
    for (path, at) in &listed {
        if at.kind.is_file() {
            wanted.entry(at.id).or_insert(path.clone());
        } else if !at.kind.is_dir() {
            return Err(unread(path)(KIND));
        }
    }
    let mut leases: Vec<(&OsString, File)> = Vec::new();
    let first = |(path, at): &(&OsString, &Entry)| wanted.get(&at.id) == Some(*path);
    for (path, at) in listed.iter().filter(first) {
        let open = inside(path.as_ref());
        let lease = (fns.sole)(&open).map_err(|_| match fs::symlink_metadata(&open) {
            Ok(now) if id(&now) == at.id => Met::Held(shown(path)),
            _ => unread(path)(OTHER),
        })?;
        let lease = lease.ok_or("it took no lease").map_err(unread(path))?;
        if id(&lease.metadata().map_err(unread(path))?) != at.id {
            return Err(unread(path)(OTHER));
        }
        leases.push((path, lease));
    }
    for (path, lease) in &leases {
        if !(fns.leased)(lease).map_err(unread(path))? {
            return Err(Met::Held(shown(path)));
        }
    }
    let again = entries(root, &inside)?;
    unmounted()?;
    // The argument still has to lead to the two locked directories.
    let locked = listed[root.as_os_str()].id;
    let named = fs::symlink_metadata(dir.join(name)).is_ok_and(|now| id(&now) == locked);
    if again != listed || !named || !start.stands(dir) {
        let changed = listed.iter().zip(&again).find(|(was, now)| was != now);
        let changed = changed.map_or(root.as_ref(), |(_, (path, _))| path.as_os_str());
        return Err(unread(changed)("an entry changed under the word"));
    }
    Ok(())
}

fn unread<E: Display>(path: &(impl AsRef<OsStr> + ?Sized)) -> impl FnOnce(E) -> Met {
    move |why| Met::Unread(format!("{}: {why}", shown(path)))
}

fn id(at: &Metadata) -> Id {
    (at.dev(), at.ino())
}

/// `mount_point` reads field 5 of a line of `mountinfo`. The kernel writes some bytes there as `\` and three octal
/// digits.
fn mount_point(line: &[u8]) -> Option<PathBuf> {
    let field = line.split(|byte| *byte == b' ').nth(4)?;
    let mut parts = field.split(|byte| *byte == b'\\');
    let mut path = parts.next()?.to_vec();
    for part in parts {
        let (octal, rest) = part.split_at_checked(3)?;
        path.push(u8::from_str_radix(str::from_utf8(octal).ok()?, 8).ok()?);
        path.extend(rest);
    }
    Some(OsString::from_vec(path).into())
}

fn entries(
    root: &Path,
    inside: &dyn Fn(&Path) -> PathBuf,
) -> Result<BTreeMap<OsString, Entry>, Met> {
    let (mut found, mut left) = (BTreeMap::new(), vec![root.to_owned()]);
    while let Some(path) = left.pop() {
        let at = fs::symlink_metadata(inside(&path)).map_err(unread(&path))?;
        if at.is_dir() {
            for name in fs::read_dir(inside(&path)).map_err(unread(&path))? {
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

/// `named` reads the list of each thread. The list of a process reads empty behind the end of its first thread.
fn named(proc: &Path, wanted: &Wanted) -> String {
    let (mut found, mut unread) = (BTreeMap::new(), 0);
    for (pid, process) in numbered(proc, &mut unread) {
        for (_, thread) in numbered(&process.join("task"), &mut unread) {
            let opens = numbered(&thread.join("fd"), &mut unread);
            let whole = unread + 1;
            for (_, open) in opens {
                // The link of a descriptor from `O_PATH` holds neither its read bit nor its write bit.
                let link = fs::symlink_metadata(&open).map(|link| link.mode() & 0o600);
                match link.and_then(|uses| Ok((uses, id(&fs::metadata(&open)?)))) {
                    Ok((1.., id)) if wanted.contains_key(&id) => {
                        found.entry(pid).or_insert(shown(&wanted[&id]));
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
