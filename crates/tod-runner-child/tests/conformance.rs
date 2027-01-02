//! The core's runner suites over real children of `ChildRunner`.

#[path = "support/peer.rs"]
mod peer;

mod conformance {
    mod runner {
        use std::collections::{BTreeMap, BTreeSet};
        use std::sync::{Arc, Mutex};
        use std::thread;

        use tod_core::port_error::PortError;
        use tod_core::ports::runner::{
            InMemoryRunner, PeerMove, RunPoll, Runner, ScriptedPeer, Submitted, SuiteScript,
            conformance, conformance_polls,
        };
        use tod_core::records::{ContentHash, CorrelationId, TaskId, Timestamp};
        use tod_core::run::{RunReply, RunRequest};
        use tod_runner_child::{ChildRunner, Launch, wire};

        use crate::peer::{self, GRACE, PACE, Part};

        const CASE: &str = "conformance::runner::child_process";
        const POLL_RUN: u64 = 3;
        const POLL_REPLY_1_DRAW: u128 = 0x4004;

        struct Echo {
            asks: u32,
            replies: u32,
            first: Option<CorrelationId>,
        }

        impl ScriptedPeer for Echo {
            fn next(&mut self, reply: Option<&RunReply>) -> PeerMove {
                let Some(reply) = reply else {
                    return PeerMove::Ask(RunRequest::ModelCall(Vec::new()));
                };
                self.replies += 1;
                let RunReply::Correlation(id) = reply else {
                    return PeerMove::Hang;
                };
                let first = *self.first.get_or_insert(*id);
                if self.replies == self.asks && *id == first {
                    return PeerMove::Exit;
                }
                let digest = ContentHash::of(&id.to_bytes());
                PeerMove::Ask(RunRequest::ModelCall(digest.as_bytes().to_vec()))
            }
        }

        fn first_reply() -> RunReply {
            let draw = (u128::from(POLL_RUN) << 16) | POLL_REPLY_1_DRAW;
            let id = CorrelationId::mint(Timestamp::from_millis(0), draw)
                .expect("time 0 lies inside the id range");
            RunReply::Correlation(id)
        }

        /// `Asks` hangs when the host replies with the correlation ID that `first_reply()` returns.
        struct Asks(bool);

        impl ScriptedPeer for Asks {
            fn next(&mut self, reply: Option<&RunReply>) -> PeerMove {
                match reply {
                    None if self.0 => PeerMove::Ask(RunRequest::ModelCall(Vec::new())),
                    Some(reply) if *reply != first_reply() => PeerMove::Exit,
                    _ => PeerMove::Hang,
                }
            }
        }

        fn roles(role: &str, _seed: u64) -> Part {
            match (role, role.strip_prefix("echo-")) {
                (_, Some(asks)) => Part::script(Echo {
                    asks: asks.parse().expect("the role names a count"),
                    replies: 0,
                    first: None,
                }),
                ("ask-then-hang", None) => {
                    Part::Script(Box::new(Asks(true)), peer::Receipt::hook())
                }
                ("hang", None) => Part::script(Asks(false)),
                (other, None) => panic!("no role is named {other}"),
            }
        }

        fn role_of(script: SuiteScript) -> String {
            match script {
                SuiteScript::Echo { asks } => format!("echo-{asks}"),
                SuiteScript::AskThenHang => "ask-then-hang".to_owned(),
            }
        }

        /// Each call runs under the hang guard on a helper thread.
        struct Counting {
            inner: Arc<ChildRunner>,
            new: Mutex<u32>,
            /// `submits` stores the active call count first and the total start count second.
            submits: Mutex<(u32, u64)>,
            receipts: Mutex<Receipts>,
        }

        #[derive(Default)]
        struct Receipts {
            armed: Option<peer::Receipt>,
            of: BTreeMap<CorrelationId, peer::Receipt>,
        }

        impl Counting {
            fn new(inner: &Arc<ChildRunner>) -> Self {
                Self {
                    inner: Arc::clone(inner),
                    new: Mutex::new(0),
                    submits: Mutex::new((0, 0)),
                    receipts: Mutex::new(Receipts::default()),
                }
            }

