use std::os::unix::net::UnixListener;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use job_wire::backend::{Ask, Backend, Reply};
use job_wire::far::{Pace, ask_bytes, ask_of, line, reply_bytes, reply_of, serve, serve_paced};
use job_wire::{BOUND, WireCompute, WireSandbox};
use tod_core::ports::compute::Compute;
use tod_core::ports::sandbox::{COMMAND_V1, Sandbox, Submitted};
use tod_core::records::{CorrelationId, TaskId, Timestamp};

const START: u64 = 1_800_000_000_250;
static MADE: AtomicU64 = AtomicU64::new(0);

fn socket() -> PathBuf {
    let serial = MADE.fetch_add(1, Ordering::SeqCst);
    let name = format!("far-{}-{serial}.sock", std::process::id());
    PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(name)
}

fn served() -> (Backend, PathBuf) {
    let backend = Backend::start();
    backend.set_clock(START);
    let path = socket();
    let listener = UnixListener::bind(&path).expect("the socket binds");
    serve(&backend, listener, BOUND);
    (backend, path)
}

fn pair(path: &Path) -> (WireCompute, WireSandbox) {
    let line = line(path).expect("the socket connects");
    (
        WireCompute::new(line.clone(), BOUND),
        WireSandbox::new(line, BOUND),
    )
}

fn task(low: u8) -> TaskId {
    let text = format!("{:032x}", u128::from(low) + 1);
    text.parse().expect("32 hexadecimal digits make an id")
}

fn job(low: u8) -> CorrelationId {
    let text = format!("{:032x}", 0x100 + u128::from(low));
    text.parse().expect("32 hexadecimal digits make an id")
}

#[test]
fn each_request_and_each_reply_reads_back_as_written() {
    let id = [7_u8; 16];
    let asks = [
        Ask::Start {
            owner: id,
            until: u64::MAX,
        },
        Ask::List { owner: None },
        Ask::List { owner: Some(id) },
        Ask::Stop { handle: 3 },
        Ask::Run {
            handle: 3,
            id,
            body: vec![1, 2, 3],
        },
        Ask::Run {
            handle: 0,
            id,
            body: Vec::new(),
        },
        Ask::Has { id },
        Ask::Output {
            id,
            from: 1 << 40,
            max: u32::MAX,
        },
        Ask::Job { id },
        Ask::Instance { handle: u64::MAX },
        Ask::Clock,
    ];
    for ask in asks {
        assert_eq!(ask_of(&ask_bytes(&ask)), Some(ask));
    }
    let replies = [
        Reply::Started(9),
        Reply::Full,
        Reply::Listed(Vec::new()),
        Reply::Listed(vec![(1, 2), (u64::MAX, 0)]),
        Reply::Stopped,
        Reply::Accepted,
        Reply::Known,
        Reply::NoInstance,
        Reply::Has(true),
        Reply::Has(false),
        Reply::Bytes(vec![0, 255]),
        Reply::Bytes(Vec::new()),
        Reply::NoJob,
        Reply::PastEnd,
        Reply::Up,
        Reply::Down,
        Reply::Never,
        Reply::Clock(START),
        Reply::Declined,
    ];
    for reply in replies {
        assert_eq!(reply_of(&reply_bytes(&reply)), Some(reply));
    }
}

#[test]
fn a_frame_with_a_missing_or_a_further_byte_is_no_request_and_no_reply() {
    let whole = ask_bytes(&Ask::Stop { handle: 3 });
    assert_eq!(ask_of(&whole[..whole.len() - 1]), None);
    let mut longer = whole;
    longer.push(0);
    assert_eq!(ask_of(&longer), None);
    assert_eq!(ask_of(&[]), None);
    assert_eq!(ask_of(&[9]), None);
    assert_eq!(reply_of(&[0, 1]), None);
    assert_eq!(reply_of(&[3, 0]), None);
    assert_eq!(reply_of(&[16]), None);
    assert_eq!(reply_of(&[2, 0, 0, 0, 0, 0, 0, 0, 1]), None);
}

