use std::fs::File;

use rusqlite::types::ValueRef;
use rusqlite::{OptionalExtension, Params, Row};
use tod_core::port_error::{PortError, PortErrorKind};
use tod_core::ports::blob_store::BoundedBlob;
use tod_core::records::{CompartmentId, ContentHash};

use crate::error::{Failure, Fault, read_failure, settle};
use crate::write::{RETIRE, STEPS, quarantined, retire};
use crate::{Durability, FsBlobStore};

const READ: &str = "SELECT data FROM blob WHERE hash = ?1;";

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
        let data = self.read(compartment, READ, [&hash.as_bytes()[..]], |row| {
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
        let read = self.read(compartment, &read_within(bound), key, |row| {
            let reported = row.get::<_, i64>(0)?;
            Ok(match row.get_ref(1)? {
                ValueRef::Blob(cell) => {
                    let held = i64::try_from(cell.len()).unwrap_or(i64::MAX);
                    (held, (held <= bound).then(|| cell.to_vec()))
                }
                _ => (reported, row.get::<_, Option<Vec<u8>>>(1)?),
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
        sql: &str,
        params: impl Params,
        map_row: impl FnOnce(&Row<'_>) -> rusqlite::Result<T>,
    ) -> Result<Option<T>, PortError> {
        let mut state = self.lock();
        let used = state.open.get(&compartment).is_some_and(|entry| entry.used);
        if let Some(fault) = state.fault
            && !used
            && STEPS.contains(&fault.step)
        {
            return Err(quarantined(fault));
        }
        let mut read = match self.opened(&mut state, compartment) {
            Ok(Some(entry)) => {
                let full = self.durability == Durability::Full;
                let ready = if full && !entry.used && self.rooted().is_ok() {
                    self.first_use(entry, compartment, &File::sync_all)
                } else {
                    Ok(())
                };
                ready.and_then(|()| {
                    let found = entry.connection.query_row(sql, params, map_row);
                    found
                        .optional()
                        .map_err(|error| read_failure("read the payload", &error))
                })
            }
            Ok(None) => Ok(None),
            Err(error) => Err(Failure::from(error)),
        };
        if let Err(failure) = &mut read
            && retire(&mut state, compartment)
        {
            failure.fault.get_or_insert(Fault::other(RETIRE));
        }
        settle(&mut state, read)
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
