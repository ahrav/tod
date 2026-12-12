# Six asserted refusals and `NotBuilt`
Area: Kernel verbs

`KernelError` holds `NotBuilt` and the six variants the sealed invariant file asserts: `Denied(DenialKind)`, with
`DenialKind::Read` or `Publish`, `LeaseLost`, `LeaseHeld`, `TaskCancelled`, `OutcomeUnknown` and
`SourceUnreadable`. Each is a unit variant but `Denied`, so the sealed file compares a result with `assert_eq!`
against the exact variant. Both enums derive `Debug`, `Clone`, `PartialEq` and `Eq` and carry
`#[non_exhaustive]`, so the reference kernel adds the variants its bodies need for other failures, such as a
store that is unavailable, as additions. `KernelError` implements `Display` and `std::error::Error`.
`NotBuilt` satisfies no assertion of the sealed file, which asserts exact refusals, so every case fails by an
assertion at M0.

Once built, each asserted refusal comes from these verbs, by decision 8 of the specification; the reference
kernel may add variants of its own:

- `NotBuilt`: every verb at M0; `run_tool` and `ask_person` through the reference kernel.
- `Denied(Read)`: `read`, for a record whose compartment, or a cited source's, the actor's effective authority
  lacks, for a chain past `NOTE_CHAIN_DEPTH` and for an input the gate cannot resolve. `Denied(Publish)`:
  `dispatch`, when the publish set of the task's effective authority lacks the destination.
- `LeaseLost`: `commit_step`, `register_wait`, `request_effect` and `dispatch`, from the store's `Fenced` result
  alone.
- `LeaseHeld`: `claim`, from a read that shows another worker's live lease; a lost claim race is read again.
- `TaskCancelled`: `dispatch` on a cancelled task, before the fence is consulted.
- `OutcomeUnknown`: `dispatch` on an operation already `Unknown`, which writes nothing and sends nothing. What
  the call that first meets an unknown outcome returns is the reference kernel's choice; it stores `Unknown`.
- `SourceUnreadable`: `intake`, when a read of the source fails; chunks committed earlier in the call stay.
