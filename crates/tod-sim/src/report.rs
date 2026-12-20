//! The graded tests share `run_case` and `sweep`.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::{self, Write as _};
use std::io;

use tod_core::records::ContentHash;

pub const LAST_DECISIONS: usize = 16;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Decision {
    /// `docs/decisions/` assigns each unit the `kind` range it may emit.
    pub kind: u16,
    /// The slot's number, or `Decision::NO_SLOT` for a decision of the whole run.
    pub slot: u16,
    /// The count of `slot`'s port calls that reached `Engine::before` before this decision; for `NO_SLOT`, the
    /// count over all slots.
    pub call: u32,
    pub value: u64,
}

impl Decision {
    pub const LEN: usize = 16;
    pub const NO_SLOT: u16 = u16::MAX;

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
    End {
        name: String,
        clauses: Vec<String>,
    },
    LivenessBound,
    /// At the run's end a slot retains an attempt whose last answer was `Contended`, or the liveness phase ends
    /// with an `Open` wait whose deadline lies at or after the store's time.
    NotLive,
    /// At the liveness phase's quiescent end, a planned arrival whose condition never held stands unpushed.
    ArrivalHeld,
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
            Self::NotLive => f.write_str("not-live"),
            Self::ArrivalHeld => f.write_str("arrival-held"),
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

/// The oracle observes the run. For a run that satisfies the oracle checks, both settings produce the same trace
/// digest and witness counters. `sweep` checks that equality at one seed per case. The switch turns off the
/// predicates, the call rules and the end conditions alone; every other failure, such as a bound, a panic,
/// `not-live` or an unclassified error of a role step, fails a run with the oracle off too.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Oracle {
    On,
    Off,
}

impl Oracle {
    const fn name(self) -> &'static str {
        match self {
            Self::On => "on",
            Self::Off => "off",
        }
    }
}

pub type Counts = BTreeMap<&'static str, u64>;

/// When `oracle == Oracle::On`, `Replay` selects the commands that `Report::failure_text` appends.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Replay {
    #[default]
    TestAndBinary,
    IgnoredTest,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[must_use = "inspect the simulation verdict"]
pub struct Report {
    pub case: &'static str,
    pub seed: u64,
    pub trace: Trace,
    /// Fault words selected by the plan, including those whose faults never land.
    pub enabled_words: BTreeSet<Word>,
    pub words: BTreeSet<Word>,
    pub failure: Option<Failure>,
    pub witnesses: Counts,
    pub premises: Counts,
    pub accepted: Counts,
    pub fault_calls: u32,
    pub liveness_calls: u32,
    pub replay: Replay,
}

impl Report {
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
        Some(self.describe_failure(self.failure.as_ref()?, Oracle::On))
    }

    fn describe_failure(&self, failure: &Failure, oracle: Oracle) -> String {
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
        if oracle == Oracle::On {
            let test = format!("replay: TOD_SEED={seed} cargo test -p tod-sim -- {case} --exact");
            let _ = match self.replay {
                Replay::TestAndBinary => text.write_str(&replay(case, seed)),
                Replay::IgnoredTest => writeln!(text, "{test} --ignored"),
            };
        }
        text
    }

    fn word_list(&self) -> String {
        joined(self.words.iter().map(|word| word.name().to_owned()))
    }
}

