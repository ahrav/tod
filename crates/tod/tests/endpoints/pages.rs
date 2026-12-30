use super::ep_13_reports_complete_lines::page;
use super::facts::{deliver, entry, fact, key, lines, operation, put, task};
use super::*;
use std::cell::Cell;
use tod_core::records::Operation;

fn asked(query: &str) -> Vec<u8> {
    get(&format!("/v1/reports{query}"))
}

fn front_s_bound() -> usize {
    let front = include_str!("../../../tod-front/src/main.rs");
    let bound = front.lines().find_map(|line| {
        let bound = line.strip_prefix("const ANSWER_BYTES: u64 = ")?;
        bound.strip_suffix(" << 20;")?.parse::<usize>().ok()
    });
    bound.expect("the front's bound, in MiB") << 20
}

fn read(served: &Served, query: &str) -> (Vec<u64>, (u64, u64), Option<String>) {
    let answer = served.exchange(&asked(query));
    let length = answer.len();
    assert!(length < front_s_bound(), "{query}: {length} bytes");
    let document = support::document(&answer);
    let listed = document["reports"].as_array().expect("a list");
    let facts = document["facts"].as_array().expect("a list");
    assert_eq!(listed.len(), facts.len(), "one fact a line");
    for (line, fact) in listed.iter().zip(facts) {
        assert_eq!(fact["key"], line["key"], "a line's own fact");
    }
    let numbers = listed.iter().map(|line| line["n"].as_u64());
    let cutoff = &document["cutoff"];
    let [count, bytes] = ["lines", "bytes"].map(|name| cutoff[name].as_u64().expect("a count"));
    let next = match &document["next"] {
        serde_json::Value::Null => None,
        next => Some(next.as_str().expect("a cursor").to_owned()),
    };
    let numbers = numbers.map(|number| number.expect("a line of the feed"));
    (numbers.collect(), (count, bytes), next)
}

fn append(served: &Served, bytes: &[u8]) {
    let mut sink = std::fs::OpenOptions::new();
    let sink = sink.append(true).open(served.layout.data().join(SINK));
    sink.and_then(|mut sink| sink.write_all(bytes))
        .expect("the sink's own append");
}

fn numbered(numbers: std::ops::Range<u64>) -> Vec<u8> {
    let line = |n| format!("{{\"key\":\"{n:064x}\",\"n\":{n},\"pad\":\"twelve bytes\"}}\n");
    let lines: String = of(numbers).into_iter().map(line).collect();
    lines.into_bytes()
}

fn of(numbers: std::ops::Range<u64>) -> Vec<u64> {
    numbers.map(|n| n + 1_000_000).collect()
}

