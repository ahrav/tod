# The reader is no adapter of the core's Secrets port in this increment
Area: Listener and gate

The core holds a provisional port, `Secrets` in `crates/tod-core/src/ports/secrets.rs`, whose `get(scope, name)`
reads a named secret of a scope. The reader of referenced values is no adapter of it in this increment, for three
reasons. The listener's key and its two certificates are values of the deployment and belong to no scope. The
port's suite asks for names per scope, which the platform's secret store does not have. And the port's `Secret`
is cloneable and not zeroed on release, while the reader's buffer is bounded and zeroed.

The reader's crate therefore names no port trait, and `tod` implements none. The port returns with the reference
that the service's `--secret` option names, whose reading a later change builds.
