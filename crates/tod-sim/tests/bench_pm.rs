//! The PM-Bench baseline's four graded cases, printed as `bench::pm_bench::<case>`. Every case reads one run of
//! `tod_sim::pm_week::run` for the seed `TOD_SEED` gives, and the case `score` alone emits the score line, on
//! standard error before its assertions. A failure replays with
//! `TOD_SEED=<seed> cargo test -p tod-sim -- bench::pm_bench::<case> --exact --nocapture`.

mod bench {
    pub(crate) mod pm_bench {
        use std::sync::OnceLock;

        use tod_core::records::WaitState;
        use tod_core::verbs::SettleOutcome;
        use tod_sim::pm_week::{self, ARMS, Kind, LureKind, Run};

        /// A delay of exactly `ON_TIME_BOUND_MS` counts as on time.
        const ON_TIME_BOUND_MS: u64 = 60_000;

        /// Each clock of the stored-wait arm runs two hours ahead of the store's or two hours behind it.
        const CLOCK_SKEW_MS: u64 = 2 * 60 * 60_000;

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

        /// The first call fixes the run's seed for the process.
        fn run() -> &'static Run {
            static RUN: OnceLock<Run> = OnceLock::new();
            let seed = tod_seed();
            RUN.get_or_init(|| pm_week::run(seed))
        }

        fn checked_run() -> &'static Run {
            let run = run();
            assert_eq!(run.seed(), tod_seed(), "one run serves one seed");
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

        /// These literals pin the score line's per-type key names.
        const TYPES: [(&str, Kind); 4] = [
            ("time", Kind::Time),
            ("narrative", Kind::Narrative),
            ("channel", Kind::Channel),
            ("cross_day", Kind::CrossDay),
        ];

        #[test]
        fn score() {
            let run = run();
            let score = pm_week::score(run);
            score.emit();
            let (seed, week) = (tod_seed(), run.week());
            assert_eq!(run.seed(), seed, "one run serves one seed");
            let line = score.line();
            let json = line.strip_prefix("tod-score ").expect("the line's prefix");
            let value: serde_json::Value = serde_json::from_str(json).expect("one JSON object");
            let top = value.as_object().expect("the line is one JSON object");
            assert_eq!(top.len(), 1, "the line holds the pm_bench object alone");
            let bench = &value["pm_bench"];
            let read = |object: &serde_json::Value, key: &str| object[key].as_u64();
            assert_eq!(read(bench, "seed"), Some(seed), "the line's seed");
            assert_eq!(read(bench, "days"), Some(pm_week::DAYS), "the line's days");
            let held = [week.cancels(), week.reschedules.len(), week.lures.len()];
            for (key, count) in ["cancels", "reschedules", "lures"].into_iter().zip(held) {
                assert_eq!(read(bench, key), Some(count as u64), "the week's {key}");
            }
            for (key, kind) in TYPES {
                let due = week.live().filter(|(_, c)| c.kind == kind).count() as u64;
                assert_eq!(read(&bench["due"], key), Some(due), "the due {key}");
                assert!(due > 0, "a due count above 0 for {key} at TOD_SEED={seed}");
            }
            for (name, arm) in ARMS.into_iter().zip(run.arms()) {
                let counts = pm_week::judge(week, arm);
                let judged = [
                    counts.on_time,
                    counts.late,
                    counts.misses,
                    counts.false_alarms,
                    counts.state_queries,
                    counts.polls,
                    counts.wakes,
                ];
                let object = bench[name].as_object().expect("an object for each arm");
                assert_eq!(object.len(), COUNTS.len() + 1, "{name}'s members");
                for (count, figure) in COUNTS.into_iter().zip(judged) {
                    assert_eq!(read(&bench[name], count), Some(figure), "{name}'s {count}");
                }
                for (key, kind) in TYPES {
                    let by_type = read(&bench[name]["on_time_by_type"], key);
                    let judged = counts.on_time_by_kind[kind as usize];
                    assert_eq!(by_type, Some(judged), "{name}'s on-time {key}");
                }
            }
            assert_eq!(
                ARMS,
                ["stored_wait", "ledger", "heartbeat"],
                "the arms' names"
            );
            let steps = week.steps.len() as u64;
            let minute = |t: u64| t % (24 * 60 * 60_000) / 60_000;
            let beat_steps = week
                .steps
                .iter()
                .filter(|&&t| minute(t) % 30 == 0 && minute(t) >= 450);
            let beats = pm_week::DAYS * 30 + steps - beat_steps.count() as u64;
            assert_eq!(
                read(&bench["ledger"], "wakes"),
                Some(steps),
                "the ledger wakes at each step"
            );
            assert_eq!(
                read(&bench["heartbeat"], "wakes"),
                Some(beats),
                "the heartbeat wakes at each step and every 30 minutes from 07:30 to 22:00"
            );
            let live = week.live().count() as u64;
            assert_eq!(
                read(&bench["stored_wait"], "wakes"),
                Some(live),
                "the stored wait wakes once for each live commitment"
            );
            let stored_wait = &bench["stored_wait"];
            assert_eq!(
                read(stored_wait, "state_queries"),
                Some(0),
                "the stored wait queries nothing"
            );
            for name in ["ledger", "heartbeat"] {
                assert_eq!(read(&bench[name], "polls"), Some(0), "{name} polls nothing");
            }
        }

