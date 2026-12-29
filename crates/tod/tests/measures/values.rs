use std::fs::{self, File};
use std::path::{Path, PathBuf};

use tod::serve::layout::SINK;
use tod::stores::{BLOBS, RECORDS, beside};
use tod_core::ports::destination::Destination;
use tod_core::ports::record_store::{Expect, Record, RecordKind, RecordStore, Transaction};
use tod_core::records::{
    CompartmentId, ContentHash, Cost, DeliveryId, DeliveryKey, EffectKind, Event, EventId,
    EventKind, FencingToken, OperationId, PayloadRef, RunId, Scope, ScopeId, Serves, Task, TaskId,
    TaskState, Timestamp, TraceEntry, TraceId, TraceKind,
};
use tod_destination_file::FileDestination;
use tod_store_sqlite::FILE_NAME;

use crate::root::{ALPHA, BETA, NEW, Root, START, bundle, made, private, source};
use crate::{of_two_projects, prints};

const RECORDS_LIMIT: u64 = 58_277_888;
const COMPARTMENT_LIMIT: u64 = 82_993_664;
const DAY: u64 = 86_400_000;
const AT: u64 = START + 2 * DAY;
const DELAY: &str = "contention_delay_s";
const SHARED: &str = "runs_over_host";

struct Load<'r> {
    root: &'r Root,
    scope: Scope,
    drawn: u128,
    rows: Vec<Record>,
}

impl<'r> Load<'r> {
    fn new(root: &'r Root) -> Self {
        let (scope, rows) = (root.scope("triage"), Vec::new());
        Self {
            root,
            scope,
            drawn: 0,
            rows,
        }
    }

    fn mint<T>(&mut self, mint: fn(Timestamp, u128) -> Option<T>) -> T {
        self.drawn += 1;
        mint(Timestamp::from_millis(START), self.drawn).expect("an id")
    }

    fn event(&mut self, task: Option<TaskId>, at: u64) {
        let id = self.mint(EventId::mint);
        let key = DeliveryKey::new(&id.to_string()).expect("a key");
        let mut event = Event::new(
            id,
            DeliveryId::new(source("triage"), key),
            EventKind::new("feed.dst").expect("a kind"),
            ContentHash::of(b""),
            self.scope.id,
            self.scope.compartment,
            Timestamp::from_millis(at),
        );
        event.task = task;
        self.rows.push(Record::Event(event));
    }

    fn entry(&mut self, task: TaskId, kind: &str, at: u64) {
        let (id, run) = (self.mint(TraceId::mint), self.mint(RunId::mint));
        self.rows.push(Record::TraceEntry(TraceEntry::new(
            id,
            task,
            run,
            TraceKind::new(kind).expect("a kind"),
            PayloadRef::Stored(ContentHash::of(b"")),
            Cost::from_billionths(0),
            self.scope.id,
            self.scope.compartment,
            Timestamp::from_millis(at),
        )));
    }

    fn task(&mut self, arrival: u64, state: TaskState, token: u64) -> TaskId {
        let id = self.mint(TaskId::mint);
        let (scope, at) = (&self.scope, Timestamp::from_millis(arrival));
        let mut task = Task::new(id, Serves::Goal, scope.id, scope.compartment, at);
        task.state = state;
        task.fencing_token = FencingToken::new(token).expect("a token");
        self.rows.push(Record::Task(task));
        self.event(Some(id), arrival);
        id
    }

    fn unclaimed(&mut self, arrival: u64) {
        self.task(arrival, TaskState::Pending, FencingToken::INITIAL.get());
    }

    fn ran(&mut self, arrival: u64, run: u64) -> TaskId {
        let id = self.task(arrival, TaskState::Done, 1);
        self.entry(id, "checkpoint", run);
        id
    }

    fn plant(&mut self) {
        let rows = self.rows.drain(..);
        let planted = rows.fold(Transaction::new(), |rows, row| {
            rows.put(row, Expect::Absent)
        });
        let stores = self.root.stores();
        stores.records.commit(planted).expect("the planted rows");
    }
}

