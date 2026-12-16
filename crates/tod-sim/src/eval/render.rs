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

use std::fmt::Write;

use super::case::{Split, Verdict, hex};
use super::interval::MILLION;
use super::report::{Arm, Breached, Change, Reading, Report, SPLITS, Tally, Validity};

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

fn value(field: Option<&String>) -> String {
    field.map_or_else(String::new, |field| escape(field))
}

fn bound(parts: u32) -> String {
    format!("{}.{:06}", parts / MILLION, parts % MILLION)
}

fn said(verdict: Option<Verdict>) -> &'static str {
    verdict.map_or("", Verdict::word)
}

const fn arm(arm: Arm) -> &'static str {
    match arm {
        Arm::Current => "current",
        Arm::Candidate => "candidate",
        Arm::DoNothing => "do-nothing",
        Arm::Reference => "reference",
        Arm::Replay => "replay",
    }
}

const fn reading(reading: Reading) -> &'static str {
    match reading {
        Reading::NoControlledComparison => "no-controlled-comparison",
        Reading::NotUsable => "not-usable",
        Reading::Differs => "differs",
        Reading::NotDifferent => "not-different",
    }
}

const fn yes(flag: bool) -> &'static str {
    if flag { "yes" } else { "no" }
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
    let mut lines = Vec::new();
    let valid = match validity {
        Validity::Valid { usable } => format!("valid=yes usable={}", yes(*usable)),
        Validity::Invalid(_) => "valid=no".to_owned(),
    };
    let changed = match change {
        Change::None => "none",
        Change::One(..) => "controlled",
        Change::Several => "uncontrolled",
    };
    lines.push(format!("report {valid} change={changed}"));
    let (cases, scorer) = (hex(design.cases.as_bytes()), escape(design.scorer));
    let (attempts, seed, resamples) = (design.attempts, design.seed, design.resamples);
    lines.push(format!(
        "design cases={cases} scorer={scorer} attempts={attempts} seed={seed} resamples={resamples}"
    ));
    for (split, least) in SPLITS.into_iter().zip(design.thresholds) {
        if let Some(least) = least {
            let (split, least) = (split.word(), bound(least));
            lines.push(format!("threshold split={split} least={least}"));
        }
    }
    for (arm, version) in [
        ("current", &design.current),
        ("candidate", &design.candidate),
    ] {
        let prompt = value(version.prompt.as_ref());
        let (rule, model) = (value(version.rule.as_ref()), value(version.model.as_ref()));
        lines.push(format!(
            "version arm={arm} prompt={prompt} rule={rule} model={model}"
        ));
    }
    if let Change::One(field, from, to) = change {
        let (from, to) = (escape(from), escape(to));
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
    for (split, tally) in splits {
        let Some(paired) = tally.and_then(|tally| tally.paired) else {
            continue;
        };
        let (name, wins, losses, pairs) = (split.word(), paired.wins, paired.losses, paired.pairs);
        lines.push(format!(
            "paired split={name} wins={wins} losses={losses} pairs={pairs}"
        ));
        let (Split::Dev, Some(dev)) = (split, dev) else {
            continue;
        };
        for (kind, list) in [("recovered", &dev.recovered), ("regressed", &dev.regressed)] {
            for listed in list {
                let (case, expected) = (listed.case.as_str(), listed.expected.word());
                let (current, candidate) = (said(listed.current), said(listed.candidate));
                lines.push(format!(
                    "{kind} case={case} expected={expected} current={current} candidate={candidate}"
                ));
            }
        }
    }
    for (split, tally) in splits {
        let Some(tally) = tally else {
            continue;
        };
        let (name, cases, unreplayable) = (split.word(), tally.cases, tally.unreplayable);
        let word = tally.reading.map(reading);
        let reading = word.map_or_else(String::new, |word| format!(" reading={word}"));
        lines.push(format!(
            "split name={name} cases={cases} unreplayable={unreplayable}{reading}"
        ));
        let runs = cases - unreplayable;
        for row in &tally.rows {
            let (arm, passes) = (arm(row.arm), row.passes);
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

    use super::{bound, escape, text};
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
        let one = |field: &str| format!("change field={field} from={field}-1 to={field}-2");
        let rows = [
            (fields(p, r, m), "none", None),
            (fields(p2, r, m), "controlled", Some(one("prompt"))),
            (fields(p, r2, m), "controlled", Some(one("rule"))),
            (fields(p, r, m2), "controlled", Some(one("model"))),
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
            assert_eq!(lines.get(3), change.as_ref(), "{word}");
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
    }

    #[test]
    fn escape_keeps_each_byte_from_0x21_to_0x7e_but_the_backslash() {
        let rows = [
            ("!~az09", "!~az09"),
            (" ", r"\x20"),
            ("\u{7f}", r"\x7f"),
            ("\n", r"\x0a"),
            ("\\", r"\x5c"),
            ("\u{e9}", r"\xc3\xa9"),
            ("a=b", "a=b"),
            ("", ""),
        ];
        for (raw, escaped) in rows {
            assert_eq!(escape(raw), escaped, "{raw:?}");
        }
    }

    #[test]
    fn a_bound_renders_six_decimal_places_of_its_parts() {
        let rows = [
            (0, "0.000000"),
            (250_000, "0.250000"),
            (838_869, "0.838869"),
            (1_000_000, "1.000000"),
        ];
        for (parts, rendered) in rows {
            assert_eq!(bound(parts), rendered);
        }
    }
}
