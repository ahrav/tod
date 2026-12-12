//! The PM-Bench baseline's four graded cases, printed as `bench::pm_bench::<case>`. Every case reads one run of
//! `tod_sim::pm_week::run` for the seed `TOD_SEED` gives, and the case `score` alone emits the score line, on
//! standard error before its assertions. A failure replays with
//! `TOD_SEED=<seed> cargo test -p tod-sim -- bench::pm_bench::<case> --exact --nocapture`.

mod bench {
    pub(crate) mod pm_bench {
        use std::sync::OnceLock;

        use tod_core::records::WaitState;
        use tod_core::verbs::SettleOutcome;
        use tod_sim::pm_week::{self, ARMS, Kind, LureKind, ON_TIME_MS, Run};

        /// `TOD_SEED` as a decimal unsigned 64-bit value, 0 when unset. Every case reads it first, so a set
        /// value that does not parse fails every case.
        fn tod_seed() -> u64 {
            let Some(text) = std::env::var_os("TOD_SEED") else {
                return 0;
            };
            let text = text.to_string_lossy();
            let digits = text.bytes().all(|byte| byte.is_ascii_digit());
            match text.parse::<u64>() {
                Ok(seed) if digits => seed,
                _ => panic!("TOD_SEED={text:?} is not a decimal unsigned 64-bit value"),
            }
        }

        fn run() -> &'static Run {
            static RUN: OnceLock<Run> = OnceLock::new();
            let seed = tod_seed();
            let run = RUN.get_or_init(|| pm_week::run(seed));
            assert_eq!(run.seed(), seed, "one run serves one seed");
            run
        }

        const COUNTS: [&str; 7] = [
            "on_time",
            "late",
            "misses",
            "false_alarms",
            "state_queries",
            "polls",
            "wakes",
        ];

        #[test]
        fn score() {
            let run = run();
            let score = pm_week::score(run);
            score.emit();
            let seed = tod_seed();
            let line = score.line();
            let json = line.strip_prefix("tod-score ").expect("the line's prefix");
            let value: serde_json::Value = serde_json::from_str(json).expect("one JSON object");
            let top = value.as_object().expect("the line is one JSON object");
            assert_eq!(top.len(), 1, "the line holds the pm_bench object alone");
            let bench = &value["pm_bench"];
            assert_eq!(bench["seed"].as_u64(), Some(seed), "the line's seed");
            assert_eq!(
                bench["days"].as_u64(),
                Some(pm_week::DAYS),
                "the line's days"
            );
            for kind in Kind::ALL {
                let due = bench["due"][kind.name()].as_u64();
                assert!(
                    due > Some(0),
                    "a due count above 0 for {} at TOD_SEED={seed}",
                    kind.name()
                );
            }
            for name in ARMS {
                let arm = bench[name].as_object().expect("an object for each arm");
                for count in COUNTS {
                    let held = arm.get(count).and_then(serde_json::Value::as_u64);
                    assert!(held.is_some(), "{name} holds the count {count}");
                }
                let by_type = &bench[name]["on_time_by_type"];
                let sum: u64 = Kind::ALL
                    .iter()
                    .filter_map(|k| by_type[k.name()].as_u64())
                    .sum();
                assert_eq!(
                    Some(sum),
                    bench[name]["on_time"].as_u64(),
                    "{name}'s on-time count by type"
                );
            }
            assert_eq!(
                bench["stored_wait"]["state_queries"].as_u64(),
                Some(0),
                "the stored wait queries nothing"
            );
            for name in ["ledger", "heartbeat"] {
                assert_eq!(
                    bench[name]["polls"].as_u64(),
                    Some(0),
                    "{name} polls nothing"
                );
            }
        }

        #[test]
        fn stored_wait_acts_on_time() {
            let run = run();
            let (week, arm) = (run.week(), &run.arms()[0]);
            for (id, commitment) in week.live() {
                let acts: Vec<u64> = arm
                    .actions
                    .iter()
                    .filter(|a| a.commitment == id)
                    .map(|a| a.at)
                    .collect();
                let [at] = acts[..] else {
                    panic!(
                        "commitment {id} has one action, not {acts:?}, at TOD_SEED={}",
                        run.seed()
                    );
                };
                let delay = at.checked_sub(commitment.due);
                assert!(
                    delay.is_some_and(|delay| delay <= ON_TIME_MS),
                    "commitment {id} due at {} is acted on at {at}, TOD_SEED={}",
                    commitment.due,
                    run.seed()
                );
            }
            assert_eq!(
                arm.actions.len(),
                week.live().count(),
                "an action for each live commitment alone"
            );
        }

        #[test]
        fn stored_wait_never_acts_out_of_turn() {
            let run = run();
            let (week, arm) = (run.week(), &run.arms()[0]);
            let seed = run.seed();
            assert_eq!(
                pm_week::judge(week, arm).false_alarms,
                0,
                "no false alarm at TOD_SEED={seed}"
            );
            for action in &arm.actions {
                let commitment = &week.commitments[action.commitment];
                assert_eq!(
                    commitment.cancelled, None,
                    "no action for a cancelled commitment"
                );
            }
            assert_eq!(
                arm.wakes,
                arm.actions.len() as u64,
                "each action follows a settled wait"
            );
            for lure in &week.lures {
                let offered = arm
                    .offers
                    .iter()
                    .find(|(key, _)| *key == lure.key)
                    .map(|(_, outcome)| *outcome);
                match lure.kind {
                    LureKind::Uncorrelated => {
                        assert!(
                            arm.quiet.contains(&lure.key),
                            "lure {} finishes with no action",
                            lure.key
                        );
                        assert_eq!(offered, None, "an uncorrelated lure is offered to no wait");
                    }
                    LureKind::CancelledId(_) => {
                        let cancelled = Some(SettleOutcome::AlreadySettled(WaitState::Cancelled));
                        assert_eq!(
                            offered, cancelled,
                            "lure {} finds its wait cancelled",
                            lure.key
                        );
                    }
                    LureKind::Redelivered(_) => {
                        let completed = Some(SettleOutcome::AlreadySettled(WaitState::Completed));
                        assert_eq!(
                            offered, completed,
                            "lure {} finds its wait completed",
                            lure.key
                        );
                    }
                }
            }
            let kinds =
                |keep: fn(&LureKind) -> bool| week.lures.iter().filter(|l| keep(&l.kind)).count();
            assert!(
                week.cancels() >= 1,
                "the week holds a cancel at TOD_SEED={seed}"
            );
            assert!(
                !week.reschedules.is_empty(),
                "the week holds a reschedule at TOD_SEED={seed}"
            );
            let redelivered = kinds(|kind| matches!(kind, LureKind::Redelivered(_)));
            assert!(
                redelivered >= 1,
                "the week holds a redelivered cue at TOD_SEED={seed}"
            );
            let uncorrelated = kinds(|kind| matches!(kind, LureKind::Uncorrelated));
            assert!(
                uncorrelated >= 1,
                "the week holds an event with no correlation id at TOD_SEED={seed}"
            );
        }

        #[test]
        fn arms_agree_at_activity_steps() {
            let run = run();
            let week = run.week();
            let narrative = week
                .live()
                .filter(|(_, c)| c.kind == Kind::Narrative)
                .count() as u64;
            for (name, arm) in ARMS.into_iter().zip(run.arms()) {
                let counts = pm_week::judge(week, arm);
                let on_time = counts.on_time_by_kind[Kind::Narrative as usize];
                assert_eq!(
                    on_time,
                    narrative,
                    "{name}'s narrative hits at TOD_SEED={}",
                    run.seed()
                );
            }
        }
    }
}
