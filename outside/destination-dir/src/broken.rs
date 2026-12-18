//! Each `Fault` models a violation of a `Destination` requirement by the directory adapter.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock, PoisonError, TryLockError};

use tod_core::port_error::{PortError, PortErrorKind};
use tod_core::ports::destination::Destination;
use tod_core::records::{ContentHash, Operation, OperationId, OperationState, Receipt};

use crate::{DirDestination, Durability, Head, WRITE_SUFFIX, encode, found, hex, port, receipt_of};

/// Length-sensitive faults classify payloads larger than `LONG` bytes as long.
pub const LONG: usize = 65_536;

macro_rules! faults {
    ($($group:literal: $($name:ident = $what:literal;)+)+) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
        pub enum Fault {
            $($($name,)+)+
        }

        impl Fault {
            pub const ALL: &[(Fault, &str, &str)] = &[
                $($((Fault::$name, $group, $what),)+)+
            ];
        }
    };
}

faults! {
    "a destination holds at most one write for each operation id":
        SecondWriteOnRetry = "a delivery under a held id stores its payload in a second file and returns the held receipt";
        ReplacesOnRetry = "a delivery under a held id replaces the held payload";
        ReplacesWhenLonger = "a delivery under a held id replaces the held payload where its own is longer";
        ThirdDeliveryReplaces = "a handle's third delivery under one id replaces the held payload";
        StaleListSecondWrite = "a handle judges an id held from a list made at its open and its own deliveries, and stores a second file for an id that list lacks";
        KeyAddsTask = "the write's name holds the id and the record's task";
        KeyAddsPayloadHash = "the write's name holds the id and the record's payload hash";
    "every deliver under one id leaves that one held write, across callers, handles and overlapping calls":
        RacesReplace = "a delivery that found no write renames its file over the name, so the later of two overlapping deliveries replaces the earlier one's write";
        RacesReplaceAcrossHandles = "as RacesReplace, with the handle's mutex around each delivery, so two handles alone overlap";
        SecondWriteWhenLinkRefused = "a delivery whose link the file system refuses stores its payload in a second file";
    "every successful deliver under the id returns its receipt":
        RetryReturnsFreshReceipt = "a delivery under a held id returns a receipt of its own";
        LoserReturnsOwnReceipt = "a delivery whose link the file system refuses returns a receipt of its own";
        ReceiptNamesTheHandle = "each handle answers a receipt that ends with its own number";
        ReceiptFromCallPayload = "the receipt holds the hash of the payload the call or the record names";
        ReceiptFromRecordState = "the receipt holds the state of the record the call carries";
    "deliver writes payload under the operation id":
        CutsPayloadAt4096 = "the write holds the payload's first 4,096 bytes";
        LengthWrapsAt16Bits = "the write holds as many bytes as the payload's length modulo 65,536";
        EmptyPayloadHoldsNoWrite = "a delivery of no bytes returns its receipt and writes no file";
        StoresLossyText = "the write holds the payload as UTF-8 text with each other byte replaced";
        DropsLastLineEnd = "the write holds the payload less one line end at its end";
        InFlightAbsorbs = "a delivery that meets another delivery of the store in flight waits for it and returns its own receipt with no write, whatever id the other one has";
    "lookup returns the receipt of the write held under the operation id, or None when the id holds none":
        LookupFromOwnDeliveries = "lookup answers from the ids its own handle delivered";
        LookupListAtOpen = "lookup answers from a list made at the handle's open and its own deliveries";
        LookupRemembersNone = "a handle that answered None for an id answers None until it delivers under that id";
        LookupNoneForUnknownState = "lookup answers None for a record in state Unknown";
        LookupComparesPayloadHash = "lookup answers None where the record's payload hash is not the held payload's";
        LookupFindsAnyWriteOfTheDestination = "lookup answers Some where the directory holds any write to the record's destination";
        LookupNoneForLongWrite = "lookup answers None for a held write of more than 65,536 bytes";
        LookupNoneForEmptyWrite = "lookup answers None for a held write of no bytes";
        KeyAddsCreatedAt = "the write's name holds the id and the record's creation time";
        KeyIsFirstTwoBytes = "the write's name holds the id's first two bytes";
    "a store releases no write":
        KeepsTheNewest64 = "a delivery that brings the directory above 64 writes removes the oldest one";
        OpenRemovesWrites = "the open of a handle removes the directory's writes";
        DropRemovesOwnWrites = "the drop of a handle removes the writes it made";
    "Refused and Unavailable: the adapter knows the call took no effect":
        LongLandsThenRefused = "a delivery of more than 65,536 bytes stores its write and answers Refused";
        LongLandsThenUnavailable = "a delivery of more than 65,536 bytes stores its write and answers Unavailable";
        RetryWithOtherPayloadRefused = "a delivery under a held id whose payload is not the held one answers Refused";
    "adapter-defined: no sentence of the documents":
        EveryReceiptEqual = "every write's receipt is the text ok";
        RefusesEmptyPayload = "a delivery of no bytes answers Refused and stores nothing";
        RefusesLongPayload = "a delivery of more than 65,536 bytes answers Refused and stores nothing";
        KeyAddsDestination = "the write's name holds the id and the record's destination text";
}

