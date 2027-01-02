#![cfg(target_os = "linux")]

#[path = "service/support.rs"]
mod support;

use std::ffi::OsString;
use std::net::SocketAddr;
use std::os::unix::ffi::OsStringExt;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};
use std::time::Duration;

use tod::serve::Host;
use tod::serve::layout::{Layout, SPOOL};
use tod::serve::run::{self, Stepped, Woke};
use tod::serve::stop::Stop;
use tod_core::ports::record_store::RecordKind;
use tod_core::records::TaskState;
use tod_core::verbs::LEASE_TERM_MS;
use tod_kernel::{EndCause, PassKind};

use support::{Case, LINE, Log, START, Seen, StoreClock};

#[test]
fn child() {
    let Some((role, words)) = support::role() else {
        return;
    };
    let dir = std::env::current_dir().expect("the child's working directory");
    if role == "second" {
        let mut host = Host::system().expect("the first host's own values");
        assert_eq!(host.read_deadline, tod::serve::READ_DEADLINE);
        let woke = (host.wait)(Duration::ZERO);
        assert_eq!(woke, Woke::Again, "a period with no wake ends the wait");
        let before = core();
        let status = tod::serve::start(words, &dir, [None, None, None], Default::default());
        println!("@core {before} then {}", core());
        std::process::exit(i32::from(status));
    }
    if role == "descriptors" {
        the_stop_signal::descriptors();
        std::process::exit(0);
    }
    let host = match role.as_str() {
        "busy" => the_stop_signal::busy(),
        "idle" => the_stop_signal::idle(),
        "held" => the_stop_signal::held(),
        "unwritten" => the_stop_signal::unwritten(),
        "late" => the_stop_signal::late(),
        "conflict" => every_start_calls_the_connections_writer::conflicting(&dir),
        other => panic!("an unknown role {other}"),
    };
    let (references, client) = support::given();
    let status = tod::serve::entry(words, &dir, host, references, &client, Default::default());
    std::process::exit(i32::from(status));
}

unsafe extern "C" {
    fn prctl(option: i32, ...) -> i32;
}

fn limits() -> [String; 2] {
    let limits = std::fs::read_to_string("/proc/self/limits").expect("the process's limits");
    let core = limits.lines().find(|line| line.starts_with("Max core"));
    let mut core = core.expect("the core limit").split_whitespace().skip(4);
    [(); 2].map(|()| core.next().expect("a limit").to_owned())
}

fn core() -> String {
    const PR_GET_DUMPABLE: i32 = 3;
    // SAFETY: With `PR_GET_DUMPABLE`, `prctl` takes no further argument.
    let dumpable = unsafe { prctl(PR_GET_DUMPABLE) };
    let [soft, hard] = limits();
    format!("soft {soft} hard {hard} dumpable {dumpable}")
}

fn start_until_idle(case: &Case, clock: &StoreClock, delivered: &[&str]) {
    let host = support::host(clock, support::done_at_first_wait(), support::no_stops());
    assert_eq!(support::entry(support::line(), case.root(), host), 0);
    support::delivered(&case.layout(), clock, delivered);
}

mod the_stop {
    use super::*;
    use tod::serve::run::{Faults, Stepper};
    use tod::serve::wire::{self, Wired};

