#![cfg(feature = "blob-fs")]

#[path = "../../tod-blob-fs/tests/support/scratch.rs"]
#[allow(dead_code, reason = "each test binary uses a part of the helper")]
mod scratch;

use std::path::Path;
use std::sync::{Arc, Mutex};

use rusqlite::Connection;
use scratch::Scratch;
use tod_blob_fs::{Durability, FsBlobStore};
use tod_core::port_error::PortError;
use tod_core::ports::blob_store::{BlobStore, BoundedBlob};
use tod_core::ports::intake::Arrival;
use tod_core::ports::record_store::{
    Expect, PageLimit, Record, RecordKind, RecordStore, Transaction,
};
use tod_core::ports::runner::{InMemoryRunner, PeerMove, RunEvent, ScriptedPeer};
use tod_core::ports::wiring::InMemoryPorts;
use tod_core::records::{
    Authority, Budget, CompartmentId, ContentHash, Cost, DeliveryKey, EventKind, EvidenceRef,
    InstructionVersion, ModelVersion, PayloadRef, Scope, ScopeId, SourceCursor, SourceId,
    Timestamp, WorkerId,
};
use tod_core::run::{RunReply, RunRequest};
use tod_core::trace::{Manifest, TraceLabel, run_entry_id};
use tod_core::verbs::ProviderPolicy;
use tod_kernel::{Kernel, PassKind, RunLimits, Worker};

const PART: usize = 8_192;

struct Asks(std::vec::IntoIter<RunRequest>);

impl ScriptedPeer for Asks {
    fn next(&mut self, _: Option<&RunReply>) -> PeerMove {
        self.0.next().map_or(PeerMove::Hang, PeerMove::Ask)
    }
}

