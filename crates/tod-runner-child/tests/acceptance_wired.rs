//! The wired acceptance cases step the kernel's worker over `ChildRunner`, whose peer is this test binary
//! started again under a role. Each case reads `TOD_SEED` and draws its whole workload from it.

#![cfg(target_os = "linux")]

#[path = "support/peer.rs"]
mod peer;
#[path = "support/world.rs"]
mod world;

mod acceptance {
    mod p5 {
        use std::panic::AssertUnwindSafe;
        use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
        use std::sync::{Arc, Mutex};

        use tod_core::port_error::{PortError, PortErrorKind};
        use tod_core::ports::blob_store::BlobStore;
        use tod_core::ports::compute::Instance;
        use tod_core::ports::model_access::{ModelError, ModelFault, ModelRecovery};
        use tod_core::ports::record_store::{Record, RecordKind};
        use tod_core::ports::runner::{InMemoryRunner, PeerMove, ScriptedPeer};
        use tod_core::ports::sandbox::{
            JobLog, Presence, Recovery, ResourceHandle, ResourceKind, Sandbox, Submitted,
        };
        use tod_core::ports::secrets::{InMemorySecrets, Secret, Secrets};
        use tod_core::records::{
            CompartmentId, ContentHash, CorrelationId, EventStatus, Key, OperationId,
            OperationState, ScopeId, TaskState, WaitState, encode,
        };
        use tod_core::run::{MAX_ROW_KEYS, RunRefusal, RunReply, RunRequest};
        use tod_core::trace::TraceLabel;
        use tod_core::verbs::{EffectRequest, Step, StepEnd, ToolRequest};
        use tod_kernel::{EndCause, KernelError, PassKind, RequestKind, Worker};
        use tod_runner_child::{ChildRunner, Launch, wire};

        use crate::peer::{self, Draws, GRACE, Hook, Part, Peer};
        use crate::world::{self, Bare, TASK_ROLE, Wired, World};

        const PREFIX: &str = "acceptance::p5::";
        const SWEEP: &str = "fresh_session_finishes_after_a_peer_kill_at_every_site";
        const COMPARE: &str = "wrapped_peer_matches_bare_peer";
        /// The directed leg's role writes the script's effect as its first request and exits before it reads
        /// the reply.
        const EFFECT_THEN_EXIT: &str = "effect-then-exit";
        const CANARY: &str = "canary_reaches_no_child";
        const WIDE: &str = "wake_context_at_the_frame_bound_crosses_a_child_frame";
        const WIDE_ROLE: &str = "wide-";
        /// The canary role asks a tool call, a model call and the reporting tool call.
        const CANARY_ROLE: &str = "canary";
        /// The canary exit role issues the canary role's first three requests and exits at its fourth call, after the
        /// reply to the reporting tool call. At that call the canary role asks a fourth request once it has scanned
        /// three reply frames with no canary hit.
        const CANARY_EXIT_ROLE: &str = "canary-exit";
        const PAGED: &str = "child_refused_too_large_pages_its_row_keys_and_reads_a_row";
        const PAGING_ROLE: &str = "paging";
        const MIXED: &str = "child_pages_rows_of_other_states_in_key_order";
        const PAGING_MIXED_ROLE: &str = "paging-mixed";
        const FORWARDED: &str = "a_provider_body_at_the_frame_bound_crosses_a_child_frame";
        const PROVIDER_ROLE: &str = "provider";
        const STRICT: &str = "unarmed_comparison_fails_at_a_lost_peer";
        /// In `marked-kill-<k>`, `k` counts the replies the peer reads before SIGKILL.
        const MARKED_KILL_ROLE: &str = "marked-kill-";
        const REPLY_MARK: &str = "r";
        const KILL_MARK: &str = "k";

        fn roles(role: &str, seed: u64) -> Part {
            match role {
                EFFECT_THEN_EXIT => Part::Peer(Box::new(move |peer: &mut Peer| {
                    peer.send(&RunRequest::RequestEffect(world::effect(seed)));
                })),
                CANARY_ROLE => {
                    let (hits, frames) = (Arc::new(AtomicU32::new(0)), Arc::new(AtomicU32::new(0)));
                    let (counted, scanned) = (hits.clone(), frames.clone());
                    let canary = canary(seed);
                    let hook: Hook = Box::new(move |_, raw| {
                        counted.fetch_add(occurrences(raw, &canary), Ordering::SeqCst);
                        scanned.fetch_add(1, Ordering::SeqCst);
                    });
                    Part::Script(Box::new(CanaryPeer::new(seed, hits, frames)), hook)
                }
                CANARY_EXIT_ROLE => {
                    let Part::Script(script, hook) = roles(CANARY_ROLE, seed) else {
                        unreachable!("the canary role is scripted");
                    };
                    Part::Script(Box::new(ExitBehindReport { script, calls: 0 }), hook)
                }
                PAGING_ROLE => Part::script(PagingPeer::default()),
                PROVIDER_ROLE => Part::script(ProviderPeer(seed)),
                PAGING_MIXED_ROLE => Part::script(PagingPeer {
                    small: true,
                    ..PagingPeer::default()
                }),
                other => {
                    let marked = other.strip_prefix(MARKED_KILL_ROLE);
                    if let Some(site) = marked.and_then(|site| site.parse().ok()) {
                        return marked_kill(site, seed);
                    }
                    let wide = other.strip_prefix(WIDE_ROLE);
                    if let Some(waits) = wide.and_then(|count| count.parse().ok()) {
                        return Part::script(WidePeer {
                            waits,
                            asked: 0,
                            pending: Vec::new(),
                        });
                    }
                    world::role(other, seed).unwrap_or_else(|| panic!("no role is named {other}"))
                }
            }
        }

        fn launch(name: &str, role: &str, seed: u64) -> Launch {
            peer::launch(&format!("{PREFIX}{name}"), role, seed, GRACE)
        }

        /// The receipt records one `REPLY_MARK` per reply the peer reads, followed by a terminal `KILL_MARK`.
        fn marked_kill(site: u64, seed: u64) -> Part {
            let mut mark = peer::Receipt::hook();
            if site == 0 {
                return Part::Host(Box::new(move || {
                    mark(0, KILL_MARK.as_bytes());
                    peer::kill9_self();
                }));
            }
            let hook: Hook = Box::new(move |replies, _| {
                mark(replies, REPLY_MARK.as_bytes());
                if replies == site {
                    mark(replies, KILL_MARK.as_bytes());
                    peer::kill9_self();
                }
            });
            Part::Script(Box::new(world::TaskPeer::new(seed)), hook)
        }

        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        struct Seen {
            relayed: u64,
            end: EndCause,
        }

