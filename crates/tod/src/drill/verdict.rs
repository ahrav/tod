use tod_core::predicates::{Snapshot, Tally, check_state, check_step, i5_e};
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

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Judged {
    pub facts: Facts,
    pub violations: Vec<&'static str>,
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
}

pub fn line(drill: Drill, seed: u64, judged: &Judged) -> String {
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
}

impl Judge {
    fn join(&mut self, tally: Tally) {
        self.tally = std::mem::take(&mut self.tally).join(tally);
    }

    pub fn step(&mut self, after: Snapshot) {
        let step = self.last.as_ref().map(|before| check_step(before, &after));
        self.join(check_state(&after));
        step.into_iter().for_each(|step| self.join(step));
        self.last = Some(after);
    }

    pub fn health(&mut self, source: &SourceId, answer: &IntakeHealth) {
        let reading = self.last.as_ref().map(|last| i5_e(last, source, answer));
        reading.into_iter().for_each(|reading| self.join(reading));
    }

    pub fn end(&mut self, end: fn(&Snapshot) -> Tally) {
        let ended = self.last.as_ref().map(end);
        ended.into_iter().for_each(|ended| self.join(ended));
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