#[derive(Debug, Default)]
struct Memory {
    /// The ids, in hex, of the writes listed at the handle's open and of the handle's own deliveries.
    known: HashSet<String>,
    own: HashSet<String>,
    nones: HashSet<String>,
    deliveries: HashMap<String, u32>,
    made: Vec<PathBuf>,
}

/// The directory destination with `fault` in its `deliver` and `lookup`. It makes no sync call.
#[derive(Debug)]
pub struct Broken {
    inner: DirDestination,
    fault: Fault,
    number: u64,
    memory: Mutex<Memory>,
    turn: Mutex<()>,
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// One mutex for each directory of this process, which `InFlightAbsorbs` holds through a delivery.
fn store_lock(root: &Path) -> Arc<Mutex<()>> {
    static STORES: OnceLock<Mutex<HashMap<PathBuf, Arc<Mutex<()>>>>> = OnceLock::new();
    let stores = STORES.get_or_init(Mutex::default);
    lock(stores).entry(root.to_owned()).or_default().clone()
}

fn writes(root: &Path) -> io::Result<Vec<PathBuf>> {
    let mut paths = Vec::new();
    for entry in fs::read_dir(root)? {
        let entry = entry?;
        if entry
            .file_name()
            .to_str()
            .is_some_and(|name| name.contains(WRITE_SUFFIX))
        {
            paths.push(entry.path());
        }
    }
    paths.sort();
    Ok(paths)
}

fn refused(what: &str) -> PortError {
    PortError::new(PortErrorKind::Refused, what)
}

fn own_receipt(label: &str, id: &str, nth: u32) -> Receipt {
    Receipt::new(&format!("{label}-{}-{nth}", &id[..16])).expect("a short text is a valid receipt")
}

impl Broken {
    pub fn create(root: &Path, fault: Fault) -> io::Result<Self> {
        Ok(Self::around(
            DirDestination::create(root, Durability::None)?,
            fault,
            HashSet::new(),
        ))
    }

    pub fn open(root: &Path, fault: Fault) -> io::Result<Self> {
        let inner = DirDestination::open(root, Durability::None)?;
        let mut known = HashSet::new();
        for path in writes(root)? {
            if fault == Fault::OpenRemovesWrites {
                fs::remove_file(&path)?;
            } else if let Some(name) = path.file_name().and_then(|name| name.to_str()) {
                known.insert(name.chars().take(64).collect());
            }
        }
        Ok(Self::around(inner, fault, known))
    }

    fn around(inner: DirDestination, fault: Fault, known: HashSet<String>) -> Self {
        static NUMBERS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let number = NUMBERS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let memory = Mutex::new(Memory {
            known,
            ..Memory::default()
        });
        Self {
            inner,
            fault,
            number,
            memory,
            turn: Mutex::new(()),
        }
    }

    /// The name of the file that holds the write of `operation`.
    fn name(&self, operation: &Operation) -> String {
        let id = hex(operation.id.as_bytes());
        let key = match self.fault {
            Fault::KeyAddsTask => format!("{id}-{}", hex(&operation.task.to_bytes())),
            Fault::KeyAddsPayloadHash => format!("{id}-{}", hex(operation.payload_hash.as_bytes())),
            Fault::KeyAddsCreatedAt => format!("{id}-{}", operation.created_at.as_millis()),
            Fault::KeyAddsDestination => {
                let to = hex(operation.destination.as_str().as_bytes());
                format!("{id}-{}", &to[..to.len().min(40)])
            }
            Fault::KeyIsFirstTwoBytes => id[..4].to_owned(),
            _ => id,
        };
        format!("{key}{WRITE_SUFFIX}")
    }

