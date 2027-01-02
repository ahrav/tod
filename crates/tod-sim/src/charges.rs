//! `Charges` judges what each provider call cost, by clauses `S1` to `S6` of
//! `docs/decisions/773-the-rig-s-worker-makes-provider-calls-and-a-judge-of-its-own.md`.

use std::collections::btree_map::Entry;
use std::collections::{BTreeMap, BTreeSet};

use tod_core::ports::record_store::Record;
use tod_core::records::{
    CorrelationId, Cost, Hold, Key, RunId, ScopeId, Spend, TaskId, Timestamp, TraceEntry, TraceId,
};

/// The rig's own figure. It matches the kernel's constant of the same name.
const CALL_BOUND_MS: u64 = 60_000;
const ENDS: [&str; 3] = ["output", "fault", "late-output"];
const NOTHING: Cost = Cost::from_billionths(0);

pub mod witness {
    pub const LOST: &str = "call.lost";
    pub const LEFT: &str = "hold.left";
    pub const NEVER_SENT: &str = "hold.never_sent";
    pub const SETTLE_LOST: &str = "hold.settle_lost";
    pub const END_UNKNOWN: &str = "hold.end_unknown";
    pub const UNSENT_WHOLE: &str = "hold.unsent_whole";
}

/// What the judge knows of one open hold, from its admission to its removal.
#[derive(Debug, Clone, Copy, Default)]
struct Note {
    /// The run whose checkpoint was the last one stored at the admission.
    run: Option<RunId>,
    request: Option<TraceId>,
    /// The bill of the hold's send, and whether its answer was lost.
    sent: Option<(Cost, bool)>,
    end: Option<Cost>,
    /// `left` turns true once the hold's own run went on without it.
    left: bool,
}

#[derive(Debug, Default)]
pub struct Charges {
    /// The cap that the fixture gives each source's scope.
    caps: BTreeMap<ScopeId, Cost>,
    judges: bool,
    rows: BTreeMap<ScopeId, Spend>,
    notes: BTreeMap<CorrelationId, Note>,
    requests: BTreeSet<TraceId>,
    /// Each run's task, and the store's time at the commit of its checkpoint entry.
    runs: BTreeMap<RunId, (TaskId, Timestamp)>,
    newest: Option<RunId>,
    /// `begun` is true from the commit of a run's checkpoint to the end mark of that pass.
    begun: bool,
    pub counts: Vec<&'static str>,
    pub broken: Option<(&'static str, String)>,
}

/// The engine hands `Charges::applied` the records under these keys alone.
#[must_use]
pub const fn is_read(key: &Key) -> bool {
    matches!(key, Key::Spend(_) | Key::Scope(_) | Key::TraceEntry(_))
}

const fn is_old(hold: &Hold, at: Timestamp) -> bool {
    at.as_millis().saturating_sub(hold.reserved_at.as_millis()) >= CALL_BOUND_MS
}

impl Note {
    const fn clause(&self) -> &'static str {
        match (self.sent, self.request) {
            (Some(_), _) => "S4",
            (None, Some(_)) => "S3",
            (None, None) => "S2",
        }
    }

    /// What the hold's own run owes for it; `None` where the bill is above the hold.
    fn owed(&self, hold: &Hold) -> Option<Cost> {
        let cost = match self.sent {
            None => NOTHING,
            Some((_, true)) => hold.amount,
            Some((billed, false)) => billed,
        };
        Some(cost).filter(|cost| *cost <= hold.amount)
    }
}

impl Charges {
    /// With `judges` false, `Charges` keeps its evidence and its counts and evaluates no clause.
    #[must_use]
    pub fn new(caps: BTreeMap<ScopeId, Cost>, judges: bool) -> Self {
        Self {
            caps,
            judges,
            ..Self::default()
        }
    }

    /// `broken` is evaluated up to the first clause that fails.
    fn rule(&mut self, clause: &'static str, broken: impl FnOnce(&Self) -> Option<String>) {
        if self.judges
            && self.broken.is_none()
            && let Some(detail) = broken(self)
        {
            self.broken = Some((clause, detail));
        }
    }

    fn note(&self, hold: &Hold) -> Note {
        let note = self.notes.get(&hold.correlation).copied();
        note.unwrap_or_default()
    }

    fn holds(&self) -> impl Iterator<Item = &Hold> {
        self.rows.values().flat_map(|row| &row.holds)
    }

