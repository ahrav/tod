//! `labels.json` stores a part's event labels, defect definitions, and agreement.

use serde::Deserialize;

use super::set::{Event, LABELS, Refusal, rule, shape};

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Labels {
    v: u64,
    pub defects: Vec<Defect>,
    pub events: Vec<Labelled>,
    pub agreement: Agreement,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Defect {
    pub id: String,
    pub family: String,
    pub kind: Kind,
    pub severity: Severity,
    pub fix: String,
}

words!(Kind { Own, Planted });

words!(Severity { S1, S2, S3 });

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Labelled {
    pub case: String,
    /// `deserialize_with` makes the `defect` key required; `Option::deserialize` maps `null` to `None`.
    #[serde(deserialize_with = "Option::deserialize")]
    pub defect: Option<String>,
    pub first: bool,
    pub repeat_ok: bool,
    #[serde(deserialize_with = "Option::deserialize")]
    pub made: Option<Made>,
}

words!(Made {
    Repeat,
    Flake,
    Malformed
});

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Agreement {
    pub defect: Counts,
    pub family: Counts,
    pub first: Counts,
    pub repeat_ok: Counts,
    pub severity: Counts,
    pub left: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Counts {
    pub agreed: u64,
    pub third: u64,
    pub again: u64,
}

fn numbered(id: &str, letter: char) -> bool {
    let digits = id.strip_prefix(letter).unwrap_or_default();
    !digits.is_empty() && digits.bytes().all(|byte| byte.is_ascii_digit())
}

impl Labelled {
    pub(super) fn names(&self, defect: &Defect) -> bool {
        self.defect.as_ref() == Some(&defect.id)
    }
}

impl Labels {
    pub(super) fn read(text: &[u8], events: &[Event]) -> Result<Self, Refusal> {
        let labels: Self = shape("labels", text)?;
        rule(labels.v == 1, "version", LABELS)?;
        let cases = events.iter().map(|event| &event.case);
        let listed = labels.events.iter().map(|label| &label.case);
        rule(listed.eq(cases), "events", LABELS)?;
        for (place, defect) in labels.defects.iter().enumerate() {
            let (id, fix) = (&defect.id, 1..=512);
            let formed = numbered(id, 'd') && numbered(&defect.family, 'f');
            let mut others = labels.defects[..place].iter();
            let events = labels.events.iter().filter(|label| label.names(defect));
            let firsts: Vec<_> = events.map(|label| label.first).collect();
            let count = firsts.iter().filter(|first| **first).count();
            rule(formed && fix.contains(&defect.fix.len()), "form", id)?;
            rule(others.all(|other| other.id != *id), "defect-twice", id)?;
            rule(!firsts.is_empty(), "no-event", id)?;
            rule(count > 0, "no-first", id)?;
            rule(count < 2, "two-firsts", id)?;
            rule(firsts[0], "late-first", id)?;
        }
        for (place, (label, event)) in labels.events.iter().zip(events).enumerate() {
            let (case, bare) = (&label.case, label.defect.is_none());
            let made = [Made::Repeat, Made::Flake, Made::Malformed];
            let [repeat, flake, malformed] = made.map(|made| label.made == Some(made));
            let marked = event.malformed.is_some();
            let known = bare || labels.family(label).is_some();
            let second = !bare && !label.first;
            let earlier = labels.events.iter().zip(events).take(place);
            let mut alike = earlier.filter(|(_, other)| other.body == event.body);
            let one_defect = alike.clone().all(|(other, _)| other.defect == label.defect);
            rule(bare == (flake || malformed), "null-defect", case)?;
            rule(malformed == marked, "made-malformed", case)?;
            rule(known, "unknown-defect", case)?;
            rule(second || !label.repeat_ok, "repeat-ok", case)?;
            rule(one_defect, "two-defects", case)?;
            rule(!repeat || alike.next().is_some(), "made-repeat", case)?;
        }
        Ok(labels)
    }

    pub fn family(&self, label: &Labelled) -> Option<&str> {
        let defect = self.defects.iter().find(|defect| label.names(defect))?;
        Some(&defect.family)
    }
}
