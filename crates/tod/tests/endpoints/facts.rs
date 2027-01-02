use super::ep_13_reports_complete_lines::{listed, page, unheld};
use super::*;
use std::alloc::{GlobalAlloc, Layout as Block, System};
use std::cell::Cell;
use std::time::{Duration, Instant};
use tod_core::ports::destination::Destination;
use tod_core::records::{
    Cost, DestinationId, EffectKind, Operation, OperationId, PayloadRef, RunId, ScopeId, Serves,
    TraceEntry, TraceId, TraceKind,
};
use tod_destination_file::FileDestination;

pub(super) const REPORT: &[u8] = b"a report";

static REFUSED: AtomicUsize = AtomicUsize::new(0);

thread_local! {
    static REFUSES: Cell<Option<Refuses>> = const { Cell::new(None) };
}

#[derive(Clone, Copy)]
enum Refuses {
    Bytes(usize),
    Above(usize),
    Next,
    Second,
}

pub(super) struct Disarms;

impl Drop for Disarms {
    fn drop(&mut self) {
        REFUSES.set(None);
    }
}

struct RefusesOne;

impl RefusesOne {
    fn refuses(block: Block) -> bool {
        let refuses = match REFUSES.get() {
            None => false,
            Some(Refuses::Next) => true,
            Some(Refuses::Second) => {
                REFUSES.set(Some(Refuses::Next));
                false
            }
            Some(Refuses::Bytes(asked)) => (block.size(), block.align()) == (asked, 1),
            Some(Refuses::Above(most)) => block.size() > most,
        };
        if refuses {
            REFUSES.set(None);
            REFUSED.store(block.size(), Ordering::SeqCst);
        }
        refuses
    }
}

