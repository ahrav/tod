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
use tod::serve::{Host, READ_DEADLINE, References, Stops, setup};
use tod_core::ports::record_store::{RecordKind, RecordStore};
use tod_core::records::Timestamp;
use tod_intake_spool::IntakeSpool;
use tod_store_sqlite::HostClock;

static MADE: AtomicU64 = AtomicU64::new(0);

type Seen = Arc<Mutex<Vec<String>>>;
type Stored = BTreeMap<String, BTreeMap<String, usize>>;
type Tick = Box<dyn FnMut(&IntakeSpool, u64) + Send>;

fn root() -> PathBuf {
    let serial = MADE.fetch_add(1, Ordering::SeqCst);
    let name = format!("host-wire-entry-{}-{serial}", std::process::id());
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

fn stored(store: &dyn RecordStore) -> Stored {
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

struct Case {
    root: PathBuf,
    client: PathBuf,
    millis: Arc<AtomicU64>,
    seen: Seen,
}

impl Case {
    fn new() -> Self {
        let root = root();
        let made = root.join("made");
        fs::create_dir(&made).expect("a directory of made inputs");
        Self {
            client: client(&made),
            root,
            millis: Arc::new(AtomicU64::new(START)),
            seen: Seen::default(),
        }
    }

    fn host(&self, mut tick: Tick) -> Host {
        let said = Arc::clone(&self.seen);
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
        let spool = self.root.join("var/tod/data/spool");
        let (moved, counted) = (Arc::clone(&self.millis), Arc::clone(&self.seen));
        let mut producer: Option<IntakeSpool> = None;
        let mut rest = (0_usize, 0_usize);
        let wait: Wait = Box::new(move |_| {
            let now = moved.fetch_add(1_000, Ordering::SeqCst) + 1_000;
            let producer = producer.get_or_insert_with(|| {
                let producer = IntakeSpool::open(&spool).expect("a producer's handle");
                let appended = producer.append(&setup::source(), &arrival(0));
                appended.expect("the spool takes the arrival");
                producer
            });
            tick(producer, now);
            let named = counted.lock().unwrap_or_else(PoisonError::into_inner).len();
            rest = (if named == rest.1 { rest.0 + 1 } else { 1 }, named);
            if rest.0 >= REST {
                Woke::Done
            } else {
                Woke::Again
            }
        });
        Host {
            store_clock: clock(&self.millis),
            wait,
            wake: Arc::new(|| {}),
            stops,
            fns: HostFns::system(),
            read_deadline: READ_DEADLINE,
            read_wait: Box::new(|ended, deadline| ended.within(deadline)),
        }
    }

    fn references() -> References {
        References {
            key: Some("made-key".to_owned()),
            chain: Some("made-chain".to_owned()),
            anchor: None,
        }
    }

    fn words() -> Vec<OsString> {
        let words = "--mode shadow --port 0 --destination private --region made";
        words.split(' ').map(OsString::from).collect()
    }

    fn read(self, label: &str, status: u8) -> (Stored, Vec<u8>) {
        let seen = self.seen.lock().unwrap_or_else(PoisonError::into_inner);
        println!("{label}\tstatus {status}\tseen [{}]", seen.join(", "));
        let health = fs::read_to_string(self.root.join("var/tod/health.json"));
        println!("{label}\thealth file {}", health.unwrap_or_default().trim());
        let data = self.root.join("var/tod/data");
        let stores = tod::stores::open_on(&data, clock(&self.millis));
        let stores = stores.expect("the stores open again");
        let rows = stored(&stores.records);
        let sink = fs::read(data.join("sink.jsonl")).expect("the sink reads");
        println!("{label}\t{rows:?}\tsink of {} bytes", sink.len());
        drop(stores);
        fs::remove_dir_all(&self.root).expect("the case removes its root");
        (rows, sink)
    }
}

#[test]
fn the_entry_serves_an_arrival_through_its_own_peer() {
    let case = Case::new();
    let host = case.host(Box::new(|_, _| {}));
    let (words, references) = (Case::words(), Case::references());
    let status = tod::serve::entry(words, &case.root, host, references, &case.client);
    let (rows, sink) = case.read("the entry", status);
    assert_eq!(status, 0, "the loop's status");
    assert_eq!(rows["tasks"].get("Done"), Some(&1), "the task ends done");
    assert!(rows["operations"].is_empty() && sink.is_empty());
}

#[test]
fn the_entry_starts_a_root_by_the_publish_set_of_its_scope_and_reads_no_cap() {
    use host_wire::site::{Grant, Site};

    let grants = [
        ("a publish grant", true, 0, 1),
        ("a raised cap", false, 1 << 50, 0),
    ];
    for (label, publish, cap, expected) in grants {
        let case = Case::new();
        drop(Site::disk(&case.root, Grant { publish, cap }));
        let host = case.host(Box::new(|_, _| {}));
        let (words, references) = (Case::words(), Case::references());
        let status = tod::serve::entry(words, &case.root, host, references, &case.client);
        let label = format!("the entry over a root with {label}");
        let (rows, _) = case.read(&label, status);
        assert_eq!(status, expected, "{label}: the entry's status");
        assert_eq!(rows["tasks"].len(), usize::from(expected == 0), "{label}");
    }
}

#[cfg(entry_with)]
#[test]
fn an_entry_that_takes_the_adapters_serves_an_arrival_to_its_receipt() {
    use host_wire::play::{Heard, OUTPUT, Parts, Script, TEXT};
    use host_wire::site::sink;
    use job_wire::rig as jobs;
    use model_wire::rig as models;
    use model_wire::wire::Outcome;
    use tod::serve::Wiring;
    use tod_core::ports::runner::InMemoryRunner;
    use tod_core::records::Cost;
    use tod_core::verbs::ModelPolicy;

    let case = Case::new();
    let (model, pair) = (models::sound(), jobs::sound());
    model.provider.rule(Arc::new(|_| Some(Outcome::Fixed(16))));
    model.provider.warm(TEXT);
    pair.controls.set_clock(START);
    let (runner, heard) = (Arc::new(InMemoryRunner::default()), Heard::default());
    let said = Arc::clone(&heard);
    runner.on_submit(Box::new(move |_| {
        Box::new(Script::new(Parts::ALL, sink(), Arc::clone(&said)))
    }));
    let controls = Arc::clone(&pair.controls);
    let mut finished = Vec::new();
    let host = case.host(Box::new(move |producer, now| {
        controls.set_clock(now);
        let output: Vec<u8> = (0..OUTPUT).map(|n| b"<ok>\xff\n"[n % 6]).collect();
        for (job, _) in controls.submitted() {
            if finished.contains(&job) {
                continue;
            }
            controls.append(job, &output);
            if let Some(arrival) = controls.finish(job, b"done") {
                let appended = producer.append(&setup::source(), &arrival);
                appended.expect("the spool takes the result");
                finished.push(job);
            }
        }
    }));
    let policy = ModelPolicy::new(models::model("large"), models::rules(), TEXT.to_vec(), 8);
    let wiring = Wiring {
        runner: Some(runner),
        model_access: Some(Arc::clone(&model.model)),
        sandbox: Some(Arc::clone(&pair.sandbox)),
        compute: Some(Arc::clone(&pair.compute)),
        model: Some((policy, Cost::from_billionths(0))),
        publish: [sink()].into_iter().collect(),
        budget: Cost::from_billionths(1 << 50),
    };
    let (words, references) = (Case::words(), Case::references());
    let status = tod::serve::entry_with(words, &case.root, host, references, &case.client, wiring);
    let (rows, written) = case.read("an entry that takes the adapters", status);
    let heard = heard.lock().unwrap_or_else(PoisonError::into_inner).clone();
    let (requests, billed) = (model.provider.requests(), model.provider.billed());
    println!(
        "an entry that takes the adapters\tbilled {} for {} requests\tbackend {:?}\tthe task heard [{}]",
        billed.iter().sum::<u64>(),
        requests.len(),
        pair.controls.figures(),
        heard.join(", ")
    );
    assert_eq!(status, 0, "the loop's status");
    assert_eq!(rows["tasks"].get("Done"), Some(&1), "the task ends done");
    assert_eq!(rows["operations"].get("Confirmed with a receipt"), Some(&1));
    assert_eq!(written.iter().filter(|&&byte| byte == b'\n').count(), 1);
    assert_eq!(requests.len(), 2, "requests at the made provider");
}
