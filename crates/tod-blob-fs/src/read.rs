use std::collections::BTreeSet;

use rusqlite::types::ValueRef;
use rusqlite::{OptionalExtension, Params, Row};
use tod_core::port_error::{PortError, PortErrorKind};
use tod_core::ports::blob_store::BoundedBlob;
use tod_core::records::{CompartmentId, ContentHash};

use crate::error::{Failure, read_failure};
use crate::write::{FIRST_USE, finish, quarantined};
use crate::{Durability, FsBlobStore};

const READ: &str = "SELECT data FROM blob WHERE hash = ?1;";

enum Sql<'a> {
    Kept(&'static str),
    AtUse(&'a str),
}

pub(crate) fn read_within(bound: i64) -> String {
    format!(
        "SELECT octet_length(data), CASE WHEN octet_length(data) <= {bound} THEN data END FROM blob WHERE hash = ?1;"
    )
}

impl FsBlobStore {
    pub(crate) fn get_bytes(
        &self,
        compartment: CompartmentId,
        hash: &ContentHash,
    ) -> Result<Option<Vec<u8>>, PortError> {
        let key = [&hash.as_bytes()[..]];
        let data = self.read(compartment, Sql::Kept(READ), key, |row| {
            Ok(row.get_ref(0)?.as_blob().ok().map(<[u8]>::to_vec))
        })?;
        data.map(|data| checked(data, hash)).transpose()
    }

    pub(crate) fn get_within_bytes(
        &self,
        compartment: CompartmentId,
        hash: &ContentHash,
        bound: u64,
    ) -> Result<BoundedBlob, PortError> {
        let bound = i64::try_from(bound).unwrap_or(i64::MAX);
        let key = [&hash.as_bytes()[..]];
        let read = self.read(compartment, Sql::AtUse(&read_within(bound)), key, |row| {
            let reported = row.get::<_, Option<i64>>(0)?.unwrap_or(0);
            Ok(match row.get_ref(1)? {
                ValueRef::Blob(cell) => {
                    let held = i64::try_from(cell.len()).unwrap_or(i64::MAX);
                    (held, (held <= bound).then(|| cell.to_vec()))
                }
                _ => (reported, None),
            })
        })?;
        match read {
            None => Ok(BoundedBlob::Absent),
            Some((len, _)) if len > bound => Ok(BoundedBlob::Longer(len as u64)),
            Some((_, data)) => checked(data, hash).map(BoundedBlob::Within),
        }
    }

    fn read<T>(
        &self,
        compartment: CompartmentId,
        sql: Sql<'_>,
        params: impl Params,
        map_row: impl FnOnce(&Row<'_>) -> rusqlite::Result<T>,
    ) -> Result<Option<T>, PortError> {
        let mut state = self.lock();
        if let Some(fault) = state.fault
            && FIRST_USE.contains(&fault.step)
            && !state.open.get(&compartment).is_some_and(|entry| entry.used)
        {
            return Err(quarantined(fault));
        }
        let compared = state.holding.as_ref();
        let held = compared.is_some();
        let compared = compared.is_some_and(|compared| compared.contains(&compartment));
        let mut passed = false;
        let read = match self.opened(&mut state, compartment) {
            Ok(Some(entry)) => {
                let owed = self.durability == Durability::Full && !entry.used && !compared;
                let used = match owed.then(|| self.compare_root()) {
                    Some(Err(fault)) if held => Err(fault.usable()),
                    Some(Ok(())) if held => self.compare_held(compartment, entry),
                    Some(Ok(())) => self.first_use(compartment, entry, &self.sync),
                    Some(Err(_)) | None => Ok(()),
                };
                passed = owed && used.is_ok();
                used.and_then(|()| {
                    let connection = &entry.connection;
                    let read = match sql {
                        Sql::Kept(sql) => connection
                            .prepare_cached(sql)
                            .and_then(|mut statement| statement.query_row(params, map_row)),
                        Sql::AtUse(sql) => connection.query_row(sql, params, map_row),
                    };
                    read.optional()
                        .map_err(|error| read_failure("read the payload", &error))
                        .and_then(|found| self.intact(entry).map(|()| found))
                })
            }
            Ok(None) => Ok(None),
            Err(error) => Err(Failure::from(error)),
        };
        if let Some(compared) = state.holding.as_mut().filter(|_| passed) {
            compared.insert(compartment);
        }
        finish(&mut state, compartment, read)
    }

    /// During a hold under `Durability::Full`, a read calls `compare_held` when `entry.used` is false, the compartment
    /// is absent from the hold's set, and `compare_root` succeeds.
    pub fn hold(&self) {
        self.lock().holding = Some(BTreeSet::new());
    }

    /// Under `Durability::Full`, `release` calls `compare_root` for each unused open entry it reaches and calls
    /// `first_use` only if `compare_root` succeeds.
    ///
    /// # Errors
    ///
    /// If `state.fault` is set, `release` returns `quarantined(fault)`. During the scan, `release` stops at the first
    /// error from `finish`.
    pub fn release(&self) -> Result<(), PortError> {
        let mut state = self.lock();
        if let Some(fault) = state.fault {
            return Err(quarantined(fault));
        }
        let open: Vec<CompartmentId> = state.open.keys().copied().collect();
        for compartment in open {
            let used = match state.open.get_mut(&compartment) {
                Some(entry) if self.durability == Durability::Full && !entry.used => self
                    .compare_root()
                    .map_err(|fault| fault.quarantine(PortErrorKind::Unavailable))
                    .and_then(|()| self.first_use(compartment, entry, &self.sync)),
                _ => Ok(()),
            };
            finish(&mut state, compartment, used)?;
        }
        state.holding = None;
        Ok(())
    }
}

fn checked(data: Option<Vec<u8>>, hash: &ContentHash) -> Result<Vec<u8>, PortError> {
    match data {
        Some(bytes) if ContentHash::of(&bytes) == *hash => Ok(bytes),
        _ => Err(PortError::new(
            PortErrorKind::Refused,
            "the stored bytes do not match their hash",
        )),
    }
}
