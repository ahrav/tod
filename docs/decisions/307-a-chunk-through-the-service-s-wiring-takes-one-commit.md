# A chunk through the service's wiring takes one commit
Area: Service

This narrows two sentences of `226-a-chunk-s-new-payloads-are-stored-by-one-batch-put.md`, which keeps its
bytes. That entry states: "Its cost: a store behind a wrapper that has no override, or an adapter with no
override, stays at one sync a payload with every test green." Under "The limits of its evidence" it lists among
what no check observes "that a wiring hands the kernel a store whose batch reaches the override, which the
trace's 88 payload commits show for the bench's wiring alone".

For the service's wiring both now have a case. The case
`a_chunk_is_one_commit_through_the_wiring_and_one_a_payload_through_the_ports_default`, in the module
`a_chunk_through_the_wiring_reaches_the_file_adapters_batch` of `crates/tod/tests/serve.rs`, runs one
`stepper.step()` over a chunk of 30 new payloads through the `Ports` that `wire::service_ports` builds, and
counts 1 commit of the compartment's file through the engine's commit hook on a connection that a second
`FsBlobStore` handle adopts. Through the same `Ports` with the blob store behind `PutByPut`, a wrapper that
takes the port's default `put_batch`, the step counts 30. A wrapper with no override in `wire::service_ports`,
or a chunk step of the kernel that calls `put` once a payload, turns the case red.

The case observes `wire::service_ports` and the step alone. Every other wiring, the entry's lines between
`wire::service_ports` and `Stepper::new`, and the count of sync calls stay as entry 226 states them.

This file also corrects one clause of `226-a-chunk-s-new-payloads-are-stored-by-one-batch-put.md`, which keeps
its bytes. Under "The burst pair's readings and the terms that remain" that entry states: "`62e00f98` is the
last head whose code lines equal this change's final head's". The clause predates `71aa9519`, since which
`crates/tod-blob-fs/src/write.rs` differs from `62e00f98` by six added and four removed lines. The entry's
figures are the measure gate's reading of `62e00f98`, and the reading of that change's final head `e6753b4b`
stands in the description of pull request 237.

The reason: a later change to what an entry records is a new file that names it, and the lead's ruling on
ticket 307 puts this file into that ticket's change.
