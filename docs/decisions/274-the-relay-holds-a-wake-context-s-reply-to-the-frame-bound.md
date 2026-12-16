# The relay holds a wake context's reply to the frame bound
Area: Worker loop

`RunReply` gains one public function, `fits_one_frame`, in `crates/tod-core/src/run.rs`. It answers `true` where
the reply's `postcard` form, which is the body of its frame, is at most `MAX_FRAME_BODY_LEN` bytes (1,048,581).
It takes the length from the encoder's own size call, `postcard::experimental::serialized_size`, read at
`postcard` 1.2.0, the version the lock file holds; the call runs the reply through the encoder's serializer into
a counter and needs no feature beside the `alloc` that the manifest already names. Where that call fails, as it
does for a record that `records::encode` refuses, the function answers `false`. The function changes no trait,
no record, no variant and no wire form.

The relay's context arm keeps its landed read and asks the function behind it, in this order. First
`wake_context_within` sums the stored bodies of the task, the operations and the waits against the bound and
ends at the first row that the rest cannot hold; that answer is too large, as before, with the pending events
unread. Where that read answers a context, the relay builds the reply and asks `fits_one_frame`, and where the
reply does not fit, it answers too large by the same line. No line of `crates/tod-kernel/src/tasks/wake.rs`
changes, and the kernel holds no count of its own and no fact of the encoding. What the run does next is
unchanged: it pages the keys of its rows by `RowKeys`, the pending events among them, and reads each row by
`read`. Every other reply keeps its path: the adapter's `answer` still refuses a reply past the bound and ends
the run. The doc line of `RunRefusal::TooLarge` keeps its words, "The wake context's rows would pass
`MAX_FRAME_BODY_LEN` bytes", read with "rows" for the whole reply.

The reason: the stored sum leaves out the ids of the pending events and the goal versions. A context whose rows
stand at the bound, or a task with tens of thousands of pending events, was answered with a reply that the
child-process adapter refuses to carry, and the run ended at every wake. The specification's decision 16 reads
"The relay clamps a job read to one frame and refuses a wake context whose rows would pass the bound, and the
run then reads its rows by `read`; any other reply past the bound is refused by the adapter's `answer`, which
ends the run" (#72:170). This entry reads its "rows" as the whole reply: the ids of the pending events and the
goal versions count toward the bound as the rows do.

Why the stored sum stays the first test: the function alone would answer a context whose stored sum stands one
byte past the bound, whose reply is about one byte a row shorter than its stored sum, and landed cases of the
kernel and of the child-process adapter hold such a context too large. With the stored sum first, each of them
passes unedited. Why the core asks the encoder: the core defines the reply and the bound and already depends on
`postcard`, so the function is a few lines there. The kernel crate depends on the core alone, also for its
tests, and counting the reply's length in the kernel would need the facts of the encoding there and cases to tie
that count to the encoder.

What the function costs: one more pass of the encoder over a reply that the adapter encodes again, for each
wake context that the relay replies, and no store call. The limits it leaves: a context that is refused on its
reply has read every row and every pending event's id, as a context the relay replies has, and that read of the
ids is not bounded; a request of the context of a task with tens of thousands of pending events still loads each
id before it is refused. A context whose stored sum passes the bound while its reply would fit stays too large.

The sentences this entry narrows, from `84-the-relay-s-cases-also-observe-a-context-at-the-frame-bound.md`:

- "The task's pending events are read behind the waits, so a refused context leaves them unread." That holds for
  a context refused on its rows. A context refused on its reply has read them.
- "A context at or under the bound is the context that `wake_context` returns, row for row". That holds where
  the reply fits one frame too; a context whose stored sum stands under the bound and whose reply passes it is
  answered too large.

The cases. `run::tests::a_reply_fits_one_frame_up_to_the_encoded_bound` in `crates/tod-core/src/run.rs` sizes a
model reply's payload from the encoder's own bytes so that its encoded form is exactly `MAX_FRAME_BODY_LEN`
bytes, where the function answers `true`, and one byte longer, where it answers `false`, and holds a reply that
fails to encode as `false`; it ties the function to the encoder's bytes at the bound, since the size call stands
under the encoder's `experimental` module at the locked version.
`acceptance::p5::wake_context_whose_reply_passes_the_frame_bound_is_too_large` in
`crates/tod-kernel/tests/acceptance_p5_takeover.rs` stores operations and waits so that the stored sum stands
between 1 and 64 waits under the bound, by a draw. It binds pending events to the task and finds, by doubling and
then halving over their count, the greatest count at which the function says that the verb's context fits. At
that count the request is answered with the verb's own context; with one more pending event the function says
that the reply does not fit, the stored sum still stands under the bound, and the request is answered too large
with the store equal. The kernel's case cannot encode a reply, so it asks the function where the boundary lies:
a function wrong at the byte fails the unit case, and a relay that does not ask fails the relay's case.
