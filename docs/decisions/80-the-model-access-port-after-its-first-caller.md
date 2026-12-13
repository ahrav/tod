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
4. **The suite's new steps.** `conformance_calls` keeps its three ids. It submits under each of them, two after
   `call` spent them and one before `call` sends it, and each submit answers `New` (rule 4: `submit` and `call`
   keep separate histories). It sends the first request once with no breakpoint and once with offsets that pass the
   prompt and fall, and each is answered within its quote (rule 2), which holds an adapter to serving such a request
   as data.
5. **The flawed adapters.** The unit test `the_call_suite_fails_each_flawed_adapter` runs the suite over an adapter
   that treats every id at or above its lowest spent id as spent, which the third id fails; over one that shares
   its spent ids with `submit`; and over two that refuse a request with no breakpoint or with offsets out of shape.
   The sentence of that entry on the unit test thus reads: an adapter that keys spent calls by request, treats every
   id up to its highest or from its lowest spent id as spent, forgets an id after one `Invalid`, shares the ids of
   `submit` or refuses a request whose offsets are out of shape fails a single run.

The kernel's model path uses the shape control in the case `model_call_is_charged_to_its_task`, where the answer
comes from another model than the policy asks, one answer is refused and each holds a cached count; the ticket's
wrapper of `ModelAccess` that changes the served model is this control, so the test support holds no second one.