    fn word(seen: &Seen) -> &'static str {
        let Seen::Stepped(Stepped::Passed(pass)) = seen else {
            return "no pass";
        };
        match pass.did {
            PassKind::Claimed => "claimed",
            PassKind::Started => "started",
            PassKind::Relayed(_) => "relayed",
            PassKind::Ended(EndCause::Finished) => "finished",
            _ => "another pass",
        }
    }

    #[test]
    fn a_stop_set_behind_a_busy_pass_ends_the_loop_at_the_top_of_the_next_pass() {
        let busy = ["claimed", "started", "relayed", "finished"];
        for last in 1..=busy.len() {
            let case = Case::new("deploy-stop-pass");
            let clock = StoreClock::at(START);
            start_until_idle(&case, &clock, &[]);
            support::append(&case.layout(), &["a", "b"]);
            let log = Log::default();
            let mut host = support::host(&clock, log.wait(|_| Woke::Done), log.stops());
            let steps = log.clone();
            host.stop_asked = Arc::new(move || steps.steps().len() >= last);
            assert_eq!(support::entry(support::line(), case.root(), host), 0);
            let seen: Vec<_> = log.seen().iter().map(word).collect();
            assert_eq!(seen, busy[..last], "every step and wait of the loop");
            assert_eq!(support::status(&case.layout()), support::healthy());
            let records = support::open_records(&case.layout(), &clock);
            let tasks = support::tasks(&records);
            let waiting = tasks.iter().filter(|task| task.lease_holder.is_none());
            let waiting = waiting.filter(|task| task.state == TaskState::Pending);
            assert_eq!(waiting.count(), 1, "one arrival is unclaimed: {tasks:?}");
            drop(records);
            clock.advance(LEASE_TERM_MS + 1);
            start_until_idle(&case, &clock, &["a", "b"]);
            case.finish();
        }
    }

    #[test]
    fn a_stop_that_stands_ahead_of_the_first_pass_ends_the_loop_with_no_pass() {
        let case = Case::new("deploy-stop-first");
        let clock = StoreClock::at(START);
        let Wired {
            lock,
            layout,
            mut health,
            opened,
            fixed,
            clock: host_clock,
            entropy,
            producer,
            ..
        } = support::wired(&case, &clock);
        support::append(&layout, &["a"]);
        let ports = wire::service_ports(&opened, &fixed, host_clock, entropy);
        let faults = Faults::of(&opened, &producer);
        let stepper = Stepper::new(ports, fixed.runner.clone()).expect("a worker");
        let board = support::board(&stepper, &health, &opened.spool);
        let (log, asked) = (Log::default(), Arc::new(|| true) as run::StopAsked);
        let (wait, stops) = (log.wait(|_| Woke::Done), log.stops());
        let status = run::run(stepper, &faults, wait, &asked, &stops, &mut health, &board);
        assert_eq!((status, log.seen().len()), (0, 0), "{:?}", log.seen());
        assert_eq!(support::events(&*opened.records), [], "no step ran");
        drop((board, faults, producer, opened, health, lock));
        case.finish();
    }
}

mod the_stop_signal {
    use super::*;

    use std::collections::BTreeMap;
    use std::path::PathBuf;
    use tod::operator::Process;
    use tod_reference_reader::Fault;

    const ACCEPTED: &str = "HTTP/1.1 202 Accepted";
    const UNAVAILABLE: &str = "HTTP/1.1 503 Service Unavailable";
    const LISTENING: &str = "@listening ";
    const SIGINT: i32 = 2;

    fn system() -> Host {
        tod_host_os::dumps::forbid().expect("the service's own policy");
        let mut host = Host::system().expect("the host's own values");
        host.read_deadline = support::DEADLINE;
        host
    }

    pub fn busy() -> Host {
        let mut host = system();
        let asked = Arc::clone(&host.stop_asked);
        host.stops = support::stops(move |stop| {
            if let Stop::Stepped(_) = stop {
                println!("@stepped");
                while !asked() {
                    std::thread::yield_now();
                }
            }
        });
        host
    }

    pub fn held() -> Host {
        let mut host = busy();
        let (asked, read) = (Arc::clone(&host.stop_asked), AtomicBool::new(false));
        host.stop_asked = Arc::new(move || {
            let stop = asked();
            if stop && !read.swap(true, Ordering::SeqCst) {
                println!("@stopping");
            }
            stop
        });
        host
    }

    pub fn unwritten() -> Host {
        support::fill(std::io::stdout());
        let mut host = system();
        let asked = Arc::clone(&host.stop_asked);
        host.stops = support::stops(move |stop| match stop {
            Stop::Written(status) => eprintln!("@written {}", status.word()),
            Stop::Stepped(_) => {
                for address in support::listeners() {
                    eprintln!("{LISTENING}{address}");
                }
                while !asked() {
                    std::thread::yield_now();
                }
            }
            _ => {}
        });
        host
    }

