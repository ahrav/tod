# `blake3` is the core's one dependency
Area: Records

`blake3` 1.8 (resolved 1.8.9) enters the core's `[dependencies]` with its default features off, to give the
content hash and the operation id one published, fast and well-tested digest; writing BLAKE3 in the workspace would
take far more than a hundred lines. `cargo tree -p tod-core -e normal,build` counts 7 crates under it on the aarch64
host (`arrayvec`, `cfg-if`, `constant_time_eq`, and the build dependencies `cc`, `find-msvc-tools`, `shlex`,
`rustversion`), and 8 on the x86 and x86_64 targets, where `cpufeatures` joins. The lock graph across every target
counts 9: it also holds `libc`, which no target selects on this path. Each is licensed
MIT, Apache-2.0 or CC0-1.0 among its choices (`blake3` itself is CC0-1.0 OR Apache-2.0 OR Apache-2.0 WITH
LLVM-exception), and `cargo deny check` under the campaign's policy reports advisories, bans, licenses and
sources ok. With default features off the crate builds without `std`; on aarch64 its build script compiles
NEON C code, so the build host needs a C compiler, which the first green gate run on the host shows (OQ4).