    fn stored(&self, payload: &[u8]) -> Vec<u8> {
        match self.fault {
            Fault::CutsPayloadAt4096 => payload[..payload.len().min(4096)].to_vec(),
            Fault::LengthWrapsAt16Bits => payload[..payload.len() % 65_536].to_vec(),
            Fault::StoresLossyText => String::from_utf8_lossy(payload).into_owned().into_bytes(),
            Fault::DropsLastLineEnd => {
                let cut = payload.strip_suffix(b"\n").unwrap_or(payload);
                cut.strip_suffix(b"\r").unwrap_or(cut).to_vec()
            }
            _ => payload.to_vec(),
        }
    }

    fn computes_receipts(&self) -> bool {
        use Fault::{
            EveryReceiptEqual, ReceiptFromCallPayload, ReceiptFromRecordState,
            ReceiptNamesTheHandle,
        };
        let computed = [
            ReceiptNamesTheHandle,
            ReceiptFromCallPayload,
            ReceiptFromRecordState,
            EveryReceiptEqual,
        ];
        computed.contains(&self.fault)
    }

    /// The receipt a new write of `operation` takes, from `hash` where the fault reads a payload hash.
    fn receipt(&self, operation: &Operation, hash: &ContentHash) -> Receipt {
        let id = hex(operation.id.as_bytes());
        let text = match self.fault {
            Fault::ReceiptNamesTheHandle => format!("write-{id}-h{}", self.number),
            Fault::ReceiptFromCallPayload => format!("write-{id}-{}", &hex(hash.as_bytes())[..16]),
            Fault::ReceiptFromRecordState => format!("write-{id}-{:?}", operation.state),
            Fault::EveryReceiptEqual => "ok".to_owned(),
            _ => return receipt_of(operation.id),
        };
        Receipt::new(&text).expect("a short text is a valid receipt")
    }

    /// The receipt a call answers for a held write whose file states `stored`.
    fn answer(&self, stored: Receipt, operation: &Operation, hash: &ContentHash) -> Receipt {
        if self.computes_receipts() {
            self.receipt(operation, hash)
        } else {
            stored
        }
    }

    fn unavailable(step: &'static str) -> impl Fn(io::Error) -> PortError {
        move |error| port(PortErrorKind::Unavailable, step, &error)
    }

    fn replace(&self, path: &Path, bytes: &[u8]) -> Result<(), PortError> {
        let private = self
            .inner
            .make(bytes)
            .map_err(Self::unavailable("write of the private file"))?;
        fs::rename(&private, path).map_err(Self::unavailable("rename over the write"))
    }

    /// Stores `bytes` in a second file whose name opens with the name of `path`.
    fn second(&self, path: &Path, bytes: &[u8]) -> Result<(), PortError> {
        let private = self
            .inner
            .make(bytes)
            .map_err(Self::unavailable("write of the private file"))?;
        let mut name = path.as_os_str().to_owned();
        name.push(".2");
        name.push(private.file_name().unwrap_or_default());
        fs::rename(&private, PathBuf::from(name))
            .map_err(Self::unavailable("rename to a second file"))
    }

    #[allow(clippy::too_many_arguments)]
    fn retried(
        &self,
        operation: &Operation,
        path: &Path,
        bytes: &dyn Fn() -> Vec<u8>,
        payload: &[u8],
        head: Head,
        nth: u32,
        hash: &ContentHash,
    ) -> Result<Receipt, PortError> {
        let id = hex(operation.id.as_bytes());
        match self.fault {
            Fault::SecondWriteOnRetry => self.second(path, &bytes())?,
            Fault::ReplacesOnRetry => self.replace(path, &bytes())?,
            Fault::ReplacesWhenLonger if payload.len() as u64 > head.payload => {
                self.replace(path, &bytes())?
            }
            Fault::ThirdDeliveryReplaces if nth == 3 => self.replace(path, &bytes())?,
            Fault::RetryReturnsFreshReceipt => return Ok(own_receipt("retry", &id, nth)),
            Fault::RetryWithOtherPayloadRefused => {
                let held =
                    crate::payload_at(path).map_err(Self::unavailable("read of the held write"))?;
                if held != payload {
                    return Err(refused("the id holds another payload"));
                }
            }
            _ => {}
        }
        Ok(self.answer(head.receipt, operation, hash))
    }