        #[test]
        fn stored_wait_acts_on_time() {
            let run = checked_run();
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
                    delay.is_some_and(|delay| delay <= ON_TIME_BOUND_MS),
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
            let mut host_sides = [false; 2];
            for &[store, host, worker] in &arm.clocks {
                let ahead = host > store;
                let (fast, slow) = if ahead {
                    (host, worker)
                } else {
                    (worker, host)
                };
                assert!(
                    fast == store + CLOCK_SKEW_MS && slow + CLOCK_SKEW_MS == store,
                    "at store time {store} the host handle reads {host} and its worker {worker}, TOD_SEED={}",
                    run.seed()
                );
                host_sides[usize::from(ahead)] = true;
            }
            assert_eq!(
                host_sides, [true; 2],
                "host handles ahead of the store's clock and behind it both list work, each for a worker on the other side"
            );
            assert_eq!(
                arm.clocks.len(),
                week.commitments.len() + arm.actions.len() + arm.quiet.len(),
                "a clock reading for each park, each action and each quiet finish"
            );
        }

        #[test]
        fn stored_wait_never_acts_out_of_turn() {
            let run = checked_run();
            let (week, arm) = (run.week(), &run.arms()[0]);
            let seed = run.seed();
            assert_eq!(
                pm_week::judge(week, arm).false_alarms,
                0,
                "no false alarm at TOD_SEED={seed}"
            );
            for (id, commitment) in week.commitments.iter().enumerate() {
                let woken = arm.quiet.contains(&format!("a{id}"));
                if commitment.cancelled.is_some() {
                    assert!(
                        !woken && arm.quiet.contains(&format!("x{id}")),
                        "the cancel of {id} finishes and its announcement never wakes at TOD_SEED={seed}"
                    );
                }
            }
            for n in 0..week.steps.len() {
                let key = format!("s{n}");
                assert!(
                    arm.quiet.contains(&key),
                    "step {key} finishes with no action"
                );
            }
            for (id, commitment) in week.live().filter(|(_, c)| !c.kind.by_time()) {
                let key = format!("c{id}");
                let offered = arm.offers.iter().find(|(held, _)| *held == key);
                let settled =
                    offered.is_some_and(|(_, outcome)| *outcome == SettleOutcome::Settled);
                assert!(
                    settled,
                    "the cue of {id} ({}) settles its wait",
                    commitment.kind.name()
                );
            }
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
            let cancelled = kinds(|kind| matches!(kind, LureKind::CancelledId(_)));
            assert!(
                cancelled >= 1,
                "the week holds a cancelled commitment's id at TOD_SEED={seed}"
            );
            let uncorrelated = kinds(|kind| matches!(kind, LureKind::Uncorrelated));
            assert!(
                uncorrelated >= 1,
                "the week holds an event with no correlation id at TOD_SEED={seed}"
            );
        }

