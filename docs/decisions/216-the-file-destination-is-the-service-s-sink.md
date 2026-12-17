# The file destination is the service's sink
Area: File destination

The service's sink, `var/tod/data/sink.jsonl`, is the file destination as it stands: the set-up makes the file
empty with mode 0600 and syncs it with its directory, and every start opens it with `FileDestination::open`, with
no repair and no new constructor. The package `tod` takes `tod-destination-file` as an optional normal dependency
behind the default feature `destination-file`, beside the dev-dependency, so the binary's normal build compiles
the adapter.

This ends these sentences of `62-the-crate-tod-destination-file-weighed-against-a-mirror-and.md`, which keeps its
bytes:

- "the role \"the file destination for tests\"": the crate's role is the file destination, which is the service's
  sink and the destination of the wired tests. The crate's first doc line and its manifest's description say so.
- "the binary's normal build compiles no test adapter": the package's normal build compiles the file destination
  behind the default feature `destination-file`.
- "The wired test `crates/tod/tests/publisher.rs` is the one file that names it": `crates/tod/src/serve/setup.rs`
  names it too.

Its last sentence, "The feature and the normal dependency enter with the ticket that first names the adapter from
`src/`", is met by this ticket.
