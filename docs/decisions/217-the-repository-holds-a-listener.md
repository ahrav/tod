# The repository holds a listener
Area: Listener and gate

From this change the repository holds one listener, in `crates/tod-listener-https`: one TLS socket bound to
loopback or a private IPv4 address, `127.0.0.1` while its gate holds no trust anchor, which the service's entry
starts. This entry ends each published sentence that says the repository holds none, quoted:

- Issue #53: "the repository holds no listener" and "This increment adds no listener, endpoint or datastore
  service".
- Issue #72: "The repository holds no listener, endpoint or container" and "the security policy's listener
  search finds nothing".
- Issue #84: "the repository holds no listener".

The security policy's listener search now finds the one bind call, `TcpListener::bind` in
`crates/tod-listener-https/src/server.rs`, which binds a loopback or private address alone, and the search of
#84's closing acceptance line for `std::net`, `std::os::unix::net` and `listen(` under every crate's `src/` finds
the listener's crate. The binary holds no word that starts the entry, so the sentence of
`71-the-binary-wires-four-in-memory-ports-beside-the-two-stores.md` that the binary opens no listener stands
until the change that gives the binary the word `serve`.
