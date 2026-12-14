# A wake context's rows cross the frame in the derived form
Area: Ports

A `RunReply::WakeContext` crosses the child-process runner's frame in the derived `serde` form of its rows, as
"The runner polls, answers and stops a run with a scripted peer" decides for the wake context's type, and a
`RunReply::Record` crosses as its kind's code and the bytes of `records::encode`. So a task, operation or wait
row that the stored form's encode refuses, such as a task row of a schema version other than the present one,
crosses whole inside a wake context and fails the encode as a `Record` reply. The stored form's refusal guards
what a store writes; a wake context holds rows the kernel decoded from a store, which the stored form's decode
already judged, and the peer's decode of a wake context runs the checked conversions of its bounded texts.
A wake context whose rows pass `MAX_FRAME_BODY_LEN` fails the encode as every reply past the bound does, and
the relay's refusal `TooLarge` stands ahead of it.

A unit case of `wire.rs` holds the three: the stored form refuses the row and so does the `Record` reply's
frame; the wake context with that row encodes and decodes to an equal value; a wake context past the bound
fails the encode. A leg of `tests/child.rs` answers a request with the refused `Record` reply: `answer` is
`Refused` with the named reason alone, the child is reaped inside that call, and the run ends as `Broken`. Before
it, every case that reached the refusing `answer` did so by the bound.