        struct Arm {
            run: usize,
            launch: Launch,
            fresh_host: bool,
        }

        impl Seen {
            /// Each relayed request counts as one answer; parking or finishing counts as one more.
            fn answers(self) -> u64 {
                let stepped = matches!(self.end, EndCause::Parked | EndCause::Finished);
                self.relayed + u64::from(stepped)
            }
        }

        /// `play` drives `wired` until every task is `Done` and returns runs in completion order. Where `arm`
        /// names run `r` and a launch, the runner starts run `r` under that launch and every later run under
        /// `plain`. After the armed run ends, `Wired::renew` replaces the worker and its adapter if
        /// `arm.fresh_host` is true.
        fn play(wired: &mut Wired, arm: Option<Arm>, plain: &Launch) -> Vec<Seen> {
            let mut runs = Vec::new();
            let mut relayed = 0;
            wired.drive(|wired, did| {
                let started = runs.len();
                match did {
                    PassKind::Claimed => {
                        if let Some(arm) = &arm
                            && arm.run == started
                        {
                            wired.runner.set_launch(arm.launch.clone());
                        }
                    }
                    PassKind::Started => {
                        wired.runner.set_launch(plain.clone());
                        relayed = 0;
                    }
                    PassKind::Relayed(_) => relayed += 1,
                    PassKind::Ended(end) => {
                        runs.push(Seen { relayed, end: *end });
                        match end {
                            EndCause::Parked => {
                                wired.world.deliver();
                            }
                            EndCause::Finished => wired.world.mark_done(),
                            EndCause::PeerGone | EndCause::AnswerFailed
                                if arm.as_ref().is_some_and(|arm| arm.run == started) =>
                            {
                                let task = wired.current.expect("a claimed task");
                                wired.world.expire(task);
                                if arm.as_ref().is_some_and(|arm| arm.fresh_host) {
                                    wired.renew(plain.clone());
                                }
                            }
                            other => panic!("run {started} of the sweep ended {other:?}"),
                        }
                    }
                    PassKind::Idle | PassKind::Quiet => {}
                }
                wired.world.all_done()
            });
            runs
        }

        fn recovered(world: &World) -> bool {
            let (_, id) = &world.tasks[0];
            let task = world.task(*id);
            let expected = OperationId::derive(
                task.compartment,
                *id,
                task.serves,
                &world::comment(),
                &world::tracker(),
            );
            let operation = match world.row(&tod_core::records::Key::Operation(expected)) {
                Some(tod_core::ports::record_store::Record::Operation(operation)) => operation,
                _ => return false,
            };
            let writes = world.ports.destination().writes(&world::tracker());
            let sends = world.ports.destination().sends(&world::tracker());
            let submitted = world.ports.sandbox().submitted();
            task.state == TaskState::Done
                && operation.state == OperationState::Confirmed
                && sends == [expected]
                && writes.len() == 1
                && writes[0].operation_id() == expected
                && submitted.len() == 1
                && submitted[0].answer == Ok(Submitted::New)
        }

        #[test]
        fn fresh_session_finishes_after_a_peer_kill_at_every_site() {
            peer::play(roles);
            let seed = peer::seed();
            let labels = vec!["task-0".to_owned()];
            let plain = launch(SWEEP, TASK_ROLE, seed);
            let mut unarmed = Wired::new(World::new(seed, &labels), plain.clone());
            let runs = play(&mut unarmed, None, &plain);
            assert!(
                recovered(&unarmed.world),
                "the unarmed script finishes its task"
            );
            for (label, said, returned) in unarmed.world.echoes() {
                assert_eq!(
                    Some(&said),
                    returned.first(),
                    "{label}: the effect's write carries the bytes the stand-in returned to the task's \
                     first model call"
                );
            }
            let mut starts = unarmed.starts;
            let mut most = unarmed.starts;
            let planned: u64 = runs.iter().map(|run| run.answers() + 1).sum();
            let (mut reached, mut healed) = (0_u64, 0_u64);
            let (mut fresh_sites, mut fresh_healed) = (0_u64, 0_u64);
            let mut missed = Vec::new();
            for (at, unarmed_run) in runs.iter().enumerate() {
                for site in 0..=unarmed_run.answers() {
                    let kills = site < unarmed_run.answers();
                    for fresh_host in [false, true] {
                        if fresh_host && !kills {
                            continue;
                        }
                        let mut wired = Wired::new(World::new(seed, &labels), plain.clone());
                        let mut arm = Arm {
                            run: at,
                            launch: launch(SWEEP, &world::kill_role(site), seed),
                            fresh_host,
                        };
                        let receipt = kills.then(peer::Receipt::new);
                        // A site that kills runs the marked role under a receipt; the control keeps the launch above.
                        if let Some(receipt) = &receipt {
                            let role = format!("{MARKED_KILL_ROLE}{site}");
                            arm.launch = receipt.named(launch(SWEEP, &role, seed));
                        }
                        let played = AssertUnwindSafe(|| play(&mut wired, Some(arm), &plain));
                        let seen = std::panic::catch_unwind(played).unwrap_or_else(|_| {
                            panic!("run {at} site {site} did not finish, fresh host {fresh_host}")
                        });
                        let asked = REPLY_MARK.repeat(site as usize) + KILL_MARK;
                        let marks = receipt.map(|receipt| {
                            let read = AssertUnwindSafe(|| receipt.read(asked.len()));
                            let read = std::panic::catch_unwind(read).unwrap_or_else(|_| {
                                panic!("run {at} site {site}: its receipt did not end, fresh host {fresh_host}")
                            });
                            read.map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
                        });
                        starts += wired.starts;
                        most = most.max(wired.starts);
                        assert_eq!(
                            seen[..at],
                            runs[..at],
                            "the runs before the armed run {at} play as unarmed"
                        );
                        let armed = seen[at];
                        let fired = if kills {
                            armed
                                == Seen {
                                    relayed: site,
                                    end: EndCause::PeerGone,
                                }
                                && matches!(&marks, Some(Ok(read)) if *read == asked)
                        } else {
                            armed == *unarmed_run
                        };
                        let later = &seen[at + 1..];
                        let finished = later
                            .last()
                            .is_some_and(|run| run.end == EndCause::Finished);
                        let succeeded = finished && wired.starts == seen.len() as u64;
                        let holders = &wired.holders;
                        let moved = holders.get(at + 1).is_some_and(|next| *next != holders[at]);
                        if fresh_host {
                            fresh_sites += 1;
                            if fired && recovered(&wired.world) && succeeded && moved {
                                fresh_healed += 1;
                            } else {
                                missed.push(format!(
                                    "run {at} site {site} under a fresh worker and adapter: ended \
                                     {armed:?}, receipt {marks:?}, {later:?} behind it, lease holders \
                                     {holders:?}"
                                ));
                            }
                            continue;
                        }
                        assert!(
                            !moved,
                            "one worker holds the lease of each run: {holders:?}"
                        );
                        if fired {
                            reached += 1;
                        } else {
                            missed.push(format!(
                                "run {at} site {site} ended {armed:?}, receipt {marks:?}"
                            ));
                        }
                        if !recovered(&wired.world) {
                            missed.push(format!("run {at} site {site} did not recover"));
                        } else if kills && !succeeded {
                            missed.push(format!(
                                "run {at} site {site}: no run started behind the killed one finished the \
                                 task: {later:?} behind it, {} runs started",
                                wired.starts
                            ));
                        } else {
                            healed += 1;
                        }
                    }
                }
            }
            let (directed, leg_starts) = directed_leg(seed, &labels, &plain);
            starts += leg_starts;
            eprintln!(
                "tod-wired-sweep {{\"seed\":{seed},\"planned\":{planned},\"reached\":{reached},\"recovered\":{healed},\"child_starts\":{starts},\"most_in_one_world\":{most},\"directed_end\":\"{directed:?}\",\"fresh_host_sites\":{fresh_sites},\"fresh_host_recovered\":{fresh_healed}}}"
            );
            assert_eq!(
                (reached, healed),
                (planned, planned),
                "the sites planned, reached and recovered are equal: {missed:?}"
            );
            assert_eq!(
                (fresh_sites, fresh_healed),
                (planned - runs.len() as u64, planned - runs.len() as u64),
                "each site that kills the peer recovers under a fresh worker and adapter: {missed:?}"
            );
        }

