//! A destination over one directory: one file a write, named by its operation id.
//!
//! A write's file is `<64 hex digits of the operation id>.write`. A delivery writes the whole file under a
//! private name and then links it to the write's name, which the file system refuses where that name exists,
//! so the first link is the id's one write for every handle and process on the directory.
//!
//! The file holds four lines and then the payload's bytes:
//!
//! ```text
//! destination-dir 1
//! to <the destination text's bytes in lowercase hex>
//! receipt <the receipt>
//! payload <the payload's length in bytes, decimal>
//! ```
//!
//! The receipt is `write-<64 hex digits of the operation id>`.

use std::fs::{self, File};
use std::io::{self, BufRead, BufReader, ErrorKind, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use tod_core::port_error::{PortError, PortErrorKind};
use tod_core::ports::destination::Destination;
use tod_core::records::{DestinationId, Operation, OperationId, Receipt};

#[cfg(feature = "mutants")]
pub mod broken;
pub mod compare;
pub mod further;
pub mod reopening;
pub mod scratch;
pub mod sequence;

pub const MAGIC: &str = "destination-dir 1";
pub const WRITE_SUFFIX: &str = ".write";
/// `create` writes this file. A directory that lacks it is another directory than the store's, such as the
/// mount point of an absent file system, and every call on it answers `Unavailable`.
pub const MARKER: &str = ".destination-dir";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Durability {
    /// Delivery syncs the file before linking it and syncs the directory before returning the receipt.
    Full,
    /// Delivery leaves file and directory flushing to the operating system.
    None,
}

static HANDLES: AtomicU64 = AtomicU64::new(0);

/// Handles opened on the same directory share one destination store.
#[derive(Debug)]
pub struct DirDestination {
    root: PathBuf,
    durability: Durability,
    handle: u64,
    next: AtomicU64,
}

impl DirDestination {
    /// `create` returns an error if `root` already exists.
    pub fn create(root: &Path, durability: Durability) -> io::Result<Self> {
        fs::create_dir(root)?;
        fs::write(root.join(MARKER), format!("{MAGIC}\n"))?;
        if durability == Durability::Full {
            File::open(root.join(MARKER))?.sync_all()?;
            File::open(root)?.sync_all()?;
            if let Some(parent) = root
                .parent()
                .filter(|parent| !parent.as_os_str().is_empty())
            {
                File::open(parent)?.sync_all()?;
            }
        }
        Ok(Self::handle(root, durability))
    }

    pub fn open(root: &Path, durability: Durability) -> io::Result<Self> {
        if !fs::metadata(root)?.is_dir() {
            return Err(io::Error::new(
                ErrorKind::NotADirectory,
                "the root is no directory",
            ));
        }
        standing(root)?;
        Ok(Self::handle(root, durability))
    }

    fn standing(&self) -> Result<(), PortError> {
        standing(&self.root).map_err(|error| {
            port(
                PortErrorKind::Unavailable,
                "read of the store's marker",
                &error,
            )
        })
    }

    fn handle(root: &Path, durability: Durability) -> Self {
        Self {
            root: root.to_owned(),
            durability,
            handle: HANDLES.fetch_add(1, Ordering::Relaxed),
            next: AtomicU64::new(0),
        }
    }

    #[must_use]
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// A name that this handle alone uses for a file in the making.
    pub(crate) fn private_path(&self) -> PathBuf {
        let count = self.next.fetch_add(1, Ordering::Relaxed);
        let name = format!(".making-{}-{}-{count}", std::process::id(), self.handle);
        self.root.join(name)
    }

    #[must_use]
    pub fn durability(&self) -> Durability {
        self.durability
    }

    pub(crate) fn sync_root(&self) -> io::Result<()> {
        match self.durability {
            Durability::Full => File::open(&self.root)?.sync_all(),
            Durability::None => Ok(()),
        }
    }

    /// Writes `bytes` under a private name and returns that name. A failed step removes the file.
    pub(crate) fn make(&self, bytes: &[u8]) -> io::Result<PathBuf> {
        let private = self.private_path();
        let written = (|| {
            let mut file = File::options()
                .write(true)
                .create_new(true)
                .open(&private)?;
            file.write_all(bytes)?;
            match self.durability {
                Durability::Full => file.sync_all(),
                Durability::None => Ok(()),
            }
        })();
        match written {
            Ok(()) => Ok(private),
            Err(error) => {
                let _ = fs::remove_file(&private);
                Err(error)
            }
        }
    }
}

#[must_use]
pub fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    let text = String::with_capacity(bytes.len() * 2);
    bytes.iter().fold(text, |mut text, byte| {
        let _ = write!(text, "{byte:02x}");
        text
    })
}

