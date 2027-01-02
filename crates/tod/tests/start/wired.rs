use std::collections::BTreeSet;
use std::fs::File;
use std::io::{self, Cursor, Sink};
use std::os::fd::AsFd;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use tod::link::{TurnEnd, write_call, write_end};
use tod::peer::{self as session_peer, Hosting};
use tod_core::ports::model_access::{InMemoryModelAccess, ModelAccess, ProviderRequest};
use tod_core::ports::record_store::{Record, RecordKind};
use tod_core::records::{CorrelationId, Cost, Key, Spend, TaskId, Timestamp, TraceEntry, WorkerId};
use tod_core::trace::TraceLabel;
use tod_core::verbs::ProviderPolicy;
use tod_kernel::{EndCause, Kernel, PassKind};
use tod_runner_child::Launch;

use crate::PART;
use crate::agent::{self, Act, Report};
use crate::peer::identity::Identity;
use crate::peer::{self, GRACE, Part};
use crate::peer_loop::{NO_FIFO, QUIET, Sessions, VARIABLE};
use crate::world::{Wired, World};

const LABEL: &str = "session";
const SEED: u64 = 0;
const MOST: u32 = 64;
const BODIES: [&str; 3] = ["one", "and two", "and then three"];

fn launch(sessions: &mut Sessions, task: TaskId) -> Launch {
    let words = sessions.words(task).into_iter();
    let launch = Launch::new(env!("CARGO_BIN_EXE_tod")).env(VARIABLE, "1");
    words.fold(launch, Launch::arg)
}

fn place(sessions: &Sessions, task: TaskId) -> PathBuf {
    sessions.settings.working.join(task.to_string())
}

struct Case {
    wired: Wired,
    sessions: Sessions,
    task: TaskId,
    costs: u64,
}

impl Case {
    fn new(name: &str, first: impl FnOnce(&mut Sessions, TaskId) -> Launch) -> Self {
        let mut world = World::new(SEED, &[LABEL.to_owned()]);
        let (model, rules) = (&world.policy.model, &world.policy.instructions);
        world.provider = Some(ProviderPolicy::new(model.clone(), rules.clone(), MOST));
        let stand_in = InMemoryModelAccess::new(SEED);
        let (mut acts, mut costs) = (Vec::new(), 0);
        for (draw, body) in (0..).zip(BODIES) {
            let id = CorrelationId::mint(Timestamp::from_millis(1), draw);
            let request = ProviderRequest {
                body: body.as_bytes(),
                model: &world.policy.model,
                max_output: MOST,
            };
            let answer = stand_in.forward(id.expect("an id"), &request);
            let answer = answer.expect("an answer");
            costs += answer.cost.billionths();
            acts.push(Act::PostBytes {
                body: body.to_owned(),
                answer: answer.output,
            });
        }
        acts.push(Act::Result(QUIET.to_owned()));
        acts.push(Act::End("end_turn".to_owned()));
        let mut sessions = Sessions::new(name, &acts);
        let task = world.tasks[0].1;
        let wired = Wired::new(world, first(&mut sessions, task));
        Self {
            wired,
            sessions,
            task,
            costs,
        }
    }

    fn run_to_its_end(&mut self) -> (EndCause, usize) {
        let mut relayed = 0;
        let did = self.wired.drive(|_, did| {
            relayed += usize::from(matches!(did, PassKind::Relayed(_)));
            matches!(did, PassKind::Ended(_))
        });
        let PassKind::Ended(cause) = did else {
            unreachable!("the drive stops at an end alone");
        };
        (cause, relayed)
    }

    fn finished_by_a_fresh_session(mut self, forwarded: &[&str]) {
        self.wired.world.expire(self.task);
        let fresh = launch(&mut self.sessions, self.task);
        self.wired.runner.set_launch(fresh);
        assert_eq!(self.run_to_its_end(), (EndCause::Finished, 4));
        self.assert_records(2, forwarded);
        self.finish();
    }

