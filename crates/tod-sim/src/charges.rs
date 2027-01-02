//! `Charges` judges what each provider call cost, by clauses `S1` to `S6` of
//! `docs/decisions/773-the-rig-s-worker-makes-provider-calls-and-a-judge-of-its-own.md`.

use std::collections::BTreeMap;

use tod_core::ports::record_store::Record;
use tod_core::records::{CorrelationId, Cost, Hold, RunId, ScopeId, Spend, TaskId, Timestamp};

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

/// What the trace holds of an open hold's call. `left` turns true once the hold's own run went on without it.
#[derive(Debug, Clone, Copy, Default)]
struct Note {
    requested: bool,
    end: Option<Cost>,
    left: bool,
}

#[derive(Debug, Default)]
pub struct Charges {
    rows: BTreeMap<ScopeId, Spend>,
    notes: BTreeMap<CorrelationId, Note>,
    /// Each sent call's bill, and whether its answer was lost.
    sent: BTreeMap<CorrelationId, (Cost, bool)>,
    /// Each run's task, and the store's time at the commit of its checkpoint entry.
    runs: BTreeMap<RunId, (TaskId, Timestamp)>,
    newest: Option<RunId>,
    pub counts: Vec<&'static str>,
    pub broken: Option<(&'static str, String)>,
}

fn caller(hold: &Hold) -> Option<RunId> {
    hold.call.map(|(run, _)| run)
}

const fn is_old(hold: &Hold, at: Timestamp) -> bool {
    at.as_millis().saturating_sub(hold.reserved_at.as_millis()) >= CALL_BOUND_MS
}

impl Charges {
    fn fail(&mut self, clause: &'static str, detail: String) {
        self.broken.get_or_insert((clause, detail));
    }

    fn note(&self, hold: &Hold) -> Note {
        let note = self.notes.get(&hold.correlation).copied();
        note.unwrap_or_default()
    }

    fn holds(&self) -> impl Iterator<Item = &Hold> {
        self.rows.values().flat_map(|row| &row.holds)
    }

    /// `requested` limits the search to the holds that a `request` entry is bound to.
    fn newest_hold(&self, run: RunId, requested: bool) -> Option<CorrelationId> {
        let own = self.holds().filter(|hold| caller(hold) == Some(run));
        let own = own.filter(|hold| !requested || self.note(hold).requested);
        own.map(|hold| hold.correlation).last()
    }

    pub fn sent(&mut self, correlation: CorrelationId, billed: Cost, lost: bool) {
        let open = self.holds().filter(|hold| hold.correlation == correlation);
        let open: Vec<_> = open.map(|hold| self.note(hold)).collect();
        if !matches!(open[..], [note] if note.requested) {
            self.fail("S5", format!("{correlation:?} was sent beside {open:?}"));
        }
        self.counts.extend(lost.then_some(witness::LOST));
        self.sent.insert(correlation, (billed, lost));
    }

    /// `puts` holds what one applied commit put at `at`.
    pub fn applied(
        &mut self,
        puts: &[Record],
        cap: impl Fn(ScopeId) -> Option<Cost>,
        at: Timestamp,
    ) {
        for put in puts {
            if let Record::TraceEntry(entry) = put
                && ENDS.contains(&entry.kind.as_str())
                && entry.inputs.is_empty()
                && let Some(hold) = self.newest_hold(entry.run, true)
            {
                self.notes.entry(hold).or_default().end = Some(entry.cost);
            }
        }
        for put in puts {
            if let Record::Spend(row) = put {
                self.moved(row, cap(row.scope), at);
            }
        }
        for put in puts {
            let Record::TraceEntry(entry) = put else {
                continue;
            };
            match (entry.kind.as_str(), self.newest_hold(entry.run, false)) {
                ("checkpoint", _) => {
                    self.runs.insert(entry.run, (entry.task, at));
                    self.newest = Some(entry.run);
                }
                ("request", Some(hold)) => self.notes.entry(hold).or_default().requested = true,
                _ => {}
            }
        }
    }

    fn moved(&mut self, row: &Spend, cap: Option<Cost>, at: Timestamp) {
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
        if next != *row || next == last {
            self.fail("S1", format!("the row {last:?} became {row:?}"));
        } else if let Some(hold) = gone {
            let charge = row.settled.billionths() - last.settled.billionths();
            self.left(&hold, Cost::from_billionths(charge), at);
        }
        let amounts = row.holds.iter().map(|hold| hold.amount);
        let amounts = amounts.chain([row.settled]).map(Cost::billionths);
        let total: u128 = amounts.map(u128::from).sum();
        if cap.is_none_or(|cap| total > u128::from(cap.billionths())) {
            self.fail("S5", format!("the row {row:?} is above its cap {cap:?}"));
        }
    }

