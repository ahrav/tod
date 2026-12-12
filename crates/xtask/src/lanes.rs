//! The lane table of `cargo xtask formal`. A later lane is appended behind the last entry.

/// A lane: the ledger rows it judges, its strength label, its bounds and its tools.
pub struct Lane {
    pub name: &'static str,
    /// The ids of the ledger rows of `verification/ledger.json` that this lane judges.
    pub rows: &'static [&'static str],
    pub label: &'static str,
    /// The bounds text between the line's brackets, ahead of the tool's own part.
    pub bounds: &'static str,
    pub tools: &'static [&'static str],
    pub tool: Tool,
}

pub enum Tool {
    Kani {
        harness: &'static str,
        /// The pinned count of cover properties, equal to the rows' `witness.expect`.
        covers: u32,
    },
}

impl Tool {
    pub fn name(&self) -> &'static str {
        match self {
            Tool::Kani { .. } => "kani",
        }
    }
}

/// The lanes, in the order of the specification's decision 10.
pub const LANES: &[Lane] = &[
    Lane {
        name: "kani-i2",
        rows: &["i2-operation-identity", "i2-operation-state"],
        label: "exhaustive-within-bounds",
        bounds: "identity, every id, both tags, texts of 0 to 4 bytes, unwind 75, 2 assumptions; state, all 15 pairs",
        tools: &["kani", "cbmc"],
        tool: Tool::Kani {
            harness: "kani_i2_operation_identity",
            covers: 8,
        },
    },
    Lane {
        name: "kani-i3",
        rows: &["i3-wait-settles-once"],
        label: "exhaustive-within-bounds",
        bounds: "all 16 pairs, no loop, no assumption",
        tools: &["kani", "cbmc"],
        tool: Tool::Kani {
            harness: "kani_i3_wait_settles_once",
            covers: 7,
        },
    },
    Lane {
        name: "kani-i6",
        rows: &["i6-fencing"],
        label: "exhaustive-within-bounds",
        bounds: "every pair of 64-bit tokens and row presence, no loop, no assumption",
        tools: &["kani", "cbmc"],
        tool: Tool::Kani {
            harness: "kani_i6_fencing",
            covers: 6,
        },
    },
];