    fn kill_in_call(
        &self,
        at: usize,
        named: fn(&Report) -> (u32, u64),
        depth: usize,
        behind: impl Fn() + Send + Sync + 'static,
    ) -> Arc<AtomicUsize> {
        let kills = Arc::new(AtomicUsize::new(0));
        let (calls, counted) = (AtomicUsize::new(0), Arc::clone(&kills));
        let working = place(&self.sessions, self.task);
        let hook = move || {
            if calls.fetch_add(1, Ordering::SeqCst) + 1 == at {
                let (pid, started) = named(&agent::read_report(&working));
                if !Identity::at(pid, started).gone() {
                    let parent = |pid| peer::stat(pid).map(|(_, parent, _)| parent);
                    let line = std::iter::successors(Some(pid), |pid| parent(*pid));
                    let above = line.take(depth + 1).last();
                    assert_eq!(above, Some(std::process::id()), "{pid} at depth {depth}");
                    kill9(pid);
                    counted.fetch_add(1, Ordering::SeqCst);
                    behind();
                }
            }
        };
        let stand_in = self.wired.world.ports.model_access();
        stand_in.on_call(Box::new(hook));
        kills
    }

    fn entries(&self) -> impl Iterator<Item = TraceEntry> {
        let rows = self.wired.world.rows(RecordKind::TraceEntry).into_iter();
        rows.filter_map(move |row| match row {
            Record::TraceEntry(entry) if entry.task == self.task => Some(entry),
            _ => None,
        })
    }

    fn spend(&self) -> Spend {
        let world = &self.wired.world;
        match world.row(&Key::Spend(world.scope)) {
            Some(Record::Spend(spend)) => spend,
            other => panic!("{other:?} under the scope's spend key"),
        }
    }

    fn assert_records(&self, runs: u64, forwarded: &[&str]) {
        let outcome = self.wired.world.outcome();
        let done = &outcome[&format!("{LABEL} task")];
        assert_eq!(done, "Done exposed true read_private false");
        assert_eq!(outcome[&format!("{LABEL} event goal")], "Handled");
        assert_eq!(self.wired.tally.requests["commit_step"], 1);
        assert_eq!(self.wired.starts, runs, "the runs started");
        let forwards = self.wired.world.ports.model_access().forwards();
        let bodies = forwards.iter().map(|sent| sent.body.as_slice());
        let bodies: Vec<&[u8]> = bodies.collect();
        let expected: Vec<&[u8]> = forwarded.iter().map(|body| body.as_bytes()).collect();
        assert_eq!(bodies, expected, "the bodies the provider read");
        let costs = self.entries().map(|entry| entry.cost.billionths());
        assert_eq!(costs.sum::<u64>(), self.spend().settled.billionths());
    }

    fn finish(self) {
        drop(self.wired);
        self.sessions.finish();
    }
}

fn kill9(pid: u32) {
    let pid = libc::pid_t::try_from(pid).expect("a process id");
    // SAFETY: `kill` takes two integers and touches no memory of this process.
    let sent = unsafe { libc::kill(pid, libc::SIGKILL) };
    assert_eq!(sent, 0, "signal 9 reaches the process {pid}");
}

struct KilledAheadOfItsStep;

impl Hosting for KilledAheadOfItsStep {
    type Input = Sink;
    type Output = Cursor<Vec<u8>>;
    type Child = ();

    fn start(self) -> io::Result<(Sink, Cursor<Vec<u8>>, ())> {
        let mut frames = Vec::new();
        for body in BODIES {
            write_call(&mut frames, body.as_bytes())?;
        }
        write_end(&mut frames, TurnEnd::EndTurn, QUIET.as_bytes())?;
        Ok((io::sink(), Cursor::new(frames), ()))
    }

    fn end((): ()) -> io::Result<bool> {
        peer::kill9_self();
        Ok(true)
    }
}

pub fn part(_: &str, _: u64) -> Part {
    Part::Host(Box::new(|| {
        let output = File::options().write(true).open("/dev/fd/3");
        let output = output.expect("the run's pipe at descriptor 3");
        let input = io::stdin().as_fd().try_clone_to_owned();
        let input = File::from(input.expect("the run's input"));
        let host = session_peer::host::over(input, output);
        session_peer::run(host, Some(KilledAheadOfItsStep));
    }))
}

