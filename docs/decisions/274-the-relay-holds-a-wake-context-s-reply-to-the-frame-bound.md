# The relay holds a wake context's reply to the frame bound
Area: Worker loop

`RunReply` gains one public function, `fits_one_frame`, in `crates/tod-core/src/run.rs`. It answers `true` where
the reply's `postcard` form, which is the body of its frame, is at most `MAX_FRAME_BODY_LEN` bytes (1,048,581).
It runs the reply through the encoder's own serializer, `postcard::serialize_with_flavor`, into an output of the
core, `FrameRoom`, that holds the count of bytes left in one frame and refuses the first write that the count
cannot hold. The call and the `Flavor` trait stand in the stable interface of `postcard` 1.2.0, the version the
lock file holds, and need no feature beside the `alloc` that the manifest already names. Where serialization
fails, at the bound or ahead of it, as it does for a record that `records::encode` refuses, the function answers
`false`. The function changes no trait, no record, no variant and no wire form.

The ticket named the encoder's size call, `postcard::experimental::serialized_size`, for the length. The review of
the pull request found that its counter adds the whole reply's length into a `usize` with no check, past the
bound, and that the `experimental` module stands outside the encoder's promise of compatibility. `FrameRoom`
accepts exactly the replies whose `postcard` body is at most `MAX_FRAME_BODY_LEN` bytes, the bound that the
child-process adapter holds a reply's body to. It refuses a write whole where its room cannot hold the write, so
its count of bytes left never passes below zero and serialization ends at that write. The unit case holds the
function against the encoder's own bytes at the bound and one byte past it.

The relay's context arm keeps its landed read and asks the function behind it, in this order. First
`wake_context_within` sums the stored bodies of the task and of its operations and waits against the bound and
ends at the first row that the rest cannot hold; that answer is too large, as before, with the pending events
unread. An operation or a wait of another compartment adds no bytes to the sum and stands in no reply, as
`84-checkpoints-and-job-inventory-follow-task-placement.md` has it. Either answer of that read follows the
version check of the task and its scope chain, which answers busy on a change, as
`84-the-relay-s-cases-also-observe-a-context-at-the-frame-bound.md` has it, so only a context that passed the
check reaches the function. Where that read answers a context, the relay
builds the reply from it and asks `fits_one_frame`, and where the reply does not fit, it answers too large by the
same line. No line of `crates/tod-kernel/src/tasks/wake.rs` changes, and the context arm holds no count of its
own and no fact of the encoding; the model arm keeps its count of the bytes that `RunReply::Model` adds to its
output, as `84-a-refused-model-answer-longer-than-one-frame-is-answered-inv.md` has it. What the run does next is
unchanged: it pages the keys of its rows by `RowKeys`, the pending events among them, and reads by `read` the
rows it needs, under the read gate and within its turns; a key of a pending event already gives that event's
id. The keys of the context form one list: the task's key, then the keys of its operations and its waits of the
task's compartment, then the keys of its pending events, whatever their compartment. A `RowKeys` page is a slice
of that list of at most `MAX_ROW_KEYS` keys, and the task's key stands on the first page alone. The goal versions
of the scope chain stand in no page, and a run reads a scope's row by `read` where its chain reads that scope's
compartment. A refusal on the reply ends no run, as a refusal on the rows ends none: the relay answers it under
the request's turn, and each request of the run, each page and each read among them, a denied one included,
takes one of its turns. Every other reply keeps its path: the adapter's `answer` still refuses a reply past the
bound and ends the run. The doc line of `RunRefusal::TooLarge` keeps its base words, "The wake context's rows
would pass `MAX_FRAME_BODY_LEN` bytes", which name the test of the stored rows: the comment check refused three
wordings that name both tests. The tag also answers a context whose stored rows fit and whose reply passes one
frame.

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

What the function costs: for each context that passes the stored sum, one pass of the encoder that stops at the
first byte past the bound, ahead of the adapter's own encoding of a reply that fits, and no store call. The
limits it leaves: a context that is refused on its reply has read every row and every pending event's id, as a
context the relay replies has, and that read of the ids is not bounded; a request of the context of a task with
tens of thousands of pending events still loads each id before it is refused. A refusal on the reply ends no
run, so each later request of the wake context that the peer makes, within the run's turns, can repeat that whole
read and that pass of the encoder; the frame bound and `FrameRoom` bound the reply and leave the read of the ids
as it is. A context whose stored sum passes the bound while its reply would fit stays too large.

The sentences this entry narrows, from `84-the-relay-s-cases-also-observe-a-context-at-the-frame-bound.md`:

- "The task's pending events are read behind the waits, so a refused context leaves them unread." That holds for
  a context refused on its rows. A context refused on its reply has read them.
- "A context at or under the bound is the context that `wake_context` returns, row for row". That holds where
  the reply fits one frame too, with an operation or a wait of another compartment left out as
  `84-checkpoints-and-job-inventory-follow-task-placement.md` has it; a context whose stored sum stands under the
  bound and whose reply passes it is answered too large.

The cases. `run::tests::a_reply_fits_one_frame_up_to_the_encoded_bound` in `crates/tod-core/src/run.rs` sizes a
model reply's payload from the encoder's own bytes so that its encoded form is exactly `MAX_FRAME_BODY_LEN`
bytes, where the function answers `true`, and one byte longer, where it answers `false`. It does the same for a
wake context reply, sized by the count of its goal versions, each one byte in the encoder's form, so the function
is held at the byte for the reply that the relay asks it about. It holds a reply that fails to encode as `false`;
it ties the function's count to the encoder's bytes at the bound. It also holds
`FrameRoom` itself at a room of 3 bytes: a write of 2 bytes is taken, a second write of 2 bytes is refused whole,
one byte is taken and the next byte is refused. Both replies cross the bound by single-byte writes, and
that direct leg holds a refused write of more than one byte.
`acceptance::p5::wake_context_whose_reply_passes_the_frame_bound_is_too_large` in
`crates/tod-kernel/tests/acceptance_p5_takeover.rs` stores operations and waits so that the stored sum stands
between 1 and 64 waits under the bound, by a draw. It binds pending events to the task and finds, by doubling and
then halving over their count, the greatest count at which the function says that the verb's context fits; each
probe checks that the verb's context holds the goal event and the probe's count of pending events. The doubling
stops at a named assertion before its next probe would pass 65,537 pending events, whose 16-byte ids alone pass
one frame: a guard on the case's search, which holds a predicate that admits every reply to a finite search. At
that count the request is answered with the verb's own context; with one more pending event the function says
that the reply does not fit, the stored sum still stands under the bound, and the request is answered too large
with the store equal. The kernel's case cannot encode a reply, so it asks the function where the boundary lies:
a function wrong at the byte fails the unit case, and a relay that does not ask fails the relay's case.
