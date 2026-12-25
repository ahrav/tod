# The link and its parent speak three kinds of frame with no version
Area: Sessions

`tod link` writes frames to its parent on its standard output and reads frames on its standard input. The frames are
private to the package `tod`, and `tod::link` holds a writer and a bounded reader of each direction (section 2.3 of the
companion of #509).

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

`BODY_MAX` is `tod_core::run::MAX_FRAME_BODY_LEN - 4`: the four bytes are the tag byte and the three length bytes
of a `ModelCall` or a `Model` on the runner's wire. `DOCUMENT_MAX` is 65,536.

**The reader** takes the kinds of its direction alone. It judges the stated length against the kind's bound ahead of any
buffer, so a header whose length is out of its bound is refused with no body byte read. It refuses an unknown kind, a
kind of the other direction, a length outside the bound, a cut header, a cut body, and an end byte that is none of the
six. The input's end ahead of a frame reads as a cut header, since both readers end the session on either.

**No version stands in a frame.** The parent starts the link from its own image, so one build writes and reads every
frame. A second build on either end brings a version byte.
