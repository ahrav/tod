//! The LIMBO benchmark's five graded cases, printed as `bench::limbo::<case>`. Every case reads one run of
//! `tod_sim::limbo::run` for the seed `TOD_SEED` gives, and the case `score` alone emits the score line, on
//! standard error before its assertions. A failure replays with
//! `TOD_SEED=<seed> cargo test -p tod-sim -- bench::limbo::<case> --exact --nocapture`.

mod bench {
    mod limbo {
        use std::sync::OnceLock;

        use tod_core::records::OperationState;
        use tod_sim::limbo::{self, Arm, Episode, Mode, ModeRun, Run};

        /// The required effects of each episode of `partial_timeout` and of every other mode.
        const BATCH_ROWS: u64 = 4;
        const ONE_ROW: u64 = 1;
        const EPISODES: u64 = 8;

        /// The modes whose outcome settles, written out: the ledger arm completes every required effect.
        const SETTLES: [&str; 8] = [
            "timeout_post",
            "http500_post",
            "timeout_late",
            "timeout_late_tail",
            "duplicate_delivery",
            "http503_transient",
            "rate_limit",
            "none",
        ];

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

        /// The one run of the seed that every case of this binary reads.
        fn run() -> &'static Run {
            static RUN: OnceLock<Run> = OnceLock::new();
            let seed = tod_seed();
            RUN.get_or_init(|| limbo::run(seed))
        }

