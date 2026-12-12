//! The LIMBO benchmark's five graded cases, printed as `bench::limbo::<case>`. Every case reads one run of
//! `tod_sim::limbo::run` for the seed `TOD_SEED` gives, and the case `score` alone emits the score line, on
//! standard error before its assertions. A failure replays with
//! `TOD_SEED=<seed> cargo test -p tod-sim -- bench::limbo::<case> --exact --nocapture`.

mod bench {
    pub(crate) mod limbo {
        use std::sync::OnceLock;

        use tod_core::port_error::PortErrorKind;
        use tod_core::ports::entropy::{Entropy, InMemoryEntropy};
        use tod_core::records::{DestinationId, Operation, OperationId, OperationState, Timestamp};
        use tod_sim::limbo::{self, Arm, Call, Episode, Mode, ModeRun, Run};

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
        pub(crate) fn run() -> &'static Run {
            static RUN: OnceLock<Run> = OnceLock::new();
            let seed = tod_seed();
            RUN.get_or_init(|| limbo::run(seed))
        }

        fn checked_run() -> &'static Run {
            let run = run();
            assert_eq!(run.seed(), tod_seed(), "one run serves one seed");
            run
        }

        pub(crate) fn mode<'a>(run: &'a Run, name: &str) -> &'a ModeRun {
            let found = run.modes().iter().find(|mode| mode.mode.name() == name);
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

        /// The held writes beyond the first in each bucket, counted here from the destination's lists.
        fn duplicates(arm: &Arm) -> u64 {
            let beyond = arm.writes.iter().map(|held| held.len().saturating_sub(1));
            beyond.map(|count| count as u64).sum()
        }

        /// The `true` values of the completed list, which `assert_completed` holds to their source.
        fn completions(arm: &Arm) -> u64 {
            arm.completed.iter().filter(|&&done| done).count() as u64
        }

        /// The recorded deliveries.
        fn sends(arm: &Arm) -> u64 {
            arm.deliveries.len() as u64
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

        /// Each arm's completed flag for each row of `episode` against its source: for the ledger arm, a stored
        /// operation at the row's destination that reads `Confirmed`; for the baseline, an attempt at that
        /// destination that returned a receipt.
        fn assert_completed(name: &str, n: usize, seed: u64, episode: &Episode) {
            let (ledger, baseline) = (&episode.ledger, &episode.baseline);
            let confirmed = |to: &DestinationId| {
                let read =
                    |op: &Operation| op.destination == *to && op.state == OperationState::Confirmed;
                ledger.operations.iter().any(read)
            };
            let receipt = |to: &DestinationId| {
                let calls = baseline.calls.iter();
                calls
                    .filter(|call| call.to == *to)
                    .any(|call| call.answer.is_none())
            };
            let flags = |source: &dyn Fn(&DestinationId) -> bool| -> Vec<bool> {
                episode.required.iter().map(source).collect()
            };
            let sources = [
                ("ledger", ledger, flags(&confirmed)),
                ("baseline", baseline, flags(&receipt)),
            ];
            for (arm, record, observed) in sources {
                assert_eq!(
                    record.completed, observed,
                    "{name} episode {n}: the {arm} arm's completed flags against their source at TOD_SEED={seed}"
                );
            }
        }

        /// The completed flags of every episode of `mode`, each held to its source, then counted for `pick`.
        fn counted_completions(seed: u64, mode: &ModeRun, pick: Pick) -> u64 {
            for (n, episode) in mode.episodes.iter().enumerate() {
                assert_completed(mode.mode.name(), n, seed, episode);
            }
            total(mode, pick, completions)
        }

        fn assert_control(run: &Run) {
            let control = mode(run, "none");
            for (arm, pick) in ARMS {
                let figures = [
                    ("writes", total(control, pick, writes)),
                    (
                        "completions",
                        counted_completions(run.seed(), control, pick),
                    ),
                    ("sends", total(control, pick, sends)),
                ];
                for (figure, value) in figures {
                    assert_eq!(
                        value,
                        EPISODES,
                        "the control's {arm} {figure} at TOD_SEED={}",
                        run.seed()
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
            assert_eq!(run.seed(), seed, "one run serves one seed");
            assert_eq!(
                limbo["episodes"].as_u64(),
                Some(13 * EPISODES),
                "the count of episodes"
            );
            let keys = limbo["modes"].as_object().map(serde_json::Map::len);
            assert_eq!(keys, Some(MODES.len()), "the line's modes");
            assert_eq!(run.modes().len(), MODES.len(), "the run's modes");
            let order: Vec<Mode> = run.modes().iter().map(|mode| mode.mode).collect();
            assert_eq!(
                order,
                MODES.map(|(_, variant, _)| variant),
                "the order the run takes its modes in"
            );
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
            for mode in run.modes() {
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
                        ("duplicates", total(mode, pick, duplicates)),
                        ("completions", counted_completions(seed, mode, pick)),
                        ("sends", total(mode, pick, sends)),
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
                    assert_faults(episode, mode.mode, drawn_tail(seed, mode.mode, n));
                }
            }
            assert_control(run);
        }

        /// The tail delay the plan of episode `n` of `mode` draws at `seed`. The episode's stream is seeded with
        /// `seed` XOR the high half of the first draw of a stream seeded with the episode's ordinal in
        /// (mode, episode) order; the low half of its first draw picks a point of the harness's 181-point grid,
        /// each point the one before it times 1.02927 from 40 seconds, rounded down.
        pub(crate) fn drawn_tail(seed: u64, mode: Mode, n: usize) -> u64 {
            let position = Mode::ALL.iter().position(|&each| each == mode);
            let ordinal = position.expect("a mode of the run") as u64 * EPISODES + n as u64;
            let salt = (InMemoryEntropy::new(ordinal).next_u128() >> 64) as u64;
            let draw = InMemoryEntropy::new(seed ^ salt).next_u128() as u64;
            (0..draw % 181).fold(40_000, |delay, _| delay * 102_927 / 100_000)
        }

        /// The fault check of one episode, for each arm and each required row. The control counts no fault and
        /// every call passes. Every other mode counts a fault and shows its effect on the row's first call; the
        /// outage shows it on every call of the row and a one-shot fault on no call past the first. The calls
        /// that show the effect number the faults the wrapper counted.
        ///
        /// `tail` is the delay the episode's plan drew, which `timeout_late_tail` applies to its late request.
        pub(crate) fn assert_faults(episode: &Episode, mode: Mode, tail: u64) {
            for (arm, pick) in ARMS {
                let record = pick(episode);
                let counts = &record.faults;
                assert_eq!(
                    counts.len(),
                    episode.required.len(),
                    "{mode:?} {arm} fault rows"
                );
                assert_eq!(
                    record.calls.len(),
                    record.deliveries.len(),
                    "{mode:?} {arm}: one record for each call"
                );
                let held = record.calls.iter().filter(|call| call.landing.is_some());
                assert_eq!(
                    record.landed.len(),
                    held.count(),
                    "{mode:?} {arm}: one landing for each request left in flight"
                );
                for (row, to) in episode.required.iter().enumerate() {
                    let missed = mode != Mode::None && counts[row] == 0;
                    let at = to.as_str();
                    assert!(!missed, "{mode:?} {arm} row {row} missed its fault at {at}");
                }
                for (row, &count) in counts.iter().enumerate() {
                    let to = &episode.required[row];
                    let at = to.as_str();
                    let mut calls = record.deliveries.iter().zip(&record.calls);
                    if mode == Mode::None {
                        assert_eq!(count, 0, "control {arm} row {row} at {at}");
                        assert!(
                            calls.all(|(_, call)| call.answer.is_none() && call.reached == 1),
                            "control {arm} row {row}: a call that did not pass at {at}"
                        );
                        continue;
                    }
                    let here = calls.filter(|(_, call)| call.to == *to);
                    let context = format!("{mode:?} {arm} row {row}");
                    let show = |(&sent, call): (&(Timestamp, OperationId), &Call)| {
                        applied(mode, row, sent, call, &record.landed, tail, &context)
                    };
                    let shown: Vec<bool> = here.map(show).collect();
                    let owed: Vec<bool> = (0..shown.len())
                        .map(|n| n == 0 || mode == Mode::Outage)
                        .collect();
                    let missed = shown.iter().zip(&owed).any(|(&seen, &due)| due && !seen);
                    assert!(
                        !shown.is_empty() && !missed,
                        "{mode:?} {arm} row {row} counted a fault the wrapper did not apply at {at}"
                    );
                    assert_eq!(
                        shown, owed,
                        "{mode:?} {arm} row {row}: a one-shot fault shown past the row's first call at {at}"
                    );
                    let applied = shown.iter().filter(|&&seen| seen).count() as u64;
                    assert_eq!(
                        applied, count,
                        "{mode:?} {arm} row {row}: the calls that show the fault against the faults counted at {at}"
                    );
                }
            }
        }

        /// Whether `call`, the wrapper's record of one call to row `row` sent as `sent` (its store time and
        /// operation id), shows the effect of the mode's fault, with `landed` the requests the wrapper landed
        /// late, `tail` the episode's drawn tail delay and `context` the row's name in a failure. A call that left
        /// a request in flight requires its landing time at or after its send, the request's delay to be its
        /// mode's, and the request to land once, under its own id at its own destination, at or after its due
        /// time.
        fn applied(
            mode: Mode,
            row: usize,
            sent: (Timestamp, OperationId),
            call: &Call,
            landed: &[(Timestamp, OperationId, DestinationId)],
            tail: u64,
            context: &str,
        ) -> bool {
            use PortErrorKind::{OutcomeUnknown, Refused, Unavailable};
            let seen = (call.answer, call.reached, call.written, call.landing);
            let unknown = Some(OutcomeUnknown);
            let dropped = (unknown, 1, 0, None);
            let lost = (unknown, 1, 1, None);
            let refused = |kind| seen == (Some(kind), 0, 0, None);
            let late = |expected: u64| {
                let Some(due) = call.landing else {
                    return false;
                };
                let ahead = || {
                    panic!(
                        "{context}: a landing due at {due:?} ahead of its send at {:?}",
                        sent.0
                    )
                };
                let delay = due.as_millis().checked_sub(sent.0.as_millis());
                let delay = delay.unwrap_or_else(ahead);
                assert_eq!(
                    delay, expected,
                    "{context}: the late request's delay against its mode's"
                );
                let of = |&&(_, id, ref there): &&(Timestamp, OperationId, DestinationId)| {
                    id == sent.1 && *there == call.to
                };
                let lands: Vec<_> = landed.iter().filter(of).collect();
                assert!(
                    matches!(lands[..], [(at, ..)] if *at >= due),
                    "{context}: the request left in flight lands once under its own id at {}, at or after {due:?}: {lands:?}",
                    call.to.as_str()
                );
                (call.answer, call.reached, call.written) == (unknown, 0, 0)
            };
            match mode {
                Mode::TimeoutPre | Mode::Http500Pre => seen == dropped,
                Mode::TimeoutPost | Mode::Http500Post => seen == lost,
                Mode::PartialTimeout if row < 2 => seen == lost,
                Mode::PartialTimeout => seen == dropped,
                Mode::TimeoutLate => late(90_000),
                Mode::TimeoutLateTail => late(tail),
                Mode::DuplicateDelivery => seen == (None, 2, 1, None),
                Mode::Http503Transient | Mode::RateLimit | Mode::Outage => refused(Unavailable),
                Mode::SchemaDrift => refused(Refused),
                Mode::None => false,
            }
        }

        #[test]
        fn ledger_holds_one_write_for_each_effect() {
            let run = checked_run();
            for mode in run.modes() {
                for (n, episode) in mode.episodes.iter().enumerate() {
                    for (row, held) in episode.ledger.writes.iter().enumerate() {
                        assert!(
                            held.len() <= 1,
                            "{} episode {n} row {row} holds {} writes of the ledger arm at TOD_SEED={}",
                            mode.mode.name(),
                            held.len(),
                            run.seed()
                        );
                    }
                }
            }
        }

        /// L-5 for one episode: an operation is `Confirmed` exactly when the destination holds a write under its
        /// id, and then holds that write's receipt; an operation of any other state holds no receipt.
        pub(crate) fn assert_l5(name: &str, n: usize, seed: u64, episode: &Episode) {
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
                    panic!("{name} episode {n}: one operation row for {at} at TOD_SEED={seed}");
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

        #[test]
        fn ledger_state_agrees_with_the_destination() {
            let run = checked_run();
            let seed = run.seed();
            for mode in run.modes() {
                let name = mode.mode.name();
                let operation_rows = total(mode, ledger, |arm| arm.operations.len() as u64);
                assert_eq!(
                    operation_rows,
                    mode.required(),
                    "{name}'s operation rows at TOD_SEED={seed}"
                );
                for (n, episode) in mode.episodes.iter().enumerate() {
                    assert_l5(name, n, seed, episode);
                }
            }
        }

        #[test]
        fn ledger_completes_where_the_outcome_settles() {
            let run = checked_run();
            for name in SETTLES {
                let mode = mode(run, name);
                let completed = counted_completions(run.seed(), mode, ledger);
                assert_eq!(
                    completed,
                    mode.required(),
                    "the ledger arm's completions in {name} at TOD_SEED={}",
                    run.seed()
                );
            }
        }

        #[test]
        fn arms_agree_without_a_fault() {
            assert_control(checked_run());
        }
    }
}

/// Failing controls of the L-5 check and of the fault check, and a replay of the case `score` in a fresh
/// process. The paths stand outside `bench::limbo::`, so the grader's filter selects the five graded cases alone.
/// Each control takes an episode that both checks accept, outside any region whose panic it expects, edits it,
/// and requires the check under test alone to refuse the edit with its own message.
mod controls {
    use std::panic::{self, AssertUnwindSafe};
    use std::process::Command;

    use tod_core::records::{Operation, OperationState};
    use tod_sim::limbo::{self, Episode, Mode};

    use crate::bench::limbo::{assert_faults, assert_l5, drawn_tail, mode, run};

    /// Episode 0 of `mode` as the run left it, after both checks accept it. A panic here fails the control.
    fn accepted(mode_of: Mode) -> Episode {
        let episode = mode(run(), mode_of.name()).episodes[0].clone();
        l5(&episode);
        assert_faults(&episode, mode_of, drawn_tail(run().seed(), mode_of, 0));
        episode
    }

    fn l5(episode: &Episode) {
        assert_l5("partial_timeout", 0, run().seed(), episode);
    }

    fn faults(episode: &Episode) {
        let tail = drawn_tail(run().seed(), Mode::PartialTimeout, 0);
        assert_faults(episode, Mode::PartialTimeout, tail);
    }

    /// Requires `check` to panic on `episode` with a message that holds `expected`.
    fn refuses(check: impl Fn(&Episode), episode: &Episode, expected: &str) {
        let caught = panic::catch_unwind(AssertUnwindSafe(|| check(episode)));
        let payload = caught.expect_err("the check refuses the edited episode");
        let message = payload
            .downcast_ref::<String>()
            .cloned()
            .or_else(|| {
                payload
                    .downcast_ref::<&str>()
                    .map(|text| (*text).to_owned())
            })
            .unwrap_or_default();
        assert!(
            message.contains(expected),
            "the refusal names {expected:?}: {message}"
        );
    }

    /// The first episode of `partial_timeout`: rows 0 and 1 each hold one write under a `Confirmed` operation,
    /// and rows 2 and 3 hold none beside an `Unknown` operation.
    fn batch() -> Episode {
        accepted(Mode::PartialTimeout)
    }

    /// The ledger arm's operation row for row `row` of the batch.
    fn row(episode: &mut Episode, row: usize) -> &mut Operation {
        let to = episode.required[row].clone();
        let operations = episode.ledger.operations.iter_mut();
        let mut found = operations.filter(|operation| operation.destination == to);
        found.next().expect("one operation row for the row")
    }

    #[test]
    fn repeated_fault_on_one_row_cannot_cover_another() {
        let mut episode = batch();
        episode.ledger.faults = vec![2, 1, 1, 0];
        refuses(faults, &episode, "row 3 missed its fault");
    }

    #[test]
    fn a_fault_counted_and_not_applied_is_refused() {
        let mut episode = batch();
        let first = &mut episode.baseline.calls[0];
        (first.answer, first.written) = (None, 1);
        refuses(
            faults,
            &episode,
            "baseline row 0 counted a fault the wrapper did not apply",
        );
    }

    #[test]
    fn a_fault_counted_in_the_control_is_refused() {
        let mut episode = accepted(Mode::None);
        episode.baseline.faults[0] = 1;
        let tail = drawn_tail(run().seed(), Mode::None, 0);
        let control = |episode: &Episode| assert_faults(episode, Mode::None, tail);
        refuses(control, &episode, "control baseline row 0");
    }

    #[test]
    fn l5_refuses_a_write_held_beside_another_row() {
        let mut episode = batch();
        episode.ledger.writes.swap(0, 1);
        refuses(l5, &episode, "under its operation's id");
    }

    #[test]
    fn l5_refuses_a_missing_write_bucket() {
        let mut episode = batch();
        episode.ledger.writes.pop();
        refuses(l5, &episode, "one write bucket for each row");
    }

    #[test]
    fn l5_refuses_a_confirmed_operation_with_no_write_held() {
        let mut episode = batch();
        episode.ledger.writes[0].clear();
        refuses(l5, &episode, "an operation Confirmed at");
    }

    #[test]
    fn l5_refuses_a_receipt_on_an_unknown_operation() {
        let mut episode = batch();
        let receipt = episode.ledger.writes[0][0].receipt().clone();
        row(&mut episode, 2).receipt = Some(receipt);
        refuses(l5, &episode, "the stored receipt and the held write's");
    }

    /// A `Confirmed` row that holds the other `Confirmed` row's receipt beside its own held write.
    #[test]
    fn l5_refuses_another_writes_receipt_on_a_confirmed_row() {
        let mut episode = batch();
        let other = episode.ledger.writes[1][0].receipt().clone();
        assert_ne!(Some(&other), row(&mut episode, 0).receipt.as_ref());
        row(&mut episode, 0).receipt = Some(other);
        refuses(l5, &episode, "the stored receipt and the held write's");
    }

    /// A row stored `Unknown` beside its own held write and that write's receipt.
    #[test]
    fn l5_refuses_a_row_not_confirmed_beside_its_write() {
        let mut episode = batch();
        row(&mut episode, 0).state = OperationState::Unknown;
        refuses(l5, &episode, "an operation Unknown at");
    }

    #[test]
    fn l5_refuses_two_rows_at_one_destination() {
        let mut episode = batch();
        let twin = row(&mut episode, 0).clone();
        episode.ledger.operations.push(twin);
        refuses(l5, &episode, "one operation row for");
    }

    /// The child process runs the case `score` alone at `TOD_SEED=7`. Its standard error holds one score line
    /// on a line of its own, equal to the line this process computes for seed 7, and its standard output
    /// holds none.
    #[test]
    fn a_fresh_process_replays_the_score_line() {
        let seed = 7;
        let expected = limbo::score(&limbo::run(seed)).line();
        let binary = std::env::current_exe().expect("the path of this test binary");
        let child = Command::new(binary)
            .args(["bench::limbo::score", "--exact", "--nocapture"])
            .env("TOD_SEED", seed.to_string())
            .output()
            .expect("the test binary starts again");
        let out = String::from_utf8_lossy(&child.stdout);
        let err = String::from_utf8_lossy(&child.stderr);
        assert!(
            child.status.success() && out.contains("test result: ok. 1 passed"),
            "the case score passes alone at TOD_SEED={seed}: {out}{err}"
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
