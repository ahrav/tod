use std::fs::{self, File};
use std::path::Path;

use tod::stores;
use tod_core::ports::blob_store::BlobStore;
use tod_core::ports::intake::{Arrival, Intake};
use tod_core::ports::record_store::{Expect, Record, RecordKind, RecordStore, Transaction};
use tod_core::predicates::{
    DestinationLog, ExpectedWork, HeldWrite, PlannedTask, Row, RowKind, Snapshot, SourceLog,
    Tally, check_end, check_state,
};
use tod_core::records::{
    Authority, Budget, CompartmentId, Cost, DeliveryId, DeliveryKey, EventKind, EventStatus,
    OperationState, Position, Receipt, Scope, ScopeId, SourceCursor, SourceId, TaskState,
    WaitState,
};
use tod_intake_spool::IntakeSpool;
use tod_store_sqlite::system_clock;

use crate::{DELIVERY, DESTINATION_FILE, SPOOL, STORES, destination, source};

fn delivery_key() -> DeliveryKey {
    DeliveryKey::new(DELIVERY).expect("a delivery key")
}

pub fn create(root: &Path) {
    let made = stores::create(&root.join(STORES)).expect("the stores are made");
    let now = made.records.now().expect("the store's clock reads");
    let scope = ScopeId::mint(now, 1).expect("a time inside the id range");
    let compartment = CompartmentId::of(scope);
    let authority = Authority::empty()
        .with_read(compartment)
        .with_publish(destination());
    let budget = Budget::capped_at(Cost::from_billionths(1));
    let scope_row = Scope::new(scope, authority, budget, compartment, now);
    let cursor = SourceCursor::new(source(), 3_600_000, scope, compartment, now);
    let setup = Transaction::new()
        .put(Record::Scope(scope_row), Expect::Absent)
        .put(Record::SourceCursor(cursor), Expect::Absent);
    made.records.commit(setup).expect("the fixture's rows");
    let spool = IntakeSpool::create(&root.join(SPOOL), system_clock()).expect("the spool is made");
    let kind = EventKind::new("build").expect("a label");
    let arrival = Arrival::new(delivery_key(), kind, vec![], b"goal".to_vec());
    spool
        .append(&source(), &arrival)
        .expect("the delivery is spooled");
    let file = File::create_new(root.join(DESTINATION_FILE)).expect("the destination file");
    file.sync_all().expect("the destination file syncs");
    let dir = File::open(root).expect("the root opens");
    dir.sync_all().expect("the root syncs");
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn field<'a>(line: &'a str, name: &str) -> Option<&'a str> {
    let open = format!("\"{name}\":\"");
    let rest = &line[line.find(&open)? + open.len()..];
    Some(&rest[..rest.find('"')?])
}

fn violations(tally: &Tally) -> Vec<String> {
    tally
        .violations
        .iter()
        .map(|violation| format!("{}/{}", violation.function, violation.clause))
        .collect()
}

fn ordinal(position: Position, base: Position) -> u64 {
    position.get().saturating_sub(base.get())
}

