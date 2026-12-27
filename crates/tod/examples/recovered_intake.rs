mod snapshot;

use std::collections::BTreeMap;
use std::fs::File;
use std::io::{BufRead, BufReader};
use std::process::ExitCode;

use rusqlite::{Connection, OpenFlags};
use tod_core::ports::record_store::{Record, RecordKind};
use tod_core::records::{DeliveryKey, EventStatus};

#[derive(Debug, PartialEq, Eq)]
struct Counts {
    accepted: usize,
    missing: usize,
    repeated: usize,
    pending: u64,
}

fn count(db: &Connection, keys: impl BufRead) -> Result<Counts, snapshot::Error> {
    let mut counts = BTreeMap::new();
    for line in keys.lines() {
        let id = DeliveryKey::new(&line?).map_err(|_| "invalid delivery key")?;
        if counts.insert(id, (0_u64, 0_u64)).is_some() {
            return Err("repeated key in the new-key workload".into());
        }
    }
    if counts.is_empty() {
        return Err("a recovery run needs at least one 202".into());
    }
    snapshot::scan(db, RecordKind::Event, |record| {
        if let Record::Event(event) = record
            && event.delivery_id.source().as_str() == "intake"
            && let Some((seen, pending)) = counts.get_mut(event.delivery_id.key())
        {
            *seen += 1;
            *pending += u64::from(event.status == EventStatus::Pending);
        }
    })?;
    let missing = counts.values().filter(|(seen, _)| *seen == 0).count();
    let repeated = counts.values().filter(|(seen, _)| *seen > 1).count();
    let pending = counts.values().map(|(_, pending)| pending).sum();
    Ok(Counts {
        accepted: counts.len(),
        missing,
        repeated,
        pending,
    })
}

fn check() -> Result<bool, snapshot::Error> {
    let mut args = std::env::args_os().skip(1);
    let (Some(image), Some(keys), None) = (args.next(), args.next(), args.next()) else {
        return Err("usage: recovered_intake CHECKPOINTED_SNAPSHOT UNIQUE_202_KEYS".into());
    };
    let db = Connection::open_with_flags(image, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let Counts {
        accepted,
        missing,
        repeated,
        pending,
    } = count(&db, BufReader::new(File::open(keys)?))?;
    println!("accepted={accepted} missing={missing} repeated={repeated} pending={pending}");
    Ok(missing == 0 && repeated == 0 && pending == 0)
}

fn main() -> ExitCode {
    snapshot::exit(check())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tod_core::records::{
        CompartmentId, ContentHash, DeliveryId, Event, EventId, EventKind, ScopeId, SourceId,
        Timestamp, encode,
    };

    #[test]
    fn each_accepted_key_needs_one_handled_event_from_intake() {
        let db = Connection::open_in_memory().unwrap();
        db.execute(
            "CREATE TABLE record (kind INTEGER, key BLOB, body BLOB)",
            [],
        )
        .unwrap();
        for (number, (source, key, status)) in [
            ("intake", "ok", EventStatus::Handled),
            ("other", "lost", EventStatus::Handled),
            ("intake", "twice", EventStatus::Handled),
            ("intake", "twice", EventStatus::Handled),
            ("intake", "unfinished", EventStatus::Pending),
        ]
        .into_iter()
        .enumerate()
        {
            let at = Timestamp::from_millis(1);
            let scope = ScopeId::STORE;
            let mut event = Event::new(
                EventId::mint(at, number as u128).unwrap(),
                DeliveryId::new(
                    SourceId::new(source).unwrap(),
                    DeliveryKey::new(key).unwrap(),
                ),
                EventKind::new("feed.mail").unwrap(),
                ContentHash::of(b"test"),
                scope,
                CompartmentId::of(scope),
                at,
            );
            event.status = status;
            let record = Record::Event(event);
            db.execute(
                "INSERT INTO record VALUES (?1, ?2, ?3)",
                rusqlite::params![
                    RecordKind::Event.code(),
                    record.key().to_bytes(),
                    encode(&record).unwrap()
                ],
            )
            .unwrap();
        }
        assert_eq!(
            count(&db, &b"ok\n"[..]).unwrap(),
            Counts {
                accepted: 1,
                missing: 0,
                repeated: 0,
                pending: 0
            }
        );
        assert_eq!(
            count(&db, &b"ok\nlost\ntwice\nunfinished\n"[..]).unwrap(),
            Counts {
                accepted: 4,
                missing: 1,
                repeated: 1,
                pending: 1
            }
        );
        for invalid in [&b""[..], &b"ok\nok\n"[..]] {
            assert!(count(&db, invalid).is_err());
        }
    }
}