#[test]
fn a_walk_reads_each_line_of_its_cutoff_once_beside_a_feed_and_an_idle_poll_reads_none() {
    let case = Case::new("ep-pages-walk");
    let served = Served::new(&case, &StoreClock::at(START), quiet());
    let line = numbered(0..1).len() as u64;
    append(&served, &numbered(0..1_100));
    append(&served, b"{\"torn");
    let cutoff = (1_100, 1_100 * line);
    let two = numbered(0..2);
    let facts = [0, 1].map(|n| {
        format!(
            r#"{{"key":"{:064x}","at_ms":null,"cost_billionths":null}}"#,
            n + 1_000_000
        )
    });
    let facts = facts.each_ref().map(String::as_str);
    let next = format!("\"{}.{}.1100\"", 2 * line, 1_100 * line);
    let totals = (1_100, two.len() * 550);
    let whole = page(&lines(&two), &facts, totals, &next, Some(START));
    let answer = served.exchange(&asked("?limit=2"));
    assert_eq!(support::parts(&answer).2, whole, "a page's bytes");
    for (first, size) in [
        ("", 256),
        ("?limit=100", 100),
        ("?cursor=0&limit=1024", 1_024),
    ] {
        let fed = std::fs::read(served.layout.data().join(SINK)).expect("the sink");
        let (mut walked, mut query, mut pages) = (Vec::new(), first.to_owned(), 0);
        loop {
            let (numbers, totals, next) = read(&served, &query);
            assert_eq!(totals, cutoff, "{first}: page {pages}");
            assert!(numbers.len() <= size, "{first}: page {pages}");
            walked.extend(numbers);
            pages += 1;
            append(&served, b"\":0}\n{\"torn");
            let Some(next) = next else { break };
            assert_eq!(
                walked.len(),
                pages * size,
                "{first}: a page with a next is full"
            );
            query = format!("?cursor={next}&limit={size}");
        }
        assert_eq!(walked, of(0..1_100), "{first}");
        std::fs::write(served.layout.data().join(SINK), fed).expect("the feed's lines go");
    }

    let sink = std::fs::OpenOptions::new()
        .write(true)
        .open(served.layout.data().join(SINK));
    sink.and_then(|sink| sink.set_len(cutoff.1))
        .expect("the torn tail goes");
    let behind = format!("?cursor={}", cutoff.1);
    let idle = (vec![], cutoff, None);
    served.turned.advance(10_000);
    let calls = served.calls.count();
    assert_eq!(read(&served, &behind), idle, "an idle poll");
    assert_eq!(served.calls.count(), calls, "no store call of an idle poll");
    append(&served, &numbered(1_100..1_103));
    let grown = (1_103, 1_103 * line);
    assert_eq!(read(&served, &behind), (of(1_100..1_103), grown, None));
    let made = served.calls.count() - calls;
    assert_eq!(made, 5, "three rows, with the time and the scan due since");
    let last = format!("?cursor={}.{}.1100&limit=1", 1_099 * line, cutoff.1);
    assert_eq!(
        read(&served, &last),
        (of(1_099..1_100), cutoff, None),
        "an earlier walk's page"
    );

    let long = format!(
        "{{\"n\":7,\"pad\":\"{}\"}}\n{{\"n\":8}}\n",
        "a".repeat(200_000)
    );
    append(&served, long.as_bytes());
    let end = grown.1 + long.len() as u64;
    let next = format!("{}.{end}.1105", end - 8);
    let first = read(&served, &format!("?cursor={}&limit=1", grown.1));
    assert_eq!(
        first,
        (vec![7], (1_105, end), Some(next.clone())),
        "a line of many chunks"
    );
    assert_eq!(
        read(&served, &format!("?cursor={next}")),
        (vec![8], (1_105, end), None)
    );
    served.close();
    case.finish();
}

#[test]
fn each_refused_number_reads_400_with_no_store_call_and_an_unreadable_sink_503_ahead_of_it() {
    let case = Case::new("ep-pages-refused");
    let served = Served::new(&case, &StoreClock::at(START), quiet());
    let line = numbered(0..1).len() as u64;
    append(&served, &numbered(0..3));
    append(&served, b"{\"torn\":1");
    let (end, length, most) = (3 * line, 3 * line + 9, u64::MAX);
    let refused = [
        "limit=0".to_owned(),
        "limit=1025".to_owned(),
        format!("limit={most}"),
        "limit=0&cursor=0".to_owned(),
        "cursor=1".to_owned(),
        format!("cursor={}", line - 1),
        format!("cursor={}", line + 1),
        format!("cursor={length}"),
        format!("cursor={}", length + 1),
        format!("cursor={most}"),
        format!("cursor=0.{}.3", end - 1),
        format!("cursor=0.{}.3", end + 1),
        format!("cursor=0.{length}.3"),
        format!("cursor=0.{}.3", length + 1),
        format!("cursor=0.{most}.3"),
        format!("cursor={most}.{most}.{most}"),
        format!("cursor=1.{end}.3"),
        format!("cursor={}.{line}.1", 2 * line),
        format!("cursor={}.0.0", line),
        format!("cursor={most}.{end}.3"),
    ];
    let calls = served.calls.count();
    for query in &refused {
        assert_eq!(
            served.exchange(&asked(&format!("?{query}"))),
            REFUSED,
            "{query}"
        );
    }
    assert_eq!(served.calls.count(), calls, "no store call");

    for (query, numbers, cutoff) in [
        ("limit=1024", 0..3, (3, end)),
        (&format!("cursor={end}"), 0..0, (3, end)),
        (&format!("cursor={line}"), 1..3, (3, end)),
        ("cursor=0.0.0", 0..0, (0, 0)),
        (&format!("cursor=0.{line}.{most}"), 0..1, (most, line)),
        (&format!("cursor={line}.{line}.7"), 0..0, (7, line)),
    ] {
        let page = (of(numbers), cutoff, None);
        assert_eq!(read(&served, &format!("?{query}")), page, "{query}");
    }

    let sink = served.layout.data().join(SINK);
    std::fs::remove_file(&sink).expect("the sink goes");
    for query in ["", "?limit=0", "?cursor=1"] {
        assert_eq!(
            served.exchange(&asked(query)),
            support::UNAVAILABLE,
            "{query}"
        );
    }
    served.close();
    case.finish();
}

