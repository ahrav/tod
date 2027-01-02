# The binary wires four in-memory ports beside the two stores
Area: Operator commands

`main` parses the command line, opens the two stores through `stores::open`, builds `Ports` over them with the core's
in-memory clock, entropy, intake and destination, calls `operator::run` and converts its `Exit` once. `run` builds the
one `Kernel` from a clone of the ports with one fixed worker id and hands the record store and the blob store to
`pause` and `resume`; output goes through `io::Write`. The four in-memory ports stand where no command calls a port:
a test over counting wrappers shows that `status`, `pause`, `resume` and `cancel` call none of the four. No command
mints an id or opens the spool, the binary opens no listener, and a store's path comes from the command line alone.

The `tod` binary target and the test `acceptance_p8` require the two store features of the package; the modules
`cli`, `operator` and `render` build without them. The package `tod` takes `tod-kernel` as a dependency in place of a
dev-dependency, and the lock file gains no crate.