pub fn report(root: &Path) -> Vec<String> {
    let mut lines = Vec::new();
    let opened = match stores::open(&root.join(STORES)) {
        Ok(opened) => opened,
        Err(error) => return vec![format!("stores refused={error:?}")],
    };
    let spool = match IntakeSpool::open(&root.join(SPOOL)) {
        Ok(spool) => spool,
        Err(error) => return vec![format!("spool refused={error:?}")],
    };
    let store = &opened.records;
    let mut rows = Vec::new();
    for kind in RecordKind::ALL {
        rows.extend(store.scan(kind).expect("the store scans"));
    }
    let (mut tasks, mut done, mut tokens) = (0, 0, Vec::new());
    let (mut events, mut handled, mut bound) = (0, 0, 0);
    let (mut operations, mut confirmed, mut receipts) = (0, 0, Vec::new());
    let (mut waits, mut open, mut traces) = (0, 0, 0);
    let (mut cursor_at, mut failure) = (Position::START, false);
    let (mut event_blob, mut operation_blob) = (true, true);
    let mut held = Vec::new();
    for row in &rows {
        match row.record() {
            Record::Task(task) => {
                tasks += 1;
                done += usize::from(task.state == TaskState::Done);
                tokens.push(task.fencing_token.get());
            }
            Record::Event(event) => {
                events += 1;
                handled += usize::from(event.status == EventStatus::Handled);
                bound += usize::from(event.task.is_some());
                let blob = opened.blobs.get(event.compartment, &event.payload_hash);
                event_blob &= matches!(blob, Ok(Some(_)));
            }
            Record::Operation(operation) => {
                operations += 1;
                confirmed += usize::from(operation.state == OperationState::Confirmed);
                receipts.extend(operation.receipt.iter().map(|r| r.as_str().to_owned()));
                let blob = opened
                    .blobs
                    .get(operation.compartment, &operation.payload_hash);
                operation_blob &= matches!(blob, Ok(Some(_)));
                held.push((hex(operation.id.as_bytes()), operation.id));
            }
            Record::Wait(wait) => {
                waits += 1;
                open += usize::from(wait.state == WaitState::Open);
            }
            Record::SourceCursor(cursor) => {
                cursor_at = cursor.position;
                failure = cursor.last_failure.is_some();
            }
            Record::TraceEntry(_) => traces += 1,
            _ => {}
        }
    }
    let unfed = SourceId::new("whole-unfed").expect("a source name");
    let base = spool.acked(&unfed).expect("the spool's base reads");
    let acked = spool.acked(&source()).expect("the acknowledged position");
    let last = spool.last(&source()).expect("the last position");
    let unread = spool
        .read(&source(), Position::START, 64)
        .map(|batch| batch.arrivals().len());
    let text = fs::read_to_string(root.join(DESTINATION_FILE)).expect("the destination file");
    let whole = text.is_empty() || text.ends_with('\n');
    let (mut writes, mut unowned) = (Vec::new(), 0);
    for line in text.split_terminator('\n') {
        let key = field(line, "key").unwrap_or_default();
        let receipt = field(line, "receipt").and_then(|text| Receipt::new(text).ok());
        match (held.iter().find(|(text, _)| text == key), receipt) {
            (Some((_, id)), Some(receipt)) => writes.push(HeldWrite::new(*id, receipt)),
            _ => unowned += 1,
        }
    }
    let sends = writes.iter().map(|write| write.operation).collect();
    let log = SourceLog::new(
        source(),
        vec![delivery_key()],
        ordinal(cursor_at, base) as usize,
        ordinal(acked, base) as usize,
    );
    let at = store.now().expect("the store's clock reads");
    let line_count = text.split_terminator('\n').count();
    let destinations = [DestinationLog::new(destination(), writes, sends)];
    let snapshot = Snapshot::new(at, rows, [log], destinations);
    let delivery = DeliveryId::new(source(), delivery_key());
    let planned = PlannedTask::new(
        vec![Row::new(delivery, RowKind::Effect(destination()))],
        false,
    );
    let expected = ExpectedWork::new(vec![planned]);
    lines.push(format!("tasks total={tasks} done={done}"));
    lines.push(format!(
        "events total={events} handled={handled} bound={bound}"
    ));
    lines.push(format!(
        "operations total={operations} confirmed={confirmed} receipts={receipts:?}"
    ));
    lines.push(format!("waits total={waits} open={open}"));
    lines.push(format!(
        "cursor ordinal={} failure={failure}",
        ordinal(cursor_at, base)
    ));
    lines.push(format!(
        "spool acked={} last={} unread={unread:?}",
        ordinal(acked, base),
        ordinal(last, base)
    ));
    lines.push(format!(
        "destination lines={line_count} unowned={unowned} whole={whole}"
    ));
    lines.push(format!(
        "blobs event={event_blob} operation={operation_blob}"
    ));
    lines.push(format!(
        "oracle state={:?} end={:?}",
        violations(&check_state(&snapshot)),
        violations(&check_end(&snapshot, &expected))
    ));
    lines.push(format!("~ tokens={tokens:?} traces={traces}"));
    lines
}
