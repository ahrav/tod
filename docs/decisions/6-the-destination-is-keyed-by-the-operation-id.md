# The destination is keyed by the operation id
Area: Ports

`Destination`, in `crates/tod-core/src/ports/destination.rs`, has `deliver(&Operation, payload)`, which returns
the write's `Receipt`, and `lookup(&Operation)`, which returns the receipt of the write held under the
operation's id or `None`. Both key on `Operation.id`, the digest of what the action is and where it goes, so a
resend after a crash, a lost response or a takeover lands on the same key as the first send: a destination holds
at most one write for each id, and a second delivery returns the first write's receipt (I2). `lookup` lets a
successor learn whether a write landed before it sends again, from the operation record alone. `deliver`
receives the whole record so that an adapter reads the destination's name and the id together. The caller
supplies an `operation.id` that `OperationId::derive` built for `operation.destination`, and the `payload` that
`operation.payload_hash` names; `Operation::new` takes the id and the destination apart and checks neither
pairing, and the in-memory adapter reads no hash. The in-memory adapter holds one write for an id across all
destinations and panics at a `deliver` or `lookup` whose record names another destination than the one that holds
the id's write, so a broken pairing stops the test at its cause and never returns another destination's receipt;
it cannot check the derivation of an id it holds no write for. The one-write rule binds `deliver` calls for one id that
overlap, too. A `deliver` that returns `OutcomeUnknown` may or may not have left a write; `lookup` tells which,
and an operation stored `Unknown` takes no further send (decision 8 of the specification).

`InMemoryDestination` serves every `DestinationId`: it keeps the first write for each id with its payload bytes
and its receipt, and names the `n`-th write it holds `receipt-<n>`, so a receipt depends only on the writes held,
and never on a clock or on entropy. `lose_next_response()` and `drop_next_request()` each arm one shot that the
next `deliver` call consumes, both together when both are armed. A lost response keeps the write; a dropped
request keeps nothing and wins over a lost response armed beside it. Both return the same error, kind
`OutcomeUnknown` with one detail, so the kernel cannot tell them apart, and `lookup` is never affected.
`sends(destination)` lists the operation id of every `deliver` call to that destination in call order, lost and
dropped ones included, and no `lookup`; `writes(destination)` lists the `Write` values it holds, one for each id,
in the order they landed, each read through `operation_id()`, `payload()` and `receipt()`. The adapter models no
failed lookup, definite refusal or double delivery. The suite, `conformance(destination, to, payloads, observe,
run)`, delivers the caller's two distinct payloads to the caller's destination `to`, valid there, under ids it
derives from `run`: three ids of one task that differ by effect kind, each operation in state `Dispatched` and
carrying the hash of the bytes it delivers, and a retry of the first id under another task and the second
payload. `observe` reads the payloads the destination itself holds for an id, outside the trait, so the suite
sees a second write that a receipt alone would hide. It asserts the port's rules: one key delivered twice holds
one write, the first payload, and one receipt; lookup finds it, from any record with its id, before the retry
and in state `Unknown`; an unsent key is absent, another key of the same task included; and a second key holds
its own write and leaves the first. Two writes may carry equal receipts, so the suite compares no receipts across
ids. It runs its calls in sequence and proves nothing about overlapping ones. A lost response needs the in-memory
control, so the core's case asserts that it still holds the write, with the dropped request, both shots at once,
a shot on an id that already holds a write, a redelivery with other bytes, `lookup` with a shot armed, the held
writes right after each faulted call, the numbered receipts, and the two lists.
