# The two list files keep one form
Area: Ports

`crates/tod-core/src/ports/mod.rs` holds one line `pub mod <port_key>;` for each port and nothing else: no item
and no re-export. A port's items are named by their module path, as in
`tod_core::ports::record_store::RecordStore`, so the sealed test file's imports fix the paths at the seal and no
re-export list drifts from the modules. The lines stand in alphabetical order by module name, which is also the
order rustfmt keeps for adjacent `mod` lines, so the wiring's module takes its alphabetical place among the port
lines when it comes.

`crates/tod-core/tests/conformance.rs` holds one module `conformance`, which holds one module for each port, named
by its port key, in alphabetical order, each with the one case `in_memory`. It holds no shared helper, so each
port's case reads alone and the case's full name is `conformance::<port_key>::in_memory`, the prefix the grader
filters on. A later port ticket adds one line to the first file and one module to the second.