    pub fn late() -> Host {
        let mut host = system();
        host.read_deadline = Duration::ZERO;
        host
    }

    pub fn idle() -> Host {
        let mut host = system();
        let mut wait = std::mem::replace(&mut host.wait, support::done_at_first_wait());
        host.wait = Box::new(move |_| {
            println!("@waiting");
            wait(Duration::MAX)
        });
        host
    }

    fn log(layout: &Layout) -> u64 {
        let name = format!("{}-wal", tod_intake_spool::FILE_NAME);
        let log = std::fs::metadata(layout.data().join(SPOOL).join(name));
        log.expect("the spool's log").len()
    }

    fn request(id: &str) -> Vec<u8> {
        support::post("/v1/intake", support::arrival(id).payload())
    }

    fn post(address: SocketAddr, client: &Arc<rustls::ClientConfig>, id: &str) {
        let answer = support::exchange(address, client, &request(id));
        assert_eq!(support::parts(&answer).0, ACCEPTED, "{id}");
    }

    fn started(case: &Case, keys: &support::Keys, role: &str) -> (support::Child, SocketAddr) {
        let stand_in = support::StandIn::serving(keys);
        let mut command = support::rerun("child", role, case.root(), &LINE);
        support::give(&mut command, &stand_in, &support::references());
        command.stdout(Stdio::piped()).stderr(Stdio::piped());
        let mut child = support::Child::start(command, role);
        let address = child.address();
        let address = address.unwrap_or_else(|stopped| panic!("{}", stopped.why));
        (child.keeping(stand_in), address)
    }

    fn lines(ran: &support::Ran, mark: &str) -> usize {
        let out = String::from_utf8_lossy(&ran.stdout);
        out.lines().filter(|line| *line == mark).count()
    }

    #[test]
    fn a_stop_signal_behind_a_pass_ends_the_host_at_0_with_an_empty_log_and_keeps_each_accepted_arrival()
     {
        for signal in [support::SIGTERM, SIGINT] {
            let case = Case::new("deploy-stop-busy");
            let (keys, layout) = (support::keys(), case.layout());
            let client = support::client(&keys, true);
            let (mut child, address) = started(&case, &keys, "busy");
            child.line(support::OUT, "@stepped");
            assert_eq!(support::status(&layout), support::healthy());
            let beside = tod::serve::health::beside(layout.data()).expect("the health file");
            assert_eq!(
                (beside.pid, beside.process),
                (Some(child.id()), Process::Live),
                "another process reads a process that is not dumpable"
            );
            for id in ["a", "b", "c"] {
                post(address, &client, id);
            }
            assert!(log(&layout) > 0, "the arrivals stand in the log");
            assert!(child.signal(signal), "the signal is sent");
            let ran = child.ended();
            assert_eq!(ran.status.code(), Some(0), "signal {signal}: {ran:?}");
            assert_eq!(lines(&ran, "@stepped"), 1, "no pass behind the stop");
            assert_eq!(log(&layout), 0, "signal {signal}: the last close");
            let clock = StoreClock::at(tod_store_sqlite::system_clock().as_millis());
            let records = support::open_records(&layout, &clock);
            assert_eq!(support::events(&records), [], "each arrival is pending");
            drop(records);
            start_until_idle(&case, &clock, &["a", "b", "c"]);
            case.finish();
        }
    }

    #[test]
    fn an_arrival_and_then_a_stop_signal_each_end_an_idle_wait_with_no_period() {
        for signal in [support::SIGTERM, SIGINT] {
            let case = Case::new("deploy-stop-idle");
            let (keys, layout) = (support::keys(), case.layout());
            let (mut child, address) = started(&case, &keys, "idle");
            child.line(support::OUT, "@waiting");
            post(address, &support::client(&keys, true), "a");
            child.line(support::OUT, "@waiting");
            assert!(child.signal(signal), "the signal is sent");
            let ran = child.ended();
            assert_eq!(ran.status.code(), Some(0), "signal {signal}: {ran:?}");
            assert_eq!(lines(&ran, "@waiting"), 2, "no wait behind the stop");
            assert_eq!(log(&layout), 0, "signal {signal}: the last close");
            let clock = StoreClock::at(tod_store_sqlite::system_clock().as_millis());
            support::delivered(&layout, &clock, &["a"]);
            case.finish();
        }
    }