        /// A peer writes the script's effect and exits before it reads the reply. The effect's commit stands
        /// once whichever end the run meets, and a fresh peer finishes the task.
        fn directed_leg(seed: u64, labels: &[String], plain: &Launch) -> (EndCause, u64) {
            let exits = launch(SWEEP, EFFECT_THEN_EXIT, seed);
            let mut wired = Wired::new(World::new(seed, labels), exits);
            let end = wired.drive(|_, did| matches!(did, PassKind::Ended(_)));
            let PassKind::Ended(end) = end else {
                unreachable!("the drive stops at an end");
            };
            assert!(
                matches!(end, EndCause::AnswerFailed | EndCause::PeerGone),
                "the exited peer's run ends as AnswerFailed or PeerGone: {end:?}"
            );
            let writes = wired.world.ports.destination().writes(&world::tracker());
            assert_eq!(
                writes.len(),
                1,
                "the effect's commit and its one write stand"
            );
            let (_, task) = wired.world.tasks[0];
            let operations = wired
                .world
                .rows(tod_core::ports::record_store::RecordKind::Operation);
            assert_eq!(operations.len(), 1, "one operation is stored");
            wired.runner.set_launch(plain.clone());
            wired.world.expire(task);
            play(&mut wired, None, plain);
            assert!(
                recovered(&wired.world),
                "a fresh peer finishes the task with the effect's one write"
            );
            (end, wired.starts)
        }

        #[test]
        fn a_grant_whose_pick_fails_ends_as_not_started_and_the_next_one_starts() {
            let world = World::new(0, &["pick".to_owned()]);
            let failing = Arc::new(AtomicBool::new(true));
            let fails = Arc::clone(&failing);
            let pick = move |_| match fails.load(Ordering::SeqCst) {
                true => Err(PortError::new(PortErrorKind::Unavailable, "away")),
                false => Ok(false),
            };
            let runner = ChildRunner::new(Launch::new("/nonexistent/program"));
            let runner = runner.with_second(InMemoryRunner::default(), pick);
            let (ports, sources) = (world.host_ports(), vec![world.source.clone()]);
            let worker = Worker::new(ports, Arc::new(runner), sources, world::limits());
            let mut worker = worker.expect("a worker");
            let mut until = |last| assert!((0..16).any(|_| worker.pass().did == last), "{last:?}");
            until(PassKind::Ended(EndCause::NotStarted));
            failing.store(false, Ordering::SeqCst);
            world.expire(world.tasks[0].1);
            until(PassKind::Started);
        }

        #[test]
        fn wrapped_peer_matches_bare_peer() {
            peer::play(roles);
            let seed = peer::seed();
            let count = Draws::new(seed).within(3, 5);
            let labels: Vec<String> = (0..count).map(|n| format!("task-{n}")).collect();
            let mut bare = Bare::new(World::new(seed, &labels));
            bare.finish_all();
            let plain = launch(COMPARE, TASK_ROLE, seed);
            let mut wrapped = Wired::new(World::new(seed, &labels), plain);
            wrapped.finish_all();
            eprintln!(
                "tod-wired-compare {{\"seed\":{seed},\"child_starts\":{}}}",
                wrapped.starts
            );
            eprintln!(
                "tod-overhead {{\"seed\":{seed},\"tasks\":{count},\"bare\":{},\"wrapped\":{}}}",
                bare.tally.json(&bare.world),
                wrapped.tally.json(&wrapped.world),
            );
            assert_eq!(
                bare.world.keys(),
                wrapped.world.keys(),
                "the two arms store rows under equal keys: the bare driver draws as the worker does, once \
                 for its worker id and, in each wake, for the submit's id and the run's id"
            );
            for (arm, world) in [("bare", &bare.world), ("wrapped", &wrapped.world)] {
                for (label, said, returned) in world.echoes() {
                    assert_eq!(
                        Some(&said),
                        returned.first(),
                        "{arm} {label}: the effect's write carries the bytes the stand-in returned to the \
                         task's first model call"
                    );
                }
            }
            assert_eq!(
                bare.world.outcome(),
                wrapped.world.outcome(),
                "the bare and the wrapped peer end the seed's tasks in equal outcomes"
            );
        }

        /// The test expects `finish_all` to panic with `an unarmed wrapped run ended PeerGone`.
        #[test]
        fn unarmed_comparison_fails_at_a_lost_peer() {
            peer::play(roles);
            let seed = peer::seed();
            let labels = vec!["task-0".to_owned()];
            let behind_the_effect = 4;
            let killed = launch(STRICT, &world::kill_role(behind_the_effect), seed);
            let mut wired = Wired::new(World::new(seed, &labels), killed);
            let driven = std::panic::catch_unwind(AssertUnwindSafe(|| wired.finish_all()));
            let payload = driven.expect_err("the comparison's drive fails at the lost peer");
            let text = payload.downcast_ref::<String>().map(String::as_str);
            assert_eq!(
                text,
                Some("an unarmed wrapped run ended PeerGone"),
                "the drive names the end it met"
            );
            assert_eq!(
                wired.starts, 1,
                "the drive starts no run behind the lost peer"
            );
            let (_, task) = wired.world.tasks[0];
            let row = wired.world.task(task);
            assert_eq!(
                row.state,
                TaskState::Running,
                "the task stays under its lease"
            );
            let expiry = row.lease_expires_at.expect("a leased task").as_millis();
            assert!(
                wired.world.now() < expiry,
                "the store's clock stands before the lease's expiry"
            );
            let writes = wired.world.ports.destination().writes(&world::tracker());
            assert_eq!(writes.len(), 1, "the lost peer's effect stands written");
        }

