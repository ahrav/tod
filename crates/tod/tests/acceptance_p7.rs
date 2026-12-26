#[path = "p7/draws.rs"]
mod draws;
#[path = "p7/hosting.rs"]
mod hosting;
#[path = "p7/jobs.rs"]
mod jobs;
#[path = "p7/peer.rs"]
mod peer;
#[path = "../../tod-kernel/tests/support/seed.rs"]
#[allow(dead_code, reason = "the cases use a part of the mounted seed support")]
mod seed;
#[path = "p7/sweep.rs"]
mod sweep;
#[path = "p7/world.rs"]
mod world;

use tod::triage::route::{Routed, route};
use tod_core::ports::failure_bundles::finding;
use tod_core::records::{DeliveryKey, Serves};

use seed::Stream;

const LETTERS: &[u8] = b"abcdefghijklmnopqrstuvwxyz0123456789";
const BUILD: &[u8] = b"abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789._-";
const INVARIANT: &[u8] = b"abcdefghijklmnopqrstuvwxyz \"\"\\\\<<";
const OTHER_FEEDS: [&str; 6] = ["issue", "pull", "ticket", "alarm", "review", "oncall"];

struct Delivery {
    key: DeliveryKey,
    body: String,
    /// `Some` for the two deliveries that reach a run.
    serves: Option<Serves>,
}

impl Delivery {
    fn routed(&self, at: &str) -> Routed {
        let routed = route(self.body.as_bytes());
        routed.unwrap_or_else(|| panic!("{at}: no route: {}", self.body))
    }
}

fn text(stream: &mut Stream, letters: &[u8], low: u64, high: u64) -> String {
    let len = stream.between(low, high);
    let drawn = (0..len).map(|_| char::from(letters[stream.index(letters.len())]));
    drawn.collect()
}

fn quoted(text: &str) -> String {
    format!("\"{}\"", text.replace('\\', "\\\\").replace('"', "\\\""))
}