    #[test]
    fn a_request_in_service_at_a_stop_signal_settles_before_the_final_store_health_check() {
        use std::io::Write;

        for (signal, fault) in [(support::SIGTERM, false), (SIGINT, false), (SIGINT, true)] {
            let case = Case::new("deploy-stop-held");
            let (keys, layout) = (support::keys(), case.layout());
            let (mut child, address) = started(&case, &keys, "held");
            child.line(support::OUT, "@stepped");
            let mut talk = support::shaken(address, &support::client(&keys, true));
            let request = request("a");
            let (last, held) = request.split_last().expect("a request");
            let sent = talk.write_all(held).and_then(|()| talk.flush());
            sent.expect("the request but its last byte");
            assert!(child.signal(signal), "the signal is sent");
            child.line(support::OUT, "@stopping");
            if fault {
                drop(support::orphan(&layout));
            }
            let sent = talk.write_all(&[*last]).and_then(|()| talk.flush());
            sent.expect("the last byte behind the loop's last read of the stop");
            let answer = support::parts(&support::answered(talk)).0;
            let ran = child.ended();
            if fault {
                assert_eq!(answer, UNAVAILABLE);
                assert_eq!(ran.status.code(), Some(1), "{ran:?}");
                assert_eq!(support::status(&layout), support::unhealthy("stores"));
                assert!(
                    String::from_utf8_lossy(&ran.stderr).contains("the producer's handle is dead")
                );
                case.finish();
                continue;
            }
            assert_eq!(answer, ACCEPTED, "signal {signal}");
            assert_eq!(ran.status.code(), Some(0), "signal {signal}: {ran:?}");
            assert_eq!(lines(&ran, "@stepped"), 1, "no pass behind the stop");
            assert_eq!(log(&layout), 0, "signal {signal}: the last close");
            let clock = StoreClock::at(tod_store_sqlite::system_clock().as_millis());
            start_until_idle(&case, &clock, &["a"]);
            case.finish();
        }
    }

    #[test]
    fn a_refused_start_line_at_a_stop_leaves_the_join_and_the_store_check_in_their_place() {
        use std::io::Write;

        let case = Case::new("deploy-stop-unwritten");
        let (keys, layout) = (support::keys(), case.layout());
        let stand_in = support::StandIn::serving(&keys);
        let (reader, writer) = std::io::pipe().expect("a pipe");
        let mut command = support::rerun("child", "unwritten", case.root(), &LINE);
        support::give(&mut command, &stand_in, &support::references());
        command.stdout(writer).stderr(Stdio::piped());
        let mut child = support::Child::start(command, "unwritten");
        let address = child.line(support::ERR, LISTENING);
        let address = address[LISTENING.len()..].parse().expect("an address");
        let mut talk = support::shaken(address, &support::client(&keys, true));
        let request = request("a");
        let (last, held) = request.split_last().expect("a request");
        let sent = talk.write_all(held).and_then(|()| talk.flush());
        sent.expect("the request but its last byte");
        assert!(child.signal(SIGINT), "the signal is sent");
        let unwritten = child.line(support::ERR, "tod serve: ");
        assert_eq!(
            unwritten,
            "tod serve: root: standard output: the start line was not written inside 100 ms"
        );
        drop(support::orphan(&layout));
        let sent = talk.write_all(&[*last]).and_then(|()| talk.flush());
        sent.expect("the last byte behind the refusal of the start line");
        let answer = support::parts(&support::answered(talk)).0;
        let ran = child.ended();
        assert_eq!(answer, UNAVAILABLE);
        assert_eq!(ran.status.code(), Some(1), "{ran:?}");
        assert_eq!(support::status(&layout), support::unhealthy("stores"));
        let err = String::from_utf8_lossy(&ran.stderr);
        let behind = err.split_once(&format!("{unwritten}\n"));
        let spool = layout.data().join(SPOOL);
        let named = format!(
            "@written unhealthy\ntod serve: stores: {}: the producer's handle is dead\n",
            spool.display()
        );
        assert_eq!(behind.map(|(_, behind)| behind), Some(&*named), "{err}");
        drop(reader);
        case.finish();
    }

