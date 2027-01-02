//! [`text`] renders a report in this order of line forms. Each line starts with a record name followed by
//! space-separated `key=value` fields:
//!
//! ```text
//! report valid=<yes|no> usable=<yes|no> change=<controlled|none|uncontrolled>
//! design cases=<64 hex> scorer=label-map/1 attempts=1 seed=<n> resamples=999
//! threshold split=<split> least=<bound>
//! version arm=<current|candidate> prompt=<text> rule=<text> model=<text>
//! change field=<name> from=<text> to=<text>
//! holdouts projects-held-out=<n> cases-in-held-out-projects=<n> cases-in-dev-projects=<n>
//! invalid kind=<kind> split=<split> count=<n>
//! paired split=<split> wins=<n> losses=<n> pairs=<n>
//! recovered case=<id> expected=<word> current=<word> candidate=<word>
//! regressed case=<id> expected=<word> current=<word> candidate=<word>
//! split name=<split> cases=<n> unreplayable=<n> reading=<word>
//! row split=<split> arm=<arm> passes=<k>/<n> interval=<lower>..<upper> threshold=<met|not-met>
//! ```
//!
//! `usable=` stands on the first line of a valid set alone. `reading=` stands on the `split` lines of a valid
//! set, and `threshold=` on the rows of `current` and `candidate` where the design holds a threshold for the
//! split and the split is unmarked. A `prompt`, `rule`, `model` or verdict that is absent keeps its key with an
//! empty value. Every `paired` line stands ahead of the first `split` line, and the `recovered` and `regressed`
//! lines of `dev` stand behind its own `paired` line. Each value passes through the escape of the rig's
//! `escape`, and each line ends in one line feed, the last too.
//! `docs/decisions/231-the-report-s-states-and-what-each-withholds.md` states what each report state withholds.

use std::fmt::Write;

use super::case::{Split, Verdict, hex};
use super::interval::MILLION;
use super::report::{Arm, Breached, Change, Design, Reading, Report, SPLITS, Tally, Validity};
use super::version;

fn escape(text: &str) -> String {
    let mut escaped = String::with_capacity(text.len());
    for byte in text.bytes() {
        if (0x21..=0x7e).contains(&byte) && byte != b'\\' {
            escaped.push(char::from(byte));
        } else {
            let _ = write!(escaped, "\\x{byte:02x}");
        }
    }
    escaped
}

fn bound(parts: u32) -> String {
    format!("{}.{:06}", parts / MILLION, parts % MILLION)
}

fn said(verdict: Option<Verdict>) -> &'static str {
    verdict.map_or("", Verdict::word)
}

const fn arm_word(arm: Arm) -> &'static str {
    match arm {
        Arm::Current => "current",
        Arm::Candidate => "candidate",
        Arm::DoNothing => "do-nothing",
        Arm::Reference => "reference",
        Arm::Replay => "replay",
    }
}

const fn reading_word(reading: Reading) -> &'static str {
    match reading {
        Reading::NoControlledComparison => "no-controlled-comparison",
        Reading::NotUsable => "not-usable",
        Reading::Differs => "differs",
        Reading::NotDifferent => "not-different",
    }
}

