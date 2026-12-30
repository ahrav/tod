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

words!(Kind: Own, Planted);

words!(Severity: S1, S2, S3);

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Labelled {
    pub case: String,
    pub defect: Option<String>,
    pub first: bool,
    pub repeat_ok: bool,
    /// `deserialize_with` makes the `made` key required; `Option::deserialize` maps `null` to `None`.
    #[serde(deserialize_with = "Option::deserialize")]
    pub made: Option<Made>,
}

words!(Made: Repeat, Flake, Malformed);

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
    let number: Option<u64> = digits.parse().ok();
    number.is_some_and(|number| number.to_string() == digits)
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
        for (index, defect) in labels.defects.iter().enumerate() {
            let id = &defect.id;
            let named = numbered(id, 'd') && numbered(&defect.family, 'f');
            let sized = (1..=512).contains(&defect.fix.len());
            rule(named && sized, "form", id)?;
            let mut ahead = labels.defects[..index].iter();
            rule(ahead.all(|other| other.id != *id), "defect-twice", id)?;
            let own = labels.events.iter().filter(|label| label.names(defect));
            let marks: Vec<_> = own.map(|label| label.first).collect();
            let firsts = marks.iter().filter(|first| **first).count();
            rule(!marks.is_empty(), "no-event", id)?;
            rule(firsts > 0, "no-first", id)?;
            rule(firsts < 2, "two-firsts", id)?;
            rule(marks.starts_with(&[true]), "late-first", id)?;
        }
        for (index, (event, label)) in events.iter().zip(&labels.events).enumerate() {
            let (case, bare) = (&label.case, label.defect.is_none());
            let made = |word| label.made == Some(word);
            let no_failure = made(Made::Flake) || made(Made::Malformed);
            rule(bare == no_failure, "null-defect", case)?;
            let marked = event.malformed.is_some();
            rule(made(Made::Malformed) == marked, "made-malformed", case)?;
            let known = bare || labels.family(label).is_some();
            rule(known, "unknown-defect", case)?;
            let later = !bare && !label.first;
            rule(later || !label.repeat_ok, "repeat-ok", case)?;
            let earlier = events.iter().zip(&labels.events).take(index);
            let alike = earlier.filter(|(other, _)| other.body == event.body);
            let one_defect = alike.clone().all(|(_, other)| other.defect == label.defect);
            rule(one_defect, "two-defects", case)?;
            let founded = !made(Made::Repeat) || alike.clone().next().is_some();
            rule(founded, "made-repeat", case)?;
        }
        Ok(labels)
    }

    pub fn family(&self, label: &Labelled) -> Option<&str> {
        let defect = self.defects.iter().find(|defect| label.names(defect))?;
        Some(&defect.family)
    }
}
