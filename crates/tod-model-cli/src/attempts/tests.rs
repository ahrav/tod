use std::cell::Cell;
use std::fs::{self, File};
use std::io::{self, Write};
use std::os::unix::fs::symlink;
use std::os::unix::process::ExitStatusExt;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::process::{self, Command, ExitStatus};
use std::sync::{Arc, Mutex};
use std::thread;

use tod_core::ports::clock::Clock;
use tod_core::records::{ModelVersion, Timestamp};

use super::{Attempts, CLOCKED_FROM, ECHILD, LIVE_ATTEMPTS, Owned, REAPS};
use crate::{ChildClient, Client, Ending};

#[derive(Clone, Copy)]
enum Kills {
    Sent,
    Refused,
    Unsent,
}

thread_local! {
    static KILLS: Cell<Kills> = const { Cell::new(Kills::Sent) };
    static ASKED: Cell<u32> = const { Cell::new(0) };
}

pub(super) fn kill_answer() -> Option<io::Result<()>> {
    ASKED.set(ASKED.get() + 1);
    match KILLS.get() {
        Kills::Sent => None,
        Kills::Refused => Some(Err(io::Error::from_raw_os_error(1))),
        Kills::Unsent => Some(Ok(())),
    }
}

const DEADLINE: u64 = 60_000;

const ENDS_AT_ONCE: &str = "/bin/true";

fn marks(home: &Path) -> Vec<String> {
    let marks = fs::read_to_string(home.join("pids")).unwrap_or_default();
    let (whole, _) = marks.rsplit_once('\n').unwrap_or_default();
    whole.lines().map(str::to_owned).collect()
}

struct Readings {
    marks: usize,
    last: u64,
    since_the_mark: Vec<u64>,
}

struct Stepped {
    home: PathBuf,
    behind_a_mark: Vec<Option<u64>>,
    readings: Mutex<Readings>,
}

impl Stepped {
    fn past_the_first_behind_the_mark(&self) -> Vec<u64> {
        let readings = self.readings.lock().expect("no reading behind a panic");
        let given = &readings.since_the_mark;
        given.iter().map(|reading| reading - given[0]).collect()
    }
}

impl Clock for Stepped {
    fn now(&self) -> Timestamp {
        let mut readings = self.readings.lock().expect("no reading behind a panic");
        let marks = marks(&self.home).len();
        if marks > readings.marks {
            readings.marks = marks;
            readings.since_the_mark.clear();
        }
        let step = match self.behind_a_mark.get(readings.since_the_mark.len()) {
            Some(step) if marks > 0 => step.expect("the case's clock breaks"),
            _ => 1,
        };
        readings.last += step;
        let now = readings.last;
        readings.since_the_mark.push(now);
        Timestamp::from_millis(now)
    }
}

struct World {
    hold: File,
    client: ChildClient,
    clock: Arc<Stepped>,
}

impl World {
    fn new(case: &str, kills: Kills, behind_a_mark: &[Option<u64>]) -> Self {
        KILLS.set(kills);
        ASKED.set(0);
        let binary = std::env::current_exe().expect("the test binary");
        let name = format!("tod-model-cli-{case}-{}", process::id());
        let home = binary.with_file_name(name);
        let _ = fs::remove_dir_all(&home);
        fs::create_dir(&home).expect("a new directory");
        let never_ends = "exec 3< hold\necho $$ >> pids\nread -r line <&3";
        // Writing the script in a separate shell keeps its write handle private to that shell while other test
        // threads spawn children.
        let write =
            r#"/usr/bin/mkfifo hold && printf '#!/bin/sh\n%s\n' "$1" > client && chmod 700 client"#;
        let written = Command::new("/bin/sh")
            .args(["-c", write, "write", never_ends])
            .current_dir(&home)
            .status();
        assert!(written.is_ok_and(|status| status.success()));
        let hold = File::options()
            .read(true)
            .write(true)
            .open(home.join("hold"));
        let clock = Arc::new(Stepped {
            home: home.clone(),
            behind_a_mark: behind_a_mark.to_vec(),
            readings: Mutex::new(Readings {
                marks: 0,
                last: 1_000,
                since_the_mark: Vec::new(),
            }),
        });
        let client = ChildClient {
            path: home.join("client"),
            home,
            deadline_ms: DEADLINE,
            clock: clock.clone(),
            attempts: Default::default(),
        };
        Self {
            hold: hold.expect("a pipe that a reader waits on"),
            client,
            clock,
        }
    }

