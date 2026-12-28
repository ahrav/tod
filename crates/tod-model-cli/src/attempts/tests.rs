use std::cell::{Cell, RefCell};
use std::fs::{self, File, Permissions};
use std::io::{self, Write};
use std::num::NonZeroU64;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::os::unix::process::ExitStatusExt;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::process::{self, Command, ExitStatus};
use std::sync::{Arc, Mutex, Weak};
use std::thread;

use tod_core::ports::clock::Clock;
use tod_core::ports::model_access::{ModelAccess, ModelFault, ProviderRequest};
use tod_core::records::{CorrelationId, Cost, ModelVersion, Timestamp};

use super::{
    Attempts, Bytes, CLOCKED_FROM, Flight, LIVE_ATTEMPTS, Owned, Pipe, REAPS, end_of, failed_start,
    hold,
};
use crate::{ChildClient, Client, Ending, ModelCli, Values};

#[derive(Clone, Copy)]
enum Kills {
    Sent,
    Refused,
    Unsent,
}

thread_local! {
    static KILLS: Cell<Kills> = const { Cell::new(Kills::Sent) };
    static ASKED: Cell<u32> = const { Cell::new(0) };
    static NEXT_START: Cell<Option<i32>> = const { Cell::new(None) };
    static BUFFERS: RefCell<Vec<Weak<Bytes>>> = const { RefCell::new(Vec::new()) };
}

pub(super) fn start_error() -> Option<io::Error> {
    NEXT_START.take().map(io::Error::from_raw_os_error)
}

pub(super) fn list(buffer: &Weak<Bytes>) {
    BUFFERS.with_borrow_mut(|buffers| buffers.push(buffer.clone()));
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

const POLLS: u32 = 10_000_000;

// `PAST_A_PIPE` exceeds the capacity of a 16-page pipe even with 64 KiB pages.
const PAST_A_PIPE: usize = 2 << 20;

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
        let past = |reading: &u64| reading.wrapping_sub(given[0]);
        given.iter().map(past).collect()
    }
}

impl Clock for Stepped {
    fn now(&self) -> Timestamp {
        let mut readings = self.readings.lock().expect("no reading behind a panic");
        let count = marks(&self.home).len();
        if count > readings.marks {
            readings.marks = count;
            readings.since_the_mark.clear();
        }
        let step = match self.behind_a_mark.get(readings.since_the_mark.len()) {
            Some(step) if count > 0 => step.expect("the case's clock breaks"),
            _ => 1,
        };
        readings.last = readings.last.wrapping_add(step);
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
        let write = r#"/usr/bin/mkfifo hold && printf '#!/bin/sh\n%s\n' "$1" > client && printf '#!/bin/sh\n' > done && chmod 700 client done"#;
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

    fn script(&self, name: &str, text: &str) -> PathBuf {
        let write = r#"printf '#!/bin/sh\n%s\n' "$2" > "$1" && chmod 700 "$1""#;
        let written = Command::new("/bin/sh")
            .args(["-c", write, "write", name, text])
            .current_dir(&self.client.home)
            .status();
        assert!(written.is_ok_and(|status| status.success()));
        self.client.home.join(name)
    }

    fn attempt(&self) -> Ending {
        let model = ModelVersion::new("model-1").expect("a valid label");
        self.client.attempt("region-a", &model, b"").ending
    }

    fn attempt_over(&mut self, path: impl Into<PathBuf>) -> Ending {
        self.client.path = path.into();
        self.attempt()
    }

    fn attempt_that_ends(&mut self) -> Ending {
        self.attempt_over(self.client.home.join("done"))
    }

    fn places(&self, most: usize) -> Vec<Flight<'_>> {
        let attempts = &self.client.attempts;
        let free = |_| {
            let unlocked = attempts.0.try_lock().is_ok();
            assert!(unlocked, "a place in flight holds the lock");
            attempts.admit()
        };
        (0..most).map_while(free).collect()
    }

    fn marks(&self) -> Vec<String> {
        marks(&self.client.home)
    }

    fn kept(&self) -> Vec<(String, bool)> {
        let state = self.client.attempts.state();
        let kept = state.kept.iter().flat_map(|kept| &kept.child);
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
        let codes = pids.iter().map(|pid| exit_code(pid)).collect();
        seen(|| self.unfinished() == 0);
        codes
    }

