# `serde` and `postcard` join `blake3` in the core
Area: Stored form

This replaces "`blake3` is the core's one dependency": the core's `[dependencies]` now hold `blake3`, `serde` and
`postcard`, each with its default features off. `serde` 1.0 (resolved 1.0.230, features `derive` and `alloc`) gives
every stored type but the eleven minted ids one derived, reviewed encoding (the minted ids' 16 bytes are written by
hand, as "Constrained types decode through their checks" records), since a hand-written encoder for eleven records
and their supporting types would take far more than a hundred lines. `postcard` 1.2 (resolved 1.2.0, feature
`alloc`) gives that encoding a published, stable wire format, version 1.1 of its specification, with no field names
and no map, so a body holds the field values alone in field order. `cargo tree -p tod-core -e normal,build` counts 6
crates under `serde` (`serde_core`, `serde_derive`, `proc-macro2`, `quote`, `syn`, `unicode-ident`) and 10 under
`postcard` (`cobs`, `thiserror`, `thiserror-impl`, and `serde` with its 6), so the core's graph grows by 11 crates,
from 9 to 20 on the aarch64 host; the graph across every target adds the same 11. `Cargo.lock` gains 13 package
versions: those 11, and `embedded-io` 0.4.0 and 0.6.1, which `postcard` names as optional dependencies behind
features this workspace leaves off, so the lock file records them and no target builds them. Each of the 13 is
licensed `MIT OR Apache-2.0` (`unicode-ident` adds `Unicode-3.0`), and `cargo deny check` under the campaign's
policy reports advisories, bans, licenses and sources ok. Neither crate reads a clock, a file or the network; the
core stays free of I/O.

`serde_json` 1.0 (resolved 1.0.157, default features off, feature `alloc`) is a dev-dependency of the core alone:
one test reads a `PortError` back in a format that tells a struct from a tuple, which a hand-written serializer
would take far more than a hundred lines to give. It adds 4 crates to the test graph (`serde_json`, `itoa`,
`memchr`, `zmij`), licensed `MIT OR Apache-2.0`, `Unlicense OR MIT` (`memchr`) and `MIT` (`zmij`), which
`cargo deny check` accepts; no build of the core outside its tests compiles them.