            fn arm(&self, script: SuiteScript) {
                let launch = peer::launch(CASE, &role_of(script), 0, GRACE);
                let mut receipts = self.receipts.lock().expect("the receipts' lock");
                receipts.armed =
                    matches!(script, SuiteScript::AskThenHang).then(peer::Receipt::new);
                self.inner.set_launch(match &receipts.armed {
                    Some(receipt) => receipt.named(launch),
                    None => launch,
                });
            }

            fn count(&self) -> usize {
                *self.new.lock().expect("the count's lock") as usize
            }

            fn begin_submit(&self) -> (bool, u64) {
                let mut submits = self.submits.lock().expect("the submits' lock");
                submits.0 += 1;
                submits.1 += 1;
                (submits.0 == 1, submits.1)
            }

            fn no_submit_began_since(&self, begun: u64) -> bool {
                let mut submits = self.submits.lock().expect("the submits' lock");
                submits.0 -= 1;
                submits.1 == begun
            }
        }

        impl Drop for Counting {
            fn drop(&mut self) {
                peer::keep_while_panicking(&self.inner);
            }
        }

        fn census() -> BTreeSet<u32> {
            peer::children().into_iter().map(|(pid, _)| pid).collect()
        }

        impl Runner for Counting {
            fn submit(&self, run: CorrelationId, task: TaskId) -> Result<Submitted, PortError> {
                let inner = Arc::clone(&self.inner);
                let (alone, begun) = self.begin_submit();
                // This binary runs one case. During each duplicate call the other live peers
                // wait for host input, so any reap belongs to this submission.
                let before = peer::waited_child_minor_faults();
                let children = alone.then(census);
                let submitted = peer::guarded("submit", move || inner.submit(run, task));
                let behind = census();
                let alone = self.no_submit_began_since(begun);
                let children = children.filter(|_| alone);
                if submitted == Ok(Submitted::New) {
                    let mut receipts = self.receipts.lock().expect("the receipts' lock");
                    if let Some(receipt) = receipts.armed.take() {
                        receipts.of.insert(run, receipt);
                    }
                    drop(receipts);
                    *self.new.lock().expect("the count's lock") += 1;
                    if let Some(children) = children {
                        assert!(
                            behind.is_superset(&children)
                                && behind.difference(&children).count() == 1,
                            "a new submission beside no other starts one process: the host's children are those before it and one more, zombies counted: {children:?} then {behind:?}"
                        );
                    }
                } else {
                    if let Some(children) = children {
                        assert_eq!(
                            behind, children,
                            "a duplicate or refused submission beside no other starts no process: the host's children stand as before it, zombies counted: {submitted:?}"
                        );
                    }
                    assert_eq!(
                        peer::waited_child_minor_faults(),
                        before,
                        "a duplicate or refused submission must not start and reap a peer: {submitted:?}"
                    );
                }
                submitted
            }

            fn poll(&self, run: CorrelationId, task: TaskId) -> Result<RunPoll, PortError> {
                let inner = Arc::clone(&self.inner);
                peer::guarded("poll", move || inner.poll(run, task))
            }

            fn answer(
                &self,
                run: CorrelationId,
                task: TaskId,
                seq: u64,
                reply: RunReply,
            ) -> Result<(), PortError> {
                let inner = Arc::clone(&self.inner);
                let frame = wire::reply_frame(&reply);
                let answered = peer::guarded("answer", move || inner.answer(run, task, seq, reply));
                let mut receipts = self.receipts.lock().expect("the receipts' lock");
                if answered.is_ok()
                    && let Some(receipt) = receipts.of.remove(&run)
                {
                    let frame = frame.expect("an accepted reply encodes");
                    let received = receipt.read(frame.len());
                    assert_eq!(
                        received.ok(),
                        Some(frame),
                        "the AskThenHang peer of an accepted answer decodes, ahead of its run's stop, a frame whose bytes are the accepted reply's"
                    );
                }
                answered
            }