    fn unfinished(&self) -> usize {
        let state = self.client.attempts.state();
        let threads = state.kept.iter().flat_map(|kept| &kept.threads);
        threads.filter(|thread| !thread.is_finished()).count()
    }

    fn handles(&self) -> usize {
        self.client.attempts.state().kept[0].threads.len()
    }

    fn serve(&self) {
        drop(self.client.attempts.admit());
    }

    fn end_one(&self) {
        (&self.hold)
            .write_all(b"\n")
            .expect("the hold takes a line");
    }

    fn child(&self) -> Owned {
        let mut command = Command::new(&self.client.path);
        let child = command.current_dir(&self.client.home).spawn();
        let mut child = child.expect("a child of the case's own");
        let pid = child.id().to_string();
        for _ in 0..POLLS {
            if self.marks().contains(&pid) {
                return Owned {
                    child,
                    killed: false,
                };
            }
            let read = child.try_wait().expect("the child's state");
            assert_eq!(read, None, "the child ended ahead of its mark");
            thread::yield_now();
        }
        let killed = child.kill();
        let code = exit_code(&pid);
        panic!("no mark in {POLLS} polls; the kill: {killed:?}, the exit code: {code}");
    }
}

impl Drop for World {
    fn drop(&mut self) {
        if !thread::panicking() {
            fs::remove_dir_all(&self.client.home).expect("the directory goes");
        }
    }
}

fn status(raw: i32) -> io::Result<Option<ExitStatus>> {
    Ok(Some(ExitStatus::from_raw(raw)))
}

fn error(code: i32) -> io::Result<Option<ExitStatus>> {
    Err(io::Error::from_raw_os_error(code))
}

fn stands(pid: &str) -> bool {
    Path::new("/proc").join(pid).exists()
}