// SAFETY: each method forwards its caller's arguments to `System`, or `alloc` returns null, which its contract
// allows as a refusal.
unsafe impl GlobalAlloc for RefusesOne {
    unsafe fn alloc(&self, block: Block) -> *mut u8 {
        if Self::refuses(block) {
            return std::ptr::null_mut();
        }
        // SAFETY: the caller upholds `alloc`'s contract for `block`.
        unsafe { System.alloc(block) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, block: Block) {
        // SAFETY: `ptr` came from `System.alloc` through `alloc` with this `block`.
        unsafe { System.dealloc(ptr, block) }
    }
}

#[global_allocator]
static ALLOCATOR: RefusesOne = RefusesOne;

pub(super) fn at(millis: u64) -> Timestamp {
    Timestamp::from_millis(millis)
}

pub(super) fn scope() -> ScopeId {
    ScopeId::mint(at(START), 1).expect("an id")
}

pub(super) fn task(draw: u128) -> TaskId {
    TaskId::mint(at(START), draw).expect("an id")
}

pub(super) fn operation(kind: &str, task: TaskId, created: u64) -> Operation {
    let (scope, compartment) = (scope(), CompartmentId::of(scope()));
    let kind = EffectKind::new(kind).expect("a label");
    let to = DestinationId::new("private").expect("a name");
    let id = OperationId::derive(compartment, task, Serves::Goal, &kind, &to);
    let hash = ContentHash::of(REPORT);
    Operation::new(id, task, hash, to, scope, compartment, at(created))
}

pub(super) fn entry(draw: u128, task: TaskId, run: u128, kind: &str, cost: u64) -> Record {
    let id = TraceId::mint(at(START), draw).expect("an id");
    let run = RunId::mint(at(START), run).expect("an id");
    let kind = TraceKind::new(kind).expect("a label");
    let (payload, cost) = (
        PayloadRef::Stored(ContentHash::of(b"x")),
        Cost::from_billionths(cost),
    );
    let compartment = CompartmentId::of(scope());
    let made = at(START + 1);
    let entry = TraceEntry::new(
        id,
        task,
        run,
        kind,
        payload,
        cost,
        scope(),
        compartment,
        made,
    );
    Record::TraceEntry(entry)
}

pub(super) fn put(records: &dyn RecordStore, rows: impl IntoIterator<Item = Record>) {
    let rows = rows.into_iter();
    let rows = rows.fold(Transaction::new(), |rows, row| {
        rows.put(row, Expect::Absent)
    });
    records.commit(rows).expect("the case's rows");
}

pub(super) fn deliver(sink: &Path, operations: &[&Operation]) {
    let file = FileDestination::open(sink).expect("the sink");
    for operation in operations {
        file.deliver(operation, REPORT).expect("a line");
    }
}

pub(super) fn lines(sink: &[u8]) -> Vec<&[u8]> {
    let lines = sink.split_inclusive(|byte| *byte == b'\n');
    lines
        .map(|line| line.strip_suffix(b"\n").expect("a line end"))
        .collect()
}

pub(super) fn key(operation: &Operation) -> String {
    support::hex(operation.id.as_bytes())
}

pub(super) fn fact(operation: &Operation, cost: u64) -> String {
    let (key, created) = (key(operation), operation.created_at.as_millis());
    format!(r#"{{"key":"{key}","at_ms":{created},"cost_billionths":{cost}}}"#)
}

#[test]
fn each_line_s_fact_holds_its_operation_s_time_and_its_task_s_cost_at_one_process_s_last_scan() {
    const REST: Duration = Duration::from_secs(10);
    const SHARE: u32 = 20;
    let case = Case::new("ep-13-facts");
    let (layout, clock) = (case.layout(), StoreClock::at(START));
    settle(&case);
    let mut tasks = [task(2), task(3)];
    tasks.sort_by_key(|task| std::cmp::Reverse(operation("report", *task, 0).id));
    let [twice, once] = tasks;
    let first = operation("report", twice, START - 3_000);
    let second = operation("report", once, START - 5_000);
    let again = operation("again", twice, START - 4_000);
    let records = support::open_records(&layout, &clock);
    let rows = [&first, &second, &again].map(|row| Record::Operation(row.clone()));
    let entries = [
        entry(11, twice, 20, "output", 100),
        entry(12, twice, 20, "fault", 7),
        entry(13, twice, 21, "output", 2_000),
        entry(14, once, 22, "output", 30),
        entry(15, task(4), 23, "output", 500_000),
    ];
    put(&records, rows.into_iter().chain(entries));
    drop(records);
    let sink = layout.data().join(SINK);
    deliver(&sink, &[&first, &second, &again]);
    let sink = std::fs::read(sink).expect("the sink");
    let expected = |cost| {
        let facts = [fact(&first, cost), fact(&second, 30), fact(&again, cost)];
        listed(&lines(&sink), &facts.each_ref().map(String::as_str))
    };

    let keys = support::keys();
    let stand_in = support::StandIn::serving(&keys);
    let client = support::client(&keys, true);
    let mut up = Up::start(case.root(), "up", &stand_in);
    let read = |up: &Up| support::parts(&up.exchange(&client, &get("/v1/reports"))).2;
    let asked = Instant::now();
    assert_eq!(read(&up), expected(2_107), "both runs with the fault");
    let answered = Instant::now();
    let later = tod_core::records::encode(&entry(16, twice, 21, "output", 1));
    up.act(&format!("entry {}", support::hex(&later.expect("a body"))));
    let due = answered + REST.max((answered - asked) * SHARE);
    loop {
        let sent = Instant::now();
        let later = read(&up);
        if later == expected(2_108) {
            assert!(asked.elapsed() >= REST, "a scan ahead of 10 s");
            break;
        }
        assert_eq!(later, expected(2_107), "one entry later, ahead of a scan");
        assert!(sent < due, "the old cost at a read behind the due scan");
    }
    assert_eq!(up.finish().status.code(), Some(0));
    case.finish();
}

#[test]
fn a_refused_reservation_gives_503_and_the_next_read_serves() {
    const LINES: usize = 101;
    const LONGEST: usize = 143;
    const TAIL: usize = 177;
    let case = Case::new("ep-13-facts-refused");
    let served = Served::new(&case, &StoreClock::at(START), quiet());
    let read = || served.exchange(&get("/v1/reports"));
    let sink = served.layout.data().join(SINK);
    std::fs::write(sink, "{}\n".repeat(LINES)).expect("the sink, in place");
    let expected = listed(&[&b"{}"[..]; LINES], &[NULLS; LINES]);
    let refused = |row: &str, hook: &Hook, refuses: Refuses| {
        let arms: CommitStop = Box::new(move || REFUSES.set(Some(refuses)));
        *hook.lock().expect("the hook") = Some(arms);
        served.turned.advance(10_000);
        assert_eq!(read(), support::UNAVAILABLE, "{row}");
        assert_eq!(support::parts(&read()).2, expected, "the read behind {row}");
        REFUSED.swap(0, Ordering::SeqCst)
    };
    let (entered, scanned) = (&served.calls.entered, &served.calls.scanned);
    for row in ["the count's chunk", "the page's chunk"] {
        assert_eq!(refused(row, entered, Refuses::Bytes(3 * LINES)), 3 * LINES);
    }
    let facts = LINES * LONGEST + 2;
    let list = refused("the facts", entered, Refuses::Bytes(facts));
    assert_eq!(list, facts);
    let tail = refused("the tail", entered, Refuses::Bytes(TAIL));
    assert_eq!(tail, TAIL);
    let body = refused("the body", scanned, Refuses::Next);
    assert_eq!(body, expected.len(), "no fact allocates ahead of the body");
    let long = get("/v1/reports?cursor=0.303.18446744073709551615&limit=100");
    let arms: CommitStop = Box::new(|| REFUSES.set(Some(Refuses::Next)));
    *scanned.lock().expect("the hook") = Some(arms);
    served.turned.advance(10_000);
    assert_eq!(
        served.exchange(&long),
        support::UNAVAILABLE,
        "a tail with two counts of 20 digits"
    );
    let block = REFUSED.swap(0, Ordering::SeqCst);
    let body_of_long = support::parts(&served.exchange(&long)).2;
    assert_eq!(block, body_of_long.len(), "its number allocates nothing");
    let records = &served.opened.as_ref().expect("the stores").records;
    put(&**records, [entry(10, task(2), 20, "output", 9)]);
    let sums = refused("the sums by task", scanned, Refuses::Next);
    assert!(sums != 0 && sums != body, "{sums} bytes ahead of the body");
    let capacity = std::collections::HashMap::<TaskId, u64>::with_capacity(1).capacity() as u128;
    let fill = (1..capacity).map(|i| entry(10 + i, task(2 + i), 20, "output", 1));
    let duplicate = entry(10 + capacity, task(2), 20, "output", 1);
    put(&**records, fill.chain([duplicate]));
    let next = refused("a repeated task in a full table", scanned, Refuses::Second);
    assert_eq!(next, body, "updating a sum leaves the body allocation next");
    served.close();
    case.finish();
}

#[test]
fn a_read_behind_eight_refused_reservations_in_turn_is_served_whole() {
    const LINES: usize = 101;
    const LONGEST: usize = 143;
    const TAIL: usize = 177;
    let case = Case::new("ep-13-facts-refused-in-turn");
    let served = Served::new(&case, &StoreClock::at(START), quiet());
    let read = || served.exchange(&get("/v1/reports"));
    let sink = served.layout.data().join(SINK);
    std::fs::write(sink, "{}\n".repeat(LINES)).expect("the sink, in place");
    let expected = listed(&[&b"{}"[..]; LINES], &[NULLS; LINES]);
    let (entered, scanned) = (&served.calls.entered, &served.calls.scanned);
    let (chunk, facts) = (3 * LINES, LINES * LONGEST + 2);
    for (row, hook, refuses, size) in [
        ("the count's chunk", entered, Refuses::Bytes(chunk), chunk),
        ("the page's chunk", entered, Refuses::Bytes(chunk), chunk),
        ("the facts", entered, Refuses::Bytes(facts), facts),
        ("the tail", entered, Refuses::Bytes(TAIL), TAIL),
        ("the body", scanned, Refuses::Next, expected.len()),
    ] {
        for turn in 1..=tod_listener_https::WORKERS {
            let arms: CommitStop = Box::new(move || REFUSES.set(Some(refuses)));
            *hook.lock().expect("the hook") = Some(arms);
            served.turned.advance(10_000);
            assert_eq!(read(), support::UNAVAILABLE, "{row}, read {turn}");
            assert_eq!(REFUSED.swap(0, Ordering::SeqCst), size, "{row}");
        }
        assert_eq!(support::parts(&read()).2, expected, "the read behind {row}");
    }
    served.close();
    case.finish();
}

#[test]
fn the_first_count_reads_a_sink_of_many_chunks_with_no_block_above_one_chunk() {
    const CHUNK: usize = 64 * 1024;
    let case = Case::new("ep-13-facts-counted");
    let served = Served::new(&case, &StoreClock::at(START), quiet());
    let (count, sink) = (CHUNK, "{}\n".repeat(CHUNK));
    std::fs::write(served.layout.data().join(SINK), &sink).expect("the sink, in place");
    let arms: CommitStop = Box::new(|| REFUSES.set(Some(Refuses::Above(CHUNK))));
    *served.calls.entered.lock().expect("the hook") = Some(arms);
    let answer = served.exchange(&get(&format!("/v1/reports?cursor={}", sink.len())));
    let idle = page(&[], &[], (count, sink.len()), "null", None);
    assert_eq!(support::parts(&answer).2, idle);
    assert_eq!(REFUSED.swap(0, Ordering::SeqCst), 0, "no larger block");
    served.close();
    case.finish();
}

#[test]
fn a_limit_out_of_its_range_reads_400_and_no_chunk_of_a_sink_that_no_count_covers() {
    let case = Case::new("ep-13-facts-limit");
    let served = Served::new(&case, &StoreClock::at(START), quiet());
    let sink = "{}\n".repeat(64 * 1024);
    std::fs::write(served.layout.data().join(SINK), &sink).expect("the sink, in place");
    let bytes = |query: &str, code: &str| {
        let read = || {
            let counts = std::fs::read_to_string("/proc/self/io").expect("the counts");
            let count = counts.lines().find_map(|line| line.strip_prefix("rchar: "));
            let count = count.expect("the bytes read").parse::<usize>();
            count.expect("a count")
        };
        let ahead = read();
        let answer = served.exchange(&get(&format!("/v1/reports?{query}")));
        assert_eq!(status_line(&answer), code, "{query}");
        read() - ahead
    };
    for query in ["limit=0", "limit=1025", "limit=1025&cursor=3"] {
        let read = bytes(query, "HTTP/1.1 400 Bad Request");
        assert!(read < 64 * 1024, "{query}: {read} bytes");
    }
    let read = bytes("limit=1", "HTTP/1.1 200 OK");
    assert!(read >= sink.len(), "the control, the first count: {read}");
    served.close();
    case.finish();
}

#[test]
fn a_read_over_a_damaged_trace_row_gives_503_and_ends_the_waiting_host_at_its_next_pass() {
    let case = Case::new("ep-13-facts-damaged");
    let (layout, clock) = (case.layout(), StoreClock::at(START));
    settle(&case);
    let records = support::open_records(&layout, &clock);
    put(&records, [entry(10, task(2), 20, "output", 9)]);
    drop(records);
    std::fs::write(layout.data().join(SINK), "{}\n").expect("the sink, in place");
    let id = TraceId::mint(at(START), 10).expect("an id").to_bytes();
    let dir = layout.data().join("records");
    let flags =
        rusqlite::OpenFlags::SQLITE_OPEN_READ_WRITE | rusqlite::OpenFlags::SQLITE_OPEN_NOFOLLOW;
    let file = dir.join(tod_store_sqlite::FILE_NAME);
    let rows = rusqlite::Connection::open_with_flags(file, flags).expect("a connection");
    let row = "SELECT body FROM record WHERE key = ?1";
    let body = rows.query_row(row, [&id[..]], |row| row.get::<_, Vec<u8>>(0));
    let body = body.expect("the entry's row");
    let write = |body: &[u8]| {
        let row = "UPDATE record SET body = ?2 WHERE key = ?1";
        assert_eq!(rows.execute(row, [&id[..], body]), Ok(1));
    };
    write(&body[..body.len() - 1]);
    drop(rows);

    let keys = support::keys();
    let stand_in = support::StandIn::serving(&keys);
    let client = support::client(&keys, true);
    let mut up = Up::start(case.root(), "up", &stand_in);
    up.idle();
    let status = health(&up, &client)["status"].clone();
    assert_eq!(status, "healthy", "a start and a pass read no trace row");
    let answer = up.exchange(&client, &get("/v1/reports"));
    assert_eq!(answer, support::UNAVAILABLE);
    up.idle();
    let (body, id) = (support::hex(&body), support::hex(&id));
    let row = format!("sql UPDATE record SET body = x'{body}' WHERE key = x'{id}'");
    up.act(&row);
    up.send("pass");
    let ran = up.finish();
    assert_eq!(ran.status.code(), Some(1));
    assert_eq!(support::status(&layout), support::unhealthy("stores"));
    let said = String::from_utf8(ran.stderr).expect("the text");
    let opens = format!("tod serve: stores: {}: ", dir.display());
    assert!(said.starts_with(&opens), "{said}");
    assert_eq!(said.lines().count(), 1, "{said}");
    case.finish();
}

#[test]
fn a_line_with_no_row_or_no_readable_id_gives_nulls_and_a_failed_store_read_gives_503() {
    let case = Case::new("ep-13-facts-failed");
    let served = Served::new(&case, &StoreClock::at(START), quiet());
    let read = || served.exchange(&get("/v1/reports"));
    let sink = served.layout.data().join(SINK);
    for (row, bytes) in [("one partial line", "{\"key\":"), ("an empty sink", "")] {
        std::fs::write(&sink, bytes).expect("the sink, in place");
        let calls = served.calls.count();
        assert_eq!(support::parts(&read()).2, listed(&[], &[]), "{row}");
        assert_eq!(served.calls.count(), calls, "{row} reads no row");
    }

    let paid = operation("report", task(2), START - 4);
    let most = operation("report", task(3), START - 3);
    let absent = operation("report", task(4), START - 2);
    let free = operation("report", task(5), START);
    let rows = [&paid, &most, &free].map(|row| Record::Operation(row.clone()));
    let entries = [
        entry(10, task(2), 20, "output", 9),
        entry(11, task(3), 21, "output", u64::MAX),
        entry(12, task(3), 21, "output", 1),
    ];
    let records = &served.opened.as_ref().expect("the stores").records;
    put(&**records, rows.into_iter().chain(entries));
    let held = key(&paid);
    let foreign = [
        r#"{"key":"k"}"#.to_owned(),
        format!(r#"{{"key":"{}","later":1}}"#, held.to_uppercase()),
        format!(r#"{{"key":"{held}0","later":1}}"#),
        format!(r#"{{"key":"{held}"}}"#),
        format!(r#"{{ "key" : "{held}", "later" : 1 }}"#),
    ];
    deliver(&sink, &[&paid, &most]);
    let mut writer = std::fs::OpenOptions::new()
        .append(true)
        .open(&sink)
        .expect("the sink");
    for line in &foreign {
        writeln!(writer, "{line}").expect("a foreign line");
    }
    deliver(&sink, &[&absent, &free]);
    let sink = std::fs::read(sink).expect("the sink");
    let mut facts = vec![fact(&paid, 9), fact(&most, u64::MAX)];
    facts.extend(foreign.iter().map(|_| NULLS.to_owned()));
    let uncovered = fact(&free, 0).replace(":0}", ":null}");
    facts.extend([unheld(&absent), uncovered]);
    let facts: Vec<&str> = facts.iter().map(String::as_str).collect();
    let expected = listed(&lines(&sink), &facts);
    for (row, settled, made) in [
        ("ahead of the settled write", false, 6),
        ("behind it", true, 4),
    ] {
        served.settled.store(settled, Ordering::SeqCst);
        let calls = served.calls.count();
        assert_eq!(support::parts(&read()).2, expected, "{row}");
        assert_eq!(
            served.calls.count() - calls,
            made,
            "{row}: four rows at each read, and at the first the time and the scan"
        );
    }
    served.calls.fail_scan();
    served.turned.advance(10_000);
    assert_eq!(read(), support::UNAVAILABLE, "a failed scan");
    served.calls.fail_get(Key::Operation(paid.id));
    assert_eq!(read(), support::UNAVAILABLE, "a failed row read");
    served.close();
    case.finish();
}

#[test]
fn a_foreign_line_keeps_its_bytes_and_a_key_of_another_form_gives_three_nulls() {
    let case = Case::new("ep-13-facts-foreign");
    let served = Served::new(&case, &StoreClock::at(START), quiet());
    let paid = operation("report", task(2), START - 3);
    let records = &served.opened.as_ref().expect("the stores").records;
    put(&**records, [Record::Operation(paid.clone())]);
    let held = key(&paid);
    let foreign = [
        format!(r#"{{"key":"{}","later":1}}"#, &held[..63]),
        format!(r#"{{"key":"{held}"}}"#),
        format!(r#" {{"key":"{held}","later":1}} "#),
        format!("{{\"key\":\"{held}\",\"later\":1}}\r"),
    ];
    let sink = served.layout.data().join(SINK);
    let mut writer = std::fs::OpenOptions::new()
        .append(true)
        .open(&sink)
        .expect("the sink");
    for line in &foreign {
        writeln!(writer, "{line}").expect("a foreign line");
    }
    let sink = std::fs::read(sink).expect("the sink");
    let read = fact(&paid, 0);
    let facts = [NULLS, NULLS, NULLS, &read];
    let answer = served.exchange(&get("/v1/reports"));
    assert_eq!(support::parts(&answer).2, listed(&lines(&sink), &facts));
    served.close();
    case.finish();
}