    #[test]
    fn the_host_s_own_read_wait_ends_a_read_that_stands_at_its_deadline() {
        let case = Case::new("deploy-read-late");
        let mut stand_in = support::StandIn::new();
        stand_in.hold(support::KEY);
        let mut command = support::rerun("child", "late", case.root(), &LINE);
        support::give(&mut command, &stand_in, &support::references());
        let ran = support::ran_with(command, "late", "");
        assert_eq!(ran.status.code(), Some(1), "{ran:?}");
        let line = format!(
            "tod serve: listener: the key reference: {}\n",
            Fault::Late.word()
        );
        assert_eq!(String::from_utf8_lossy(&ran.stderr), line);
        let status = support::status(&case.layout());
        assert_eq!(status, support::unhealthy("listener"));
        case.finish();
    }

    type Held = BTreeMap<PathBuf, (PathBuf, u32)>;

    fn table() -> Held {
        let table = std::fs::read_dir("/proc/self/fd").expect("the descriptor table");
        let paths = table.map(|entry| entry.expect("an entry").path());
        let held = paths.map(|path| {
            let target = std::fs::read_link(&path).expect("the descriptor's target");
            let info = path.to_string_lossy().replace("/fd/", "/fdinfo/");
            let info = std::fs::read_to_string(info).expect("the descriptor's flags");
            let flags = info.lines().find_map(|line| line.strip_prefix("flags:"));
            let flags = flags.and_then(|flags| u32::from_str_radix(flags.trim(), 8).ok());
            (path, (target, flags.expect("the flags")))
        });
        let mut held: Held = held.collect();
        let (all, own) = (held.len(), format!("/proc/{}/fd", std::process::id()));
        held.retain(|path, (target, _)| {
            target.as_path() != Path::new(&own) || std::fs::symlink_metadata(path).is_ok()
        });
        assert_eq!(all - held.len(), 1, "the enumeration's own is closed");
        held
    }

    pub fn descriptors() {
        const CLOSES_ON_EXEC: u32 = 0o2_000_000;
        let before = table();
        let _host = Host::system().expect("the host's own values");
        let mut made = table();
        made.retain(|path, held| before.get(path) != Some(held));
        let made: Vec<(PathBuf, u32)> = made.into_values().collect();
        let [(pipe, one), (same, other)] = &made[..] else {
            panic!("two descriptors: {made:?}");
        };
        assert!(pipe.to_string_lossy().starts_with("pipe:"), "{made:?}");
        assert_eq!(pipe, same, "the two ends of one pipe");
        assert_eq!((one ^ other) & 3, 1, "a read end and a write end: {made:?}");
        assert_ne!(one & other & CLOSES_ON_EXEC, 0, "both close on exec");
        println!("@descriptors");
    }

    #[test]
    fn the_host_s_own_values_open_the_two_ends_of_one_pipe_and_no_other_descriptor() {
        let case = Case::new("deploy-descriptors");
        let command = support::rerun("child", "descriptors", case.root(), &LINE);
        let ran = support::ran_with(command, "descriptors", "");
        assert_eq!(ran.status.code(), Some(0), "{ran:?}");
        let out = String::from_utf8_lossy(&ran.stdout);
        assert!(out.contains("@descriptors"), "the child ran: {out}");
        case.finish();
    }

    #[test]
    fn a_wake_ahead_of_a_wait_and_a_later_wake_each_end_a_wait_and_so_does_a_period() {
        let (mut wait, wake) = run::waking();
        let (answer, answers) = mpsc::channel();
        wake();
        let waiting = std::thread::spawn(move || {
            for period in [Duration::MAX, Duration::MAX, Duration::ZERO] {
                let woke = wait(period);
                answer.send(woke).expect("the case reads each answer");
            }
        });
        let next = || answers.recv();
        assert_eq!(next(), Ok(Woke::Again), "the wake ahead of the first wait");
        wake();
        assert_eq!(next(), Ok(Woke::Again), "the second wake");
        assert_eq!(next(), Ok(Woke::Again), "the period of the third wait");
        waiting.join().expect("each wait ends");
    }