fn exit_code(pid: &str) -> String {
    for _ in 0..POLLS {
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
    assert_eq!(world.attempt_that_ends(), Ending::Exited(0));
    assert!(!stands(&pid));
}

#[test]
fn a_kept_child_that_never_ends_gets_the_kill_and_the_attempt_behind_collects_it() {
    let mut world = World::new("killed", Kills::Refused, &[Some(DEADLINE)]);
    assert_eq!(world.attempt(), Ending::Killed);
    let pid = world.marks().remove(0);
    assert_eq!(world.attempt_that_ends(), Ending::Exited(0));
    assert_eq!(world.kept(), [(pid.clone(), false)], "refused once more");
    KILLS.set(Kills::Sent);
    assert_eq!(world.attempt_that_ends(), Ending::Exited(0));
    assert_eq!(world.kept(), [(pid.clone(), true)]);
    assert_eq!(
        world.end_children(),
        ["9"],
        "the kill came ahead of the word"
    );
    assert_eq!(world.attempt_that_ends(), Ending::Exited(0));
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
    assert_eq!(world.attempt_that_ends(), Ending::Exited(0));
    assert!(!pids.iter().any(|pid| stands(pid)));
}

#[test]
fn a_kept_child_and_the_attempts_in_flight_fill_one_values_bound_together() {
    let world = World::new("together", Kills::Refused, &[Some(DEADLINE)]);
    assert_eq!(world.attempt(), Ending::Killed);
    let flights = world.places(8);
    assert_eq!(flights.len(), 7, "the kept child takes a place");
    assert_eq!(world.shown(), "Attempts { in_flight: 7, kept: 1 }");
    assert_eq!(world.attempt(), Ending::Held);
    assert!(Attempts::default().admit().is_some(), "a bound of its own");
    drop(flights);
    world.end_children();
}

const STOPPED: i32 = 0x137f;
const CONTINUED: i32 = 0xffff;
const NO_SUCH_CHILD: i32 = 10;

#[test]
fn a_traced_childs_stop_is_judged_no_exit_and_asks_for_no_kill() {
    let world = World::new("stop", Kills::Refused, &[]);
    let mut child = world.child();
    for ended in [status(0), status(9), error(NO_SUCH_CHILD)] {
        assert!(!child.stands(ended));
    }
    for reading in [status(STOPPED), status(CONTINUED), error(1)] {
        assert!(child.stands(reading));
    }
    assert_eq!(ASKED.get(), 0, "no kill is tried behind such a reading");
    assert!(!child.killed, "no kill is recorded");
    assert_eq!(world.end_children(), ["0"]);
    assert!(!child.serve(), "the exit is read and the child collected");
}

#[test]
fn end_of_tells_a_stop_from_a_running_child_and_from_an_end() {
    assert_eq!(end_of(Ok(None)), Some(None), "a running child is polled");
    for raw in [0, 9, 252 << 8] {
        assert_eq!(end_of(status(raw)), Some(Some(ExitStatus::from_raw(raw))));
    }
    for reading in [status(STOPPED), status(CONTINUED), error(NO_SUCH_CHILD)] {
        assert_eq!(end_of(reading), None);
    }
}

#[test]
fn a_failed_start_leaves_the_count() {
    let mut world = World::new("failed", Kills::Sent, &[]);
    let absent = world.client.home.join("true");
    for _ in 0..LIVE_ATTEMPTS {
        assert_eq!(world.attempt_over(&absent), Ending::NotStarted);
    }
    symlink("done", &absent).expect("a file in its place");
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
    assert_eq!(world.attempt_that_ends(), Ending::Exited(0));
    assert_eq!(world.kept(), [(pid.clone(), true)]);
    assert_eq!(ASKED.get(), 1, "no later attempt repeats a sent kill");
    assert_eq!(world.end_children(), ["0"], "no kill was sent");
    assert_eq!(world.attempt_that_ends(), Ending::Exited(0));
    assert!(!stands(&pid));
}

#[test]
fn a_reading_past_the_figure_ends_the_reap() {
    let behind_a_mark = [DEADLINE + 7, 5_000].map(Some);
    let world = World::new("past-figure", Kills::Unsent, &behind_a_mark);
    assert_eq!(world.attempt(), Ending::Killed);
    let read = world.clock.past_the_first_behind_the_mark();
    assert_eq!(read, [0, 5_000]);
    let pid = world.marks().remove(0);
    assert_eq!(world.kept(), [(pid, true)]);
    world.end_children();
}

#[test]
fn a_clock_that_steps_back_inside_the_reap_leaves_it_to_the_1_000th_poll() {
    // The test clock steps backward to verify that `saturating_sub` clamps elapsed time to zero and the reap continues
    // to its 1,000th poll.
    let back = 0_u64.wrapping_sub(1_000);
    let world = World::new("back", Kills::Unsent, &[Some(DEADLINE), Some(back)]);
    assert_eq!(world.attempt(), Ending::Killed);
    let read = world.clock.past_the_first_behind_the_mark();
    assert_eq!((read.len(), read[1]), (751, back));
    let pid = world.marks().remove(0);
    assert_eq!(world.kept(), [(pid, true)]);
    world.end_children();
}

#[test]
fn a_reap_ends_at_its_1_000th_poll_and_its_first_249_read_no_clock() {
    the_1_000th_poll_ends_a_reap("polls");
}

fn the_1_000th_poll_ends_a_reap(case: &str) {
    let world = World::new(case, Kills::Unsent, &[Some(DEADLINE)]);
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
    the_1_000th_poll_ends_a_reap("reap-panic-polls");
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
    let codes = Cell::new(Vec::new());
    let reap = || {
        flight.reap(|| {
            codes.set(world.end_children());
            panic!("the case's clock breaks")
        })
    };
    assert!(catch_unwind(AssertUnwindSafe(reap)).is_err());
    assert_eq!(codes.take(), ["0"]);
    drop(flight);
    assert!(world.shown().contains("in_flight: 0"));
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
    assert_eq!(world.attempt_that_ends(), Ending::Exited(0));
    assert!(!stands(&pid));
}

#[test]
fn a_child_given_up_beside_attempts_in_flight_leaves_the_count_once_and_holds_no_pipe_end() {
    let mut world = World::new("beside", Kills::Refused, &[Some(DEADLINE)]);
    let flights = world.places(3);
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
    let kept = state.kept.iter().flat_map(|kept| &kept.child);
    let held: Vec<_> = kept.map(ends).collect();
    drop(state);
    assert_eq!(held, [[false; 3]], "the entry holds no pipe end");
    drop(flights);
    let pid = world.marks().remove(0);
    assert_eq!(world.end_children(), ["0"]);
    assert_eq!(world.attempt_that_ends(), Ending::Exited(0));
    assert!(!stands(&pid));
}

fn model() -> ModelVersion {
    ModelVersion::new("model-1").expect("a valid label")
}

fn seen(mut ready: impl FnMut() -> bool) {
    let came = (0..POLLS).any(|_| {
        thread::yield_now();
        ready()
    });
    assert!(came, "nothing came in {POLLS} polls");
}

#[test]
fn an_attempt_whose_pipes_outlive_its_child_leaves_one_entry_and_no_buffer() {
    let holds = r#"exec 3< hold
while [ -d /proc/$$ ]; do :; done
echo $$ >> pids
read -r line <&3"#;
    let output = format!("( {holds} ) &");
    let input = format!("exec 4<&0 0< /dev/null\n( {holds} ) > /dev/null 2>&1 &");
    let long = vec![b' '; PAST_A_PIPE];
    for (case, script, body, end, threads) in [
        ("holds-output", &output, &[][..], Some(DEADLINE), 2),
        ("holds-input", &input, &long[..], Some(DEADLINE), 1),
        ("holds-panic", &output, &[][..], None, 2),
    ] {
        let mut world = World::new(case, Kills::Sent, &[end]);
        world.client.path = world.script("holder", script);
        let attempt = || world.client.attempt("region-a", &model(), body).ending;
        let ending = catch_unwind(AssertUnwindSafe(attempt)).ok();
        assert_eq!(ending, end.map(|_| Ending::Killed), "{case}");
        let alive: Vec<_> = BUFFERS.take().iter().map(Weak::strong_count).collect();
        assert_eq!(alive, [0; 3], "{case}: no buffer behind the return");
        let one = "Attempts { in_flight: 0, kept: 1 }";
        assert_eq!(world.shown(), one, "{case}");
        assert!(world.kept().is_empty(), "{case}: the child is collected");
        let blocked = || world.unfinished();
        seen(|| blocked() == threads);
        world.serve();
        assert_eq!(world.shown(), one, "{case}: the pipe is still held");
        assert_eq!(world.handles(), threads, "{case}: the blocked ones alone");
        world.end_one();
        seen(|| blocked() == 0);
        world.serve();
        assert_eq!(world.shown(), "Attempts { in_flight: 0, kept: 0 }");
    }
}

#[test]
fn a_child_that_closed_its_pipes_keeps_its_place_with_no_thread_left() {
    let mut world = World::new("closed", Kills::Refused, &[Some(DEADLINE)]);
    let closes = "exec 3< hold < /dev/null > /dev/null 2>&1\necho $$ >> pids\nread -r line <&3";
    world.client.path = world.script("closes", closes);
    assert_eq!(world.attempt(), Ending::Killed);
    let pid = world.marks().remove(0);
    seen(|| world.unfinished() == 0);
    world.serve();
    assert_eq!(world.handles(), 0, "the entry holds its child alone");
    assert_eq!(world.kept(), [(pid, false)], "the child keeps its place");
    assert_eq!(world.end_children(), ["0"]);
}

#[test]
fn a_later_attempt_drops_the_handles_that_finished_while_their_child_runs_on() {
    let mut world = World::new("closes-later", Kills::Refused, &[Some(DEADLINE)]);
    let closes = r#"exec 3< hold
echo $$ >> pids
read -r line <&3
exec < /dev/null > /dev/null 2>&1
read -r line <&3"#;
    world.client.path = world.script("closes-later", closes);
    assert_eq!(world.attempt(), Ending::Killed);
    let pid = world.marks().remove(0);
    seen(|| world.unfinished() == 2);
    world.serve();
    assert_eq!(world.handles(), 2, "both readers wait on the child");
    world.end_one();
    seen(|| world.unfinished() == 0);
    assert_eq!(world.handles(), 2, "nothing has served the entry since");
    world.serve();
    assert_eq!(world.handles(), 0, "each finished handle is dropped");
    assert_eq!(world.kept(), [(pid, false)], "the child keeps its place");
    assert_eq!(world.end_children(), ["0"]);
}

#[test]
fn eight_kept_children_that_end_free_their_places_to_the_attempts_behind() {
    let mut world = World::new("frees", Kills::Refused, &[Some(DEADLINE)]);
    for _ in 0..LIVE_ATTEMPTS {
        assert_eq!(world.attempt(), Ending::Killed);
    }
    assert_eq!(world.attempt(), Ending::Held);
    for _ in 0..LIVE_ATTEMPTS {
        world.end_one();
    }
    let mut ending = Ending::Held;
    seen(|| {
        ending = world.attempt_that_ends();
        ending != Ending::Held
    });
    assert_eq!(ending, Ending::Exited(0));
    seen(|| {
        world.serve();
        world.shown() == "Attempts { in_flight: 0, kept: 0 }"
    });
}

#[test]
fn a_kept_childs_threads_keep_its_entry_behind_its_exit() {
    let mut world = World::new("outlived", Kills::Refused, &[Some(DEADLINE)]);
    let outlived = r#"( exec 3< hold
while [ -d /proc/$$ ]; do :; done
read -r line <&3 ) &
exec 3< hold
echo $$ >> pids
read -r line <&3"#;
    world.client.path = world.script("outlived", outlived);
    assert_eq!(world.attempt(), Ending::Killed);
    let pid = world.marks().remove(0);
    assert_eq!(world.kept(), [(pid.clone(), false)]);
    world.end_one();
    assert_eq!(exit_code(&pid), "0");
    world.serve();
    assert!(world.kept().is_empty(), "the child is collected");
    assert_eq!(world.shown(), "Attempts { in_flight: 0, kept: 1 }");
    world.end_one();
    seen(|| world.unfinished() == 0);
    world.serve();
    assert_eq!(world.shown(), "Attempts { in_flight: 0, kept: 0 }");
}

