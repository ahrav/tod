use std::fs::{self, DirBuilder, File, OpenOptions, Permissions};
use std::io::{ErrorKind, Read, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

use crate::{Durability, FsBlobStore, OpenError};

/// The marker's file name in the root.
pub const MARKER: &str = "LAYOUT";

pub(crate) const OWNER_DIR: u32 = 0o700;
pub(crate) const OWNER_FILE: u32 = 0o600;
const MARKER_BOUND: u64 = 64;

impl FsBlobStore {
    /// "The marker" in `docs/DECISIONS.md` describes `create`'s steps and sync points.
    ///
    /// # Errors
    ///
    /// `create` returns `PathExists` or `Failed` on error.
    pub fn create(root: &Path, durability: Durability) -> Result<Self, OpenError> {
        let root = absolute(root)?;
        let made = match DirBuilder::new().mode(OWNER_DIR).create(&root) {
            Ok(()) => true,
            Err(error) if error.kind() == ErrorKind::AlreadyExists => {
                let empty = fs::symlink_metadata(&root).is_ok_and(|found| found.is_dir())
                    && fs::read_dir(&root)
                        .map_err(OpenError::io("read the root"))?
                        .next()
                        .is_none();
                if !empty {
                    return Err(OpenError::PathExists);
                }
                false
            }
            Err(error) => return Err(OpenError::io("make the root")(error)),
        };
        fs::set_permissions(&root, Permissions::from_mode(OWNER_DIR))
            .map_err(OpenError::io("set the root's mode"))?;
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(OWNER_FILE)
            .open(root.join(MARKER))
            .map_err(OpenError::io("create the marker"))?;
        file.set_permissions(Permissions::from_mode(OWNER_FILE))
            .map_err(OpenError::io("set the marker's mode"))?;
        file.write_all(marker(durability).as_bytes())
            .map_err(OpenError::io("write the marker"))?;
        file.sync_all().map_err(OpenError::io("sync the marker"))?;
        drop(file);
        sync_dir(&root).map_err(OpenError::io("sync the root"))?;
        if made {
            sync_dir(root.parent().unwrap_or(&root))
                .map_err(OpenError::io("sync the root's parent"))?;
        }
        Ok(Self::new(root, durability))
    }

    /// `open` reads the existing store's marker. A compartment's file opens at the first call that names the
    /// compartment.
    ///
    /// # Errors
    ///
    /// `NotDirectory`, `ModeBits`, `NoMarker`, `Marker`, `MarkerLayout`, `HashName` or `Failed`.
    pub fn open(root: &Path) -> Result<Self, OpenError> {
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
        let mut text = Vec::new();
        File::open(&path)
            .and_then(|file| file.take(MARKER_BOUND).read_to_end(&mut text))
            .map_err(OpenError::io("read the marker"))?;
        let durability = parse(&text)?;
        Ok(Self::new(root, durability))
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
    std::path::absolute(root).map_err(OpenError::io("resolve the root"))
}

pub(crate) fn sync_dir(dir: &Path) -> std::io::Result<()> {
    File::open(dir)?.sync_all()
}