    /// `requested` limits the search to the holds that a `request` entry is bound to.
    fn newest_hold(&self, run: RunId, requested: bool) -> Option<(Hold, Note)> {
        let held = self.holds().map(|hold| (hold, self.note(hold)));
        let own = held.filter(|(_, note)| note.run == Some(run));
        let own = own.filter(|(_, note)| !requested || note.request.is_some());
        own.last().map(|(hold, note)| (hold.clone(), note))
    }

    /// `quote` is the provider's own figure for the request that it was sent.
    pub fn sent(&mut self, correlation: CorrelationId, quote: Cost, billed: Cost, lost: bool) {
        self.rule("S5", |judge| {
            let open = judge.holds().filter(|hold| hold.correlation == correlation);
            let open: Vec<_> = open.map(|hold| (hold.amount, judge.note(hold))).collect();
            let fits = matches!(open[..], [(amount, note)] if amount == quote
                && note.request.is_some() && note.sent.is_none() && note.end.is_none());
            (!fits).then(|| format!("{correlation:?}, quoted {quote:?}, was sent beside {open:?}"))
        });
        self.counts.extend(lost.then_some(witness::LOST));
        if let Some(note) = self.notes.get_mut(&correlation) {
            note.sent = Some((billed, lost));
        }
    }

    /// `puts` holds what one applied commit put at `at`.
    pub fn applied(&mut self, puts: &[Record], at: Timestamp) {
        let entries = puts.iter().filter_map(|put| match put {
            Record::TraceEntry(entry) => Some(entry),
            _ => None,
        });
        let ends = entries.clone();
        let ends = ends.filter(|entry| ENDS.contains(&entry.kind.as_str()));
        let (own, others): (Vec<_>, Vec<_>) =
            ends.partition(|entry| Some(entry.run) == self.newest);
        for end in own {
            self.ended(end);
        }
        let mut gone = Vec::new();
        for put in puts {
            match put {
                Record::Spend(row) => gone.extend(self.moved(row, at)),
                Record::Scope(scope) => self.rule("S5", |judge| {
                    let (cap, drawn) = (scope.budget.cap(), judge.caps.get(&scope.id)?);
                    (cap != *drawn).then(|| format!("the cap {drawn:?} of a scope became {cap:?}"))
                }),
                _ => {}
            }
        }
        for entry in others {
            self.rule("S4", |_| {
                let found = (entry.kind.as_str(), entry.cost, &entry.inputs[..]);
                let cites = |(hold, note): &(Hold, Note)| {
                    let request = note.request.map(Key::TraceEntry);
                    note.end.is_none() && found == ("fault", hold.amount, request.as_slice())
                };
                (!gone.iter().any(cites))
                    .then(|| format!("a dead run's entry {found:?} beside the holds {gone:?}"))
            });
        }
        for entry in entries {
            self.stored(entry, at);
        }
    }

    fn ended(&mut self, entry: &TraceEntry) {
        let held = self.newest_hold(entry.run, true);
        let clause = held.as_ref().map_or("S4", |(_, note)| note.clause());
        let owed = held.as_ref().and_then(|(hold, note)| note.owed(hold));
        let (kind, end) = (entry.kind.as_str(), Some(entry.cost));
        self.rule(clause, |_| {
            (owed != end)
                .then(|| format!("the end {kind} at {end:?}, not at {owed:?}, for {held:?}"))
        });
        if let Some((hold, note)) = held {
            self.notes.insert(hold.correlation, Note { end, ..note });
        }
    }

    fn stored(&mut self, entry: &TraceEntry, at: Timestamp) {
        self.rule("S5", |judge| {
            let again = judge.requests.contains(&entry.id);
            again.then(|| format!("the request entry {:?} was put again", entry.id))
        });
        match entry.kind.as_str() {
            "checkpoint" => {
                if let Entry::Vacant(run) = self.runs.entry(entry.run) {
                    run.insert((entry.task, at));
                    (self.newest, self.begun) = (Some(entry.run), true);
                }
            }
            "request" if self.requests.insert(entry.id) => {
                if let Some((hold, note)) = self.newest_hold(entry.run, false) {
                    let request = note.request.or(Some(entry.id));
                    self.notes
                        .insert(hold.correlation, Note { request, ..note });
                }
            }
            _ => {}
        }
    }

