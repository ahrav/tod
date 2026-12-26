# A stored envelope types once as a bundle, an empty delivery or neither
Area: Triage

Decisions B5, B14 and B25 of the specification in issue 517. `decode(payload: &[u8]) -> Typed` in
`crates/tod/src/triage/envelope.rs` types the bytes of a stored delivery. It is a function with no I/O. A sender writes
the envelope `{"v":1,"feed":"<word>","id":"<key>","body":...}`, and the feed word of failure bundles is `dst`.

- **`Typed::Bundle`** is an envelope with `v` 1, the feed word `dst` compared whole, and a body that is an object with
  four members: `build`, a text of 1 to `MAX_BUILD_LEN` bytes; `seed`, a `u64`; `invariant`, a text of 1 to
  `MAX_INVARIANT_LEN` bytes; and `artifacts`, 0 to `MAX_ARTIFACTS` locators of at most `Locator::MAX_LEN` bytes each.
  The bounds are the failure-bundle port's own constants and the locator's.
- **`Typed::Empty`** is zero bytes, or a `dst` envelope whose body is `null`.
- **`Typed::Neither`** is everything else. An absent `body` is `Neither`. A known member that stands twice, in the
  envelope or in the body, is `Neither`. An artifact past a bound makes the whole payload `Neither`, and no artifact is
  dropped.

**The seed** is a number token or a text of ASCII digits alone, and it is read as an integer. `18446744073709551615` is
taken in both forms. One more, `-1`, `300.0`, `3e2` and `" 300"` are `Neither`. A seed above 2^53 read through a float
would name another failure.

**The reader** follows the three steps of the door's own reader: UTF-8, a first character past white space that is `{`,
then a derived struct. The derived struct refuses a known member that stands twice and ignores an unknown one. A JSON
value type would keep the last of two equal members. A derived struct also takes an array by position, so the body has a
visitor that takes `null` or an object. `decode` reads `v`, `feed` and `body` and never `id`: the route reads `id`.

**The body's member names are a working form.** No real bundle file has been read. A real file that differs changes this
reader and no port. Behind the first deployed store such a change is a change of the finding, by rule 2 of
`521-a-bundle-s-finding-is-an-id-of-its-build-seed-and-invariant.md`.

**Where an empty delivery can arise.** Through the door it is a `dst` envelope whose body is `null`. As zero bytes it is
the one input of a quiet case of the eval rig, or a delivery of a source other than the door, which refuses zero bytes.

**Why a module and no adapter of the port.** The trait `FailureBundles` reads a bundle by its key, and no code of the
package calls it. A reader of a stored event already holds the event's bytes, so an implementation of the trait over
stored events waits for its first caller. The guide asks for a crate of its own for a port's adapter, and `decode`
implements no port. It needs the core, `serde` and `serde_json`, which the package `tod` holds, so no manifest changes.

The unit tables beside `decode` hold each row of the two lists above.