fn request_manifests(records: &dyn RecordStore) -> Vec<ContentHash> {
    let entries = records.scan(RecordKind::TraceEntry).unwrap().into_iter();
    let manifest = |record| match record {
        Record::TraceEntry(entry) if entry.kind == TraceLabel::Request.kind() => {
            match entry.payload_ref {
                PayloadRef::Stored(hash) => Some(hash),
                other => panic!("a stored manifest: {other:?}"),
            }
        }
        _ => None,
    };
    entries
        .filter_map(|row| manifest(row.into_record()))
        .collect()
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Stored {
    hashes: Vec<ContentHash>,
    requests_committed: usize,
}

struct PutLog {
    inner: FsBlobStore,
    records: Arc<dyn RecordStore>,
    puts: Mutex<Vec<Stored>>,
}

impl PutLog {
    fn log(&self, hashes: &[ContentHash]) {
        self.puts.lock().unwrap().push(Stored {
            hashes: hashes.to_vec(),
            requests_committed: request_manifests(&*self.records).len(),
        });
    }
}

impl BlobStore for PutLog {
    fn put(&self, home: CompartmentId, bytes: &[u8]) -> Result<ContentHash, PortError> {
        let hash = self.inner.put(home, bytes)?;
        self.log(&[hash]);
        Ok(hash)
    }

    fn put_batch(
        &self,
        home: CompartmentId,
        payloads: &[&[u8]],
    ) -> Result<Vec<ContentHash>, PortError> {
        let hashes = self.inner.put_batch(home, payloads)?;
        self.log(&hashes);
        Ok(hashes)
    }

    fn get(&self, home: CompartmentId, hash: &ContentHash) -> Result<Option<Vec<u8>>, PortError> {
        self.inner.get(home, hash)
    }

    fn get_within(
        &self,
        home: CompartmentId,
        hash: &ContentHash,
        bound: u64,
    ) -> Result<BoundedBlob, PortError> {
        self.inner.get_within(home, hash, bound)
    }
}

struct Played {
    body: Vec<u8>,
    puts: Vec<Stored>,
    part_at_forwards: Vec<Result<BoundedBlob, PortError>>,
    manifests: Vec<(ContentHash, Vec<EvidenceRef>)>,
}

fn play(harm: &str) {
    play_with(harm, |file, part| change(file, harm, part));
}

fn change(file: &Path, sql: &str, part: &ContentHash) {
    let peer = Connection::open(file).unwrap();
    let changed = peer.execute(sql, [&part.as_bytes()[..]]).unwrap();
    assert_eq!(changed, 1, "{sql}");
}

fn play_with(harm: &str, plant: impl FnOnce(&Path, &ContentHash)) -> Played {
    let dir = Scratch::new(Path::new(env!("CARGO_TARGET_TMPDIR")), "provider", None);
    let root = dir.made_dir(dir.join("root"));
    dir.made_file(root.join("LAYOUT"));
    let memory = InMemoryPorts::new(7);
    let at = Timestamp::from_millis(1_000);
    memory.clock().set(at);
    let mut ports = memory.ports();
    let blobs = Arc::new(PutLog {
        inner: FsBlobStore::create(&root, Durability::Full).unwrap(),
        records: ports.record_store.clone(),
        puts: Mutex::default(),
    });
    ports.blob_store = blobs.clone();
    dir.made_dir(&root);

    let scope = ScopeId::mint(at, 1).unwrap();
    let home = CompartmentId::of(scope);
    let name: String = scope
        .to_bytes()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    let file = dir.made_database(root.join(name + ".db"));
    let budget = Budget::capped_at(Cost::from_billionths(1 << 50));
    let row = Scope::new(scope, Authority::empty().with_read(home), budget, home, at);
    let source = SourceId::new("builds").unwrap();
    let cursor = SourceCursor::new(source.clone(), 10_000, scope, home, at);
    let rows = Transaction::new()
        .put(Record::Scope(row), Expect::Absent)
        .put(Record::SourceCursor(cursor), Expect::Absent);
    ports.record_store.commit(rows).unwrap();
    let kernel = Kernel::new(ports.clone(), WorkerId::mint(at, 2).unwrap());
    let key = DeliveryKey::new("goal").unwrap();
    let kind = EventKind::new("build").unwrap();
    let arrival = Arrival::new(key, kind, vec![], b"goal".to_vec());
    memory.intake().push(&source, arrival);
    let event = kernel.intake(&source, 8).unwrap().stored[0];
    kernel.bind(event).unwrap().unwrap();

    let body: Vec<u8> = (0..=250).cycle().take(2 * PART + 3_616).collect();
    let part = ContentHash::of(&body[PART..2 * PART]);
    let part_at_forwards = Arc::new(Mutex::new(Vec::new()));
    let (reader, found) = (blobs.clone(), part_at_forwards.clone());
    memory.model_access().on_call(Box::new(move || {
        let read = reader.get_within(home, &part, PART as u64);
        found.lock().unwrap().push(read);
    }));
    let request = RunRequest::ProviderCall(body.clone());
    let runner = Arc::new(InMemoryRunner::default());
    runner.on_submit(Box::new(move |_| {
        Box::new(Asks(vec![request.clone(), request.clone()].into_iter()))
    }));
    let model = ModelVersion::new("model-1").unwrap();
    let policy = ProviderPolicy::new(model, InstructionVersion::new("rules-1").unwrap(), 64);
    let limits = RunLimits::new(100, 600_000, PageLimit::new(4).unwrap());
    let mut worker = Worker::new(ports.clone(), runner.clone(), vec![], limits)
        .unwrap()
        .with_provider(policy, Cost::from_billionths(0));
    assert_eq!(worker.pass().did, PassKind::Claimed);
    assert_eq!(worker.pass().did, PassKind::Started);
    let mut answered = || {
        let did = worker.pass().did;
        let log = runner.log(runner.runs()[0]);
        let answer = matches!(log.last(), Some(RunEvent::Answered(_, RunReply::Model(_))));
        assert!(answer, "{harm}: {did:?}");
    };

    blobs.puts.lock().unwrap().clear();
    answered();
    plant(&file, &part);
    answered();

    let forwards = memory.model_access().forwards();
    assert_eq!(forwards.len(), 2, "{harm}");
    assert!(forwards.iter().all(|sent| sent.body == body), "{harm}");
    let entries = ports.record_store.scan(RecordKind::TraceEntry).unwrap();
    let run = entries
        .into_iter()
        .find_map(|row| match row.into_record() {
            Record::TraceEntry(entry) => Some(entry.run),
            _ => None,
        })
        .unwrap();
    for position in 0..2 {
        let id = run_entry_id(run, TraceLabel::Request, position);
        let prompt = kernel.rebuild_prompt(id).unwrap();
        assert_eq!(prompt.bytes(), body, "{harm}, position {position}");
    }
    let parts = |hash: ContentHash| {
        let bytes = blobs.get(home, &hash).unwrap().unwrap();
        let manifest = Manifest::from_blob(&bytes, &hash).unwrap();
        (hash, manifest.parts().to_vec())
    };
    let manifests = request_manifests(&*ports.record_store).into_iter();
    let played = Played {
        body,
        puts: blobs.puts.lock().unwrap().clone(),
        part_at_forwards: part_at_forwards.lock().unwrap().clone(),
        manifests: manifests.map(parts).collect(),
    };
    drop((worker, kernel, ports, blobs, memory));
    dir.finish();
    played
}

fn plant_cell(file: &Path, part: &ContentHash, cell: &str, kind: &str) {
    let open = || Connection::open(file).unwrap();
    let rewrite = |sql: &str| {
        let peer = open();
        peer.execute_batch("PRAGMA writable_schema = ON").unwrap();
        let table = "UPDATE sqlite_schema SET sql = ?1 WHERE name = 'blob'";
        assert_eq!(peer.execute(table, [sql]), Ok(1), "{sql}");
    };
    let table = "SELECT sql FROM sqlite_schema WHERE name = 'blob'";
    let strict: String = open().query_row(table, [], |row| row.get(0)).unwrap();
    let loose = strict.replace("data BLOB NOT NULL) STRICT", "data)");
    assert_ne!(loose, strict, "the loosened table takes any cell");
    rewrite(&loose);
    let sql = format!("UPDATE blob SET data = {cell} WHERE hash = ?1");
    change(file, &sql, part);
    rewrite(&strict);
    let stands: String = open()
        .query_row(
            "SELECT typeof(data) FROM blob WHERE hash = ?1",
            [&part.as_bytes()[..]],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(stands, kind);
}

#[test]
fn a_shared_part_whose_stored_row_was_changed_is_put_again_over_the_file_store() {
    for harm in [
        "DELETE FROM blob WHERE hash = ?1",
        "UPDATE blob SET data = zeroblob(length(data)) WHERE hash = ?1",
        "UPDATE blob SET data = x'00' WHERE hash = ?1",
        "UPDATE blob SET data = zeroblob(100000) WHERE hash = ?1",
    ] {
        play(harm);
    }
}

#[test]
fn a_shared_part_whose_cell_became_another_type_is_put_again_over_the_file_store() {
    for (cell, kind) in [("NULL", "null"), ("'text'", "text")] {
        let played = play_with(kind, |file, part| plant_cell(file, part, cell, kind));
        let parts: Vec<_> = played.body.chunks(PART).map(ContentHash::of).collect();
        let refs: Vec<_> = parts.iter().copied().map(EvidenceRef::Blob).collect();
        let manifest = played.manifests[0].0;
        assert_eq!(
            played.manifests,
            [(manifest, refs.clone()), (manifest, refs)],
            "{kind}: both requests list the same hash at the same index"
        );
        let stored = |hashes: &[ContentHash], requests_committed| Stored {
            hashes: hashes.to_vec(),
            requests_committed,
        };
        let answer = played.puts[1].hashes[0];
        assert_eq!(
            played.puts,
            [
                stored(&[&parts[..], &[manifest]].concat(), 0),
                stored(&[answer], 1),
                stored(&[manifest], 1),
                stored(&[parts[1]], 1),
                stored(&[answer], 2),
            ],
            "{kind}: the part is put again ahead of the second request's commit"
        );
        let whole = BoundedBlob::Within(played.body[PART..2 * PART].to_vec());
        assert_eq!(
            played.part_at_forwards,
            [Ok(whole.clone()), Ok(whole)],
            "{kind}: the part's bytes stand ahead of each forward"
        );
    }
}
