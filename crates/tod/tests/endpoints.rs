//! The cases exercise the loopback listener with a client certificate verified against `keys.front_pem`.
#![cfg(target_os = "linux")]

#[path = "service/support.rs"]
mod support;

use std::io::{BufRead, Write};
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::Path;
use std::process::{ChildStdin, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, Condvar, Mutex, PoisonError};

use tod::serve::endpoints::{self, Endpoints};
use tod::serve::health::Shown;
use tod::serve::layout::{Layout, SINK, SPOOL};
use tod::serve::run::{Stepped, Wait, Wake, Woke};
use tod::serve::stop::Stop;
use tod::serve::wire::Wired;
use tod_core::ports::intake::Intake;
use tod_core::ports::record_store::{Record, RecordStore};
use tod_core::records::{ContentHash, EventStatus};
use tod_intake_spool::IntakeSpool;
use tod_kernel::{EndCause, PassKind};
use tod_listener_https::{Gate, Listener, Serving};

use support::{Case, LINE, START, StoreClock};

const CHILD: &str = "child";
const PRINCIPAL: &str = "case-front-caller";

fn post(path: &str, body: &[u8]) -> Vec<u8> {
    let head = format!(
        "POST {path} HTTP/1.1\r\nHost: localhost\r\nx-tod-principal: {PRINCIPAL}\r\nContent-Length: {}\r\n\r\n",
        body.len()
    );
    [head.as_bytes(), body].concat()
}

fn get(path: &str) -> Vec<u8> {
    format!("GET {path} HTTP/1.1\r\nHost: localhost\r\nx-tod-principal: {PRINCIPAL}\r\n\r\n")
        .into_bytes()
}

fn event(feed: &str, id: &str, body: &str) -> Vec<u8> {
    format!(
        r#"{{"v":1,"feed":"{feed}","port":"p","source":"s","id":"{id}","at":1,"body":"{body}"}}"#
    )
    .into_bytes()
}

const ACCEPTED: &[u8] =
    b"HTTP/1.1 202 Accepted\r\nContent-Length: 7\r\nContent-Type: application/json\r\nConnection: close\r\n\r\n{\"v\":1}";
const REFUSED: &[u8] =
    b"HTTP/1.1 400 Bad Request\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";

fn status_line(answer: &[u8]) -> String {
    support::parts(answer).0
}

fn members(value: &serde_json::Value) -> Vec<String> {
    value
        .as_object()
        .expect("an object")
        .keys()
        .cloned()
        .collect()
}

fn spool(layout: &Layout) -> IntakeSpool {
    IntakeSpool::open(&layout.data().join(SPOOL)).expect("a second handle of the spool")
}

fn last(layout: &Layout) -> tod_core::records::Position {
    spool(layout).last(&support::source()).expect("last")
}

struct Served {
    serving: Option<Serving>,
    address: SocketAddr,
    client: Arc<rustls::ClientConfig>,
    layout: Layout,
    wired: Option<Wired>,
}

impl Served {
    fn new(case: &Case, clock: &StoreClock, wake: Wake) -> Self {
        let wired = support::wired(case, clock);
        let keys = support::keys();
        let gate = Gate::anchored(&keys.front_pem).expect("the anchor");
        let listener = Listener::new(&keys.key_pem, &keys.chain_pem, gate).expect("a listener");
        let bound = listener
            .bind(IpAddr::V4(Ipv4Addr::LOCALHOST), 0)
            .expect("a bind on loopback");
        let address = bound.address();
        let handler = endpoints::handler(Endpoints {
            producer: Arc::clone(&wired.producer),
            wake,
            stops: support::no_stops(),
            shown: Shown::default(),
            records: wired.opened.records.clone(),
            blobs: wired.opened.blobs.clone(),
            root: case.root().to_path_buf(),
            sink: wired.layout.data().join(SINK),
        });
        let serving = bound.serve(handler).expect("the workers start");
        let client = support::client(&keys, true);
        let layout = wired.layout.clone();
        Self {
            serving: Some(serving),
            address,
            client,
            layout,
            wired: Some(wired),
        }
    }

    fn exchange(&self, request: &[u8]) -> Vec<u8> {
        support::exchange(self.address, &self.client, request)
    }

    fn close(mut self) {
        drop(self.serving.take());
        drop(self.wired.take());
    }
}

#[derive(Default)]
struct Control {
    woken: bool,
    passes: usize,
    idles: usize,
    done: bool,
}

type Shared = Arc<(Mutex<Control>, Condvar)>;

fn control(shared: &Shared) -> std::sync::MutexGuard<'_, Control> {
    shared.0.lock().unwrap_or_else(PoisonError::into_inner)
}

fn waking(clock: &StoreClock) -> (Wait, Wake) {
    let shared: Shared = Arc::default();
    let (read, at) = (Arc::clone(&shared), clock.clone());
    std::thread::spawn(move || {
        for line in std::io::stdin().lock().lines() {
            let line = line.unwrap_or_default();
            let mut held = control(&read);
            match line.split_once(' ') {
                Some(("advance", millis)) => at.advance(millis.parse().expect("a count")),
                _ if line == "pass" => held.passes += 1,
                _ if line == "idle" => held.idles += 1,
                _ => panic!("an unknown line {line:?}"),
            }
            drop(held);
            read.1.notify_all();
        }
        control(&read).done = true;
        read.1.notify_all();
    });
    let woken = Arc::clone(&shared);
    let wake: Wake = Arc::new(move || {
        control(&woken).woken = true;
        woken.1.notify_all();
    });
    let wait: Wait = Box::new(move |_| {
        let mut held = control(&shared);
        loop {
            if held.woken {
                held.woken = false;
                return Woke::Again;
            }
            if held.passes > 0 {
                held.passes -= 1;
                return Woke::Again;
            }
            if held.idles > 0 {
                held.idles -= 1;
                println!("@idle");
                continue;
            }
            if held.done {
                return Woke::Done;
            }
            held = shared.1.wait(held).unwrap_or_else(PoisonError::into_inner);
        }
    });
    (wait, wake)
}

