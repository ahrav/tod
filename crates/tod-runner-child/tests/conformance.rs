//! The core's runner suites over real children of `ChildRunner`.

#[path = "support/peer.rs"]
mod peer;

mod conformance {
    mod runner {
        use std::sync::Mutex;
        use std::thread;

        use tod_core::port_error::PortError;
        use tod_core::ports::runner::{
            PeerMove, RunPoll, Runner, ScriptedPeer, Submitted, SuiteScript, conformance,
            conformance_polls,
        };
        use tod_core::records::{ContentHash, CorrelationId, TaskId, Timestamp};
        use tod_core::run::{RunReply, RunRequest};
        use tod_runner_child::ChildRunner;

        use crate::peer::{self, GRACE, PACE, Part};

        const CASE: &str = "conformance::runner::child_process";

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

        struct Asks(bool);

        impl ScriptedPeer for Asks {
            fn next(&mut self, reply: Option<&RunReply>) -> PeerMove {
                match reply {
                    None if self.0 => PeerMove::Ask(RunRequest::ModelCall(Vec::new())),
                    _ => PeerMove::Hang,
                }
            }
        }

        fn roles(role: &str, _seed: u64) -> Part {
            match role.strip_prefix("echo-") {
                Some(asks) => Part::script(Echo {
                    asks: asks.parse().expect("the role names a count"),
                    replies: 0,
                    first: None,
                }),
                None => Part::script(Asks(role == "ask-then-hang")),
            }
        }

        fn role_of(script: SuiteScript) -> String {
            match script {
                SuiteScript::Echo { asks } => format!("echo-{asks}"),
                SuiteScript::AskThenHang => "ask-then-hang".to_owned(),
            }
        }

        struct Counting<'a> {
            inner: &'a ChildRunner,
            new: Mutex<u32>,
        }

        impl<'a> Counting<'a> {
            fn new(inner: &'a ChildRunner) -> Self {
                Self {
                    inner,
                    new: Mutex::new(0),
                }
            }

            fn count(&self) -> usize {
                *self.new.lock().expect("the count's lock") as usize
            }
        }

        impl Runner for Counting<'_> {
            fn submit(&self, run: CorrelationId, task: TaskId) -> Result<Submitted, PortError> {
                let submitted = self.inner.submit(run, task);
                if submitted == Ok(Submitted::New) {
                    *self.new.lock().expect("the count's lock") += 1;
                }
                submitted
            }

            fn poll(&self, run: CorrelationId) -> Result<RunPoll, PortError> {
                self.inner.poll(run)
            }

            fn answer(
                &self,
                run: CorrelationId,
                seq: u64,
                reply: RunReply,
            ) -> Result<(), PortError> {
                self.inner.answer(run, seq, reply)
            }

            fn stop(&self, run: CorrelationId) -> Result<(), PortError> {
                self.inner.stop(run)
            }
        }

        fn task(draw: u128) -> TaskId {
            TaskId::mint(Timestamp::from_millis(5), draw).expect("a time inside the id range")
        }

        #[test]
        fn child_process() {
            peer::play(roles);
            let tasks = [1, 2].map(task);
            let hang = || peer::launch(CASE, "hang", 0, GRACE);
            let first = ChildRunner::new(hang());
            let counted = Counting::new(&first);
            conformance(&counted, tasks, 1);
            assert_eq!(
                peer::live_children().len(),
                counted.count(),
                "one live child for each id that answered New"
            );
            let second = ChildRunner::new(hang());
            let recounted = Counting::new(&second);
            conformance(&recounted, tasks, 1);
            assert_eq!(
                peer::live_children().len(),
                counted.count() + recounted.count(),
                "a second value's first submissions start their own children, one for each New"
            );
            let before = peer::live_children();
            conformance_polls(
                &counted,
                &|script| first.set_launch(peer::launch(CASE, &role_of(script), 0, GRACE)),
                &|| thread::sleep(PACE),
                10_000,
                tasks[0],
                3,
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
            drop((first, second));
            assert_eq!(
                peer::children(),
                Vec::new(),
                "the dropped values leave no child of the case in /proc"
            );
        }
    }
}
