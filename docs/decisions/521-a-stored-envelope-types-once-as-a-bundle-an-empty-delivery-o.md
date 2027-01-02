# A stored envelope types once as a bundle, an empty delivery or neither
Area: Triage

Decisions B5, B14 and B25 of the specification in issue 517. `decode(payload: &[u8]) -> Typed` in
`crates/tod/src/triage/envelope.rs` types the bytes of a stored delivery. It is a function with no I/O. The sender's
envelope has the form that `219-the-four-endpoints-what-each-answer-promises-and-the-sender.md` gives. The module `triage`
reads four of its members: `v`, `feed`, `id` and `body`. The feed word of failure bundles is `dst`.

- **`Typed::Bundle`** is an envelope with `v` 1, the feed word `dst` compared whole, and a body that is an object with
  four members: `build`, a text of 1 to `MAX_BUILD_LEN` bytes; `seed`, a `u64`; `invariant`, a text of 1 to
  `MAX_INVARIANT_LEN` bytes; and `artifacts`, 0 to `MAX_ARTIFACTS` locators of 1 to `Locator::MAX_LEN` bytes each.
  The bounds are the failure-bundle port's own constants and the locator's. From the first deployed store on, the typing
  keeps taking both texts up to 256 bytes and up to 64 artifacts, as `FailureBundle::decode` does, so a lower figure for
  `FailureBundle::encode` takes a constant of its own.
- **`Typed::Empty`** is zero bytes, or an envelope with `v` 1 and the feed word `dst` whose body is `null`, each of the
  three standing once.
- **`Typed::Neither`** is everything else. An absent `body` is `Neither`. A member that `decode` reads and that stands
  twice, in the envelope or in the body, makes the payload `Neither`. An artifact past a bound makes the whole payload
  `Neither`, and no artifact is dropped.

**The seed** is a number token or a text of one or more ASCII digits alone, and it is read as an integer.
`18446744073709551615` is taken in both forms. One more, `-1`, `300.0`, `3e2`, `" 300"`, `"+300"` and `""` are
`Neither`. A seed above 2^53 read through a float can name another failure, as 2^53 + 1 does. The reader of the seed
refuses an array or an object at its first byte, so a sender's nested value there is never built in memory.

**The reader** follows the three steps of the door's own reader: UTF-8, a first character past white space that is `{`,
then a derived struct. JSON white space behind the closing brace (space, tab, line feed and carriage return) is taken,
and any other byte there makes the payload `Neither`. The function `object` is a copy of the door's private one in
`crates/tod/src/serve/endpoints/mod.rs`, which stands behind the service's features. The derived struct refuses a known
member that stands twice and ignores an unknown one, also where that one stands twice. A JSON value type would keep the
last of two equal members. A derived struct also takes an array by position, so the body has a visitor that takes `null`
or an object. `decode` reads `v`, `feed` and `body` and never `id`: the route reads `id`.

**What bounds the reader's work.** The reader of `artifacts` stops at the first locator past `MAX_ARTIFACTS`, so it builds
at most one more than the bound. An ignored member is skipped at any depth and its value is never built, and the length
of the payload alone bounds its depth. The texts and each locator are built at the length the sender gave and judged
then, and `decode` checks no length of the whole payload. So its caller bounds the payload: the listener's gate does
ahead of the door.

**The body's member names are a working form.** No real bundle file has been read. A real file that differs changes this
reader and no port. Where such a change gives another triple for bytes that typed as a bundle before, it is a change of
the finding behind the first deployed store, by rule 2 of
`521-a-bundle-s-finding-is-an-id-of-its-build-seed-and-invariant.md`. A change after which such bytes type as `Neither`
is one too, from the same store on: the payload then gives no finding. So a later reader of a member that is ignored
today still types an old bundle where that member is absent, stands twice or has another JSON type. This reader ignores a
body member that it does not know, and the door refuses a `v` other than 1, so a new member alone marks no second form of
the body. The ticket that brings such a form chooses its mark and says how stored bundles stay readable.

**Where an empty delivery can arise.** Through the door it is a `dst` envelope whose body is `null`. As zero bytes it is
the one input of a quiet case of the eval rig, or a delivery of a source other than the door, which refuses zero bytes.

**Why a module and no adapter of the port.** The trait `FailureBundles` reads a bundle by its key, and no code of the
package calls it. A reader of a stored event already holds the event's bytes, so an implementation of the trait over
stored events waits for its first caller. `AGENTS.md` asks for a crate of its own for a port's adapter, and `decode`
implements no port. It needs the core, `serde` and `serde_json`, which the package `tod` holds, so no manifest changes.

The unit tables beside `decode` hold the rows of case 3.3 of the specification's companion. They also hold a text of 0
bytes, a text over its bound in bytes and under it in characters, an empty list of artifacts, a locator of 0 bytes, the
seeds `"+300"` and `""`, a seed that is a list, an object, `null` or `true`, a seed text with leading zeros, which is
taken, a `null` body under `v` of 2, a `v` of 0, white space alone, the feed words `ds`, `st`, `notes-dst` and the empty
one, a build, an invariant and an artifact that are given as they were sent, two artifacts in the sender's order, both
texts at 256 bytes written as the number, and an envelope in array form. Further rows give `v`, `body`, `artifacts`,
`build` and `invariant` a value of another JSON type. A bundle in the sender's whole form is taken with an
unknown member twice and with white space behind it, with an unknown member nested 100,000 deep, and inside a payload
longer than the listener's 1,048,576 bytes, since `decode` checks no length of the payload. One case counts the artifacts
that the reader takes from a longer list, and one reads a long list of artifacts and a long list as the seed through the
envelope and finds each refused in the first half of the payload.