    /// `moved` returns the hold that left the row, with its note.
    fn moved(&mut self, row: &Spend, at: Timestamp) -> Option<(Hold, Note)> {
        let last = self.rows.insert(row.scope, row.clone());
        let last = last.unwrap_or_else(|| Spend {
            settled: NOTHING,
            holds: Vec::new(),
            ..row.clone()
        });
        let mut next = last.clone();
        let gone = last.holds.iter().position(|hold| !row.holds.contains(hold));
        let gone = gone.map(|index| next.holds.remove(index));
        if gone.is_some() {
            next.settled = last.settled.max(row.settled);
        } else {
            next.holds.extend(row.holds.last().cloned());
        }
        let run = self.newest;
        self.rule("S1", |judge| {
            let since = run.map_or(at, |run| judge.runs[&run].1);
            let own = |hold: &Hold| {
                let named = hold.call.map(|(run, _)| run);
                named == run && (since..=at).contains(&hold.reserved_at)
            };
            let strange = gone.is_none() && !row.holds.last().is_some_and(own);
            (next != *row || next == last || strange)
                .then(|| format!("under the run {run:?} the row {last:?} became {row:?}"))
        });
        if gone.is_none()
            && let Some(hold) = row.holds.last()
        {
            let note = Note {
                run,
                ..Note::default()
            };
            self.notes.insert(hold.correlation, note);
        }
        let charge = row.settled.billionths();
        let charge = charge.saturating_sub(last.settled.billionths());
        let gone = gone.map(|hold| {
            let note = self.notes.remove(&hold.correlation).unwrap_or_default();
            self.left(&hold, note, Cost::from_billionths(charge), at);
            (hold, note)
        });
        self.rule("S5", |judge| {
            let amounts = row.holds.iter().map(|hold| hold.amount);
            let amounts = amounts.chain([row.settled]).map(Cost::billionths);
            let (total, cap) = (amounts.map(u128::from).sum(), judge.caps.get(&row.scope));
            cap.is_none_or(|cap| u128::from(cap.billionths()) < total)
                .then(|| format!("the row {row:?} is above its cap {cap:?}"))
        });
        gone
    }

    fn left(&mut self, hold: &Hold, note: Note, charge: Cost, at: Timestamp) {
        let (own, clause) = (note.run == self.newest, note.clause());
        self.rule(clause, |_| {
            let owed = if own || clause == "S2" || note.end.is_some() {
                note.owed(hold)
            } else {
                is_old(hold, at).then_some(hold.amount)
            };
            let at = at.as_millis();
            (owed != Some(charge)).then(|| {
                format!(
                    "{hold:?} left at {at} ms for {charge:?}, where {owed:?} was owed; settled by its own run: {own}; {note:?}"
                )
            })
        });
        let classes: &[_] = match (clause, note.end) {
            _ if own => &[],
            ("S2", _) => &[witness::NEVER_SENT],
            (_, Some(_)) => &[witness::SETTLE_LOST],
            ("S3", None) => &[witness::END_UNKNOWN, witness::UNSENT_WHOLE],
            (_, None) => &[witness::END_UNKNOWN],
        };
        self.counts.extend(classes);
    }