#[test]
fn threads_that_finished_ahead_of_the_return_leave_no_entry() {
    let attempts = Attempts::default();
    let mut flight = attempts.admit().expect("a free place");
    let kept = flight.pipes.keep_output(hold(io::empty(), 1));
    kept.expect("a thread");
    seen(|| flight.pipes.output.as_ref().is_some_and(Pipe::is_finished));
    drop(flight);
    let none = "Attempts { in_flight: 0, kept: 0 }";
    assert_eq!(format!("{attempts:?}"), none);
}

#[test]
fn a_flight_gives_up_its_pipes_by_name_once_all_three_threads_have_finished() {
    let attempts = Attempts::default();
    let mut flight = attempts.admit().expect("a free place");
    let (reader, writer) = io::pipe().expect("a pipe");
    let pipes = &mut flight.pipes;
    let started = pipes
        .keep_error(hold(reader, 16))
        .and_then(|()| pipes.keep_output(hold(io::Cursor::new(b"output"), 16)));
    started.expect("two threads");
    seen(|| pipes.output.as_ref().is_some_and(Pipe::is_finished));
    assert!(pipes.take_finished().is_none(), "the input has no thread");
    pipes.keep_input(Pipe::spawn(|_| Ok(()))).expect("a thread");
    seen(|| pipes.input.as_ref().is_some_and(Pipe::is_finished));
    assert!(pipes.take_finished().is_none(), "the error's thread waits");
    (&writer)
        .write_all(b"error")
        .expect("the pipe takes the bytes");
    drop(writer);
    let mut finished = None;
    seen(|| {
        finished = pipes.take_finished();
        finished.is_some()
    });
    let finished = finished.expect("all three");
    let bytes = [finished.input, finished.output, finished.error]
        .map(|pipe| pipe.join().expect("no panic").expect("no failed read"));
    assert_eq!(bytes, [&b""[..], b"output", b"error"]);
    drop(flight);
    let none = "Attempts { in_flight: 0, kept: 0 }";
    assert_eq!(format!("{attempts:?}"), none);
}

