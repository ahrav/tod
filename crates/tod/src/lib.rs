//! Each budget estimates a measure's value from the build plan.

/// Each measure names its bench target and uses its own unit for the budget.
pub const BUDGETS: [(&str, f64); 6] = [
    ("burst_intake", 32.0),
    ("recovery_throughput", 32.0),
    ("oldest_pending_age", 60.0),
    ("bytes_per_event", 4096.0),
    ("hot_bytes", 409_600_000.0),
    ("cost_per_accepted_report", 15.54),
];

/// A whole budget prints with no fractional part, as `32`.
#[must_use]
pub fn budget_line(measure: &str) -> Option<String> {
    let (name, budget) = BUDGETS.iter().find(|(name, _)| *name == measure)?;
    Some(format!(
        "tod-measure {{\"measure\": \"{name}\", \"value\": {budget}}}"
    ))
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
        assert_eq!(budget_line("unknown_measure"), None);
    }

    #[test]
    fn each_measure_has_a_bench_target() {
        let manifest = include_str!("../Cargo.toml");
        assert_eq!(manifest.matches("[[bench]]").count(), BUDGETS.len());
        for (name, _) in BUDGETS {
            let target = format!("[[bench]]\nname = \"{name}\"\nharness = false\n");
            assert!(manifest.contains(&target), "no bench target for {name}");
        }
    }
}
