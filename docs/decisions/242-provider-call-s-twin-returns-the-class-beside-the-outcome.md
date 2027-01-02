# provider_call's twin returns the class beside the outcome
Area: Kernel verbs

`Kernel::charged_provider_call`, in `crates/tod-kernel/src/model/provider.rs`, is visible inside the crate alone and has
two callers, `provider_call` and the relay. It takes an optional limit, as `charged_model_call` does. A limit of `None`
refuses every quote as `OverLimit`, a quote of zero included, behind the checks of the lease, the checkpoint and the
position: `84-a-zero-wait-budget-hands-the-kernel-no-limit-and-the-kernel.md` gives the rule. The twin returns the
charge, and beside it either an error or the outcome with the fault's class. The class stands where the outcome is
`Faulted`. `provider_call` drops the charge and the class, so the verb and its twin are one body.

The relay needs both added values. The charge feeds the wait rule's sum, also where the call ended in an error behind its
send. The class tells `Invalid` from `Unauthorized`: `ModelOutcome::Faulted` holds the recovery and the charge, and both
classes give the same pair. `ModelOutcome` keeps its variants.

**The sentence this departs from.** Decision D9 of the specification in issue 239 says: "So a crate-private twin of the
verb returns the charge and an outcome whose fault holds the class in place of the recovery". Here the class stands beside
the outcome. The decision provides that a ticket which finds another form smaller says so and asks. Issue 242 records the
answer: two builds of the specification's sketch, made before the ticket, measured 176 production lines for this form and
200 for D9's.

- **Why it is smaller.** D9's form needs an outcome type of its own and a conversion from it to `ModelOutcome` for the
  public verb. This form hands `ModelOutcome` to the one function that both arms of the relay share.
- **What it costs.** A `Faulted` outcome with no class is a value of the type, and D9's form has no such value in the
  relay. The verb never returns it: it takes the class from the same reply that `Turn::settle` turns into `Faulted`. The
  relay answers that pair by its recovery, on the lines both arms share, so it would end the run on a stop and never
  send `Refused(Recover(Stop))`.
- **An error holds no class.** Where the port faulted and the trace then refused the `fault` entry, the twin returns that
  error. The relay answers it by its map of kernel errors, and `Turn::refused` names it.