    #[test]
    fn stop_signals_that_cannot_be_set_up_end_a_start_at_status_1_and_a_wrong_line_at_2() {
        let found = std::io::Error::from(std::io::ErrorKind::AlreadyExists);
        let refused = format!("tod serve: root: the stop signals: {found}\n");
        let usage = format!("{}\n", tod::serve::args::USAGE);
        let [soft, hard] = limits();
        assert!(
            !matches!(hard.as_str(), "0" | "1"),
            "the case needs a hard core limit above 1 byte: {hard}"
        );
        let held = format!("soft {soft} hard {hard} dumpable 1");
        let forbidden = format!("{held} then soft 1 hard 1 dumpable 0");
        let kept = format!("{held} then {held}");
        for (words, status, line, policy) in [
            (&LINE[..], 1, refused, forbidden),
            (&LINE[2..], 2, usage, kept),
        ] {
            let case = Case::new("deploy-stop-second");
            let command = support::rerun("child", "second", case.root(), words);
            let ran = support::ran_with(command, "second", "");
            assert_eq!(ran.status.code(), Some(status), "{ran:?}");
            assert_eq!(String::from_utf8_lossy(&ran.stderr), line);
            let out = String::from_utf8_lossy(&ran.stdout);
            let seen = out.lines().find_map(|line| line.split_once("@core "));
            assert_eq!(seen.map(|(_, seen)| seen), Some(policy.as_str()), "{out}");
            assert_eq!(support::listing(case.root()), [], "no path is touched");
            case.finish();
        }
    }
}

mod every_start_calls_the_connections_writer {
    use super::*;
    use std::collections::BTreeSet;

    use tod::connections::{INTAKE, TRACKER};
    use tod_core::ports::blob_store::BlobStore;
    use tod_core::ports::clock::InMemoryClock;
    use tod_core::ports::entropy::InMemoryEntropy;
    use tod_core::ports::record_store::{Expect, Record, RecordStore, Transaction, Versioned};
    use tod_core::records::{
        CompartmentId, Connection, ConnectionId, ConnectionState, ConnectorName, ConnectorVersion,
        ContentHash, ScopeId, Timestamp,
    };

    const ROWS: [(&str, &str, &str); 2] = [
        ("intake", "intake-spool", INTAKE.manifest),
        ("tracker", "tracker", TRACKER.manifest),
    ];

    fn built(case: &Case) -> Layout {
        let ids = InMemoryClock::new(Timestamp::from_millis(START));
        let opened = tod::serve::setup::set_up(
            &case.layout(),
            &StoreClock::at(START).host(),
            &BTreeSet::new(),
            (&ids, &InMemoryEntropy::new(223)),
            &support::no_stops(),
            support::fns(),
        );
        let records = opened.expect("the set-up builds").records;
        assert_eq!(stored(&*records), [], "the set-up stores no connection");
        case.layout()
    }

    fn stored(records: &dyn RecordStore) -> Vec<Versioned> {
        records.scan(RecordKind::Connection).expect("a scan")
    }

    fn connection(
        scope: ScopeId,
        (id, connector, manifest): (&str, &str, &str),
        at: u64,
    ) -> Connection {
        let mut connection = Connection::new(
            ConnectionId::new(id).expect("an id"),
            ConnectorName::new(connector).expect("a connector"),
            ConnectorVersion::new("1").expect("a version"),
            ContentHash::of(manifest.as_bytes()),
            scope,
            CompartmentId::of(scope),
            Timestamp::from_millis(at),
        );
        connection.state = ConnectionState::Admitted;
        connection
    }

