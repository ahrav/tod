use std::fs::{self, File};
use std::path::Path;

use tod::stores;
use tod_core::ports::blob_store::BlobStore;
use tod_core::ports::intake::Arrival;
use tod_core::ports::record_store::{Expect, Record, RecordKind, RecordStore, Transaction};
use tod_core::predicates::{
    DestinationLog, ExpectedWork, HeldWrite, PlannedTask, Row, RowKind, Snapshot, SourceLog, Tally,
    check_end, check_state,
};
use tod_core::records::{
    Authority, Budget, CompartmentId, CorrelationId, Cost, DeliveryId, DeliveryKey, EventKind,
    EventStatus, OperationState, Position, Receipt, Scope, ScopeId, SourceCursor, TaskState,
    Timestamp, WaitState, WorkerId,
};
use tod_intake_spool::IntakeSpool;
use tod_store_sqlite::system_clock;

use crate::standins::{FileCompute, FileSandbox, billed};
use crate::{
    DESTINATION_FILE, Plan, SPOOL, STORES, destination, fed, goals, plan, source, source_of,
    sources,
};

pub fn goal_key(goal: usize) -> DeliveryKey {
    DeliveryKey::new(&format!("goal-{goal}")).expect("a delivery key")
}

pub fn goal_arrival(goal: usize) -> Arrival {
    let kind = EventKind::new("build").expect("a label");
    let payload = format!("goal {goal}").into_bytes();
    Arrival::new(goal_key(goal), kind, vec![], payload)
}