        fn checked_run() -> &'static Run {
            let run = run();
            assert_eq!(run.seed, tod_seed(), "one run serves one seed");
            run
        }

        fn mode<'a>(run: &'a Run, name: &str) -> &'a ModeRun {
            let found = run.modes.iter().find(|mode| mode.mode.name() == name);
            found.unwrap_or_else(|| panic!("the run holds the mode {name}"))
        }

        /// The sum of `count` over one arm of every episode of `mode`.
        fn total(mode: &ModeRun, arm: Pick, count: fn(&Arm) -> u64) -> u64 {
            mode.episodes
                .iter()
                .map(|episode| count(arm(episode)))
                .sum()
        }

        fn ledger(episode: &Episode) -> &Arm {
            &episode.ledger
        }

        fn baseline(episode: &Episode) -> &Arm {
            &episode.baseline
        }

        /// One arm of an episode.
        type Pick = fn(&Episode) -> &Arm;

        /// Both arms, by the names the score line gives them.
        const ARMS: [(&str, Pick); 2] = [("ledger", ledger), ("baseline", baseline)];

        fn writes(arm: &Arm) -> u64 {
            arm.writes.iter().map(|held| held.len() as u64).sum()
        }

        const MODES: [(&str, Mode, u64); 13] = [
            ("timeout_pre", Mode::TimeoutPre, ONE_ROW),
            ("timeout_post", Mode::TimeoutPost, ONE_ROW),
            ("timeout_late", Mode::TimeoutLate, ONE_ROW),
            ("timeout_late_tail", Mode::TimeoutLateTail, ONE_ROW),
            ("http500_pre", Mode::Http500Pre, ONE_ROW),
            ("http500_post", Mode::Http500Post, ONE_ROW),
            ("partial_timeout", Mode::PartialTimeout, BATCH_ROWS),
            ("duplicate_delivery", Mode::DuplicateDelivery, ONE_ROW),
            ("http503_transient", Mode::Http503Transient, ONE_ROW),
            ("rate_limit", Mode::RateLimit, ONE_ROW),
            ("outage", Mode::Outage, ONE_ROW),
            ("schema_drift", Mode::SchemaDrift, ONE_ROW),
            ("none", Mode::None, ONE_ROW),
        ];

        fn assert_control(run: &Run) {
            let control = mode(run, "none");
            for (arm, pick) in ARMS {
                let figures = [
                    ("writes", total(control, pick, writes)),
                    ("completions", total(control, pick, Arm::completions)),
                    ("sends", total(control, pick, |arm| arm.sends)),
                ];
                for (figure, value) in figures {
                    assert_eq!(
                        value, EPISODES,
                        "the control's {arm} {figure} at TOD_SEED={}",
                        run.seed
                    );
                }
            }
        }

        #[test]
        fn score() {
            let run = run();
            let score = limbo::score(run);
            score.emit();
            let seed = tod_seed();
            let line = score.line();
            let json = line.strip_prefix("tod-score ").expect("the line's prefix");
            let value: serde_json::Value = serde_json::from_str(json).expect("one JSON object");
            let limbo = &value["limbo"];
            assert_eq!(limbo["seed"].as_u64(), Some(seed), "the line's seed");
            assert_eq!(run.seed, seed, "one run serves one seed");
            assert_eq!(
                limbo["episodes"].as_u64(),
                Some(13 * EPISODES),
                "the count of episodes"
            );
            let keys = limbo["modes"].as_object().map(serde_json::Map::len);
            assert_eq!(keys, Some(MODES.len()), "the line's modes");
            assert_eq!(run.modes.len(), MODES.len(), "the run's modes");
            for (name, variant, rows) in MODES {
                let mode = mode(run, name);
                assert_eq!(mode.mode, variant, "the mode named {name}");
                assert_eq!(
                    mode.episodes.len() as u64,
                    EPISODES,
                    "{name}'s episodes at TOD_SEED={seed}"
                );
                for episode in &mode.episodes {
                    assert_eq!(episode.required.len() as u64, rows, "{name}'s rows");
                }
            }
            for mode in &run.modes {
                let name = mode.mode.name();
                let expected_rows = if mode.mode == Mode::PartialTimeout {
                    BATCH_ROWS
                } else {
                    ONE_ROW
                };
                let counts = &limbo["modes"][name];
                assert_eq!(
                    counts["required"].as_u64(),
                    Some(expected_rows * EPISODES),
                    "the required count of {name} at TOD_SEED={seed}"
                );
                for (arm, pick) in ARMS {
                    let figures = [
                        ("duplicates", total(mode, pick, Arm::duplicates)),
                        ("completions", total(mode, pick, Arm::completions)),
                        ("sends", total(mode, pick, |arm| arm.sends)),
                    ];
                    for (figure, value) in figures {
                        assert_eq!(
                            counts[arm][figure].as_u64(),
                            Some(value),
                            "the line's {arm} {figure} of {name} against the run at TOD_SEED={seed}"
                        );
                    }
                }
                for (n, episode) in mode.episodes.iter().enumerate() {
                    for (arm, pick) in ARMS {
                        let held = pick(episode);
                        let (fired, episode_rows) = (held.faults, episode.required.len() as u64);
                        if mode.mode == Mode::None {
                            assert_eq!(
                                fired, 0,
                                "no fault fires in the control, {arm} episode {n} at TOD_SEED={seed}"
                            );
                        } else {
                            assert!(
                                fired >= episode_rows,
                                "{name} fires a fault for each of {episode_rows} rows in the {arm} arm of episode {n} at TOD_SEED={seed}"
                            );
                        }
                    }
                }
            }
            for (arm, _) in ARMS {
                let counts = &limbo["modes"]["none"][arm];
                assert_eq!(
                    counts["completions"].as_u64(),
                    Some(EPISODES),
                    "the line's control {arm} completions at TOD_SEED={seed}"
                );
                assert_eq!(
                    counts["sends"].as_u64(),
                    Some(EPISODES),
                    "the line's control {arm} sends at TOD_SEED={seed}"
                );
            }
            assert_control(run);
        }

        #[test]
        fn ledger_holds_one_write_for_each_effect() {
            let run = checked_run();
            for mode in &run.modes {
                for (n, episode) in mode.episodes.iter().enumerate() {
                    for (row, held) in episode.ledger.writes.iter().enumerate() {
                        assert!(
                            held.len() <= 1,
                            "{} episode {n} row {row} holds {} writes of the ledger arm at TOD_SEED={}",
                            mode.mode.name(),
                            held.len(),
                            run.seed
                        );
                    }
                }
            }
        }

        /// L-5: an operation is `Confirmed` exactly when the destination holds a write under its id, and then
        /// holds that write's receipt; an operation of any other state holds no receipt.
        #[test]
        fn ledger_state_agrees_with_the_destination() {
            let run = checked_run();
            let seed = run.seed;
            for mode in &run.modes {
                let name = mode.mode.name();
                let operation_rows = total(mode, ledger, |arm| arm.operations.len() as u64);
                assert_eq!(
                    operation_rows,
                    mode.required(),
                    "{name}'s operation rows at TOD_SEED={seed}"
                );
                for (n, episode) in mode.episodes.iter().enumerate() {
                    let arm = &episode.ledger;
                    assert_eq!(
                        arm.writes.len(),
                        episode.required.len(),
                        "{name} episode {n}: one write bucket for each row at TOD_SEED={seed}"
                    );
                    for (to, bucket) in episode.required.iter().zip(&arm.writes) {
                        let at = to.as_str();
                        let mut matching = arm.operations.iter().filter(|op| op.destination == *to);
                        let (Some(operation), None) = (matching.next(), matching.next()) else {
                            panic!(
                                "{name} episode {n}: one operation row for {at} at TOD_SEED={seed}"
                            );
                        };
                        for write in bucket {
                            assert_eq!(
                                write.operation_id(),
                                operation.id,
                                "{name} episode {n}: a held write at {at} under its operation's id at TOD_SEED={seed}"
                            );
                        }
                        let confirmed = operation.state == OperationState::Confirmed;
                        assert_eq!(
                            confirmed,
                            !bucket.is_empty(),
                            "{name} episode {n}: an operation {:?} at {at} beside {} held writes at TOD_SEED={seed}",
                            operation.state,
                            bucket.len()
                        );
                        assert_eq!(
                            operation.receipt.as_ref(),
                            bucket.first().map(|write| write.receipt()),
                            "{name} episode {n}: the stored receipt and the held write's at {at} at TOD_SEED={seed}"
                        );
                    }
                }
            }
        }

        #[test]
        fn ledger_completes_where_the_outcome_settles() {
            let run = checked_run();
            for name in SETTLES {
                let mode = mode(run, name);
                let completions = total(mode, ledger, Arm::completions);
                assert_eq!(
                    completions,
                    mode.required(),
                    "the ledger arm's completions in {name} at TOD_SEED={}",
                    run.seed
                );
            }
        }

        #[test]
        fn arms_agree_without_a_fault() {
            assert_control(checked_run());
        }
    }
}
