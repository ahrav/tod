# The sentences of decision 71 that the command load ends
Area: Drills and loads

The command `load` turns false four passages, from three sentences, of
`71-the-binary-wires-four-in-memory-ports-beside-the-two-stores.md`; the second and the third passage share one
sentence, whose clause "the binary opens no listener" still holds. Each passage is quoted and ends here; the
landed file keeps its bytes.

- "`main` parses the command line, opens the two stores through `stores::open`, builds `Ports` over them with the
  core's in-memory clock, entropy, intake and destination, calls `operator::run` and converts its `Exit` once":
  `main` reads the line through `cli::line`, which routes it to one of two arms. An operator line takes the path
  that sentence names; a load line calls `load::run` and writes its line. `main` converts the one `Exit` of
  either arm once.
- "No command mints an id or opens the spool": `load concurrent` mints the ids of the service's set-up and of its
  worker from the host's clock and entropy and appends to the spool of the root it set up. `load burst` makes a
  spool of its own in its run directory and mints its ids from a fixed origin and seeded draws, `load recovery`
  mints its ids from its ports' clock and entropy, and `load growth` mints the scope ids of its stores. The four
  operator commands still draw no entropy, read no worker clock and open no spool, and the binary opens no
  listener.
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
lease", by the lead's ruling on this ticket: the sentence is true of the type the function takes. `operator::run`
takes a `cli::Command`, which holds the four operator commands alone, and none of them claims a lease;
`load recovery` and `load concurrent` claim leases and never reach `operator::run`. A load is a
`cli::Line::Load`. The burst and recovery drivers and the worker of `load concurrent` hold worker ids of their
own; the footprint's run builds no kernel; and the step function's reader kernel holds the same fixed id value
that `operator::run` mints and, inside `Stepper::step`, reads the store's scope row alone.