#[test]
fn a_sink_shorter_than_its_count_is_counted_anew_and_so_is_one_that_grew_past_it_again() {
    let case = Case::new("ep-pages-shorter");
    let served = Served::new(&case, &StoreClock::at(START), quiet());
    let line = numbered(0..1).len() as u64;
    append(&served, &numbered(0..5));
    assert_eq!(read(&served, "").1, (5, 5 * line));
    let sink = std::fs::OpenOptions::new()
        .write(true)
        .open(served.layout.data().join(SINK))
        .expect("the sink");
    sink.set_len(2 * line).expect("a shorter sink");
    assert_eq!(read(&served, ""), (of(0..2), (2, 2 * line), None));
    append(&served, &numbered(2..3));
    assert_eq!(read(&served, ""), (of(0..3), (3, 3 * line), None));

    sink.set_len(line).expect("a shorter sink");
    let short = |n| format!("{{\"n\":{n}}}\n");
    let grown: String = of(1..21).into_iter().map(short).collect();
    append(&served, grown.as_bytes());
    let bytes = line + grown.len() as u64;
    let sink = std::fs::read(served.layout.data().join(SINK)).expect("the sink");
    assert!(bytes > 3 * line, "past the counted length");
    assert_ne!(sink[3 * line as usize - 1], b'\n', "no line's end");
    assert_eq!(read(&served, ""), (of(0..21), (21, bytes), None));
    served.close();
    case.finish();
}

fn bytes_read() -> u64 {
    let counts = std::fs::read_to_string("/proc/self/io").expect("the process's counts");
    let count = counts.lines().find_map(|line| line.strip_prefix("rchar: "));
    count.expect("the bytes read").parse().expect("a count")
}

const CHUNK: u64 = 64 * 1024;

#[test]
fn a_page_makes_the_same_calls_and_reads_the_same_bytes_over_a_hundred_times_the_lines() {
    let mut work = Vec::new();
    for lines in [300, 30_000] {
        let case = Case::new("ep-pages-work");
        let served = Served::new(&case, &StoreClock::at(START), quiet());
        append(&served, &numbered(0..lines));
        assert_eq!(
            read(&served, "?limit=1").1.0,
            lines,
            "the table and the count stand"
        );
        let line = numbered(0..1).len() as u64;
        let (last, end) = ((lines - 200) * line, lines * line);
        let mut asks = |query: String, rows: usize| {
            let (calls, bytes) = (served.calls.count(), bytes_read());
            assert_eq!(read(&served, &query).0.len(), rows, "{query}");
            let bytes = bytes_read() - bytes;
            work.push((served.calls.count() - calls, bytes));
        };
        asks("?limit=200".to_owned(), 200);
        asks(format!("?cursor={last}&limit=200"), 200);
        asks(format!("?cursor={last}.{end}.{lines}"), 200);
        append(&served, &numbered(lines..lines + 1));
        asks(format!("?cursor={end}"), 1);
        append(&served, &numbered(lines + 1..2 * lines));
        let uncounted = format!("?cursor={end}.{}.{}&limit=200", 2 * end, 2 * lines);
        asks(uncounted, 200);
        served.close();
        case.finish();
    }
    let (few, many) = work.split_at(5);
    for (((calls, small), (more, large)), rows) in few.iter().zip(many).zip([200, 200, 200, 1, 200])
    {
        assert_eq!((calls, more), (&rows, &rows), "one row a line");
        assert!(small.abs_diff(*large) < CHUNK, "{small} and {large} bytes");
    }
}