#[must_use]
pub fn write_path(root: &Path, id: OperationId) -> PathBuf {
    root.join(format!("{}{WRITE_SUFFIX}", hex(id.as_bytes())))
}

#[must_use]
pub fn receipt_of(id: OperationId) -> Receipt {
    Receipt::new(&format!("write-{}", hex(id.as_bytes()))).expect("70 bytes are a valid receipt")
}

/// The bytes of a write's file: the four lines and the payload.
#[must_use]
pub fn encode(to: &DestinationId, receipt: &Receipt, payload: &[u8]) -> Vec<u8> {
    let head = format!(
        "{MAGIC}\nto {}\nreceipt {}\npayload {}\n",
        hex(to.as_str().as_bytes()),
        receipt.as_str(),
        payload.len()
    );
    [head.as_bytes(), payload].concat()
}

/// What a write's file states ahead of its payload, with the byte length of those four lines.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Head {
    /// The destination text's bytes in hex.
    pub to: String,
    pub receipt: Receipt,
    pub payload: u64,
    pub lines: u64,
}

fn standing(root: &Path) -> io::Result<()> {
    if fs::read(root.join(MARKER))? == format!("{MAGIC}\n").as_bytes() {
        Ok(())
    } else {
        Err(invalid("the directory holds another marker"))
    }
}

fn invalid(what: &str) -> io::Error {
    io::Error::new(ErrorKind::InvalidData, what.to_owned())
}

/// Reads the four lines from the file's start. A file of another form is `InvalidData`.
pub fn read_head(file: &mut impl BufRead) -> io::Result<Head> {
    let mut lines = 0;
    let mut line = |label: &str| -> io::Result<String> {
        let mut text = String::new();
        // The longest line holds a label, a receipt of 1,024 bytes and the line end.
        let read = file.by_ref().take(2048).read_line(&mut text)?;
        lines += read as u64;
        let body = text
            .strip_suffix('\n')
            .ok_or_else(|| invalid("a line of the head has no end"))?;
        let rest = body
            .strip_prefix(label)
            .ok_or_else(|| invalid("a line of the head has another label"))?;
        Ok(rest.to_owned())
    };
    if !line(MAGIC)?.is_empty() {
        return Err(invalid("another first line"));
    }
    let to = line("to ")?;
    let receipt = Receipt::new(&line("receipt ")?).map_err(|_| invalid("no valid receipt"))?;
    let payload = line("payload ")?
        .parse::<u64>()
        .map_err(|_| invalid("no payload length"))?;
    Ok(Head {
        to,
        receipt,
        payload,
        lines,
    })
}

/// The head of the write at `path`, or `None` where the directory holds no such file. A file whose length
/// differs from the length its head states is `InvalidData`.
pub fn head_at(path: &Path) -> io::Result<Option<Head>> {
    let file = match File::open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error),
    };
    let length = file.metadata()?.len();
    let head = read_head(&mut BufReader::new(file))?;
    if head.lines.checked_add(head.payload) != Some(length) {
        return Err(invalid(
            "the file's length is not the length its head states",
        ));
    }
    Ok(Some(head))
}

