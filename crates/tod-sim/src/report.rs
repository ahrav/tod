use std::collections::{BTreeMap, BTreeSet};
use std::fmt::{self, Write as _};
use std::io;

use tod_core::records::ContentHash;

pub const LAST_DECISIONS: usize = 16;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Decision {
    pub kind: u16,
    pub slot: u16,
    pub call: u32,
    pub value: u64,
}

impl Decision {
    pub const LEN: usize = 16;

    #[must_use]
    pub fn to_bytes(self) -> [u8; Self::LEN] {
        let mut bytes = [0; Self::LEN];
        bytes[..2].copy_from_slice(&self.kind.to_le_bytes());
        bytes[2..4].copy_from_slice(&self.slot.to_le_bytes());
        bytes[4..8].copy_from_slice(&self.call.to_le_bytes());
        bytes[8..].copy_from_slice(&self.value.to_le_bytes());
        bytes
    }
}

impl fmt::Display for Decision {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Self {
            kind,
            slot,
            call,
            value,
        } = self;
        write!(f, "kind={kind} slot={slot} call={call} value={value}")
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Trace {
    records: Vec<Decision>,
}

impl Trace {
    pub fn push(&mut self, decision: Decision) {
        self.records.push(decision);
    }

    #[must_use]
    pub fn records(&self) -> &[Decision] {
        &self.records
    }