#[test]
fn a_thread_that_waits_in_its_read_keeps_no_buffer_that_its_attempt_let_go() {
    let (reader, mut writer) = io::pipe().expect("a pipe");
    let pipe = hold(reader, 1_024).expect("a thread");
    let buffer = BUFFERS.take().remove(0);
    let bytes = |buffer: &Bytes| buffer.lock().expect("no panic under the lock").clone();
    writer.write_all(b"held").expect("the pipe takes the bytes");
    seen(|| bytes(&buffer.upgrade().expect("the attempt's own")).as_deref() == Some(b"held"));
    let appending = buffer.upgrade().expect("the attempt's own");
    let thread = pipe.release();
    assert_eq!(bytes(&appending), None, "an append's handle keeps no byte");
    let further = vec![b'f'; PAST_A_PIPE];
    writer.write_all(&further).expect("the thread reads on");
    assert!(!thread.is_finished(), "the thread waits for the pipe's end");
    assert_eq!(bytes(&appending), None, "a released buffer cannot refill");
    drop(appending);
    seen(|| buffer.strong_count() == 0);
    drop(writer);
    assert!(thread.join().is_ok_and(|read| read.is_ok()));
}

fn refused(world: &World, path: &Path) -> (ModelFault, String) {
    let client = ChildClient {
        path: path.to_owned(),
        home: world.client.home.clone(),
        deadline_ms: DEADLINE,
        clock: world.clock.clone(),
        attempts: Attempts::default(),
    };
    let values = Values {
        price_in: NonZeroU64::MIN,
        price_out: NonZeroU64::MIN,
        framing: 0,
        regions: vec!["region-a".to_owned()],
        budget: u64::MAX,
        window_ms: NonZeroU64::MIN,
    };
    let adapter = ModelCli::new(values, Box::new(client), world.clock.clone());
    let request = ProviderRequest {
        body: br#"{"anthropic_version":"bedrock-2023-05-31","max_tokens":16,"messages":[]}"#,
        model: &model(),
        max_output: 16,
    };
    let id = CorrelationId::mint(Timestamp::from_millis(1), 1).expect("an id");
    let error = adapter.forward(id, &request).expect_err("no answer");
    let charge = error.fault().charge(Cost::from_billionths(123));
    assert_eq!(charge.billionths(), 0);
    (error.fault(), error.detail().to_owned())
}

