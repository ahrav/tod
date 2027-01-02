# The frame's body bound is the largest stored body plus a record reply's envelope
Area: Ports

`run::MAX_FRAME_BODY_LEN` is `records::MAX_BODY_LEN` plus `run::RECORD_REPLY_ENVELOPE_LEN`: 1,048,576 bytes and
5 bytes, so 1,048,581 bytes. This departs from the sentence of the specification (#72) that bounds one request or
one reply at 1 MiB, and from the ticket's (#76) line `MAX_FRAME_BODY_LEN: usize = records::MAX_BODY_LEN`. The
decision panel ruled it on 2026-12-12 (`ask:c8-frame-bound-envelope`, three seats of three). It replaces the
sentence of "The runner polls, answers and stops a run with a scripted peer"
(`76-the-runner-polls-answers-and-stops-a-run-with-a-scripted-pee.md`) that set the frame's bound equal to the
stored body's bound; that sentence now names this entry.

The reason is the record reply. A `RunReply::Record` carries the record's stored body, the bytes
`records::encode` writes, with an envelope beside it: one byte for the variant's number, one byte for the kind's
code, and three bytes for the length of a body of 16 KiB or more. With the bound at 1 MiB, a stored record whose
body lay within five bytes of `records::MAX_BODY_LEN` fitted no frame. An adapter's `answer` refuses a reply it
cannot carry and ends the run as `Broken`, so a run that read such a record ended broken. With room for the
envelope, every record the store admits crosses in one frame.

Weighed against it: the bound kept at 1 MiB, with the relay of the later units refusing the read of such a record.
That keeps the specification's round figure. It leaves records that the store admits and no run can read, and it
gives every relay a refusal rule to hold and to test. The panel took the larger bound.

A peer sizes its frame buffer by `MAX_FRAME_BODY_LEN`. The round figure of 1 MiB is five bytes short of it.

`RECORD_REPLY_ENVELOPE_LEN` counts one byte for the variant's number, which holds while the number stands below
128; a number of 128 or more takes a second byte. `RunReply::Record` has the number 1, and a later variant stands
at the end of its enum. A unit case of `run.rs` reads the count of reply variants from the decoder and fails when
a reply variant's number reaches 128 while the constant stays five, and when a reply variant is added without a
value in the case's list. Two further cases hold the bound itself: a note whose stored body is exactly
`records::MAX_BODY_LEN` bytes encodes as a record reply of exactly `MAX_FRAME_BODY_LEN` bytes and decodes back,
and a note one byte longer is refused by `records::encode`, so its reply's serialization fails before a frame
holds a byte.

Every other use of the bound follows the constant: `RunRefusal::TooLarge` for a wake context whose rows would
pass it, and an adapter's refusal of a reply whose encoded form passes it.
