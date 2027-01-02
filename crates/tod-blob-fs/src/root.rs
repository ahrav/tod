use std::fs::{self, DirBuilder, File, OpenOptions, Permissions};
use std::io::{ErrorKind, Read, Write};
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

use crate::error::Fault;
use crate::{Durability, FsBlobStore, OpenError};

pub(crate) const MARKER: &str = "LAYOUT";
const PRIVATE_MARKER: &str = ".new-LAYOUT";

pub(crate) const OWNER_DIR: u32 = 0o700;
pub(crate) const OWNER_FILE: u32 = 0o600;
const MARKER_BOUND: u64 = 64;
const ROOT_SYNC: &str = "sync the root";

/// The function that opens a directory's handle.
pub(crate) type OpenDir<'a> = &'a dyn Fn(&Path) -> std::io::Result<File>;
/// The function that syncs a directory's handle.
pub(crate) type SyncDir<'a> = &'a dyn Fn(&File) -> std::io::Result<()>;

impl FsBlobStore {
    /// `create` accepts an absent path or an empty directory, and gives the root mode 0700. It syncs the
    /// root's parent, writes the marker under the private name `.new-LAYOUT` and syncs it, links it to
    /// `LAYOUT`, removes the private name and syncs the root, so a root that holds `LAYOUT` has its marker's
    /// bytes and its own entry behind a completed sync. "The marker" in `docs/decisions/` gives the reasons.
    /// The parent's handle opens before the root is made, where the parent's path, links followed, names a
    /// directory, and the root's once its mode is set; the store keeps the root's handle. The crate's section
    /// "Order for callers" states which error a directory handle's sync reports.
    ///
    /// # Errors
    ///
    /// `PathExists` for a path that holds anything but an empty directory, and for a create that loses a
    /// race for the marker; `Failed` with the step that failed. A handle that cannot be opened is answered at its
    /// sync's step with the open's class and code. What a failed call leaves depends on the step: up to the
    /// parent sync, the root it made or was given; from the private marker to the link, the private name, which
    /// `open` refuses with `NoMarker` and a retry with `PathExists`; after the link, a root that `open` accepts
    /// whose marker entry a power loss can still erase. After a failed sync the caller follows the duty of the
    /// crate's section "Order for callers".
    pub fn create(root: &Path, durability: Durability) -> Result<Self, OpenError> {
        Self::make(
            root,
            durability,
            &|path: &Path| File::open(path),
            &File::sync_all,
        )
    }

    /// `make` runs `create` with the functions that open a directory's handle and sync a handle as arguments,
    /// so the unit tests reach each open and each sync.
    pub(crate) fn make(
        root: &Path,
        durability: Durability,
        open: OpenDir<'_>,
        sync: SyncDir<'_>,
    ) -> Result<Self, OpenError> {
        let root = absolute(root)?;
        let above = directory(root.parent().unwrap_or(&root), open);
        match DirBuilder::new().mode(OWNER_DIR).create(&root) {
            Ok(()) => {}
            Err(error) if error.kind() == ErrorKind::AlreadyExists => {
                let empty = fs::symlink_metadata(&root).is_ok_and(|found| found.is_dir())
                    && fs::read_dir(&root)
                        .map_err(OpenError::io("read the root"))?
                        .next()
                        .is_none();
                if !empty {
                    return Err(OpenError::PathExists);
                }
            }
            Err(error) => return Err(OpenError::io("make the root")(error)),
        }
        fs::set_permissions(&root, Permissions::from_mode(OWNER_DIR))
            .map_err(OpenError::io("set the root's mode"))?;
        let held = open(&root);
        above
            .and_then(|handle| sync(&handle))
            .map_err(OpenError::io("sync the root's parent"))?;
        let private = root.join(PRIVATE_MARKER);
        let mut file = match OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(OWNER_FILE)
            .open(&private)
        {
            Err(error) if error.kind() == ErrorKind::AlreadyExists => {
                return Err(OpenError::PathExists);
            }
            opened => opened.map_err(OpenError::io("create the marker"))?,
        };
        file.set_permissions(Permissions::from_mode(OWNER_FILE))
            .map_err(OpenError::io("set the marker's mode"))?;
        file.write_all(marker(durability).as_bytes())
            .map_err(OpenError::io("write the marker"))?;
        file.sync_all().map_err(OpenError::io("sync the marker"))?;
        drop(file);
        match fs::hard_link(&private, root.join(MARKER)) {
            Err(error) if error.kind() == ErrorKind::AlreadyExists => {
                fs::remove_file(&private)
                    .map_err(OpenError::io("remove the marker's private name"))?;
                return Err(OpenError::PathExists);
            }
            linked => linked.map_err(OpenError::io("publish the marker"))?,
        }
        fs::remove_file(&private).map_err(OpenError::io("remove the marker's private name"))?;
        let handle = held
            .and_then(|handle| sync(&handle).map(|()| handle))
            .map_err(OpenError::io(ROOT_SYNC))?;
        Ok(Self::new(root, durability, Ok(handle)))
    }

    /// `open` reads the existing store's marker and runs no sync. It opens the root's handle behind its checks
    /// of the root's kind and mode and before it reads the marker, and keeps it for each compartment's first
    /// put; where that open fails, `open` still returns the store, and the first put that needs the root's sync
    /// answers the open's fault at the step "sync the root". A compartment's file opens at the first
    /// call that names the compartment. A path with a trailing slash names the same entry as without it.
    /// A restore copies one snapshot into a new directory, places the marker last and closes every
    /// descriptor it opened on a restored file before any connection opens that file; under
    /// [`Durability::Full`] it syncs the restored files, any log beside them and the root, then syncs the
    /// marker under a private name, renames it into place last and syncs the root again, with no marker where
    /// a sync failed before the rename, all before any connection opens a restored file, `open`'s included, as
    /// the crate's restore paragraph states.
    ///
    /// # Errors
    ///
    /// `NotDirectory`, `ModeBits`, `NoMarker`, `Marker`, `MarkerLayout`, `HashName` or `Failed`.
    pub fn open(root: &Path) -> Result<Self, OpenError> {
        Self::enter(root, &|path: &Path| File::open(path))
    }