#[test]
fn a_start_that_fails_for_a_passing_shortage_is_held_and_takes_no_place() {
    let mut world = World::new("passing", Kills::Sent, &[]);
    for _ in 0..LIVE_ATTEMPTS {
        NEXT_START.set(Some(11));
        assert_eq!(world.attempt_that_ends(), Ending::Held);
    }
    assert_eq!(world.attempt_that_ends(), Ending::Exited(0));
    let marks = world.script("marks", "echo $$ >> pids");
    NEXT_START.set(Some(11));
    let held = "the host held the call ahead of its client's start".to_owned();
    assert_eq!(refused(&world, &marks), (ModelFault::Overloaded, held));
    assert!(world.marks().is_empty(), "no client started");
    assert_eq!(world.attempt_over(&marks), Ending::Exited(0));
    assert_eq!(world.marks().len(), 1, "a start leaves its mark");
}

#[test]
fn a_file_with_no_permission_to_run_is_not_started_and_reads_invalid() {
    let mut world = World::new("permission", Kills::Sent, &[]);
    let marks = world.script("marks", "echo $$ >> pids");
    let mode = |mode| fs::set_permissions(&marks, Permissions::from_mode(mode));
    mode(0o600).expect("the file's mode");
    assert_eq!(world.attempt_over(&marks), Ending::NotStarted);
    let invalid = "the client did not start or refused its input".to_owned();
    assert_eq!(refused(&world, &marks), (ModelFault::Invalid, invalid));
    assert!(world.marks().is_empty(), "no client started");
    mode(0o700).expect("the file's mode");
    assert_eq!(world.attempt_over(&marks), Ending::Exited(0));
    assert_eq!(world.marks().len(), 1, "a start leaves its mark");
}

#[test]
fn four_numbers_alone_hold_a_failed_start() {
    let ending = |number| failed_start(io::Error::from_raw_os_error(number));
    let held = |number: &i32| ending(*number) == Ending::Held;
    assert_eq!((0..200).filter(held).collect::<Vec<_>>(), [11, 12, 23, 24]);
    for kind in [io::ErrorKind::WouldBlock, io::ErrorKind::OutOfMemory] {
        assert_eq!(failed_start(kind.into()), Ending::NotStarted, "{kind}");
    }
}

#[test]
fn a_held_start_beside_places_in_flight_leaves_the_last_place_to_the_call_behind_it() {
    let mut world = World::new("held-beside", Kills::Sent, &[]);
    world.client.path = world.client.home.join("done");
    let flights = world.places(LIVE_ATTEMPTS - 1);
    NEXT_START.set(Some(11));
    assert_eq!(world.attempt(), Ending::Held);
    assert_eq!(world.shown(), "Attempts { in_flight: 7, kept: 0 }");
    assert_eq!(world.attempt(), Ending::Exited(0), "the last place is free");
    drop(flights);
    assert_eq!(world.shown(), "Attempts { in_flight: 0, kept: 0 }");
}

struct Appending {
    panics: bool,
    ends: Option<(File, PathBuf)>,
    readings: Mutex<u32>,
    taken: Mutex<Vec<(Arc<Bytes>, usize)>>,
}

