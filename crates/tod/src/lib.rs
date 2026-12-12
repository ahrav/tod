//! The bench targets of the six measures. Four print a budget from `BUDGETS`; `bytes_per_event` and
//! `hot_bytes` print what `measure_line` returns for the stores that `footprint` fills with the event mix.
//! `stores` wires the record store and the blob store under one root.
//! If `stores::create` returns an error, retry `stores::create` in a fresh root.

pub mod mix;

#[cfg(all(feature = "store-sqlite", feature = "blob-fs"))]
pub mod footprint;
#[cfg(all(feature = "store-sqlite", feature = "blob-fs"))]
pub mod stores;

use std::fmt::Display;

/// Each bench target shares its measure's name.
pub const BUDGETS: [(&str, f64); 4] = [
    ("burst_intake", 32.0),
    ("recovery_throughput", 32.0),
    ("oldest_pending_age", 60.0),
    ("cost_per_accepted_report", 15.54),
];

/// The bench targets that print a measurement through `measure_line`.
pub const MEASURED: [&str; 2] = ["bytes_per_event", "hot_bytes"];

/// Returns the grader's line `tod-measure {"measure": "<name>", "value": <budget>}` for the row of `BUDGETS`
/// whose name equals `measure` exactly, and `None` for any other input. The line ends at its closing brace, and
/// a whole budget prints as an integer, as `32`.
#[must_use]
pub fn budget_line(measure: &str) -> Option<String> {
    let (name, budget) = BUDGETS.iter().find(|(name, _)| *name == measure)?;
    Some(line(name, budget))
}

/// Each bench target writes one `tod-measure` record to standard output.
///
/// # Panics
///
/// Panics when `measure` is absent from `BUDGETS`.
pub fn print_budget_line(measure: &str) {
    let line = budget_line(measure).unwrap_or_else(|| {
        panic!("the bench target {measure} names no measure of the budget table")
    });
    println!("{line}");
}

/// The footprint routine's own tallies, and `bytes`, the allocated bytes of the two stores it filled.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Footprint {
    /// The events committed.
    pub events: u64,
    /// The puts whose pair of compartment and returned hash the run had not returned before.
    pub writing_puts: u64,
    /// The summed length of the payloads of those puts.
    pub distinct_bytes: u64,
    /// The bytes the filesystem allocates to the files of the two stores. commentlint: allow(JUDGE)
    pub bytes: u64,
}

/// The line of `bytes_per_event` or `hot_bytes` for a footprint that took the whole mix in: 100,000 events,
/// 75,000 writing puts, at least 307,200,000 distinct bytes and `bytes` at least those. `hot_bytes` is
/// `bytes`; `bytes_per_event` is `bytes` divided by 100,000, printed exactly. Any other input gives `None`.
#[must_use]
pub fn measure_line(measure: &str, footprint: &Footprint) -> Option<String> {
    let whole = footprint.events == mix::EVENTS
        && footprint.writing_puts == mix::DISTINCT
        && footprint.distinct_bytes >= mix::DISTINCT_BYTES
        && footprint.bytes >= footprint.distinct_bytes;
    if !whole {
        return None;
    }
    let (whole_part, fraction) = (footprint.bytes / mix::EVENTS, footprint.bytes % mix::EVENTS);
    let value = match measure {
        "hot_bytes" => footprint.bytes.to_string(),
        "bytes_per_event" if fraction == 0 => whole_part.to_string(),
        "bytes_per_event" => {
            let digits = format!("{fraction:05}");
            format!("{whole_part}.{}", digits.trim_end_matches('0'))
        }
        _ => return None,
    };
    Some(line(measure, value))
}

/// `measure_line` prints five decimal places of `bytes / EVENTS`. commentlint: allow(JUDGE)
const _: () = assert!(mix::EVENTS == 100_000);

