# A bundle's finding is an id of its build, seed and invariant
Area: Ports

Decisions B1 and B30 of the specification in issue 517. `crates/tod-core/src/ports/failure_bundles.rs` gains one public
function, `finding(build: &str, seed: u64, invariant: &str) -> Result<SubjectId, BundleError>`, and its private constant
`FINDING_ENCODING`, the version byte 1. Two deliveries of one failure have one finding: the signature takes no delivery
key and no artifact.

**The ruling.** On 26 December 2026 the campaign's decision panel ruled on the form as built, both seats passing.
Admitted as built are the signature in the port's file, the version byte 1, the hashed bytes in their order, the id at
the time 0 with the digest's bytes 6 to 15, the fixed values and the three rules. A commit that edits a pinned id brings
the change back to the panel.

**The derivation, in order.**

1. The build's byte length and then the invariant's pass the landed `check_len`, so a text of 0 bytes is `Malformed` and
   one past 256 bytes is `TooLong`, as `FailureBundle::encode` answers.
2. The hash is `ContentHasher::default()`: BLAKE3 with no key and no domain text.
3. The hashed bytes are the one byte `FINDING_ENCODING`; the build's length in bytes as 8 little-endian bytes; the
   build's UTF-8 bytes; the seed as 8 little-endian bytes; the invariant's length in bytes as 8 little-endian bytes; the
   invariant's UTF-8 bytes.
4. The draw is the digest's first 16 bytes read as one big-endian number.
5. The id is `SubjectId::mint(Timestamp::from_millis(0), draw)`, which keeps the draw's low 80 bits. The id's 16 bytes,
   most significant first, are six zero bytes and then the digest's bytes 6 to 15 in their order.

**The framing and the read of the draw are two facts.** The framing is little-endian: each length stands ahead of its
text as 8 little-endian bytes, as `3-the-operation-id-hashes-four-inputs-and-nothing-else.md` has it for the operation
id, so `ab`, `c` and `a`, `bc` are two findings at every seed. The read of the draw is big-endian, as the four landed
ids that draw from a digest take it: `call_note_id` in `verbs.rs`, `Alert::id`, `trace::run_entry_id` and the kernel's
`entries::derive`.

**Two known answers,** each the id's `Display` form. The build `b`, the seed 1 and the invariant `i` give
`00000000000054f99d4d7da291ef1360`. The build `build-7`, the seed 300 and the invariant `i2` give
`000000000000be7d2180a04044e4c087`.

**A stored identity.** The id stands in four stored places: an arrival's subjects in the intake spool, an event's
subjects, a task's `serves`, and inside the digest of the id of every operation whose task serves a finding. The version
byte is hashed first and cannot be read back from the id. A new version gives a finding a second id. Three rules hold
from the first deployed store on:

1. The hashed bytes of version 1 and the two known answers are fixed values. They are never edited, and the derivation
   never changes without a new version byte. The cases of the port's file pin five ids, and all five are fixed values
   under this rule: the two known answers; the further id of rule 2, `000000000000ae68bdb49d583696a062`;
   `000000000000fb11c1872a81a8af969c` for a build of 256 bytes `b`, the seed 1 and an invariant of 256 bytes `i`; and
   `0000000000007f4dbb5a3894ddaad592` for the build U+00C9, the seed 1 and the invariant U+00E9. Each was also computed
   by a tool that shares none of `finding`'s own code: the ticket's probe hashed the bytes, written with standard
   commands, with the BLAKE3 command-line tool, and read the five ids from the digests.
2. The identity is the triple as the envelope's typing gives it: the build and the invariant as their UTF-8 bytes
   unchanged, with no trim, case fold or normalization, and the seed as a `u64`. A change of the typing that gives
   another triple for bytes that typed as a bundle before is a change of the finding.
3. The accepted values never narrow: a build and an invariant of 1 to 256 bytes keep their ids.

