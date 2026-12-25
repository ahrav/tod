# provider_call's twin returns the class beside the outcome
Area: Kernel verbs

`Kernel::charged_provider_call`, in `crates/tod-kernel/src/model/provider.rs`, is visible inside the crate alone and has
one caller, the relay. It takes an optional limit, as `charged_model_call` does, and returns three values: the outcome of
`provider_call`, the charge, and the fault's class where the outcome is `Faulted`. `provider_call` is the same body with
the last two dropped, so the two cannot differ.

The relay needs both added values. The charge feeds the wait rule's sum, also where the call ended in an error behind its
send. The class tells `Invalid` from `Unauthorized`: `ModelOutcome::Faulted` holds the recovery and the charge, and both
classes give the same pair. `ModelOutcome` keeps its variants.

**The sentence this departs from.** Decision D9 of the specification in issue 239 says: "So a crate-private twin of the
verb returns the charge and an outcome whose fault holds the class in place of the recovery". Here the class stands beside
the outcome. The decision provides that a ticket which finds another form smaller says so and asks, and issue 242 records
the answer: two builds of the whole ticket measured 176 production lines for this form and 200 for D9's.

- **Why it is smaller.** D9's form needs an outcome type of its own, a conversion from it to `ModelOutcome` for the public
  verb, and a second function in the relay for an answer and an error. This form hands `ModelOutcome` to the one function
  that both arms of the relay share.
- **What it costs.** A `Faulted` outcome with no class is a value of the type, and D9's form has no such value in the
  relay. The verb never returns it: it sets the class from the same reply that `Turn::settle` turns into `Faulted`. The
  relay answers that pair by its recovery, on the lines both arms share, so it would end the run on a stop and never
  send `Refused(Recover(Stop))`.
- **An error keeps no class.** Where the port faulted and the trace then refused the `fault` entry, the outcome is that
  error and the class is absent, so the relay answers by its map of kernel errors and `Turn::refused` names the error.