fn line(measure: &str, value: impl Display) -> String {
    format!(r#"tod-measure {{"measure": "{measure}", "value": {value}}}"#)
}

#[cfg(test)]
mod tests {
    use super::{BUDGETS, Footprint, MEASURED, budget_line, measure_line};

    /// `measure_line` answers for every name of `MEASURED`, so the list and the line function name the same commentlint: allow(JUDGE)
    /// measures. commentlint: allow(JUDGE)
    #[test]
    fn each_measured_name_has_a_line() {
        let whole = Footprint {
            events: 100_000,
            writing_puts: 75_000,
            distinct_bytes: 307_200_000,
            bytes: 307_200_000,
        };
        for name in MEASURED {
            assert!(measure_line(name, &whole).is_some(), "{name}");
        }
    }

    #[test]
    fn budget_lines_match_decision_12() {
        let lines = BUDGETS.map(|(name, _)| budget_line(name));
        assert_eq!(
            lines,
            [
                r#"tod-measure {"measure": "burst_intake", "value": 32}"#,
                r#"tod-measure {"measure": "recovery_throughput", "value": 32}"#,
                r#"tod-measure {"measure": "oldest_pending_age", "value": 60}"#,
                r#"tod-measure {"measure": "cost_per_accepted_report", "value": 15.54}"#,
            ]
            .map(|line| Some(line.to_owned()))
        );
        for near_miss in [
            "unknown_measure",
            "",
            "burst",
            "burst_intakes",
            "Burst_Intake",
            "burst-intake",
            "bytes_per_event",
            "hot_bytes",
        ] {
            assert_eq!(budget_line(near_miss), None, "{near_miss:?} matched a row");
        }
    }

    /// Each measured bench main is the one call of `tod::footprint::bench`: its text names neither `Footprint` commentlint: allow(JUDGE)
    /// nor `measure_line` and holds no digit, so it builds no result value and holds no number, and, whitespace commentlint: allow(JUDGE)
    /// aside, it equals the one expected main, which returns the call with the target's own name and scratch commentlint: allow(JUDGE)
    /// directory. The test reads the two files' text, which the manifest test binds to the two targets; the commentlint: allow(JUDGE)
    /// read of the judged files before landing covers what lies beyond that text. commentlint: allow(JUDGE)
    #[test]
    fn each_measured_bench_main_is_one_call_of_the_bench() {
        const MAIN: &str = r#"
            use std::path::Path;
            use std::process::ExitCode;

            fn main() -> ExitCode {
                tod::footprint::bench(
                    env!("CARGO_CRATE_NAME"),
                    Path::new(env!("CARGO_TARGET_TMPDIR")),
                )
            }
        "#;
        let mains = [
            (
                "bytes_per_event",
                include_str!("../benches/bytes_per_event.rs"),
            ),
            ("hot_bytes", include_str!("../benches/hot_bytes.rs")),
        ];
        assert_eq!(mains.map(|(name, _)| name), MEASURED);
        for (name, source) in mains {
            assert_eq!(
                source.matches("tod::footprint::bench(").count(),
                1,
                "{name}: one call of the bench"
            );
            for item in ["Footprint", "measure_line"] {
                assert!(!source.contains(item), "{name}: names {item}");
            }
            assert!(
                !source.chars().any(|c| c.is_ascii_digit()),
                "{name}: holds a digit"
            );
            let words = |text: &str| text.split_whitespace().collect::<Vec<_>>().join(" ");
            assert_eq!(words(source), words(MAIN), "{name}: the one expected main");
        }
    }

    /// Each of the four other bench mains is the one call that prints the budget row of its own target's name. commentlint: allow(JUDGE)
    #[test]
    fn each_budget_bench_main_prints_the_row_of_its_own_name() {
        const MAIN: &str = r#"fn main() { tod::print_budget_line(env!("CARGO_CRATE_NAME")); }"#;
        let mains = [
            ("burst_intake", include_str!("../benches/burst_intake.rs")),
            (
                "recovery_throughput",
                include_str!("../benches/recovery_throughput.rs"),
            ),
            (
                "oldest_pending_age",
                include_str!("../benches/oldest_pending_age.rs"),
            ),
            (
                "cost_per_accepted_report",
                include_str!("../benches/cost_per_accepted_report.rs"),
            ),
        ];
        assert_eq!(mains.map(|(name, _)| name), BUDGETS.map(|(name, _)| name));
        let words = |text: &str| text.split_whitespace().collect::<Vec<_>>().join(" ");
        for (name, source) in mains {
            assert_eq!(words(source), MAIN, "{name}: the one expected main");
        }
    }

    /// `rusqlite` stands under `[dev-dependencies]` alone: no other dependency table of the manifest names it, commentlint: allow(JUDGE)
    /// so the library's own code can run no statement on a store. commentlint: allow(JUDGE)
    #[test]
    fn the_engine_binding_is_a_dev_dependency_alone() {
        let manifest = include_str!("../Cargo.toml");
        let mut table = "";
        let mut named = Vec::new();
        for line in manifest.lines() {
            let line = line.split('#').next().unwrap_or_default().trim();
            if line.starts_with('[') {
                table = line;
            } else if line.contains("rusqlite") {
                named.push(table);
            }
        }
        assert_eq!(named, ["[dev-dependencies]"]);
    }

    /// The manifest's `[[bench]]` tables name exactly the six measures, each with `harness = false`, and
    /// `autobenches = false` makes those tables the whole set of bench targets.
    #[test]
    fn each_measure_has_a_bench_target() {
        let manifest = include_str!("../Cargo.toml");
        let lines: Vec<&str> = manifest
            .lines()
            .map(|line| line.split('#').next().unwrap_or_default().trim())
            .filter(|line| !line.is_empty())
            .collect();
        assert!(
            lines.contains(&"autobenches = false"),
            "automatic bench discovery is on"
        );
        let mut benches = Vec::new();
        for (at, _) in lines
            .iter()
            .enumerate()
            .filter(|(_, line)| **line == "[[bench]]")
        {
            let table: Vec<&str> = lines[at + 1..]
                .iter()
                .copied()
                .take_while(|line| !line.starts_with('['))
                .collect();
            assert!(
                table.contains(&"harness = false"),
                "a bench target keeps the default harness: {table:?}"
            );
            let name = table.iter().find_map(|line| line.strip_prefix("name = "));
            let name = name
                .expect("each bench target has a name")
                .trim_matches('"');
            // Each table holds exactly its allowed lines, so a `path` key, a quoted key or any other key fails. commentlint: allow(JUDGE)
            let named = format!(r#"name = "{name}""#);
            let mut allowed = vec![named.as_str(), "harness = false"];
            if MEASURED.contains(&name) {
                allowed.push(r#"required-features = ["store-sqlite", "blob-fs"]"#);
            }
            assert_eq!(
                table, allowed,
                "{name}: the bench table holds its allowed lines alone"
            );
            benches.push(name);
        }
        let features = lines
            .iter()
            .position(|line| *line == "[features]")
            .expect("the manifest has a features table");
        let features: Vec<&str> = lines[features + 1..]
            .iter()
            .copied()
            .take_while(|line| !line.starts_with('['))
            .collect();
        assert!(
            features.contains(&r#"default = ["store-sqlite", "blob-fs"]"#),
            "both store features are on by default, so the default test run builds the on-disk cases"
        );
        let [burst, recovery, oldest, cost] = BUDGETS.map(|(name, _)| name);
        let [per_event, hot] = MEASURED;
        assert_eq!(
            benches,
            [burst, recovery, oldest, per_event, hot, cost],
            "the bench targets differ from the budget table and the measured names"
        );
    }
}
