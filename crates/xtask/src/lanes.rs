//! The lane table of `cargo xtask formal`. A later lane is appended behind the last entry.

/// The harness file of the Kani lanes, from the root.
pub const PROOFS: &str = "crates/tod-core/src/proofs.rs";

/// The file the `model` lane checks, from the root.
pub const MODEL: &str = "quint/tod_kernel.qnt";

/// A lane: the ledger rows it judges, its strength label, its bounds, its tools and the check it runs.
pub struct Lane {
    pub name: &'static str,
    /// The ids of the ledger rows of `verification/ledger.json` that this lane judges.
    pub rows: &'static [&'static str],
    pub label: &'static str,
    /// The bounds text between the line's brackets, ahead of the tool's own part.
    pub bounds: &'static str,
    /// The pinned tools the line names with their versions, in the line's order; each is probed first.
    pub tools: &'static [&'static str],
    /// The check the lane runs, with the count its pass needs.
    pub tool: Tool,
}

/// A lane's check: the command it runs, the pinned count a pass needs and the files beside its own.
pub enum Tool {
    /// The judge's bare command for one harness of `PROOFS`.
    Kani {
        harness: &'static str,
        /// The pinned count of cover properties, equal to the rows' `witness.expect`.
        covers: u32,
        /// The files whose items the harness builds, from the root, sorted by path: the harness's line of
        /// `verification/kani/subjects.json`.
        subjects: &'static [&'static str],
    },
    /// Decision 7's check of `MODEL` by the TLC of the pinned Apalache distribution.
    Model {
        /// The distinct-state count of the model's complete search, as the model's decision entry states it.
        states: u64,
    },
}

impl Lane {
    /// The lane's file set, sorted by path as bytes: the harness file and its harness's subjects, or the model.
    pub fn files(&self) -> Vec<&'static str> {
        let mut files = match self.tool {
            Tool::Kani { subjects, .. } => [&[PROOFS][..], subjects].concat(),
            Tool::Model { .. } => vec![MODEL],
        };
        files.sort_unstable();
        files
    }
}

const MACHINES: &str = "crates/tod-core/src/machines.rs";
const STATES: &str = "crates/tod-core/src/records/states.rs";
const VALUES: &str = "crates/tod-core/src/records/values.rs";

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
            subjects: &[
                MACHINES,
                "crates/tod-core/src/records/ids.rs",
                "crates/tod-core/src/records/operation.rs",
                "crates/tod-core/src/records/refs.rs",
                STATES,
                VALUES,
            ],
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
            subjects: &[MACHINES, STATES],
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
            subjects: &[VALUES],
        },
    },
    Lane {
        name: "model",
        rows: &["model-i2", "model-i3", "model-i6"],
        label: "exhaustive-within-bounds",
        bounds: "2 workers, 1 task, 1 wait, 1 action, tokens to 3, 1 kill, 1 send and 1 read a worker, start bound, \
                 commits as one step; i2 i3 i6",
        tools: &["quint", "apalache"],
        tool: Tool::Model { states: 5690695 },
    },
];
