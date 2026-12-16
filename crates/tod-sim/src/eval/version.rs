use super::case::{Pinned, Verdict};

/// The memory condition of a replay. `Frozen` and `Updating` hold the bytes of the directory's memory file, or
/// `None` where the directory holds none.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Condition {
    Reset,
    Frozen(Option<Vec<u8>>),
    Updating(Option<Vec<u8>>),
}

/// Version authors must supply a nonempty string for each `Design` field they set.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Design {
    pub prompt: Option<String>,
    pub rule: Option<String>,
    pub model: Option<String>,
}

impl Design {
    fn rule(rule: &str) -> Self {
        Self {
            rule: Some(rule.to_owned()),
            ..Self::default()
        }
    }
}

/// A `Version` implementation may retain state across attempts through `&self`.
pub trait Version {
    #[must_use]
    fn design(&self) -> Design;

    /// `attempt` returns `None` where the version states no verdict.
    #[must_use]
    fn attempt(&self, pinned: &Pinned, memory: &Condition) -> Option<Verdict>;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DoNothing;

impl Version for DoNothing {
    fn design(&self) -> Design {
        Design::rule("do-nothing")
    }

    fn attempt(&self, _: &Pinned, _: &Condition) -> Option<Verdict> {
        None
    }
}

/// The first input holds the finding, and each later input holds known findings, one a line. Each known line
/// preserves every byte between line feeds, and the final segment counts as a line. A finding of empty bytes
/// gives `quiet`; under `MatchKnown` a finding equal to a known line gives `repeat`; every other finding gives
/// `new`, under every memory condition.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scripted {
    MatchKnown,
    IgnoreKnown,
}

impl Version for Scripted {
    fn design(&self) -> Design {
        Design::rule(match self {
            Self::MatchKnown => "match-known",
            Self::IgnoreKnown => "ignore-known",
        })
    }

    fn attempt(&self, pinned: &Pinned, _: &Condition) -> Option<Verdict> {
        let (finding, known) = pinned.inputs().split_first()?;
        if finding.is_empty() {
            return Some(Verdict::Quiet);
        }
        let mut lines = known
            .iter()
            .flat_map(|input| input.split(|&byte| byte == b'\n'));
        let repeat = *self == Self::MatchKnown && lines.any(|line| line == finding.as_slice());
        Some(if repeat {
            Verdict::Repeat
        } else {
            Verdict::New
        })
    }
}

#[cfg(test)]
mod tests {
    use tod_core::records::ContentHash;

    use super::{Condition, DoNothing, Scripted, Version};
    use crate::eval::case::{Case, CaseId, Label, Split, Verdict, hex};
    use crate::eval::replay::{Outcome, replay};

    fn case(inputs: &[&[u8]]) -> Case {
        let address = |bytes: &[u8]| hex(ContentHash::of(bytes).as_bytes());
        let inputs = inputs
            .iter()
            .map(|bytes| (address(bytes), Some(bytes.to_vec())));
        let id = CaseId::new("case").expect("a valid id");
        let case = Case::new(
            id,
            Split::Dev,
            Label::Quiet,
            "atlas",
            inputs.collect(),
            None,
        );
        case.expect("a case")
    }

    fn conditions() -> [Condition; 5] {
        let memory = Some(b"build 41 of atlas failed".to_vec());
        [
            Condition::Reset,
            Condition::Frozen(None),
            Condition::Frozen(memory.clone()),
            Condition::Updating(None),
            Condition::Updating(memory),
        ]
    }

    #[test]
    fn the_scripted_rule_gives_one_word_for_each_row_under_every_condition() {
        let (f, g): (&[u8], &[u8]) = (b"build 41 of atlas failed", b"build 42 of atlas failed");
        let known = [g, b"\n", f].concat();
        let middle = [g, b"\n", f, b"\n", g].concat();
        let padded = [f, b"\r\n", g].concat();
        let rows: [(Scripted, &[&[u8]], Verdict); 8] = [
            (Scripted::MatchKnown, &[b""], Verdict::Quiet),
            (Scripted::IgnoreKnown, &[b""], Verdict::Quiet),
            (Scripted::MatchKnown, &[b"", b"\n"], Verdict::Quiet),
            (Scripted::MatchKnown, &[f], Verdict::New),
            (Scripted::MatchKnown, &[f, &known], Verdict::Repeat),
            (Scripted::MatchKnown, &[f, g, &middle], Verdict::Repeat),
            (Scripted::MatchKnown, &[f, &padded], Verdict::New),
            (Scripted::IgnoreKnown, &[f, f], Verdict::New),
        ];
        for (version, inputs, word) in rows {
            for memory in conditions() {
                let stated = replay(&case(inputs), &version, &memory);
                assert_eq!(
                    stated,
                    Outcome::Attempted(Some(word)),
                    "{version:?} over {inputs:?} under {memory:?}"
                );
            }
        }
    }

    #[test]
    fn each_first_version_states_its_rule_alone() {
        for (version, rule) in [
            (&DoNothing as &dyn Version, "do-nothing"),
            (&Scripted::MatchKnown, "match-known"),
            (&Scripted::IgnoreKnown, "ignore-known"),
        ] {
            let design = version.design();
            assert_eq!(design.rule.as_deref(), Some(rule));
            assert_eq!((design.prompt, design.model), (None, None), "{rule}");
        }
    }
}
