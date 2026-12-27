use rusqlite::Connection;
use tod_core::ports::record_store::{Record, RecordKind};
use tod_core::records::decode;

pub type Error = Box<dyn std::error::Error>;

pub fn exit(result: Result<bool, Error>) -> std::process::ExitCode {
    use std::process::ExitCode;
    match result {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::FAILURE,
        Err(error) => {
            eprintln!("unread: {error}");
            ExitCode::from(2)
        }
    }
}

pub fn scan(db: &Connection, kind: RecordKind, mut read: impl FnMut(Record)) -> Result<(), Error> {
    let mut query = db.prepare("SELECT key, body FROM main.record WHERE kind = ?1")?;
    let mut rows = query.query([kind.code()])?;
    while let Some(row) = rows.next()? {
        let record = decode(kind, row.get_ref(1)?.as_blob()?)?;
        if record.key().to_bytes() != row.get_ref(0)?.as_blob()? {
            return Err("record key differs from its stored body".into());
        }
        read(record);
    }
    Ok(())
}
