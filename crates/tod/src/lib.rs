//! Each budget estimates a measure's value from the build plan.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Measure {
    /// Events made durable per second during a burst at the intake; higher is better.
    BurstIntake,
    /// Age in seconds of the oldest pending inbox item when the burst ends; lower is better.
    OldestPendingAge,
    /// Pending items settled per second after a worker is killed and a successor takes over; higher is better.
    RecoveryThroughput,
    /// Stored bytes for each event; lower is better.
    BytesPerEvent,
    /// Bytes of the hot working set; lower is better.
    HotBytes,
    /// Cost of each accepted report; lower is better.
    CostPerAcceptedReport,
}

impl Measure {
    /// Every measure, in the order of the specification's budget table.
    pub const ALL: [Measure; 6] = [
        Measure::BurstIntake,
        Measure::OldestPendingAge,
        Measure::RecoveryThroughput,
        Measure::BytesPerEvent,
        Measure::HotBytes,
        Measure::CostPerAcceptedReport,
    ];

    /// The measure's name, which is also the name of its bench target.
    pub const fn name(self) -> &'static str {
        match self {
            Measure::BurstIntake => "burst_intake",
            Measure::OldestPendingAge => "oldest_pending_age",
            Measure::RecoveryThroughput => "recovery_throughput",
            Measure::BytesPerEvent => "bytes_per_event",
            Measure::HotBytes => "hot_bytes",
            Measure::CostPerAcceptedReport => "cost_per_accepted_report",
        }
    }

    /// The measure's budget, in the measure's own unit.
    pub const fn budget(self) -> f64 {
        match self {
            Measure::BurstIntake => 32.0,
            Measure::OldestPendingAge => 60.0,
            Measure::RecoveryThroughput => 32.0,
            Measure::BytesPerEvent => 4096.0,
            Measure::HotBytes => 409_600_000.0,
            Measure::CostPerAcceptedReport => 15.54,
        }
    }

    pub fn budget_line(self) -> String {
        format!(
            "tod-measure {{\"measure\": \"{}\", \"value\": {}}}",
            self.name(),
            self.budget()
        )
    }
}

#[cfg(test)]
mod tests {
    use super::Measure;

    #[test]
    fn budget_lines_match_decision_12() {
        let lines = Measure::ALL.map(Measure::budget_line);
        assert_eq!(
            lines,
            [
                r#"tod-measure {"measure": "burst_intake", "value": 32}"#,
                r#"tod-measure {"measure": "oldest_pending_age", "value": 60}"#,
                r#"tod-measure {"measure": "recovery_throughput", "value": 32}"#,
                r#"tod-measure {"measure": "bytes_per_event", "value": 4096}"#,
                r#"tod-measure {"measure": "hot_bytes", "value": 409600000}"#,
                r#"tod-measure {"measure": "cost_per_accepted_report", "value": 15.54}"#,
            ]
        );
    }
}
