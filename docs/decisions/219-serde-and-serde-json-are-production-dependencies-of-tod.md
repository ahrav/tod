# serde and serde_json are production dependencies of tod
Area: Service

This entry replaces `62-serde-json-is-a-dev-dependency-of-tod-and-tod-destination-fi.md`, titled "serde_json is a
dev-dependency of tod and tod-destination-file", for the package `tod`, and it ends the sentence of
`218-the-reader-reads-the-client-s-answer-through-serde-json.md`, which ended that file's last sentence, quoted:
"Non-test code of the package `tod` and of `tod-destination-file` still writes its JSON by hand, and the rest of
that entry stands." From this change the endpoints of the package `tod` read a request's body through a derived
reader, which refuses a repeated member of `v`, `feed` and `id`, and write the operator's answer and the health
document through `serde_json`; `tod-destination-file` still writes its JSON by hand.

`serde` with `derive` and `alloc`, and `serde_json` with default features off and `alloc` on, declared as the core
declares them, are normal dependencies of `tod`, and `serde_json`'s line moves from the dev-dependencies to the
dependencies. Both stand in the normal graph of `tod` through the core and the reader since PR4, so the lock file
gains no package and `cargo tree -e normal` adds no crate.
