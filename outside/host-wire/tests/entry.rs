use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fs::{self, DirBuilder, Permissions};
use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use host_wire::site::START;
use host_wire::{REST, arrival, counted, name, named};
use rcgen::{CertificateParams, KeyPair};
use tod::serve::host::HostFns;
use tod::serve::run::{Stepped, Wait, Woke};
use tod::serve::stop::Stop;
use tod::serve::{Host, READ_DEADLINE, References, Stops, entry, setup};
use tod_core::ports::record_store::{RecordKind, RecordStore};
use tod_core::records::Timestamp;
use tod_intake_spool::IntakeSpool;
use tod_store_sqlite::HostClock;

fn root() -> PathBuf {
    let name = format!("host-wire-entry-{}", std::process::id());
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(name);
    let mut builder = DirBuilder::new();
    builder.mode(0o700).create(&root).expect("a new root");
    root
}

fn parameter(kind: &str, value: &str) -> String {
    let value = value.replace('\n', "\\n");
    format!("{{\"Parameter\":{{\"Type\":\"{kind}\",\"Value\":\"{value}\"}}}}\n")
}

fn client(made: &Path) -> PathBuf {
    let key = KeyPair::generate().expect("a key");
    let params = CertificateParams::new(vec!["localhost".to_owned()]).expect("parameters");
    let certificate = params.self_signed(&key).expect("a certificate");
    let sealed = parameter("SecureString", &key.serialize_pem());
    fs::write(made.join("made-key"), sealed).expect("the key's answer");
    let plain = parameter("String", &certificate.pem());
    fs::write(made.join("made-chain"), plain).expect("the chain's answer");
    let path = made.join("client");
    let answers = made.display();
    let script = format!(
        "#!/bin/sh\nfor name; do :; done\nwhile IFS= read -r line; do printf '%s\\n' \"$line\"; done < \
         \"{answers}/$name\"\n"
    );
    fs::write(&path, script).expect("the client's stand-in");
    fs::set_permissions(&path, Permissions::from_mode(0o700)).expect("an executable");
    path
}

fn clock(millis: &Arc<AtomicU64>) -> HostClock {
    let read = Arc::clone(millis);
    Arc::new(move || Timestamp::from_millis(read.load(Ordering::SeqCst)))
}

fn stored(store: &dyn RecordStore) -> BTreeMap<String, BTreeMap<String, usize>> {
    let kinds = [
        ("tasks", RecordKind::Task),
        ("events", RecordKind::Event),
        ("waits", RecordKind::Wait),
        ("operations", RecordKind::Operation),
        ("trace", RecordKind::TraceEntry),
    ];
    let of = |(label, kind): (&str, RecordKind)| (label.to_owned(), counted(store, kind, named));
    kinds.into_iter().map(of).collect()
}

#[test]
fn the_entry_serves_an_arrival_through_its_own_peer() {
    let root = root();
    let made = root.join("made");
    fs::create_dir(&made).expect("a directory of made inputs");
    let client = client(&made);
    let millis = Arc::new(AtomicU64::new(START));
    let seen: Arc<Mutex<Vec<String>>> = Arc::default();
    let said = Arc::clone(&seen);
    let stops: Stops = Arc::new(move |stop| {
        let line = match stop {
            Stop::Written(status) => Some(format!("health {status:?}")),
            Stop::Stepped(Stepped::Passed(pass)) => name(&pass.did),
            _ => None,
        };
        if let Some(line) = line {
            said.lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push(line);
        }
    });
    let (spool, moved, counted) = (
        root.join("var/tod/data/spool"),
        Arc::clone(&millis),
        Arc::clone(&seen),
    );
    let mut rest = (0_usize, 0_usize, false);
    let wait: Wait = Box::new(move |_| {
        moved.fetch_add(1_000, Ordering::SeqCst);
        if !rest.2 {
            let producer = IntakeSpool::open(&spool).expect("a producer's handle");
            let appended = producer.append(&setup::source(), &arrival(0));
            appended.expect("the spool takes the arrival");
            rest.2 = true;
        }
        let named = counted.lock().unwrap_or_else(PoisonError::into_inner).len();
        rest = (if named == rest.1 { rest.0 + 1 } else { 1 }, named, true);
        if rest.0 >= REST {
            Woke::Done
        } else {
            Woke::Again
        }
    });
    let host = Host {
        store_clock: clock(&millis),
        wait,
        stops,
        fns: HostFns::system(),
        read_deadline: READ_DEADLINE,
        read_wait: Box::new(|ended, deadline| ended.within(deadline)),
    };
    let references = References {
        key: Some("made-key".to_owned()),
        chain: Some("made-chain".to_owned()),
        anchor: None,
    };
    let words = "--mode shadow --port 0 --destination private --region made";
    let words: Vec<OsString> = words.split(' ').map(OsString::from).collect();
    let status = entry(words, &root, host, references, &client);
    let seen = seen.lock().unwrap_or_else(PoisonError::into_inner).clone();
    println!("the entry\tstatus {status}\tseen [{}]", seen.join(", "));
    let health = fs::read_to_string(root.join("var/tod/health.json"));
    println!(
        "the entry\thealth file {}",
        health.unwrap_or_default().trim()
    );
    let data = root.join("var/tod/data");
    let stores = tod::stores::open_on(&data, clock(&millis)).expect("the stores open again");
    let rows = stored(&stores.records);
    let sink = fs::read(data.join("sink.jsonl")).expect("the sink reads");
    println!("the entry\t{rows:?}\tsink of {} bytes", sink.len());
    drop(stores);
    fs::remove_dir_all(&root).expect("the case removes its root");
    assert_eq!(status, 0, "the loop's status");
    assert_eq!(rows["tasks"].get("Done"), Some(&1), "the task ends done");
    assert!(rows["operations"].is_empty() && sink.is_empty());
}
