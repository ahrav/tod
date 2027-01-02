# A submit port's acceptance history is one adapter value's
Area: Ports

The repeat rule of `Submitted` holds within the acceptance history of one adapter value, for each of the three
submit ports: the runner, model access and the sandbox. A second value of the same adapter starts with no
accepted id, so a first submission there answers `New` even for an id that another value accepted, and a caller
that moved to a fresh value or a fresh backend keeps the outcome of its earlier call unknown. The earlier text
said "one adapter's acceptance history" and left open whether that meant a value or a type.

The helper `submits_once` sees one `submit` closure, so it cannot check the reach on its own: each port's case
runs the suite again under the same `run` on a second value, and every first submission answers `New`. The
runner's case gains that call here; the sandbox's and the model port's cases already hold it.

The helper holds four rules that the submit suite owes every adapter, beside its rounds of repeats:

1. Order: the first submissions take the draws 1, 3 and 2, low, high and middle, which fails a dedupe by the
   lowest or highest accepted id.
2. Time part: two ids of one draw, minted at 0 ms and at 1 ms, each answer `New`, which fails a key cut to the
   id's low bits.
3. Overlap: eight threads, released from one `std::sync::Barrier`, submit one fresh id, and exactly one answers
   `New` and seven `Duplicate`. The rule is a private function of its own, so a unit case runs it alone over an
   adapter that checks an id and inserts it under two locks; that case is the rule's one deterministic check,
   since through the trait alone a wrong adapter fails it by chance. The id is the draw 0 at time 0, below
   every id the helper accepted before it, so on a fresh adapter value an adapter that answers `Duplicate`
   below its lowest accepted id fails here; a unit case runs the helper over such an adapter and observes the
   overlap rule's failure. The first three draws exercise the interior of the accepted range, and this id its
   lower edge. No committed control observes the removal of the barrier's wait while the start gate of
   `released_together` stays: in a deletion run with the wait taken out, the 525 cases of the core's package
   passed once and the runner's 30 cases passed 50 of 50 runs, and an adapter of two locks with no hold point
   failed the rule in 0 to 6 of 2,000 trials where it failed in 29 to 51 with the wait (three runs each on one
   aarch64 host of 32 cores), so the wait raises the chance that a wrong adapter's callers overlap and no case
   fails without it.
4. Reach: one adapter value, as above.

Unit cases also run rules 1 and 2 over an adapter that keeps a high watermark and one that keys an id by its
draw alone, and each fails the helper.

The helper's bounds become `submit: &(dyn Fn(CorrelationId, R) -> Result<Submitted, PortError> + Sync)` and
`R: Send + Sync`, so the eight threads share the closure, and the three public `conformance` functions keep
their parameters.