impl Clock for Appending {
    fn now(&self) -> Timestamp {
        *self.readings.lock().expect("no panic under the lock") += 1;
        let listed = BUFFERS.with_borrow(Vec::clone);
        let mut taken = self.taken.lock().expect("no panic under the lock");
        if listed.len() == 3 && taken.is_empty() {
            let len = |buffer: &Bytes| {
                buffer
                    .lock()
                    .expect("no panic under the lock")
                    .as_ref()
                    .expect("the attempt's buffer")
                    .len()
            };
            let own = |buffer: &Weak<Bytes>| buffer.upgrade().expect("the attempt's own");
            let held: Vec<_> = listed.iter().map(own).collect();
            seen(|| len(&held[1]) == 7 && len(&held[2]) == 16_385);
            taken.extend(held.into_iter().map(|buffer| {
                let read = len(&buffer);
                (buffer, read)
            }));
            drop(taken);
            assert!(!self.panics, "the case's clock breaks");
            if let Some((hold, home)) = &self.ends {
                let mut hold: &File = hold;
                hold.write_all(b"\n").expect("the hold takes a line");
                let pid = marks(home).remove(0);
                seen(|| !stands(&pid));
                return Timestamp::from_millis(1_000);
            }
        }
        let past = if listed.is_empty() { 0 } else { DEADLINE };
        Timestamp::from_millis(1_000 + past)
    }
}

impl Appending {
    fn emptied(&self, case: &str) {
        BUFFERS.take();
        let taken = self.taken.lock().expect("no panic under the lock");
        let read: Vec<_> = taken.iter().map(|(_, read)| *read).collect();
        assert_eq!(
            read,
            [0, 7, 16_385],
            "{case}: each buffer at the last reading"
        );
        assert!(
            taken
                .iter()
                .all(|(buffer, _)| buffer.lock().expect("no panic under the lock").is_none()),
            "{case}: an append's handle keeps no byte"
        );
    }
}

const WRITES: &str = r#"exec 3< hold
echo $$ >> pids
while read -r word; do :; done
echo answer
/bin/cat long >&2
read -r line <&3"#;

fn writes(world: &World) -> PathBuf {
    let long = world.client.home.join("long");
    fs::write(long, vec![b'e'; 200_000]).expect("a text past the pipe's buffer");
    world.script("writes", WRITES)
}

#[test]
fn an_attempt_with_no_answer_empties_each_buffer_under_a_handle_that_an_append_holds() {
    for (case, panics) in [("emptied", false), ("emptied-panic", true)] {
        let mut world = World::new(case, Kills::Sent, &[]);
        let (ends, taken) = (None, Mutex::default());
        let clock = Arc::new(Appending {
            panics,
            ends,
            readings: Mutex::default(),
            taken,
        });
        world.client.clock = clock.clone();
        world.client.path = writes(&world);
        BUFFERS.take();
        let attempt = || world.client.attempt("region-a", &model(), b"body\n").ending;
        let ending = catch_unwind(AssertUnwindSafe(attempt)).ok();
        assert_eq!(ending, (!panics).then_some(Ending::Killed), "{case}");
        clock.emptied(case);
        let pid = world.marks().remove(0);
        assert!(world.kept().is_empty(), "{case}: the child is collected");
        assert!(!stands(&pid), "{case}");
        seen(|| world.unfinished() == 0);
        drop(world.client.attempts.admit());
        assert_eq!(
            world.shown(),
            "Attempts { in_flight: 0, kept: 0 }",
            "{case}"
        );
    }
}

fn again(switch: &str, value: &Path, shell: &str, case: &str) {
    let ended = Command::new("/bin/sh")
        .args(["-c", shell])
        .arg(std::env::current_exe().expect("the test binary"))
        .arg(format!("attempts::tests::{case}"))
        .env(switch, value)
        .output()
        .expect("the case's own process");
    let shown = String::from_utf8_lossy(&ended.stdout);
    let passed = ended.status.success() && shown.contains("test result: ok. 1 passed");
    assert!(passed, "{:?}: {shown}", ended.status);
}