fn claimed(stepped: &Stepped) -> bool {
    matches!(stepped, Stepped::Passed(pass) if pass.did == PassKind::Claimed)
}

fn finished(stepped: &Stepped) -> bool {
    matches!(stepped, Stepped::Passed(pass) if pass.did == PassKind::Ended(EndCause::Finished))
}

fn park(mark: &str) -> ! {
    println!("@at {mark}");
    let _ = std::io::stdout().flush();
    loop {
        std::thread::park();
    }
}

#[test]
fn child() {
    let Some((role, words)) = support::role() else {
        return;
    };
    let dir = std::env::current_dir().expect("the child's working directory");
    let late = START + tod_core::verbs::LEASE_TERM_MS + 1;
    let clock = StoreClock::at(if role == "late" { late } else { START });
    let (wait, wake) = waking(&clock);
    let stops = support::stops(move |stop| match (role.as_str(), stop) {
        ("appended", Stop::Appended) => park("appended"),
        ("claimed", Stop::Stepped(stepped)) if claimed(stepped) => park("claimed"),
        ("finished", Stop::Stepped(stepped)) if finished(stepped) => park("finished"),
        _ => {}
    });
    let (references, client) = support::given();
    let mut host = support::host(&clock, wait, stops);
    host.wake = wake;
    let status = tod::serve::entry(words, &dir, host, references, &client);
    std::process::exit(i32::from(status));
}

struct Up {
    process: std::process::Child,
    input: Option<ChildStdin>,
    lines: Receiver<String>,
    address: SocketAddr,
    output: Arc<Mutex<Vec<u8>>>,
    readers: Vec<std::thread::JoinHandle<()>>,
}

impl Up {
    fn start(root: &Path, role: &str, stand_in: &support::StandIn) -> Self {
        let mut command = support::rerun(CHILD, role, root, &LINE);
        support::give(&mut command, stand_in, &support::references());
        command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut process = command.spawn().expect("the child runs");
        let (input, out) = (process.stdin.take(), process.stdout.take());
        let err = process.stderr.take().expect("the child's piped errors");
        let output = Arc::new(Mutex::new(Vec::new()));
        let (send, lines) = mpsc::channel();
        let out = std::io::BufReader::new(out.expect("the child's piped output"));
        let kept = Arc::clone(&output);
        let lines_read = std::thread::spawn(move || {
            for line in out.split(b'\n') {
                let Ok(line) = line else { return };
                let mut kept = kept.lock().unwrap_or_else(PoisonError::into_inner);
                kept.extend_from_slice(&line);
                kept.push(b'\n');
                drop(kept);
                if send
                    .send(String::from_utf8_lossy(&line).into_owned())
                    .is_err()
                {
                    return;
                }
            }
        });
        let kept = Arc::clone(&output);
        let errors_read = std::thread::spawn(move || {
            let (mut err, mut chunk) = (err, [0_u8; 4096]);
            while let Ok(count @ 1..) = std::io::Read::read(&mut err, &mut chunk) {
                let mut kept = kept.lock().unwrap_or_else(PoisonError::into_inner);
                kept.extend_from_slice(&chunk[..count]);
            }
        });
        let mut up = Self {
            process,
            input,
            lines,
            address: SocketAddr::from((Ipv4Addr::LOCALHOST, 0)),
            output,
            readers: vec![lines_read, errors_read],
        };
        let line = up.line(tod::serve::STARTED);
        up.address = support::started(&line).expect("the start line names the address");
        up
    }

    fn line(&mut self, token: &str) -> String {
        loop {
            let line = self.lines.recv_timeout(support::DEADLINE);
            let Ok(line) = line else {
                let output = self.output.lock().unwrap_or_else(PoisonError::into_inner);
                let output = String::from_utf8_lossy(&output);
                panic!("the child ends before a line of {token}: {output}");
            };
            if line.contains(token) {
                return line;
            }
        }
    }

    fn send(&mut self, line: &str) {
        let input = self.input.as_mut().expect("the child's input");
        writeln!(input, "{line}").expect("the child reads its input");
        input.flush().expect("the child reads its input");
    }

    fn idle(&mut self) {
        self.send("idle");
        self.line("@idle");
    }

    fn pass(&mut self) {
        self.send("pass");
        self.idle();
    }

    fn exchange(&self, client: &Arc<rustls::ClientConfig>, request: &[u8]) -> Vec<u8> {
        support::exchange(self.address, client, request)
    }

    fn finish(mut self) -> std::process::ExitStatus {
        drop(self.input.take());
        let status = self.process.wait().expect("the child's status");
        for reader in self.readers.drain(..) {
            reader.join().expect("a reader of the child's output ends");
        }
        status
    }

    fn kill(mut self) {
        self.process.kill().expect("the signal is sent");
        self.process.wait().expect("the child's status");
    }
}

impl Drop for Up {
    fn drop(&mut self) {
        let _ = self.process.kill();
        let _ = self.process.wait();
    }
}

fn health(up: &Up, client: &Arc<rustls::ClientConfig>) -> serde_json::Value {
    support::document(&up.exchange(client, &get("/v1/health")))
}

fn intake(document: &serde_json::Value) -> &serde_json::Value {
    &document["sources"][0]
}

fn quiet() -> Wake {
    Arc::new(|| {})
}

fn settle(case: &Case) {
    let clock = StoreClock::at(START);
    let host = support::host(&clock, support::done_at_first_wait(), support::no_stops());
    assert_eq!(support::entry(support::line(), case.root(), host), 0);
}

mod ep_1_intake_reads_three_members {
    use super::*;

