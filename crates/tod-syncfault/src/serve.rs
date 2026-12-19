//! `serve` runs `tod::serve::entry` over a root in this process, and `feed` appends arrivals to that root's
//! spool.

use std::ffi::OsString;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use tod::serve::host::{HostFns, XFS};
use tod::serve::layout::{Layout, SPOOL};
use tod::serve::run::Woke;
use tod::serve::setup::source;
use tod::serve::stop::Stop;
use tod::serve::{Host, Stops, Tls, entry};
use tod_core::ports::intake::Arrival;
use tod_core::records::{DeliveryKey, EventKind};
use tod_intake_spool::IntakeSpool;

const LINE: [&str; 10] = [
    "--mode",
    "shadow",
    "--bind",
    "127.0.0.1",
    "--port",
    "0",
    "--destination",
    "private",
    "--region",
    "test-1",
];

fn note(path: &Path, line: &str) {
    let file = fs::OpenOptions::new().create(true).append(true).open(path);
    if let Ok(mut file) = file {
        let _ = writeln!(file, "{line}");
    }
}

/// `serve` returns the status from `tod::serve::entry` as its `ExitCode`. Each step that is not idle adds
/// a line to `NOTES`, each wait of the loop rewrites `NOTES.waits` with the count of waits, a wait stays
/// while the file `NOTES.hold` exists and rewrites `NOTES.held` there, and a wait
/// returns `Woke::Done` once `STOP` exists. A trailing `fixed` argument makes `HostFns` report XFS as
/// the file system and 0o022 as the mask.
pub fn serve(args: &[&str]) -> ExitCode {
    let (args, fns) = match args {
        [rest @ .., "fixed"] => (
            rest,
            HostFns {
                file_system: |_| Some(XFS.to_owned()),
                umask: || Some(0o022),
                sync: fs::File::sync_all,
            },
        ),
        all => (all, HostFns::system()),
    };
    let [root, key, chain, stop, notes] = args else {
        eprintln!("usage: tod-syncfault serve ROOT KEY_PEM CHAIN_PEM STOP NOTES [fixed]");
        return ExitCode::from(2);
    };
    let read = |path: &str| fs::read_to_string(path).expect("a PEM file");
    let tls = Tls {
        key_pem: read(key),
        chain_pem: read(chain),
    };
    let (stop, notes) = (PathBuf::from(stop), PathBuf::from(notes));
    let waits = Arc::new(AtomicUsize::new(0));
    let (counted, lines) = (Arc::clone(&waits), notes.clone());
    let stops: Stops = Arc::new(move |seen| match seen {
        Stop::Stepped(stepped) if !stepped.idle() => note(&lines, &format!("step\t{stepped:?}")),
        Stop::Stepped(_) => {}
        other => note(&lines, &format!("stop\t{other:?}")),
    });
    let count = notes.with_extension("waits");
    let (hold, held) = (notes.with_extension("hold"), notes.with_extension("held"));
    let wait = Box::new(move |_period: Duration| {
        let seen = counted.fetch_add(1, Ordering::SeqCst) + 1;
        let _ = fs::write(&count, seen.to_string());
        std::thread::sleep(Duration::from_millis(10));
        while hold.exists() {
            let _ = fs::write(&held, seen.to_string());
            std::thread::sleep(Duration::from_millis(2));
        }
        if stop.exists() {
            Woke::Done
        } else {
            Woke::Again
        }
    });
    let host = Host {
        store_clock: Arc::new(tod_store_sqlite::system_clock),
        wait,
        stops,
        fns,
    };
    let words: Vec<OsString> = LINE.iter().map(OsString::from).collect();
    let status = entry(words, &PathBuf::from(root), host, tls);
    note(&notes, &format!("end\t{status}"));
    ExitCode::from(status)
}

/// `feed` uses each input ID as the delivery key for one arrival.
pub fn feed(args: &[&str]) -> ExitCode {
    let [root, ids @ ..] = args else {
        eprintln!("usage: [SYNCFAULT_FEED_BODY=BYTES] tod-syncfault feed ROOT ID ...");
        return ExitCode::from(2);
    };
    let layout = Layout::new(&PathBuf::from(root)).expect("the root's layout");
    let spool = match IntakeSpool::open(&layout.data().join(SPOOL)) {
        Ok(spool) => spool,
        Err(error) => {
            println!("FEED\topen\tERR\t{error}");
            return ExitCode::FAILURE;
        }
    };
    let length = std::env::var("SYNCFAULT_FEED_BODY").ok();
    let body = "b".repeat(length.and_then(|text| text.parse().ok()).unwrap_or(1));
    let mut failed = false;
    for id in ids {
        let envelope = format!(
            r#"{{"v":1,"feed":"mail","port":"p","source":"s","id":"{id}","at":1,"body":"{body}"}}"#
        );
        let key = DeliveryKey::new(id).expect("a delivery key");
        let kind = EventKind::new("feed.mail").expect("an event kind");
        let arrival = Arrival::new(key, kind, Vec::new(), envelope.into_bytes());
        match spool.append(&source(), &arrival) {
            Ok(position) => println!("FEED\t{id}\tOK\t{position:?}"),
            Err(error) => {
                failed = true;
                println!("FEED\t{id}\tERR\t{error:?}");
            }
        }
    }
    if failed {
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    }
}