#[test]
fn an_attempt_whose_wait_fails_empties_each_buffer_under_a_handle_that_an_append_holds() {
    const IGNORED: &str = "TOD_MODEL_CLI_CHILD_SIGNAL_IGNORED";
    let case =
        "an_attempt_whose_wait_fails_empties_each_buffer_under_a_handle_that_an_append_holds";
    let Some(home) = std::env::var_os(IGNORED).map(PathBuf::from) else {
        let world = World::new("failed-wait", Kills::Sent, &[]);
        writes(&world);
        let ignored = r#"trap '' CHLD && exec "$0" --exact "$1""#;
        again(IGNORED, &world.client.home, ignored, case);
        let pid = world.marks().remove(0);
        assert!(!stands(&pid), "the host collected the child");
        return;
    };
    let hold = home.join("hold");
    let hold = File::options().read(true).write(true).open(hold);
    let hold = hold.expect("the case's pipe");
    let clock = Arc::new(Appending {
        panics: false,
        ends: Some((hold, home.clone())),
        readings: Mutex::default(),
        taken: Mutex::default(),
    });
    let client = ChildClient {
        path: home.join("writes"),
        home,
        deadline_ms: DEADLINE,
        clock: clock.clone(),
        attempts: Attempts::default(),
    };
    BUFFERS.take();
    let ending = client.attempt("region-a", &model(), b"body\n").ending;
    assert_eq!(ending, Ending::Killed, "a wait that fails gives no answer");
    let readings = *clock.readings.lock().expect("no panic under the lock");
    assert_eq!(readings, 2, "the attempt ends at its failed wait");
    clock.emptied(case);
    seen(|| {
        drop(client.attempts.admit());
        format!("{:?}", client.attempts) == "Attempts { in_flight: 0, kept: 0 }"
    });
}

#[test]
fn a_thread_that_reads_on_keeps_no_copy_of_the_bytes_that_its_attempt_let_go() {
    const LIMITED: &str = "TOD_MODEL_CLI_ONE_COPY";
    const MOST: usize = 144 << 20;
    if std::env::var_os(LIMITED).is_none() {
        let limited = r#"ulimit -c 0 && ulimit -v 262144 && exec "$0" --exact "$1""#;
        let case = "a_thread_that_reads_on_keeps_no_copy_of_the_bytes_that_its_attempt_let_go";
        again(LIMITED, Path::new(""), limited, case);
        return;
    }
    let part = vec![b'h'; 1 << 20];
    let (reader, mut writer) = io::pipe().expect("a pipe");
    let mut feed = || {
        for _ in 0..MOST / part.len() {
            writer.write_all(&part).expect("the thread reads on");
        }
    };
    let pipe = hold(reader, MOST).expect("a thread");
    let buffer = &pipe.bytes;
    let mut held = buffer.lock().expect("no panic under the lock");
    let bytes = held.as_mut().expect("the attempt's buffer");
    bytes.try_reserve_exact(MOST).expect("room for one copy");
    drop(held);
    feed();
    seen(|| {
        let bytes = buffer.lock().expect("no panic under the lock");
        bytes.as_ref().is_some_and(|bytes| bytes.len() == MOST)
    });
    let mut next = Vec::<u8>::new();
    assert!(next.try_reserve_exact(MOST).is_err());
    let thread = pipe.release();
    next.try_reserve_exact(MOST)
        .expect("release frees room for the next body while the reader waits");
    feed();
    drop(writer);
    assert!(thread.join().is_ok_and(|read| read.is_ok()));
    drop(next);
}

#[test]
fn a_reader_that_the_host_refuses_memory_ends_with_the_error() {
    const LIMITED: &str = "TOD_MODEL_CLI_READER_LIMITED";
    if std::env::var_os(LIMITED).is_none() {
        let limited = r#"ulimit -c 0 && ulimit -v 1048576 && exec "$0" --exact "$1""#;
        let case = "a_reader_that_the_host_refuses_memory_ends_with_the_error";
        again(LIMITED, Path::new(""), limited, case);
        return;
    }
    let (reader, mut writer) = io::pipe().expect("a pipe");
    let pipe = hold(reader, usize::MAX).expect("a thread");
    let buffer = BUFFERS
        .take()
        .remove(0)
        .upgrade()
        .expect("the attempt's own");
    *buffer.lock().expect("no panic under the lock") = Some(vec![0; 512 << 20]);
    drop(buffer);
    writer.write_all(b"r").expect("the pipe takes the byte");
    drop(writer);
    let read = pipe.join().expect("no panic of the thread");
    let read = read.map(|held| held.len()).map_err(|error| error.kind());
    assert_eq!(read, Err(io::ErrorKind::OutOfMemory));
}
