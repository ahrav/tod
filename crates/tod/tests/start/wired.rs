use std::fs::File;
use std::io::{self, Cursor, Sink};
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
use crate::peer::{self, GRACE, Part, guarded};
use crate::peer_loop::{NO_FIFO, QUIET, Sessions, VARIABLE};
use crate::world::{Wired, World};

const LABEL: &str = "session";
const SEED: u64 = 0;
const MOST: u32 = 64;
const BODIES: [&str; 3] = ["one", "and two", "and then three"];

fn launch(sessions: &Sessions, task: TaskId) -> Launch {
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
    policy: ProviderPolicy,
    costs: u64,
}

impl Case {
    fn new(name: &str, first: impl FnOnce(&Sessions, TaskId) -> Launch) -> Self {
        let mut world = World::new(SEED, &[LABEL.to_owned()]);
        let (model, rules) = (&world.policy.model, &world.policy.instructions);
        let policy = ProviderPolicy::new(model.clone(), rules.clone(), MOST);
        world.provider = Some(policy.clone());
        let stand_in = InMemoryModelAccess::new(SEED);
        let (mut acts, mut costs) = (Vec::new(), 0);
        for (draw, body) in (0..).zip(BODIES) {
            let id = CorrelationId::mint(Timestamp::from_millis(1), draw);
            let request = ProviderRequest {
                body: body.as_bytes(),
                model: &policy.model,
                max_output: policy.max_output,
            };
            let answer = stand_in.forward(id.expect("an id"), &request);
            let answer = answer.expect("an answer");
            costs += answer.cost.billionths();
            acts.push(Act::Post {
                body: body.to_owned(),
                answer: answer.output.escape_ascii().to_string(),
            });
        }
        acts.push(Act::Result(QUIET.to_owned()));
        acts.push(Act::End("end_turn".to_owned()));
        let sessions = Sessions::new(name, &acts);
        let task = world.tasks[0].1;
        let wired = Wired::new(world, first(&sessions, task));
        Self {
            wired,
            sessions,
            task,
            policy,
            costs,
        }
    }

    fn ended(&mut self) -> (EndCause, usize) {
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

    fn finished_by_a_fresh_session(&mut self) {
        self.wired.world.expire(self.task);
        let launch = launch(&self.sessions, self.task);
        self.wired.runner.set_launch(launch);
        assert_eq!(self.ended(), (EndCause::Finished, 4));
    }

    fn kill_in_call(&self, at: usize, named: fn(&Report) -> (u32, u64)) -> Arc<AtomicUsize> {
        let (calls, kills) = (AtomicUsize::new(0), Arc::new(AtomicUsize::new(0)));
        let (place, killed) = (place(&self.sessions, self.task), Arc::clone(&kills));
        let hook = move || {
            if calls.fetch_add(1, Ordering::SeqCst) + 1 == at {
                let (pid, started) = named(&agent::read_report(&place));
                if !Identity::at(pid, started).gone() {
                    kill9(pid);
                    killed.fetch_add(1, Ordering::SeqCst);
                }
            }
        };
        let stand_in = self.wired.world.ports.model_access();
        stand_in.on_call(Box::new(hook));
        kills
    }

    fn entries(&self) -> Vec<TraceEntry> {
        let rows = self.wired.world.rows(RecordKind::TraceEntry).into_iter();
        let entries = rows.filter_map(|row| match row {
            Record::TraceEntry(entry) if entry.task == self.task => Some(entry),
            _ => None,
        });
        entries.collect()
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
        let costs = self
            .entries()
            .into_iter()
            .map(|entry| entry.cost.billionths());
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

    fn end((): ()) -> io::Result<()> {
        peer::kill9_self();
        Ok(())
    }
}

pub fn part(_: &str, _: u64) -> Part {
    Part::Host(Box::new(|| {
        let output = File::options().write(true).open("/dev/fd/3");
        let output = output.expect("the run's pipe at descriptor 3");
        let host = session_peer::host::over(io::stdin(), output);
        session_peer::run(host, Some(KilledAheadOfItsStep));
    }))
}

#[test]
fn one_session_takes_its_task_from_the_wake_to_done_through_every_process() {
    guarded("the session", || {
        let held = tod::descriptors::inherited().expect("the descriptor table");
        let mut case = Case::new("wired-done", launch);
        assert_eq!(case.ended(), (EndCause::Finished, 4));
        case.assert_records(1, &BODIES);
        let world = &case.wired.world;
        for sent in world.ports.model_access().forwards() {
            let policy = (&case.policy.model, case.policy.max_output);
            assert_eq!((&sent.model, sent.max_output), policy);
        }
        let worker = WorkerId::mint(Timestamp::from_millis(1), 1).expect("an id");
        let kernel = Kernel::new(world.host_ports(), worker);
        let of = |label: TraceLabel| {
            let entries = case.entries().into_iter();
            entries.filter(move |entry| entry.kind == label.kind())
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
        let report = agent::read_report(&place(&case.sessions, case.task));
        agent::judge_descriptors(&report, &held, Path::new(NO_FIFO));
        case.finish();
    });
}

#[test]
fn a_fresh_session_finishes_behind_a_kill_of_the_peer_inside_a_call() {
    guarded("the sessions", || {
        let mut case = Case::new("wired-peer", launch);
        let kills = case.kill_in_call(2, |report| report.grandparent);
        let armed = case.ended();
        let admitted = [(EndCause::AnswerFailed, 2), (EndCause::PeerGone, 3)];
        assert!(admitted.contains(&armed), "{armed:?}");
        case.finished_by_a_fresh_session();
        assert_eq!(kills.load(Ordering::SeqCst), 1);
        let [one, two, three] = BODIES;
        case.assert_records(2, &[one, two, one, two, three]);
        case.finish();
    });
}

#[test]
fn a_fresh_session_finishes_behind_a_kill_of_the_link_inside_a_call() {
    guarded("the sessions", || {
        let mut case = Case::new("wired-link", launch);
        let kills = case.kill_in_call(1, |report| report.parent);
        assert_eq!(case.ended(), (EndCause::PeerGone, 2));
        case.finished_by_a_fresh_session();
        assert_eq!(kills.load(Ordering::SeqCst), 1);
        let [one, two, three] = BODIES;
        case.assert_records(2, &[one, one, two, three]);
        case.finish();
    });
}

#[test]
fn a_fresh_session_finishes_behind_a_kill_of_the_peer_ahead_of_its_step() {
    guarded("the sessions", || {
        let role = |_: &Sessions, _| peer::launch(PART, "killed-ahead-of-its-step", SEED, GRACE);
        let mut case = Case::new("wired-step", role);
        assert_eq!(case.ended(), (EndCause::PeerGone, 4));
        case.finished_by_a_fresh_session();
        case.assert_records(2, &[BODIES, BODIES].concat());
        case.finish();
    });
}
