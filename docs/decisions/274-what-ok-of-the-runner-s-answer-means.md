# What `Ok` of the runner's `answer` means
Area: Ports

The first sentence of the doc of `Runner::answer` in `crates/tod-core/src/ports/runner.rs` no longer holds, and
no code line of the port changes. The replaced sentence, word for word: "`answer` delivers `reply` to the peer
once for the outstanding request `seq` and returns `Ok`." What holds in its place, in the words that the project's
decision panel fixed: "`answer` accepts `reply` for the outstanding request `seq` and returns `Ok`. The adapter
hands an accepted reply to the peer once and in order while the run lives. An accepted reply that the peer has
not read when the run ends may not reach the peer, an end by `stop` included."

The port's doc of `answer` states what `Ok` means, in the panel's wording but for its tail. Its first two
sentences are the panel's, word for word, and its third reads: "An accepted reply that the peer has not read when
the run ends may not reach the peer, even on `stop`." The panel's wording ends "an end by `stop` included"; the
builders' tool that judges each code comment a change adds took the shorter tail. The panel's wording stands whole
in this entry, which is the place of the ruling.

The reason: the replaced sentence said more than an adapter does. The child-process adapter returns `Ok` once it
has stored the encoded frame for its writer thread, ahead of the writer's send and of the peer's read. The
specification's decision 16 holds that "`answer` never blocks on a child that does not read" (#72:172), so the
adapter does not wait behind its writer's send, and a frame inside the pipe's room can still stand unread when the
child dies.

- The sentence promises neither a delivery behind an end nor a drop. The child-process adapter discards a queued
  frame at an end other than a stop, while a write already in progress can finish, and a stop's grace can end a
  write that the child does not read.
- Nothing rests on `Ok` beyond acceptance. The worker makes one call of `answer` in its running pass
  (`crates/tod-kernel/src/worker/mod.rs`): behind a committed park or finish it drops the call's result and ends
  the run; an error ends the run as `AnswerFailed`; and `Ok` lets the pass answer `Relayed`. A successful park
  or finish commits before `answer`; a `WakeContext` read makes no commit. An accepted reply lost when the run
  ends shows as an ended run at the next `poll`, which
  leaves the task `Running` as a failed answer does.
- What stands: the port's next sentence ("While the run lives, a repeat under a number that already has an
  accepted answer returns `Ok` and delivers nothing."); the port's conformance suite, which reads one delivery in
  order while the run lives from the peer's next request; the specification's decision that `answer` never
  blocks on a child that does not read, with its landed case; and both adapters, of which the in-memory runner
  delivers inside `answer`.

Two landed entries already speak of acceptance, and both stand:
`76-the-runner-polls-answers-and-stops-a-run-with-a-scripted-pee.md` ("until an answer under its number is
accepted") and `83-the-child-process-runner-s-threads-and-its-end-sequence.md` ("Every other end drops a reply
the writer has yet to take").