    fn delivered(
        &self,
        operation: &Operation,
        payload: &[u8],
        nth: u32,
    ) -> Result<Receipt, PortError> {
        let fault = self.fault;
        let root = self.inner.root();
        let id = hex(operation.id.as_bytes());
        let store = (fault == Fault::InFlightAbsorbs).then(|| store_lock(root));
        let _flight = match &store {
            Some(store) => match store.try_lock() {
                Ok(guard) => Some(guard),
                Err(TryLockError::Poisoned(poisoned)) => Some(poisoned.into_inner()),
                Err(TryLockError::WouldBlock) => {
                    drop(lock(store));
                    return Ok(receipt_of(operation.id));
                }
            },
            None => None,
        };
        match fault {
            Fault::EmptyPayloadHoldsNoWrite if payload.is_empty() => {
                return Ok(receipt_of(operation.id));
            }
            Fault::RefusesEmptyPayload if payload.is_empty() => {
                return Err(refused("a payload of no bytes"));
            }
            Fault::RefusesLongPayload if payload.len() > LONG => {
                return Err(refused("a long payload"));
            }
            _ => {}
        }
        let path = root.join(self.name(operation));
        let listed = fault != Fault::StaleListSecondWrite || lock(&self.memory).known.contains(&id);
        let held = if listed { found(&path)? } else { None };
        let hash = match fault {
            Fault::ReceiptFromCallPayload => ContentHash::of(payload),
            _ => operation.payload_hash,
        };
        let receipt = self.receipt(operation, &hash);
        let bytes = || encode(&operation.destination, &receipt, &self.stored(payload));
        if let Some(head) = held {
            return self.retried(operation, &path, &bytes, payload, head, nth, &hash);
        }
        let bytes = bytes();
        let private = self
            .inner
            .make(&bytes)
            .map_err(Self::unavailable("write of the private file"))?;
        let linked = if matches!(
            fault,
            Fault::RacesReplace | Fault::RacesReplaceAcrossHandles
        ) {
            fs::rename(&private, &path)
        } else {
            let linked = fs::hard_link(&private, &path);
            let _ = fs::remove_file(&private);
            linked
        };
        match linked {
            Ok(()) => {
                lock(&self.memory).made.push(path);
                match fault {
                    Fault::KeepsTheNewest64 => {
                        prune(root, 64).map_err(Self::unavailable("removal of a write"))?
                    }
                    Fault::LongLandsThenRefused if payload.len() > LONG => {
                        return Err(refused("a long payload"));
                    }
                    Fault::LongLandsThenUnavailable if payload.len() > LONG => {
                        return Err(PortError::new(PortErrorKind::Unavailable, "a long payload"));
                    }
                    _ => {}
                }
                Ok(receipt)
            }
            Err(error) if error.kind() == ErrorKind::AlreadyExists => {
                match fault {
                    Fault::SecondWriteWhenLinkRefused | Fault::StaleListSecondWrite => {
                        self.second(&path, &bytes)?
                    }
                    Fault::LoserReturnsOwnReceipt => return Ok(own_receipt("loser", &id, nth)),
                    _ => {}
                }
                let gone = || {
                    PortError::new(
                        PortErrorKind::Unavailable,
                        "the id's write left the directory",
                    )
                };
                let head = found(&path)?.ok_or_else(gone)?;
                Ok(self.answer(head.receipt, operation, &hash))
            }
            Err(error) => Err(port(
                PortErrorKind::Unavailable,
                "link of the write",
                &error,
            )),
        }
    }
}

/// Removes the oldest writes of `root`, by modification time and then by name, until `keep` are left.
fn prune(root: &Path, keep: usize) -> io::Result<()> {
    let mut aged = Vec::new();
    for path in writes(root)? {
        match fs::metadata(&path).and_then(|metadata| metadata.modified()) {
            Ok(modified) => aged.push((modified, path)),
            Err(error) if error.kind() == ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
    }
    aged.sort();
    let excess = aged.len().saturating_sub(keep);
    for (_, path) in aged.into_iter().take(excess) {
        match fs::remove_file(&path) {
            Err(error) if error.kind() != ErrorKind::NotFound => return Err(error),
            _ => {}
        }
    }
    Ok(())
}

/// Whether a write under `root` states the destination text `to`, in hex, in its head.
fn any_write_to(root: &Path, to: &str) -> io::Result<bool> {
    for path in writes(root)? {
        if crate::head_at(&path)?.is_some_and(|head| head.to == to) {
            return Ok(true);
        }
    }
    Ok(false)
}

impl Destination for Broken {
    fn deliver(&self, operation: &Operation, payload: &[u8]) -> Result<Receipt, PortError> {
        let _turn = (self.fault == Fault::RacesReplaceAcrossHandles).then(|| lock(&self.turn));
        let id = hex(operation.id.as_bytes());
        let nth = {
            let mut memory = lock(&self.memory);
            memory.nones.remove(&id);
            let count = memory.deliveries.entry(id.clone()).or_insert(0);
            *count += 1;
            *count
        };
        let answer = self.delivered(operation, payload, nth);
        if answer.is_ok() {
            let mut memory = lock(&self.memory);
            memory.known.insert(id.clone());
            memory.own.insert(id);
        }
        answer
    }

    fn lookup(&self, operation: &Operation) -> Result<Option<Receipt>, PortError> {
        let fault = self.fault;
        let root = self.inner.root();
        let id = hex(operation.id.as_bytes());
        {
            let memory = lock(&self.memory);
            match fault {
                Fault::LookupFromOwnDeliveries if !memory.own.contains(&id) => return Ok(None),
                Fault::LookupListAtOpen if !memory.known.contains(&id) => return Ok(None),
                Fault::LookupRemembersNone if memory.nones.contains(&id) => return Ok(None),
                _ => {}
            }
        }
        let read = Self::unavailable("read of the directory's writes");
        if fault == Fault::LookupNoneForUnknownState && operation.state == OperationState::Unknown {
            return Ok(None);
        }
        if fault == Fault::LookupFindsAnyWriteOfTheDestination
            && any_write_to(root, &hex(operation.destination.as_str().as_bytes())).map_err(&read)?
        {
            return Ok(Some(receipt_of(operation.id)));
        }
        let path = root.join(self.name(operation));
        let Some(head) = found(&path)? else {
            if fault == Fault::LookupRemembersNone {
                lock(&self.memory).nones.insert(id);
            }
            return Ok(None);
        };
        let missed = match fault {
            Fault::LookupComparesPayloadHash => {
                ContentHash::of(&crate::payload_at(&path).map_err(&read)?) != operation.payload_hash
            }
            Fault::LookupNoneForLongWrite => head.payload > LONG as u64,
            Fault::LookupNoneForEmptyWrite => head.payload == 0,
            _ => false,
        };
        Ok((!missed).then(|| self.answer(head.receipt, operation, &operation.payload_hash)))
    }
}

impl Drop for Broken {
    fn drop(&mut self) {
        if self.fault == Fault::DropRemovesOwnWrites {
            for path in &lock(&self.memory).made {
                let _ = fs::remove_file(path);
            }
        }
    }
}

/// The payloads a variant's directory holds for `id`: each file whose name opens with the variant's key of
/// `id`.
pub fn held_under(root: &Path, fault: Fault, id: OperationId) -> io::Result<Vec<Vec<u8>>> {
    let id = hex(id.as_bytes());
    let prefix = if fault == Fault::KeyIsFirstTwoBytes {
        &id[..4]
    } else {
        &id[..]
    };
    crate::held_with(root, prefix)
}

/// A variant that opens a new handle on the directory for each call.
#[derive(Debug)]
pub struct ReopeningBroken {
    root: PathBuf,
    fault: Fault,
}

impl ReopeningBroken {
    #[must_use]
    pub fn new(root: &Path, fault: Fault) -> Self {
        Self {
            root: root.to_owned(),
            fault,
        }
    }

    fn open(&self) -> Result<Broken, PortError> {
        Broken::open(&self.root, self.fault).map_err(Broken::unavailable("open of the directory"))
    }
}

impl Destination for ReopeningBroken {
    fn deliver(&self, operation: &Operation, payload: &[u8]) -> Result<Receipt, PortError> {
        self.open()?.deliver(operation, payload)
    }

    fn lookup(&self, operation: &Operation) -> Result<Option<Receipt>, PortError> {
        self.open()?.lookup(operation)
    }
}

/// Two handles of a variant on one directory, for the seeded comparison.
#[derive(Debug)]
pub struct BrokenSubject {
    root: PathBuf,
    fault: Fault,
    handles: Vec<Broken>,
}

impl BrokenSubject {
    #[must_use]
    pub fn create(root: &Path, fault: Fault) -> Self {
        let first = Broken::create(root, fault).expect("a new directory");
        let second = Broken::open(root, fault).expect("the directory opens");
        Self {
            root: root.to_owned(),
            fault,
            handles: vec![first, second],
        }
    }
}

impl crate::compare::Subject for BrokenSubject {
    fn handle(&self, index: usize) -> &dyn Destination {
        &self.handles[index]
    }

    fn reopen(&mut self) {
        self.handles.clear();
        for _ in 0..2 {
            self.handles
                .push(Broken::open(&self.root, self.fault).expect("the directory opens"));
        }
    }

    fn held(&self, id: OperationId) -> Vec<Vec<u8>> {
        held_under(&self.root, self.fault, id).expect("the directory reads")
    }
}
