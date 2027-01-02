//! Tod's binary and library. `cli` parses the commands `tod status`, `pause`, `resume` and `cancel`, `operator`
//! runs one over the ports it is given, and `render` turns the values into lines; these build without the store
//! features. `stores` opens the SQLite record store and the local blob store of one root, and `footprint`
//! measures the fixed event mix of `mix`; both need the two store features.
//!
//! `connections` builds when both store features are disabled.

pub mod burst;
#[cfg(all(
    feature = "intake-spool",
    feature = "destination-file",
    feature = "host-os",
    feature = "listener-https"
))]
pub mod carry;
pub mod cli;
pub mod connections;
pub mod descriptors;
pub mod drill;
#[cfg(all(feature = "store-sqlite", feature = "blob-fs"))]
pub mod footprint;
#[cfg(all(
    feature = "intake-spool",
    feature = "destination-file",
    feature = "host-os",
    feature = "listener-https"
))]
pub mod forward;
pub mod link;
pub mod load;
pub mod mix;
pub mod operator;
pub mod peer;
pub mod recovery;
mod render;
#[cfg(all(feature = "intake-spool", feature = "destination-file"))]
pub mod serve;
pub mod session;
#[cfg(all(feature = "store-sqlite", feature = "blob-fs"))]
pub mod stores;
pub mod triage;

#[cfg(all(feature = "test-no-unit", not(debug_assertions)))]
compile_error!("the feature test-no-unit builds with debug assertions alone");

use tod_core::records::Cost;

/// The bench target `cost_per_accepted_report` and its measure share this name.
const COST_MEASURE: &str = "cost_per_accepted_report";

/// `MEASURED` lists footprint measures whose bench targets print measurements through `measured_line`;
/// `burst::MEASURES` lists burst measures.
pub const MEASURED: [&str; 2] = ["bytes_per_event", "hot_bytes"];

fn decimal(value: u64, places: usize) -> String {
    let digits = format!("{value:0width$}", width = places + 1);
    let (whole, fraction) = digits.split_at(digits.len() - places);
    let fraction = fraction.trim_end_matches('0');
    let point = if fraction.is_empty() { "" } else { "." };
    format!("{whole}{point}{fraction}")
}

