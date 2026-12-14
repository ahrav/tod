# A run's values gain Presence and Recover, and two derive lines
Area: Ports

This adds to unit U1's entry on the run's values. `RunReply::Presence(Presence)` and `RunRefusal::Recover(ModelRecovery)` stand at the end of their enums, since the wire form writes a variant as its number in declaration order: `Presence` is reply 9 and `Recover` refusal 7, and every earlier number stays. Neither holds text or an error value, and `RunRefusal` stays `Copy`. `Presence` in `ports/sandbox.rs` and `ModelRecovery` in `ports/model_access.rs` each gain a line that derives `serde::Serialize` and `serde::Deserialize`, which units U2 and U3 left out on a base with no `serde` in the core.

The reason: a job read whose `max` is 0 answers a job's presence, and a model call that faulted with a recovery other than stop is refused with that recovery, so the run learns whether and how to call again. A recovery of stop ends the run with no answer.
