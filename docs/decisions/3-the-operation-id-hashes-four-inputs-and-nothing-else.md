# The operation id hashes four inputs and nothing else
Area: Records

`OperationId::derive(compartment, serves, kind, destination)` in `crates/tod-core/src/records/operation.rs` is the
BLAKE3 digest of an encoding that starts with a version byte (1) and then holds each of the four inputs as its
length in 8 little-endian bytes followed by its bytes: the compartment as its scope id's 16 bytes, the task's
`serves` value as a tag byte (0 for `Goal`, 1 for `Finding`, followed by the subject id's 16 bytes), the effect
kind's text and the destination's text. The length prefixes keep the inputs apart, so `("ab", "c")` and
`("a", "bc")` give different ids, and the version byte lets a later encoding take new ids without colliding with
these. The payload, the worker, the run, the attempt, the clock and every random draw are never inputs, so one
logical action keeps one id across attempts, replacement workers and new wordings (I2).

Requests with equal inputs are one operation for as long as its record stands: a second request returns the
existing id, and while the operation is `Intended` a later request replaces its task, its scope and its payload in
one put under the version it read; from the dispatch mark on the three are fixed. A caller that means a second action
on the same destination names it with a distinct `EffectKind`. `Serves::Goal` carries no scope, as the
specification fixes it, so the tasks of every scope inside one compartment that serve the goal share one id for
each kind and destination; a child scope inside its parent's compartment shares one operation record and one
destination key with its parent, and dispatch still checks the authority of the task that the operation names.
`digest_follows_the_recorded_encoding` pins the derivation half of that rule: the `Goal` field is the tag byte 0 alone, and no
scope id enters the digest beside the compartment's. Whether goal actions should be
apart per scope is a question for the lead, since it needs a fifth input. A later encoding version lands only
with a cutover that keeps one id for each logical action: every existing operation keeps its stored id for
dispatch, lookup and delivery, and writers of the old version are drained or fenced before a writer of the new
one admits a new id, so neither concurrent first requests nor a rollback give one action two ids. A new version
gives every action a new id, and a resend under it would bypass the destination's dedupe.
