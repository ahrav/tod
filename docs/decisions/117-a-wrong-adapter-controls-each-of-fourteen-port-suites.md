# A wrong adapter controls each of fourteen port suites
Area: Ports

A control of a port suite is a wrong adapter, the port's in-memory adapter with one rule broken, and the case
that runs the port's `conformance` over it and passes only where the suite panics with that rule's message. The
cases stand in `crates/tod-core/tests/conformance_controls.rs`, as `conformance::<port>::suite_refuses_<what>`,
for `blob_store`, `clock`, `entropy`, `failure_bundles`, `intake`, `memory`, `router`, `runner`, `search`,
`secrets`, `task_engine`, `tracker`, `version_control` and `work_queue`. No suite function, port trait, in-memory
adapter or case of `crates/tod-core/tests/conformance.rs` changes.

1. Each wrong adapter breaks the rule that a real adapter of the port is likeliest to break, or the port's one
   rule, and the case holds the suite to that rule's message: a blob store and a secret store keyed by the hash
   or the name alone (one compartment or one scope for every call); a clock whose readings go back; an entropy
   source and a work queue that give each draw or task twice, the work queue over two tasks so that the repeat
   comes before the suite's last check of an empty queue; a failure bundle, a tracker item and a change that
   read back without their last artifact, comment or review, the fault each trait's text names; an intake whose
   `ack` keeps nothing; a memory whose `recall` gives the first matching claim alone; a router that reads the
   correlation id ahead of the task the event names; a runner that answers `New` to a repeat; a search whose
   query passes its limit; and a task engine that grants a second worker's claim on a held task, with a token
   above the holder's so that the one broken rule is one holder at a time. The entropy control repeats a draw
   because the trait's one rule is a new draw on each call, and the suite checks it for every adapter, seeded
   or not. The memory control gives part of the matching claims because the trait asks an adapter that cannot
   give the whole set to refuse, so a partial answer is the fault the trait names. The search control drops the
   limit because a backend that passes its own default size is the likeliest fault, and the suite checks the
   limit under a message of its own. Where a suite's first rule passes for almost any adapter (a fresh
   compartment holds nothing, a first grant's token), the control breaks a later rule, so the case shows the
   suite reaching and judging it.
2. One rule a suite is enough here: the control shows that the suite function runs and judges, so the mutant
   that empties its body fails the case. A control for each further rule of a suite is later work.
3. Each case is a plain `#[test]` that catches the suite's panic with `std::panic::catch_unwind` in one helper,
   `refuses`, and compares the message there, with one failing line for a suite that returns and another for a
   panic with another message. The campaign's grader counts a case from its `test <name> ... ok` or
   `test <name> ... FAILED` line and reads no line of a `should_panic` case, so the file holds no
   `should_panic` attribute. Three cases under `controls::`, outside the grader's filter `conformance::`,
   hold `refuses` to those two lines and to a pass on a panic that holds the rule, because a helper that
   passes a suite that returns would pass an emptied suite, and no other case of the file fails for that
   fault.