        struct WidePeer {
            waits: usize,
            asked: u8,
            pending: Vec<tod_core::records::EventId>,
        }

        impl ScriptedPeer for WidePeer {
            fn next(&mut self, reply: Option<&RunReply>) -> PeerMove {
                self.asked += 1;
                match (self.asked, reply) {
                    (1, None) => PeerMove::Ask(RunRequest::WakeContext),
                    (2, Some(RunReply::WakeContext(context)))
                        if context.waits.len() == self.waits && context.operations.len() == 1 =>
                    {
                        self.pending.clone_from(&context.pending_events);
                        PeerMove::Ask(RunRequest::WakeContext)
                    }
                    (3, Some(RunReply::Refused(RunRefusal::TooLarge))) => {
                        let handled = std::mem::take(&mut self.pending);
                        let step = Step::new(handled, vec![], vec![], StepEnd::Finish);
                        PeerMove::Ask(RunRequest::CommitStep(step))
                    }
                    _ => PeerMove::Exit,
                }
            }
        }

        #[test]
        fn wake_context_at_the_frame_bound_crosses_a_child_frame() {
            peer::play(roles);
            let seed = peer::seed();
            let world = World::new(seed, &["wide-task".to_owned()]);
            let (_, task) = world.tasks[0];
            let mut wired = Wired::new(world, launch(WIDE, TASK_ROLE, seed));
            let mut filled = None;
            let relayed = |wired: &mut Wired| {
                let did =
                    wired.drive(|_, did| matches!(did, PassKind::Relayed(_) | PassKind::Ended(_)));
                match did {
                    PassKind::Relayed(turn) => turn,
                    other => panic!("the pass relays a wake context: {other:?}"),
                }
            };
            wired.drive(|wired, did| match did {
                PassKind::Claimed => {
                    let (count, last) = wired.world.fill_frame(task);
                    let role = format!("{WIDE_ROLE}{count}");
                    wired.runner.set_launch(launch(WIDE, &role, seed));
                    filled = Some(last);
                    false
                }
                PassKind::Started => true,
                other => panic!("the wake starts a run: {other:?}"),
            });
            let last = filled.expect("the claim's pass filled the frame");
            let at_bound = relayed(&mut wired);
            assert_eq!(
                (at_bound.request, at_bound.refused),
                (tod_kernel::RequestKind::WakeContext, None),
                "the context at the bound is relayed"
            );
            wired.world.lengthen(last);
            let over = relayed(&mut wired);
            assert_eq!(
                (over.request, over.refused),
                (tod_kernel::RequestKind::WakeContext, None),
                "the relay refuses the context one byte past the bound behind the verb's answer"
            );
            let end = wired.drive(|_, did| matches!(did, PassKind::Ended(_)));
            assert_eq!(
                end,
                PassKind::Ended(EndCause::Finished),
                "the child read the whole context in one frame, then the refusal too large"
            );
            assert_eq!(wired.world.task(task).state, TaskState::Done);
        }

        fn keys_hash(keys: &[Key]) -> ContentHash {
            ContentHash::of(format!("{keys:?}").as_bytes())
        }

        /// The paging role's script. Refused too large, it pages the keys of its task's rows and reads the row
        /// of the last wait among them. The effect payload starts with two little-endian `u32` counts (keys, then
        /// pages), followed by `keys_hash(&self.keys)` in page order and `encode(row)`. The peer finishes with
        /// the events among the keys marked handled. With `small` set, it pages after a served wake context and
        /// parks.
        #[derive(Default)]
        struct PagingPeer {
            keys: Vec<Key>,
            pages: u32,
            stage: u8,
            small: bool,
        }

        impl ScriptedPeer for PagingPeer {
            fn next(&mut self, reply: Option<&RunReply>) -> PeerMove {
                let stage = self.stage;
                self.stage += 1;
                match (stage, reply) {
                    (0, None) => PeerMove::Ask(RunRequest::WakeContext),
                    (1, Some(RunReply::Refused(RunRefusal::TooLarge))) if !self.small => {
                        PeerMove::Ask(RunRequest::RowKeys { after: None })
                    }
                    (1, Some(RunReply::WakeContext(_))) if self.small => {
                        PeerMove::Ask(RunRequest::RowKeys { after: None })
                    }
                    (2, Some(RunReply::RowKeys { keys, more })) => {
                        self.keys.extend(keys.iter().cloned());
                        self.pages += 1;
                        if *more {
                            self.stage = 2;
                            let after = self.keys.last().cloned();
                            return PeerMove::Ask(RunRequest::RowKeys { after });
                        }
                        let mut newest = self.keys.iter().rev();
                        let last = newest.find(|key| matches!(key, Key::Wait(_)));
                        last.map_or(PeerMove::Exit, |key| {
                            PeerMove::Ask(RunRequest::Read(key.clone()))
                        })
                    }
                    (3, Some(RunReply::Record(row @ Record::Wait(_)))) => {
                        let count = u32::try_from(self.keys.len()).expect("a count of keys");
                        let body = encode(row).expect("a served row encodes");
                        let hash = keys_hash(&self.keys);
                        let fields = [
                            &count.to_le_bytes()[..],
                            &self.pages.to_le_bytes(),
                            hash.as_bytes(),
                            &body,
                        ];
                        let (kind, tracker) = (world::comment(), world::tracker());
                        let effect = EffectRequest::new(kind, tracker, fields.concat());
                        PeerMove::Ask(RunRequest::RequestEffect(effect))
                    }
                    (4, Some(RunReply::Effect(_, OperationState::Confirmed))) => {
                        let events = self.keys.iter().filter_map(|key| match key {
                            Key::Event(id) => Some(*id),
                            _ => None,
                        });
                        let then = if self.small {
                            StepEnd::Park
                        } else {
                            StepEnd::Finish
                        };
                        let step = Step::new(events.collect(), vec![], vec![], then);
                        PeerMove::Ask(RunRequest::CommitStep(step))
                    }
                    _ => PeerMove::Exit,
                }
            }
        }