/// Returns `tod-measure {"measure": "cost_per_accepted_report", "value": <value>}`, where the value is `settled`
/// over `reports` in dollars, rounded up to a whole billionth. `cost_line` returns `None` when `settled` or
/// `reports` is 0.
#[must_use]
pub fn cost_line(settled: Cost, reports: u64) -> Option<String> {
    let settled = settled.billionths();
    if settled == 0 || reports == 0 {
        return None;
    }
    let value = decimal(settled.div_ceil(reports), 9);
    Some(format!(
        r#"tod-measure {{"measure": "{COST_MEASURE}", "value": {value}}}"#
    ))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Footprint {
    pub events: u64,
    pub writes: u64,
    pub distinct_bytes: u64,
    pub bytes: u64,
}

/// Returns the `tod-measure` line of `measure`, one of `MEASURED`. `measured_line` accepts a footprint when
/// `events == mix::EVENTS`, `writes == u64::from(mix::DISTINCT)`, and
/// `bytes >= distinct_bytes >= mix::DISTINCT_BYTES`. Otherwise it returns `None`.
#[must_use]
pub fn measured_line(measure: &str, footprint: &Footprint) -> Option<String> {
    const _: () = assert!(
        mix::EVENTS == 100_000,
        "the fraction has five decimal places"
    );
    let whole = footprint.events == mix::EVENTS
        && footprint.writes == u64::from(mix::DISTINCT)
        && footprint.distinct_bytes >= mix::DISTINCT_BYTES
        && footprint.bytes >= footprint.distinct_bytes;
    let value = match measure {
        "hot_bytes" => footprint.bytes.to_string(),
        "bytes_per_event" => decimal(footprint.bytes, 5),
        _ => return None,
    };
    whole.then(|| format!(r#"tod-measure {{"measure": "{measure}", "value": {value}}}"#))
}

/// Returns `tod-measure {"measure": "recovery_throughput", "value": <value>}` for a drain whose `claims`,
/// `contexts`, `steps` and `items` each equal `recovery::ITEMS`, whose `polls` lie from
/// `ITEMS.div_ceil(PAGE)` to `claims`, both included, and whose value, `items` over `elapsed` in seconds, is
/// finite and greater than zero. Otherwise it returns `None`. `drained_line` bases its decision solely on the
/// supplied `recovery::Drained`.
#[must_use]
pub fn drained_line(drained: &recovery::Drained) -> Option<String> {
    let counts = [
        drained.claims,
        drained.contexts,
        drained.steps,
        drained.items,
    ];
    let polls = recovery::ITEMS.div_ceil(recovery::PAGE as u64)..=drained.claims;
    let whole = counts == [recovery::ITEMS; 4] && polls.contains(&drained.polls);
    let value = drained.items as f64 / drained.elapsed.as_secs_f64();
    let measure = recovery::MEASURE;
    (whole && value.is_finite() && value > 0.0)
        .then(|| format!(r#"tod-measure {{"measure": "{measure}", "value": {value}}}"#))
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;
    use std::time::Duration;

    use super::recovery::{self, Drained};
    use super::{COST_MEASURE, Cost, MEASURED, burst, cost_line, drained_line};

    #[test]
    fn budget_lines_match_decision_12() {
        let drained = Drained {
            polls: 6,
            claims: 384,
            contexts: 384,
            steps: 384,
            items: 384,
            elapsed: Duration::from_millis(2_500),
        };
        assert_eq!(
            drained_line(&drained).as_deref(),
            Some(r#"tod-measure {"measure": "recovery_throughput", "value": 153.6}"#)
        );
        let short = |change: fn(&mut Drained)| {
            let mut drained = drained;
            change(&mut drained);
            drained_line(&drained)
        };
        assert_eq!(short(|d| d.items = 383), None, "an item short");
        assert_eq!(short(|d| d.claims = 385), None, "a claim beyond the items");
        assert_eq!(short(|d| d.contexts = 383), None, "a context short");
        assert_eq!(short(|d| d.steps = 383), None, "a step short");
        assert_eq!(short(|d| d.polls = 0), None, "no poll");
        assert_eq!(short(|d| d.polls = 5), None, "a page longer than PAGE");
        assert_eq!(short(|d| d.polls = 385), None, "more polls than claims");
        assert_eq!(
            short(|d| d.elapsed = Duration::ZERO),
            None,
            "an infinite value"
        );
        let mut max = drained;
        max.polls = 384;
        assert!(drained_line(&max).is_some(), "one poll for each claim");
        let mut slower = drained;
        slower.elapsed = Duration::from_secs(4);
        assert_eq!(
            drained_line(&slower).as_deref(),
            Some(r#"tod-measure {"measure": "recovery_throughput", "value": 96}"#)
        );
    }

    #[test]
    fn a_cost_line_rounds_up_to_a_whole_billionth_and_refuses_a_zero() {
        for (settled, reports, value) in [
            (451_000, 1, "0.000451"),
            (1_000_000, 3, "0.000333334"),
            (1, 3, "0.000000001"),
            (1_500_000_000, 1, "1.5"),
            (2_000_000_000, 1, "2"),
            (10_000_000_000, 1, "10"),
        ] {
            let line = cost_line(Cost::from_billionths(settled), reports);
            let expected = format!(
                r#"tod-measure {{"measure": "cost_per_accepted_report", "value": {value}}}"#
            );
            assert_eq!(line, Some(expected), "{settled} over {reports}");
        }
        for (settled, reports) in [(0, 1), (1, 0)] {
            let line = cost_line(Cost::from_billionths(settled), reports);
            assert_eq!(line, None, "{settled} over {reports}");
        }
        for micros in (1..1_000).filter(|micros| micros % 10 != 0) {
            let settled = Cost::from_billionths(micros * 1_000);
            let expected = format!(
                r#"tod-measure {{"measure": "cost_per_accepted_report", "value": 0.000{micros:03}}}"#
            );
            assert_eq!(cost_line(settled, 1), Some(expected));
        }
    }

    #[test]
    fn a_cost_line_divides_in_whole_billionths_up_to_the_widest_spend() {
        for (settled, reports, value) in [
            (9_007_199_254_740_993, 1, "9007199.254740993"),
            (u64::MAX, 2, "9223372036.854775808"),
        ] {
            let line = cost_line(Cost::from_billionths(settled), reports);
            let expected = format!(
                r#"tod-measure {{"measure": "cost_per_accepted_report", "value": {value}}}"#
            );
            assert_eq!(line, Some(expected), "{settled} over {reports}");
        }
    }

    #[test]
    fn each_burst_bench_main_is_the_one_call() {
        let main = concat!(
            "use std::path::Path;\n",
            "use std::process::ExitCode;\n",
            "\n",
            "fn main() -> ExitCode {\n",
            "    tod::burst::bench(\n",
            "        env!(\"CARGO_CRATE_NAME\"),\n",
            "        Path::new(env!(\"CARGO_TARGET_TMPDIR\")),\n",
            "    )\n",
            "}\n",
        );
        let mains = [
            ("burst_intake", include_str!("../benches/burst_intake.rs")),
            (
                "oldest_pending_age",
                include_str!("../benches/oldest_pending_age.rs"),
            ),
        ];
        assert_eq!(mains.map(|(name, _)| name), burst::MEASURES);
        for (name, text) in mains {
            assert_eq!(text, main, "the bench main of {name}");
        }
    }

    fn table<'a>(lines: &[&'a str], at: usize) -> Vec<&'a str> {
        lines[at + 1..]
            .iter()
            .copied()
            .take_while(|line| !line.starts_with('['))
            .collect()
    }

    fn unquoted(text: &str) -> &str {
        text.trim().trim_matches(['"', '\''])
    }

    fn value<'a>(table: &[&'a str], key: &str) -> Option<&'a str> {
        table.iter().find_map(|line| {
            let (name, value) = line.split_once('=')?;
            (unquoted(name) == key).then_some(value.trim())
        })
    }

    fn list(value: &str) -> BTreeSet<&str> {
        let inner = value
            .strip_prefix('[')
            .and_then(|value| value.strip_suffix(']'))
            .unwrap_or_else(|| panic!("a feature list stands on one line: {value}"));
        inner
            .split(',')
            .map(unquoted)
            .filter(|feature| !feature.is_empty())
            .collect()
    }

    /// `autobenches = false` makes the manifest's `[[bench]]` tables the whole set of bench targets.
    #[test]
    fn each_measure_has_a_bench_target() {
        check_manifest(include_str!("../Cargo.toml"));
    }

    #[test]
    fn the_manifest_check_reads_both_quote_characters() {
        let manifest = include_str!("../Cargo.toml");
        let refusal = |text: &str| {
            let refused = std::panic::catch_unwind(|| check_manifest(text))
                .expect_err("the check refuses the changed manifest");
            refused
                .downcast_ref::<String>()
                .cloned()
                .unwrap_or_default()
        };
        let budget = "name = \"cost_per_accepted_report\"\nharness = false\n";
        let gated = format!("{budget}'required-features' = [\"blob-fs\"]\n");
        let gated = manifest.replacen(budget, &gated, 1);
        assert_ne!(gated, manifest, "the budget bench's table is found");
        let message = refusal(&gated);
        assert!(
            message.contains("a budget bench target needs no feature: cost_per_accepted_report"),
            "{message}"
        );
        let both = "[\"store-sqlite\", \"blob-fs\"]";
        let defaults = "[\"store-sqlite\", \"blob-fs\", \"intake-spool\", \"host-os\", \"destination-file\", \"listener-https\", \"reference-reader\"]";
        let literal = manifest
            .replace(both, "['blob-fs', 'store-sqlite']")
            .replace(
                defaults,
                "['blob-fs', 'store-sqlite', 'intake-spool', 'host-os', 'destination-file', 'listener-https', 'reference-reader']",
            )
            .replace("name = \"hot_bytes\"", "name = 'hot_bytes'");
        assert_eq!(literal.matches("'store-sqlite'").count(), 4, "{literal}");
        check_manifest(&literal);
        let measured =
            "name = \"bytes_per_event\"\nharness = false\nrequired-features = ['blob-fs'";
        let one = literal.replacen(
            &format!("{measured}, 'store-sqlite']"),
            &format!("{measured}]"),
            1,
        );
        assert_ne!(one, literal, "a measured bench's list is found");
        let message = refusal(&one);
        assert!(
            message.contains("a measured bench target needs both store features"),
            "{message}"
        );
    }

    const FIXTURE: &str = r#"[package]
name = "fixture"
autobenches = false

[[bench]]
name = "burst_intake"
harness = false
required-features = ["intake-spool", "store-sqlite", "blob-fs"]

[[bench]]
name = "recovery_throughput"
harness = false
required-features = ["store-sqlite", "blob-fs"]

[[bench]]
name = "oldest_pending_age"
harness = false
required-features = ["intake-spool", "store-sqlite", "blob-fs"]

[[bench]]
name = "cost_per_accepted_report"
harness = false

[[bench]]
name = "bytes_per_event"
harness = false
required-features = ["store-sqlite", "blob-fs"]

[[bench]]
name = "hot_bytes"
harness = false
required-features = ["store-sqlite", "blob-fs"]

[features]
default = ["store-sqlite", "blob-fs", "intake-spool"]
"#;

    fn refusal(manifest: &str) -> String {
        let refused = std::panic::catch_unwind(|| check_manifest(manifest))
            .expect_err("the check refuses the fixture");
        refused
            .downcast_ref::<String>()
            .cloned()
            .unwrap_or_default()
    }

    fn changed(from: &str, to: &str) -> String {
        let fixture = FIXTURE.replacen(from, to, 1);
        assert_ne!(fixture, FIXTURE, "the fixture holds {from:?}");
        fixture
    }

    #[test]
    fn the_fixture_passes_the_manifest_check() {
        check_manifest(FIXTURE);
    }

    #[test]
    fn the_manifest_check_counts_a_bench_under_each_header_spelling() {
        let spellings = [
            "[[ bench ]]",
            "[[\"bench\"]]",
            "[['bench']]",
            "[[ \"bench\" ]]",
            "[[\tbench\t]]",
        ];
        for header in spellings {
            let extra = format!("{FIXTURE}\n{header}\nname = \"extra\"\nharness = false\n");
            let message = refusal(&extra);
            assert!(
                message.contains(
                    "the bench targets differ from the budget table and the measured names"
                ),
                "{header}: {message}"
            );
            check_manifest(&changed("[[bench]]", header));
        }
    }

    #[test]
    fn the_manifest_check_refuses_a_bench_key_of_the_root_table() {
        for key in ["bench", "\"bench\"", "'bench'"] {
            let inline = format!("{key} = [{{ name = \"extra\", harness = false }}]\n\n{FIXTURE}");
            let message = refusal(&inline);
            assert!(
                message.starts_with("a bench target stands in a [[bench]] table"),
                "{key}: {message}"
            );
        }
    }

    #[test]
    fn the_manifest_check_refuses_a_backslash() {
        let budget = "name = \"burst_intake\"\nharness = false\n";
        let key = changed(
            budget,
            &format!("{budget}{}\n", r#""\u0072equired-features" = ["blob-fs"]"#),
        );
        let value = changed(
            "\"blob-fs\"]\n\n[features]",
            "\"blob\\u002dfs\"]\n\n[features]",
        );
        for fixture in [key, value] {
            let message = refusal(&fixture);
            assert!(
                message
                    .starts_with("a manifest line holds a backslash or opens a multi-line string"),
                "{message}"
            );
        }
    }

    #[test]
    fn the_manifest_check_refuses_a_multi_line_string() {
        for quotes in [r#"""""#, "'''"] {
            let hidden = format!("description = {quotes}\nautobenches = false\n{quotes}\n");
            let message = refusal(&changed("autobenches = false\n", &hidden));
            assert!(
                message
                    .starts_with("a manifest line holds a backslash or opens a multi-line string"),
                "{quotes}: {message}"
            );
        }
    }

    #[test]
    fn the_manifest_check_refuses_a_bench_path() {
        let budget = "name = \"burst_intake\"\nharness = false\n";
        let pathed = changed(
            budget,
            &format!("{budget}path = \"benches/hot_bytes.rs\"\n"),
        );
        let message = refusal(&pathed);
        assert!(
            message.starts_with("a bench target takes its source from benches/<name>.rs"),
            "{message}"
        );
    }

    fn check_manifest(manifest: &str) {
        for line in manifest.lines() {
            assert!(
                !line.contains('\\') && !line.contains(r#"""""#) && !line.contains("'''"),
                "a manifest line holds a backslash or opens a multi-line string: {line}"
            );
        }
        let lines: Vec<&str> = manifest
            .lines()
            .map(|line| line.split('#').next().unwrap_or_default().trim())
            .filter(|line| !line.is_empty())
            .collect();
        let header = |name: &str| lines.iter().position(|line| *line == name);
        let root: Vec<&str> = lines
            .iter()
            .copied()
            .take_while(|line| !line.starts_with('['))
            .collect();
        assert!(
            value(&root, "bench").is_none(),
            "a bench target stands in a [[bench]] table: {root:?}"
        );
        let package = table(&lines, header("[package]").expect("a package table"));
        assert_eq!(
            value(&package, "autobenches"),
            Some("false"),
            "automatic bench discovery is on"
        );
        let features = table(&lines, header("[features]").expect("a features table"));
        let defaults = list(value(&features, "default").expect("the default features"));
        let both: BTreeSet<&str> = ["store-sqlite", "blob-fs"].into();
        assert!(
            defaults.is_superset(&both),
            "the default features hold both stores: {defaults:?}"
        );
        let mut benches = Vec::new();
        for (at, _) in lines.iter().enumerate().filter(|(_, line)| {
            line.strip_prefix("[[")
                .and_then(|key| key.strip_suffix("]]"))
                .is_some_and(|key| matches!(key.trim(), "bench" | "\"bench\"" | "'bench'"))
        }) {
            let table = table(&lines, at);
            assert_eq!(
                value(&table, "harness"),
                Some("false"),
                "a bench target keeps the default harness: {table:?}"
            );
            let name = unquoted(value(&table, "name").expect("each bench target has a name"));
            assert!(
                value(&table, "path").is_none(),
                "a bench target takes its source from benches/<name>.rs: {name}"
            );
            let required = value(&table, "required-features");
            if MEASURED.contains(&name) {
                let required = list(required.expect("a measured bench target needs features"));
                assert_eq!(
                    required, both,
                    "a measured bench target needs both store features: {name}"
                );
            } else if name == recovery::MEASURE {
                let required = list(required.expect("the drain's bench target needs features"));
                assert_eq!(
                    required, both,
                    "the drain's bench target needs both store features for stores::Scratch: {name}"
                );
            } else if burst::MEASURES.contains(&name) {
                let required = list(required.expect("a burst bench target needs features"));
                let spool: BTreeSet<&str> = ["intake-spool", "store-sqlite", "blob-fs"].into();
                assert_eq!(
                    required, spool,
                    "a burst bench target needs the spool's feature and both store features: {name}"
                );
            } else {
                assert_eq!(
                    required, None,
                    "a budget bench target needs no feature: {name}"
                );
            }
            benches.push(name);
        }
        assert!(
            defaults.contains("intake-spool"),
            "the default features hold intake-spool"
        );
        let mut expected: Vec<&str> = vec![COST_MEASURE];
        expected.extend(MEASURED);
        expected.push(recovery::MEASURE);
        expected.extend(burst::MEASURES);
        benches.sort_unstable();
        expected.sort_unstable();
        assert_eq!(
            benches, expected,
            "the bench targets differ from the budget table and the measured names, each once"
        );
    }
}
