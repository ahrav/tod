#[path = "service/support.rs"]
mod support;

use std::net::SocketAddr;
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError, mpsc};
use std::time::Duration;

use tod::serve::Host;
use tod::serve::layout::{Layout, SPOOL};
use tod::serve::run::{self, Stepped, Woke};
use tod::serve::stop::Stop;
use tod_core::verbs::LEASE_TERM_MS;
use tod_kernel::{EndCause, PassKind};

use support::{Case, LINE, Log, START, Seen, StoreClock};

#[test]
fn child() {
    let Some((role, words)) = support::role() else {
        return;
    };
    let dir = std::env::current_dir().expect("the child's working directory");
    let (references, client) = support::given();
    let mut host = Host::system().expect("the host's own values");
    match role.as_str() {
        "busy" => {
            let own = std::mem::replace(&mut host.stopping, support::unstopped());
            let own = Arc::new(Mutex::new(own));
            let read = move || (own.lock().unwrap_or_else(PoisonError::into_inner))();
            host.stopping = Box::new(read.clone());
            host.stops = support::stops(move |stop| {
                if let Stop::Stepped(_) = stop {
                    println!("@stepped");
                    while !read() {
                        std::thread::yield_now();
                    }
                }
            });
        }
        "idle" => {
            let (mut wait, _) = run::waking();
            std::mem::swap(&mut wait, &mut host.wait);
            host.wait = Box::new(move |_| {
                println!("@waiting");
                wait(Duration::MAX)
            });
        }
        other => panic!("an unknown role {other}"),
    }
    let status = tod::serve::entry(words, &dir, host, references, &client);
    std::process::exit(i32::from(status));
}

fn end(root: &Case, clock: &StoreClock, ids: &[&str]) {
    let host = support::host(clock, support::done_at_first_wait(), support::no_stops());
    assert_eq!(support::entry(support::line(), root.root(), host), 0);
    support::delivered(&root.layout(), clock, ids);
}

mod the_stop {
    use super::*;

    fn word(stepped: &Stepped) -> &'static str {
        match stepped {
            Stepped::Passed(pass) => match pass.did {
                PassKind::Claimed => "claimed",
                PassKind::Started => "started",
                PassKind::Relayed(_) => "relayed",
                PassKind::Ended(EndCause::Finished) => "finished",
                _ => "another pass",
            },
            _ => "no pass",
        }
    }

    #[test]
    fn a_stop_set_behind_a_busy_pass_ends_the_loop_at_the_top_of_the_next_pass() {
        let busy = ["claimed", "started", "relayed", "finished"];
        for last in 0..=busy.len() {
            let case = Case::new("deploy-stop-pass");
            let clock = StoreClock::at(START);
            end(&case, &clock, &[]);
            support::append(&case.layout(), &["a", "b"]);
            let (log, stopped) = (Log::default(), Arc::new(AtomicBool::new(last == 0)));
            let (seen, set, steps) = (log.stops(), Arc::clone(&stopped), AtomicUsize::new(0));
            let stops = support::stops(move |stop| {
                seen(stop);
                if let Stop::Stepped(_) = stop
                    && steps.fetch_add(1, Ordering::SeqCst) + 1 == last
                {
                    set.store(true, Ordering::SeqCst);
                }
            });
            let mut host = support::host(&clock, log.wait(|_| Woke::Done), stops);
            host.stopping = Box::new(move || stopped.load(Ordering::SeqCst));
            assert_eq!(support::entry(support::line(), case.root(), host), 0);
            let seen = log.seen();
            let steps = seen.iter().map(|seen| match seen {
                Seen::Stepped(stepped) => word(stepped),
                Seen::Waited(_) => "waited",
            });
            assert_eq!(steps.collect::<Vec<_>>(), busy[..last], "{seen:?}");
            assert_eq!(support::status(&case.layout()), support::healthy());
            clock.advance(LEASE_TERM_MS + 1);
            end(&case, &clock, &["a", "b"]);
            case.finish();
        }
    }
}

mod the_stop_signal {
    use super::*;

    const ACCEPTED: &str = "HTTP/1.1 202 Accepted";
    const SIGINT: i32 = 2;

    fn log(layout: &Layout) -> u64 {
        let name = format!("{}-wal", tod_intake_spool::FILE_NAME);
        let log = std::fs::metadata(layout.data().join(SPOOL).join(name));
        log.expect("the spool's log").len()
    }

    fn posted(id: &str) -> Vec<u8> {
        let arrival = support::arrival(id);
        let (payload, principal) = (arrival.payload(), "case-front-caller");
        let head = format!(
            "POST /v1/intake HTTP/1.1\r\nHost: localhost\r\nx-tod-principal: {principal}\r\nContent-Length: {}\r\n\r\n",
            payload.len()
        );
        [head.as_bytes(), payload].concat()
    }

    fn started(case: &Case, keys: &support::Keys, role: &str) -> (support::Child, SocketAddr) {
        let stand_in = support::StandIn::serving(keys);
        let mut command = support::rerun("child", role, case.root(), &LINE);
        support::give(&mut command, &stand_in, &support::references());
        command.stdout(Stdio::piped()).stderr(Stdio::piped());
        let mut child = support::Child::start(command, role);
        let address = loop {
            let line = child.line(support::OUT, "");
            if let Some(address) = support::started(&line) {
                break address;
            }
        };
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
            let (mut child, address) = started(&case, &keys, "busy");
            child.line(support::OUT, "@stepped");
            assert_eq!(support::status(&layout), support::healthy());
            let client = support::client(&keys, true);
            for id in ["a", "b", "c"] {
                let answer = support::exchange(address, &client, &posted(id));
                assert_eq!(support::parts(&answer).0, ACCEPTED, "{id}");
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
            end(&case, &clock, &["a", "b", "c"]);
            case.finish();
        }
    }

    #[test]
    fn a_stop_signal_inside_the_idle_wait_ends_a_wait_with_no_period_and_then_the_host_at_0() {
        for signal in [support::SIGTERM, SIGINT] {
            let case = Case::new("deploy-stop-idle");
            let (keys, layout) = (support::keys(), case.layout());
            let (mut child, _) = started(&case, &keys, "idle");
            child.line(support::OUT, "@waiting");
            assert!(child.signal(signal), "the signal is sent");
            let ran = child.ended();
            assert_eq!(ran.status.code(), Some(0), "signal {signal}: {ran:?}");
            assert_eq!(lines(&ran, "@waiting"), 1, "the loop ends behind one wait");
            assert_eq!(log(&layout), 0, "signal {signal}: the last close");
            case.finish();
        }
    }

    #[test]
    fn each_wake_ends_one_wait_and_a_period_ends_the_next() {
        let (mut wait, wake) = run::waking();
        let (answer, answers) = mpsc::channel();
        let waiting = std::thread::spawn(move || {
            for period in [Duration::MAX, Duration::MAX, Duration::ZERO] {
                let woke = wait(period);
                answer.send(woke).expect("the case reads each answer");
            }
        });
        for woken in [true, true, false] {
            if woken {
                wake();
            }
            assert_eq!(answers.recv_timeout(support::DEADLINE), Ok(Woke::Again));
        }
        waiting.join().expect("each wait ends");
    }
}