    fn attempt(&self) -> Ending {
        let model = ModelVersion::new("model-1").expect("a valid label");
        self.client.attempt("region-a", &model, b"").ending
    }

    fn attempt_over(&mut self, path: impl Into<PathBuf>) -> Ending {
        self.client.path = path.into();
        self.attempt()
    }

    fn marks(&self) -> Vec<String> {
        marks(&self.client.home)
    }

    fn kept(&self) -> Vec<(String, bool)> {
        let state = self.client.attempts.state();
        let kept = state.kept.iter();
        kept.map(|kept| (kept.child.id().to_string(), kept.killed))
            .collect()
    }

    fn shown(&self) -> String {
        format!("{:?}", self.client.attempts)
    }

    fn end_children(&self) -> Vec<String> {
        let pids = self.marks();
        let words = "\n".repeat(pids.len());
        (&self.hold)
            .write_all(words.as_bytes())
            .expect("the hold takes a line for each child");
        pids.iter().map(|pid| exit_code(pid)).collect()
    }

    fn child(&self) -> Owned {
        let mut command = Command::new(&self.client.path);
        let child = command.current_dir(&self.client.home).spawn();
        let mut child = child.expect("a child of the case's own");
        while self.marks().is_empty() && matches!(child.try_wait(), Ok(None)) {
            thread::yield_now();
        }
        let killed = false;
        Owned { child, killed }
    }
}

impl Drop for World {
    fn drop(&mut self) {
        if !thread::panicking() {
            fs::remove_dir_all(&self.client.home).expect("the directory goes");
        }
    }
}

fn stands(pid: &str) -> bool {
    Path::new("/proc").join(pid).exists()
}

fn exit_code(pid: &str) -> String {
    for _ in 0..10_000_000 {
        let stat = fs::read_to_string(format!("/proc/{pid}/stat"));
        let stat = stat.expect("a child that nobody has collected");
        let (_, fields) = stat.rsplit_once(") ").expect("the state behind the name");
        if fields.starts_with('Z') {
            let code = fields.split_whitespace().next_back();
            return code.expect("the exit code stands last").to_owned();
        }
        thread::yield_now();
    }
    panic!("the child {pid} still runs");
}

#[test]
fn a_child_behind_a_refused_kill_is_kept_and_a_later_attempt_collects_it() {
    let mut world = World::new("kept", Kills::Refused, &[Some(DEADLINE)]);
    assert_eq!(world.attempt(), Ending::Killed);
    let pid = world.marks().remove(0);
    assert_eq!(world.kept(), [(pid.clone(), false)]);
    assert_eq!(world.shown(), "Attempts { in_flight: 0, kept: 1 }");
    assert_eq!(world.clock.past_the_first_behind_the_mark(), [0]);
    assert_eq!(ASKED.get(), 1, "one kill is tried");
    KILLS.set(Kills::Sent);
    assert_eq!(
        world.end_children(),
        ["0"],
        "the child ends by the case's word"
    );
    assert!(stands(&pid), "an ended child that nobody has collected");
    assert_eq!(world.attempt_over(ENDS_AT_ONCE), Ending::Exited(0));
    assert!(!stands(&pid));
}

#[test]
fn a_kept_child_that_never_ends_gets_the_kill_and_the_attempt_behind_collects_it() {
    let mut world = World::new("killed", Kills::Refused, &[Some(DEADLINE)]);
    assert_eq!(world.attempt(), Ending::Killed);
    let pid = world.marks().remove(0);
    assert_eq!(world.attempt_over(ENDS_AT_ONCE), Ending::Exited(0));
    assert_eq!(world.kept(), [(pid.clone(), false)], "refused once more");
    KILLS.set(Kills::Sent);
    assert_eq!(world.attempt_over(ENDS_AT_ONCE), Ending::Exited(0));
    assert_eq!(world.kept(), [(pid.clone(), true)]);
    assert_eq!(
        world.end_children(),
        ["9"],
        "the kill came ahead of the word"
    );
    assert_eq!(world.attempt_over(ENDS_AT_ONCE), Ending::Exited(0));
    assert!(!stands(&pid));
}

