# The link and its parent speak three kinds of frame with no version
Area: Sessions

`tod link` writes frames to its parent on its standard output and reads frames on its standard input. Its parent is
`tod peer`, the word of a later ticket. The frames are private to the package `tod`, and `tod::link` holds a writer and
a bounded reader of each direction (section 2.3 of the companion of #509).

A frame is one kind byte and four length bytes, least significant first, ahead of the body.

| Direction | Kind byte | Kind | Body | Length in bytes |
|---|---|---|---|---|
| link to parent | 1 | a call | the provider request's body | 1 to `BODY_MAX` |
| link to parent | 2 | an end | one end byte, then the document's bytes or none | 1 to `DOCUMENT_MAX` + 1 |
| parent to link | 3 | an answer | the provider's answer body | 0 to `BODY_MAX` |

| End byte | The turn's end |
|---|---|
| 0 | failed |
| 1 | `end_turn` |
| 2 | `max_tokens` |
| 3 | `max_turn_requests` |
| 4 | `refusal` |
| 5 | `cancelled` |

`BODY_MAX` is `tod_core::run::MAX_FRAME_BODY_LEN - 4`: the four bytes are the tag byte of a `ModelCall` or a `Model` on
the runner's wire and the three length bytes that a body of this length takes there. A shorter body can take fewer.
`DOCUMENT_MAX` is 65,536.

**The reader** takes the kinds of its direction alone. It judges the stated length against the kind's bound ahead of any
buffer, so a header whose length is out of its bound is refused with no body byte read. It refuses an unknown kind, a
kind of the other direction, a length outside the bound, a cut header, a cut body, and an end byte that is none of the
six.

| `FrameFault` | What the reader met |
|---|---|
| `Kind` | an unknown kind, or a kind of the other direction |
| `Bound` | a stated length outside the kind's bound |
| `Cut` | a header or a body that did not read whole: a failed read, a short one, or the input's end ahead of a frame |
| `End` | an end byte that is none of the six |

The input's end ahead of a frame has no fault of its own, since a session ends on it as on a cut header: the link ends
so, and `tod peer` is to do the same. The comment check refused this meaning of `Cut` as a doc comment.

**The writers** judge no kind's bound. Each refuses a body whose length does not fit 32 bits ahead of its first byte and
writes every other, and the reader of the other end refuses a frame out of its bound from its header. The link's bodies
are bounded ahead of their writers: the listener admits 1 to `BODY_MAX` bytes, and the result file's read hands at most
`DOCUMENT_MAX`.

**No version stands in a frame.** `tod peer` is to start the link from its own image, so one build writes and reads
every frame. A second build on either end brings a version byte.