    fn padded(id: &str, length: usize) -> Vec<u8> {
        let head = format!(r#"{{"v":1,"feed":"mail","id":"{id}","body":""#);
        let pad = length - head.len() - 2;
        format!("{head}{}\"}}", "x".repeat(pad)).into_bytes()
    }

    fn accepted_rows() -> Vec<(String, Vec<u8>)> {
        let feed = "a".repeat(tod::serve::endpoints::intake::FEED_BYTES);
        let id = "i".repeat(256);
        vec![
            ("sender's form".into(), event("mail", "a", "hello")),
            ("feed at 59".into(), event(&feed, "b", "x")),
            ("id at 256".into(), event("mail", &id, "x")),
            ("alphabet".into(), event("m_a-i.l9", "c", "x")),
            ("members absent".into(), br#"{"v":1,"feed":"mail","id":"d"}"#.to_vec()),
            ("escaped id".into(), br#"{"id":"e\u0041","feed":"mail","v":1}"#.to_vec()),
            ("repeated other".into(), br#"{"v":1,"feed":"mail","id":"f","x":1,"x":2}"#.to_vec()),
            ("names a task".into(), br#"{"v":1,"feed":"mail","id":"g","task":"00000000000000000000000000000001","correlation_id":"c","subjects":["s"]}"#.to_vec()),
            ("body at the bound".into(), padded("h", 1_048_576)),
            (" leading space".into(), b" {\"v\":1,\"feed\":\"mail\",\"id\":\"j\"} ".to_vec()),
        ]
    }

    fn refused_rows() -> Vec<(&'static str, Vec<u8>)> {
        let feed = "a".repeat(tod::serve::endpoints::intake::FEED_BYTES + 1);
        let id = "i".repeat(257);
        vec![
            ("empty body", Vec::new()),
            ("feed empty", event("", "a", "x")),
            ("feed at 60", event(&feed, "a", "x")),
            ("feed upper", event("Mail", "a", "x")),
            ("feed space", event("ma il", "a", "x")),
            ("id empty", event("mail", "", "x")),
            ("id at 257", event("mail", &id, "x")),
            ("v 2", br#"{"v":2,"feed":"mail","id":"a"}"#.to_vec()),
            ("v 1.0", br#"{"v":1.0,"feed":"mail","id":"a"}"#.to_vec()),
            ("v text", br#"{"v":"1","feed":"mail","id":"a"}"#.to_vec()),
            ("v absent", br#"{"feed":"mail","id":"a"}"#.to_vec()),
            ("feed absent", br#"{"v":1,"id":"a"}"#.to_vec()),
            ("id absent", br#"{"v":1,"feed":"mail"}"#.to_vec()),
            (
                "id repeated",
                br#"{"v":1,"feed":"mail","id":"a","id":"b"}"#.to_vec(),
            ),
            (
                "feed repeated",
                br#"{"v":1,"feed":"mail","feed":"mail","id":"a"}"#.to_vec(),
            ),
            (
                "v repeated",
                br#"{"v":1,"v":1,"feed":"mail","id":"a"}"#.to_vec(),
            ),
            ("id a number", br#"{"v":1,"feed":"mail","id":1}"#.to_vec()),
            (
                "malformed tail",
                br#"{"v":1,"feed":"mail","id":"a"}x"#.to_vec(),
            ),
            (
                "second object",
                br#"{"v":1,"feed":"mail","id":"a"}{}"#.to_vec(),
            ),
            ("an array", br#"[1,"mail","a"]"#.to_vec()),
            ("unclosed", br#"{"v":1,"feed":"mail","id":"a""#.to_vec()),
            (
                "invalid UTF-8 unread",
                [
                    &br#"{"v":1,"feed":"mail","id":"a","body":""#[..],
                    &[0xff, 0xfe],
                    b"\"}",
                ]
                .concat(),
            ),
        ]
    }

    #[test]
    fn the_table_reads_202_for_the_rule_and_400_with_the_last_position_unchanged_for_the_rest() {
        let case = Case::new("ep-1-table");
        let clock = StoreClock::at(START);
        let served = Served::new(&case, &clock, quiet());
        let reader = spool(&served.layout);
        let source = support::source();
        for (row, body) in refused_rows() {
            let before = reader.last(&source).expect("last");
            let answer = served.exchange(&post("/v1/intake", &body));
            assert_eq!(answer, REFUSED, "{row}");
            assert_eq!(
                reader.last(&source).expect("last"),
                before,
                "{row}: nothing appended"
            );
        }
        let start = reader.last(&source).expect("last");
        let rows = accepted_rows();
        for (row, body) in &rows {
            let answer = served.exchange(&post("/v1/intake", body));
            assert_eq!(answer, ACCEPTED, "{row}");
        }
        let read = reader.read(&source, start, rows.len() + 1).expect("a read");
        assert_eq!(read.arrivals().len(), rows.len());
        for ((row, body), arrival) in rows.iter().zip(read.arrivals()) {
            assert_eq!(
                arrival.payload(),
                body.as_slice(),
                "{row}: the body byte for byte"
            );
            assert!(arrival.subjects().is_empty(), "{row}");
            assert_eq!(
                (arrival.task(), arrival.correlation_id()),
                (None, None),
                "{row}"
            );
            let kind = arrival.kind().as_str();
            assert!(kind.starts_with("feed."), "{row}: {kind}");
        }
        let stored: Vec<(&str, &str)> = read
            .arrivals()
            .iter()
            .map(|arrival| (arrival.key().as_str(), arrival.kind().as_str()))
            .collect();
        let (long_feed, long_id) = (format!("feed.{}", "a".repeat(59)), "i".repeat(256));
        let expected = [
            ("a", "feed.mail"),
            ("b", long_feed.as_str()),
            (long_id.as_str(), "feed.mail"),
            ("c", "feed.m_a-i.l9"),
            ("d", "feed.mail"),
            ("eA", "feed.mail"),
            ("f", "feed.mail"),
            ("g", "feed.mail"),
            ("h", "feed.mail"),
            ("j", "feed.mail"),
        ];
        assert_eq!(stored, expected, "each key decoded and each kind");
        drop(reader);
        served.close();
        settle(&case);
        let records = support::open_records(&case.layout(), &clock);
        let events = support::events(&records);
        assert_eq!(
            events.len(),
            rows.len(),
            "each 202 row has its event: {events:?}"
        );
        let cursor = records.get(&tod_core::records::Key::SourceCursor(source));
        let Some(Record::SourceCursor(cursor)) =
            cursor.expect("a read").map(|row| row.into_record())
        else {
            panic!("the cursor");
        };
        assert_eq!(cursor.last_failure, None, "the take-in refused no arrival");
        case.finish();
    }
}

mod ep_3_intake_durable_before_202 {
    use super::*;

    #[test]
    fn the_wake_follows_the_append_and_the_answers_carry_their_header_sets() {
        let case = Case::new("ep-3-wake");
        let clock = StoreClock::at(START);
        settle(&case);
        let layout = case.layout();
        let woken = Arc::new(Mutex::new(Vec::new()));
        let seen = Arc::clone(&woken);
        let reader = Arc::new(spool(&layout));
        let read = Arc::clone(&reader);
        let wake: Wake = Arc::new(move || {
            let last = read.last(&support::source()).expect("last");
            seen.lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push(last);
        });
        let served = Served::new(&case, &clock, wake);
        let start = reader.last(&support::source()).expect("last");
        for id in ["a", "b"] {
            assert_eq!(
                served.exchange(&post("/v1/intake", &event("mail", id, "x"))),
                ACCEPTED
            );
        }
        let woken = woken.lock().unwrap_or_else(PoisonError::into_inner).clone();
        let after =
            |count: u64| tod_core::records::Position::new(start.get() + count).expect("a position");
        assert_eq!(
            woken,
            [after(1), after(2)],
            "each wake reads its own append"
        );
        let answer = served.exchange(&post("/v1/intake", b"{}"));
        assert_eq!(answer, REFUSED);
        let golden: serde_json::Value =
            serde_json::from_slice(&support::parts(ACCEPTED).2).expect("JSON");
        assert_eq!(members(&golden), ["v"]);
        served.close();
        case.finish();
    }

    #[test]
    fn a_dead_producer_handle_answers_503_with_0_bytes_and_leaves_the_last_position() {
        let case = Case::new("ep-3-dead");
        let clock = StoreClock::at(START);
        settle(&case);
        let layout = case.layout();
        let served = Served::new(&case, &clock, quiet());
        let producer = Arc::clone(&served.wired.as_ref().expect("the wiring").producer);
        let file = layout.data().join(SPOOL).join(tod_intake_spool::FILE_NAME);
        let flags =
            rusqlite::OpenFlags::SQLITE_OPEN_READ_WRITE | rusqlite::OpenFlags::SQLITE_OPEN_NOFOLLOW;
        let connection =
            rusqlite::Connection::open_with_flags(file, flags).expect("a connection of the case");
        let source = support::source();
        connection
            .execute(
                "INSERT INTO delivery (source, position, key, kind, subjects, payload)
                 VALUES (?1, 1, x'6b', x'6b', x'', x'')",
                [source.as_str().as_bytes()],
            )
            .expect("a delivery with no source row");
        assert!(producer.last(&source).is_err(), "the read meets the damage");
        assert!(
            producer.is_dead(),
            "the damage leaves the producer handle dead"
        );
        connection
            .execute("DELETE FROM delivery WHERE position = 1", [])
            .expect("the damage goes");
        drop(connection);
        let before = last(&layout);
        let answer = served.exchange(&post("/v1/intake", &event("mail", "a", "x")));
        assert_eq!(answer, support::UNAVAILABLE, "the exact 503");
        assert_eq!(last(&layout), before, "nothing appended");
        drop(producer);
        served.close();
        case.finish();
    }

    #[test]
    fn an_admitted_post_larger_than_the_sockets_buffer_reads_the_endpoints_status_line() {
        let case = Case::new("ep-3-large");
        let clock = StoreClock::at(START);
        let served = Served::new(&case, &clock, quiet());
        let length = 1_048_576;
        let head = br#"{"v":1,"feed":"mail","id":"large","body":""#;
        let mut body = head.to_vec();
        body.resize(length - 2, b'x');
        body.extend_from_slice(b"\"}");
        let answer = served.exchange(&post("/v1/intake", &body));
        assert_eq!(answer, ACCEPTED, "the event's answer reaches the client");
        let refused = vec![b'x'; length];
        let answer = served.exchange(&post("/v1/intake", &refused));
        assert_eq!(answer, REFUSED, "the refusal reaches the client");
        let operator = vec![b' '; tod_listener_https::Action::Operator.bound() as usize];
        let answer = served.exchange(&post("/v1/operator", &operator));
        assert_eq!(answer, REFUSED, "the operator's refusal reaches the client");
        served.close();
        case.finish();
    }
}

mod ep_5_intake_repeat_is_one_event {
    use super::*;

    #[test]
    fn two_bodies_under_one_id_and_a_third_post_after_handled_leave_one_event_and_one_task() {
        let case = Case::new("ep-5-repeat");
        let clock = StoreClock::at(START);
        let (first, second) = (
            event("mail", "one", "first"),
            event("chat", "one", "second"),
        );
        let served = Served::new(&case, &clock, quiet());
        let start = last(&served.layout);
        assert_eq!(served.exchange(&post("/v1/intake", &first)), ACCEPTED);
        assert_eq!(served.exchange(&post("/v1/intake", &second)), ACCEPTED);
        assert_eq!(last(&served.layout).get(), start.get() + 2, "two positions");
        served.close();
        settle(&case);
        let held = |clock: &StoreClock| {
            let records = support::open_records(&case.layout(), clock);
            support::ended(&records, 1);
            let event = support::events(&records).remove(0);
            assert_eq!(
                event.payload_hash,
                ContentHash::of(&first),
                "the first body stands"
            );
            assert_eq!(event.kind.as_str(), "feed.mail", "the first kind stands");
            (event, support::tasks(&records).remove(0))
        };
        let (event, task) = held(&clock);
        let served = Served::new(&case, &clock, quiet());
        assert_eq!(
            served.exchange(&post("/v1/intake", &second)),
            ACCEPTED,
            "a post after handled"
        );
        served.close();
        settle(&case);
        let (again, done) = held(&clock);
        assert_eq!((again.id, again.task), (event.id, event.task));
        assert_eq!(done, task, "no second run");
        case.finish();
    }
}

fn operator(word: &str, task: Option<&str>) -> Vec<u8> {
    let task = task
        .map(|task| format!(r#","task":"{task}""#))
        .unwrap_or_default();
    post(
        "/v1/operator",
        format!(r#"{{"v":1,"command":"{word}"{task}}}"#).as_bytes(),
    )
}

fn task_id() -> String {
    let at = tod_core::records::Timestamp::from_millis(0xabc_def);
    tod_core::records::TaskId::mint(at, 0xfed)
        .expect("an id")
        .to_string()
}

mod ep_7_operator_closed_route {
    use super::*;

    const OTHER_WORDS: [&str; 1] = ["load"];

    #[test]
    fn the_four_forms_read_200_and_every_other_form_reads_400_with_every_version_unchanged() {
        let case = Case::new("ep-7-closed");
        let clock = StoreClock::at(START);
        let served = Served::new(&case, &clock, quiet());
        let id = task_id();
        for (word, task) in [
            ("status", None),
            ("pause", None),
            ("resume", None),
            ("cancel", Some(id.as_str())),
        ] {
            let answer = served.exchange(&operator(word, task));
            assert_eq!(status_line(&answer), "HTTP/1.1 200 OK", "{word}");
        }
        let mut bodies: Vec<Vec<u8>> = OTHER_WORDS
            .iter()
            .chain(&["serve", "drill", "stat", "Status", ""])
            .map(|word| format!(r#"{{"v":1,"command":"{word}"}}"#).into_bytes())
            .collect();
        bodies.extend([
            br#"{"v":1,"command":"cancel"}"#.to_vec(),
            format!(r#"{{"v":1,"command":"status","task":"{id}"}}"#).into_bytes(),
            br#"{"v":1,"command":"status","x":1}"#.to_vec(),
            br#"{"v":2,"command":"status"}"#.to_vec(),
            br#"{"command":"status"}"#.to_vec(),
            br#"{"v":1,"command":"status","command":"status"}"#.to_vec(),
            br#"{"v":1,"command":"cancel","task":null}"#.to_vec(),
            br#"{"v":1,"command":"cancel","task":"0123"}"#.to_vec(),
            format!(
                r#"{{"v":1,"command":"cancel","task":"{}"}}"#,
                id.to_uppercase()
            )
            .into_bytes(),
            br#"["status"]"#.to_vec(),
            br#"{"v":1,"command":"status"}x"#.to_vec(),
            Vec::new(),
        ]);
        let records = support::open_records(&served.layout, &clock);
        for body in bodies {
            let before = support::versioned(&records);
            let answer = served.exchange(&post("/v1/operator", &body));
            assert_eq!(answer, REFUSED, "{}", String::from_utf8_lossy(&body));
            assert_eq!(support::versioned(&records), before, "no store call");
        }
        drop(records);
        served.close();
        case.finish();
    }
}

mod ep_8_operator_answer_is_the_command {
    use super::*;

    fn ran(answer: &[u8]) -> (u64, Vec<String>, Vec<String>) {
        let ran = support::document(answer);
        assert_eq!(members(&ran), ["err", "exit", "out", "v"]);
        let lines = |name: &str| {
            let lines = ran[name].as_array().expect("a list");
            lines
                .iter()
                .map(|line| line.as_str().expect("a line").to_owned())
                .collect()
        };
        (
            ran["exit"].as_u64().expect("an exit"),
            lines("out"),
            lines("err"),
        )
    }

    fn binary(case: &Case, clock: &StoreClock, words: &[&str]) -> (u64, Vec<String>, Vec<String>) {
        let command = tod::cli::parse(support::words(words)).expect("the binary's words");
        let ports = support::operator_ports(&case.layout(), clock);
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let exit = tod::operator::run(&command, &ports, &mut out, &mut err);
        let lines = |text: &[u8]| {
            String::from_utf8_lossy(text)
                .lines()
                .map(str::to_owned)
                .collect()
        };
        (exit as u64, lines(&out), lines(&err))
    }

    #[test]
    fn each_command_answers_the_binarys_status_and_lines_and_a_repeat_the_same_rows() {
        let case = Case::new("ep-8-equal");
        let clock = StoreClock::at(START);
        let served = Served::new(&case, &clock, quiet());
        assert_eq!(
            served.exchange(&post("/v1/intake", &event("mail", "a", "x"))),
            ACCEPTED
        );
        served.close();
        settle(&case);
        let done = support::tasks(&support::open_records(&case.layout(), &clock))[0]
            .id
            .to_string();
        let served = Served::new(&case, &clock, quiet());
        let root = case.root().display().to_string();
        let absent = task_id();
        let rows = [
            ("status", None),
            ("pause", None),
            ("status", None),
            ("resume", None),
            ("cancel", Some(absent.as_str())),
            ("cancel", Some(done.as_str())),
        ];
        for (word, task) in rows {
            let answer = served.exchange(&operator(word, task));
            let words: Vec<&str> = [word, root.as_str()].into_iter().chain(task).collect();
            assert_eq!(
                ran(&answer),
                binary(&case, &clock, &words),
                "{word} {task:?}"
            );
        }
        let records = support::open_records(&case.layout(), &clock);
        for (word, task) in [
            ("pause", None),
            ("resume", None),
            ("cancel", Some(absent.as_str())),
        ] {
            let first = ran(&served.exchange(&operator(word, task)));
            let rows = support::versioned(&records);
            let second = ran(&served.exchange(&operator(word, task)));
            assert_eq!(first.0, second.0, "{word}: the same exit");
            assert_eq!(support::versioned(&records), rows, "{word}: the same rows");
        }
        drop(records);
        served.close();
        case.finish();
    }
}

mod ep_13_reports_complete_lines {
    use super::*;
    use tod_core::ports::destination::Destination;

    fn reports(served: &Served) -> serde_json::Value {
        let document = support::document(&served.exchange(&get("/v1/reports")));
        assert_eq!(members(&document), ["reports", "v"]);
        document
    }

    fn report() -> (tod_core::records::Operation, Vec<u8>) {
        use tod_core::records::{
            CompartmentId, DestinationId, EffectKind, Operation, OperationId, OperationState,
            ScopeId, Serves, TaskId, Timestamp,
        };
        let at = Timestamp::from_millis(START);
        let scope = ScopeId::mint(at, 1).expect("an id");
        let compartment = CompartmentId::of(scope);
        let task = TaskId::mint(at, 2).expect("an id");
        let kind = EffectKind::new("report").expect("a label");
        let to = DestinationId::new("private").expect("a name");
        let id = OperationId::derive(compartment, task, Serves::Goal, &kind, &to);
        let payload = b"a report".to_vec();
        let hash = ContentHash::of(&payload);
        let mut operation = Operation::new(id, task, hash, to, scope, compartment, at);
        operation.state = OperationState::Dispatched;
        (operation, payload)
    }

    #[test]
    fn the_list_holds_each_complete_line_verbatim_and_an_unreadable_sink_reads_503() {
        let case = Case::new("ep-13-reports");
        let clock = StoreClock::at(START);
        let served = Served::new(&case, &clock, quiet());
        assert_eq!(
            reports(&served)["reports"],
            serde_json::json!([]),
            "a fresh root"
        );
        for id in ["a", "b", "c"] {
            assert_eq!(
                served.exchange(&post("/v1/intake", &event("mail", id, "x"))),
                ACCEPTED
            );
        }
        served.close();
        settle(&case);
        support::ended(&support::open_records(&case.layout(), &clock), 3);
        let served = Served::new(&case, &clock, quiet());
        assert_eq!(
            reports(&served)["reports"],
            serde_json::json!([]),
            "three events ran"
        );
        let sink = served.layout.data().join(SINK);
        let file =
            tod_destination_file::FileDestination::open(&sink).expect("the sink's own handle");
        let (operation, payload) = report();
        file.deliver(&operation, &payload).expect("one line");
        let line = std::fs::read(&sink).expect("the sink");
        let answer = served.exchange(&get("/v1/reports"));
        let body = support::parts(&answer).2;
        let expected = [
            &br#"{"v":1,"reports":["#[..],
            &line[..line.len() - 1],
            b"]}",
        ]
        .concat();
        assert_eq!(body, expected, "the line byte for byte");
        let entry: serde_json::Value = serde_json::from_slice(&line).expect("the line's object");
        assert_eq!(reports(&served)["reports"], serde_json::json!([entry]));
        let mut torn = std::fs::OpenOptions::new()
            .append(true)
            .open(&sink)
            .expect("the sink");
        let written = br#"{ "receipt":"r",  "key" : "k", "later": [1, 2] }"#;
        torn.write_all(written)
            .and_then(|()| torn.write_all(b"\n"))
            .expect("a second line");
        let expected = [&expected[..expected.len() - 2], b",", written, b"]}"].concat();
        let answer = served.exchange(&get("/v1/reports"));
        assert_eq!(
            support::parts(&answer).2,
            expected,
            "a written line verbatim"
        );
        torn.write_all(br#"{"key":"torn"#).expect("a torn tail");
        drop(torn);
        assert_eq!(
            support::parts(&served.exchange(&get("/v1/reports"))).2,
            expected,
            "the torn tail"
        );
        drop(file);
        std::fs::remove_file(&sink).expect("the sink goes");
        std::fs::create_dir(&sink).expect("a directory in its place");
        assert_eq!(served.exchange(&get("/v1/reports")), support::UNAVAILABLE);
        std::fs::remove_dir(&sink).expect("the directory goes");
        served.close();
        case.finish();
    }
}

mod ep_11_health_is_the_last_pass {
    use super::*;

    const DOCUMENT: [&str; 12] = [
        "at_ms",
        "gate",
        "leases_held",
        "mode",
        "paused",
        "pid",
        "reason",
        "region",
        "sources",
        "started_at_ms",
        "status",
        "v",
    ];
    const SOURCE: [&str; 5] = [
        "accepted",
        "oldest_pending_age_ms",
        "pending",
        "source",
        "state",
    ];

    fn figures(document: &serde_json::Value) -> (u64, u64, String, bool) {
        let source = intake(document);
        (
            source["accepted"].as_u64().expect("accepted"),
            source["pending"].as_u64().expect("pending"),
            source["state"].as_str().expect("a state").to_owned(),
            document["paused"].as_bool().expect("paused"),
        )
    }

    #[test]
    fn the_document_holds_every_member_from_the_first_connection_and_moves_with_each_pass_alone() {
        let case = Case::new("ep-11-health");
        let (layout, clock) = (case.layout(), StoreClock::at(START));
        let keys = support::keys();
        let mut stand_in = support::StandIn::serving(&keys);
        let client = support::client(&keys, true);
        let mut up = Up::start(case.root(), "up", &stand_in);
        let first = health(&up, &client);
        assert_eq!(members(&first), DOCUMENT);
        assert_eq!(members(intake(&first)), SOURCE);
        assert_eq!(
            members(&first["gate"]),
            ["refused_direct", "refused_verified"]
        );
        let file = support::health(&layout);
        for name in [
            "v",
            "status",
            "reason",
            "started_at_ms",
            "pid",
            "mode",
            "region",
        ] {
            assert_eq!(first[name], file[name], "{name}: the file's member");
        }
        assert_eq!(
            first["at_ms"], START,
            "the store's clock at the settled start"
        );
        assert_eq!(figures(&first), (0, 0, "quiet".into(), false));
        assert_eq!(
            intake(&first)["oldest_pending_age_ms"],
            serde_json::Value::Null
        );
        assert_eq!(first["leases_held"], 0);
        for id in ["a", "b", "a", "c", "b"] {
            assert_eq!(
                up.exchange(&client, &post("/v1/intake", &event("mail", id, "x"))),
                ACCEPTED
            );
        }
        up.idle();
        let read = up.exchange(&client, &get("/v1/health"));
        assert_eq!(
            figures(&support::document(&read)),
            (5, 0, "quiet".into(), false)
        );
        assert_eq!(
            up.exchange(&client, &get("/v1/health")),
            read,
            "no pass between two reads"
        );
        let records = support::open_records(&layout, &clock);
        let before = support::versioned(&records);
        let held = up.exchange(&client, &get("/v1/health"));
        assert_eq!(
            support::versioned(&records),
            before,
            "a read writes nothing"
        );
        support::pause(&layout, &clock);
        let paused = support::versioned(&records);
        assert_eq!(
            up.exchange(&client, &get("/v1/health")),
            held,
            "a pause through the case's handles"
        );
        assert_eq!(
            support::versioned(&records),
            paused,
            "a read writes nothing"
        );
        support::resume(&layout, &clock);
        let direct = support::client(&keys, false);
        assert!(support::refused(&up.exchange(&direct, &get("/v1/health"))));
        up.pass();
        let counted = health(&up, &client);
        assert_eq!(
            counted["gate"],
            serde_json::json!({"refused_direct": 1, "refused_verified": 0})
        );
        let answer = up.exchange(&client, &operator("pause", None));
        assert_eq!(status_line(&answer), "HTTP/1.1 200 OK");
        up.pass();
        assert_eq!(
            figures(&health(&up, &client)),
            (5, 0, "paused".into(), true)
        );
        for id in ["d", "e", "d"] {
            assert_eq!(
                up.exchange(&client, &post("/v1/intake", &event("mail", id, "x"))),
                ACCEPTED
            );
        }
        up.idle();
        let stored = support::events(&records);
        let unbound: Vec<_> = stored
            .iter()
            .filter(|event| event.status == EventStatus::Pending)
            .collect();
        assert_eq!(unbound.len(), 2, "the pause holds the arrivals: {stored:?}");
        assert!(
            unbound.iter().all(|event| event.task.is_none()),
            "unbound: {unbound:?}"
        );
        up.send("advance 7");
        up.pass();
        let behind = health(&up, &client);
        assert_eq!(
            figures(&behind),
            (8, 2, "paused".into(), true),
            "held behind a take-in"
        );
        assert_eq!(
            intake(&behind)["oldest_pending_age_ms"],
            7,
            "the age by the store's clock"
        );
        assert_eq!(behind["at_ms"], START + 7);
        let answer = up.exchange(&client, &operator("resume", None));
        assert_eq!(status_line(&answer), "HTTP/1.1 200 OK");
        up.pass();
        support::ended(&records, 5);
        assert_eq!(
            figures(&health(&up, &client)),
            (8, 0, "quiet".into(), false)
        );
        drop(records);
        up.kill();
        stand_in.serve(&keys);
        let again = Up::start(case.root(), "up", &stand_in);
        let restarted = health(&again, &client);
        assert_eq!(
            figures(&restarted),
            (8, 0, "quiet".into(), false),
            "accepted holds"
        );
        assert_eq!(
            restarted["gate"],
            serde_json::json!({"refused_direct": 0, "refused_verified": 0})
        );
        assert_eq!(again.finish().code(), Some(0));
        case.finish();
    }
}

mod sv_30_kills_behind_a_202 {
    use super::*;

    fn killed_at(point: &str) {
        let case = Case::new(&format!("sv-30-{point}"));
        let (layout, clock) = (case.layout(), StoreClock::at(START));
        let keys = support::keys();
        let mut stand_in = support::StandIn::serving(&keys);
        let client = support::client(&keys, true);
        let mut up = Up::start(case.root(), point, &stand_in);
        let (first, second) = (
            event("mail", "one", "first"),
            event("chat", "one", "second"),
        );
        if point == "appended" {
            let start = last(&layout);
            let (address, posting) = (up.address, Arc::clone(&client));
            let request = post("/v1/intake", &first);
            let poster =
                std::thread::spawn(move || support::ended_by(address, &posting, &request).0);
            up.line("@at appended");
            let read = spool(&layout)
                .read(&support::source(), start, 2)
                .expect("a read");
            let keys: Vec<&str> = read
                .arrivals()
                .iter()
                .map(|arrival| arrival.key().as_str())
                .collect();
            assert_eq!(
                keys,
                ["one"],
                "a second handle reads the delivery ahead of the answer"
            );
            assert_eq!(read.arrivals()[0].payload(), first.as_slice());
            up.kill();
            let answer = poster.join().expect("the poster ends");
            assert!(
                !answer.starts_with(b"HTTP/1.1 202"),
                "no 202 left the killed child"
            );
        } else {
            assert_eq!(up.exchange(&client, &post("/v1/intake", &first)), ACCEPTED);
            up.line(&format!("@at {point}"));
            up.kill();
        }
        stand_in.serve(&keys);
        let mut after = Up::start(case.root(), "late", &stand_in);
        after.idle();
        let late = StoreClock::at(START + tod_core::verbs::LEASE_TERM_MS + 1);
        support::ended(&support::open_records(&layout, &late), 1);
        assert_eq!(
            after.exchange(&client, &post("/v1/intake", &second)),
            ACCEPTED,
            "the repeat"
        );
        after.idle();
        let records = support::open_records(&layout, &late);
        support::ended(&records, 1);
        let event = support::events(&records).remove(0);
        assert_eq!(
            event.payload_hash,
            ContentHash::of(&first),
            "the first body stands"
        );
        drop(records);
        assert_eq!(after.finish().code(), Some(0));
        let _ = clock;
        case.finish();
    }

    #[test]
    fn a_kill_between_the_append_and_the_answer_leaves_the_delivery_and_one_event_after_a_repeat() {
        killed_at("appended");
    }

    #[test]
    fn a_kill_behind_the_claim_of_a_posted_event_ends_with_one_event_handled_and_one_task_done() {
        killed_at("claimed");
    }

    #[test]
    fn a_kill_behind_the_finish_of_a_posted_event_ends_with_one_event_handled_and_one_task_done() {
        killed_at("finished");
    }
}

mod ep_14_no_clear_payload {
    use super::*;

    const MARKER: &str = "marker-5c07e2a1-endpoint-text";

    fn spellings() -> Vec<Vec<u8>> {
        const DIGITS: &[u8; 64] =
            b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        let hex: String = MARKER.bytes().map(|byte| format!("{byte:02x}")).collect();
        let mut spellings = vec![MARKER.as_bytes().to_vec(), hex.clone().into_bytes()];
        spellings.push(hex.to_ascii_uppercase().into_bytes());
        for lead in 0..3 {
            let led = [&[0_u8; 2][..lead], MARKER.as_bytes()].concat();
            let (groups, _) = led.as_chunks::<3>();
            let text: Vec<u8> = groups
                .iter()
                .flat_map(|[a, b, c]| {
                    let word = u32::from_be_bytes([0, *a, *b, *c]);
                    (0..4).map(move |at| DIGITS[(word >> (18 - 6 * at) & 63) as usize])
                })
                .collect();
            spellings.push(text[4 * lead.min(1)..].to_vec());
        }
        spellings
    }

    fn found(bytes: &[u8], needles: &[Vec<u8>]) -> bool {
        needles.iter().any(|needle| {
            bytes
                .windows(needle.len())
                .any(|window| window == needle.as_slice())
        })
    }

    fn texts(root: &Path, data: &Path) -> Vec<std::path::PathBuf> {
        let mut files = Vec::new();
        support::files_under(root, &mut files);
        let stores = ["records", "blobs", SPOOL].map(|name| data.join(name));
        files.retain(|file| !stores.iter().any(|store| file.starts_with(store)));
        files
    }

    #[test]
    fn a_marker_in_a_payload_a_refused_body_and_each_header_stands_in_no_answer_output_or_text_file()
     {
        let case = Case::new("ep-14-marker");
        let layout = case.layout();
        let keys = support::keys();
        let stand_in = support::StandIn::serving(&keys);
        let client = support::client(&keys, true);
        let mut up = Up::start(case.root(), "up", &stand_in);
        let needles = spellings();
        let marked = |principal: &str, note: &str, path: &str, body: &[u8]| {
            let head = format!(
                "POST {path} HTTP/1.1\r\nHost: {MARKER}\r\nx-tod-principal: {principal}\r\nX-Note: {note}\r\nContent-Type: {note}\r\nContent-Length: {}\r\n\r\n",
                body.len()
            );
            [head.as_bytes(), body].concat()
        };
        let accepted = event("mail", MARKER, MARKER);
        let mut answers =
            vec![up.exchange(&client, &marked(MARKER, MARKER, "/v1/intake", &accepted))];
        assert_eq!(answers[0], ACCEPTED, "the marked event is admitted");
        let refused = format!(r#"{{"v":2,"feed":"mail","id":"{MARKER}","body":"{MARKER}"}}"#);
        answers.push(up.exchange(
            &client,
            &marked(PRINCIPAL, MARKER, "/v1/intake", refused.as_bytes()),
        ));
        assert_eq!(answers[1], REFUSED);
        let unread = format!(r#"{{"v":"{MARKER}","feed":"mail","id":"{MARKER}"}}"#);
        let request = marked(PRINCIPAL, MARKER, "/v1/intake", unread.as_bytes());
        answers.push(up.exchange(&client, &request));
        assert_eq!(answers[2], REFUSED, "the reader refuses the marked v");
        let command = format!(r#"{{"v":1,"command":"{MARKER}"}}"#);
        answers.push(up.exchange(
            &client,
            &marked(PRINCIPAL, MARKER, "/v1/operator", command.as_bytes()),
        ));
        assert_eq!(answers[3], REFUSED);
        up.idle();
        answers.push(up.exchange(&client, &get("/v1/health")));
        answers.push(up.exchange(&client, &get("/v1/reports")));
        answers.push(up.exchange(&client, &operator("status", None)));
        for answer in &answers {
            assert!(
                !found(answer, &needles),
                "{:?}",
                String::from_utf8_lossy(answer)
            );
        }
        let records = support::open_records(&layout, &StoreClock::at(START));
        support::ended(&records, 1);
        drop(records);
        let output = Arc::clone(&up.output);
        assert_eq!(up.finish().code(), Some(0));
        let output = output
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        assert!(output.len() > 20, "the child's output: {output:?}");
        assert!(
            !found(&output, &needles),
            "{}",
            String::from_utf8_lossy(&output)
        );
        let held: Vec<_> = texts(case.root(), layout.data())
            .into_iter()
            .filter(|file| {
                found(
                    &std::fs::read(file).expect("a file under the root"),
                    &needles,
                )
            })
            .collect();
        assert_eq!(held, Vec::<std::path::PathBuf>::new());
        let control = layout.tod().join("control.txt");
        std::fs::write(&control, MARKER).expect("the control");
        let held: Vec<_> = texts(case.root(), layout.data())
            .into_iter()
            .filter(|file| {
                found(
                    &std::fs::read(file).expect("a file under the root"),
                    &needles,
                )
            })
            .collect();
        assert_eq!(held, std::slice::from_ref(&control), "the control is found");
        std::fs::remove_file(&control).expect("the control goes");
        case.finish();
    }
}
