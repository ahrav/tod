use std::sync::atomic::Ordering;

use rusqlite::types::ValueRef;
use rusqlite::{OptionalExtension, Params, Row};
use tod_core::port_error::{PortError, PortErrorKind};
use tod_core::ports::blob_store::BoundedBlob;
use tod_core::records::{CompartmentId, ContentHash};

use crate::error::{Failure, read_failure};
use crate::write::{FIRST_USE, finish, quarantined};
use crate::{Compartment, Durability, FsBlobStore};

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
        let read = match self.opened(&mut state, compartment) {
            Ok(Some(entry)) => {
                let used = self.use_first(compartment, entry);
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
                })
            }
            Ok(None) => Ok(None),
            Err(error) => Err(Failure::from(error)),
        };
        finish(&mut state, compartment, read)
    }

    fn use_first(
        &self,
        compartment: CompartmentId,
        entry: &mut Compartment,
    ) -> Result<(), Failure> {
        let full = self.durability == Durability::Full;
        if full && !entry.used && self.compare_root().is_ok() {
            self.first_use(compartment, entry, &self.sync)?;
        }
        Ok(())
    }

    /// While `holding` is set, `first_use` opens the log read-only.
    pub fn hold(&self) {
        self.holding.store(true, Ordering::Relaxed);
    }

    pub fn release(&self) -> Result<(), PortError> {
        self.holding.store(false, Ordering::Relaxed);
        let mut state = self.lock();
        let read: Vec<CompartmentId> = state.open.keys().copied().collect();
        for compartment in read {
            let entry = state.open.get_mut(&compartment);
            let used = entry.map_or(Ok(()), |entry| self.use_first(compartment, entry));
            finish(&mut state, compartment, used)?;
        }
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
