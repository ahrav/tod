# Four crates, each with its layer
Area: Workspace

The root is a virtual workspace with `members = ["crates/*"]`, resolver 3 and edition 2024, which each crate
takes from `[workspace.package]`, and `Cargo.lock` is committed. It holds four crates and no more, each with
`publish = false` and its layer as `layer` under `[package.metadata.tod]`:

| Crate | Layer | Role, filled by later tickets |
|---|---|---|
| `crates/tod-core` | `core` | record types, supporting types, port traits with their in-memory adapters and conformance suites, the invariants as pure functions |
| `crates/tod-kernel` | `core` | the kernel verbs over the core's ports |
| `crates/tod-sim` | `tool` | the deterministic simulation rig |
| `crates/tod` | `bin` | the `tod` binary and the bench targets of the six measures |

The grader and the measures find each role by its directory name, so exactly one directory name contains `core`,
one `kernel` and one `sim`. The kernel sits in the `core` layer because it does no I/O of its own: it reaches
time, randomness and storage through the core's ports, and the `core` layer is a peer layer, so the kernel may
depend on the core. A real adapter gets a crate of its own in the `adapter` layer when it is built. The three
libraries start empty and with no dependency, since `cargo machete` fails a declared dependency that no source
file uses.