#[test]
fn two_connections_reach_one_backend() {
    let (backend, path) = served();
    let (first_fleet, first_jobs) = pair(&path);
    let (second_fleet, second_jobs) = pair(&path);
    let until = Timestamp::from_millis(START + 60_000);
    let made = first_fleet.provision(task(1), until).expect("an instance");
    let held = second_fleet
        .held(task(1))
        .expect("the other connection lists");
    assert_eq!(held.len(), 1);
    assert_eq!((held[0].instance, held[0].until), (made, until));
    assert_eq!(second_fleet.held(task(2)).expect("a list").len(), 0);
    let command = [COMMAND_V1, 7];
    let first = second_jobs.submit(made, job(1), &command);
    assert_eq!(first.expect("the job is taken"), Submitted::New);
    let again = first_jobs.submit(made, job(1), &command);
    assert_eq!(again.expect("the id is known"), Submitted::Duplicate);
    assert_eq!(backend.jobs().len(), 1);
    assert_eq!(backend.instances().len(), 1);
    second_fleet.release(made).expect("a release");
    assert_eq!(first_fleet.held(task(1)).expect("a list").len(), 0);
}

#[test]
fn two_provisions_at_once_for_one_owner_make_two_instances() {
    let (backend, path) = served();
    let until = Timestamp::from_millis(START + 60_000);
    let threads: Vec<_> = (0..2)
        .map(|_| {
            let (fleet, _) = pair(&path);
            std::thread::spawn(move || {
                let held = fleet.held(task(1)).expect("a list");
                std::thread::sleep(std::time::Duration::from_millis(50));
                (held.len(), fleet.provision(task(1), until).is_ok())
            })
        })
        .collect();
    for thread in threads {
        assert_eq!(thread.join().expect("the thread ends"), (0, true));
    }
    assert_eq!(backend.instances().len(), 2);
}

fn paced(pace: Pace) -> (Backend, PathBuf) {
    let backend = Backend::start();
    backend.set_clock(START);
    let path = socket();
    let listener = UnixListener::bind(&path).expect("the socket binds");
    serve_paced(&backend, listener, BOUND, pace);
    (backend, path)
}

/// How many instances of the task the second connection lists 100 ms into the first connection's `provision`,
/// and how many once that `provision` returned.
fn listed_inside_a_provision(pace: Pace) -> (usize, usize) {
    let (backend, path) = paced(pace);
    let (maker, _) = pair(&path);
    let (other, _) = pair(&path);
    let until = Timestamp::from_millis(START + 60_000);
    let making = std::thread::spawn(move || maker.provision(task(1), until).is_ok());
    std::thread::sleep(Duration::from_millis(100));
    let inside = other.held(task(1)).expect("a list").len();
    assert!(
        making.join().expect("the thread ends"),
        "the provision ends"
    );
    let behind = other.held(task(1)).expect("a list").len();
    assert_eq!(backend.instances().len(), 1);
    (inside, behind)
}

#[test]
fn a_start_held_ahead_is_listed_at_the_wait_s_end_and_one_held_behind_at_once() {
    let wait = Duration::from_millis(400);
    let ahead = Pace {
        ahead: wait,
        behind: Duration::ZERO,
    };
    assert_eq!(listed_inside_a_provision(ahead), (0, 1));
    let behind = Pace {
        ahead: Duration::ZERO,
        behind: wait,
    };
    assert_eq!(listed_inside_a_provision(behind), (1, 1));
}

#[test]
fn a_held_start_of_one_connection_delays_no_other_connection() {
    let pace = Pace {
        ahead: Duration::from_millis(400),
        behind: Duration::ZERO,
    };
    let (_backend, path) = paced(pace);
    let (maker, _) = pair(&path);
    let (other, _) = pair(&path);
    let until = Timestamp::from_millis(START + 60_000);
    let making = std::thread::spawn(move || maker.provision(task(1), until).is_ok());
    std::thread::sleep(Duration::from_millis(50));
    let began = Instant::now();
    assert_eq!(other.held(task(2)).expect("a list").len(), 0);
    assert!(began.elapsed() < Duration::from_millis(200));
    assert!(making.join().expect("the thread ends"));
}
