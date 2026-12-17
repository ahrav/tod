# ring is the TLS provider and nothing else
Area: Listener and gate

`ring` is the cryptographic provider of the listener's TLS and holds no other role in the workspace (D8 of issue
#209). No production code names it: the listener builds its settings with `ServerConfig::builder()`, which takes
the process-default provider that the features of the whole build select, and every crate of the workspace that
names `rustls` enables its feature `ring` alone, so that provider is `ring`. Where a build enables a second
provider feature of `rustls`, its `aws_lc_rs` among them, the library finds no process-default provider and
`Listener::new` panics, which the workspace's listener cases turn red at once; such a dependency is a trigger for
the change below. A provider that the process installs as its default before the listener starts takes the place
of `ring` at that call; no code of the workspace installs one, and a call of `install_default` is a trigger for
the change below too. The cases' TLS clients name `ring`'s provider in test code.

`rustls` 0.23.49 marks `ServerConfig::builder` as deprecated in favour of `builder_with_provider`, and marks
`rustls::crypto::ring::default_provider` as deprecated too, for its lack of post-quantum key exchange. The
listener's call holds the one recorded expectation of that warning, an `#[expect(deprecated, reason = ...)]` on
the statement that calls `ServerConfig::builder`, so a later release that ends the deprecation fails the build at
that line and the expectation goes with it. The cases' clients hold the same expectation at their own call.

A change of provider takes a decision file that replaces this one. What would bring it: an advisory against
`ring` that `cargo deny check` reports; a platform rule that requires a validated cryptographic module; a front
whose TLS asks for a key exchange that `ring` lacks, such as a post-quantum hybrid. The change then names the
provider at the one call, through `builder_with_provider`, and states the provider's added crates and checks.
