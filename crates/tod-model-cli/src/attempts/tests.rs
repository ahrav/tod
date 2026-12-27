use std::cell::Cell;
use std::collections::VecDeque;
use std::fs::{self, File};
use std::io::{self, Write};
use std::os::unix::fs::symlink;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::process::{self, Command};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;

use tod_core::ports::clock::Clock;
use tod_core::records::{ModelVersion, Timestamp};

use super::LIVE_ATTEMPTS;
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
    let whole = marks.split_inclusive('\n');
    whole
        .filter_map(|mark| Some(mark.strip_suffix('\n')?.to_owned()))
        .collect()
}

struct Readings {
    marks: usize,
    last: u64,
    ahead: VecDeque<Option<u64>>,
    since_the_mark: Vec<u64>,
}

struct Stepped {
    home: PathBuf,
    behind_a_mark: Vec<Option<u64>>,
    readings: Mutex<Readings>,
}

impl Stepped {
    fn past_the_first_behind_the_mark(&self) -> Vec<u64> {
        let readings = self.readings.lock();
        let given = &readings
            .unwrap_or_else(PoisonError::into_inner)
            .since_the_mark;
        given.iter().map(|reading| reading - given[0]).collect()
    }
}

impl Clock for Stepped {
    fn now(&self) -> Timestamp {
        let mut readings = self.readings.lock().expect("no reading behind a panic");
        let marks = marks(&self.home).len();
        if marks > readings.marks {
            readings.marks = marks;
            readings.ahead = self.behind_a_mark.clone().into();
            readings.since_the_mark.clear();
        }
        let step = readings.ahead.pop_front();
        let step = step.unwrap_or(Some(u64::from(marks > 0)));
        readings.last += step.expect("the case's clock breaks");
        let now = readings.last;
        readings.since_the_mark.push(now);
        Timestamp::from_millis(now)
    }
}

struct World {
    home: PathBuf,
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
                ahead: VecDeque::new(),
                since_the_mark: Vec::new(),
            }),
        });
        let client = ChildClient {
            path: home.join("client"),
            home: home.clone(),
            deadline_ms: DEADLINE,
            clock: clock.clone(),
            attempts: Default::default(),
        };
        Self {
            hold: hold.expect("a pipe that a reader waits on"),
            home,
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
        marks(&self.home)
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

    fn end_children(&mut self) -> Vec<String> {
        let pids = self.marks();
        let words = "\n".repeat(pids.len());
        self.hold
            .write_all(words.as_bytes())
            .expect("the hold takes a line for each child");
        pids.iter().map(|pid| exit_code(pid)).collect()
    }
}

impl Drop for World {
    fn drop(&mut self) {
        if !thread::panicking() {
            fs::remove_dir_all(&self.home).expect("the directory goes");
        }
    }
}

fn stands(pid: &str) -> bool {
    Path::new("/proc").join(pid).exists()
}

fn exit_code(pid: &str) -> String {
    loop {
        let stat = fs::read_to_string(format!("/proc/{pid}/stat"));
        let stat = stat.expect("a child that nobody has collected");
        let (_, fields) = stat.rsplit_once(") ").expect("the state behind the name");
        if fields.starts_with('Z') {
            let code = fields.split_whitespace().next_back();
            return code.expect("the exit code stands last").to_owned();
        }
        thread::yield_now();
    }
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
fn a_failed_start_leaves_the_count() {
    let mut world = World::new("failed", Kills::Sent, &[]);
    let absent = world.home.join("absent");
    for _ in 0..LIVE_ATTEMPTS {
        assert_eq!(world.attempt_over(&absent), Ending::NotStarted);
    }
    symlink(ENDS_AT_ONCE, &absent).expect("a file in its place");
    assert_eq!(world.attempt(), Ending::Exited(0));
}

#[test]
fn an_attempt_whose_clock_panics_leaves_the_count_and_keeps_a_child_it_cannot_kill() {
    for (case, kills) in [("panic", Kills::Sent), ("panic-kept", Kills::Refused)] {
        let mut world = World::new(case, kills, &[None]);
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
fn a_reap_ends_at_the_figure_behind_the_last_reading_of_its_attempt() {
    let behind_a_mark = [DEADLINE + 7, 1_999].map(Some);
    let mut world = World::new("figure", Kills::Unsent, &behind_a_mark);
    assert_eq!(world.attempt(), Ending::Killed);
    let read = world.clock.past_the_first_behind_the_mark();
    assert_eq!(read, [0, 1_999, 2_000]);
    let pid = world.marks().remove(0);
    assert_eq!(world.kept(), [(pid.clone(), true)]);
    assert_eq!(world.end_children(), ["0"], "no kill was sent");
    assert_eq!(world.attempt_over(ENDS_AT_ONCE), Ending::Exited(0));
    assert!(!stands(&pid));
}

#[test]
fn a_reap_ends_at_its_1_000th_poll_and_its_first_249_read_no_clock() {
    let mut world = World::new("polls", Kills::Unsent, &[Some(DEADLINE)]);
    assert_eq!(world.attempt(), Ending::Killed);
    let read = world.clock.past_the_first_behind_the_mark();
    assert_eq!(read, (0..=750).collect::<Vec<_>>());
    assert_eq!(ASKED.get(), 1, "one kill is tried");
    let pid = world.marks().remove(0);
    assert_eq!(world.kept(), [(pid, true)]);
    world.end_children();
}