**A sixth pinned id** stands beside the five that rule 1 counts, and it is a fixed value under that rule too. Round 1 of
the review added it behind the ruling and edited none of the five. The build `build-7`, the seed 578437695752307201,
whose eight little-endian bytes are 1 to 8, and the invariant `i2` give `00000000000075f6373749e7fc345f0f`. The five have
the seeds 1 and 300, so a build that writes the seed's bytes 2 to 7 in another order gives the five and not the sixth.
The BLAKE3 command-line tool gave the sixth from bytes written with `printf`.

**A payload that loses its finding.** Rule 2 speaks of another triple. A change of the typing after which bytes that
typed as a bundle type as `Neither` gives them no triple, and from the first deployed store on it is a change of the
finding too. `521-a-stored-envelope-types-once-as-a-bundle-an-empty-delivery-o.md` says what a later reader keeps.

`66-a-failure-bundle-s-form-1-its-error-and-its-arrival.md` lets a lower figure bind `FailureBundle::encode` alone. Such
a figure does not bind `finding` or the envelope's typing: both keep taking 256 bytes. The three read one pair of
constants today, so a lower figure for `encode` takes a constant of its own.

`34-the-rules-that-keep-stored-bytes-stable.md` holds the ground of rules 1 and 3: "A golden constant is never edited."
and "The values a stored identity accepts, the key identities and `DeliveryId` among them, never narrow". Rule 1 also
rests on the version byte of the operation id's entry, cited above. The ticket that builds a second version states how one
finding keeps one id across the two, as `3-admission-reuses-stored-operation-ids-across-encoding-versio.md` asks for an
operation id. Rule 2 is this file's own.

**The time part.** The time part 0 is no time, and a finding's id sorts ahead of every id minted at a real time. A
finding's id has the layout of `3-ids-are-48-bits-of-time-and-80-random-bits-minted-by-a-pure.md`, and its inputs are
others: the time is 0 and no clock's reading, and the low 80 bits are the digest's bytes 6 to 15 and no random draw. So
that entry's words "milliseconds since the Unix epoch in the top 48 bits, then the low 80 bits of a random draw" do not
describe a finding's id, and they stand for every id minted from a clock's reading and a random draw. No code reads a
finding's time.

**The width.** An id holds 80 digest bits. A second triple with a given id costs about 2^80 digests, and two triples of
one id cost about 2^40.

**A finding holds no sender.** Two senders that post one triple have one finding, at no cost of search. A sender that
posts a triple ahead of the true failure decides that finding's one report, once a later ticket of issue 517 writes
reports. So which sender may use the feed word `dst` is a deployment's condition.

**The port.** The file gains the function, the constant, one import and a second test module, and no line of it changes.
`66-a-failure-bundle-s-form-1-its-error-and-its-arrival.md` added items the same way: "The provisional port gains items
and none is redefined". The trait `FailureBundles`, its in-memory adapter, its suite, form 1 and `arrival` stay as they
are. The doc comment of `BundleError` keeps its text, which names `encode`, `decode` and `arrival`: `finding` is a fourth
source of that error, with `Malformed` and `TooLong`, and the next ticket that may edit a landed line of the file adds it
there.

**Weighed.** The core's file of ids is a proof subject with a digest record, and a function that reads a port's bounds
would bring that proof stage to each change of it. A method of `FailureBundle` would make each caller build a bundle
under a key that takes no part in the id. A function of the package `tod` would leave the identity outside the core,
where the port's bounds and its error stand.

`finding_tests` in the port's file holds the two known answers, each field changed alone with bits 32 and 63 of the seed
among them, the two splits at the seed 7089336938131513954, whose eight bytes are all `b`, and the bounds of both texts.
A further pinned id holds rule 2: a build and an invariant that are each a space, `E`, the combining accent U+0301 and a
space give `000000000000ae68bdb49d583696a062` at the seed 300. The other pinned ids have cases of their own. Further
cases hold that a bound counts bytes, that the build is judged first where both texts are refused, and that a build whose
last eight bytes read as a seed is another finding than the shorter build under that seed. One more case states the 256
bytes of `000000000000fb11c1872a81a8af969c` as a number: a raised bound leaves it green and a lowered one turns it red.
