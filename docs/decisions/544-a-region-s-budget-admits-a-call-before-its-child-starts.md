# A region's budget admits a call before its child starts
Area: Model access adapter

Ticket 544. `crates/tod-model-cli/src/budget.rs` holds the adapter's budget a region. `forward` and `call` ask it
behind the spent id, the check of the body and the check of the model's and the regions' forms, and ahead of the
exchange. A call that fits no region starts no child.

**What this ends.** These sentences of ticket 543's entries.

- `543-a-forwarded-body-is-checked-against-a-closed-form.md`: "One exchange goes to the first of the given regions with
  the request's `model` and the body's bytes as received." The exchange now goes to the region that the budget admits.
  The rest of the sentence stands.
- `543-an-answer-costs-at-most-its-quote-and-each-ending-has-a-clas.md`: "`regions` holds the service's regions in
  order, and an exchange goes to the first." The order now breaks a tie.
- The same entry: "`ModelCli::new(values, client)` takes a boxed client, so the adapter has no type parameter." It now
  takes the budget's clock as well.
- The same entry: "Four given values, none a secret." `Values` now holds six, none a secret.
- The same entry: "A refusal ahead of the exchange (a spent id, a body outside the form, a prompt that is no text, no
  region) is `Invalid`." The four named refusals stay `Invalid`. Three more stand there as `Invalid`: a model outside
  its form, a given region outside its form, and a call above a region's whole budget. A full budget is refused there
  too, as `Overloaded`.
- The same entry: "One region serves. The regions behind the first are held for the adapter's second ticket." Each
  given region now serves.
- The same entry: "Each case runs over a scripted client." Cases now also run over a child that plays the client.

**The invariant.** For each region and each instant, the units of the calls that one adapter value started toward that
region inside the window that ends at that instant sum to at most the budget. A call counts as started at the reading
that records it. The child starts a moment later, on the same thread.

**The given values.** `Values` gains `budget`, the units that one region admits inside one window, and `window_ms`, in
milliseconds. The window is a `NonZeroU64`, since a window of 0 drops each record at once and bounds nothing. A budget
of 0 admits no body that `forward` can send. `ModelCli::new` takes the clock. No source file holds a figure for either
value.

**A call's units** are the sizes of its quote: its length, `framing` and its output limit, saturating. An assumption
stands behind them: at a request's start the service deducts the sum of its input tokens and its output limit. The
units bound that sum from above where a token covers at least one byte and `framing` holds what the service counts
beyond. Ticket 543's entry on the form states both as assumptions, with the evidence against the first. A host run reads
them.

**A region of a wrong form refuses every call.** The adapter judges the whole given list ahead of the budget. While one
region of it is outside its form, each call is `Invalid`: the budget is not asked, nothing is recorded, no child starts
and the correlation id stays spent. `544-a-model-call-starts-the-platform-s-client-as-one-child.md` gives the form and
its reasons.

**The admission,** under the budget's one lock:

1. The clock is read.
2. Each record leaves whose time plus the window is at or before that reading.
3. The region with the most room is taken, the first of the given order among equals. With no region given the call is
   `Invalid`, as before.
4. Units above one region's whole budget are `Invalid`. Such a call can never be sent, and
   `80-the-model-access-port-after-its-first-caller.md` says: "A request that the adapter rejects permanently before it
   leaves, such as one it can never send, is `Invalid`".
5. Units above the region's room are `Overloaded`: nothing is recorded, no child starts, and the call charges zero. The
   correlation id stays spent, so a later attempt takes a fresh id.
6. Otherwise the call is recorded at that reading with its units.

The lock is released before the exchange, so calls to the service overlap. Two calls that ask at the same time are
admitted one after the other, and the second sees the first one's record.

A record is never lowered to the usage that an answer measures, and it leaves by time alone. So a call that ended early
or was refused by the service keeps its units until its window has passed.

Room is counted by a region's name, so a region that stands twice in the given list has one budget. The form of a
region's name keeps out the `fips` names, by which the client reaches the same region under a second name.

**Limits.**

- The budget is one adapter value's, so one process's. The spend of several hosts adds up, and a restart empties the
  window: a region can then take one more budget inside one window.
- The service counts at the request, which comes later than the record by the child's start, the client's own start and
  its connect. Where that delay is at most one window, the requests inside one window can hold up to two budgets, and a
  longer delay can bring more. A window longer by the greatest delay takes that back. The deadline bounds the client's
  part of it.
- The service counts output at a model's own rate. The caller's figure for the budget allows for that.
- The window is as good as the given clock. Under a wall clock a step forward empties the window early, and a region can
  then take more than one budget inside one window of the service. Behind a step back the clock of `tod-host-os` stands
  still until the wall clock has caught up, so records stay longer and a full region refuses for longer.
- The same figure holds for each region, and all models share a region's budget.
- An admission walks each record of the window. A forwarded body has at least one unit, so the budget bounds their
  count. A `call` with an empty prompt, a limit of 0 and a `framing` of 0 has no unit and passes every budget. The
  configured service never uses `call`.
- `Overloaded` reads the same for a full budget here and for a service that is not ready. The fault's detail, "no region
  has room for the call", tells them apart to the port's caller alone. Tod's trace stores the class and no detail, and
  the adapter keeps no count, so neither shows how many calls the budget refused.
- The budget bounds the units admitted in a window and keeps no count of attempts in flight. A call that outlasts its
  window loses its record while its child still runs, and a new call can take that room. The attempts in flight are the
  callers inside `call` and `forward`, and each holds its caller's thread, one client process and up to three threads.
  The ticket that constructs the adapter sets any limit on callers at the same time.