#[test]
fn the_delay_reads_the_window_s_tasks_from_the_first_event_to_the_first_run() {
    let root = Root::new("values-delay");
    let data = root.data();
    prints(&data, DELAY, "0");
    let mut load = Load::new(&root);
    let own = load.ran(AT + 30_000, AT + 200_000);
    load.event(Some(own), AT);
    load.event(Some(own), AT + 20_000);
    load.entry(own, "checkpoint", AT + 90_000);
    load.entry(own, "checkpoint", AT + 150_000);
    load.entry(own, "request", AT + 10_000);
    load.plant();
    prints(&data, DELAY, "90");
    let start = AT + 30_000 - DAY;
    let early = load.ran(start - 1, AT);
    load.event(Some(early), start);
    let (cancelled, running, pending) =
        (TaskState::Cancelled, TaskState::Running, TaskState::Pending);
    for (state, token) in [(cancelled, 0), (cancelled, 1), (running, 1), (pending, 1)] {
        load.task(AT - 500_000, state, token);
    }
    load.plant();
    prints(&data, DELAY, "90");
    load.unclaimed(AT - 65_999);
    load.plant();
    prints(&data, DELAY, "95");
    load.ran(start, start + 100_000);
    load.plant();
    prints(&data, DELAY, "100");
    for _ in 0..16 {
        load.ran(AT, AT + 1_000);
    }
    load.plant();
    prints(&data, DELAY, "100");
    root.finish();
}

#[test]
fn the_delay_of_twenty_tasks_is_the_wait_at_rank_19_in_whole_seconds() {
    let root = Root::new("values-rank");
    let mut load = Load::new(&root);
    let mut delay = |waits: &[u64], value| {
        for wait in waits {
            load.ran(AT, AT + wait);
        }
        load.plant();
        prints(&root.data(), DELAY, value);
    };
    let seconds = |of: std::ops::RangeInclusive<u64>| of.map(|n| n * 1_000);
    let eleven: Vec<_> = [91_000].into_iter().chain(seconds(1..=10)).collect();
    delay(&eleven, "91");
    let nine: Vec<_> = [90_999].into_iter().chain(seconds(11..=18)).collect();
    delay(&nine, "90");
    root.finish();
}

#[test]
fn the_rank_counts_each_task_with_an_event_and_a_wait_though_it_be_of_no_time() {
    let root = Root::new("values-nineteen");
    let data = root.data();
    let mut load = Load::new(&root);
    load.event(None, AT - 900_000);
    for seconds in 1..=19 {
        load.ran(AT, AT + seconds * 1_000);
    }
    load.task(AT, TaskState::Cancelled, 1);
    load.plant();
    prints(&data, "contention_delay_s", "19");
    load.ran(AT, AT);
    load.plant();
    prints(&data, "contention_delay_s", "18");
    let unnamed = load.task(AT, TaskState::Done, 1);
    load.rows.pop();
    load.entry(unnamed, "checkpoint", AT + 900_000);
    load.plant();
    prints(&data, "contention_delay_s", "18");
    let rowless = load.mint(TaskId::mint);
    load.event(Some(rowless), AT);
    load.entry(rowless, "checkpoint", AT + 900_000);
    load.plant();
    prints(&data, "contention_delay_s", "19");
    root.finish();
}

#[test]
fn the_shared_time_counts_once_the_time_in_which_two_or_more_tasks_are_late() {
    let root = Root::new("values-shared");
    let data = root.data();
    let mut load = Load::new(&root);
    load.event(None, AT);
    let (first, second) = (AT - 500_000, AT - 430_000);
    load.event(None, first);
    load.event(None, second);
    load.ran(first, first + 200_999);
    load.plant();
    prints(&data, SHARED, "0");
    load.ran(second, second + 60_000);
    load.plant();
    prints(&data, SHARED, "0");
    load.ran(second, second + 130_999);
    load.plant();
    prints(&data, SHARED, "70");
    load.ran(second, second + 130_999);
    load.plant();
    prints(&data, SHARED, "70");
    let (first, second) = (first - 3_600_000, second - 3_600_000);
    load.ran(first, first + 200_999);
    load.ran(second, second + 130_999);
    load.plant();
    prints(&data, SHARED, "141");
    root.finish();
    for (name, run) in [("values-unrun", None), ("values-past", Some(AT + 100_000))] {
        eprintln!("the root {name}");
        let root = Root::new(name);
        let mut load = Load::new(&root);
        load.event(None, AT);
        for arrival in [AT - 3 * DAY, AT - 2 * DAY] {
            match run {
                Some(run) => _ = load.ran(arrival, run),
                None => load.unclaimed(arrival),
            }
        }
        load.plant();
        prints(&root.data(), SHARED, "86400");
        root.finish();
    }
}

#[test]
fn an_arrival_within_60_s_of_the_largest_time_is_late_for_no_time() {
    let root = Root::new("values-largest");
    let mut load = Load::new(&root);
    load.event(None, u64::MAX);
    load.unclaimed(u64::MAX - 1_000);
    load.unclaimed(u64::MAX - 1_000);
    load.plant();
    prints(&root.data(), SHARED, "0");
    root.finish();
}

