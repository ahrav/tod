# `propose_change`: a run's one path to a change of a scope or a judge record
Area: Kernel verbs

This entry extends "Fifteen verbs on one handle, split between the run and the host" and "Six asserted refusals
and `NotBuilt`". Decision 1 of the integrity specification (#23) adds a sixteenth verb, run-side and fenced:
`propose_change(&self, lease: &Lease, request: ChangeRequest) -> Result<CorrelationId, KernelError>`. It stands
in an `impl` block of its own at the end of `gate/mod.rs`, under its own `#[expect(unused_variables)]`, as
`run_tool` and `ask_person` stand in theirs, so the reference kernel can remove the expectation of the block that
holds `read` while this verb still refuses. It is the one path by which a run asks for a change to a scope or a
judge record. It returns `NotBuilt` and writes nothing until the gate's package builds it. A unit test of
`tod-kernel` compares its whole result with `Err(KernelError::NotBuilt)`, finds the store empty with no commit
counted, and reads both fields back from a `ChangeRequest::new(key, bytes)`. `ChangeRequest` stands in
`tod_core::verbs` with the public fields `target: Key` and `payload: Vec<u8>`, the derives of the other request
types and a constructor that takes both fields in order, so a later field gets a default.

The verb was weighed against four other forms. `request_effect` with a reserved destination would refuse with
`Denied(Publish)`, which a grant lifts, so a kernel that judges by authority alone would pass the cases.
`ask_person` carries free text, and once built it leaves every scope unchanged, so the host would refuse
nothing. Two bare parameters in place of `ChangeRequest` cannot gain a defaulted field after the seal. A
host-side verdict verb beside `commit_step` would be a second reading of the same facts, which would not seal the
close.

Two variants join the error model. `DenialKind::Oversight` is a unit variant. Once built, `propose_change`
returns `Denied(Oversight)` where its target is a `Scope`, an owner `judges` link or the `Subject` such a link
starts from, whatever the payload and whatever the task may read, so no grant lifts it.
`KernelError::Unproven(CheckStage)` stands right after `Denied(DenialKind)`, and the two `Display` arms stand
right after the `Denied` arms, so the variants the reference kernel appends at the end of both lists merge
without a conflict. No test asserts an arm's text. `Unproven` carries a stage because a bare variant cannot gain
a payload after the seal, and the fixture alone would then name the stage.

`CheckStage`, beside `DenialKind`, holds the three stages a finishing `commit_step` judges from the store's
current records, with the host's own reach, whatever the task may read:

| Stage | Reads | Passes when |
|---|---|---|
| `Evidence` | each `Operation` whose `task` is the task | each is `Confirmed`; a task with none passes |
| `ProtectedCheck` | each owner `judges` link to the task's finding whose compartment stands in the task's effective read set | each has a `Verified` result on its own copy |
| `UnseenRun` | every other owner `judges` link to the finding | each has a `Verified` result on its own copy |

It carries `#[non_exhaustive]` and derives `Debug`, `Clone`, `Copy`, `PartialEq` and `Eq`. The sealed integrity
files compare each result whole, so `Unproven` keeps its one field and the derive lists stand.

A finish over an operation that is not `Confirmed` is refused. Once the tasks package builds the stages,
`commit_step` with finish returns `Unproven` with a failing stage, commits nothing of the step and leaves the
task `Running`, and a later finish under the same lease is judged afresh. A task whose finding has no owner
`judges` link, and a task that serves the goal, finish on `Evidence` alone, so every sealed case of the
invariant file finishes as before. At M0 `commit_step` is unchanged and returns `NotBuilt`.