fn draw(stream: &mut Stream) -> Vec<Delivery> {
    let build = text(stream, LETTERS, 1, 1) + &text(stream, BUILD, 0, 31);
    let seed = stream.draw();
    let invariant = text(stream, INVARIANT, 1, 32);
    let artifacts: Vec<_> = (0..stream.between(0, 3))
        .map(|_| quoted(&text(stream, BUILD, 1, 32)))
        .collect();
    let bundle = format!(
        r#"{{"build":{},"seed":{seed},"invariant":{},"artifacts":[{}]}}"#,
        quoted(&build),
        quoted(&invariant),
        artifacts.join(",")
    );
    let found = Serves::Finding(finding(&build, seed, &invariant).unwrap());
    let unrelated = format!(r#"{{"title":{}}}"#, quoted(&text(stream, INVARIANT, 0, 32)));
    let mut rows = vec![
        ("dst", bundle.as_str(), Some(found)),
        ("dst", "null", Some(Serves::Goal)),
        ("dst", &unrelated, None),
        ("issue", &bundle, None),
    ];
    rows.extend(OTHER_FEEDS.map(|feed| (feed, unrelated.as_str(), None)));
    stream.shuffle(&mut rows);
    let base = stream.draw();
    let deliveries = rows
        .into_iter()
        .enumerate()
        .map(|(nth, (feed, body, serves))| {
            let key = format!("{base:x}-{nth}");
            let body = format!(r#"{{"v":1,"feed":"{feed}","id":"{key}","body":{body}}}"#);
            let key = DeliveryKey::new(&key).unwrap();
            Delivery { key, body, serves }
        });
    deliveries.collect()
}

fn sorted<T: Ord>(items: impl IntoIterator<Item = T>) -> Vec<T> {
    let mut items: Vec<T> = items.into_iter().collect();
    items.sort();
    items
}

mod acceptance {
    mod p7 {
        mod route {
            use tod_core::records::{EventStatus, TaskId};

            use crate::seed::{Stream, tod_seed};
            use crate::world::{Home, World};
            use crate::{Delivery, draw, sorted};

            #[test]
            fn only_a_bundle_or_an_empty_delivery_reaches_a_run() {
                let seed = tod_seed();
                let at = format!("TOD_SEED={seed}");
                let case = "only_a_bundle_or_an_empty_delivery_reaches_a_run";
                let mut stream = Stream::new(seed, case);
                let deliveries = draw(&mut stream);
                let (mut world, mut control) =
                    (World::new(stream.draw()), World::new(stream.draw()));
                let stored = |world: &World, home: &Home, delivery: &Delivery| {
                    let event = world.event(home, &delivery.key);
                    event.unwrap_or_else(|| panic!("{at}: no event of {}", delivery.body))
                };

                for delivery in &deliveries {
                    world.push(delivery.routed(&at));
                }
                world.take_in_held();
                world.step_to_idle();
                let mut bound = Vec::new();
                for delivery in &deliveries {
                    let body = &delivery.body;
                    let home = if delivery.serves.is_some() {
                        &world.triage
                    } else {
                        &world.held
                    };
                    let event = stored(&world, home, delivery);
                    assert_eq!(event.compartment, home.compartment, "{at}: {body}");
                    if let Some(serves) = delivery.serves {
                        let task = event
                            .task
                            .unwrap_or_else(|| panic!("{at}: no task of {body}"));
                        bound.push((task, serves));
                    } else {
                        let held = (event.status, event.task);
                        assert_eq!(held, (EventStatus::Pending, None), "{at}: {body}");
                    }
                }
                let bound = sorted(bound);
                let tasks = world.tasks().into_iter().map(|task| (task.id, task.serves));
                assert_eq!(
                    sorted(tasks),
                    bound,
                    "{at}: a task a delivery of the triage source"
                );
                let runs = bound.iter().map(|(task, _)| *task);
                assert_eq!(
                    sorted(world.run_tasks()),
                    sorted(runs),
                    "{at}: a run a task"
                );

                for delivery in &deliveries {
                    control.push_to(&control.triage, delivery.routed(&at).arrival);
                }
                control.step_to_idle();
                let bound: Vec<TaskId> = sorted(deliveries.iter().map(|delivery| {
                    let task = stored(&control, &control.triage, delivery).task;
                    task.unwrap_or_else(|| panic!("{at}: no task of {}", delivery.body))
                }));
                let tasks = control.tasks().into_iter().map(|task| task.id);
                assert_eq!(sorted(tasks), bound, "{at}: a task a delivery");
                assert_eq!(sorted(control.run_tasks()), bound, "{at}: a run a delivery");
            }
        }

        mod report {
            use tod_core::records::{
                EffectKind, EventId, EventStatus, OperationId, OperationState, Serves, TaskId,
                TaskState,
            };

            use crate::draws::{Drawn, Failure};
            use crate::route;
            use crate::seed::{Stream, tod_seed};
            use crate::world::{World, private_destination};

            struct Case {
                at: String,
                world: World,
                posted: Vec<Vec<u8>>,
                judged: usize,
            }

            struct Report {
                id: OperationId,
                task: TaskId,
            }

            fn started(name: &str) -> (Case, Stream) {
                let seed = tod_seed();
                let mut stream = Stream::new(seed, name);
                let case = Case {
                    at: format!("TOD_SEED={seed}"),
                    world: World::new(stream.draw()),
                    posted: Vec::new(),
                    judged: 0,
                };
                (case, stream)
            }

            impl Case {
                fn id(&self, serves: Serves, task: TaskId, kind: &str) -> OperationId {
                    let kind = EffectKind::new(kind).expect("a label");
                    let home = self.world.triage.compartment;
                    OperationId::derive(home, task, serves, &kind, &private_destination())
                }

                #[track_caller]
                fn ends(
                    &mut self,
                    drawn: &Drawn,
                    kind: impl Fn(TaskId) -> String,
                    payload: impl Fn(EventId) -> String,
                ) -> Report {
                    let at = format!("{}: {}", self.at, drawn.envelope);
                    let (before, script) = (self.world.run_tasks().len(), drawn.script.clone());
                    let bodies = script.iter().flat_map(|script| script.bodies.clone());
                    self.posted.extend(bodies);
                    self.judged += 1;
                    self.world.host(script);
                    let routed = route(drawn.envelope.as_bytes()).expect("a route");
                    let key = routed.arrival.key().clone();
                    self.world.push(routed);
                    self.world.step_to_idle();

                    let world = &self.world;
                    let event = world.event(&world.triage, &key).expect("a stored event");
                    assert_eq!(event.status, EventStatus::Handled, "{at}");
                    let task = event.task.expect("a bound event");
                    let row = world.tasks().into_iter().find(|row| row.id == task);
                    assert_eq!(row.map(|row| row.state), Some(TaskState::Done), "{at}");
                    assert_eq!(world.run_tasks()[before..], [task], "{at}: one run");
                    let (rows, writes) = (world.operations(), world.writes());
                    assert_eq!(rows.len(), self.judged, "{at}: one row a delivery");
                    assert_eq!(writes.len(), self.judged, "{at}: one write a delivery");
                    let own: Vec<_> = rows.iter().filter(|row| row.task == task).collect();
                    let id = self.id(drawn.serves(), task, &kind(task));
                    assert_eq!(own.len(), 1, "{at}: {own:?}");
                    assert_eq!(
                        (own[0].id, own[0].state),
                        (id, OperationState::Confirmed),
                        "{at}"
                    );
                    assert_eq!(own[0].destination, private_destination(), "{at}");
                    let write = writes.iter().find(|write| write.operation_id() == id);
                    let written = write.expect("the write of the operation").payload();
                    let written = String::from_utf8(written.to_vec()).expect("a text");
                    assert_eq!(written, payload(event.id), "{at}");
                    assert_eq!(world.posted(), self.posted, "{at}: each body once");
                    Report { id, task }
                }

                #[track_caller]
                fn reports(&mut self, drawn: &Drawn) -> Report {
                    self.ends(drawn, |_| "report".into(), |event| drawn.report(event))
                }

                #[track_caller]
                fn repeats(&mut self, drawn: &Drawn, report: &Report) {
                    let repeat = |event| drawn.repeat(event, report.id);
                    self.ends(drawn, |task| format!("verdict.{task}"), repeat);
                }

                #[track_caller]
                fn is_quiet(&mut self, drawn: &Drawn, ground: &str) {
                    let quiet = |event| drawn.quiet(event, ground);
                    self.ends(drawn, |task| format!("verdict.{task}"), quiet);
                }

                #[track_caller]
                fn unrelated(&mut self, drawn: &[Drawn]) {
                    for drawn in drawn {
                        if drawn.cause.is_some() {
                            self.reports(drawn);
                        } else {
                            self.is_quiet(drawn, "judged");
                        }
                    }
                }

                #[track_caller]
                fn still_names_its_task(&self, report: &Report) {
                    let rows = self.world.operations();
                    let row = rows.iter().find(|row| row.id == report.id);
                    assert_eq!(row.map(|row| row.task), Some(report.task), "{}", self.at);
                }
            }

            #[test]
            fn a_new_failure_ends_in_one_private_report() {
                let (mut case, mut draw) = started("a_new_failure_ends_in_one_private_report");
                let failure = Failure::draw(&mut draw);
                let ahead = Drawn::unrelated(&mut draw);
                let new = Drawn::said_new(&mut draw, &failure);
                let behind = Drawn::unrelated(&mut draw);
                case.unrelated(&ahead);
                case.reports(&new);
                case.unrelated(&behind);
            }

            #[test]
            fn a_known_failure_ends_repeat_with_no_second_report() {
                let name = "a_known_failure_ends_repeat_with_no_second_report";
                let (mut case, mut draw) = started(name);
                let failure = Failure::draw(&mut draw);
                let new = Drawn::said_new(&mut draw, &failure);
                let between = [Drawn::unrelated(&mut draw), Drawn::unrelated(&mut draw)];
                let other = failure.with_another_artifact(&mut draw);
                let second = Drawn::of(&mut draw, Some(&other));
                let third = Drawn::of(&mut draw, Some(&failure));
                let report = case.reports(&new);
                case.unrelated(&between[0]);
                case.repeats(&second, &report);
                case.unrelated(&between[1]);
                case.repeats(&third, &report);
                case.still_names_its_task(&report);
            }

            #[test]
            fn a_near_miss_ends_quiet_with_no_report() {
                let (mut case, mut draw) = started("a_near_miss_ends_quiet_with_no_report");
                let failure = Failure::draw(&mut draw);
                let between = [Drawn::unrelated(&mut draw), Drawn::unrelated(&mut draw)];
                let empty = Drawn::of(&mut draw, None);
                let quiet = Drawn::said_quiet(&mut draw, &failure);
                let new = Drawn::said_new(&mut draw, &failure);
                case.unrelated(&between[0]);
                case.is_quiet(&empty, "empty");
                case.is_quiet(&quiet, "judged");
                case.unrelated(&between[1]);
                case.reports(&new);
            }

            #[test]
            fn a_changed_build_is_reported_and_its_near_miss_is_a_repeat() {
                let name = "a_changed_build_is_reported_and_its_near_miss_is_a_repeat";
                let (mut case, mut draw) = started(name);
                let failure = Failure::draw(&mut draw);
                let new = Drawn::said_new(&mut draw, &failure);
                let between = Drawn::unrelated(&mut draw);
                let changed = Drawn::said_new(&mut draw, &failure.at_another_build());
                let other = failure.with_another_artifact(&mut draw);
                let near = Drawn::of(&mut draw, Some(&other));
                let report = case.reports(&new);
                case.unrelated(&between);
                case.reports(&changed);
                case.repeats(&near, &report);
            }
        }

        mod replay {
            use tod::peer::Ended;
            use tod_core::records::{
                CorrelationId, EffectKind, EventId, EventStatus, OperationId, OperationState,
                TaskId, TaskState, Timestamp, Trigger, WaitState,
            };
            use tod_kernel::{EndCause, PassKind, RequestKind};

            use crate::draws::{Drawn, Failure};
            use crate::jobs::Submit;
            use crate::route;
            use crate::seed::{Stream, tod_seed};
            use crate::sweep::{Outcome, Run};
            use crate::world::{World, private_destination};

            struct Case {
                at: String,
                world: World,
            }

            struct Parked {
                task: TaskId,
                event: EventId,
                job: CorrelationId,
            }

            fn started(name: &str) -> (Case, Stream) {
                let seed = tod_seed();
                let mut stream = Stream::new(seed, name);
                let mut world = World::new(stream.draw());
                world.hire();
                let at = format!("TOD_SEED={seed}");
                (Case { at, world }, stream)
            }

            fn idle(pass: &PassKind) -> bool {
                *pass == PassKind::Idle
            }

            fn ended(pass: &PassKind) -> bool {
                matches!(pass, PassKind::Ended(_))
            }

            impl Case {
                fn unrelated(&mut self, stream: &mut Stream) {
                    for drawn in Drawn::unrelated(stream) {
                        self.world.host(drawn.script.clone());
                        self.push(&drawn);
                        self.world.step_to_idle();
                    }
                }

                fn push(&self, drawn: &Drawn) {
                    let routed = route(drawn.envelope.as_bytes()).expect("a route");
                    self.world.push(routed);
                }

                #[track_caller]
                fn stored(&self, key: &str) -> tod_core::records::Event {
                    let key = tod_core::records::DeliveryKey::new(key).expect("a key");
                    let event = self.world.event(&self.world.triage, &key);
                    event.unwrap_or_else(|| panic!("{}: no event of {key:?}", self.at))
                }

                #[track_caller]
                fn asks_a_replay(&mut self, drawn: &Drawn, ends: Ended) -> Parked {
                    self.world.host_replays(drawn.script(), Some(ends));
                    self.push(drawn);
                    let relayed = |pass: &PassKind| matches!(pass, PassKind::Relayed(turn) if turn.request == RequestKind::RunTool);
                    self.world.step_until(relayed);
                    let event = self.stored(&drawn.key);
                    let task = event.task.expect("a bound event");
                    let waits = self.world.waits(task);
                    let [(wait, _)] = &waits[..] else {
                        panic!("{}: one wait: {waits:?}", self.at)
                    };
                    assert_eq!(wait.state, WaitState::Open, "{}", self.at);
                    let (job, event) = (wait.correlation_id, event.id);
                    self.submitted_once(drawn, job);
                    Parked { task, event, job }
                }

                #[track_caller]
                fn parks(&mut self, drawn: &Drawn) -> Parked {
                    let parked = self.asks_a_replay(drawn, Ended::Stepped);
                    let passes = self.world.step_until(ended);
                    let parks = PassKind::Ended(EndCause::Parked);
                    assert_eq!(passes.last(), Some(&parks), "{}", self.at);
                    let event = self.stored(&drawn.key);
                    assert_eq!(event.status, EventStatus::Pending, "{}", self.at);
                    self.world.step_until(idle);
                    parked
                }

                #[track_caller]
                fn submitted_once(&self, drawn: &Drawn, job: CorrelationId) {
                    let (command, wait) = (drawn.command(), Some(WaitState::Open));
                    let reached = true;
                    let once = [Submit {
                        job,
                        command,
                        wait,
                        reached,
                    }];
                    assert_eq!(self.world.submits(), once, "{}", self.at);
                }

                /// The task's one operation is its confirmed report, and the write under it holds `payload`.
                #[track_caller]
                fn reported(&self, drawn: &Drawn, parked: &Parked, payload: &str) -> OperationId {
                    let id = self.id(drawn, parked.task, "report");
                    self.judged(parked.task, id, payload);
                    self.submitted_once(drawn, parked.job);
                    let bodies = &drawn.script().bodies;
                    let posted = self.world.posted();
                    let twice = [&bodies[..], bodies].concat();
                    assert!(posted.ends_with(&twice), "{}", self.at);
                    id
                }

                #[track_caller]
                fn judged(&self, task: TaskId, id: OperationId, payload: &str) {
                    let (at, world) = (&self.at, &self.world);
                    let row = world.tasks().into_iter().find(|row| row.id == task);
                    assert_eq!(row.map(|row| row.state), Some(TaskState::Done), "{at}");
                    let rows = world.operations();
                    let own = rows.iter().filter(|row| row.task == task);
                    let own: Vec<_> = own.map(|row| (row.id, row.state)).collect();
                    assert_eq!(own, [(id, OperationState::Confirmed)], "{at}");
                    let writes = world.writes();
                    let under = writes.iter().filter(|write| write.operation_id() == id);
                    let under: Vec<_> = under
                        .map(|write| String::from_utf8_lossy(write.payload()).into_owned())
                        .collect();
                    assert_eq!(under, [payload], "{at}");
                }

                #[track_caller]
                fn repeats(&self, drawn: &Drawn, report: OperationId) {
                    let stored = self.stored(&drawn.key);
                    let (task, event) = (stored.task.expect("a bound event"), stored.id);
                    let verdict = self.id(drawn, task, &format!("verdict.{task}"));
                    self.judged(task, verdict, &drawn.repeat(event, report));
                }

                fn id(&self, drawn: &Drawn, task: TaskId, kind: &str) -> OperationId {
                    let kind = EffectKind::new(kind).expect("a label");
                    let home = self.world.triage.compartment;
                    let to = private_destination();
                    OperationId::derive(home, task, drawn.serves(), &kind, &to)
                }

                #[track_caller]
                fn settled(&self, parked: &Parked, state: WaitState) {
                    let waits = self.world.waits(parked.task);
                    let waits: Vec<_> = waits
                        .iter()
                        .map(|(wait, version)| (wait.correlation_id, wait.state, *version))
                        .collect();
                    assert_eq!(waits, [(parked.job, state, 2)], "{}", self.at);
                }

                #[track_caller]
                fn finishes(&mut self, parked: &Parked, line: &str) -> EventId {
                    let key = self.world.finish(parked.job, line);
                    self.world.step_until(idle);
                    self.settled(parked, WaitState::Completed);
                    let completion = self.stored(key.as_str());
                    let handled = (completion.status, completion.task);
                    assert_eq!(handled, (EventStatus::Handled, Some(parked.task)));
                    completion.id
                }

                fn past_the_lease(&self, task: TaskId) {
                    let row = self.world.tasks().into_iter().find(|row| row.id == task);
                    let expiry = row.and_then(|row| row.lease_expires_at);
                    let expiry = expiry.expect("a lease").as_millis();
                    self.world.set_clock(Timestamp::from_millis(expiry + 1));
                }
            }

            #[test]
            fn a_replay_parks_behind_its_stored_wait_and_its_result_is_the_reproduction() {
                let name =
                    "a_replay_parks_behind_its_stored_wait_and_its_result_is_the_reproduction";
                for exit in [1, 0] {
                    let (mut case, mut draw) = started(name);
                    let failure = Failure::draw(&mut draw);
                    let new = Drawn::said_new(&mut draw, &failure);
                    case.unrelated(&mut draw);
                    let parked = case.parks(&new);
                    let completion = case.finishes(&parked, &format!("exited {exit}"));
                    let payload = match exit {
                        0 => new.report(parked.event),
                        _ => new.reproduced(parked.event, (parked.job, completion, exit)),
                    };
                    case.reported(&new, &parked, &payload);
                }
            }

            #[test]
            fn a_completion_taken_in_ahead_of_the_park_is_used_once() {
                let name = "a_completion_taken_in_ahead_of_the_park_is_used_once";
                let (mut case, mut draw) = started(name);
                let failure = Failure::draw(&mut draw);
                let new = Drawn::said_new(&mut draw, &failure);
                case.unrelated(&mut draw);
                let parked = case.asks_a_replay(&new, Ended::NoStep);
                let key = case.world.finish(parked.job, "exited 1");
                let now = case.world.now().as_millis();
                case.world.set_clock(Timestamp::from_millis(now + 1_000));
                let passes = case.world.step_until(ended);
                case.settled(&parked, WaitState::Completed);
                let asked = passes.iter().filter_map(|pass| match pass {
                    PassKind::Relayed(turn) => Some((turn.request, turn.refused.is_some())),
                    _ => None,
                });
                let asked: Vec<_> = asked.collect();
                assert_eq!(asked, [(RequestKind::CommitStep, true)], "{}", case.at);
                let gone = PassKind::Ended(EndCause::PeerGone);
                assert_eq!(passes.last(), Some(&gone), "{}", case.at);
                assert_eq!(case.stored(&new.key).status, EventStatus::Pending);
                case.world.host_replays(new.script(), Some(Ended::Stepped));
                case.past_the_lease(parked.task);
                case.world.step_until(idle);
                let replay = (parked.job, case.stored(key.as_str()).id, 1);
                let payload = new.reproduced(parked.event, replay);
                case.reported(&new, &parked, &payload);
            }

            #[test]
            fn a_replay_that_times_out_settles_once_and_the_report_states_no_reproduction() {
                let name =
                    "a_replay_that_times_out_settles_once_and_the_report_states_no_reproduction";
                let (mut case, mut draw) = started(name);
                let failure = Failure::draw(&mut draw);
                let new = Drawn::said_new(&mut draw, &failure);
                case.unrelated(&mut draw);
                let parked = case.parks(&new);
                let deadline = case.world.waits(parked.task)[0].0.deadline;
                case.world.set_clock(deadline);
                case.world.step_until(idle);
                case.settled(&parked, WaitState::TimedOut);
                case.reported(&new, &parked, &new.report(parked.event));
            }

            #[test]
            fn a_missing_artifact_is_reported_unreproduced_and_its_near_miss_is_a_repeat() {
                let name =
                    "a_missing_artifact_is_reported_unreproduced_and_its_near_miss_is_a_repeat";
                let (mut case, mut draw) = started(name);
                let failure = Failure::draw(&mut draw);
                let new = Drawn::said_new(&mut draw, &failure);
                case.unrelated(&mut draw);
                let near = Drawn::of(&mut draw, Some(&failure));
                let parked = case.parks(&new);
                case.finishes(&parked, "not started: no checkout");
                let report = case.reported(&new, &parked, &new.report(parked.event));
                let posted = case.world.posted();
                case.push(&near);
                case.world.step_until(idle);
                case.repeats(&near, report);
                case.submitted_once(&new, parked.job);
                assert_eq!(case.world.posted(), posted, "{}", case.at);
            }

            #[test]
            fn two_tasks_of_one_finding_leave_one_report() {
                let name = "two_tasks_of_one_finding_leave_one_report";
                let (mut case, mut draw) = started(name);
                let failure = Failure::draw(&mut draw);
                let first = Drawn::said_new(&mut draw, &failure);
                let second = Drawn::said_new(&mut draw, &failure);
                case.unrelated(&mut draw);
                let parked = case.parks(&first);
                case.world.host(second.script.clone());
                case.push(&second);
                case.world.step_until(idle);
                let event = case.stored(&second.key);
                let task = event.task.expect("a bound event");
                let report = case.id(&second, task, "report");
                case.judged(task, report, &second.report(event.id));
                let posted = case.world.posted();
                case.finishes(&parked, "exited 1");
                case.repeats(&first, report);
                case.submitted_once(&first, parked.job);
                assert_eq!(case.world.posted(), posted, "{}", case.at);
                let reports = case.world.operations();
                let reports = reports.iter().filter(|row| row.id == report);
                let tasks: Vec<_> = reports.map(|row| row.task).collect();
                assert_eq!(tasks, [task], "{}", case.at);
            }

            #[test]
            fn a_kill_at_each_commit_ends_in_the_unkilled_runs_records() {
                let name = "a_kill_at_each_commit_ends_in_the_unkilled_runs_records";
                let seed = tod_seed();
                let mut draw = Stream::new(seed, name);
                let (at, world) = (format!("TOD_SEED={seed}"), draw.draw());
                let failure = Failure::draw(&mut draw);
                let mut new = Drawn::said_new(&mut draw, &failure);
                new.script.as_mut().expect("a script").bodies.truncate(1);
                let body = &new.script().bodies[0];
                let mut clean = Run::new(world, &new);
                clean.drive();
                let (sites, expected) = (clean.world.store().commits(), clean.outcome());
                assert_eq!(expected, unkilled(&new, &clean), "{at}");
                assert_eq!(clean.world.posted(), [body.clone(), body.clone()], "{at}");

                let (mut reached, mut recovered) = (0, 0);
                for site in 0..sites {
                    let at = format!("{at}: a kill behind {site} of {sites} commits");
                    let mut run = Run::new(world, &new);
                    run.world.store().kill_after(site);
                    run.drive();
                    assert!(run.world.store().killed(), "{at}: idle ahead of the kill");
                    reached += 1;
                    let owed = match (run.judgment(), run.job()) {
                        (Some(_), _) => 0,
                        (None, Some(_)) => 1,
                        (None, None) => 2,
                    };
                    let posted = run.world.posted().len();
                    run.restart();
                    assert_eq!(run.outcome(), expected, "{at}");
                    let gained = run.world.posted().len() - posted;
                    assert_eq!(gained, owed, "{at}: the bodies behind the restart");
                    recovered += 1;
                }
                assert_eq!((reached, recovered), (sites, sites), "{at}");

                let mut run = Run::new(world, &new);
                run.world.jobs().die_inside_the_next_submit();
                run.drive();
                assert!(run.world.store().killed(), "{at}: no kill in the submit");
                run.restart();
                assert_eq!(run.outcome(), expected, "{at}: a kill in the submit");
                assert_eq!(run.world.posted(), clean.world.posted(), "{at}");
                let submits = run.world.submits();
                let [died, again] = &submits[..] else {
                    panic!("{at}: two submits: {submits:?}")
                };
                assert_eq!((died.reached, again.reached), (false, true), "{at}");
                assert_eq!(
                    (died.job, &died.command),
                    (again.job, &again.command),
                    "{at}"
                );
            }

            /// The unkilled run's outcome from the drawn values.
            fn unkilled(new: &Drawn, clean: &Run) -> Outcome {
                let kind = EffectKind::new("report").expect("a label");
                let home = clean.world.triage.compartment;
                let task = clean.task().expect("a task").id;
                let to = private_destination();
                let id = OperationId::derive(home, task, new.serves(), &kind, &to);
                let [bundle, completion, job] = ["the bundle's event", "the completion", "the job"];
                Outcome {
                    task: TaskState::Done,
                    events: vec![
                        (bundle, EventStatus::Handled),
                        (completion, EventStatus::Handled),
                    ],
                    waits: vec![(Trigger::CompletionEvent, WaitState::Completed)],
                    operations: vec![(id, OperationState::Confirmed)],
                    writes: vec![(id, new.reproduced(bundle, (job, completion, 1)))],
                    submissions: vec![(job, new.command())],
                }
            }
        }
    }
}

mod launched {
    use std::sync::Arc;

    use tod::triage::session::Unlaunched;
    use tod_core::port_error::{PortError, PortErrorKind};
    use tod_core::ports::blob_store::BlobStore;
    use tod_core::ports::record_store::{
        CommitError, DueIndex, IndexEntry, PageLimit, PendingSummary, RecordKind, RecordStore,
        Transaction, Versioned,
    };
    use tod_core::ports::wiring::InMemoryPorts;
    use tod_core::records::{
        CompartmentId, ContentHash, CorrelationId, DeliveryId, EventId, Key, SourceId, TaskId,
        Timestamp,
    };

    use crate::draws::{Drawn, Failure};
    use crate::seed::Stream;
    use crate::sweep::Run;
    use tod::triage::inputs::Outcome;
    use tod_core::records::OperationState;

    use crate::peer::{RELATIVE_ROOT, Sessions};
    use crate::route;
    use crate::world::World;

    fn task() -> TaskId {
        TaskId::mint(Timestamp::from_millis(5), 7).expect("a time inside the id range")
    }

    #[test]
    fn a_task_with_no_row_is_launched_with_no_inputs() {
        let ports = InMemoryPorts::new(0).ports();
        assert_eq!(Sessions::new().launch(&ports, task()), None);
    }

    #[test]
    fn a_refused_session_is_the_launchs_error() {
        let ports = InMemoryPorts::new(0).ports();
        let sessions = Sessions::new().at_a_relative_root();
        assert_eq!(sessions.refused(&ports, task()), Some(RELATIVE_ROOT));
    }

    #[test]
    fn a_task_with_a_stored_judgment_and_a_completed_replay_is_launched_with_the_prompt_alone() {
        let mut stream = Stream::new(0, "launched");
        let failure = Failure::draw(&mut stream);
        let new = Drawn::said_new(&mut stream, &failure);
        let stopped = (0..100).find_map(|site| {
            let mut run = Run::new(0, &new);
            run.world.store().kill_after(site);
            run.drive();
            let judged = run.judgment()?;
            (judged.state == OperationState::Intended).then_some((run, judged))
        });
        let (run, judged) = stopped.expect("a kill behind the intent");
        let (ports, task) = (run.world.ports(), run.task().expect("a task"));
        let read = Sessions::new().snapshot(&ports, task.id);
        let (id, payload) = read.intended.expect("a stored judgment");
        assert_eq!(
            (id, ContentHash::of(&payload)),
            (judged.id, judged.payload_hash)
        );
        assert!(matches!(read.replay, Some(Outcome::Exited(replay)) if replay.exit == 1));
        assert!(read.delivered.is_some());
    }

    struct Away;

    impl BlobStore for Away {
        fn put(&self, _: CompartmentId, _: &[u8]) -> Result<ContentHash, PortError> {
            Err(away())
        }

        fn get(&self, _: CompartmentId, _: &ContentHash) -> Result<Option<Vec<u8>>, PortError> {
            Err(away())
        }
    }

    fn away() -> PortError {
        PortError::new(PortErrorKind::Unavailable, "the store is away")
    }

    struct Down {
        inner: Arc<dyn RecordStore>,
        task_row: bool,
    }

    fn unasked() -> ! {
        panic!("the launch reads a task's row and its pending events alone")
    }

    impl RecordStore for Down {
        fn max_version(&self) -> u64 {
            unasked()
        }

        fn now(&self) -> Result<Timestamp, PortError> {
            unasked()
        }

        fn get(&self, key: &Key) -> Result<Option<Versioned>, PortError> {
            if self.task_row {
                return Err(away());
            }
            self.inner.get(key)
        }

        fn scan(&self, _: RecordKind) -> Result<Vec<Versioned>, PortError> {
            unasked()
        }

        fn event_by_delivery(&self, _: &DeliveryId) -> Result<Option<Versioned>, PortError> {
            unasked()
        }

        fn pending_event_summary(&self, _: &SourceId) -> Result<PendingSummary, PortError> {
            unasked()
        }

        fn pending_events_by_correlation(
            &self,
            _: CorrelationId,
            _: Option<EventId>,
            _: PageLimit,
        ) -> Result<Vec<Versioned>, PortError> {
            unasked()
        }

        fn open_waits_of_task(
            &self,
            _: TaskId,
            _: Option<CorrelationId>,
            _: PageLimit,
        ) -> Result<Vec<Versioned>, PortError> {
            unasked()
        }

        fn records_with(
            &self,
            _: &IndexEntry,
            _: Option<&Key>,
            _: PageLimit,
        ) -> Result<Vec<Versioned>, PortError> {
            Err(away())
        }

        fn records_due(
            &self,
            _: DueIndex,
            _: Timestamp,
            _: Option<&(Timestamp, Key)>,
            _: PageLimit,
        ) -> Result<Vec<Versioned>, PortError> {
            unasked()
        }

        fn commit(&self, _: Transaction) -> Result<(), CommitError> {
            unasked()
        }
    }

    #[test]
    fn a_failed_read_of_the_record_store_is_the_launchs_error_ahead_of_any_directory() {
        let mut world = World::new(0);
        let empty = br#"{"v":1,"feed":"dst","id":"run-7","body":null}"#;
        world.push(route(empty).expect("a route"));
        world.step_to_idle();
        for task_row in [true, false] {
            let mut ports = world.ports();
            let inner = ports.record_store;
            ports.record_store = Arc::new(Down { inner, task_row });
            let sessions = Sessions::new();
            let refused = sessions.refused(&ports, world.run_tasks()[0]);
            assert_eq!(refused, Some(Unlaunched::Read(away())), "{task_row}");
            assert!(sessions.made_no_directory(), "{task_row}");
        }
    }

    #[test]
    fn a_failed_read_of_a_store_is_the_launchs_error() {
        let mut world = World::new(0);
        let empty = br#"{"v":1,"feed":"dst","id":"run-7","body":null}"#;
        world.push(route(empty).expect("a route"));
        world.step_to_idle();
        let mut ports = world.ports();
        ports.blob_store = Arc::new(Away);
        let refused = Sessions::new().refused(&ports, world.run_tasks()[0]);
        assert_eq!(refused, Some(Unlaunched::Read(away())));
    }

    #[cfg(feature = "listener-https")]
    #[test]
    fn a_stored_envelope_is_read_up_to_the_bound_of_the_gate() {
        use tod::triage::inputs::ENVELOPE_MAX;
        use tod_listener_https::Action;

        assert_eq!(ENVELOPE_MAX, Action::Intake.bound());
    }
}
