# tod-front joins the workspace; fifteen crates
Area: Workspace

This entry replaces the crate count of `543-tod-model-cli-joins-the-workspace-fourteen-crates.md` on the count
alone. Its sentence, quoted whole:

> This entry replaces the crate count of `218-tod-reference-reader-joins-the-workspace-thirteen-crates.md`, "the
> workspace holds thirteen crates", on the count alone: the workspace holds fourteen crates, `tod`, `tod-blob-fs`,
> `tod-core`, `tod-destination-file`, `tod-host-os`, `tod-intake-spool`, `tod-kernel`, `tod-listener-https`,
> `tod-model-cli`, `tod-reference-reader`, `tod-runner-child`, `tod-sim`, `tod-store-sqlite` and `xtask`, as the layer
> check counts them.

The workspace holds fifteen crates, those fourteen and `tod-front`, as the layer check counts them. Every other line
of the replaced entry stands. The workspace's member pattern `crates/*` takes the crate in.

`crates/tod-front` joins the table of "Four crates, each with its layer" with layer `bin`, `publish = false`, and the
role of the managed front's function. It implements no port, so it is no adapter. It is shipped and stands on every
caller's path, so it is no tool. It depends on no crate of the workspace, no crate depends on it, and nothing in the
repository starts it. The words `tod-front operator` that the operator's call hands the platform's client
(`381-a-command-on-a-held-root-goes-through-the-named-front.md`) name that client's model of the front's API and not this
binary. It forbids unsafe code and stores nothing. An archive's file name and build profile belong to
the build of that archive, so the crate holds no profile and no lock of its own.

Its direct dependencies, each with default features off and each on the line that a manifest of the workspace already
holds, counted with `cargo tree -e normal,build` and checked with `cargo deny check` under the kit's policy:

| Dependency | Its one reason | Packages behind it | License | The workspace |
|---|---|---|---|---|
| `rustls` 0.23.49 with `ring`, `std`, `tls12` | the TLS client toward the host | 13: 10 at run time, 3 at build time | Apache-2.0 OR ISC OR MIT | the listener's line |
| `httparse` 1.10.1 with `std` | reads an answer's head | 0 | MIT OR Apache-2.0 | the listener's line |
| `serde_json` 1.0 with `alloc` | reads the gateway's event and the parameter reader's answer, writes the answer's form | 4 | MIT OR Apache-2.0 | the line of five manifests |
| dev: `rcgen` 0.14 with `crypto`, `pem`, `ring` | makes the certificates of the cases | none in the built program | MIT OR Apache-2.0 | the listener's dev-dependency |

The lock file gains the crate's own entry and no other package. The listener's case
`each_manifest_names_ring_alone_and_the_built_listener_installs_it` counts the manifests that name `rustls`: it read two
and now reads three. Issue #548 admits no change of a landed case, and this one figure stands by the lead's ruling on
request `548-provider-case`. Every other line of the case stands, and its check of each manifest reads the new one too.

**The decoder of an encoded body stands in the crate.** The gateway marks a body that it encoded, and the function
decodes it with one function, `decoded`: the standard alphabet of RFC 4648 with padding, whole or refused. It was
weighed against the crate `base64`, which the measured source takes at 0.22 for that one call. No manifest of the
workspace names `base64`, and the lock holds it at 0.23.1 behind the dev-dependency `rcgen`. At 0.22 the lock would
gain a second version, and at 0.23 the program would gain a direct dependency for a need of about thirty lines, where
the workspace writes a need under about a hundred lines itself.
