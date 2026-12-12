# serde_json is a dev-dependency of tod and tod-destination-file
Area: Workspace

`serde_json`, already a checked dev-dependency of `tod-core` and `tod-sim`, becomes a dev-dependency of the
package `tod` and of `tod-destination-file`, declared as the core declares it: version 1.0, default features off,
`alloc` on. The tests parse each line of the file destination with it, as the grader parses them, and never with
the adapter's own code. The lock file gains no entry for it, since the same crate with the same features already
stands there. Non-test code writes its JSON by hand.