#[must_use]
pub fn text(report: &Report) -> String {
    let Report {
        validity,
        design,
        change,
        holdouts,
        dev,
        holdout,
        probe,
    } = report;
    let Design {
        cases,
        scorer,
        attempts,
        seed,
        resamples,
        thresholds,
        current,
        candidate,
    } = design;
    let mut lines = Vec::new();
    let valid = match validity {
        Validity::Valid { usable: true } => "valid=yes usable=yes",
        Validity::Valid { usable: false } => "valid=yes usable=no",
        Validity::Invalid(_) => "valid=no",
    };
    let changed = match change {
        Change::None => "none",
        Change::One(..) => "controlled",
        Change::Several => "uncontrolled",
    };
    lines.push(format!("report {valid} change={changed}"));
    let (cases, scorer) = (hex(cases.as_bytes()), escape(scorer));
    lines.push(format!(
        "design cases={cases} scorer={scorer} attempts={attempts} seed={seed} resamples={resamples}"
    ));
    for (split, least) in SPLITS.into_iter().zip(*thresholds) {
        if let Some(least) = least {
            let (split, least) = (split.word(), bound(least));
            lines.push(format!("threshold split={split} least={least}"));
        }
    }
    let value = |field: &Option<String>| escape(field.as_deref().unwrap_or_default());
    for (arm, version) in [(Arm::Current, current), (Arm::Candidate, candidate)] {
        let version::Design {
            prompt,
            rule,
            model,
        } = version;
        let (arm, prompt) = (arm_word(arm), value(prompt));
        let (rule, model) = (value(rule), value(model));
        lines.push(format!(
            "version arm={arm} prompt={prompt} rule={rule} model={model}"
        ));
    }
    if let Change::One(field, from, to) = change {
        let (field, from, to) = (escape(field), escape(from), escape(to));
        lines.push(format!("change field={field} from={from} to={to}"));
    }
    lines.push(format!(
        "holdouts projects-held-out={} cases-in-held-out-projects={} cases-in-dev-projects={}",
        holdouts.projects, holdouts.held_out, holdouts.in_dev
    ));
    if let Validity::Invalid(breaches) = validity {
        for breach in breaches {
            let kind = match breach.kind {
                Breached::DoNothingPassed => "do-nothing-passed",
                Breached::ReferenceFailed => "reference-failed",
            };
            let (split, count) = (breach.split.word(), breach.count);
            lines.push(format!("invalid kind={kind} split={split} count={count}"));
        }
    }
    let splits: [(Split, Option<&Tally>); 3] = [
        (Split::Dev, dev.as_ref().map(|dev| &dev.tally)),
        (Split::Holdout, holdout.as_ref()),
        (Split::Probe, probe.as_ref()),
    ];
    let lists = dev.as_ref().and_then(|dev| dev.lists.as_ref());
    for (split, tally) in splits {
        let Some(paired) = tally.and_then(|tally| tally.paired) else {
            continue;
        };
        let (name, wins, losses, pairs) = (split.word(), paired.wins, paired.losses, paired.pairs);
        lines.push(format!(
            "paired split={name} wins={wins} losses={losses} pairs={pairs}"
        ));
        let (Split::Dev, Some(lists)) = (split, lists) else {
            continue;
        };
        for (kind, list) in [
            ("recovered", &lists.recovered),
            ("regressed", &lists.regressed),
        ] {
            for listed in list {
                let (case, expected) = (listed.case.as_str(), listed.expected.word());
                let (was, now) = (said(listed.current), said(listed.candidate));
                lines.push(format!(
                    "{kind} case={case} expected={expected} current={was} candidate={now}"
                ));
            }
        }
    }
    for (split, tally) in splits {
        let Some(tally) = tally else {
            continue;
        };
        let (name, total, unreplayable) = (split.word(), tally.cases, tally.unreplayable);
        let word = tally.reading.map(reading_word);
        let reading = word.map_or_else(String::new, |word| format!(" reading={word}"));
        lines.push(format!(
            "split name={name} cases={total} unreplayable={unreplayable}{reading}"
        ));
        let runs = total - unreplayable;
        for row in &tally.rows {
            let (arm, passes) = (arm_word(row.arm), row.passes);
            let (lower, upper) = (bound(row.interval.lower()), bound(row.interval.upper()));
            let threshold = match row.threshold {
                Some(true) => " threshold=met",
                Some(false) => " threshold=not-met",
                None => "",
            };
            lines.push(format!(
                "row split={name} arm={arm} passes={passes}/{runs} interval={lower}..{upper}{threshold}"
            ));
        }
    }
    lines.into_iter().map(|line| line + "\n").collect()
}

#[cfg(test)]
mod tests {
    use tod_core::records::ContentHash;

    use super::{escape, text};
    use crate::eval::case::{Case, CaseId, CaseSet, Label, Split, Verdict, hex};
    use crate::eval::interval::RESAMPLES;
    use crate::eval::report::{ATTEMPTS, Design, SCORER, assemble};
    use crate::eval::version;

    fn fields(prompt: Option<&str>, rule: Option<&str>, model: Option<&str>) -> version::Design {
        version::Design {
            prompt: prompt.map(str::to_owned),
            rule: rule.map(str::to_owned),
            model: model.map(str::to_owned),
        }
    }

