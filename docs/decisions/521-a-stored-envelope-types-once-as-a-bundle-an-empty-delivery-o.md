# A stored envelope types once as a bundle, an empty delivery or neither
Area: Triage

Decisions B5, B14 and B25 of the specification in issue 517. `decode(payload: &[u8]) -> Typed` in
`crates/tod/src/triage/envelope.rs` types the bytes of a stored delivery. It is a function with no I/O. The sender's
envelope has the form that `219-the-four-endpoints-what-each-answer-promises-and-the-sender.md` gives. The module `triage`
reads four of its members: `v`, `feed`, `id` and `body`. The feed word of failure bundles is `dst`.

- **`Typed::Bundle`** is an envelope with `v` 1, the feed word `dst` compared whole, and a body that is an object with
  four members: `build`, a text of 1 to `MAX_BUILD_LEN` bytes; `seed`, a `u64`; `invariant`, a text of 1 to
  `MAX_INVARIANT_LEN` bytes; and `artifacts`, 0 to `MAX_ARTIFACTS` locators of 1 to `Locator::MAX_LEN` bytes each.
  The bounds are the failure-bundle port's own constants and the locator's.
- **`Typed::Empty`** is zero bytes, or a `dst` envelope whose body is `null`.
- **`Typed::Neither`** is everything else. An absent `body` is `Neither`. A member that `decode` reads and that stands
  twice, in the envelope or in the body, makes the payload `Neither`. An artifact past a bound makes the whole payload
  `Neither`, and no artifact is dropped.

**The seed** is a number token or a text of ASCII digits alone, and it is read as an integer. `18446744073709551615` is
taken in both forms. One more, `-1`, `300.0`, `3e2`, `" 300"` and `"+300"` are `Neither`. A seed above 2^53 read through
a float can name another failure, as 2^53 + 1 does. The reader of the seed refuses an array or an object at its first
byte, so a sender's nested value there is never built in memory.

**The reader** follows the three steps of the door's own reader: UTF-8, a first character past white space that is `{`,
then a derived struct. The function `object` is a copy of the door's private one in
`crates/tod/src/serve/endpoints/mod.rs`, which stands behind the service's features. The derived struct refuses a known
member that stands twice and ignores an unknown one. A JSON value type would keep the last of two equal members. A
derived struct also takes an array by position, so the body has a visitor that takes `null` or an object. `decode` reads
`v`, `feed` and `body` and never `id`: the route reads `id`.

**The body's member names are a working form.** No real bundle file has been read. A real file that differs changes this
reader and no port. Where such a change gives another triple for bytes that typed as a bundle before, it is a change of
the finding behind the first deployed store, by rule 2 of
`521-a-bundle-s-finding-is-an-id-of-its-build-seed-and-invariant.md`.

**Where an empty delivery can arise.** Through the door it is a `dst` envelope whose body is `null`. As zero bytes it is
the one input of a quiet case of the eval rig, or a delivery of a source other than the door, which refuses zero bytes.

**Why a module and no adapter of the port.** The trait `FailureBundles` reads a bundle by its key, and no code of the
package calls it. A reader of a stored event already holds the event's bytes, so an implementation of the trait over
stored events waits for its first caller. `AGENTS.md` asks for a crate of its own for a port's adapter, and `decode`
implements no port. It needs the core, `serde` and `serde_json`, which the package `tod` holds, so no manifest changes.

The unit tables beside `decode` hold the rows of case 3.3 of the specification's companion. They also hold a text of 0
bytes, the seed `"+300"`, a text that is given as it was sent, and an envelope in array form.