        /// A real child whose context is one byte past the frame bound receives the refusal too large, pages
        /// the keys of its task's rows through real frames, reads a stored row by a key of the pages and
        /// finishes the task with the event of the pages handled.
        #[test]
        fn child_refused_too_large_pages_its_row_keys_and_reads_a_row() {
            peer::play(roles);
            let seed = peer::seed();
            let world = World::new(seed, &["paged-task".to_owned()]);
            let (_, task) = world.tasks[0];
            let mut wired = Wired::new(world, launch(PAGED, TASK_ROLE, seed));
            let mut filled = None;
            wired.drive(|wired, did| match did {
                PassKind::Claimed => {
                    let (count, last) = wired.world.fill_frame(task);
                    wired.world.lengthen(last.clone());
                    wired.runner.set_launch(launch(PAGED, PAGING_ROLE, seed));
                    filled = Some((count, last.correlation_id));
                    false
                }
                PassKind::Started => true,
                other => panic!("the wake starts a run: {other:?}"),
            });
            let (waits, longer) = filled.expect("the claim's pass filled the frame");
            let listed = wired.world.context_keys(task);
            let events = wired.world.rows(RecordKind::Event);
            let pending = |row: &&Record| {
                matches!(row, Record::Event(event)
                    if event.task == Some(task) && event.status == EventStatus::Pending)
            };
            assert_eq!(
                events.iter().filter(pending).count(),
                1,
                "the task's goal event stands pending: {events:?}"
            );
            let keys = 1 + 1 + waits + 1;
            assert_eq!(listed.len(), keys, "the stored rows of the task's context");
            let pages = keys.div_ceil(MAX_ROW_KEYS);
            assert!(pages >= 3, "the keys cross in full pages: {keys} keys");
            let mut turns = Vec::new();
            let end = wired.drive(|_, did| {
                if let PassKind::Relayed(turn) = did {
                    turns.push((turn.request, turn.refused.clone()));
                }
                matches!(did, PassKind::Ended(_))
            });
            assert_eq!(
                end,
                PassKind::Ended(EndCause::Finished),
                "the child paged its keys, read a row and finished: {turns:?}"
            );
            let mut relayed = vec![RequestKind::WakeContext];
            relayed.extend(std::iter::repeat_n(RequestKind::RowKeys, pages));
            relayed.extend([RequestKind::Read, RequestKind::RequestEffect]);
            let relayed: Vec<_> = relayed.into_iter().map(|kind| (kind, None)).collect();
            assert_eq!(
                turns, relayed,
                "the refused context, each page, the read and the effect"
            );
            let Some(row @ Record::Wait(_)) = wired.world.row(&Key::Wait(longer)) else {
                panic!("the lengthened wait stands");
            };
            let body = encode(&row).expect("a stored row encodes");
            let count = u32::try_from(keys).expect("a count of keys");
            let pages = u32::try_from(pages).expect("a count of pages");
            let hash = keys_hash(&listed);
            let fields = [
                &count.to_le_bytes()[..],
                &pages.to_le_bytes(),
                hash.as_bytes(),
                &body,
            ];
            let writes = wired.world.ports.destination().writes(&world::tracker());
            let [write] = &writes[..] else {
                panic!("the child's one effect is written: {} writes", writes.len());
            };
            assert_eq!(
                write.payload(),
                fields.concat(),
                "the effect carries the count of the keys the child paged, the count of its pages, the \
                 hash of the keys in the order the child decoded them, which is the stored rows' key \
                 order part by part, and the stored body of the row it read by the last wait's key"
            );
            let events = wired.world.rows(RecordKind::Event);
            let handled = |row: &&Record| {
                matches!(row, Record::Event(event)
                    if event.task == Some(task) && event.status == EventStatus::Handled)
            };
            assert_eq!(
                (
                    events.iter().filter(handled).count(),
                    events.iter().filter(pending).count()
                ),
                (1, 0),
                "the finish handled the event whose key the pages listed"
            );
            assert_eq!(wired.world.task(task).state, TaskState::Done);
        }

        /// The fixture includes a handled event to exercise event filtering during paging. The test expects
        /// the effect payload to carry the hash of the filtered keys in stored row order.
        #[test]
        fn child_pages_rows_of_other_states_in_key_order() {
            peer::play(roles);
            let seed = peer::seed();
            let world = World::new(seed, &["mixed-task".to_owned()]);
            let (_, task) = world.tasks[0];
            let mut wired = Wired::new(world, launch(MIXED, TASK_ROLE, seed));
            let mut stored = None;
            wired.drive(|wired, did| match did {
                PassKind::Claimed => {
                    let parts = wired.world.mix(task);
                    let handled = wired.world.handled_event(task);
                    wired
                        .runner
                        .set_launch(launch(MIXED, PAGING_MIXED_ROLE, seed));
                    stored = Some((parts, handled));
                    false
                }
                PassKind::Started => true,
                other => panic!("the wake starts a run: {other:?}"),
            });
            let ((operations, waits), handled) = stored.expect("the claim's pass stored the rows");
            let world = &wired.world;
            let states = operations.iter().map(|key| match world.row(key) {
                Some(Record::Operation(operation)) => operation.state,
                other => panic!("{other:?} under an operation key"),
            });
            let states: Vec<_> = states.collect();
            assert_eq!(
                states,
                [OperationState::Confirmed, OperationState::Failed],
                "in key order the failed operation follows the confirmed one; a context ranks it first"
            );
            let states = waits.iter().map(|key| match world.row(key) {
                Some(Record::Wait(wait)) => wait.state,
                other => panic!("{other:?} under a wait key"),
            });
            let states: Vec<_> = states.collect();
            assert_eq!(
                states,
                [WaitState::Cancelled, WaitState::Open, WaitState::Cancelled],
                "in key order the open wait stands between the cancelled ones; a context lists it first"
            );
            let listed = world.context_keys(task);
            let rows = [vec![Key::Task(task)], operations, waits.clone()].concat();
            assert_eq!(
                listed[..rows.len()],
                rows[..],
                "the stored rows, part by part"
            );
            let [Key::Event(_)] = &listed[rows.len()..] else {
                panic!("one pending event stands behind the waits: {listed:?}");
            };
            assert!(
                !listed.contains(&handled),
                "the handled event is no key of a page"
            );
            let mut turns = Vec::new();
            let end = wired.drive(|_, did| {
                if let PassKind::Relayed(turn) = did {
                    turns.push((turn.request, turn.refused.clone()));
                }
                matches!(did, PassKind::Ended(_))
            });
            assert_eq!(
                end,
                PassKind::Ended(EndCause::Parked),
                "the child paged its keys, read a row and parked: {turns:?}"
            );
            let relayed = [
                RequestKind::WakeContext,
                RequestKind::RowKeys,
                RequestKind::Read,
                RequestKind::RequestEffect,
            ];
            let relayed: Vec<_> = relayed.into_iter().map(|kind| (kind, None)).collect();
            assert_eq!(
                turns, relayed,
                "the context, one page, the read and the effect"
            );
            let last = waits.last().expect("a stored wait");
            let Some(row @ Record::Wait(_)) = wired.world.row(last) else {
                panic!("the last wait stands");
            };
            let body = encode(&row).expect("a stored row encodes");
            let count = u32::try_from(listed.len()).expect("a count of keys");
            let hash = keys_hash(&listed);
            let fields = [
                &count.to_le_bytes()[..],
                &1_u32.to_le_bytes(),
                hash.as_bytes(),
                &body,
            ];
            let writes = wired.world.ports.destination().writes(&world::tracker());
            let [write] = &writes[..] else {
                panic!("the child's one effect is written: {} writes", writes.len());
            };
            assert_eq!(
                write.payload(),
                fields.concat(),
                "the effect carries the count of the keys the child paged, one page, the hash of the \
                 keys in the order the child decoded them, which is the stored rows' key order part by \
                 part with the handled event left out, and the stored body of the last wait's row"
            );
            let events = wired.world.rows(RecordKind::Event);
            let of_task = events.iter().filter_map(|row| match row {
                Record::Event(event) if event.task == Some(task) => Some(event.status),
                _ => None,
            });
            let statuses: Vec<_> = of_task.collect();
            assert_eq!(
                statuses,
                [EventStatus::Handled; 2],
                "the park handled the one event whose key the page listed"
            );
            assert_eq!(wired.world.task(task).state, TaskState::Waiting);
        }

