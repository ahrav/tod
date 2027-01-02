use std::fmt;

use tod_core::port_error::PortError;
use tod_core::ports::blob_store::BlobStore;
use tod_core::ports::record_store::{CommitError, Expect, Record, RecordStore, Transaction};
use tod_core::records::{
    CompartmentId, Connection, ConnectionId, ConnectionState, ConnectorName, ConnectorVersion, Key,
    ScopeId, TextError,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Admitted<'a> {
    pub id: &'a str,
    pub connector: &'a str,
    pub version: &'a str,
    pub manifest: &'a str,
}

pub const INTAKE: Admitted<'static> = Admitted {
    id: tod_kernel::INTAKE_CONNECTION,
    connector: "intake-spool",
    version: "1",
    manifest: "[connectors.intake-spool]\nversion = \"1\"\ntransport = \"spool\"\n\n[connectors.intake-spool.events.failure-bundle]\ndedupe = \"delivery-key\"\n",
};

pub const TRACKER: Admitted<'static> = Admitted {
    id: "tracker",
    connector: "tracker",
    version: "1",
    manifest: "[connectors.tracker]\nversion = \"1\"\ntransport = \"native\"\n\n[connectors.tracker.tools.item]\neffect = \"read\"\n",
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    Label(TextError),
    Read(PortError),
    Blob(PortError),
    Commit(CommitError),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Label(_) => "a listed connection text is no label",
            Self::Read(_) => "the record store's read of a key or of its clock returned an error",
            Self::Blob(_) => "the blob store's put of a manifest returned an error",
            Self::Commit(_) => "the record store's commit of the connections returned an error",
        })
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Label(error) => Some(error),
            Self::Read(error) | Self::Blob(error) => Some(error),
            Self::Commit(error) => Some(error),
        }
    }
}

/// `store_admitted` creates connections for absent keys in state `ConnectionState::Admitted` and returns the
/// count of records it committed.
///
/// `store_admitted` validates all labels before the first port call. It then reads each key in list order and
/// returns 0 when every key is present. Otherwise it puts each absent connection's manifest in list order
/// under `CompartmentId::of(scope)`, reads the record store's clock once, and commits the absent records in one
/// transaction, each under `Expect::Absent`. `store_admitted` preserves existing records.
///
/// `store_admitted` uses key presence alone to classify a record as already stored.
///
/// # Precondition
///
/// The caller keeps the ids of `admitted` distinct and `admitted.len()` at most
/// [`TRANSACTION_BOUND`](tod_core::ports::record_store::TRANSACTION_BOUND).
///
/// The caller pairs `records` with a `blobs` that keeps each acknowledged manifest while `records` keeps a record
/// naming its hash, across retries, reopens and restores.
///
/// # Errors
///
/// `store_admitted` returns the first validation or port error with its cause unchanged.
pub fn store_admitted(
    records: &dyn RecordStore,
    blobs: &dyn BlobStore,
    scope: ScopeId,
    admitted: &[Admitted<'_>],
) -> Result<usize, Error> {
    let mut built = Vec::with_capacity(admitted.len());
    for value in admitted {
        let id = ConnectionId::new(value.id).map_err(Error::Label)?;
        let connector = ConnectorName::new(value.connector).map_err(Error::Label)?;
        let version = ConnectorVersion::new(value.version).map_err(Error::Label)?;
        built.push((id, connector, version, value.manifest));
    }
    let mut absent = Vec::new();
    for (id, connector, version, manifest) in built {
        if records
            .get(&Key::Connection(id.clone()))
            .map_err(Error::Read)?
            .is_none()
        {
            absent.push((id, connector, version, manifest));
        }
    }
    if absent.is_empty() {
        return Ok(0);
    }
    let compartment = CompartmentId::of(scope);
    let mut staged = Vec::with_capacity(absent.len());
    for (id, connector, version, manifest) in absent {
        let hash = blobs
            .put(compartment, manifest.as_bytes())
            .map_err(Error::Blob)?;
        staged.push((id, connector, version, hash));
    }
    let now = records.now().map_err(Error::Read)?;
    let count = staged.len();
    let mut transaction = Transaction::new();
    for (id, connector, version, hash) in staged {
        let mut connection = Connection::new(id, connector, version, hash, scope, compartment, now);
        connection.state = ConnectionState::Admitted;
        transaction = transaction.put(Record::Connection(connection), Expect::Absent);
    }
    records.commit(transaction).map_err(Error::Commit)?;
    Ok(count)
}
