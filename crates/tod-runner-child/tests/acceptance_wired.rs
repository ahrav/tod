//! The wired acceptance cases step the kernel's worker over `ChildRunner`, whose peer is this test binary
//! started again under a role. Each case reads `TOD_SEED` and draws its whole workload from it.

#[path = "support/peer.rs"]
mod peer;
#[path = "support/world.rs"]
mod world;

mod acceptance {
    mod p5 {
        use tod_core::ports::sandbox::Submitted;
        use tod_core::records::{OperationId, OperationState, TaskState};
        use tod_core::run::RunRequest;
        use tod_kernel::{EndCause, PassKind};
        use tod_runner_child::Launch;

        use crate::peer::{self, Draws, GRACE, Part, Peer};
        use crate::world::{self, Bare, TASK_ROLE, Wired, World};

        const PREFIX: &str = "acceptance::p5::";
        const SWEEP: &str = "fresh_session_finishes_after_a_peer_kill_at_every_site";
        const COMPARE: &str = "wrapped_peer_matches_bare_peer";
        /// The directed leg's role writes the script's effect as its first request and exits before it reads
        /// the reply.
        const EFFECT_THEN_EXIT: &str = "effect-then-exit";

        fn roles(role: &str, seed: u64) -> Part {
            match role {
                EFFECT_THEN_EXIT => Part::Peer(Box::new(move |peer: &mut Peer| {
                    peer.send(&RunRequest::RequestEffect(world::effect(seed)));
                })),
                other => {
                    world::role(other, seed).unwrap_or_else(|| panic!("no role is named {other}"))
                }
            }
        }

        fn launch(name: &str, role: &str, seed: u64) -> Launch {
            peer::launch(&format!("{PREFIX}{name}"), role, seed, GRACE)
        }

        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        struct Seen {
            relayed: u64,
            end: EndCause,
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
        /// `plain`.
        fn play(wired: &mut Wired, arm: Option<(usize, Launch)>, plain: &Launch) -> Vec<Seen> {
            let mut runs = Vec::new();
            let mut relayed = 0;
            wired.drive(|wired, did| {
                let started = runs.len();
                match did {
                    PassKind::Claimed => {
                        if let Some((run, armed)) = &arm
                            && *run == started
                        {
                            wired.runner.set_launch(armed.clone());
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
                            _ => {
                                let task = wired.current.expect("a claimed task");
                                wired.world.expire(task);
                            }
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
            let submitted = world.ports.sandbox().submitted();
            task.state == TaskState::Done
                && operation.state == OperationState::Confirmed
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
            let mut starts = unarmed.starts;
            let mut most = unarmed.starts;
            let planned: u64 = runs.iter().map(|run| run.answers() + 1).sum();
            let (mut reached, mut healed) = (0_u64, 0_u64);
            for (at, unarmed_run) in runs.iter().enumerate() {
                for site in 0..=unarmed_run.answers() {
                    let mut wired = Wired::new(World::new(seed, &labels), plain.clone());
                    let armed = launch(SWEEP, &world::kill_role(site), seed);
                    let seen = play(&mut wired, Some((at, armed)), &plain);
                    starts += wired.starts;
                    most = most.max(wired.starts);
                    assert_eq!(
                        seen[..at],
                        runs[..at],
                        "the runs before the armed run {at} play as unarmed"
                    );
                    let armed = seen[at];
                    let fired = if site < unarmed_run.answers() {
                        armed
                            == Seen {
                                relayed: site,
                                end: EndCause::PeerGone,
                            }
                    } else {
                        armed == *unarmed_run
                    };
                    assert!(
                        fired,
                        "the run {at} armed at site {site} ends as {armed:?} against the unarmed {unarmed_run:?}"
                    );
                    reached += 1;
                    assert!(
                        recovered(&wired.world),
                        "a fresh peer finishes the task after the kill at run {at}, site {site}"
                    );
                    healed += 1;
                }
            }
            let (directed, leg_starts) = directed_leg(seed, &labels, &plain);
            starts += leg_starts;
            eprintln!(
                "tod-wired-sweep {{\"seed\":{seed},\"planned\":{planned},\"reached\":{reached},\"recovered\":{healed},\"child_starts\":{starts},\"most_in_one_world\":{most},\"directed_end\":\"{directed:?}\"}}"
            );
            assert_eq!(
                (reached, healed),
                (planned, planned),
                "the sites planned, reached and recovered are equal"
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
                bare.world.outcome(),
                wrapped.world.outcome(),
                "the bare and the wrapped peer end the seed's tasks in equal outcomes"
            );
        }
    }
}
