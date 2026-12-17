use std::fs::OpenOptions;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::Arc;

use tod_blob_fs::{Durability, FsBlobStore};
use tod_core::ports::blob_store::BlobStore;
use tod_core::ports::record_store::{Expect, Record, RecordStore, Transaction};
use tod_core::records::{
    CompartmentId, ContentHash, ScopeId, Subject, SubjectId, SubjectKind, Timestamp,
};
use tod_store_sqlite::SqliteStore;

const AT: u64 = 1_700_000_000_000;

fn scope() -> ScopeId {
    ScopeId::mint(Timestamp::from_millis(AT), 1).expect("an id time inside the id range")
}

fn subject(draw: u128) -> Record {
    let at = Timestamp::from_millis(AT);
    let id = SubjectId::mint(at, draw).expect("an id time inside the id range");
    let kind = SubjectKind::new("finding").expect("a valid label");
    let scope = scope();
    Record::Subject(Subject::new(id, kind, scope, CompartmentId::of(scope), at))
}

fn payload(n: u64) -> Vec<u8> {
    let seed = usize::try_from(n).unwrap_or(0);
    (0..3_000)
        .map(|at| ((at * 31 + seed * 7) % 251) as u8)
        .collect()
}

enum Held {
    Records(SqliteStore),
    Blobs(FsBlobStore),
}

fn held(store: &str, dir: &Path) -> Result<Held, String> {
    let text = |error: &dyn std::fmt::Debug| format!("{error:?}");
    if store == "records" {
        let (path, clock) = (
            dir.join("records"),
            Arc::new(tod_store_sqlite::system_clock),
        );
        let found = if path.exists() {
            SqliteStore::open(&path, clock)
        } else {
            SqliteStore::create(&path, clock)
        };
        let found = found.map_err(|error| text(&error))?;
        match found.fault() {
            Some(fault) => Err(text(&fault)),
            None => Ok(Held::Records(found)),
        }
    } else {
        let path = dir.join("blobs");
        let found = if path.exists() {
            FsBlobStore::open(&path)
        } else {
            FsBlobStore::create(&path, Durability::Full)
        };
        found.map(Held::Blobs).map_err(|error| text(&error))
    }
}

impl Held {
    fn put(&self, n: u64) -> Result<(), String> {
        match self {
            Self::Records(store) => {
                let put = Transaction::new().put(subject(u128::from(n) + 1), Expect::Absent);
                store.commit(put).map_err(|error| format!("{error:?}"))
            }
            Self::Blobs(store) => {
                let put = store.put(CompartmentId::of(scope()), &payload(n));
                put.map(|_| ()).map_err(|error| format!("{error:?}"))
            }
        }
    }

    fn present(&self, n: u64) -> bool {
        match self {
            Self::Records(store) => {
                matches!(store.get(&subject(u128::from(n) + 1).key()), Ok(Some(_)))
            }
            Self::Blobs(store) => {
                let bytes = payload(n);
                let found = store.get(CompartmentId::of(scope()), &ContentHash::of(&bytes));
                matches!(found, Ok(Some(stored)) if stored == bytes)
            }
        }
    }
}

fn line(log: &Path, text: &str) {
    let file = OpenOptions::new().append(true).create(true).open(log);
    let mut file = file.expect("open the log");
    let text = text.replace('\n', " ");
    file.write_all(format!("{text}\n").as_bytes())
        .expect("write a line of the log");
}

fn acknowledged(log: &Path) -> Vec<u64> {
    let text = std::fs::read_to_string(log).unwrap_or_default();
    let puts = text.lines().filter_map(|line| {
        let fields: Vec<&str> = line.split('\t').collect();
        match fields.as_slice() {
            ["C", n, "OK"] => n.parse().ok(),
            _ => None,
        }
    });
    puts.collect()
}

pub fn run(args: &[&str]) -> ExitCode {
    match args {
        ["puts", store, dir, log, count] => {
            let (dir, log) = (PathBuf::from(dir), PathBuf::from(log));
            let count: u64 = count.parse().expect("a count");
            let from = numbered(&log).map_or(0, |last| last + 1);
            let store = match held(store, &dir) {
                Ok(store) => store,
                Err(error) => {
                    line(&log, &format!("O\tERR\t{error}"));
                    std::process::exit(1);
                }
            };
            line(&log, "O\tOK");
            for n in from..from + count {
                match store.put(n) {
                    Ok(()) => line(&log, &format!("C\t{n}\tOK")),
                    Err(error) => {
                        line(&log, &format!("C\t{n}\tERR\t{error}"));
                        std::process::exit(1);
                    }
                }
            }
            std::process::exit(0)
        }
        ["check", store, dir, log] => {
            let (dir, log) = (PathBuf::from(dir), PathBuf::from(log));
            let store = match held(store, &dir) {
                Ok(store) => store,
                Err(error) => {
                    println!("OPEN\tERR\t{error}");
                    return ExitCode::FAILURE;
                }
            };
            let puts = acknowledged(&log);
            let absent = puts.iter().filter(|&&n| !store.present(n)).count();
            println!("SUM\tacked={}\tabsent={absent}", puts.len());
            ExitCode::SUCCESS
        }
        _ => {
            eprintln!(
                "usage: tod-syncfault pass puts records|blobs DIR LOG COUNT | pass check records|blobs DIR LOG"
            );
            ExitCode::from(2)
        }
    }
}

fn numbered(log: &Path) -> Option<u64> {
    let text = std::fs::read_to_string(log).unwrap_or_default();
    let puts = text.lines().filter_map(|line| {
        let mut fields = line.split('\t');
        match (fields.next(), fields.next()) {
            (Some("C"), Some(n)) => n.parse::<u64>().ok(),
            _ => None,
        }
    });
    puts.max()
}