#[test]
fn kept_children_fill_the_bound_until_they_end() {
    let mut world = World::new("bound", Kills::Refused, &[Some(DEADLINE)]);
    for _ in 0..LIVE_ATTEMPTS {
        assert_eq!(world.attempt(), Ending::Killed);
    }
    let pids = world.marks();
    assert_eq!(pids.len(), 8);
    let refused: Vec<_> = pids.iter().map(|pid| (pid.clone(), false)).collect();
    assert_eq!(world.kept(), refused);
    assert_eq!(world.attempt(), Ending::Held);
    let relative = world.attempt_over("client");
    assert_eq!(relative, Ending::NotStarted, "the form is judged first");
    assert_eq!(world.marks(), pids);
    world.end_children();
    assert_eq!(world.attempt_over(ENDS_AT_ONCE), Ending::Exited(0));
    assert!(!pids.iter().any(|pid| stands(pid)));
}

#[test]
fn a_kept_child_and_the_attempts_in_flight_fill_one_values_bound_together() {
    let world = World::new("together", Kills::Refused, &[Some(DEADLINE)]);
    assert_eq!(world.attempt(), Ending::Killed);
    let places = (0..8).map_while(|_| world.client.attempts.admit());
    let flights: Vec<_> = places.collect();
    assert_eq!(flights.len(), 7, "the kept child takes a place");
    assert_eq!(world.shown(), "Attempts { in_flight: 7, kept: 1 }");
    assert_eq!(world.attempt(), Ending::Held);
    assert!(Attempts::default().admit().is_some(), "a bound of its own");
    drop(flights);
    world.end_children();
}

#[test]
fn a_traced_childs_stop_is_no_exit_and_its_child_keeps_its_place() {
    const STOPPED: i32 = 0x137f;
    const CONTINUED: i32 = 0xffff;
    let world = World::new("stop", Kills::Refused, &[]);
    let mut child = world.child();
    let status = |raw| Ok(Some(ExitStatus::from_raw(raw)));
    let error = |code| Err(io::Error::from_raw_os_error(code));
    for ended in [status(0), status(9), error(ECHILD)] {
        assert!(!child.stands(ended));
    }
    for stands in [status(STOPPED), status(CONTINUED), error(1)] {
        assert!(child.stands(stands));
    }
    assert_eq!(ASKED.get(), 0, "no kill is tried behind such a reading");
    let kept = [(child.child.id().to_string(), false)];
    let attempts = &world.client.attempts;
    attempts.state().kept.push(child);
    let places = (0..8).map_while(|_| attempts.admit());
    assert_eq!(places.collect::<Vec<_>>().len(), 7);
    assert_eq!(world.kept(), kept);
    assert_eq!(world.end_children(), ["0"]);
}

#[test]
fn a_failed_start_leaves_the_count() {
    let mut world = World::new("failed", Kills::Sent, &[]);
    let absent = world.client.home.join("true");
    for _ in 0..LIVE_ATTEMPTS {
        assert_eq!(world.attempt_over(&absent), Ending::NotStarted);
    }
    symlink(ENDS_AT_ONCE, &absent).expect("a file in its place");
    assert_eq!(world.attempt(), Ending::Exited(0));
}

#[test]
fn an_attempt_whose_clock_panics_leaves_the_count_and_keeps_a_child_it_cannot_kill() {
    for (case, kills) in [("panic", Kills::Sent), ("panic-kept", Kills::Refused)] {
        let world = World::new(case, kills, &[None]);
        assert!(catch_unwind(AssertUnwindSafe(|| world.attempt())).is_err());
        assert!(world.shown().contains("in_flight: 0"), "{case}");
        if let Kills::Refused = kills {
            let pid = world.marks().remove(0);
            assert_eq!(world.kept(), [(pid, false)]);
            assert_eq!(world.end_children(), ["0"]);
        }
    }
}

#[test]
fn the_1_000th_poll_collects_a_child_that_ended_behind_the_999th() {
    let world = World::new("last-poll", Kills::Unsent, &[]);
    let mut flight = world.client.attempts.admit().expect("a free place");
    let child = flight.child.insert(world.child());
    let pid = child.child.id().to_string();
    let read = Cell::new(0);
    flight.reap(|| {
        read.set(read.get() + 1);
        if read.get() == 750 {
            assert_eq!(world.end_children(), ["0"]);
        }
        false
    });
    assert_eq!(read.get(), 750);
    assert!(!stands(&pid));
}

#[test]
fn a_reap_ends_at_the_figure_behind_the_last_reading_of_its_attempt() {
    let behind_a_mark = [DEADLINE + 7, 1_999].map(Some);
    let mut world = World::new("figure", Kills::Unsent, &behind_a_mark);
    assert_eq!(world.attempt(), Ending::Killed);
    let read = world.clock.past_the_first_behind_the_mark();
    assert_eq!(read, [0, 1_999, 2_000]);
    let pid = world.marks().remove(0);
    assert_eq!(world.attempt_over(ENDS_AT_ONCE), Ending::Exited(0));
    assert_eq!(world.kept(), [(pid.clone(), true)]);
    assert_eq!(ASKED.get(), 1, "no later attempt repeats a sent kill");
    assert_eq!(world.end_children(), ["0"], "no kill was sent");
    assert_eq!(world.attempt_over(ENDS_AT_ONCE), Ending::Exited(0));
    assert!(!stands(&pid));
}