    fn summary(current: version::Design, candidate: version::Design) -> Vec<String> {
        let bytes = b"atlas finding 01".to_vec();
        let address = hex(ContentHash::of(&bytes).as_bytes());
        let id = CaseId::new("atlas-01").expect("a valid id");
        let inputs = vec![(address, Some(bytes))];
        let case = Case::new(id, Split::Dev, Label::Distinct, "atlas", inputs, None);
        let set = CaseSet::new(vec![case.expect("a case")]).expect("a set");
        let new = Some(Verdict::New);
        let design = Design {
            cases: set.digest(),
            scorer: SCORER,
            attempts: ATTEMPTS,
            seed: 0,
            resamples: RESAMPLES,
            thresholds: [None; 3],
            current,
            candidate,
        };
        let made = assemble(&set, design, &[Some([new, new, None, new, None])]);
        let kept = ["report ", "version ", "change "];
        let lines = text(&made).lines().map(str::to_owned).collect::<Vec<_>>();
        lines
            .into_iter()
            .filter(|line| kept.iter().any(|key| line.starts_with(key)))
            .collect()
    }

    #[test]
    fn the_change_is_derived_over_every_pattern_of_the_three_fields() {
        let (p, r, m) = (Some("prompt-1"), Some("rule-1"), Some("model-1"));
        let (p2, r2, m2) = (Some("prompt-2"), Some("rule-2"), Some("model-2"));
        let rows = [
            (fields(p, r, m), "none", None),
            (
                fields(p2, r, m),
                "controlled",
                Some("change field=prompt from=prompt-1 to=prompt-2"),
            ),
            (
                fields(p, r2, m),
                "controlled",
                Some("change field=rule from=rule-1 to=rule-2"),
            ),
            (
                fields(p, r, m2),
                "controlled",
                Some("change field=model from=model-1 to=model-2"),
            ),
            (
                fields(p, Some("Rule-1"), m),
                "controlled",
                Some("change field=rule from=rule-1 to=Rule-1"),
            ),
            (fields(p2, r2, m), "uncontrolled", None),
            (fields(p2, r, m2), "uncontrolled", None),
            (fields(p, r2, m2), "uncontrolled", None),
            (fields(p2, r2, m2), "uncontrolled", None),
        ];
        for (candidate, word, change) in rows {
            let lines = summary(fields(p, r, m), candidate);
            assert_eq!(
                lines[0],
                format!("report valid=yes usable=yes change={word}")
            );
            assert_eq!(lines.get(3).map(String::as_str), change, "{word}");
            assert_eq!(lines.len(), 3 + usize::from(change.is_some()));
        }
        let absent = summary(fields(None, r, None), fields(Some(""), r, Some("")));
        assert_eq!(absent[0], "report valid=yes usable=yes change=none");
        let spaced = summary(
            fields(None, Some("a b"), None),
            fields(None, Some("a-b"), None),
        );
        let expected = [
            "report valid=yes usable=yes change=controlled",
            r"version arm=current prompt= rule=a\x20b model=",
            "version arm=candidate prompt= rule=a-b model=",
            r"change field=rule from=a\x20b to=a-b",
        ];
        assert_eq!(spaced, expected);
        let versions = summary(
            fields(Some("p one"), r, Some("m 1")),
            fields(Some("p two"), r, Some("m\\2")),
        );
        let expected = [
            "report valid=yes usable=yes change=uncontrolled",
            r"version arm=current prompt=p\x20one rule=rule-1 model=m\x201",
            r"version arm=candidate prompt=p\x20two rule=rule-1 model=m\x5c2",
        ];
        assert_eq!(versions, expected);
    }

    #[test]
    fn escape_keeps_each_byte_from_0x21_to_0x7e_but_the_backslash() {
        let rows = [
            ("!~az09", "!~az09"),
            (" ", r"\x20"),
            ("\u{7f}", r"\x7f"),
            ("\n", r"\x0a"),
            ("\0", r"\x00"),
            ("\\", r"\x5c"),
            ("\u{e9}", r"\xc3\xa9"),
            ("a=b", "a=b"),
            ("", ""),
        ];
        for (raw, escaped) in rows {
            assert_eq!(escape(raw), escaped, "{raw:?}");
        }
        for byte in 0x21..=0x7e_u8 {
            let text = char::from(byte).to_string();
            let printed = if byte == b'\\' {
                r"\x5c".to_owned()
            } else {
                text.clone()
            };
            assert_eq!(escape(&text), printed, "byte {byte:#04x}");
        }
        for byte in (0x00..=0x20_u8).chain([0x7f]) {
            let text = char::from(byte).to_string();
            assert_eq!(escape(&text), format!("\\x{byte:02x}"), "byte {byte:#04x}");
        }
    }
}