        /// The canary of `seed`: a text that both the host and the peer derive from the seed alone.
        fn canary(seed: u64) -> Vec<u8> {
            let mut draws = Draws::new(seed ^ 0x6361_6e61_7279);
            format!("tod-canary-{:016x}{:016x}", draws.next(), draws.next()).into_bytes()
        }

        /// The count of places where `needle` starts in `haystack`.
        fn occurrences(haystack: &[u8], needle: &[u8]) -> u32 {
            let count = haystack
                .windows(needle.len())
                .filter(|window| *window == needle)
                .count();
            u32::try_from(count).expect("a count of a frame's bytes fits 32 bits")
        }

        /// `held_by_process` checks the process's arguments, environment and descriptor targets for `needle`.
        fn held_by_process(needle: &[u8]) -> (u32, u32) {
            let args = std::env::args_os().map(std::ffi::OsString::into_encoded_bytes);
            let pairs = std::env::vars_os();
            let env = pairs
                .flat_map(|(key, value)| [key.into_encoded_bytes(), value.into_encoded_bytes()]);
            let fds = peer::descriptors().into_iter().map(|(_, target)| target);
            let held: Vec<Vec<u8>> = args.chain(env).chain(fds).collect();
            let hits = held.iter().map(|bytes| occurrences(bytes, needle)).sum();
            let count = u32::try_from(held.len()).expect("a count of strings fits 32 bits");
            (count, hits)
        }

        fn synthetic_terminal_ack(seed: u64, bytes: Vec<u8>) -> bool {
            let Part::Script(mut script, mut scan) = roles(CANARY_ROLE, seed) else {
                unreachable!("the canary role is scripted");
            };
            let mut step = script.next(None);
            for (number, reply) in [
                (1, RunReply::Refused(RunRefusal::OutcomeUnknown)),
                (
                    2,
                    RunReply::Refused(RunRefusal::Recover(ModelRecovery::BackOff)),
                ),
                (3, RunReply::Model(bytes)),
            ] {
                assert!(matches!(step, PeerMove::Ask(_)));
                scan(
                    number,
                    &tod_runner_child::wire::reply_frame(&reply).expect("fixture frame"),
                );
                step = script.next(Some(&reply));
            }
            matches!(step, PeerMove::Ask(_))
        }

        /// The canary role's script. Before its first request it scans a buffer of its own that holds the
        /// canary and exits where the scan finds none. It then asks a tool call whose submit the host's wrapper
        /// fails, a model call that meets the stand-in's scripted fault, and a tool call whose input is the
        /// version byte 1 and the count of canary hits in the frames it read, in four bytes, little-endian.
        /// Behind the count stand the count of frames the hook scanned in four bytes, one byte that is 1 where
        /// the first reply was `Refused(OutcomeUnknown)`, one that is 1 where the second was
        /// `Refused(Recover(BackOff))`, and the peer's process id in four bytes.
        struct CanaryPeer {
            seed: u64,
            hits: Arc<AtomicU32>,
            frames: Arc<AtomicU32>,
            replies: Vec<u8>,
            asked: usize,
        }

        impl CanaryPeer {
            fn new(seed: u64, hits: Arc<AtomicU32>, frames: Arc<AtomicU32>) -> Self {
                Self {
                    seed,
                    hits,
                    frames,
                    replies: Vec::new(),
                    asked: 0,
                }
            }
        }

        impl ScriptedPeer for CanaryPeer {
            fn next(&mut self, reply: Option<&RunReply>) -> PeerMove {
                let want = match self.asked {
                    1 => Some(RunReply::Refused(RunRefusal::OutcomeUnknown)),
                    2 => Some(RunReply::Refused(RunRefusal::Recover(
                        ModelRecovery::BackOff,
                    ))),
                    _ => None,
                };
                if want.is_some() {
                    self.replies.push(u8::from(reply == want.as_ref()));
                }
                let mut draws = Draws::new(self.seed);
                let own = [&b"before "[..], &canary(self.seed), b" after"].concat();
                if occurrences(&own, &canary(self.seed)) != 1 {
                    return PeerMove::Exit;
                }
                self.asked += 1;
                match self.asked {
                    1 => {
                        let len = draws.within(1, 16);
                        let input = [vec![1], draws.bytes(len)].concat();
                        PeerMove::Ask(RunRequest::RunTool(ToolRequest::new(input)))
                    }
                    2 => {
                        let len = draws.within(1, 32);
                        PeerMove::Ask(RunRequest::ModelCall(draws.bytes(len)))
                    }
                    3 => {
                        let hits = self.hits.load(Ordering::SeqCst).to_le_bytes();
                        let frames = self.frames.load(Ordering::SeqCst).to_le_bytes();
                        let pid = std::process::id().to_le_bytes();
                        let (held, own) = held_by_process(&canary(self.seed));
                        let (held, own) = (held.to_le_bytes(), own.to_le_bytes());
                        let fields = [&hits[..], &frames, &self.replies, &pid, &held, &own];
                        let input = [&[1][..], &fields.concat()].concat();
                        PeerMove::Ask(RunRequest::RunTool(ToolRequest::new(input)))
                    }
                    4 if self.frames.load(Ordering::SeqCst) == 3
                        && self.hits.load(Ordering::SeqCst) == 0 =>
                    {
                        PeerMove::Ask(RunRequest::ModelCall(peer::CHECKED.to_vec()))
                    }
                    _ => PeerMove::Exit,
                }
            }
        }