    #[test]
    fn a_start_over_a_root_with_no_connection_stores_both_and_a_second_start_changes_neither() {
        let case = Case::new("deploy-connections");
        let layout = built(&case);
        let clock = StoreClock::at(START + 7);
        start_until_idle(&case, &clock, &[]);
        let opened = tod::stores::open_on(layout.data(), clock.host()).expect("the stores open");
        let scope = support::registered(&opened.records);
        let first = stored(&opened.records);
        let expected = ROWS.map(|row| Record::Connection(connection(scope, row, START + 7)));
        let records: Vec<Record> = first.iter().map(|row| row.record().clone()).collect();
        assert_eq!(records, expected);
        for (_, _, manifest) in ROWS {
            let hash = ContentHash::of(manifest.as_bytes());
            let read = opened.blobs.get(CompartmentId::of(scope), &hash);
            let read = read.expect("a read").expect("the manifest");
            assert_eq!(read, manifest.as_bytes());
        }
        drop(opened);
        clock.advance(1_000);
        start_until_idle(&case, &clock, &[]);
        let records = support::open_records(&layout, &clock);
        assert_eq!(
            stored(&records),
            first,
            "each version and each field stands"
        );
        drop(records);
        case.finish();
    }

    fn payloads(layout: &Layout) -> i64 {
        let mut files = Vec::new();
        support::files_under(&layout.data().join("blobs"), &mut files);
        let file = files.into_iter().find(|file| {
            let name = file.file_name().expect("a name");
            tod_blob_fs::is_compartment_file(name)
        });
        let connection = rusqlite::Connection::open(file.expect("the compartment"));
        let connection = connection.expect("a connection of the case");
        let count = connection.query_row("SELECT count(*) FROM blob", [], |row| row.get(0));
        count.expect("the payloads count")
    }

    fn planted(scope: ScopeId) -> Record {
        Record::Connection(connection(scope, ROWS[0], START))
    }

    pub fn conflicting(dir: &Path) -> Host {
        let layout = Layout::new(dir).expect("the case root resolves");
        let clock = StoreClock::at(START);
        let stops = support::stops(|stop| {
            if let Stop::Written(status) = stop {
                println!("@written {status:?}");
            }
        });
        let mut host = support::host(&clock, support::done_at_first_wait(), stops);
        let (read, done) = (clock.host(), AtomicBool::new(false));
        host.store_clock = Arc::new(move || {
            if usize::try_from(payloads(&layout)) == Ok(1 + ROWS.len())
                && !done.swap(true, Ordering::SeqCst)
            {
                let records = support::open_records(&layout, &clock);
                let planted = planted(support::registered(&records));
                let commit = records.commit(Transaction::new().put(planted, Expect::Absent));
                commit.expect("the planted connection");
                println!("@planted");
            }
            read()
        });
        host
    }

    #[test]
    fn a_refused_commit_of_the_writer_ends_the_start_unhealthy_with_connections_at_status_1() {
        let case = Case::new("deploy-connections-refused");
        let layout = built(&case);
        let stand_in = support::StandIn::serving(&support::keys());
        let mut command = support::rerun("child", "conflict", case.root(), &LINE);
        support::give(&mut command, &stand_in, &support::references());
        let ran = support::ran_with(command, "conflict", "");
        assert_eq!(ran.status.code(), Some(1), "{ran:?}");
        let out = String::from_utf8_lossy(&ran.stdout);
        let marks = out.lines().filter_map(|line| line.split_once('@'));
        let marks: Vec<&str> = marks.map(|(_, mark)| mark).collect();
        let marked = [
            "written Starting",
            "planted",
            "written Unhealthy(Connections)",
        ];
        assert_eq!(
            marks, marked,
            "the hook once between the two versions of the health file"
        );
        assert!(!out.contains(tod::serve::STARTED), "no start line: {out}");
        let clock = StoreClock::at(START + 7);
        let records = support::open_records(&layout, &clock);
        let planted = planted(support::registered(&records));
        let key = planted.key();
        drop(records);
        let found = "the record store's commit of the connections returned an error";
        let line = format!(
            "tod serve: connections: {}: {found}: conflict on {key:?}\n",
            layout.data().display()
        );
        assert_eq!(String::from_utf8_lossy(&ran.stderr), line);
        assert_eq!(support::status(&layout), support::unhealthy("connections"));
        assert_eq!(stand_in.order(), [""; 0], "no reference is read");
        start_until_idle(&case, &clock, &[]);
        let records = support::open_records(&layout, &clock);
        let tracker = connection(support::registered(&records), ROWS[1], START + 7);
        assert_eq!(
            support::rows(&records, RecordKind::Connection),
            [planted, Record::Connection(tracker)],
            "the hook's record is the listed one, and the next start stores the other alone"
        );
        drop(records);
        case.finish();
    }
}