/// Appends the last `fed()` goals through a spool handle of its own, one each millisecond, while the hosts
/// run. A refused append is written to the standard error and tried again on a new handle.
pub fn feed(root: &Path) {
    if crate::replace::after().is_some() {
        return crate::replace::feed(root);
    }
    if let Some(gap) = crate::number(crate::feed::GAP_MS) {
        return crate::feed::paced(root, gap);
    }
    let open = || IntakeSpool::open(&root.join(SPOOL)).expect("the feeder's spool handle opens");
    let mut spool = open();
    for goal in goals() - fed() + 1..=goals() {
        let started = std::time::Instant::now();
        while let Err(error) = spool.append(&source(), &goal_arrival(goal)) {
            eprintln!("feed: goal {goal}: {:?} {}", error.kind(), error.detail());
            std::thread::sleep(std::time::Duration::from_millis(5));
            spool = open();
        }
        let took = started.elapsed().as_millis();
        if took > 100 {
            eprintln!("feed: goal {goal} took {took} ms");
        }
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
}

/// The key of the completion that the host's producer appends for the wait `correlation`.
pub fn completion_key(correlation: CorrelationId) -> DeliveryKey {
    DeliveryKey::new(&format!("done-{correlation}")).expect("a delivery key")
}

pub fn create(root: &Path) {
    let made = stores::create(&root.join(STORES)).expect("the stores are made");
    let now = made.records.now().expect("the store's clock reads");
    let scope = ScopeId::mint(now, 1).expect("a time inside the id range");
    let compartment = CompartmentId::of(scope);
    let authority = Authority::empty()
        .with_read(compartment)
        .with_publish(destination());
    let cap = crate::number(crate::CAP).map_or(1_000_000_000, |cap| cap as u64);
    let budget = Budget::capped_at(Cost::from_billionths(cap));
    let scope_row = Scope::new(scope, authority, budget, compartment, now);
    let stale_after = crate::number(crate::STALE_MS).map_or(3_600_000, |millis| millis as u64);
    let mut setup = Transaction::new().put(Record::Scope(scope_row), Expect::Absent);
    for source in sources() {
        let cursor = SourceCursor::new(source, stale_after, scope, compartment, now);
        setup = setup.put(Record::SourceCursor(cursor), Expect::Absent);
    }
    made.records.commit(setup).expect("the fixture's rows");
    let spool = IntakeSpool::create(&root.join(SPOOL), system_clock()).expect("the spool is made");
    if let Some(near) = crate::number(crate::replace::NEAR) {
        let base = spool.acked(&source()).expect("the spool's base reads");
        let at = base.get() as i64 + (1 << 20) - near as i64;
        let file = root.join(SPOOL).join("spool.db");
        let planted = rusqlite::Connection::open(file).and_then(|connection| {
            connection.execute(
                "INSERT INTO source (name, last, acked) VALUES (?1, ?2, ?2)",
                rusqlite::params![source().as_str().as_bytes(), at],
            )
        });
        assert_eq!(planted, Ok(1), "the source's row is stored");
    }
    for goal in 1..=goals() - fed() {
        spool
            .append(&source_of(goal), &goal_arrival(goal))
            .expect("the delivery is spooled");
    }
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

pub fn report(root: &Path) -> Vec<String> {
    let opened = match stores::open(&root.join(STORES)) {
        Ok(opened) => opened,
        Err(error) => return vec![format!("stores refused={error:?}")],
    };
    let replacing = crate::replace::after().is_some();
    if !replacing && let Err(error) = IntakeSpool::open(&root.join(SPOOL)) {
        return vec![format!("spool refused={error:?}")];
    }
    let store = &opened.records;
    let mut rows = Vec::new();
    for kind in RecordKind::ALL {
        rows.extend(store.scan(kind).expect("the store scans"));
    }
    let (mut tasks, mut done, mut cancelled, mut tokens) = (0, 0, 0, Vec::new());
    let (mut events, mut handled, mut bound) = (0, 0, 0);
    let (mut operations, mut confirmed, mut receipts) = (0, 0, 0);
    let (mut waits_total, mut open, mut traces) = (0, 0, 0);
    let (mut cursors, mut failure) = (std::collections::BTreeMap::new(), false);
    let (mut event_blob, mut operation_blob) = (true, true);
    let (mut held, mut ids, mut owners) = (Vec::new(), Vec::new(), Vec::new());
    let (mut spends, mut holds, mut settled, mut reserved) = (0, 0, 0_u64, 0_u64);
    let (mut labels, mut traced, mut faulted) = (std::collections::BTreeMap::new(), 0_u64, 0_u64);
    let (mut wait_ids, mut wait_lines) = (Vec::new(), Vec::new());
    let (mut wait_states, mut completions) = ([0_usize; 4], Vec::new());
    let (mut stood, mut task_waits, mut tool_notes) = (Vec::new(), Vec::new(), Vec::new());
    let mut task_operations = Vec::new();
    let now = store.now().map_or(0, |now| now.as_millis());
    let all = sources();
    let mut logs: Vec<Vec<DeliveryKey>> = vec![Vec::new(); all.len()];
    let laid = 1..=goals() - fed();
    let pushed = &mut logs[0];
    if replacing {
        pushed.extend(laid.map(goal_key));
    } else {
        pushed.extend((1..=goals()).map(goal_key));
    }
    if replacing {
        for (feeder, log) in logs.iter_mut().enumerate() {
            let fed_goals = crate::replace::fed_order(root, feeder);
            log.extend(fed_goals.into_iter().map(goal_key));
        }
    }
    let (first, others) = logs.split_first_mut().expect("a source");
    let pushed = first;
    for row in &rows {
        match row.record() {
            Record::Task(task) => {
                tasks += 1;
                done += usize::from(task.state == TaskState::Done);
                cancelled += usize::from(task.state == TaskState::Cancelled);
                tokens.push(task.fencing_token.get());
                ids.push(task.id.to_string());
                let ended = matches!(task.state, TaskState::Done | TaskState::Cancelled);
                if !ended && task.grants_since_step >= tod_core::verbs::RESTART_BOUND {
                    stood.push(task.id);
                }
            }
            Record::Event(event) => {
                events += 1;
                handled += usize::from(event.status == EventStatus::Handled);
                bound += usize::from(event.task.is_some());
                let blob = opened.blobs.get(event.compartment, &event.payload_hash);
                event_blob &= matches!(blob, Ok(Some(_)));
                owners.push((event.delivery_id.key().clone(), event.task));
                if let Some(correlation) = event.correlation_id {
                    completions.push((correlation, event.task));
                }
            }
            Record::Operation(operation) => {
                operations += 1;
                confirmed += usize::from(operation.state == OperationState::Confirmed);
                receipts += usize::from(operation.receipt.is_some());
                task_operations.push(operation.task);
                let blob = opened
                    .blobs
                    .get(operation.compartment, &operation.payload_hash);
                operation_blob &= matches!(blob, Ok(Some(_)));
                held.push((hex(operation.id.as_bytes()), operation.id));
            }
            Record::Wait(wait) => {
                waits_total += 1;
                open += usize::from(wait.state == WaitState::Open);
                if !plan().tools() {
                    pushed.push(completion_key(wait.correlation_id));
                }
                wait_ids.push((wait.correlation_id, wait.task));
                let call = tod_core::verbs::CallKind::Tool;
                let note = tod_core::verbs::call_note_id(call, wait.correlation_id, wait.created_at);
                task_waits.push((wait.task, wait.created_at, wait.state, wait.deadline.as_millis(), note));
                let state = match wait.state {
                    WaitState::Open => 0,
                    WaitState::Completed => 1,
                    WaitState::TimedOut => 2,
                    WaitState::Cancelled => 3,
                };
                wait_states[state] += 1;
                wait_lines.push(format!(
                    "{:?} deadline in {} ms",
                    wait.state,
                    wait.deadline.as_millis().saturating_sub(now)
                ));
            }
            Record::Spend(spend) => {
                spends += 1;
                holds += spend.holds.len();
                settled += spend.settled.billionths();
                reserved += spend
                    .holds
                    .iter()
                    .map(|hold| hold.amount.billionths())
                    .sum::<u64>();
            }
            Record::SourceCursor(cursor) => {
                cursors.insert(cursor.source.clone(), cursor.position);
                failure |= cursor.last_failure.is_some();
            }
            Record::TraceEntry(entry) => {
                traces += 1;
                let label = entry.kind.as_str().to_owned();
                if label == "output" || label == "late-output" {
                    traced += entry.cost.billionths();
                }
                if label == "fault" {
                    faulted += entry.cost.billionths();
                }
                *labels.entry(label).or_insert(0_usize) += 1;
            }
            Record::Note(note) => tool_notes.push(note.id),
            _ => {}
        }
    }
    let stood_line = {
        let mut sorts = std::collections::BTreeMap::new();
        let mut with_operation = 0_usize;
        for task in &stood {
            let of_task = task_waits.iter().filter(|(of, ..)| of == task);
            let sort = match of_task.max_by_key(|(_, created, ..)| *created) {
                None => "no wait".to_owned(),
                Some((_, _, state, deadline, note)) => {
                    let tool = note.is_some_and(|id| tool_notes.contains(&id));
                    let call = if tool { "tool call" } else { "wait" };
                    let limit = if *deadline <= now { "past" } else { "ahead" };
                    format!("{state:?} {call}, deadline {limit}")
                }
            };
            *sorts.entry(sort).or_insert(0_usize) += 1;
            with_operation += usize::from(task_operations.contains(task));
        }
        format!(
            "~ stood tasks={} by newest wait={sorts:?} with an operation={with_operation}",
            stood.len()
        )
    };
    // Under the tool plan the completions pushed are those of the jobs the sandbox accepted.
    if plan().tools() {
        for (job, _) in FileSandbox::new(root).accepted() {
            if let Ok(correlation) = job.parse::<CorrelationId>() {
                pushed.push(completion_key(correlation));
            }
        }
    }
    let at_cursor = |source: &tod_core::records::SourceId| {
        let at = cursors.get(source).copied();
        at.unwrap_or(Position::START)
    };
    let facts = match crate::replace::facts(root, &source(), at_cursor(&source())) {
        Ok(facts) => facts,
        Err(line) => return vec![line],
    };
    let mut unread = facts.unread.map_err(|error| format!("{error:?}"));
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
    let line_count = text.split_terminator('\n').count();
    let sends = writes.iter().map(|write| write.operation).collect();
    let stored = facts.stored;
    // A producer of a second or a restarted host appends a completion again under its key, and the source's
    // log lists every append.
    let appended = facts.appended;
    let repeated = pushed.get(goals()).cloned();
    for _ in pushed.len()..appended {
        pushed.extend(repeated.clone());
    }
    let log = SourceLog::new(source(), pushed.clone(), stored, facts.acked);
    let mut source_logs = vec![log];
    let (mut appended, mut drained, mut notes) = (appended, facts.drained, vec![facts.note]);
    for (source, keys) in all.iter().skip(1).zip(others.iter()) {
        let facts = match crate::replace::facts(root, source, at_cursor(source)) {
            Ok(facts) => facts,
            Err(line) => return vec![line],
        };
        appended += facts.appended;
        drained &= facts.drained;
        unread = match (unread, facts.unread) {
            (Ok(total), Ok(more)) => Ok(total + more),
            (Err(error), _) => Err(error),
            (_, Err(error)) => Err(format!("{error:?}")),
        };
        notes.push(facts.note);
        let log = SourceLog::new(source.clone(), keys.clone(), facts.stored, facts.acked);
        source_logs.push(log);
    }
    let at = store.now().expect("the store's clock reads");
    let destinations = [DestinationLog::new(destination(), writes, sends)];
    let snapshot = Snapshot::new(at, rows, source_logs, destinations);
    let planned = (1..=goals()).map(|goal| {
        let key = goal_key(goal);
        let owner = owners.iter().find(|(held, _)| *held == key);
        let waited = owner
            .and_then(|(_, task)| task.as_ref())
            .and_then(|task| task.to_string().parse::<CorrelationId>().ok());
        let called = owner
            .and_then(|(_, task)| task.as_ref())
            .and_then(|task| wait_ids.iter().find(|(_, of)| of == task))
            .map(|(correlation, _)| *correlation);
        let kind = match (plan(), waited, called) {
            (Plan::Tool | Plan::Agent, _, Some(correlation))
            | (Plan::Wait, Some(correlation), _) => RowKind::Wait(correlation),
            _ => RowKind::Effect(destination()),
        };
        let row = Row::new(DeliveryId::new(source_of(goal), key), kind);
        PlannedTask::new(vec![row], cancelled > 0)
    });
    let expected = ExpectedWork::new(planned.collect());
    if std::env::var_os(crate::replace::LATE_FEED).is_some() {
        let delivery = DeliveryId::new(source(), goal_key(goals() + 1));
        let stored = matches!(store.event_by_delivery(&delivery), Ok(Some(_)));
        notes.push(format!(
            "~ late delivery of the first source: event stored={stored}"
        ));
    }
    let mut lines = vec![
        format!("tasks total={tasks} done={done} cancelled={cancelled}"),
        format!("events total={events} handled={handled} bound={bound}"),
        format!("operations total={operations} confirmed={confirmed} receipts={receipts}"),
        format!("waits total={waits_total} open={open}"),
        format!("cursor failure={failure}"),
        format!("spool drained={drained} unread={unread:?}"),
        format!("destination lines={line_count} unowned={unowned} whole={whole}"),
        format!("blobs event={event_blob} operation={operation_blob}"),
        format!(
            "oracle state={:?} end={:?}",
            violations(&check_state(&snapshot)),
            violations(&check_end(&snapshot, &expected))
        ),
        format!("~ tokens={tokens:?} traces={traces} appended={appended}"),
        stood_line,
        format!(
            "~ waits open={} completed={} timed_out={} cancelled={}; completions {} of {} bound to their \
             wait's task",
            wait_states[0],
            wait_states[1],
            wait_states[2],
            wait_states[3],
            completions
                .iter()
                .filter(|(correlation, task)| {
                    let held = wait_ids.iter().find(|(wait, _)| wait == correlation);
                    held.is_some_and(|(_, of)| Some(*of) == *task)
                })
                .count(),
            completions.len()
        ),
        format!("~ tasks={}", ids.join(",")),
    ];
    lines.extend(notes);
    let mut judged = 9;
    if plan().models() {
        let (calls, bill) = billed(root);
        let mut broken = Vec::new();
        // The spend row covers what the model answered, and settles no more than that and the charges of
        // the stored faults.
        if settled + reserved < bill {
            broken.push("the row covers less than the bill");
        }
        if settled > bill + faulted {
            broken.push("settled above the bill and the faults' charges");
        }
        if traced > bill {
            broken.push("stored outcomes above the bill");
        }
        if spends > 1 {
            broken.push("more than one spend row");
        }
        lines.insert(judged, format!("money rule={broken:?}"));
        judged += 1;
        lines.push(format!(
            "~ money calls={calls} bill={bill} traced={traced} faulted={faulted} settled={settled} \
             holds={holds} reserved={reserved} entries={labels:?}"
        ));
    }
    if plan().tools() {
        let started = FileCompute::new(root).started();
        let accepted = FileSandbox::new(root).accepted();
        let mut broken = Vec::new();
        let waited = |job: &str| wait_ids.iter().any(|(wait, _)| wait.to_string() == job);
        if accepted.iter().any(|(job, _)| !waited(job)) {
            broken.push("a job with no wait row");
        }
        let ran = |wait: &CorrelationId| accepted.iter().any(|(job, _)| *job == wait.to_string());
        if wait_ids.iter().any(|(wait, _)| !ran(wait)) {
            broken.push("a wait with no job");
        }
        if started
            .iter()
            .any(|instance| !ids.contains(&instance.owner))
        {
            broken.push("an instance of no task");
        }
        if started.len() > ids.len() {
            broken.push("more instances than tasks");
        }
        lines.insert(judged, format!("tool rule={broken:?}"));
        let live = started.iter().filter(|instance| instance.live).count();
        lines.push(format!(
            "~ tool instances={} live={live} jobs={} waits={wait_lines:?}",
            started.len(),
            accepted.len()
        ));
    }
    lines
}

pub const STAND_ROWS: &str = "TOD_WHOLE_STAND_ROWS";
pub const STAND_HELD: &str = "TOD_WHOLE_STAND_HELD";
pub const STAND_SUBJECTS: &str = "TOD_WHOLE_STAND_SUBJECTS";

/// Rewrites up to `TOD_WHOLE_STAND_ROWS` unleased `Pending` task rows as rows at the restart bound: 11 grants
/// since a step, a holder that names no live worker, and a lease that expired a few milliseconds ago.
pub fn stand_rows(root: &Path) {
    let opened = stores::open(&root.join(STORES)).expect("the stores open");
    let now = opened.records.now().expect("the store's clock reads");
    let holder = WorkerId::mint(now, 40).expect("a time inside the id range");
    let wanted = crate::number(STAND_ROWS).unwrap_or(0);
    let held = crate::number(STAND_HELD);
    let subjects = crate::number(STAND_SUBJECTS).unwrap_or(0);
    let mut events = std::collections::BTreeMap::new();
    if subjects > 0 {
        for row in opened.records.scan(RecordKind::Event).expect("the events scan") {
            let version = row.version();
            if let Record::Event(event) = row.into_record()
                && let Some(task) = event.task
            {
                events.insert(task, (event, version));
            }
        }
    }
    let (mut made, mut widened) = (0, 0);
    for row in opened.records.scan(RecordKind::Task).expect("the tasks scan") {
        if made == wanted {
            break;
        }
        let version = row.version();
        let Record::Task(mut task) = row.into_record() else {
            continue;
        };
        if task.state != TaskState::Pending || task.lease_holder.is_some() {
            continue;
        }
        let expired = now.as_millis() - 1 - (wanted - made) as u64;
        task.lease_holder = Some(holder);
        task.lease_expires_at = Some(Timestamp::from_millis(expired));
        task.grants_since_step = 11;
        if let Some(term) = held {
            task.state = TaskState::Running;
            task.lease_expires_at = Some(Timestamp::from_millis(now.as_millis() + term as u64));
            task.grants_since_step = 1;
        }
        let id = task.id;
        let put = Transaction::new().put(Record::Task(task), Expect::Version(version));
        opened.records.commit(put).expect("the made row commits");
        made += 1;
        if let Some((mut event, version)) = events.remove(&id) {
            let subject = tod_core::records::SubjectId::mint(now, 0).expect("a time inside the id range");
            event.subjects = vec![subject; subjects];
            let put = Transaction::new().put(Record::Event(event), Expect::Version(version));
            opened.records.commit(put).expect("the widened event commits");
            widened += 1;
        }
    }
    println!("stand-rows made={made} wanted={wanted} held={held:?} subjects={subjects} widened={widened}");
}