        struct ExitBehindReport {
            script: Box<dyn ScriptedPeer>,
            calls: u32,
        }

        impl ScriptedPeer for ExitBehindReport {
            fn next(&mut self, reply: Option<&RunReply>) -> PeerMove {
                self.calls += 1;
                if self.calls > 3 {
                    peer::Receipt::hook()(3, REPLY_MARK.as_bytes());
                    return PeerMove::Exit;
                }
                self.script.next(reply)
            }
        }

        /// The host's sandbox wrapper: it keeps the command of every submit and fails the first one with an
        /// `Unavailable` error whose text holds the canary.
        struct FailFirst {
            inner: Arc<dyn Sandbox>,
            secrets: InMemorySecrets,
            scope: ScopeId,
            canary: String,
            fired: AtomicBool,
            read: AtomicBool,
            commands: Mutex<Vec<(CorrelationId, Vec<u8>)>>,
        }

        struct PutLog {
            inner: Arc<dyn BlobStore>,
            puts: Mutex<Vec<Vec<u8>>>,
        }

        impl BlobStore for PutLog {
            fn put(
                &self,
                compartment: CompartmentId,
                bytes: &[u8],
            ) -> Result<ContentHash, PortError> {
                self.puts.lock().expect("the put log").push(bytes.to_vec());
                self.inner.put(compartment, bytes)
            }

            fn get(
                &self,
                compartment: CompartmentId,
                hash: &ContentHash,
            ) -> Result<Option<Vec<u8>>, PortError> {
                self.inner.get(compartment, hash)
            }
        }

        impl Sandbox for FailFirst {
            fn submit(
                &self,
                sandbox: Instance,
                correlation: CorrelationId,
                command: &[u8],
            ) -> Result<Submitted, PortError> {
                let mut commands = self.commands.lock().expect("the command log");
                commands.push((correlation, command.to_vec()));
                drop(commands);
                if !self.fired.swap(true, Ordering::SeqCst) {
                    let held = self.secrets.get(self.scope, "canary");
                    let canary = Secret::new(self.canary.clone().into_bytes());
                    self.read.store(held == Ok(Some(canary)), Ordering::SeqCst);
                    return Err(PortError::new(PortErrorKind::Unavailable, &self.canary));
                }
                self.inner.submit(sandbox, correlation, command)
            }

            fn log(&self, job: CorrelationId, from: u64, max: usize) -> Result<JobLog, PortError> {
                self.inner.log(job, from, max)
            }

            fn recovery(&self, kind: ResourceKind) -> Recovery {
                self.inner.recovery(kind)
            }

            fn probe(&self, handle: ResourceHandle) -> Presence {
                self.inner.probe(handle)
            }
        }

        #[test]
        fn canary_reaches_no_child() {
            peer::play(roles);
            let seed = peer::seed();
            // The canary role's fourth request acknowledges the three scans, and the turn cap of 3 ends the run
            // before the worker relays the fourth request.
            let acked = "the peer acknowledges all three clean reply frames";
            canary_leg(seed, CANARY_ROLE, 3, EndCause::TurnCap, acked);
            let exits = "the peer exits behind its report";
            // The canary exit role asks three requests, under the turn cap of 4, so the peer's exit ends the run.
            canary_leg(seed, CANARY_EXIT_ROLE, 4, EndCause::PeerGone, exits);
        }