    /// `enter` runs `open` with the function that opens the root's handle as an argument, so the unit tests
    /// reach a failed open.
    pub(crate) fn enter(root: &Path, open: OpenDir<'_>) -> Result<Self, OpenError> {
        let root = absolute(root)?;
        let directory = match fs::symlink_metadata(&root) {
            Ok(found) if found.is_dir() => found,
            Ok(_) => return Err(OpenError::NotDirectory),
            Err(error)
                if matches!(error.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory) =>
            {
                return Err(OpenError::NotDirectory);
            }
            Err(error) => return Err(OpenError::io("read the root's metadata")(error)),
        };
        if directory.permissions().mode() & 0o077 != 0 {
            return Err(OpenError::ModeBits);
        }
        let handle = open(&root).map_err(|error| Fault::io(ROOT_SYNC, &error));
        let path = root.join(MARKER);
        let found = match fs::symlink_metadata(&path) {
            Ok(found) if found.is_file() => found,
            Ok(_) => return Err(OpenError::Marker),
            Err(error) if error.kind() == ErrorKind::NotFound => return Err(OpenError::NoMarker),
            Err(error) => return Err(OpenError::io("read the marker's metadata")(error)),
        };
        if found.permissions().mode() & 0o077 != 0 {
            return Err(OpenError::ModeBits);
        }
        let file = File::open(&path).map_err(OpenError::io("read the marker"))?;
        let opened = file.metadata().map_err(OpenError::io("read the marker"))?;
        if (opened.dev(), opened.ino()) != (found.dev(), found.ino()) {
            return Err(OpenError::Marker);
        }
        let mut text = Vec::new();
        file.take(MARKER_BOUND)
            .read_to_end(&mut text)
            .map_err(OpenError::io("read the marker"))?;
        let durability = parse(&text)?;
        Ok(Self::new(root, durability, handle))
    }
}

fn marker(durability: Durability) -> String {
    let mode = match durability {
        Durability::Full => "full",
        Durability::NoSync => "nosync",
    };
    format!("tod-blob-fs\nlayout 1\nhash blake3\ndurability {mode}\n")
}

fn parse(text: &[u8]) -> Result<Durability, OpenError> {
    let text = std::str::from_utf8(text).map_err(|_| OpenError::Marker)?;
    let mut lines = text.split_inclusive('\n');
    let mut line = |key: &str| {
        lines
            .next()
            .and_then(|line| line.strip_suffix('\n')?.strip_prefix(key))
            .ok_or(OpenError::Marker)
    };
    if !line("tod-blob-fs")?.is_empty() {
        return Err(OpenError::Marker);
    }
    let layout = line("layout ")?;
    if layout != "1" {
        return Err(match layout.parse() {
            Ok(found) if found != 1 && layout.bytes().all(|byte| byte.is_ascii_digit()) => {
                OpenError::MarkerLayout { found }
            }
            _ => OpenError::Marker,
        });
    }
    if line("hash ")? != "blake3" {
        return Err(OpenError::HashName);
    }
    let durability = match line("durability ")? {
        "full" => Durability::Full,
        "nosync" => Durability::NoSync,
        _ => return Err(OpenError::Marker),
    };
    if lines.next().is_some() {
        return Err(OpenError::Marker);
    }
    Ok(durability)
}

fn absolute(root: &Path) -> Result<PathBuf, OpenError> {
    let root = std::path::absolute(root).map_err(OpenError::io("resolve the root"))?;
    Ok(root.components().collect())
}

impl FsBlobStore {
    /// `sync_root` syncs the root's kept handle, or answers the fault of its failed open, and then compares the
    /// kept handle's device and inode with the entry at the root's path, no link followed: an absent path answers
    /// the lookup's error and another entry a fault of class other, each at "sync the root".
    pub(crate) fn sync_root(&self) -> Result<(), Fault> {
        let root = self.root_handle.as_ref().map_err(|&fault| fault)?;
        root.sync_all()
            .map_err(|error| Fault::io(ROOT_SYNC, &error))?;
        self.compare_root()
    }

    /// `compare_root` returns `Fault::other(ROOT_SYNC)` when the root path entry and the kept handle differ in device
    /// or inode.
    pub(crate) fn compare_root(&self) -> Result<(), Fault> {
        let root = self.root_handle.as_ref().map_err(|&fault| fault)?;
        let io = |error| Fault::io(ROOT_SYNC, &error);
        let (kept, found) = (
            root.metadata().map_err(io)?,
            fs::symlink_metadata(&self.root).map_err(io)?,
        );
        if (kept.dev(), kept.ino()) != (found.dev(), found.ino()) {
            return Err(Fault::other(ROOT_SYNC));
        }
        Ok(())
    }
}

/// `directory` opens the handle of `path` where `path`, links followed, names a directory. Where it names no
/// directory, `directory` answers an error of class I/O with code 0, and where its metadata cannot be read, that
/// read's error.
fn directory(path: &Path, open: OpenDir<'_>) -> std::io::Result<File> {
    if fs::metadata(path)?.is_dir() {
        open(path)
    } else {
        Err(ErrorKind::NotADirectory.into())
    }
}
