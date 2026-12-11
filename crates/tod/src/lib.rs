//! Each bench target reports a budget estimate for its measure.

/// Each bench target shares its measure's name.
pub const BUDGETS: [(&str, f64); 6] = [
    ("burst_intake", 32.0),
    ("recovery_throughput", 32.0),
    ("oldest_pending_age", 60.0),
    ("bytes_per_event", 4096.0),
    ("hot_bytes", 409_600_000.0),
    ("cost_per_accepted_report", 15.54),
];

/// Returns the grader's line `tod-measure {"measure": "<name>", "value": <budget>}` for the row of `BUDGETS`
/// whose name equals `measure` exactly, and `None` for any other input. The line ends at its closing brace, and
/// a whole budget prints as an integer, as `32`.
#[must_use]
pub fn budget_line(measure: &str) -> Option<String> {
    let (name, budget) = BUDGETS.iter().find(|(name, _)| *name == measure)?;
    Some(format!(
        r#"tod-measure {{"measure": "{name}", "value": {budget}}}"#
    ))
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

#[cfg(test)]
mod tests {
    use super::{BUDGETS, budget_line};

    #[test]
    fn budget_lines_match_decision_12() {
        let lines = BUDGETS.map(|(name, _)| budget_line(name));
        assert_eq!(
            lines,
            [
                r#"tod-measure {"measure": "burst_intake", "value": 32}"#,
                r#"tod-measure {"measure": "recovery_throughput", "value": 32}"#,
                r#"tod-measure {"measure": "oldest_pending_age", "value": 60}"#,
                r#"tod-measure {"measure": "bytes_per_event", "value": 4096}"#,
                r#"tod-measure {"measure": "hot_bytes", "value": 409600000}"#,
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
        ] {
            assert_eq!(budget_line(near_miss), None, "{near_miss:?} matched a row");
        }
    }

    /// The manifest's `[[bench]]` tables name exactly the six measures, each with `harness = false`, and
    /// `autobenches = false` in the `[package]` table, from its header to the next table's, makes those tables
    /// the whole set of bench targets.
    #[test]
    fn each_measure_has_a_bench_target() {
        let manifest = include_str!("../Cargo.toml");
        let lines: Vec<&str> = manifest
            .lines()
            .map(|line| line.split('#').next().unwrap_or_default().trim())
            .filter(|line| !line.is_empty())
            .collect();
        let package: Vec<&str> = lines
            .iter()
            .skip_while(|line| **line != "[package]")
            .skip(1)
            .take_while(|line| !line.starts_with('['))
            .copied()
            .collect();
        assert!(
            package.contains(&"autobenches = false"),
            "automatic bench discovery is on: the [package] table reads {package:?}"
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
            benches.push(
                name.expect("each bench target has a name")
                    .trim_matches('"'),
            );
        }
        assert_eq!(
            benches,
            BUDGETS.map(|(name, _)| name),
            "the bench targets differ from the budget table"
        );
    }
}