const BYTES: usize = 3 * 1024 * 1024;

fn sized(n: u64, length: usize) -> String {
    let line = |pad: &str| format!("{{\"n\":{n},\"pad\":\"{pad}\"}}\n");
    line(&"a".repeat(length - line("").len()))
}

fn walk(served: &Served, first: String) -> Vec<Vec<u64>> {
    let (mut pages, mut query) = (Vec::new(), first);
    loop {
        let (numbers, _, next) = read(served, &query);
        assert!(!numbers.is_empty(), "{query}: a page with no line");
        pages.push(numbers);
        let Some(next) = next else { return pages };
        query = format!("?cursor={next}");
    }
}

#[test]
fn a_walk_over_long_lines_ends_its_pages_at_the_byte_count_and_reads_no_chunk_behind_it() {
    const LINE: usize = 17_000;
    let mut work = Vec::new();
    for count in [300, 600] {
        let case = Case::new("ep-pages-long");
        let served = Served::new(&case, &StoreClock::at(START), quiet());
        let numbers: Vec<u64> = (0..count).collect();
        let sink: String = numbers.iter().map(|n| sized(*n, LINE)).collect();
        append(&served, sink.as_bytes());
        let pages: Vec<_> = numbers.chunks(BYTES / LINE).collect();
        assert_eq!(walk(&served, String::new()), pages, "{count} lines");
        let (end, held) = (sink.len() as u64, pages[0].to_vec());
        let next = format!("{}.{end}.{count}", held.len() * LINE);
        assert_eq!(read(&served, ""), (held, (count, end), Some(next)));

        let inside = format!("?cursor={}.{end}.{count}&limit=1024", 100 * LINE);
        let ahead = bytes_read();
        assert_eq!(read(&served, &inside).0, numbers[100..][..BYTES / LINE]);
        work.push(bytes_read() - ahead);
        served.close();
        case.finish();
    }
    assert!(work[0].abs_diff(work[1]) < CHUNK, "{work:?} bytes");
    assert!(work[1] < BYTES as u64 + CHUNK, "{work:?} bytes");
}

