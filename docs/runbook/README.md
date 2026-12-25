# Runbook

The procedures that an operator follows by hand on a host that runs the service of the package `tod`. One file holds
one procedure:

- `a-start-refused-by-the-word-rows.md`: a start or `tod status` is refused because the record store's main file and
  its log are not of one life.
- `the-replacement-word.md`: `tod replace-spool` ends at status 1 or 3, or leaves a name `spool-next-<ms>`.

A procedure holds, in this order: its state as an operator sees it, with the status and the line; one command that
sets `data`, the name that every later command uses; the steps, each with its command, its good end and what its other
ends mean; and "What was measured". A place such as `HostFns::read_pairs`, `crates/tod/src/serve/host.rs` names the
code that a sentence was read in.

`<unit>` is the name of the service's unit under `systemd`, and *status* is the exit status of a command, which
`echo $?` prints directly behind it. Run every command on the root as the user that the service runs as: a start,
`tod status` and `tod replace-spool` refuse a data directory of another user (`kept`,
`crates/tod/src/serve/setup.rs`). Run the `tod` that the unit starts. *Stop* means: run no further command, start
nothing, remove nothing, and hand the command, its status and its lines to whoever keeps the service.

The word `serve` enters the binary with ticket 223. The lines of a start are those of `serve::entry`,
`crates/tod/src/serve.rs`, which that word calls.