    #[must_use]
    pub fn digest(&self) -> ContentHash {
        let bytes: Vec<u8> = self.records.iter().flat_map(|d| d.to_bytes()).collect();
        ContentHash::of(&bytes)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Word {
    Crash,
    Duplicate,
    Reorder,
    Delay,
    Skew,
}

impl Word {
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Crash => "crash",
            Self::Duplicate => "duplicate",
            Self::Reorder => "reorder",
            Self::Delay => "delay",
            Self::Skew => "skew",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FailureId {
    Clause(String),
    End { name: String, clauses: Vec<String> },
    LivenessBound,
    DeadSlotBound,
    UnclassifiedError,
    Panic,
}

impl fmt::Display for FailureId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Clause(clause) => f.write_str(clause),
            Self::End { name, clauses } => write!(f, "{name}({})", clauses.join(",")),
            Self::LivenessBound => f.write_str("liveness-bound"),
            Self::DeadSlotBound => f.write_str("dead-slot-bound"),
            Self::UnclassifiedError => f.write_str("unclassified-error"),
            Self::Panic => f.write_str("panic"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Failure {
    pub id: FailureId,
    pub detail: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Oracle {
    On,
    Off,
}

pub type Counts = BTreeMap<&'static str, u64>;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Report {
    pub case: &'static str,
    pub seed: u64,
    pub trace: Trace,
    pub words: BTreeSet<Word>,
    pub failure: Option<Failure>,
    pub witnesses: Counts,
    pub premises: Counts,
    pub accepted: Counts,
    pub fault_calls: u32,
    pub liveness_calls: u32,
}

impl Report {
    #[must_use]
    pub fn new(case: &'static str, seed: u64) -> Self {
        Self {
            case,
            seed,
            ..Self::default()
        }
    }

    #[must_use]
    pub fn digest(&self) -> ContentHash {
        self.trace.digest()
    }

    #[must_use]
    pub fn line(&self) -> String {
        let verdict = self.failure.as_ref().map_or_else(
            || "pass".to_owned(),
            |failure| format!("fail:{}", failure.id),
        );
        format!(
            "tod-sim case={} seed={} digest={} words={} verdict={verdict} witnesses={} premises={} \
             accepted={} calls=fault:{},liveness:{}",
            self.case,
            self.seed,
            hex(&self.digest()),
            self.word_list(),
            counts(&self.witnesses),
            counts(&self.premises),
            counts(&self.accepted),
            self.fault_calls,
            self.liveness_calls,
        )
    }

    /// # Errors
    ///
    /// The writer's error.
    pub fn write_line(&self, out: &mut dyn io::Write) -> io::Result<()> {
        writeln!(out, "{}", self.line())
    }

    #[must_use]
    pub fn failure_text(&self) -> Option<String> {
        let failure = self.failure.as_ref()?;
        let (case, seed) = (self.case, self.seed);
        let records = self.trace.records();
        let first = records.len().saturating_sub(LAST_DECISIONS);
        let mut text = format!(
            "tod-sim: case {case} failed at seed {seed}\nfailure: {}: {}\nwords: {}\ndigest: {}\n\
             the last {} of {} decisions, oldest first:\n",
            failure.id,
            failure.detail,
            self.word_list(),
            hex(&self.digest()),
            records.len() - first,
            records.len(),
        );
        for (index, decision) in records.iter().enumerate().skip(first) {
            let _ = writeln!(text, "  #{index} {decision}");
        }
        let _ = write!(
            text,
            "replay: TOD_SEED={seed} cargo test -p tod-sim -- {case} --exact\n\
             replay: cargo run --release --locked --bin tod-sim -- --seed {seed} --case {case}\n"
        );
        Some(text)
    }

    fn word_list(&self) -> String {
        joined(self.words.iter().map(|word| word.name().to_owned()))
    }
}

fn joined(items: impl Iterator<Item = String>) -> String {
    let items: Vec<String> = items.collect();
    if items.is_empty() {
        "none".to_owned()
    } else {
        items.join(",")
    }
}

fn hex(hash: &ContentHash) -> String {
    hash.as_bytes()
        .iter()
        .fold(String::new(), |mut text, byte| {
            let _ = write!(text, "{byte:02x}");
            text
        })
}

fn counts(counts: &Counts) -> String {
    joined(counts.iter().map(|(name, count)| format!("{name}:{count}")))
}

#[derive(Debug, Clone, Copy)]
pub struct Case {
    pub name: &'static str,
    pub invariant: u8,
    pub run: fn(u64, Oracle) -> Report,
}

/// # Errors
///
/// The failure text of a case that failed, or a text that names the case and the parse error of a seed that did
/// not parse, or the case name that the list lacks.
pub fn run_case(
    cases: &[Case],
    name: &str,
    seed: Result<u64, String>,
    out: &mut dyn io::Write,
) -> Result<Report, String> {
    let case = cases
        .iter()
        .find(|case| case.name == name)
        .ok_or_else(|| format!("tod-sim: no case of the list is named {name}"))?;
    let seed =
        seed.map_err(|error| format!("tod-sim: case {name}: TOD_SEED does not parse: {error}"))?;
    let report = (case.run)(seed, Oracle::On);
    if report.case != case.name {
        return Err(format!(
            "tod-sim: case {name} returned a report named {}",
            report.case
        ));
    }
    let written = report.write_line(out);
    match (report.failure_text(), written) {
        (None, Ok(())) => Ok(report),
        (Some(text), Ok(())) => Err(text),
        (text, Err(error)) => Err(format!(
            "tod-sim: case {name}: the report line was not written: {error}\n{}",
            text.unwrap_or_default()
        )),
    }
}

pub const SWEEP_SEEDS: std::ops::Range<u64> = 0..64;

#[must_use]
pub fn sweep(
    cases: &[Case],
    oracle_seed: u64,
    witnesses: &[(&str, Option<&str>)],
    premises: &[(&str, &str)],
) -> Vec<String> {
    let mut found = Vec::new();
    let mut occurred: BTreeMap<&'static str, BTreeSet<&'static str>> = BTreeMap::new();
    for case in cases {
        for seed in SWEEP_SEEDS {
            let report = (case.run)(seed, Oracle::Off);
            if report.case != case.name {
                found.push(format!(
                    "case {} returned a report named {}",
                    case.name, report.case
                ));
            }
            if let Some(failure) = &report.failure {
                found.push(format!(
                    "case {} failed at seed {seed} with the oracle off: {}",
                    case.name, failure.id
                ));
            }
            for (&name, _) in report.witnesses.iter().filter(|(_, count)| **count > 0) {
                occurred.entry(name).or_default().insert(case.name);
            }
        }
        let (off, on) = (
            (case.run)(oracle_seed, Oracle::Off),
            (case.run)(oracle_seed, Oracle::On),
        );
        let at = format!("case {} at seed {oracle_seed}", case.name);
        if let Some(failure) = &on.failure {
            found.push(format!("{at} failed with the oracle on: {}", failure.id));
        }
        if on.digest() != off.digest() {
            found.push(format!(
                "{at}: the digest differs between the oracle off and on"
            ));
        }
        if on.witnesses != off.witnesses {
            found.push(format!(
                "{at}: the witness counters differ between the oracle off and on"
            ));
        }
        for &(premise, prefix) in premises {
            let zero = on.premises.get(premise).is_none_or(|count| *count == 0);
            if case.name.starts_with(prefix) && zero {
                found.push(format!(
                    "{at}: the premise {premise} stayed at zero with the oracle on"
                ));
            }
        }
    }
    for &(premise, prefix) in premises {
        if !cases.iter().any(|case| case.name.starts_with(prefix)) {
            found.push(format!(
                "the premise {premise}: no case stands under {prefix}"
            ));
        }
    }
    for &(witness, prefix) in witnesses {
        let found_in = occurred.get(witness);
        let under = |name: &&str| prefix.is_none_or(|prefix| name.starts_with(prefix));
        if found_in.is_some_and(|names| names.iter().any(under)) {
            continue;
        }
        let place = prefix.map_or_else(
            || "any case".to_owned(),
            |prefix| format!("a case under {prefix}"),
        );
        let elsewhere = found_in.map_or_else(String::new, |names| {
            let names: Vec<&str> = names.iter().copied().collect();
            format!("; it occurred in {}", names.join(", "))
        });
        found.push(format!(
            "the witness {witness} never occurred in {place} for seeds 0 to 63{elsewhere}"
        ));
    }
    found
}

#[cfg(test)]
mod tests {
    use tod_core::ports::entropy::{Entropy, InMemoryEntropy};
    use tod_core::records::ContentHash;

    use super::{Case, Decision, Failure, FailureId, Oracle, Report, Trace, Word, run_case, sweep};
    use crate::seed::below;

    fn decision(value: u64) -> Decision {
        Decision {
            kind: 3,
            slot: 1,
            call: 40,
            value,
        }
    }

    fn trace(values: impl IntoIterator<Item = u64>) -> Trace {
        let mut trace = Trace::default();
        values
            .into_iter()
            .for_each(|value| trace.push(decision(value)));
        trace
    }

    fn failed(case: &'static str, seed: u64) -> Report {
        let mut report = Report::new(case, seed);
        report.trace = trace(0..20);
        report.words.extend([Word::Skew, Word::Crash, Word::Delay]);
        report.failure = Some(Failure {
            id: FailureId::Clause("I6.c".to_owned()),
            detail: "a stale lease's commit applied".to_owned(),
        });
        report
    }

    #[test]
    fn a_decision_is_sixteen_bytes_little_endian() {
        let bytes = Decision {
            kind: 0x0102,
            slot: 0x0304,
            call: 0x0506_0708,
            value: 0x090a_0b0c_0d0e_0f10,
        }
        .to_bytes();
        let expected = [
            2, 1, 4, 3, 8, 7, 6, 5, 0x10, 0x0f, 0x0e, 0x0d, 0x0c, 0x0b, 0x0a, 9,
        ];
        assert_eq!(bytes, expected);
    }

    #[test]
    fn equal_traces_give_one_digest_and_a_changed_record_another() {
        assert_eq!(trace([1, 2, 3]).digest(), trace([1, 2, 3]).digest());
        assert_ne!(trace([1, 2, 3]).digest(), trace([1, 2, 4]).digest());
        assert_ne!(trace([1, 2]).digest(), trace([1, 2, 3]).digest());
        let bytes = [decision(1).to_bytes(), decision(2).to_bytes()].concat();
        assert_eq!(
            trace([1, 2]).digest(),
            ContentHash::of(&bytes),
            "the hash of the records' bytes"
        );
    }

    #[test]
    fn the_failure_text_holds_what_a_replay_needs() {
        let case = "sim::i6::stale_holder_is_fenced_inside_a_verb";
        let text = failed(case, 4_294_967_296)
            .failure_text()
            .expect("a failed report");
        for line in [
            "tod-sim: case sim::i6::stale_holder_is_fenced_inside_a_verb failed at seed 4294967296",
            "failure: I6.c: a stale lease's commit applied",
            "words: crash,delay,skew",
            "the last 16 of 20 decisions, oldest first:",
            "  #4 kind=3 slot=1 call=40 value=4",
            "  #19 kind=3 slot=1 call=40 value=19",
            "replay: TOD_SEED=4294967296 cargo test -p tod-sim -- \
             sim::i6::stale_holder_is_fenced_inside_a_verb --exact",
            "replay: cargo run --release --locked --bin tod-sim -- --seed 4294967296 --case \
             sim::i6::stale_holder_is_fenced_inside_a_verb",
        ] {
            assert!(text.lines().any(|held| held == line), "{line}\n{text}");
        }
        assert!(!text.contains("#3 "), "only the last 16 decisions:\n{text}");
        assert_eq!(
            Report::new(case, 0).failure_text(),
            None,
            "a passing report has none"
        );
    }

    #[test]
    fn the_failure_ids_are_a_closed_list() {
        let end = FailureId::End {
            name: "end_operations".to_owned(),
            clauses: vec!["I2.i".to_owned(), "I2.e".to_owned()],
        };
        let ids = [
            (FailureId::Clause("I1.a".to_owned()), "I1.a"),
            (end, "end_operations(I2.i,I2.e)"),
            (FailureId::LivenessBound, "liveness-bound"),
            (FailureId::DeadSlotBound, "dead-slot-bound"),
            (FailureId::UnclassifiedError, "unclassified-error"),
            (FailureId::Panic, "panic"),
        ];
        for (id, text) in ids {
            assert_eq!(id.to_string(), text);
        }
    }

    #[test]
    fn the_report_line_holds_the_fields_in_order() {
        let mut report = failed("sim::i1::a", 7);
        report.trace = Trace::default();
        report
            .witnesses
            .extend([("ack_moved", 2), ("read_failed", 1)]);
        report.premises.insert("probe_judged", 3);
        report.words.extend([Word::Reorder, Word::Duplicate]);
        report.fault_calls = 600;
        report.liveness_calls = 41;
        let digest = "af1349b9f5f9a1a6a0404dea36dcc9499bcb25c9adc112b7cc9a93cae41f3262";
        let expected = format!(
            "tod-sim case=sim::i1::a seed=7 digest={digest} words=crash,duplicate,reorder,delay,skew verdict=fail:I6.c \
             witnesses=ack_moved:2,read_failed:1 premises=probe_judged:3 accepted=none \
             calls=fault:600,liveness:41\n"
        );
        let mut out = Vec::new();
        report
            .write_line(&mut out)
            .expect("a vector takes the line");
        assert_eq!(String::from_utf8(out).expect("the line is text"), expected);
    }

    fn passing(seed: u64, oracle: Oracle) -> Report {
        let mut report = Report::new("sim::i1::passing", seed);
        report.trace = trace([seed]);
        if seed == 7 {
            report.witnesses.insert("ack_moved", 1);
        }
        if oracle == Oracle::On {
            report.premises.insert("probe_judged", 1);
        }
        report
    }

    fn drifting(seed: u64, oracle: Oracle) -> Report {
        let mut report = Report::new("sim::i2::drifting", seed);
        report.trace = trace([seed, u64::from(oracle == Oracle::On)]);
        report.witnesses.insert("stray", 1);
        report
    }

    fn switched(seed: u64, oracle: Oracle) -> Report {
        let mut report = Report::new("sim::i3::switched", seed);
        let witness = if oracle == Oracle::Off {
            "off_only"
        } else {
            "on_only"
        };
        report.witnesses.insert(witness, 1);
        report
    }

    fn misnamed(seed: u64, _: Oracle) -> Report {
        Report::new("sim::i5::another_name", seed)
    }

    fn failing(seed: u64, _: Oracle) -> Report {
        failed("sim::i6::failing", seed)
    }

    const CASES: [Case; 3] = [
        Case {
            name: "sim::i1::passing",
            invariant: 1,
            run: passing,
        },
        Case {
            name: "sim::i2::drifting",
            invariant: 2,
            run: drifting,
        },
        Case {
            name: "sim::i6::failing",
            invariant: 6,
            run: failing,
        },
    ];

    #[test]
    fn the_case_runner_writes_the_line_and_returns_the_report_or_the_failure_text() {
        let mut out = Vec::new();
        let report = run_case(&CASES, "sim::i1::passing", Ok(7), &mut out).expect("a passing case");
        assert_eq!(
            report,
            passing(7, Oracle::On),
            "the case runs with the whole oracle on"
        );
        assert_eq!(
            String::from_utf8(out).expect("text"),
            format!("{}\n", report.line())
        );

        let mut out = Vec::new();
        let text =
            run_case(&CASES, "sim::i6::failing", Ok(9), &mut out).expect_err("a failing case");
        assert_eq!(Some(text), failing(9, Oracle::On).failure_text());
        assert!(!out.is_empty(), "a failing case writes its report line too");

        let error = "18446744073709551616"
            .parse::<u64>()
            .expect_err("past u64")
            .to_string();
        let text = run_case(
            &CASES,
            "sim::i1::passing",
            Err(error.clone()),
            &mut Vec::new(),
        );
        let text = text.expect_err("a seed that did not parse");
        assert!(
            text.contains("sim::i1::passing") && text.contains(&error),
            "{text}"
        );

        let text = run_case(&CASES, "sim::i9::absent", Ok(0), &mut Vec::new());
        assert!(text.expect_err("no such case").contains("sim::i9::absent"));

        let misnamed = [Case {
            name: "sim::i5::misnamed",
            invariant: 5,
            run: misnamed,
        }];
        let text = run_case(&misnamed, "sim::i5::misnamed", Ok(0), &mut Vec::new());
        let text = text.expect_err("a report under another name");
        assert!(text.contains("sim::i5::another_name"), "{text}");
        let found = sweep(&misnamed, 0, &[], &[]);
        assert_eq!(found.len(), 64, "each of the 64 runs names the mismatch");
    }

    #[test]
    fn the_sweep_names_each_missing_or_unequal_requirement() {
        let witnesses = [
            ("ack_moved", Some("sim::i1::")),
            ("never", None),
            ("stray", Some("sim::i1::")),
            ("stray", None),
        ];
        let premises = [("probe_judged", "sim::i1::"), ("probe_judged", "sim::i2::")];
        let found = sweep(&CASES[..2], 7, &witnesses, &premises);
        let expected = [
            "case sim::i2::drifting at seed 7: the digest differs between the oracle off and on",
            "case sim::i2::drifting at seed 7: the premise probe_judged stayed at zero with the oracle on",
            "the witness never never occurred in any case for seeds 0 to 63",
            "the witness stray never occurred in a case under sim::i1:: for seeds 0 to 63; it occurred in \
             sim::i2::drifting",
        ];
        assert_eq!(found, expected);

        let found = sweep(&CASES[..1], 7, &witnesses[..1], &premises[..1]);
        assert_eq!(found, Vec::<String>::new(), "every requirement met");

        let switched = [Case {
            name: "sim::i3::switched",
            invariant: 3,
            run: switched,
        }];
        let found = sweep(&switched, 5, &[("off_only", None), ("on_only", None)], &[]);
        let expected = [
            "case sim::i3::switched at seed 5: the witness counters differ between the oracle off and on",
            "the witness on_only never occurred in any case for seeds 0 to 63",
        ];
        assert_eq!(found, expected, "the sweep's 64 runs take the oracle off");

        let found = sweep(&CASES[2..], 3, &[], &[("probe_judged", "sim::i5::")]);
        assert_eq!(
            found.len(),
            66,
            "64 failed runs, the failed oracle-on run, and the empty prefix"
        );
        assert_eq!(
            found[0],
            "case sim::i6::failing failed at seed 0 with the oracle off: I6.c"
        );
        assert_eq!(
            found[64],
            "case sim::i6::failing at seed 3 failed with the oracle on: I6.c"
        );
        assert_eq!(
            found[65],
            "the premise probe_judged: no case stands under sim::i5::"
        );
    }

    #[test]
    fn a_draw_below_a_bound_is_the_remainder_of_the_streams_next_value() {
        let (stream, twin) = (InMemoryEntropy::new(9), InMemoryEntropy::new(9));
        for bound in [1, 2, 7, u64::MAX] {
            let expected = twin.next_u128() % u128::from(bound);
            assert_eq!(u128::from(below(&stream, bound)), expected, "bound {bound}");
        }
    }

    #[test]
    fn the_report_and_the_trace_are_send() {
        fn send<T: Send>() {}
        send::<Report>();
        send::<Trace>();
    }
}
