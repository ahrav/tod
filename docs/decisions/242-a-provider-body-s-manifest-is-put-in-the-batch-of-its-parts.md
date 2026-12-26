# A provider body's manifest is put in the batch of its parts
Area: Kernel verbs

This narrows one sentence of `241-a-provider-body-is-stored-as-parts-of-8-192-bytes.md`: "**The manifest goes through
`request_blob`,** which reads each part back, checks it against its hash and compares the summed length." The parts are
read back and the lengths compared as before. The manifest's put no longer waits for that: it is the last payload of the
batch that holds the body's new parts. This adds to `242-a-body-s-new-parts-are-put-as-one-batch.md`. It is a trade: one
synced commit less a call, against another answer under two faults and a manifest that no entry may name.

It also narrows one sentence of `241-provider-call-is-a-second-caller-of-the-model-access-port.md`: "The landed
`run_entry`, `reserve_placed`, `request_blob` and `Turn::admit` serve both verbs." `request_blob` now serves `model_call`
alone. The other three still serve both verbs, and `provider_call` reads every part back through `check_parts` ahead of
the commit of its `request` entry.

- **The order.** The parts and the manifest in one batch, then the read-back of every part, then the check that the
  store answered the kernel's own hash for the manifest, then the commit of the `request` entry, then the send.
- **What it saves.** One synced commit a call on the local blob store in its full mode.
- **Why the manifest stands last.** A failed batch leaves open which payloads it stored, and the port's default body
  stops at the first failed put. With the manifest last, that body stores it only behind every part.
- **The one answer that changes.** A call in which the batch fails and a read of a part would fail as well answers the
  batch's error. It answered the read's error where the manifest's put was the one that failed. With one fault in a call
  every answer is as before, and the relay answers `Invalid` for both.
- **A manifest that no entry names.** Behind a failed read-back the manifest stands as a blob. The entry's commit stays
  behind the read-back, so an entry still names only a manifest whose parts were read and found equal.
- **No path takes a present manifest as proof of its parts.** The kernel reads a manifest in `last_request` and in
  `rebuild_entry`, and both take its hash from a committed `request` entry. The stores hold it as a payload like any
  other.