    /// `started` is true at the end mark of a pass that started a run and met no fault, and `holds_run` at one behind
    /// which the worker's run lives.
    pub fn passed(&mut self, started: bool, holds_run: bool) {
        let begun = std::mem::take(&mut self.begun);
        let Some(newest) = self.newest else { return };
        let (task, stored) = self.runs[&newest];
        for hold in self.holds().cloned().collect::<Vec<_>>() {
            let note = self.note(&hold);
            if started {
                self.rule("S6", |judge| {
                    let of = note.run.and_then(|run| judge.runs.get(&run)).map(|of| of.0);
                    let may_stand = note.request.is_some() && note.end.is_none();
                    let may_stand = may_stand && !is_old(&hold, stored) || of != Some(task);
                    (!begun || note.run != Some(newest) && !may_stand).then(|| {
                        format!("{hold:?} stands behind a start of {newest:?}, whose checkpoint is new: {begun}; {note:?}")
                    })
                });
            }
            if note.run == Some(newest) && holds_run && !note.left {
                self.notes.entry(hold.correlation).or_default().left = true;
                self.counts.push(witness::LEFT);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use tod_core::records::{
        Authority, Budget, CompartmentId, ContentHash, PayloadRef, SchemaVersion, Scope, TraceKind,
    };

    use super::*;

    const ZERO: Timestamp = Timestamp::from_millis(1_000);
    const CAP: u64 = 27;

    fn cost(billionths: u64) -> Cost {
        Cost::from_billionths(billionths)
    }

    fn id(n: u64) -> CorrelationId {
        CorrelationId::mint(ZERO, n.into()).expect("an id")
    }

    fn run(n: u64) -> RunId {
        RunId::mint(ZERO, n.into()).expect("an id")
    }

    fn entry_id(n: usize) -> TraceId {
        TraceId::mint(ZERO, n as u128).expect("an id")
    }

    fn row() -> Spend {
        let scope = ScopeId::mint(ZERO, 1).expect("an id");
        Spend::new(scope, CompartmentId::of(scope), ZERO)
    }

    fn judge_of(caps: u64, judges: bool) -> Charges {
        Charges::new([(row().scope, cost(caps))].into(), judges)
    }

    /// Runs 1 to 9 belong to one task and the runs from 10 on to another.
    fn entry(id: usize, of: u64, kind: &str, charge: u64) -> TraceEntry {
        let task = TaskId::mint(ZERO, u128::from(of / 10)).expect("an id");
        let payload = PayloadRef::Stored(ContentHash::of(b""));
        let kind = TraceKind::new(kind).expect("a label");
        let (scope, home, cost) = (row().scope, row().compartment, cost(charge));
        let (id, run) = (entry_id(id), run(of));
        TraceEntry::new(id, task, run, kind, payload, cost, scope, home, ZERO)
    }

    /// Each word of `story` is one commit or one mark with its numbers, as `settle1=5`: hold 1 leaves for 5. A hold names
    /// run 1 and the time of its commit, but a `bare` one no run and an `early` one the time 0. It is of 9 where it gives no
    /// amount. Each send is quoted 9, or its second number, and billed 5. Each new entry has an id of its own: the nth
    /// `request` has the id n, which `reuse` and `erase` put again as a `request` and as another kind. `end` and `late` are
    /// end entries alone, `close` is a hold that leaves with one, `cite` a hold that leaves with a fault entry that names
    /// its request, and `stray` one that names the next.
    fn judge(story: &str, judges: bool) -> Charges {
        let (mut charges, mut row, mut at) = (judge_of(CAP, judges), row(), ZERO);
        let (mut requests, mut others) = (0, 100);
        for act in story.split_whitespace() {
            let (word, numbers) = act.split_at(act.find(char::is_numeric).unwrap_or(act.len()));
            let mut numbers = numbers.split('=').map(|n| n.parse().unwrap_or(0));
            let (n, charge) = (numbers.next().unwrap_or(0), numbers.next().unwrap_or(0));
            let (nth, whole) = (n as usize, cost(if charge == 0 { 9 } else { charge }));
            others += 1;
            if let "settle" | "close" | "cite" | "stray" = word {
                row.holds.retain(|held| held.correlation != id(n));
                row.settled = cost(row.settled.billionths() + charge);
            }
            let cites = |nth| TraceEntry {
                inputs: vec![Key::TraceEntry(entry_id(nth))],
                ..entry(others, 1, "fault", charge)
            };
            let put = match word {
                "at" => {
                    at = Timestamp::from_millis(ZERO.as_millis() + n);
                    continue;
                }
                "send" | "lose" => {
                    charges.sent(id(n), whole, cost(5), word == "lose");
                    continue;
                }
                "start" | "faulted" => {
                    charges.passed(word == "start", true);
                    continue;
                }
                "hold" | "bare" | "early" => {
                    let since = Timestamp::from_millis(at.as_millis() * u64::from(word != "early"));
                    let mut hold = Hold::new(id(n), whole, since);
                    hold.call = (word != "bare").then(|| (run(1), 0));
                    row.holds.push(hold);
                    None
                }
                "cap" => {
                    let id = row.scope;
                    let (budget, home) = (Budget::capped_at(cost(n)), row.compartment);
                    let scope = Scope::new(id, Authority::empty(), budget, home, ZERO);
                    charges.applied(&[Record::Scope(scope)], at);
                    continue;
                }
                "request" => {
                    requests += 1;
                    Some(entry(requests, 1, "request", 0))
                }
                "settle" => None,
                "run" => Some(entry(others, n, "checkpoint", 0)),
                "reuse" => Some(entry(nth, 1, "request", 0)),
                "erase" => Some(entry(nth, 1, "input", 0)),
                "end" => Some(entry(others, 1, "output", n)),
                "late" => Some(entry(others, 1, "late-output", n)),
                "close" => Some(entry(others, 1, "fault", charge)),
                "cite" => Some(cites(nth)),
                "stray" => Some(cites(nth + 1)),
                other => panic!("no act is named {other}"),
            };
            let spends = put.is_none() || matches!(word, "close" | "cite" | "stray");
            let spend = spends.then(|| Record::Spend(row.clone()));
            let puts: Vec<_> = put
                .map(Record::TraceEntry)
                .into_iter()
                .chain(spend)
                .collect();
            charges.applied(&puts, at);
        }
        charges
    }

    /// Each row holds a clause, a history, an end that the judge accepts behind it, the nearest one it refuses and what the
    /// accepted one counts. A row with no accepted end holds a history that is accepted as it stands.
    const TABLE: &str = "\
S1|run1|hold1|bare1|
S1|run1|hold1|early1|
S1|run1 run2||hold1|
S2|run1 hold1|settle1=0|settle1=1|
S2|run1 hold1 at60000 run2|settle1=0|settle1=9|hold.never_sent
S2|run1 hold1 hold2 request send2 close2=5 run2|settle1=0|settle1=5|hold.never_sent
S2|run1 hold1 request send1 settle1=5 hold1|settle1=0|settle1=5|
S3|run1 hold1 request|settle1=0|settle1=9|
S3|run1 hold1 request|end0|end9|
S3|run1 hold1 request faulted faulted|settle1=0|settle1=9|hold.left
S3|run1 hold1 request|at60000 run2 cite1=9|at59999 run2 cite1=9|hold.end_unknown hold.unsent_whole
S3|run1 hold1 request at60000 run2|settle1=9|settle1=0|hold.end_unknown hold.unsent_whole
S3|run1 hold1 request at59999 run2||close1=0|
S3|run1 hold1 request end0 run2|settle1=0|settle1=9|hold.settle_lost
S4|run1 hold1 request at59999 run2||end0|
S4|run1 hold1 request send1|close1=5|close1=9|
S4|run1 hold1 request send1|settle1=5|settle1=0|
S4|run1 hold1 request send1|end5|end1|
S4|run1 hold1 request send1|late5 run2 settle1=5|late1|hold.settle_lost
S4|run1 hold1 request send1 end5|settle1=5|settle1=9|
S4|run1 hold1 request send1 settle1=5||end5|
S4|run1 hold1=4 request send1=4||settle1=5|
S4|run1 hold1=4 request send1=4||end5|
S4|run1 hold1 request lose1|close1=9|close1=5|call.lost
S4|run1 hold1 request lose1|end9|end5|call.lost
S4|run1 hold1 request send1 end5 run2|settle1=5|settle1=9|hold.settle_lost
S4|run1 hold1 request lose1 end9 run2|settle1=9|settle1=5|call.lost hold.settle_lost
S4|run1 hold1 request lose1 end9 run2|settle1=9|cite1=9|call.lost hold.settle_lost
S4|run1 hold1 request send1 at59999 run2||close1=5|
S4|run1 hold1 request send1|at60000 run2 cite1=9|at59999 run2 cite1=9|hold.end_unknown
S4|run1 hold1 request send1 at60000 run2|settle1=9|settle1=5|hold.end_unknown
S4|run1 hold1 request send1 at60000 run2|cite1=9|close1=9|hold.end_unknown
S4|run1 hold1 request send1 hold2 request send2 at60000 run2|cite1=9|stray1=9|hold.end_unknown
S4|run1 hold1 request hold2 request send2 end5 run2|settle2=5|settle2=9|hold.settle_lost
S4|run1 hold1 request send1 hold2 request send2 at60000 run2 cite1=9|cite2=9|cite2=5|hold.end_unknown hold.end_unknown
S5|run1 hold1 hold2|hold3|hold3 hold4|
S5|run1|hold1 request send1|hold1=8 request send1|
S5|run1 hold1|request send1|send1|
S5|run1 hold1 request|send1|settle1=0 send1|
S5|run1 hold1 request|send1|erase1 send1|
S5|run1 hold1 request send1|close1=5|send1|
S5|run1 hold1 request end0|settle1=0|send1|
S5|run1 hold1 hold1 request||send1|
S5|run1 hold1 request send1 settle1=5 hold2|request send2|reuse1 send2|
S5|run1 hold1 request send1 settle1=5|cap27|cap4|
S5|run1 hold1|cap27|cap28|
S6|run1 hold1 request|at59999 run2 start|end0 at59999 run2 start|
S6|run1 hold1 request|at59999 run2 at90000 start|at60000 run2 start|
S6|run1 hold1 request at59999 run2 start at90000|faulted|start|
S6|run1 hold1|run10 start|run2 start|
S6|run1 hold1 run2|faulted|start|";

    #[test]
    fn each_way_in_which_a_hold_leaves_is_accepted_beside_its_nearest_wrong_one() {
        for line in TABLE.lines() {
            let [clause, history, right, wrong, counts] = line.split('|').collect::<Vec<_>>()[..]
            else {
                panic!("a row of five parts: {line}");
            };
            let judged = |end, judges| judge(&format!("{history} {end}"), judges);
            let accepted = judged(right, true);
            assert_eq!(accepted.broken, None, "{line}");
            assert_eq!(accepted.counts.join(" "), counts, "{line}");
            let (found, detail) = judged(wrong, true).broken.unwrap_or_default();
            assert_eq!(found, clause, "{line}: {detail}");
            // A clause that is evaluated on a wrong history gives a text, so no text says that none was.
            assert_eq!(judged(wrong, false).broken, None, "{line}");
            assert_eq!(judged(right, false).counts.join(" "), counts, "{line}");
        }
    }

    #[test]
    fn s1_refuses_each_row_that_neither_gains_one_hold_at_its_end_nor_loses_one_to_a_charge() {
        // A row is what it settled and its holds.
        let made = |text: &str| {
            let (settled, holds) = text.split_once(':').expect("a row");
            let number = |text: &str| text.parse().expect("a number");
            let holds = holds.split_terminator(',').map(number);
            let call = Some((run(1), 0));
            let holds = holds.map(|n| Hold {
                call,
                ..Hold::new(id(n), cost(1), ZERO)
            });
            Spend {
                settled: cost(number(settled)),
                holds: holds.collect(),
                ..row()
            }
        };
        let broken = |last: Option<&str>, next: Spend| {
            let mut charges = judge_of(CAP, true);
            charges.applied(&[Record::TraceEntry(entry(1, 1, "checkpoint", 0))], ZERO);
            charges
                .rows
                .extend(last.map(|last| (next.scope, made(last))));
            charges.applied(&[Record::Spend(next)], ZERO);
            charges.broken.map(|(clause, _)| clause)
        };
        let last = Some("5:2,3");
        for (last, next) in [
            (None, "0:1"),
            (last, "5:2,3,4"),
            (last, "5:3"),
            (last, "5:2"),
        ] {
            assert_eq!(broken(last, made(next)), None, "{last:?} to {next}");
        }
        let first = "0: 1:1 0:1,2".split(' ').map(|next| (None, made(next)));
        let next = "5:2,3 8:2,3 5: 5:3,2 5:2,3,4,1 5:4,2,3 4:3 6:2,3,4 5:3,4".split(' ');
        let mut others = [(); 3].map(|()| made("5:2,3,4"));
        others[0].created_at = Timestamp::from_millis(1);
        others[1].compartment = CompartmentId::of(ScopeId::mint(ZERO, 2).expect("an id"));
        others[2].schema_version = SchemaVersion::new(u64::MAX).expect("a version");
        let next = next.map(made).chain(others).map(|next| (last, next));
        for (last, next) in first.chain(next) {
            assert_eq!(
                broken(last, next.clone()),
                Some("S1"),
                "{last:?} to {next:?}"
            );
        }
    }

    #[test]
    fn the_judge_reads_the_rows_of_the_spend_the_scopes_and_the_trace_entries() {
        let scope = row().scope;
        let keys = [
            Key::Scope(scope),
            Key::Spend(scope),
            Key::TraceEntry(entry_id(1)),
        ];
        assert!(keys.iter().all(is_read), "{keys:?}");
        let task = TaskId::mint(ZERO, 1).expect("an id");
        let others = [Key::Task(task), Key::Wait(id(1))];
        assert!(!others.iter().any(is_read), "{others:?}");
    }
}
