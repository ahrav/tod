# The model access port after its first caller
Area: Ports

This entry adds to "The model access port quotes and calls, with seven fault classes" (the file
`78-the-model-access-port-quotes-and-calls-with-seven-fault-clas.md`) and changes three of its points, by the
lead's rulings for the port's first caller after the review of the port's pull request.

1. **A permanent local rejection is `Invalid`.** Point 4 of that entry has `Overloaded` cover "a request that the
   adapter shows never left". A request that the adapter rejects permanently before it leaves, such as one it can
   never send, is `Invalid` and so `Stop`, as the port's table of classes has it. `Overloaded` takes a rule of
   proven non-acceptance: it is a cause that passes, a provider's capacity refusal or a transient hold that kept the
   request local, and the adapter reports it only where it can show that the provider accepted none of the
   request.
2. **The rules stand in rustdoc beside this directory.** `quote` reads no state of the adapter and changes none.
   The reach of a spent id is one adapter value and `call` alone: `submit` keeps ids of its own, another value keeps
   another history, and a later call under a spent id answers `Invalid` at once, waiting for no other call. A
   breakpoint is an end offset, `prompt[..offset]`. With no breakpoint, or with an offset below the one before it
   or past the prompt's length, no byte has the instruction role and the adapter serves the whole prompt as data.
   Equal offsets are in shape, since a rebuilt prompt gives them for empty parts.
3. **The stand-in's controls and their order.** `InMemoryModelAccess` gains `shape_next(AnswerShape)`, the control
   to script the next answer: a stop reason (a refused answer among them), a model that serves in place of the
   model asked, and a cached count, held to the input count; the cost stays the seeded answer's, so it stays within
   the quote. A sent call, under the adapter's lock, spends its id, logs itself and takes the scripted fault, and it
   takes the pending shape only where no fault was pending, so a fault leaves the shape armed. It then runs the hook
   with the lock released. A fresh `call` made from inside the hook is sent as any other call: it logs after the
   outer call and runs the hook again, so a hook that makes one ends its own nesting. A unit test pins each rule.
4. **The suite's new steps.** `conformance_calls` keeps its three ids and sends the caller's requests as given, so
   the log that `conformance::model_access::in_memory` pins stays as it was. It submits under each of the three ids,
   two after `call` spent them and one before `call` sends it, and each submit answers `New` (rule 4: `submit` and
   `call` keep separate histories). A second suite, `conformance_offsets(model, request, run)`, checks the face of
   the fail-closed rule that the trait shows, since no caller observes the instruction role: it sends the
   caller's request with no breakpoint, with offsets that rise past the prompt, with offsets that fall inside a
   nonempty prompt, and with offsets that pass the prompt and fall, each under a fresh id it mints from `run` with
   the draws from `0x8100` up, and each must be answered within its quote and refused by none. The rising probe
   is `[first, len + 1]`, where `first` is 1 for a nonempty prompt, a positive cut inside it, and 0 for an empty
   one: an adapter that refuses a cut past the end only behind a nonempty instruction prefix meets it. Two
   probes stand inside the shape. The fifth is two equal offsets at the prompt's length, `[len, len]`, which is
   `[0, 0]` for an empty prompt. The kernel sends that form where the checkpoint and the append are empty, so an
   adapter that refuses equal offsets in shape fails the suite. The sixth, for a nonempty prompt, is `[0, len]`,
   a first cut at 0 with the whole prompt behind it. The kernel sends that form under an empty instruction text,
   so an adapter that refuses an empty first part ahead of data fails the suite. The sixth comes last, so the
   five probes before it keep their draws. An empty prompt takes four shapes: no offsets fall inside it, and its
   `[0, len]` is the `[0, 0]` of the equal probe. The case
   `conformance::model_access::in_memory_answers_offsets_out_of_shape_within_the_quote` runs it over the stand-in;
   it shows acceptance and pricing of those shapes, and the instruction role stays for the first adapter that
   encodes roles to test.
5. **The flawed adapters.** The unit test `the_call_suite_fails_each_flawed_adapter` runs the suite over an adapter
   that treats every id at or above its lowest spent id as spent, which the third id fails; over one that shares
   its spent ids with `submit`. The sentence of that entry on the unit test thus reads: an adapter that keys spent
   calls by request, treats every id up to its highest or from its lowest spent id as spent, forgets an id after
   one `Invalid` or shares the ids of `submit` fails a single run. A further unit test runs `conformance_offsets`
   over six adapters that refuse a request with no breakpoint, with any offsets out of shape, with falling offsets
   inside the prompt alone, with a cut past the prompt behind a positive first cut inside it alone, with offsets in
   shape that hold one offset twice alone, or with offsets in shape whose first is 0 ahead of a positive one alone,
   and each fails it at its shape; the fourth and the sixth pass the suite over an empty prompt, whose rising probe
   starts at 0 and whose equal probe is `[0, 0]`, and the fifth fails it there at `[0, 0]`. The stand-in and the
   test's sound adapter pass the suite over both prompts.

The kernel's model path uses the shape control in the case `model_call_is_charged_to_its_task`, where the answer
comes from another model than the policy asks, one answer is refused and each holds a cached count; the ticket's
wrapper of `ModelAccess` that changes the served model is this control, so the test support holds no second one.
