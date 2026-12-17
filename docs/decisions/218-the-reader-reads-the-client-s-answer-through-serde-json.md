# The reader reads the client's answer through serde_json
Area: Listener and gate

This entry ends the last sentence of `62-serde-json-is-a-dev-dependency-of-tod-and-tod-destination-fi.md`,
quoted: "Non-test code writes its JSON by hand." From this change the reader of referenced values, non-test code of
the crate `tod-reference-reader`, reads the client's answer through `serde_json`, a normal dependency of that
crate, declared as the core declares it: version 1.0, default features off, `alloc` on. Non-test code of the
package `tod` and of `tod-destination-file` still writes its JSON by hand, and the rest of that entry stands.
The decision file of PR5 on the dependencies of `tod` names this entry.
