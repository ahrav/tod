//! The core's runner suites over real children of `ChildRunner`.

#[path = "support/peer.rs"]
mod peer;

mod conformance {
    mod runner {
        use std::sync::{Arc, Mutex};
        use std::thread;

        use tod_core::port_error::PortError;
        use tod_core::ports::runner::{
            PeerMove, RunPoll, Runner, ScriptedPeer, Submitted, SuiteScript, conformance,
            conformance_polls,
        };
        use tod_core::records::{ContentHash, CorrelationId, TaskId};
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
            match (role, role.strip_prefix("echo-")) {
                (_, Some(asks)) => Part::script(Echo {
                    asks: asks.parse().expect("the role names a count"),
                    replies: 0,
                    first: None,
                }),
                ("ask-then-hang", None) => Part::script(Asks(true)),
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
        }

        impl Counting {
            fn new(inner: &Arc<ChildRunner>) -> Self {
                Self {
                    inner: Arc::clone(inner),
                    new: Mutex::new(0),
                }
            }

            fn count(&self) -> usize {
                *self.new.lock().expect("the count's lock") as usize
            }
        }

        impl Drop for Counting {
            fn drop(&mut self) {
                peer::keep_while_panicking(&self.inner);
            }
        }

        // Linux charges cminflt to the parent at wait. An exec'd peer contributes faults
        // even when the parent reaps it before submit returns.
        fn waited_child_minor_faults() -> u64 {
            let stat = std::fs::read_to_string("/proc/self/stat").expect("the host's stat reads");
            let (_, fields) = stat.rsplit_once(')').expect("stat encloses the command");
            fields
                .split_ascii_whitespace()
                .nth(8) // Field 11 (cminflt); the suffix starts at field 3 (state).
                .expect("stat holds cminflt")
                .parse()
                .expect("cminflt is a count")
        }

        impl Runner for Counting {
            fn submit(&self, run: CorrelationId, task: TaskId) -> Result<Submitted, PortError> {
                let inner = Arc::clone(&self.inner);
                // This binary runs one case. During each duplicate call the other live peers
                // wait for host input, so any reap belongs to this submission.
                let before = waited_child_minor_faults();
                let submitted = peer::guarded("submit", move || inner.submit(run, task));
                if submitted == Ok(Submitted::New) {
                    *self.new.lock().expect("the count's lock") += 1;
                } else if submitted == Ok(Submitted::Duplicate) {
                    assert_eq!(
                        waited_child_minor_faults(),
                        before,
                        "a duplicate submission must not start and reap a peer"
                    );
                }
                submitted
            }

            fn poll(&self, run: CorrelationId) -> Result<RunPoll, PortError> {
                let inner = Arc::clone(&self.inner);
                peer::guarded("poll", move || inner.poll(run))
            }

            fn answer(
                &self,
                run: CorrelationId,
                seq: u64,
                reply: RunReply,
            ) -> Result<(), PortError> {
                let inner = Arc::clone(&self.inner);
                peer::guarded("answer", move || inner.answer(run, seq, reply))
            }

            fn stop(&self, run: CorrelationId) -> Result<(), PortError> {
                let inner = Arc::clone(&self.inner);
                peer::guarded("stop", move || inner.stop(run))
            }
        }

        #[test]
        fn child_process() {
            peer::play(roles);
            let tasks = [1, 2].map(peer::task_of);
            let hang = || peer::launch(CASE, "hang", 0, GRACE);
            let first = Arc::new(ChildRunner::new(hang()));
            let counted = Counting::new(&first);
            conformance(&counted, tasks, 1);
            assert_eq!(
                peer::live_children().len(),
                counted.count(),
                "one live child for each id that answered New"
            );
            let second = Arc::new(ChildRunner::new(hang()));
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
            drop((counted, recounted));
            peer::guarded("the drop of both values", move || drop((first, second)));
            assert_eq!(
                peer::children(),
                Vec::new(),
                "the dropped values leave no child of the case in /proc"
            );
        }
    }
}
