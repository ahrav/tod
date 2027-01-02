# The core forbids unsafe code
Area: Records

`crates/tod-core/src/lib.rs` carries `#![forbid(unsafe_code)]`. The core holds pure value types and functions,
so no part of it needs `unsafe`, and the attribute keeps it that way. It covers the code compiled as part of
`tod-core` alone: `blake3` and its native build keep their own `unsafe` code and checks, and the integration test
`crates/tod-core/tests/rebuild_reservation.rs`, a crate of its own, holds a test allocator with `unsafe` code,
recorded in the trace entry's "The reservation test binary holds unsafe code of its own". `tod-kernel`, the other
crate of the core layer, takes the same attribute with its first code.
