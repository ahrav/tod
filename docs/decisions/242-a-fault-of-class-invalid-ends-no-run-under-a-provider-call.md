# A fault of class Invalid ends no run under a provider call
Area: Worker loop

Decision D9 of the specification in issue 239. The relay answers a provider call that faulted with the class `Invalid` as
`Refused(Invalid)`, and the run goes on. Every other class is answered by its recovery, on the lines that the model arm
uses: `BackOff`, `Compact` and `Retry` as `Refused(Recover(..))`, and `Stop` as the end `ModelStop` with no reply. Today
the one class that ends a run under a provider call is `Unauthorized`. An answer whose stop reason is `Refused` is no
fault: the run reads it and then ends `ModelRefused`, under either kind of call.

This is the one exception to the rule that a recovery of stop ends the run. It makes two sentences inexact:

- "A recovery of stop ends the run with no answer.", in
  `84-a-run-s-values-gain-presence-and-recover-and-two-derive-line.md`. It still holds for a model call, `Invalid`
  included, and for `Unauthorized` under a provider call.
- "A model call faulted with the recovery `Stop`, and the request had no answer.", the rustdoc of
  `EndCause::ModelStop`. A provider call that faulted `Unauthorized` ends its run with this cause too, and one that
  faulted `Invalid` does not.

**The reason.** Under a model call the host built the prompt, so `Invalid` judges the host's own request and a repeat
fails again. Under a provider call the class judges bytes that a program inside the sandbox supplied. A body the provider
refuses is that program's to repair, and it must not end the run. `Unauthorized` judges the host's credential, which no
body repairs.

**The form.** The exception is by name: `provider` in `crates/tod-kernel/src/worker/relay.rs` matches on `ModelFault` with
no wildcard arm, under the two lints that the refusal map carries. A new class therefore fails the build until a person
sorts it. `Refused(Recover(Stop))` is a value of the reply type that the relay never sends.

**What the tag does not tell.** `Refused(Invalid)` is the tag of every refusal that no other tag names. It tells a run
that the call was not served, and nothing of the cause or of whether a request left the host. An `Invalid` that the host
caused takes the same road: a policy whose model the provider no longer serves, or a correlation id spent twice. Under a
policy whose model is gone the run sends its next body into the same refusal, up to its turn cap.

**The reading that tells the two apart** is over the trace: `fault` entries whose payload is `invalid`, by task and by the
policy version that each entry keeps. Entries of one task point at that task's program. Entries across several tasks under
one policy version point at the policy. No report makes this reading today.