type Row<'a> = (&'a str, &'a [usize], &'a [&'a [u64]]);

#[test]
fn a_page_holds_the_line_that_ends_at_the_byte_count_and_a_longer_first_line_alone() {
    let case = Case::new("ep-pages-count");
    let served = Served::new(&case, &StoreClock::at(START), quiet());
    let mut from = 0;
    let third = BYTES - 2_000_000;
    let rows: [Row; 4] = [
        (
            "a first line of one byte more",
            &[BYTES + 1, 40, 40],
            &[&[0], &[1, 2]],
        ),
        (
            "three lines of the count",
            &[1_000_000, 1_000_000, third, 40],
            &[&[0, 1, 2], &[3]],
        ),
        (
            "one byte more",
            &[1_000_000, 1_000_000, third + 1, 40],
            &[&[0, 1], &[2, 3]],
        ),
        (
            "a line of more than the count inside a walk",
            &[40, BYTES + 200_000, 40, 40],
            &[&[0], &[1], &[2, 3]],
        ),
    ];
    for (row, lengths, pages) in rows {
        let lines = (0..).zip(lengths).map(|(n, length)| sized(n, *length));
        let sink: String = lines.collect();
        append(&served, sink.as_bytes());
        assert_eq!(walk(&served, format!("?cursor={from}")), pages, "{row}");
        from += sink.len();
    }
    let ahead = bytes_read();
    assert_eq!(read(&served, "").0, [0], "with each row behind it");
    let bytes = bytes_read() - ahead;
    let count = BYTES as u64;
    assert!(count < bytes && bytes < count + 2 * CHUNK, "{bytes} bytes");
    served.close();
    case.finish();
}

fn uncovered(operation: &Operation) -> String {
    let (key, at) = (key(operation), operation.created_at.as_millis());
    format!(r#"{{"key":"{key}","at_ms":{at},"cost_billionths":null}}"#)
}

struct Table {
    served: Served,
    clock: StoreClock,
    old: Operation,
    new: Operation,
    costs_at: Cell<Option<u64>>,
}

impl Table {
    fn new(case: &Case, created: u64) -> Self {
        let clock = StoreClock::at(START);
        let served = Served::new(case, &clock, quiet());
        let [old, new] = [(2, START), (3, created)]
            .map(|(draw, created)| operation("report", task(draw), created));
        let rows = [&old, &new].map(|row| Record::Operation(row.clone()));
        let table = Self {
            served,
            clock,
            old,
            new,
            costs_at: Cell::new(None),
        };
        put(table.records(), rows);
        deliver(
            &table.served.layout.data().join(SINK),
            &[&table.old, &table.new],
        );
        table
    }

    fn records(&self) -> &dyn RecordStore {
        &*self.served.opened.as_ref().expect("the stores").records
    }

    fn charge(&self, draw: u128, task: TaskId, cost: u64) {
        put(self.records(), [entry(draw, task, 20, "output", cost)]);
    }

    fn expected(&self, facts: [String; 2]) -> Vec<u8> {
        let sink = std::fs::read(self.served.layout.data().join(SINK)).expect("the sink");
        let (held, facts) = (lines(&sink), facts.each_ref().map(String::as_str));
        page(&held, &facts, (2, sink.len()), "null", self.costs_at.get())
    }

    fn steps(&self) -> u64 {
        self.clock.advance(1);
        self.clock.now()
    }

    fn takes(&self, millis: u64) {
        let (turned, clock) = (self.served.turned.clone(), self.clock.clone());
        self.scanned(move || {
            turned.advance(millis);
            clock.advance(1);
        });
    }

    fn scanned(&self, hook: impl FnOnce() + Send + 'static) {
        *self.served.calls.scanned.lock().expect("the hook") = Some(Box::new(hook));
    }

    fn reads(&self, row: &str, scans: bool, facts: [String; 2]) {
        if scans {
            self.costs_at.set(Some(self.steps()));
        }
        let calls = self.served.calls.count();
        let answer = self.served.exchange(&asked(""));
        assert_eq!(support::parts(&answer).2, self.expected(facts), "{row}");
        let made = self.served.calls.count() - calls;
        assert_eq!(made, if scans { 4 } else { 2 }, "{row}");
    }
}

#[test]
fn a_line_shows_its_cost_behind_the_scan_that_covers_it_and_a_charge_at_the_next_scan() {
    let case = Case::new("ep-pages-table");
    let table = Table::new(&case, START + 1);
    let (old, new, turned) = (&table.old, &table.new, table.served.turned.clone());
    table.charge(10, new.task, 5);
    table.takes(100);
    table.reads(
        "a scan of 100 ms, with no entry and a line of its start",
        true,
        [fact(old, 0), uncovered(new)],
    );
    table.charge(11, old.task, 7);
    turned.advance(9_999);
    table.reads("ahead of 10 s", false, [fact(old, 0), uncovered(new)]);
    turned.advance(1);
    table.reads("at 10 s", true, [fact(old, 7), fact(new, 5)]);
    table.reads("behind that scan", false, [fact(old, 7), fact(new, 5)]);
    let sink = std::fs::read(table.served.layout.data().join(SINK)).expect("the sink");
    let held = lines(&sink);
    let answer = asked(&format!("?cursor={}", held[0].len() + 1));
    let (totals, costs_at) = ((2, sink.len()), table.costs_at.get());
    let later = page(&held[1..], &[&fact(new, 5)], totals, "null", costs_at);
    let answer = support::parts(&table.served.exchange(&answer)).2;
    assert_eq!(answer, later, "the second line with its own fact");
    let behind = asked(&format!("?cursor={}", sink.len()));
    let answer = support::parts(&table.served.exchange(&behind)).2;
    let empty = page(&[], &[], totals, "null", None);
    assert_eq!(answer, empty, "no line, while a table stands");

    table.takes(3_000);
    turned.advance(10_000);
    table.reads("a scan of 3 s", true, [fact(old, 7), fact(new, 5)]);
    table.charge(12, old.task, 1);
    turned.advance(59_999);
    table.reads(
        "ahead of 60 s behind its end",
        false,
        [fact(old, 7), fact(new, 5)],
    );
    turned.advance(1);
    table.reads("at 60 s behind its end", true, [fact(old, 8), fact(new, 5)]);
    table.served.close();
    case.finish();
}

#[test]
fn a_failed_scan_answers_503_leaves_the_table_and_counts_as_the_last_scan() {
    let case = Case::new("ep-pages-failed");
    let table = Table::new(&case, START + 1_000);
    let (old, new, turned) = (&table.old, &table.new, table.served.turned.clone());
    let fails = [
        ("a failed scan", Calls::fail_scan as fn(&Calls)),
        ("a failed read of the time", Calls::fail_now),
    ];
    let failed = |row: &str, fail: fn(&Calls)| {
        table.steps();
        fail(&table.served.calls);
        assert_eq!(
            table.served.exchange(&asked("")),
            support::UNAVAILABLE,
            "{row}"
        );
    };
    failed("a failed first scan", Calls::fail_scan);
    table.reads("no table stands", false, [uncovered(old), uncovered(new)]);
    turned.advance(10_000);
    table.charge(10, old.task, 7);
    table.reads("the first table", true, [fact(old, 7), uncovered(new)]);
    table.charge(11, old.task, 1);
    for (row, fail) in fails {
        turned.advance(10_000);
        failed(row, fail);
        table.reads(row, false, [fact(old, 7), uncovered(new)]);
        turned.advance(9_999);
        table.reads(row, false, [fact(old, 7), uncovered(new)]);
        turned.advance(1);
    }
    table.reads(
        "10 s behind the failed scans",
        true,
        [fact(old, 8), uncovered(new)],
    );

    turned.advance(10_000);
    table.takes(3_000);
    failed("a failed scan of 3 s", Calls::fail_scan);
    turned.advance(59_999);
    let row = "ahead of 60 s behind a failed scan of 3 s";
    table.reads(row, false, [fact(old, 8), uncovered(new)]);
    turned.advance(1);
    let row = "at 60 s behind it";
    table.reads(row, true, [fact(old, 8), uncovered(new)]);

    table.scanned(|| panic!("a planted panic"));
    turned.advance(10_000);
    table.charge(12, old.task, 1);
    table.steps();
    assert_eq!(table.served.exchange(&asked("")), b"", "a scan that panics");
    table.reads("behind the panic", false, [fact(old, 8), uncovered(new)]);
    turned.advance(9_999);
    table.reads("9,999 ms behind", false, [fact(old, 8), uncovered(new)]);
    turned.advance(1);
    table.reads("10 s behind it", true, [fact(old, 9), uncovered(new)]);

    let slow = turned.clone();
    table.scanned(move || {
        slow.advance(12_000);
        panic!("a planted panic behind 12 s")
    });
    turned.advance(10_000);
    table.charge(13, old.task, 1);
    table.steps();
    assert_eq!(
        table.served.exchange(&asked("")),
        b"",
        "a panic behind 12 s"
    );
    turned.advance(239_999);
    let row = "ahead of 240 s behind a panic of 12 s";
    table.reads(row, false, [fact(old, 9), uncovered(new)]);
    turned.advance(1);
    table.reads("at 240 s", true, [fact(old, 10), uncovered(new)]);
    table.served.close();
    case.finish();
}

#[test]
fn a_page_states_the_time_of_the_table_it_took_while_a_newer_one_comes_to_stand() {
    let case = Case::new("ep-pages-newer");
    let table = Table::new(&case, START + 1_000);
    let (old, new, calls) = (&table.old, &table.new, &table.served.calls);
    table.reads("a table", true, [fact(old, 0), uncovered(new)]);
    table.charge(10, old.task, 7);
    let took = table.expected([fact(old, 0), uncovered(new)]);
    let sink = std::fs::read(table.served.layout.data().join(SINK)).expect("the sink");

    let gate = calls.key.lock().expect("the row reads wait");
    let made = calls.count();
    let (address, client) = (table.served.address, table.served.client.clone());
    let early = std::thread::spawn(move || support::exchange(address, &client, &asked("")));
    while calls.count() == made {
        assert!(!early.is_finished(), "an answer with no row read");
        std::thread::yield_now();
    }
    append(&table.served, b"{}\n");
    table.served.turned.advance(10_000);
    let newer = table.steps();
    let behind = asked(&format!("?cursor={}", sink.len()));
    let behind = support::document(&table.served.exchange(&behind));
    assert_eq!(behind["costs_at_ms"], newer, "a line with no row to read");
    drop(gate);
    let early = early.join().expect("the earlier read");
    assert_eq!(support::parts(&early).2, took);
    table.served.close();
    case.finish();
}

#[test]
fn a_read_beside_a_held_scan_waits_at_no_lock_of_the_table() {
    let case = Case::new("ep-pages-held");
    let table = Table::new(&case, START + 1);
    let (old, new) = (&table.old, &table.new);
    let beside = |row: &str, standing: [String; 2], scanned: [String; 2]| {
        let (enters, entered) = mpsc::channel();
        let (release, released) = mpsc::channel::<()>();
        let clock = table.clock.clone();
        table.scanned(move || {
            clock.advance(1);
            enters.send(()).expect("the case waits for the scan");
            let _ = released.recv();
        });
        let (address, client) = (table.served.address, table.served.client.clone());
        let costs_at = table.steps();
        let held = std::thread::spawn(move || support::exchange(address, &client, &asked("")));
        entered
            .recv_timeout(support::DEADLINE)
            .expect("the scan starts");
        table.served.turned.advance(100_000);
        table.reads(row, false, standing);
        drop(release);
        table.costs_at.set(Some(costs_at));
        let answer = held.join().expect("the scanning read");
        assert_eq!(
            support::parts(&answer).2,
            table.expected(scanned),
            "{row}: the scan's own read"
        );
    };
    table.charge(10, old.task, 7);
    beside(
        "no table stands",
        [uncovered(old), uncovered(new)],
        [fact(old, 7), uncovered(new)],
    );
    table.charge(11, old.task, 1);
    table.served.turned.advance(2_000_000);
    beside(
        "a table stands",
        [fact(old, 7), uncovered(new)],
        [fact(old, 8), fact(new, 0)],
    );
    table.served.close();
    case.finish();
}

#[test]
fn beside_seven_held_reads_a_further_read_is_503_with_no_store_call_and_a_post_is_served() {
    const READS: usize = tod_listener_https::WORKERS - 1;
    let case = Case::new("ep-pages-permits");
    let served = Served::new(&case, &StoreClock::at(START), quiet());
    append(&served, &numbered(0..1));
    let whole = served.exchange(&asked(""));
    assert_eq!(status_line(&whole), "HTTP/1.1 200 OK");
    let calls = served.calls.count();
    let row_reads = served.calls.key.lock().expect("the row reads' lock");
    let read = || {
        let (address, client) = (served.address, served.client.clone());
        std::thread::spawn(move || support::exchange(address, &client, &asked("")))
    };
    let held: Vec<_> = (0..READS).map(|_| read()).collect();
    while served.calls.count() < calls + READS {
        let ended = held.iter().any(std::thread::JoinHandle::is_finished);
        assert!(!ended, "each of the seven reads is at work");
        std::thread::yield_now();
    }
    served.turned.advance(10_000);
    for query in ["?limit=0"; READS].into_iter().chain(["", ""]) {
        let answer = served.exchange(&asked(query));
        assert_eq!(answer, support::UNAVAILABLE, "{query:?} past the seventh");
    }
    assert_eq!(served.calls.count(), calls + READS, "no store call");
    let sent = served.exchange(&post("/v1/intake", &event("mail", "a", "x")));
    assert_eq!(sent, ACCEPTED, "a post beside the seven");
    let health = served.exchange(&get("/v1/health"));
    assert_eq!(status_line(&health), "HTTP/1.1 200 OK");
    drop(row_reads);
    for read in held {
        assert_eq!(read.join().expect("a held read"), whole);
    }
    let last = served.exchange(&asked(""));
    assert_eq!(last, whole, "behind the seven and READS refusals or more");
    served.close();
    case.finish();
}

#[test]
fn a_read_behind_eight_reads_in_turn_that_end_early_is_served_whole() {
    let case = Case::new("ep-pages-permits-back");
    let served = Served::new(&case, &StoreClock::at(START), quiet());
    append(&served, &numbered(0..1));
    let whole = served.exchange(&asked(""));
    assert_eq!(status_line(&whole), "HTTP/1.1 200 OK");
    let panics = |calls: &Calls| {
        let panics: CommitStop = Box::new(|| panic!("a planted panic"));
        *calls.scanned.lock().expect("the hook") = Some(panics);
    };
    let unread = |calls: &Calls| {
        let mut id = [0; 32];
        id[24..].copy_from_slice(&of(0..1)[0].to_be_bytes());
        calls.fail_get(Key::from_bytes(RecordKind::Operation, &id).expect("the line's key"));
    };
    let ends = [
        (
            "a failed scan",
            Calls::fail_scan as fn(&Calls),
            "",
            support::UNAVAILABLE,
        ),
        ("a scan that panics", panics, "", b""),
        ("a failed row read", unread, "", support::UNAVAILABLE),
        ("a limit out of its range", |_| {}, "?limit=0", REFUSED),
        ("a cursor at no boundary", |_| {}, "?cursor=1", REFUSED),
    ];
    for (row, arm, query, answer) in ends {
        for turn in 1..=tod_listener_https::WORKERS {
            arm(&served.calls);
            served.turned.advance(10_000);
            assert_eq!(served.exchange(&asked(query)), answer, "{row}, read {turn}");
        }
        *served.calls.key.lock().expect("the row reads' lock") = None;
        let last = served.exchange(&asked(""));
        assert_eq!(last, whole, "behind {row} in WORKERS - 1 turns or more");
    }
    let (sink, aside) = (served.layout.data().join(SINK), case.root().join("aside"));
    std::fs::rename(&sink, &aside).expect("the sink moves aside");
    for turn in 1..=tod_listener_https::WORKERS {
        let answer = served.exchange(&asked(""));
        assert_eq!(answer, support::UNAVAILABLE, "no sink, read {turn}");
    }
    std::fs::rename(&aside, &sink).expect("the sink returns");
    assert_eq!(served.exchange(&asked("")), whole, "behind no sink");
    served.close();
    case.finish();
}

#[test]
fn six_held_reads_keep_their_permits_beside_five_early_ends() {
    let case = Case::new("ep-pages-permits-beside");
    let served = Served::new(&case, &StoreClock::at(START), quiet());
    append(&served, &numbered(0..1));
    served.exchange(&asked(""));
    let hold = |_| {
        let (address, client) = (served.address, served.client.clone());
        let read = move || support::exchange(address, &client, &asked("?cursor=0"));
        let (calls, held) = (served.calls.count(), std::thread::spawn(read));
        while served.calls.count() == calls {
            assert!(!held.is_finished(), "a permit is free");
            std::thread::yield_now();
        }
        held
    };
    let row_reads = served.calls.key.lock().expect("the row reads' lock");
    let mut held: Vec<_> = (2..tod_listener_https::WORKERS).map(hold).collect();
    let panics: CommitStop = Box::new(|| panic!("a planted panic"));
    *served.calls.scanned.lock().expect("the hook") = Some(panics);
    served.turned.advance(10_000);
    served.exchange(&asked(""));
    served.calls.fail_now();
    served.turned.advance(10_000);
    for query in ["", "?limit=0", "?cursor=1", "?cursor=0.0.0"] {
        served.exchange(&asked(query));
    }
    held.push(hold(0));
    let eighth = served.exchange(&asked("?limit=0"));
    assert_eq!(eighth, support::UNAVAILABLE, "past the seventh");
    drop(row_reads);
    held.into_iter().for_each(|read| drop(read.join()));
    served.close();
    case.finish();
}

#[test]
fn a_read_behind_eight_pages_in_turn_that_end_at_the_byte_count_is_served() {
    let case = Case::new("ep-pages-permits-bytes");
    let served = Served::new(&case, &StoreClock::at(START), quiet());
    append(&served, [sized(0, BYTES), sized(1, 40)].concat().as_bytes());
    for turn in 0..=tod_listener_https::WORKERS {
        let (numbers, _, next) = read(&served, "");
        assert_eq!(numbers, [0], "read {turn}");
        assert!(next.is_some(), "line 1 stands on the next page");
    }
    served.close();
    case.finish();
}