mod the_built_binary {
    use super::*;
    use tod_reference_reader::Fault;

    const DEPLOYED: [&str; 13] = [
        "serve",
        "--mode",
        "shadow",
        "--bind",
        "127.0.0.1",
        "--port",
        "8443",
        "--destination",
        "private",
        "--region",
        "test-1",
        "--secret",
        "name",
    ];
    const NAMES: [&str; 3] = ["TOD_TLS_KEY", "TOD_TLS_CERT", "TOD_FRONT_CERT"];

    fn ran(case: &Case, words: &[&str], given: &[(&str, &[u8])]) -> (Option<i32>, String, String) {
        let mut command = Command::new(env!("CARGO_BIN_EXE_tod"));
        command.args(words).current_dir(case.root());
        support::name(&mut command, &Default::default());
        for name in NAMES {
            command.env_remove(name);
        }
        for (name, value) in given {
            command.env(name, OsString::from_vec(value.to_vec()));
        }
        let ran = support::ran_with(command, "tod", "");
        let text = |bytes| String::from_utf8(bytes).expect("UTF-8");
        (ran.status.code(), text(ran.stdout), text(ran.stderr))
    }

    #[test]
    fn the_deployment_s_line_with_no_usable_reference_ends_unhealthy_with_listener_at_status_1() {
        let refused = format!("the key reference: {}", Fault::Reference.word());
        let [key, chain, anchor] = NAMES.map(|name| (name, &b"-"[..]));
        let unread = (NAMES[0], &b"\xff"[..]);
        let rows = [
            (vec![], "the key reference: absent"),
            (vec![chain, anchor], "the key reference: absent"),
            (vec![key], "the chain reference: absent"),
            (vec![key, chain], refused.as_str()),
            (vec![unread, chain], refused.as_str()),
        ];
        for (given, found) in rows {
            let case = Case::new("deploy-binary");
            let line = format!("tod serve: listener: {found}\n");
            assert_eq!(
                ran(&case, &DEPLOYED, &given),
                (Some(1), String::new(), line)
            );
            let layout = case.layout();
            assert_eq!(support::status(&layout), support::unhealthy("listener"));
            assert_eq!(support::health(&layout)["region"], "test-1");
            let clock = StoreClock::at(tod_store_sqlite::system_clock().as_millis());
            let records = support::open_records(&layout, &clock);
            let stored = support::rows(&records, RecordKind::Connection);
            assert_eq!(stored.len(), 2, "the start called the connections writer");
            drop(records);
            case.finish();
        }
    }

    #[test]
    fn every_other_line_of_serve_reads_status_2_and_its_usage_line_and_creates_no_path() {
        let live = DEPLOYED.map(|word| if word == "shadow" { "live" } else { word });
        let any = DEPLOYED.map(|word| if word == "127.0.0.1" { "0.0.0.0" } else { word });
        let twice = [&["serve"], &DEPLOYED[..]].concat();
        let more = [&DEPLOYED[..], &["--verbose", "1"]].concat();
        for words in [&["serve"][..], &DEPLOYED[..12], &live, &any, &twice, &more] {
            let case = Case::new("deploy-usage");
            let usage = format!("{}\n", tod::serve::args::USAGE);
            assert_eq!(
                ran(&case, words, &[]),
                (Some(2), String::new(), usage),
                "{words:?}"
            );
            assert_eq!(support::listing(case.root()), [], "{words:?}");
            case.finish();
        }
    }
}