            fn stop(&self, run: CorrelationId, task: TaskId) -> Result<(), PortError> {
                let inner = Arc::clone(&self.inner);
                peer::guarded("stop", move || inner.stop(run, task))
            }
        }

        #[test]
        fn child_process() {
            peer::play(roles);
            let _alone = peer::alone();
            let tasks = [1, 2].map(peer::task_of);
            let hang = || peer::launch(CASE, "hang", 0, GRACE);
            let first = Arc::new(ChildRunner::new(hang()));
            let counted = Counting::new(&first);
            let collected = peer::waited_child_minor_faults();
            conformance(&counted, tasks, 1);
            assert_eq!(
                peer::live_children().len(),
                counted.count(),
                "one live child for each id that answered New"
            );
            assert_eq!(
                (census().len(), peer::waited_child_minor_faults()),
                (counted.count(), collected),
                "the submit suite ends no run, so each start it made stands in the census, zombies counted, or in the page faults of the host's collected children"
            );
            let second = Arc::new(ChildRunner::new(hang()));
            let recounted = Counting::new(&second);
            conformance(&recounted, tasks, 1);
            assert_eq!(
                peer::live_children().len(),
                counted.count() + recounted.count(),
                "a second value's first submissions start their own children, one for each New"
            );
            assert_eq!(
                (census().len(), peer::waited_child_minor_faults()),
                (counted.count() + recounted.count(), collected),
                "the second value's submit suite ends no run either: its starts are its counted ones"
            );
            let before = peer::live_children();
            conformance_polls(
                &counted,
                &|script| counted.arm(script),
                &|| thread::sleep(PACE),
                10_000,
                [tasks[1], tasks[0]],
                POLL_RUN,
            );
            let after = peer::children();
            assert!(
                after.iter().all(|(_, state)| *state != 'Z')
                    && after
                        .iter()
                        .map(|(pid, _)| *pid)
                        .collect::<std::collections::BTreeSet<_>>()
                        == before,
                "every run the poll suite ended is reaped before the values drop: {after:?}"
            );
            drop((counted, recounted));
            peer::guarded("the drop of both values", move || drop((first, second)));
            assert_eq!(
                peer::children(),
                Vec::new(),
                "the dropped values leave no child of the case in /proc"
            );
        }

        #[test]
        fn a_pick_that_gives_each_task_to_one_runner_keeps_the_suites() {
            let _alone = peer::alone();
            let tasks = [1, 2].map(peer::task_of);
            let polled = [tasks[1], tasks[0]];
            let child = ChildRunner::new(peer::launch(CASE, "hang", 0, GRACE));
            let child = Arc::new(child.with_second(InMemoryRunner::default(), |_| Ok(true)));
            let counted = Counting::new(&child);
            conformance(&counted, tasks, 1);
            let (arm, pace) = (|script| counted.arm(script), || thread::sleep(PACE));
            conformance_polls(&counted, &arm, &pace, 10_000, polled, POLL_RUN);
            assert_eq!(counted.count(), 10, "one child for each id");
            drop(counted);
            peer::guarded("the drop of the children", move || drop(child));

            let armed = Arc::new(Mutex::new(None));
            let (script, second) = (Arc::clone(&armed), InMemoryRunner::default());
            second.on_submit(Box::new(move |_| {
                match script.lock().expect("the script").take() {
                    Some(SuiteScript::Echo { asks }) => Box::new(Echo {
                        asks,
                        replies: 0,
                        first: None,
                    }),
                    script => Box::new(Asks(script.is_some())),
                }
            }));
            let child = ChildRunner::new(Launch::new("/nonexistent/program"));
            let runner = child.with_second(second, |_| Ok(false));
            conformance(&runner, tasks, 1);
            let arm = |script| *armed.lock().expect("the script") = Some(script);
            conformance_polls(&runner, &arm, &|| {}, 1, polled, POLL_RUN);
            assert_eq!(peer::children(), Vec::new());
        }
    }
}

#[test]
fn the_cases_write_nothing_on_standard_output() {
    peer::silent("the_cases_write_nothing_on_standard_output");
}