/// The two replay commands of a failed run of `case` at `seed`, each on a line of its own.
#[must_use]
pub fn replay(case: &str, seed: u64) -> String {
    format!(
        "replay: TOD_SEED={seed} cargo test -p tod-sim -- {case} --exact\n\
         replay: cargo run --release --locked --bin tod-sim -- --seed {seed} --case {case}\n"
    )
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

/// `run_case` runs the named case with `Oracle::On` and writes its report line to `out`.
///
/// # Errors
///
/// Before any write: two cases of one name in the list, no case named `name`, a seed that did not parse, or a
/// report of another case or seed. After the write: the failure text of a failed case. A writer error, for a
/// passing case too, comes first, followed by any failure text.
pub fn run_case(
    cases: &[Case],
    name: &str,
    seed: Result<u64, String>,
    out: &mut dyn io::Write,
) -> Result<Report, String> {
    if let Some(twice) = duplicate(cases) {
        return Err(format!("tod-sim: the list holds two cases named {twice}"));
    }
    let case = cases
        .iter()
        .find(|case| case.name == name)
        .ok_or_else(|| format!("tod-sim: no case of the list is named {name}"))?;
    let seed =
        seed.map_err(|error| format!("tod-sim: case {name}: TOD_SEED does not parse: {error}"))?;
    let report = checked(case, seed, Oracle::On).map_err(|error| format!("tod-sim: {error}"))?;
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

pub(crate) fn duplicate(cases: &[Case]) -> Option<&'static str> {
    let mut names = BTreeSet::new();
    cases
        .iter()
        .map(|case| case.name)
        .find(|name| !names.insert(*name))
}

fn checked(case: &Case, seed: u64, oracle: Oracle) -> Result<Report, String> {
    let report = (case.run)(seed, oracle);
    if (report.case, report.seed) == (case.name, seed) {
        return Ok(report);
    }
    let failed = report.failure.as_ref();
    let failed = failed.map_or_else(String::new, |failure| format!(", failed: {}", failure.id));
    Err(format!(
        "case {} at seed {seed} with the oracle {} returned a report of case {} at seed {}{failed}",
        case.name,
        oracle.name(),
        report.case,
        report.seed
    ))
}

fn observed(case: &Case, seed: u64, oracle: Oracle, found: &mut Vec<String>) -> Option<Report> {
    let report = checked(case, seed, oracle)
        .map_err(|error| found.push(error))
        .ok()?;
    if let Some(failure) = &report.failure {
        let mode = oracle.name();
        found.push(format!(
            "case {} at seed {seed} failed with the oracle {mode}: {}\n{}",
            case.name,
            failure.id,
            report.describe_failure(failure, oracle)
        ));
    }
    Some(report)
}

pub const SWEEP_SEEDS: std::ops::Range<u64> = 0..64;

/// Witness occurrence counts the runs of `SWEEP_SEEDS` alone. When `oracle_seed` lies in `SWEEP_SEEDS`, `sweep`
/// reuses that seed's `Oracle::Off` report for comparison. A caller compares oracle behavior on a fault path at
/// an `oracle_seed` whose run reaches that path.
#[must_use]
pub fn sweep(
    cases: &[Case],
    oracle_seed: u64,
    witnesses: &[(&str, Option<&str>)],
    premises: &[(&str, &str)],
) -> Vec<String> {
    if let Some(twice) = duplicate(cases) {
        return vec![format!("the list holds two cases named {twice}")];
    }
    let mut found = Vec::new();
    let mut occurred: BTreeMap<&'static str, BTreeSet<&'static str>> = BTreeMap::new();
    for case in cases {
        let mut off = None;
        for seed in SWEEP_SEEDS {
            let Some(report) = observed(case, seed, Oracle::Off, &mut found) else {
                continue;
            };
            for (&name, _) in report.witnesses.iter().filter(|(_, count)| **count > 0) {
                occurred.entry(name).or_default().insert(case.name);
            }
            if seed == oracle_seed {
                off = Some(report);
            }
        }
        if !SWEEP_SEEDS.contains(&oracle_seed) {
            off = observed(case, oracle_seed, Oracle::Off, &mut found);
        }
        let Some(on) = observed(case, oracle_seed, Oracle::On, &mut found) else {
            continue;
        };
        let at = format!("case {} at seed {oracle_seed}", case.name);
        if let Some(off) = off {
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
        }
        for &(premise, prefix) in premises {
            let gives = |on: &Report| on.premises.get(premise).is_some_and(|count| *count > 0);
            let given = |seed| checked(case, seed, Oracle::On).is_ok_and(|on| gives(&on));
            let mut seeds = SWEEP_SEEDS;
            if case.name.starts_with(prefix) && !gives(&on) && !seeds.any(given) {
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
            "the witness {witness} never occurred in {place} for seeds {} to {}{elsewhere}",
            SWEEP_SEEDS.start,
            SWEEP_SEEDS.end - 1
        ));
    }
    found
}

#[cfg(test)]
mod tests {
    use std::panic::{AssertUnwindSafe, catch_unwind};

    use tod_core::ports::entropy::{Entropy, InMemoryEntropy};
    use tod_core::records::ContentHash;

    use super::{
        Case, Decision, Failure, FailureId, Oracle, Report, Trace, Word, hex, run_case, sweep,
    };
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
        let at = |slot| {
            Decision {
                kind: 3,
                slot,
                call: 0,
                value: 9,
            }
            .to_bytes()
        };
        assert_eq!(Decision::NO_SLOT, u16::MAX);
        assert_ne!(at(0), at(Decision::NO_SLOT), "slot 0 is a slot");
        assert_ne!(at(u16::MAX - 1), at(Decision::NO_SLOT));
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
        let reversed = [3, 2, 1].map(|value| decision(value).to_bytes()).concat();
        assert_eq!(trace([3, 2, 1]).digest(), ContentHash::of(&reversed));
        assert_ne!(
            trace([3, 2, 1]).digest(),
            trace([1, 2, 3]).digest(),
            "the order of the records counts"
        );
        let twice = [decision(5).to_bytes(), decision(5).to_bytes()].concat();
        assert_eq!(
            trace([5, 5]).records().len(),
            2,
            "a repeated decision stays"
        );
        assert_eq!(trace([5, 5]).digest(), ContentHash::of(&twice));
        assert_ne!(trace([5, 5]).digest(), trace([5]).digest());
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
            "replay: TOD_SEED=4294967296 cargo test -p tod-sim -- \
             sim::i6::stale_holder_is_fenced_inside_a_verb --exact",
            "replay: cargo run --release --locked --bin tod-sim -- --seed 4294967296 --case \
             sim::i6::stale_holder_is_fenced_inside_a_verb",
        ] {
            assert!(text.lines().any(|held| held == line), "{line}\n{text}");
        }
        assert_eq!(
            Report::new(case, 0).failure_text(),
            None,
            "a passing report has none"
        );
        let text = failed(case, u64::MAX)
            .failure_text()
            .expect("a failed report");
        for line in [
            "tod-sim: case sim::i6::stale_holder_is_fenced_inside_a_verb failed at seed 18446744073709551615",
            "replay: TOD_SEED=18446744073709551615 cargo test -p tod-sim -- \
             sim::i6::stale_holder_is_fenced_inside_a_verb --exact",
            "replay: cargo run --release --locked --bin tod-sim -- --seed 18446744073709551615 --case \
             sim::i6::stale_holder_is_fenced_inside_a_verb",
        ] {
            assert!(text.lines().any(|held| held == line), "{line}\n{text}");
        }
    }

    #[test]
    fn a_report_s_replay_value_selects_the_replay_lines_of_its_failure_text() {
        let replay = |report: &Report| -> Vec<String> {
            let text = report.failure_text().expect("a failed report");
            assert!(text.ends_with('\n'), "{text}");
            let lines = text
                .lines()
                .skip_while(|line| !line.starts_with("replay: "));
            lines.map(str::to_owned).collect()
        };
        let mut report = failed("sim::i6::a", 9);
        assert_eq!(
            replay(&report),
            [
                "replay: TOD_SEED=9 cargo test -p tod-sim -- sim::i6::a --exact",
                "replay: cargo run --release --locked --bin tod-sim -- --seed 9 --case sim::i6::a",
            ]
        );
        report.replay = super::Replay::IgnoredTest;
        assert_eq!(
            replay(&report),
            ["replay: TOD_SEED=9 cargo test -p tod-sim -- sim::i6::a --exact --ignored"]
        );
    }

    #[test]
    fn the_failure_text_shows_the_last_sixteen_decisions_in_order() {
        let digests = [
            "af1349b9f5f9a1a6a0404dea36dcc9499bcb25c9adc112b7cc9a93cae41f3262",
            "2a9146f2d5c8416dab05d023d643aa9d672d8d73d0283336014ceadbf1b161c5",
            "9b578f071019f7d5ba8660be98171a27dc16e24cf7c30a8b3933f95b1c42d83e",
            "eada128ef31be7c6fb697c969044dd14aae32c8fb04cfbf7beb748c06cfd77f6",
            "a4eb6ee513bd19e25a950dc919917bbf76a95f06403141f9a2e739a14f4a6a20",
        ];
        for (nth, length) in [0, 3, 16, 17, 20].into_iter().enumerate() {
            let mut report = failed("sim::i6::a", 9);
            report.trace = trace((0..length).map(|index| 1000 - index));
            let text = report.failure_text().expect("a failed report");
            let lines: Vec<&str> = text.lines().collect();
            let shown = length.min(16);
            let header = format!("the last {shown} of {length} decisions, oldest first:");
            let at = lines
                .iter()
                .position(|line| *line == header)
                .unwrap_or_else(|| panic!("{header}\n{text}"));
            let expected: Vec<String> = (length - shown..length)
                .map(|index| format!("  #{index} kind=3 slot=1 call=40 value={}", 1000 - index))
                .collect();
            let rows: Vec<String> = lines[at + 1..lines.len() - 2]
                .iter()
                .map(|line| (*line).to_owned())
                .collect();
            assert_eq!(rows, expected, "length {length}");
            assert_eq!(
                lines[lines.len() - 2],
                "replay: TOD_SEED=9 cargo test -p tod-sim -- sim::i6::a --exact"
            );
            assert_eq!(
                lines[lines.len() - 1],
                "replay: cargo run --release --locked --bin tod-sim -- --seed 9 --case sim::i6::a"
            );
            let bytes: Vec<u8> = (0..length)
                .flat_map(|index| decision(1000 - index).to_bytes())
                .collect();
            let digest = format!("digest: {}", hex(&ContentHash::of(&bytes)));
            assert!(lines.contains(&digest.as_str()), "{digest}\n{text}");
            let pinned = format!("digest: {}", digests[nth]);
            assert!(lines.contains(&pinned.as_str()), "{pinned}\n{text}");
        }
        let mut report = failed("sim::i6::a", 9);
        report.trace = trace([7, 7]);
        let text = report.failure_text().expect("a failed report");
        for row in [
            "  #0 kind=3 slot=1 call=40 value=7",
            "  #1 kind=3 slot=1 call=40 value=7",
        ] {
            assert!(text.lines().any(|line| line == row), "{row}\n{text}");
        }
    }

    const fn variant(id: &FailureId) -> u8 {
        match id {
            FailureId::Clause(_) => 0,
            FailureId::End { .. } => 1,
            FailureId::LivenessBound => 2,
            FailureId::DeadSlotBound => 3,
            FailureId::UnclassifiedError => 4,
            FailureId::Panic => 5,
            FailureId::NotLive => 6,
            FailureId::ArrivalHeld => 7,
        }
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
            (FailureId::NotLive, "not-live"),
            (FailureId::ArrivalHeld, "arrival-held"),
        ];
        let variants: Vec<u8> = ids.iter().map(|(id, _)| variant(id)).collect();
        assert_eq!(variants, [0, 1, 2, 3, 4, 5, 6, 7], "one id of each variant");
        for (id, text) in ids {
            assert_eq!(id.to_string(), text);
        }
        let alone = FailureId::End {
            name: "end_waits".to_owned(),
            clauses: vec!["I3.e".to_owned()],
        };
        assert_eq!(
            alone.to_string(),
            "end_waits(I3.e)",
            "one clause keeps the form"
        );
    }

    const fn rank(word: Word) -> u8 {
        match word {
            Word::Crash => 0,
            Word::Duplicate => 1,
            Word::Reorder => 2,
            Word::Delay => 3,
            Word::Skew => 4,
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
        report.accepted.extend([("settled", 5), ("closed", 4)]);
        report.words.extend([Word::Reorder, Word::Duplicate]);
        let ranks: Vec<u8> = report.words.iter().map(|word| rank(*word)).collect();
        assert_eq!(
            ranks,
            [0, 1, 2, 3, 4],
            "one word of each kind, in rank order"
        );
        report.fault_calls = 600;
        report.liveness_calls = 41;
        let digest = "af1349b9f5f9a1a6a0404dea36dcc9499bcb25c9adc112b7cc9a93cae41f3262";
        let expected = format!(
            "tod-sim case=sim::i1::a seed=7 digest={digest} words=crash,duplicate,reorder,delay,skew verdict=fail:I6.c \
             witnesses=ack_moved:2,read_failed:1 premises=probe_judged:3 accepted=closed:4,settled:5 \
             calls=fault:600,liveness:41\n"
        );
        let mut out = Vec::new();
        report
            .write_line(&mut out)
            .expect("a vector takes the line");
        assert_eq!(String::from_utf8(out).expect("the line is text"), expected);
        let passing = Report::new("sim::i1::a", 7).line();
        assert_eq!(
            passing,
            format!(
                "tod-sim case=sim::i1::a seed=7 digest={digest} words=none verdict=pass witnesses=none \
                 premises=none accepted=none calls=fault:0,liveness:0"
            )
        );
        let mut edge = Report::new("sim::i1::a", u64::MAX);
        edge.trace = trace([1, 2]);
        edge.witnesses.insert("ack_moved", 0);
        let bytes = [decision(1).to_bytes(), decision(2).to_bytes()].concat();
        let digest = hex(&ContentHash::of(&bytes));
        assert_eq!(
            edge.line(),
            format!(
                "tod-sim case=sim::i1::a seed=18446744073709551615 digest={digest} words=none verdict=pass \
                 witnesses=ack_moved:0 premises=none accepted=none calls=fault:0,liveness:0"
            ),
            "the largest seed, the digest of the run's own trace and a counter stored at zero"
        );
        assert_eq!(
            hex(&ContentHash::of(&[0])),
            "2d3adedff11b61f14c886e35afa036736dcd87a74d27b5c1510225d0f592e213",
            "two digits for each byte, 0x02 among them"
        );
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

    fn counted(seed: u64, oracle: Oracle) -> Report {
        let mut report = Report::new("sim::i4::counted", seed);
        report.trace = trace([seed]);
        report.witnesses.insert("zeroed", 0);
        report
            .witnesses
            .insert("counted", if oracle == Oracle::On { 2 } else { 1 });
        if seed == 63 {
            report.witnesses.insert("late", 1);
        }
        report.premises.insert("zero_premise", 0);
        report
    }

    fn late_premise(seed: u64, oracle: Oracle) -> Report {
        let mut report = Report::new("sim::i4::late_premise", seed);
        report.trace = trace([seed]);
        let given = u64::from(seed == 63 && oracle == Oracle::On);
        report.premises.insert("late_premise", given);
        report
    }

    fn off_failing(seed: u64, oracle: Oracle) -> Report {
        let mut report = Report::new("sim::i4::off_failing", seed);
        report.trace = trace([seed]);
        if oracle == Oracle::Off && seed == 64 {
            report.failure = failed("sim::i4::off_failing", seed).failure;
            report.words.insert(Word::Delay);
        }
        report
    }

    fn echoed(seed: u64, oracle: Oracle) -> Report {
        let mut report = Report::new("sim::i7::echoed", seed);
        if oracle == Oracle::Off {
            report.failure = Some(Failure {
                id: FailureId::Clause(format!("seed-{seed}")),
                detail: "the seed the case received".to_owned(),
            });
        }
        report
    }

    fn misnamed(seed: u64, _: Oracle) -> Report {
        Report::new("sim::i5::another_name", seed)
    }

    fn reseeded(seed: u64, _: Oracle) -> Report {
        Report::new("sim::i5::reseeded", seed + 1)
    }

    fn on_misnamed(seed: u64, oracle: Oracle) -> Report {
        let name = match oracle {
            Oracle::On => "sim::i5::another_name",
            Oracle::Off => "sim::i5::on_misnamed",
        };
        Report::new(name, seed)
    }

    fn off_misnamed(seed: u64, oracle: Oracle) -> Report {
        let name = if oracle == Oracle::Off && seed == 64 {
            "sim::i5::another_name"
        } else {
            "sim::i5::off_misnamed"
        };
        Report::new(name, seed)
    }

    fn failing(seed: u64, _: Oracle) -> Report {
        failed("sim::i6::failing", seed)
    }

    fn twice_first(seed: u64, _: Oracle) -> Report {
        Report::new("sim::i8::twice", seed)
    }

    fn twice_second(seed: u64, _: Oracle) -> Report {
        let mut report = Report::new("sim::i8::twice", seed);
        report.witnesses.insert("second_only", 1);
        report
    }

    fn split(seed: u64, oracle: Oracle) -> Report {
        let mut report = Report::new("sim::i4::split", seed);
        report.trace = trace([seed, u64::from(oracle == Oracle::On)]);
        if oracle == Oracle::Off && seed == 64 {
            report.witnesses.insert("outside_only", 1);
        }
        report
    }

    fn stamped(seed: u64, _: Oracle) -> Report {
        let mut report = failed("sim::i5::stamped", seed + 1);
        report.witnesses.insert("stamped_only", 1);
        report
    }

    fn inner(seed: u64, _: Oracle) -> Report {
        let mut report = Report::new("outer::sim::i1::inner", seed);
        report.witnesses.insert("inner_only", 1);
        report
    }

    fn broken(seed: u64, oracle: Oracle) -> Report {
        let mut report = Report::new("sim::i4::broken", seed);
        report.trace = trace([seed, u64::from(oracle == Oracle::On)]);
        if seed == 64 {
            report.failure = failed("sim::i4::broken", seed).failure;
        }
        report
    }

    fn early(seed: u64, _: Oracle) -> Report {
        let mut report = Report::new("sim::i0::early", seed);
        report.witnesses.insert("both", 1);
        report
    }

    fn late(seed: u64, _: Oracle) -> Report {
        let mut report = Report::new("sim::i9::late", seed);
        report.witnesses.insert("both", 1);
        report
    }

    fn marked(seed: u64, _: Oracle) -> Report {
        let mut report = failed("sim::i6::marked", seed);
        report.witnesses.insert("seen_failing", 1);
        report
    }

    fn never(_: u64, _: Oracle) -> Report {
        panic!("a case of a doubled name ran")
    }

    const fn case(name: &'static str, run: fn(u64, Oracle) -> Report) -> Case {
        Case {
            name,
            invariant: 1,
            run,
        }
    }

    const CASES: [Case; 3] = [
        case("sim::i1::passing", passing),
        case("sim::i2::drifting", drifting),
        case("sim::i6::failing", failing),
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
        let line = format!("{}\n", failing(9, Oracle::On).line());
        assert_eq!(
            String::from_utf8(out).expect("text"),
            line,
            "one report line"
        );

        let error = "18446744073709551616"
            .parse::<u64>()
            .expect_err("past u64")
            .to_string();
        let mut out = Vec::new();
        let text = run_case(&CASES, "sim::i1::passing", Err(error.clone()), &mut out);
        let text = text.expect_err("a seed that did not parse");
        assert!(
            text.contains("sim::i1::passing") && text.contains(&error),
            "{text}"
        );
        assert!(out.is_empty(), "a seed that did not parse runs no case");

        let text = run_case(&CASES, "sim::i9::absent", Ok(0), &mut out);
        assert!(text.expect_err("no such case").contains("sim::i9::absent"));
        assert!(out.is_empty(), "a name the list lacks runs no case");

        for part in ["sim::i1::pass", "passing", "sim::i1::passing::more", ""] {
            let mut out = Vec::new();
            let text = run_case(&CASES, part, Ok(7), &mut out);
            let expected = format!("tod-sim: no case of the list is named {part}");
            assert_eq!(text, Err(expected), "a case is found by its whole name");
            assert!(out.is_empty(), "no case ran for {part:?}");
        }
    }

    #[test]
    fn the_case_runner_refuses_a_report_of_another_identity_or_a_doubled_name() {
        for (run, returned) in [
            (
                misnamed as fn(u64, Oracle) -> Report,
                "sim::i5::another_name at seed 3",
            ),
            (reseeded, "sim::i5::reseeded at seed 4"),
        ] {
            let list = [case("sim::i5::reseeded", run)];
            let mut out = Vec::new();
            let text = run_case(&list, "sim::i5::reseeded", Ok(3), &mut out);
            let text = text.expect_err("a report of another identity");
            let expected = format!(
                "tod-sim: case sim::i5::reseeded at seed 3 with the oracle on returned a report of case {returned}"
            );
            assert_eq!(text, expected);
            assert!(out.is_empty(), "the runner writes no line for it");
        }
        let list = [case("sim::i5::stamped", stamped)];
        let mut out = Vec::new();
        let text = run_case(&list, "sim::i5::stamped", Ok(3), &mut out);
        assert_eq!(
            text.expect_err("a failed report of another seed"),
            "tod-sim: case sim::i5::stamped at seed 3 with the oracle on returned a report of case \
             sim::i5::stamped at seed 4, failed: I6.c"
        );
        assert!(out.is_empty(), "the runner writes no line for it");
        for twice in [
            [
                case("sim::i8::twice", twice_first),
                case("sim::i8::twice", twice_second),
            ],
            [case("sim::i8::twice", never), case("sim::i8::twice", never)],
        ] {
            let mut out = Vec::new();
            let text = run_case(&twice, "sim::i8::twice", Ok(0), &mut out);
            let text = text.expect_err("a doubled name");
            assert_eq!(
                text,
                "tod-sim: the list holds two cases named sim::i8::twice"
            );
            assert!(out.is_empty(), "no case ran and no line was written");
        }
        let apart = [
            case("sim::i1::passing", never),
            case("sim::i8::twice", never),
            case("sim::i2::drifting", never),
            case("sim::i8::twice", never),
        ];
        let mut out = Vec::new();
        let text = run_case(&apart, "sim::i1::passing", Ok(0), &mut out);
        assert_eq!(
            text.expect_err("a doubled name with a case between the two"),
            "tod-sim: the list holds two cases named sim::i8::twice"
        );
        assert!(out.is_empty(), "no case ran and no line was written");
        let found = sweep(&apart, 0, &[], &[]);
        assert_eq!(found, ["the list holds two cases named sim::i8::twice"]);
    }

    #[test]
    fn the_case_runner_returns_the_writers_error() {
        let mut full: &mut [u8] = &mut [];
        let text = run_case(&CASES, "sim::i6::failing", Ok(9), &mut full);
        let text = text.expect_err("the writer refuses the line");
        assert!(text.contains("the report line was not written"), "{text}");
        let failure = failing(9, Oracle::On)
            .failure_text()
            .expect("a failed report");
        assert!(text.ends_with(&failure), "{text}");

        let mut full: &mut [u8] = &mut [];
        let text = run_case(&CASES, "sim::i1::passing", Ok(7), &mut full);
        let text = text.expect_err("a passing case meets the writer's error too");
        assert!(
            text.starts_with("tod-sim: case sim::i1::passing: the report line was not written")
        );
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

        let found = sweep(&CASES[..2], 7, &[], &[("probe_judged", "sim::i")]);
        let expected = [
            "case sim::i2::drifting at seed 7: the digest differs between the oracle off and on",
            "case sim::i2::drifting at seed 7: the premise probe_judged stayed at zero with the oracle on",
        ];
        assert_eq!(
            found, expected,
            "a premise is required in every case under its prefix"
        );

        let switched = [case("sim::i3::switched", switched)];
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
            found[0].lines().next().unwrap(),
            "case sim::i6::failing at seed 0 failed with the oracle off: I6.c"
        );
        let failure = failing(3, Oracle::On)
            .failure_text()
            .expect("a failed report");
        assert_eq!(
            found[64],
            format!("case sim::i6::failing at seed 3 failed with the oracle on: I6.c\n{failure}"),
            "the oracle-on failure carries its failure text and both replay commands"
        );
        assert_eq!(
            found[65],
            "the premise probe_judged: no case stands under sim::i5::"
        );
    }

    #[test]
    fn the_sweep_reads_stored_zeros_and_changed_counts() {
        let counted = [case("sim::i4::counted", counted)];
        let witnesses = [("zeroed", None), ("late", Some("sim::i4::"))];
        let found = sweep(&counted, 5, &witnesses, &[("zero_premise", "sim::i4::")]);
        let expected = [
            "case sim::i4::counted at seed 5: the witness counters differ between the oracle off and on",
            "case sim::i4::counted at seed 5: the premise zero_premise stayed at zero with the oracle on",
            "the witness zeroed never occurred in any case for seeds 0 to 63",
        ];
        assert_eq!(
            found, expected,
            "a witness of seed 63 alone meets its requirement"
        );
    }

    #[test]
    fn the_sweep_takes_a_premise_from_any_seed_of_its_range_with_the_oracle_on() {
        let late = [case("sim::i4::late_premise", late_premise)];
        let found = sweep(&late, 5, &[], &[("late_premise", "sim::i4::")]);
        assert_eq!(found, Vec::<String>::new(), "seed 63 gives the premise");
    }

    #[test]
    fn the_sweep_runs_seeds_0_to_63_and_checks_both_comparison_runs() {
        let echoed = [case("sim::i7::echoed", echoed)];
        let found = sweep(&echoed, 100, &[], &[]);
        let expected: Vec<String> = (0..64)
            .chain([100])
            .map(|seed| {
                format!(
                    "case sim::i7::echoed at seed {seed} failed with the oracle off: seed-{seed}"
                )
            })
            .collect();
        let headers: Vec<_> = found
            .iter()
            .map(|text| text.lines().next().unwrap())
            .collect();
        assert_eq!(headers, expected, "each run receives its own seed");

        let off_failing = [case("sim::i4::off_failing", off_failing)];
        let found = sweep(&off_failing, 64, &[], &[]);
        let [text] = found.as_slice() else {
            panic!("expected one failure: {found:?}")
        };
        for line in [
            "case sim::i4::off_failing at seed 64 failed with the oracle off: I6.c",
            "failure: I6.c: a stale lease's commit applied",
            "words: delay",
            "the last 1 of 1 decisions, oldest first:",
            "  #0 kind=3 slot=1 call=40 value=64",
        ] {
            assert!(
                text.lines().any(|actual| actual == line),
                "missing {line}: {text}"
            );
        }
        assert!(
            !text.contains("replay:"),
            "ordinary replay enables the oracle"
        );

        let on_misnamed = [case("sim::i5::on_misnamed", on_misnamed)];
        let found = sweep(&on_misnamed, 64, &[], &[]);
        let expected = [
            "case sim::i5::on_misnamed at seed 64 with the oracle on returned a report of case \
             sim::i5::another_name at seed 64",
        ];
        assert_eq!(found, expected, "the oracle-on comparison run's identity");

        let off_misnamed = [case("sim::i5::off_misnamed", off_misnamed)];
        let found = sweep(&off_misnamed, 64, &[], &[]);
        let expected = [
            "case sim::i5::off_misnamed at seed 64 with the oracle off returned a report of case \
             sim::i5::another_name at seed 64",
        ];
        assert_eq!(found, expected, "the oracle-off comparison run's identity");

        let reseeded = [case("sim::i5::reseeded", reseeded)];
        let found = sweep(&reseeded, 0, &[], &[]);
        assert_eq!(
            found.len(),
            65,
            "the 64 runs and the oracle-on run name the seed"
        );
        assert_eq!(
            found[0],
            "case sim::i5::reseeded at seed 0 with the oracle off returned a report of case \
             sim::i5::reseeded at seed 1"
        );
        assert_eq!(
            found[64],
            "case sim::i5::reseeded at seed 0 with the oracle on returned a report of case \
             sim::i5::reseeded at seed 1"
        );

        let misnamed = [case("sim::i5::misnamed", misnamed)];
        assert_eq!(sweep(&misnamed, 0, &[], &[]).len(), 65);

        let twice = [
            case("sim::i8::twice", twice_first),
            case("sim::i8::twice", twice_second),
        ];
        let found = sweep(&twice, 0, &[("second_only", None)], &[]);
        assert_eq!(found, ["the list holds two cases named sim::i8::twice"]);
        let never = [case("sim::i8::twice", never), case("sim::i8::twice", never)];
        let found = sweep(&never, 0, &[], &[]);
        assert_eq!(
            found,
            ["the list holds two cases named sim::i8::twice"],
            "no case ran"
        );
    }

    #[test]
    fn the_sweep_credits_no_evidence_of_an_excluded_run() {
        let split = [case("sim::i4::split", split)];
        let found = sweep(&split, 64, &[("outside_only", None)], &[]);
        let expected = [
            "case sim::i4::split at seed 64: the digest differs between the oracle off and on",
            "case sim::i4::split at seed 64: the witness counters differ between the oracle off and on",
            "the witness outside_only never occurred in any case for seeds 0 to 63",
        ];
        assert_eq!(
            found, expected,
            "a comparison run outside 0 to 63 credits no witness"
        );

        let stamped = [case("sim::i5::stamped", stamped)];
        let found = sweep(
            &stamped,
            0,
            &[("stamped_only", None)],
            &[("absent", "sim::i5::")],
        );
        assert_eq!(
            found.len(),
            66,
            "64 runs, the oracle-on run and the missing witness"
        );
        assert_eq!(
            found[0],
            "case sim::i5::stamped at seed 0 with the oracle off returned a report of case \
             sim::i5::stamped at seed 1, failed: I6.c"
        );
        assert_eq!(
            found[65],
            "the witness stamped_only never occurred in any case for seeds 0 to 63"
        );
        assert!(
            !found.iter().any(|line| line.contains("premise")),
            "a rejected oracle-on run takes no premise check"
        );
    }

    #[test]
    fn the_sweep_reads_a_prefix_at_the_start_of_a_case_name() {
        let inner = [case("outer::sim::i1::inner", inner)];
        let witnesses = [("inner_only", Some("sim::i1::"))];
        let found = sweep(&inner, 0, &witnesses, &[("probe_judged", "sim::i1::")]);
        let expected = [
            "the premise probe_judged: no case stands under sim::i1::",
            "the witness inner_only never occurred in a case under sim::i1:: for seeds 0 to 63; it occurred in \
             outer::sim::i1::inner",
        ];
        assert_eq!(
            found, expected,
            "a name that holds the prefix past its start stands outside it"
        );
    }

    #[test]
    fn the_sweep_compares_and_checks_a_failed_comparison_run_too() {
        let broken_case = [case("sim::i4::broken", broken)];
        let found = sweep(&broken_case, 64, &[], &[("probe_judged", "sim::i4::")]);
        let failure = broken(64, Oracle::On)
            .failure_text()
            .expect("a failed report");
        let expected = [
            format!("case sim::i4::broken at seed 64 failed with the oracle off: I6.c\n{}", {
                let off = broken(64, Oracle::Off);
                off.describe_failure(off.failure.as_ref().unwrap(), Oracle::Off)
            }),
            format!("case sim::i4::broken at seed 64 failed with the oracle on: I6.c\n{failure}"),
            "case sim::i4::broken at seed 64: the digest differs between the oracle off and on".to_owned(),
            "case sim::i4::broken at seed 64: the premise probe_judged stayed at zero with the oracle on"
                .to_owned(),
        ];
        assert_eq!(
            found, expected,
            "both failed runs are named, compared and checked for the premise"
        );

        let marked = [case("sim::i6::marked", marked)];
        let found = sweep(&marked, 0, &[("seen_failing", Some("sim::i6::"))], &[]);
        assert_eq!(
            found.len(),
            65,
            "64 failed runs and the failed oracle-on run"
        );
        assert!(
            !found.iter().any(|line| line.contains("seen_failing")),
            "a failed run of the right case and seed credits its witnesses"
        );
    }

    #[test]
    fn the_sweep_finds_a_witness_in_any_case_under_its_prefix() {
        let cases = [case("sim::i0::early", early), case("sim::i9::late", late)];
        let witnesses = [
            ("both", Some("sim::i9::")),
            ("both", Some("sim::i0::")),
            ("both", None),
        ];
        let found = sweep(&cases, 0, &witnesses, &[]);
        assert_eq!(
            found,
            Vec::<String>::new(),
            "each case counts for its prefix"
        );
        let found = sweep(&cases, 0, &[("both", Some("sim::i5::"))], &[]);
        let expected = [
            "the witness both never occurred in a case under sim::i5:: for seeds 0 to 63; it occurred in \
             sim::i0::early, sim::i9::late",
        ];
        assert_eq!(found, expected);
    }

    #[test]
    fn a_draw_below_a_bound_is_the_remainder_of_the_streams_next_value() {
        let (stream, twin) = (InMemoryEntropy::new(9), InMemoryEntropy::new(9));
        for bound in [1, 2, 7, u64::MAX] {
            let expected = twin.next_u128() % u128::from(bound);
            assert_eq!(u128::from(below(&stream, bound)), expected, "bound {bound}");
        }
        let none = catch_unwind(AssertUnwindSafe(|| below(&stream, 0)));
        assert!(none.is_err(), "a draw among no candidates panics");
    }

    #[test]
    fn the_report_and_the_trace_are_send() {
        fn send<T: Send>() {}
        send::<Report>();
        send::<Trace>();
    }
}