#[test]
fn two_tasks_late_one_behind_the_other_share_no_second() {
    let root = Root::new("values-touch");
    let mut load = Load::new(&root);
    load.event(None, AT);
    let first = AT - 500_000;
    load.ran(first, first + 100_000);
    load.ran(first + 40_000, first + 140_000);
    load.plant();
    prints(&root.data(), "runs_over_host", "0");
    root.finish();
}

#[test]
fn each_judged_bundle_of_the_service_has_a_first_run_and_a_pause_stands_in_its_wait() {
    let root = Root::new("values-service");
    let pause = |at| {
        let mut scope = root.scope("triage");
        scope.paused_at = at;
        root.put(Record::Scope(scope));
    };
    pause(Some(Timestamp::from_millis(START)));
    root.append("triage", &bundle("1", 7));
    root.append("triage", &bundle("2", 8));
    root.service(&[], Some(NEW)).idle();
    root.clock.advance(90_000);
    root.append("triage", &bundle("3", 9));
    root.service(&[], Some(NEW)).idle();
    let unbound = |row| match row {
        Record::Event(event) if event.task.is_none() => event.created_at.as_millis(),
        other => panic!("an event that no task holds: {other:?}"),
    };
    let events = root.rows(RecordKind::Event).into_iter();
    let mut times: Vec<_> = events.map(unbound).collect();
    times.sort_unstable();
    assert_eq!(times, [START, START, START + 90_000], "all are taken in");
    let data = root.data();
    prints(&data, DELAY, "0");
    prints(&data, SHARED, "0");
    pause(None);
    root.run(&[], Some(NEW));
    assert_eq!(root.lines().len(), 3, "each bundle is judged");
    prints(&data, DELAY, "90");
    prints(&data, SHARED, "30");
    root.finish();
}

#[test]
fn a_task_bound_ahead_of_a_standing_pause_waits_through_it_to_the_last_event() {
    let root = Root::new("values-paused");
    let mut scope = root.scope("triage");
    scope.paused_at = Some(Timestamp::from_millis(AT + 1_000));
    root.put(Record::Scope(scope));
    let mut load = Load::new(&root);
    load.unclaimed(AT);
    load.unclaimed(AT);
    load.event(None, AT + 90_000);
    load.plant();
    let data = root.data();
    prints(&data, DELAY, "90");
    prints(&data, SHARED, "30");
    root.finish();
}

fn projects(data: &Path, [onboarded, spanned, changes]: [&str; 3]) {
    prints(data, "projects_onboarded", onboarded);
    prints(data, "projects_spanned", spanned);
    prints(data, "cross_project_changes", changes);
}

#[test]
fn a_root_with_no_project_reads_0_for_each_measure_and_names_the_absent_kind() {
    let (root, _) = made("values-none", &[], &[("triage", bundle("1", 7))]);
    let data = root.data();
    projects(&data, ["0", "0", "0"]);
    let absent = r#"0, "absent": "claim""#;
    prints(&data, "relationship_rediscoveries", absent);
    for measure in [
        "contention_delay_s",
        "hot_bytes_over_limit",
        "runs_over_host",
    ] {
        prints(&data, measure, "0");
    }
    let bare = Root::bare("values-bare");
    prints(&bare.data(), "projects_onboarded", "0");
    bare.finish();
    root.finish();
}

fn deliver(root: &Root, kind: &str, payload: &str) {
    let rows = root.rows(RecordKind::Operation);
    let Some(Record::Operation(mut row)) = rows.into_iter().next() else {
        panic!("a root with a sent report");
    };
    let kind = EffectKind::new(kind).expect("a kind");
    let task = (row.compartment, row.task, Serves::Goal);
    row.id = OperationId::derive(task.0, task.1, task.2, &kind, &private());
    row.payload_hash = ContentHash::of(payload.as_bytes());
    let sink = FileDestination::open(&root.data().join(SINK)).expect("the sink");
    let sent = sink.deliver(&row, payload.as_bytes());
    sent.expect("a line of the sink");
}

