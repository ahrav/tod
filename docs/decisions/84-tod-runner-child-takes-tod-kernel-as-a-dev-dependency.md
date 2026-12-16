# tod-runner-child takes tod-kernel as a dev-dependency
Area: Workspace

This replaces one clause of `83-tod-runner-child-joins-the-workspace-nine-crates.md`, that the crate has no dev-dependency, and adds to that entry on the child-process runner's crate. `crates/tod-runner-child/Cargo.toml` gains `[dev-dependencies]` with `tod-kernel = { path = "../tod-kernel" }`, and `Cargo.lock` gains that edge and no external crate. The lock file's other new edge, of `tod` on `tod-runner-child`, is the descriptor check's (`84-the-child-process-runner-is-built-behind-a-descriptor-check.md`).

The reason: the wired acceptance cases step the kernel's worker over `ChildRunner`, whose peer is the crate's own test binary. Dev dependencies stand outside the layer check, so an adapter's tests reach the kernel while the adapter's library depends on the core alone.