    fn left(&mut self, hold: &Hold, charge: Cost, at: Timestamp) {
        let note = self.notes.remove(&hold.correlation).unwrap_or_default();
        let sent = self.sent.get(&hold.correlation).copied();
        let own = caller(hold).is_some_and(|run| Some(run) == self.newest);
        let (clause, cost) = match sent {
            None if note.requested => ("S3", NOTHING),
            None => ("S2", NOTHING),
            Some((_, true)) => ("S4", hold.amount),
            Some((billed, false)) => ("S4", billed),
        };
        let agreed = note.end.is_none_or(|end| end == cost && end <= hold.amount);
        let owed = if own || clause == "S2" || note.end.is_some() {
            agreed.then_some(cost)
        } else {
            is_old(hold, at).then_some(hold.amount)
        };
        if owed != Some(charge) {
            let at = at.as_millis();
            let detail = format!(
                "{hold:?} left at {at} ms for {charge:?}, where {owed:?} was owed; settled by its own run: {own}; bill and loss of its send: {sent:?}; {note:?}"
            );
            self.fail(clause, detail);
        }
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
        let Some(newest) = self.newest else { return };
        let (task, stored) = self.runs[&newest];
        for hold in self.holds().cloned().collect::<Vec<_>>() {
            let (note, run) = (self.note(&hold), caller(&hold));
            let of = run.and_then(|run| self.runs.get(&run)).map(|(of, _)| *of);
            let may_stand = note.requested && note.end.is_none() && !is_old(&hold, stored);
            if run == Some(newest) {
                if holds_run && !note.left {
                    self.notes.entry(hold.correlation).or_default().left = true;
                    self.counts.push(witness::LEFT);
                }
            } else if started && of == Some(task) && !may_stand {
                let detail = format!("{hold:?} stands behind the start of {newest:?}; {note:?}");
                self.fail("S6", detail);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use tod_core::records::{
        CompartmentId, ContentHash, Key, PayloadRef, TraceEntry, TraceId, TraceKind,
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

    fn row() -> Spend {
        let scope = ScopeId::mint(ZERO, 1).expect("an id");
        Spend::new(scope, CompartmentId::of(scope), ZERO)
    }

    /// Runs 1 to 9 belong to one task and the runs from 10 on to another.
    fn entry(run: u64, kind: &str, charge: u64) -> TraceEntry {
        let id = TraceId::mint(ZERO, run.into()).expect("an id");
        let task = TaskId::mint(ZERO, u128::from(run / 10)).expect("an id");
        let run = RunId::mint(ZERO, run.into()).expect("an id");
        let payload = PayloadRef::Stored(ContentHash::of(b""));
        let kind = TraceKind::new(kind).expect("a label");
        let (of, cost) = (row(), cost(charge));
        let (scope, home) = (of.scope, of.compartment);
        TraceEntry::new(id, task, run, kind, payload, cost, scope, home, ZERO)
    }

    /// Each word of `story` is one act with its numbers, as `settle1=5`: hold 1 leaves for 5. A hold is of run 1, and of
    /// 9 where it names no amount. A bill is 5 and the cap 27. `end` is an end entry alone, `close` a hold that leaves
    /// with one, and `cite` a hold that leaves with a start's fault entry.
    fn judge(story: &str) -> Charges {
        let (mut charges, mut row, mut at) = (Charges::default(), row(), ZERO);
        for act in story.split_whitespace() {
            let (word, numbers) = act.split_at(act.find(char::is_numeric).unwrap_or(act.len()));
            let mut numbers = numbers.split('=').map(|n| n.parse().unwrap_or(0));
            let (n, charge) = (numbers.next().unwrap_or(0), numbers.next().unwrap_or(0));
            let mut puts = Vec::new();
            if let "settle" | "close" | "cite" = word {
                row.holds.retain(|held| held.correlation != id(n));
                row.settled = cost(row.settled.billionths() + charge);
            }
            match word {
                "at" => at = Timestamp::from_millis(ZERO.as_millis() + n),
                "run" => puts.push(entry(n, "checkpoint", 0)),
                "hold" => {
                    let amount = cost(if charge == 0 { 9 } else { charge });
                    let call = Some((entry(1, "request", 0).run, 0));
                    row.holds.push(Hold {
                        call,
                        ..Hold::new(id(n), amount, at)
                    });
                }
                "request" => puts.push(entry(1, "request", 0)),
                "send" | "lose" => charges.sent(id(n), cost(5), word == "lose"),
                "end" => puts.push(entry(1, "output", n)),
                "close" => puts.push(entry(1, "fault", charge)),
                "cite" => puts.push(TraceEntry {
                    inputs: vec![Key::TraceEntry(entry(1, "request", 0).id)],
                    ..entry(1, "fault", charge)
                }),
                "start" | "faulted" => charges.passed(word == "start", true),
                "settle" => {}
                other => panic!("no act is named {other}"),
            }
            let mut puts: Vec<_> = puts.into_iter().map(Record::TraceEntry).collect();
            if let "hold" | "settle" | "close" | "cite" = word {
                puts.push(Record::Spend(row.clone()));
            }
            charges.applied(&puts, |_| Some(cost(CAP)), at);
        }
        charges
    }

    /// Each row holds a clause, a history, an end that the judge accepts behind it, the nearest one it refuses and what the
    /// accepted one counts.
    const TABLE: &str = "\
S2|run1 hold1|settle1=0|settle1=1|
S2|run1 hold1 at60000 run2|settle1=0|settle1=9|hold.never_sent
S2|run1 hold1 hold2 request send2 close2=5 run2|settle1=0|settle1=5|hold.never_sent
S3|run1 hold1 request|settle1=0|settle1=9|
S3|run1 hold1 request faulted faulted|settle1=0|settle1=9|hold.left
S3|run1 hold1 request|at60000 run2 cite1=9|at59999 run2 cite1=9|hold.end_unknown hold.unsent_whole
S3|run1 hold1 request at60000 run2|settle1=9|settle1=0|hold.end_unknown hold.unsent_whole
S3|run1 hold1 request end0 run2|settle1=0|settle1=9|hold.settle_lost
S4|run1 hold1 request send1|close1=5|close1=9|
S4|run1 hold1 request send1|settle1=5|settle1=0|
S4|run1 hold1 request send1 end5|settle1=5|settle1=9|
S4|run1 hold1 request send1|end5 settle1=5|end1 settle1=5|
S4|run1 hold1 request lose1|close1=9|close1=5|call.lost
S4|run1 hold1 request send1 end5 run2|settle1=5|settle1=9|hold.settle_lost
S4|run1 hold1 request send1 end1 at60000 run2||settle1=1|
S4|run1 hold1=4 request send1 end5 run2||settle1=5|
S4|run1 hold1 request lose1 end9 run2|settle1=9|settle1=5|call.lost hold.settle_lost
S4|run1 hold1 request send1|at60000 run2 cite1=9|at59999 run2 cite1=9|hold.end_unknown
S4|run1 hold1 request send1 at60000 run2|settle1=9|settle1=5|hold.end_unknown
S4|run1 hold1 request hold2 request send2 end5 run2|settle2=5|settle2=9|hold.settle_lost
S4|run1 hold1 request send1 hold2 request send2 at60000 run2 cite1=9|cite2=9|cite2=5|hold.end_unknown hold.end_unknown
S5|run1 hold1 hold2|hold3|hold3 hold4|
S5|run1 hold1|request send1|send1|
S5|run1 hold1 request|send1|settle1=0 send1|
S6|run1 hold1 request at59999 run2|start|end0 start|
S6|run1 hold1 request|at59999 run2 at90000 start|at60000 run2 start|
S6|run1 hold1|run10 start|run2 start|
S6|run1 hold1 run2|faulted|start|";

    #[test]
    fn each_way_in_which_a_hold_leaves_is_accepted_beside_its_nearest_wrong_one() {
        for line in TABLE.lines() {
            let [clause, history, right, wrong, counts] = line.split('|').collect::<Vec<_>>()[..]
            else {
                panic!("a row of five parts: {line}");
            };
            let judged = |end| judge(&format!("{history} {end}"));
            let accepted = judged(right);
            assert_eq!(accepted.broken, None, "{line}");
            assert_eq!(accepted.counts.join(" "), counts, "{line}");
            let (found, detail) = judged(wrong).broken.unwrap_or_default();
            assert_eq!(found, clause, "{line}: {detail}");
        }
    }

    #[test]
    fn s1_refuses_each_row_that_neither_gains_one_hold_at_its_end_nor_loses_one_to_a_charge() {
        // A row is what it settled and its holds.
        let made = |text: &str| {
            let (settled, holds) = text.split_once(':').expect("a row");
            let number = |text: &str| text.parse().expect("a number");
            let holds = holds.split_terminator(',').map(number);
            let holds = holds.map(|n| Hold::new(id(n), cost(1), ZERO)).collect();
            Spend {
                settled: cost(number(settled)),
                holds,
                ..row()
            }
        };
        let broken = |last: Option<&str>, next: Spend| {
            let mut charges = Charges::default();
            charges
                .rows
                .extend(last.map(|last| (next.scope, made(last))));
            charges.applied(&[Record::Spend(next)], |_| Some(cost(CAP)), ZERO);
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
        let mut other = made("5:2,3,4");
        other.created_at = Timestamp::from_millis(1);
        let next = next.map(made).chain([other]).map(|next| (last, next));
        for (last, next) in first.chain(next) {
            assert_eq!(
                broken(last, next.clone()),
                Some("S1"),
                "{last:?} to {next:?}"
            );
        }
    }
}