#[test]
fn a_reap_ends_at_its_1_000th_poll_and_its_first_249_read_no_clock() {
    let world = World::new("polls", Kills::Unsent, &[Some(DEADLINE)]);
    assert_eq!(world.attempt(), Ending::Killed);
    let read = world.clock.past_the_first_behind_the_mark();
    assert_eq!(read, (0..=750).collect::<Vec<_>>());
    assert_eq!((CLOCKED_FROM, REAPS), (250, 1_000));
    assert_eq!(ASKED.get(), 1, "one kill is tried");
    let pid = world.marks().remove(0);
    assert_eq!(world.kept(), [(pid, true)]);
    world.end_children();
}

#[test]
fn a_clock_that_panics_inside_the_reap_leaves_the_count_and_keeps_the_child() {
    let world = World::new("reap-panic", Kills::Unsent, &[Some(DEADLINE), None]);
    assert!(catch_unwind(AssertUnwindSafe(|| world.attempt())).is_err());
    let pid = world.marks().remove(0);
    assert_eq!(world.kept(), [(pid.clone(), true)]);
    assert_eq!(world.shown(), "Attempts { in_flight: 0, kept: 1 }");
    assert_eq!(ASKED.get(), 1, "the way out repeats no kill");
    assert_eq!(world.end_children(), ["0"], "no kill was sent");
    drop(world.client.attempts.admit());
    assert!(!stands(&pid));
}

#[test]
fn a_child_that_ends_as_the_clock_panics_inside_the_reap_is_collected_on_the_way_out() {
    let world = World::new("reap-ends", Kills::Unsent, &[]);
    let mut flight = world.client.attempts.admit().expect("a free place");
    let child = flight.child.insert(world.child());
    let pid = child.child.id().to_string();
    let reap = || {
        flight.reap(|| {
            assert_eq!(world.end_children(), ["0"]);
            panic!("the case's clock breaks")
        })
    };
    assert!(catch_unwind(AssertUnwindSafe(reap)).is_err());
    drop(flight);
    assert_eq!(world.shown(), "Attempts { in_flight: 0, kept: 0 }");
    assert!(!stands(&pid));
}

#[test]
fn an_attempt_that_fails_its_form_takes_no_place_and_serves_no_kept_child() {
    let mut world = World::new("form", Kills::Refused, &[Some(DEADLINE)]);
    assert_eq!(world.attempt(), Ending::Killed);
    let pid = world.marks().remove(0);
    assert_eq!(world.end_children(), ["0"]);
    for _ in 0..LIVE_ATTEMPTS {
        assert_eq!(world.attempt_over("client"), Ending::NotStarted);
    }
    assert!(stands(&pid), "a refused form collects no kept child");
    assert_eq!(world.shown(), "Attempts { in_flight: 0, kept: 1 }");
    assert_eq!(world.attempt_over(ENDS_AT_ONCE), Ending::Exited(0));
    assert!(!stands(&pid));
}

#[test]
fn a_child_given_up_beside_attempts_in_flight_leaves_the_count_once_and_holds_no_pipe_end() {
    let mut world = World::new("beside", Kills::Refused, &[Some(DEADLINE)]);
    let places = (0..3).map_while(|_| world.client.attempts.admit());
    let flights: Vec<_> = places.collect();
    assert_eq!(world.attempt(), Ending::Killed);
    assert_eq!(world.shown(), "Attempts { in_flight: 3, kept: 1 }");
    let ends = |kept: &super::Owned| {
        let child = &kept.child;
        [
            child.stdin.is_some(),
            child.stdout.is_some(),
            child.stderr.is_some(),
        ]
    };
    let state = world.client.attempts.state();
    let held: Vec<_> = state.kept.iter().map(ends).collect();
    drop(state);
    assert_eq!(held, [[false; 3]], "the entry holds no pipe end");
    drop(flights);
    let pid = world.marks().remove(0);
    assert_eq!(world.end_children(), ["0"]);
    assert_eq!(world.attempt_over(ENDS_AT_ONCE), Ending::Exited(0));
    assert!(!stands(&pid));
}
