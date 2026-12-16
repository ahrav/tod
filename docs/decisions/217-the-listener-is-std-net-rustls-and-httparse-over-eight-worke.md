# The listener is std::net, rustls and httparse over eight worker threads
Area: Listener and gate

The listener of `tod serve` stands in the adapter crate `tod-listener-https`, behind the default feature
`listener-https` of `tod`, as D7 and D9 of issue #209 have it. It binds one listening socket with `std::net`,
speaks TLS through `rustls`, and parses the request line and the headers of a head through `httparse`. Eight
worker threads each accept on that one socket; the crate holds no accept thread and no queue of its own. A
connection carries one request: the reader takes the head, the gate judges it, a body is read by its one
`Content-Length` alone, and every answer carries `Content-Length` and `Connection: close`. The crate depends
on no workspace crate, so the endpoints' code stands in `tod`.

The direct dependencies, each with default features off, measured with `cargo tree -e normal` against the
pull request's base and with `cargo deny check` under the kit's dependency policy:

- `rustls` 0.23 with the features `ring`, `std` and `tls12`: TLS for the listener. It adds 9 crates to the
  normal graph: `getrandom`, `once_cell`, `ring`, `rustls`, `rustls-pki-types`, `rustls-webpki`, `subtle`,
  `untrusted` and `zeroize`; `cfg-if` and `libc` stood in the graph already. Licenses: `Apache-2.0 OR ISC OR
  MIT`, `Apache-2.0 AND ISC` for `ring`, `ISC`, `BSD-3-Clause` for `subtle`, and `MIT OR Apache-2.0`.
- `httparse` 1.10 with the feature `std`: the request line and the headers. It adds 1 crate, under
  `MIT OR Apache-2.0`.
- `rcgen` 0.14 with the features `crypto`, `pem` and `ring`, a dev-dependency of the listener's crate and of
  `tod`: keys and certificates that the cases make in memory at run time. It adds 9 crates to the graph of
  dev-dependencies: `base64`, `deranged`, `num-conv`, `pem`, `powerfmt`, `rcgen`, `time`, `time-core` and
  `yasna`, each under `MIT OR Apache-2.0`, `pem` under `MIT`. The ticket's figure was 7 when first measured.
- `rustls` with the listener's features is also a dev-dependency of `tod`, for the cases' TLS client, and adds
  no crate.

`cargo deny check` reads advisories ok, bans ok, licenses ok and sources ok at the head of this change.

Weighed against the request loop of the workspace: an async runtime with an HTTP server crate costs sixteen
more crates for about 250 fewer lines of the workspace, so the loop stands in the workspace: the crate holds
550 lines of code after the formatter, blank lines and comments aside. What it leaves unsupported, each a matter of a later decision: a second request on one connection
(keep-alive), a body framed by chunks (`Transfer-Encoding` reads the refusal), and HTTP/2.
