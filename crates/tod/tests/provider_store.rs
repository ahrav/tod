#![cfg(feature = "blob-fs")]

#[path = "../../tod-blob-fs/tests/support/scratch.rs"]
#[allow(dead_code, reason = "each test binary uses a part of the helper")]
mod scratch;

use std::path::Path;
use std::sync::Arc;

use rusqlite::Connection;
use scratch::Scratch;
use tod_blob_fs::{Durability, FsBlobStore};
use tod_core::ports::intake::Arrival;
use tod_core::ports::record_store::{Expect, PageLimit, Record, RecordKind, Transaction};
use tod_core::ports::runner::{InMemoryRunner, PeerMove, RunEvent, ScriptedPeer};
use tod_core::ports::wiring::InMemoryPorts;
use tod_core::records::{
    Authority, Budget, CompartmentId, ContentHash, Cost, DeliveryKey, EventKind,
    InstructionVersion, ModelVersion, Scope, ScopeId, SourceCursor, SourceId, Timestamp, WorkerId,
};
use tod_core::run::{RunReply, RunRequest};
use tod_core::trace::{TraceLabel, run_entry_id};
use tod_core::verbs::ProviderPolicy;
use tod_kernel::{Kernel, PassKind, RunLimits, Worker};

const PART: usize = 8_192;

struct Asks(std::vec::IntoIter<RunRequest>);

impl ScriptedPeer for Asks {
    fn next(&mut self, _: Option<&RunReply>) -> PeerMove {
        self.0.next().map_or(PeerMove::Hang, PeerMove::Ask)
    }
}

fn play(harm: &str) {
    let dir = Scratch::new(Path::new(env!("CARGO_TARGET_TMPDIR")), "provider", None);
    let root = dir.made_dir(dir.join("root"));
    dir.made_file(root.join("LAYOUT"));
    let memory = InMemoryPorts::new(7);
    let at = Timestamp::from_millis(1_000);
    memory.clock().set(at);
    let mut ports = memory.ports();
    ports.blob_store = Arc::new(FsBlobStore::create(&root, Durability::Full).unwrap());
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

    answered();
    let part = ContentHash::of(&body[PART..2 * PART]);
    let peer = Connection::open(&file).unwrap();
    let changed = peer.execute(harm, [&part.as_bytes()[..]]).unwrap();
    assert_eq!(changed, 1, "{harm}");
    drop(peer);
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
    drop((worker, kernel, ports));
    dir.finish();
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
