# The sentences of decision 71 that the command load ends
Area: Drills and loads

The command `load` turns false three sentences of `71-the-binary-wires-four-in-memory-ports-beside-the-two-stores.md`.
Each is quoted and ends here; the landed file keeps its bytes.

- "No command mints an id or opens the spool": `load concurrent` mints the ids of the service's set-up and of its
  worker from the host's clock and entropy and appends to the spool of the root it set up. The four operator
  commands still mint no id and open no spool, and the binary opens no listener.
- "a store's path comes from the command line alone": an operator command's stores stand at the root its command
  line names, and a load's stores stand under the directory that `load::within` makes under `TMPDIR` or
  `/var/tmp`, which `220-a-load-s-directory-under-tmpdir-or-var-tmp.md` states.
- "The `tod` binary target and the test `acceptance_p8` require the two store features of the package": the binary
  target requires `intake-spool`, `host-os` and `destination-file`, the features of the burst driver and of the
  service's set-up, and `intake-spool` turns on both store features. The test `acceptance_p8`, which starts the
  built binary, and the new test `load` require the same three. The manifest test of `crates/tod/src/lib.rs`
  reads the bench tables' lists by their text, which none of the three lists matches, so the comment of the
  manifest that kept the two store features in the other order leaves with them. The modules `cli`, `operator`,
  `render` and the part of `load` that no feature gates build without the store features.

The rustdoc of `operator::run` keeps its sentence "The fixed worker id is enough because no command claims a
lease": `operator::run` takes a `cli::Command`, which holds the four operator commands alone, and none of them
claims a lease. A load is a `cli::Line::Load` and never reaches `operator::run`; the drivers and the worker of the
loads mint worker ids of their own.