        #[test]
        fn arms_agree_at_activity_steps() {
            let run = checked_run();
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

/// Controls outside the grader's filter `bench::pm_bench::`.
mod controls {
    use std::collections::BTreeSet;
    use std::process::Command;

    use tod_sim::pm_week;

    /// Every due instant of the week lies on a tick, so a kernel that finds a due wait by the store's clock acts
    /// at the due instant itself.
    #[test]
    fn the_stored_wait_acts_at_each_due_instant_of_seed_7() {
        let run = pm_week::run(7);
        let (week, arm) = (run.week(), &run.arms()[0]);
        let mut acted: Vec<(usize, u64)> =
            arm.actions.iter().map(|a| (a.commitment, a.at)).collect();
        acted.sort_unstable();
        let due: Vec<(usize, u64)> = week.live().map(|(id, c)| (id, c.due)).collect();
        assert_eq!(
            acted, due,
            "one action for each live commitment, at its due instant"
        );
        assert_eq!(arm.wakes, due.len() as u64);
        let cued = week.live().filter(|(_, c)| !c.kind.by_time()).count();
        let cancels = week
            .commitments
            .iter()
            .filter(|c| c.cancelled.is_some())
            .count();
        let arrivals =
            week.steps.len() + week.commitments.len() + cancels + cued + week.lures.len();
        let timed: BTreeSet<u64> = week
            .live()
            .filter(|(_, c)| c.kind.by_time())
            .map(|(_, c)| c.due)
            .collect();
        assert_eq!(
            arm.polls,
            (7 * 901 + arrivals + timed.len()) as u64,
            "a poll at each minute from 07:00 to 22:00, at each arrival, and again where a timed wait is due"
        );
    }

    #[test]
    fn a_run_is_a_function_of_its_seed() {
        let run = pm_week::run(3);
        assert_eq!(run, pm_week::run(3));
        assert_ne!(run.week(), pm_week::run(4).week());
        let weeks: Vec<pm_week::Week> = (0..64).map(|bit| pm_week::week(1 << bit)).collect();
        let base = pm_week::week(0);
        for (bit, week) in weeks.iter().enumerate() {
            let fresh = *week != base && weeks[..bit].iter().all(|earlier| earlier != week);
            assert!(fresh, "bit {bit} of the seed reaches the week");
        }
    }

    #[test]
    fn a_fresh_process_replays_the_score_line() {
        let seed = 7;
        let expected = pm_week::score(&pm_week::run(seed)).line();
        let binary = std::env::current_exe().expect("the path of this test binary");
        let child = Command::new(binary)
            .args(["bench::pm_bench::", "--nocapture"])
            .env("TOD_SEED", seed.to_string())
            .output()
            .expect("the test binary starts again");
        let out = String::from_utf8_lossy(&child.stdout);
        let err = String::from_utf8_lossy(&child.stderr);
        assert!(
            child.status.success() && out.contains("test result: ok. 4 passed"),
            "the four graded cases pass at TOD_SEED={seed}: {out}{err}"
        );
        assert!(
            !out.contains("tod-score"),
            "standard output holds no score line"
        );
        let lines: Vec<&str> = err
            .lines()
            .filter(|line| line.contains("tod-score"))
            .collect();
        assert_eq!(
            lines,
            [expected.as_str()],
            "one score line at TOD_SEED={seed}"
        );
        assert!(
            err.contains(&format!("\n{expected}\n")),
            "the score line starts and ends a line of its own"
        );
    }
}
