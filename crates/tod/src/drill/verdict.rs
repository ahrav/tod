use tod_core::predicates::{Snapshot, Tally, check_state, check_step, i1_a, i5_e};
use tod_core::records::SourceId;
use tod_core::verbs::IntakeHealth;

use super::Drill;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    Pass,
    Fail,
    Invalid,
}

impl Verdict {
    pub const fn word(self) -> &'static str {
        match self {
            Self::Pass => "pass",
            Self::Fail => "fail",
            Self::Invalid => "invalid",
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Facts {
    pub violated: bool,
    pub unbuilt: bool,
    pub unseen: bool,
    pub unpremised: bool,
    pub missed: bool,
}

pub const fn verdict(facts: Facts) -> Verdict {
    if facts.violated {
        Verdict::Fail
    } else if facts.unbuilt || facts.unseen {
        Verdict::Invalid
    } else if facts.unpremised || facts.missed {
        Verdict::Fail
    } else {
        Verdict::Pass
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Judged {
    facts: Facts,
    violations: Vec<&'static str>,
}

impl Judged {
    pub fn unbuilt() -> Self {
        let facts = Facts {
            unbuilt: true,
            ..Facts::default()
        };
        Self {
            facts,
            violations: Vec::new(),
        }
    }

    pub const fn verdict(&self) -> Verdict {
        verdict(self.facts)
    }

    pub const fn facts(&self) -> Facts {
        self.facts
    }

    pub fn violations(&self) -> &[&'static str] {
        &self.violations
    }
}

pub(super) fn line(drill: Drill, seed: u64, judged: &Judged) -> String {
    let list = |words: &[&str]| {
        let quoted: Vec<String> = words.iter().map(|word| format!(r#""{word}""#)).collect();
        format!("[{}]", quoted.join(","))
    };
    format!(
        r#"{{"v":1,"drill":"{}","result":"{}","seed":{seed},"invariants":{},"faults":{},"violations":{}}}"#,
        drill.name(),
        judged.verdict().word(),
        list(drill.invariants()),
        list(drill.faults()),
        list(&judged.violations),
    )
}

#[derive(Debug, Default)]
pub struct Judge {
    last: Option<Snapshot>,
    tally: Tally,
    asked: Option<(SourceId, IntakeHealth)>,
    /// `true` while the latest snapshot that `World::observe` tried for this judge failed.
    pub(super) unread: bool,
}

fn join(tally: &mut Tally, more: Tally) {
    *tally = std::mem::take(tally).join(more);
}

impl Judge {
    pub(super) fn source_overrun(&mut self, evidence: &Snapshot) {
        let mut checked = i1_a(evidence);
        checked
            .violations
            .retain(|v| !self.tally.violations.contains(v));
        join(&mut self.tally, checked);
    }

    pub fn step(&mut self, after: Snapshot) {
        join(&mut self.tally, check_state(&after));
        if let Some(before) = &self.last {
            join(&mut self.tally, check_step(before, &after));
        }
        if let Some((source, answer)) = self.asked.take() {
            join(&mut self.tally, i5_e(&after, &source, &answer));
        }
        self.last = Some(after);
    }

    /// At the next snapshot, `step` consumes the latest `(source, answer)` pair and passes it to `i5_e` for a
    /// single check against that snapshot.
    pub fn health(&mut self, source: &SourceId, answer: &IntakeHealth) {
        self.asked = Some((source.clone(), answer.clone()));
    }

    pub fn end(&mut self, drill: Drill) {
        if let Some(last) = &self.last {
            join(&mut self.tally, drill.end()(last));
        }
    }

    pub const fn last(&self) -> Option<&Snapshot> {
        self.last.as_ref()
    }

    pub const fn tally(&self) -> &Tally {
        &self.tally
    }

    pub fn judged(&self, drill: Drill, facts: Facts) -> Judged {
        let named = drill.named_predicates();
        let facts = Facts {
            violated: !self.tally.is_clean(),
            unpremised: named.iter().any(|name| self.tally.premise_count(name) == 0),
            ..facts
        };
        let violations = self.tally.violations.iter();
        let violations = violations.map(|violation| violation.clause).collect();
        Judged { facts, violations }
    }
}
