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

/// `Id` holds the device and the inode number.
type Id = (u64, u64);
/// `Wanted` maps each inode to the first of its listed paths in byte order.
type Wanted = BTreeMap<Id, OsString>;

#[derive(PartialEq, Eq)]
struct Entry {
    id: Id,
    kind: FileType,
    /// A directory's time of modification, which moves with each name that comes or goes.
    changed: Option<(i64, i64)>,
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
    let root = &fs::canonicalize(root).map_err(unread(root))?;
    let above = root.parent().ok_or("no parent").map_err(unread(root))?;
    let mut lock = |dir: &Path| {
        let at = fs::metadata(dir).map_err(unread(dir))?;
        *wanted = Wanted::from([(id(&at), dir.into())]);
        stores::lock(dir).map_err(|unlocked| match unlocked {
            Unlocked::Held => Met::Held(shown(dir)),
            Unlocked::Failed(kind) => unread(dir)(kind),
        })
    };
    // Rust drops `leases`, `own` and `_start` in this order, so both locks stand until the last lease is closed.
    let _start = lock(above)?;
    let own = lock(root)?;

    if (fns.file_system)(root).as_deref() != Some(XFS) {
        return Err(unread(root)("it stands on no local XFS filesystem"));
    }
    let table = proc.join("self/mountinfo");
    let table = fs::read(&table).map_err(unread(&table))?;
    let lines = table.trim_ascii_end().split(|byte| *byte == b'\n');
    let mut mounts = lines.map(|line| mount_point(line).unwrap_or(root.clone()));
    if let Some(mount) = mounts.find(|mount| mount.starts_with(root)) {
        return Err(unread(&mount)("a mount stands there"));
    }
    tod_host_os::dumps::raise_files().map_err(unread(root))?;

    let listed = entries(root)?;
    wanted.clear();
    for (path, at) in &listed {
        if at.kind.is_file() {
            wanted.entry(at.id).or_insert(path.clone());
        } else if !at.kind.is_dir() {
            return Err(unread(path)("it is neither a file nor a directory"));
        }
    }
    let mut leases: Vec<(&OsString, File)> = Vec::new();
    let first = |(path, at): &(&OsString, &Entry)| wanted.get(&at.id) == Some(*path);
    for (path, at) in listed.iter().filter(first) {
        let lease = (fns.sole)(path.as_ref()).map_err(|_| Met::Held(shown(path)))?;
        let lease = lease.ok_or("it took no lease").map_err(unread(path))?;
        if id(&lease.metadata().map_err(unread(path))?) != at.id {
            return Err(unread(path)("the open met another file than the listing"));
        }
        leases.push((path, lease));
    }
    for (path, lease) in &leases {
        if !(fns.leased)(lease).map_err(unread(path))? {
            return Err(Met::Held(shown(path)));
        }
    }
    let again = entries(root)?;
    if again != listed || !own.stands(root) {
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

fn entries(root: &Path) -> Result<BTreeMap<OsString, Entry>, Met> {
    let (mut found, mut left) = (BTreeMap::new(), vec![root.to_owned()]);
    while let Some(path) = left.pop() {
        let at = fs::symlink_metadata(&path).map_err(unread(&path))?;
        if at.is_dir() {
            for name in fs::read_dir(&path).map_err(unread(&path))? {
                left.push(name.map_err(unread(&path))?.path());
            }
        }
        let changed = at.is_dir().then(|| (at.mtime(), at.mtime_nsec()));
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
        b' '..=b'~' => char::from(*byte).to_string(),
        _ => format!("\\x{byte:02x}"),
    };
    path.as_ref().as_bytes().iter().map(byte).collect()
}