#[test]
#[cfg_attr(not(feature = "test-no-unit"), ignore = "needs feature test-no-unit")]
fn one_session_takes_its_task_from_the_wake_to_done_through_every_process() {
    let held = tod::descriptors::inherited().expect("the descriptor table");
    let mut case = Case::new("wired-done", |sessions, task| {
        sessions.settings.program[2].insert_str(0, "/bin/ls -l /proc/$$/fd >table; ");
        launch(sessions, task)
    });
    assert_eq!(case.run_to_its_end(), (EndCause::Finished, 4));
    case.assert_records(1, &BODIES);
    let world = &case.wired.world;
    let worker = WorkerId::mint(Timestamp::from_millis(1), 1).expect("an id");
    let kernel = Kernel::new(world.host_ports(), worker);
    let of = |label: TraceLabel| {
        case.entries()
            .filter(move |entry| entry.kind == label.kind())
    };
    let mut bodies: Vec<Vec<u8>> = of(TraceLabel::Request)
        .map(|entry| kernel.rebuild_prompt(entry.id).expect("a stored body"))
        .map(|body| body.bytes().to_vec())
        .collect();
    bodies.sort_by_key(Vec::len);
    assert_eq!(bodies, BODIES.map(|body| body.as_bytes().to_vec()));
    assert_eq!(of(TraceLabel::Output).count(), BODIES.len());
    let spend = case.spend();
    assert_eq!(spend.settled, Cost::from_billionths(case.costs));
    assert_eq!(spend.holds, [], "no hold stands");
    let working = place(&case.sessions, case.task);
    assert_shell_table(&working, &held);
    let report = agent::read_report(&working);
    agent::judge_descriptors(&report, &held, Path::new(NO_FIFO));
    case.finish();
}

#[test]
#[cfg_attr(not(feature = "test-no-unit"), ignore = "needs feature test-no-unit")]
fn a_fresh_session_finishes_behind_a_kill_of_the_peer_inside_a_call() {
    let mut case = Case::new("wired-peer", launch);
    let kills = case.kill_in_call(2, |report| report.grandparent, 1, || {});
    let armed = case.run_to_its_end();
    let admitted = [(EndCause::AnswerFailed, 2), (EndCause::PeerGone, 3)];
    assert!(admitted.contains(&armed), "{armed:?}");
    let [one, two, three] = BODIES;
    case.finished_by_a_fresh_session(&[one, two, one, two, three]);
    assert_eq!(kills.load(Ordering::SeqCst), 1);
}

#[test]
#[cfg_attr(not(feature = "test-no-unit"), ignore = "needs feature test-no-unit")]
fn a_fresh_session_finishes_behind_a_kill_of_the_link_inside_a_call() {
    let mut case = Case::new("wired-link", launch);
    let ready = Arc::new(AtomicUsize::new(0));
    let calls = Arc::clone(&ready);
    let counts = move || _ = calls.fetch_add(1, Ordering::SeqCst);
    case.wired.runner.on_ready(counts);
    // The runner is ready at each of two requests and at the run's end, so the call is answered behind that end.
    let ended = move || {
        while ready.load(Ordering::SeqCst) < 3 {
            std::thread::yield_now();
        }
    };
    let kills = case.kill_in_call(1, |report| report.parent, 2, ended);
    assert_eq!(case.run_to_its_end(), (EndCause::AnswerFailed, 1));
    let [one, two, three] = BODIES;
    case.finished_by_a_fresh_session(&[one, one, two, three]);
    assert_eq!(kills.load(Ordering::SeqCst), 1);
}

#[test]
#[cfg_attr(not(feature = "test-no-unit"), ignore = "needs feature test-no-unit")]
fn a_fresh_session_finishes_behind_a_kill_of_the_peer_ahead_of_its_step() {
    let role = |_: &mut Sessions, _| peer::launch(PART, "killed-ahead-of-its-step", SEED, GRACE);
    let mut case = Case::new("wired-step", role);
    assert_eq!(case.run_to_its_end(), (EndCause::PeerGone, 4));
    case.finished_by_a_fresh_session(&[BODIES, BODIES].concat());
}

fn assert_shell_table(working: &Path, held: &[u32]) {
    let table = working.join("table");
    let table = std::fs::read_to_string(table).expect("the shell's descriptor table");
    let (mut streams, mut pipes) = (Vec::new(), BTreeSet::new());
    for (entry, target) in table.lines().filter_map(|line| line.split_once(" -> ")) {
        let number = entry.rsplit(' ').next().expect("a descriptor's name");
        let number: u32 = number.parse().expect("a descriptor's number");
        let own = std::fs::read_link(format!("/proc/self/fd/{number}"));
        let expected = match number {
            0..=2 => target.starts_with("pipe:"),
            _ => held.contains(&number) && own.is_ok_and(|own| own == Path::new(target)),
        };
        assert!(expected, "descriptor {number} of the shell is {target}");
        streams.push(number);
        pipes.extend((number <= 2).then_some(target));
    }
    streams.sort_unstable();
    streams.truncate(3);
    assert_eq!(streams, [0, 1, 2], "{table}");
    assert_eq!(pipes.len(), 3, "each stream is a pipe of its own: {table}");
}
