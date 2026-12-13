# tod-runner-child takes tod-kernel as a dev-dependency
Area: Workspace

This adds to unit U9's entry on the child-process runner's crate. `crates/tod-runner-child/Cargo.toml` gains `[dev-dependencies]` with `tod-kernel = { path = "../tod-kernel" }`, and `Cargo.lock` gains that one edge and no external crate.

The reason: the wired acceptance cases step the kernel's worker over `ChildRunner`, whose peer is the crate's own test binary. Dev dependencies stand outside the layer check, so an adapter's tests reach the kernel while the adapter's library depends on the core alone.