/// The payload of the write's file at `path`.
pub fn payload_at(path: &Path) -> io::Result<Vec<u8>> {
    let bytes = fs::read(path)?;
    let mut rest = bytes.as_slice();
    let head = read_head(&mut rest)?;
    if rest.len() as u64 != head.payload {
        return Err(invalid(
            "the file's length is not the length its head states",
        ));
    }
    Ok(rest.to_vec())
}

/// The payload of each file under `root` whose name opens with `prefix`, in the order of the names.
pub fn held_with(root: &Path, prefix: &str) -> io::Result<Vec<Vec<u8>>> {
    let mut names = Vec::new();
    for entry in fs::read_dir(root)? {
        let name = entry?.file_name();
        if name.to_str().is_some_and(|name| name.starts_with(prefix)) {
            names.push(name);
        }
    }
    names.sort();
    let mut payloads = Vec::with_capacity(names.len());
    for name in names {
        match payload_at(&root.join(name)) {
            Ok(payload) => payloads.push(payload),
            // A file that left the directory since the listing holds no write.
            Err(error) if error.kind() == ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
    }
    Ok(payloads)
}

/// The payloads the directory holds for `id`. The suites' `observe` reads the directory through this
/// function, outside the trait.
pub fn held(root: &Path, id: OperationId) -> io::Result<Vec<Vec<u8>>> {
    held_with(root, &hex(id.as_bytes()))
}

pub(crate) fn port(kind: PortErrorKind, step: &str, error: &io::Error) -> PortError {
    PortError::new(kind, &format!("{step}: {error}"))
}

/// A file of another form answers `OutcomeUnknown`, every other failed read `Unavailable`.
pub(crate) fn found(path: &Path) -> Result<Option<Head>, PortError> {
    head_at(path).map_err(|error| match error.kind() {
        ErrorKind::InvalidData => port(PortErrorKind::OutcomeUnknown, "the write's file", &error),
        _ => port(
            PortErrorKind::Unavailable,
            "read of the write's file",
            &error,
        ),
    })
}

impl Destination for DirDestination {
    fn deliver(&self, operation: &Operation, payload: &[u8]) -> Result<Receipt, PortError> {
        let unavailable = |step: &'static str| {
            move |error: io::Error| port(PortErrorKind::Unavailable, step, &error)
        };
        let path = write_path(&self.root, operation.id);
        if let Some(head) = found(&path)? {
            self.sync_root()
                .map_err(unavailable("sync of the directory of a found write"))?;
            return Ok(head.receipt);
        }
        self.standing()?;
        let receipt = receipt_of(operation.id);
        let bytes = encode(&operation.destination, &receipt, payload);
        let private = self
            .make(&bytes)
            .map_err(unavailable("write of the private file"))?;
        let linked = fs::hard_link(&private, &path);
        let _ = fs::remove_file(&private);
        match linked {
            Ok(()) => {
                let unknown = |error| {
                    port(
                        PortErrorKind::OutcomeUnknown,
                        "sync of the directory of a new write",
                        &error,
                    )
                };
                self.sync_root().map_err(unknown)?;
                Ok(receipt)
            }
            Err(error) if error.kind() == ErrorKind::AlreadyExists => {
                let gone = || {
                    PortError::new(
                        PortErrorKind::Unavailable,
                        "the id's write left the directory",
                    )
                };
                let head = found(&path)?.ok_or_else(gone)?;
                self.sync_root()
                    .map_err(unavailable("sync of the directory of a found write"))?;
                Ok(head.receipt)
            }
            Err(error) => Err(port(
                PortErrorKind::Unavailable,
                "link of the write",
                &error,
            )),
        }
    }

    fn lookup(&self, operation: &Operation) -> Result<Option<Receipt>, PortError> {
        match found(&write_path(&self.root, operation.id))? {
            Some(head) => Ok(Some(head.receipt)),
            None => self.standing().map(|()| None),
        }
    }
}