#[test]
fn a_moved_scope_and_a_payload_that_names_no_project_leave_the_other_counts() {
    let (root, _) = of_two_projects("values-projects");
    let data = root.data();
    let mut below = root.scope(ALPHA);
    below.id = Load::new(&root).mint(ScopeId::mint);
    below.scope = below.id;
    root.put(Record::Scope(below));
    let mut moved = root.scope(BETA);
    moved.parent = Some(root.scope("intake").id);
    root.put(Record::Scope(moved));
    deliver(&root, "text", "no JSON");
    deliver(&root, "object", "{}");
    deliver(&root, "three", r#"{"home":"a","cited":["b","c"]}"#);
    let sink = data.join(SINK);
    let part = fs::read_to_string(&sink).expect("the sink's lines") + "{\"key\":\"";
    fs::write(&sink, part).expect("a part line");
    projects(&data, ["1", "3", "2"]);
    root.finish();
}

#[test]
fn a_judgment_whose_line_lacks_its_newline_alone_is_left_out() {
    let (root, _) = of_two_projects("values-part");
    let sink = root.data().join(SINK);
    let lines = fs::read_to_string(&sink).expect("the sink's lines");
    let part = lines.strip_suffix('\n').expect("a last newline");
    fs::write(&sink, part).expect("the sink without its last byte");
    projects(&root.data(), ["2", "1", "0"]);
    root.finish();
}

#[test]
fn each_judgment_counts_whatever_stands_behind_it_and_with_no_home() {
    let (root, _) = of_two_projects("values-judgments");
    let cited = r#"{"cited":["b","c","d"]}"#;
    deliver(&root, "cited", cited);
    deliver(&root, "again", cited);
    deliver(&root, "one", r#"{"home":"a"}"#);
    projects(&root.data(), ["2", "3", "3"]);
    root.finish();
}

#[test]
fn each_cursor_whose_scope_stands_one_step_below_triage_is_a_project() {
    let root = Root::new("values-below");
    let data = root.data();
    root.gain(&[ALPHA, BETA]);
    let (alpha, mut deeper) = (root.scope(ALPHA), root.scope(BETA));
    deeper.parent = Some(alpha.id);
    root.put(Record::Scope(deeper));
    prints(&data, "projects_onboarded", "1");
    let mut shared = root.cursor(BETA);
    (shared.scope, shared.compartment) = (alpha.id, alpha.compartment);
    root.put(Record::SourceCursor(shared));
    prints(&data, "projects_onboarded", "2");
    root.finish();
}

#[test]
fn a_store_counts_from_one_byte_past_its_limit_by_its_file_and_its_log() {
    let root = Root::new("values-limits");
    let data = root.data();
    let own = CompartmentId::of(root.scope("triage").id).scope();
    let compartment = data.join(BLOBS).join(format!("{own}.db"));
    let records = data.join(RECORDS).join(FILE_NAME);
    let stores = [(compartment, COMPARTMENT_LIMIT), (records, RECORDS_LIMIT)];
    let lay = |(main, limit): &(PathBuf, u64), bytes: u64| {
        let main = File::options().append(true).open(main).expect("the file");
        main.set_len(limit - 9 + bytes).expect("a store's length");
    };
    for store in &stores {
        fs::write(beside(&store.0, "-wal"), [0; 9]).expect("a log of 9 bytes");
        for (bytes, count) in [(0, "0"), (1, "1"), (0, "0")] {
            eprintln!("{} at its limit and {bytes}", store.0.display());
            lay(store, bytes);
            prints(&data, "hot_bytes_over_limit", count);
        }
    }
    stores.iter().for_each(|store| lay(store, 1));
    for (name, count) in [("0a", "3"), ("LAYOUT-", "3")] {
        eprintln!("a further file of the name {name}");
        let other = data.join(BLOBS).join(format!("{}.db", name.repeat(16)));
        let other = File::create(other).expect("a further file");
        other.set_len(COMPARTMENT_LIMIT + 1).expect("its length");
        prints(&data, "hot_bytes_over_limit", count);
    }
    root.finish();
}

#[test]
fn an_index_file_adds_no_byte_and_a_compartment_counts_once_by_its_log_alone() {
    let root = Root::new("values-index");
    let data = root.data();
    let own = CompartmentId::of(root.scope("triage").id).scope();
    let compartment = data.join(BLOBS).join(format!("{own}.db"));
    let records = data.join(RECORDS).join(FILE_NAME);
    for (main, limit) in [(&compartment, COMPARTMENT_LIMIT), (&records, RECORDS_LIMIT)] {
        fs::write(beside(main, "-shm"), [0; 32_768]).expect("an index file");
        let main = File::options().append(true).open(main).expect("the file");
        main.set_len(limit).expect("a store's length");
        prints(&data, "hot_bytes_over_limit", "0");
    }
    let log = File::create(beside(&compartment, "-wal")).expect("a log");
    log.set_len(COMPARTMENT_LIMIT + 1).expect("its length");
    prints(&data, "hot_bytes_over_limit", "1");
    root.finish();
}