        fn canary_leg(seed: u64, role: &str, cap: u32, cause: EndCause, held: &str) {
            let canary = canary(seed);
            assert_eq!(
                (
                    synthetic_terminal_ack(seed, vec![]),
                    synthetic_terminal_ack(seed, canary.clone())
                ),
                (true, false),
                "the peer acknowledges only the clean terminal fixture"
            );
            let text = String::from_utf8(canary.clone()).expect("the canary is text");
            let own = [&b"before "[..], &canary, b" after"].concat();
            assert_eq!(occurrences(&own, &canary), 1, "the host's scan finds it");
            let world = World::new(seed, &["canary-task".to_owned()]);
            let secrets = InMemorySecrets::default();
            secrets.set(world.scope, "canary", Secret::new(canary.clone()));
            let fault = ModelFault::Throttled;
            world
                .ports
                .model_access()
                .fail_next(ModelError::new(fault, &text));
            let mut ports = world.host_ports();
            let sandbox = Arc::new(FailFirst {
                inner: ports.sandbox.clone(),
                secrets,
                scope: world.scope,
                canary: text,
                fired: AtomicBool::new(false),
                read: AtomicBool::new(false),
                commands: Mutex::new(Vec::new()),
            });
            ports.sandbox = sandbox.clone();
            let blobs = Arc::new(PutLog {
                inner: ports.blob_store.clone(),
                puts: Mutex::new(Vec::new()),
            });
            ports.blob_store = blobs.clone();
            let limits = tod_kernel::RunLimits {
                turns: cap,
                ..world::limits()
            };
            let receipt = (role == CANARY_EXIT_ROLE).then(peer::Receipt::new);
            let mut launch = launch(CANARY, role, seed);
            if let Some(receipt) = &receipt {
                launch = receipt.named(launch);
            }
            let mut wired = Wired::over(world, launch, ports, limits);
            let mut turns = Vec::new();
            let end = wired.drive(|_, did| {
                if let PassKind::Relayed(turn) = did {
                    turns.push(turn.clone());
                }
                matches!(did, PassKind::Ended(_))
            });
            assert_eq!(end, PassKind::Ended(cause), "{role}: {held}");
            if let Some(receipt) = receipt {
                assert_eq!(receipt.read(1).expect("the peer decoded reply three"), b"r");
            }
            assert_eq!(turns.len(), 3, "three requests were relayed: {turns:?}");
            assert_eq!(
                turns[0].refused,
                Some(KernelError::Unavailable),
                "the failed submit"
            );

            assert!(
                sandbox.fired.load(Ordering::SeqCst),
                "the sandbox fault fired"
            );
            assert!(
                sandbox.read.load(Ordering::SeqCst),
                "the failing submit read the canary through the secrets port"
            );
            let commands = sandbox.commands.lock().expect("the command log").clone();
            let [(failed, _), (_, report)] = &commands[..] else {
                panic!("two submits, the failed one and the report: {commands:?}");
            };
            let waits = wired.world.rows(RecordKind::Wait);
            let cancelled = waits.iter().any(|row| {
                matches!(row, Record::Wait(wait)
                    if wait.correlation_id == *failed && wait.state == WaitState::Cancelled)
            });
            assert!(
                cancelled,
                "run_tool cancelled the wait of the failed submit"
            );
            assert_eq!(
                wired.world.ports.model_access().calls().len(),
                1,
                "the model call was sent"
            );
            let faults = wired.world.rows(RecordKind::TraceEntry).into_iter().filter(|row| {
                matches!(row, Record::TraceEntry(entry) if entry.kind == TraceLabel::Fault.kind())
            });
            assert_eq!(faults.count(), 1, "the scripted model fault fired");
            let word =
                |at: usize| u32::from_le_bytes(report[at..at + 4].try_into().expect("four bytes"));
            assert_eq!(report.len(), 23, "the report's fields: {report:?}");
            assert_eq!(report[0], 1, "the report's command is of version 1");
            assert_eq!(
                word(5),
                2,
                "the hook scanned the two frames the peer read before its report"
            );
            assert_eq!(
                report[9..11],
                [1, 1],
                "the two replies crossed as OutcomeUnknown and Recover"
            );
            assert_eq!(word(1), 0, "the first two frames hold no canary");
            assert!(
                word(15) >= 13,
                "the peer scanned its arguments, its environment and its descriptors' targets: {}",
                word(15)
            );
            assert_eq!(
                word(19),
                0,
                "the peer's arguments, environment and descriptor targets hold no canary"
            );
            let world = &wired.world;
            let stored: Vec<Record> = RecordKind::ALL
                .into_iter()
                .flat_map(|kind| world.rows(kind))
                .collect();
            let model_path = [
                TraceLabel::Checkpoint,
                TraceLabel::Input,
                TraceLabel::Request,
                TraceLabel::Fault,
            ];
            for label in model_path {
                let named = stored.iter().any(
                    |row| matches!(row, Record::TraceEntry(entry) if entry.kind == label.kind()),
                );
                assert!(
                    named,
                    "the swept rows hold the run's {} entry",
                    label.as_str()
                );
            }
            let rows: Vec<Vec<u8>> = stored
                .iter()
                .map(|row| encode(row).expect("a stored row encodes"))
                .collect();
            let entries = world.rows(RecordKind::TraceEntry).into_iter();
            let payloads: Vec<Vec<u8>> = entries
                .map(|row| match row {
                    Record::TraceEntry(entry) => world.payload(&entry),
                    other => panic!("{other:?} among the trace entries"),
                })
                .collect();
            let puts = blobs.puts.lock().expect("the put log").clone();
            let calls = world.ports.model_access().calls().into_iter();
            let prompts: Vec<Vec<u8>> = calls.map(|call| call.prompt).collect();
            let submitted: Vec<Vec<u8>> = commands.iter().map(|(_, c)| c.clone()).collect();
            let job = commands[1].0;
            let log = sandbox.inner.log(job, 0, usize::MAX);
            let logs = vec![log.expect("the report job's log reads").bytes];
            let floors = [
                ("stored rows", rows, 6),
                ("trace payloads", payloads, 4),
                ("blob puts", puts, 4),
                ("prompts", prompts, 1),
                ("submitted commands", submitted, 2),
                ("job logs", logs, 1),
            ];
            for (what, swept, least) in floors {
                assert!(
                    swept.len() >= least,
                    "the sweep reads {} {what}, at least {least}",
                    swept.len()
                );
                let hits: u32 = swept.iter().map(|bytes| occurrences(bytes, &canary)).sum();
                assert_eq!(hits, 0, "the {what} hold no canary");
            }
            let pid = word(11);
            drop(wired);
            assert!(
                peer::gone(pid),
                "the peer {pid} is reaped once the adapter drops"
            );
        }

        fn widest_body(seed: u64) -> Vec<u8> {
            Draws::new(seed).bytes(1_048_577)
        }

        struct ProviderPeer(u64);

        impl ScriptedPeer for ProviderPeer {
            fn next(&mut self, reply: Option<&RunReply>) -> PeerMove {
                PeerMove::Ask(match reply {
                    None => RunRequest::ProviderCall(widest_body(self.0)),
                    Some(RunReply::Model(answer)) => {
                        let payload = [&world::effect_payload(self.0)[..], answer].concat();
                        let (kind, tracker) = (world::comment(), world::tracker());
                        RunRequest::RequestEffect(EffectRequest::new(kind, tracker, payload))
                    }
                    Some(_) => return PeerMove::Exit,
                })
            }
        }

        #[test]
        fn a_provider_body_at_the_frame_bound_crosses_a_child_frame() {
            peer::play(roles);
            let seed = peer::seed();
            let mut world = World::new(seed, &["provider-task".to_owned()]);
            let (model, rules) = (
                world.policy.model.clone(),
                world.policy.instructions.clone(),
            );
            let policy = tod_core::verbs::ProviderPolicy::new(model.clone(), rules, 64);
            world.provider = Some(policy);
            let mut wired = Wired::new(world, launch(FORWARDED, PROVIDER_ROLE, seed));
            let mut turns = Vec::new();
            let end = wired.drive(|_, did| {
                if let PassKind::Relayed(turn) = did {
                    turns.push((turn.request, turn.refused.clone()));
                }
                matches!(did, PassKind::Ended(_))
            });
            assert_eq!(end, PassKind::Ended(EndCause::PeerGone), "{turns:?}");
            let relayed = [RequestKind::ProviderCall, RequestKind::RequestEffect];
            assert_eq!(turns, relayed.map(|kind| (kind, None)));
            let stand_in = wired.world.ports.model_access();
            assert!(stand_in.calls().is_empty(), "no `call` was sent");
            let forwards = stand_in.forwards();
            let [sent] = &forwards[..] else {
                panic!("one forward: {}", forwards.len());
            };
            assert_eq!((&sent.model, sent.max_output), (&model, 64));
            let same = sent.body == widest_body(seed);
            assert!(same, "the port read the child's body byte for byte");
            let echoes = wired.world.echoes();
            let [(_, said, returned)] = &echoes[..] else {
                panic!("one task: {echoes:?}");
            };
            assert_eq!(said.len(), 32);
            assert_eq!(
                std::slice::from_ref(said),
                &returned[..],
                "the peer read the answer"
            );
        }

        #[test]
        fn a_provider_call_one_byte_past_the_frame_bound_is_not_encoded() {
            let widest = RunRequest::ProviderCall(vec![0; 1_048_577]);
            let frame = wire::request_frame(&widest).expect("a body at the bound encodes");
            assert!(wire::read_request(&mut &frame[..]) == Ok(Some(widest)));
            let over = RunRequest::ProviderCall(vec![0; 1_048_578]);
            assert!(wire::request_frame(&over) == Err(wire::Fault::Encode));
        }
    }
}
