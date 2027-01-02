# A session that ends while its call waits ends its run
Area: Service

Ticket 783. `tod peer` hands its session's call to the host and waits for the answer. Since ticket 744 a call waits for
room in the window of model calls, so this time can be a whole window of 105,000 ms. A session that died in it was not
seen: its call was made and paid, and the neighbor waited behind it. Now the peer sees its link end and ends the run.

**The wait.** In `InCall` the peer waits for the first of two things: the host's answer, or anything on the link's
output, a byte or its end. Behind a call a link writes its last frame alone. The wait on both is
`tod_host_os::nowait::wait_either_readable`, so the feature `runner-child` now brings `host-os`. It has no limit of time
and goes on behind an interrupted call. The peer reads the host through a `File`, which has no buffer, so no answer lies
where the wait does not see it. Where a case's hosting or host side takes no part in the wait, the peer reads the answer
alone, as before. Where the system refuses the wait, the run ends by the word `host` and the host gets no further request.
A peer with no session takes no copy of its input, so it needs no descriptor to spare.
- *The host is ready, alone or with the link.* The answer is read first, and the run goes on as before.
- *A whole turn.* The peer keeps its frame and the answer comes next, since such a turn can have a report.
- *A second call.* It is a fault, and the run ends by the word `frame`.
- *Every other end.* The run ends with the line, the program's end and the last words that this end has behind an
  answer. The course hears nothing more and the host gets no further request, since one stands unanswered.

The worker and the runner are unchanged: a peer that exits ends its run, its request leaves with it, and the worker is
woken. From the pass on that reads the run as ended, no call of that session is made.

**The landed sentences that end.**
- `513-one-loop-reads-one-frame-at-a-time-and-one-refusal-ends-the.md`, row 10 of its table: "it waits unread in the pipe:
  read behind row 7, dropped behind row 9". A last frame is read as it comes. And "one blocking read a state": `InCall`
  has one wait on two descriptors ahead of its read.
- `513-each-kill-of-the-wired-cases-names-one-process-at-one-point.md`: "The link's kill ends the run as `PeerGone` behind
  2 relayed requests". It ends as `AnswerFailed` behind 1, since the hook now waits for the run's end, which comes ahead
  of the answer. For that kill "It waits for nothing" ends too. The counts of calls and of charges stay.

**Limits.**
- A pass that took the request ahead of the peer's exit can still make the call, and it is paid. So is a call that the
  host has begun.
- The peer sees the end of its link. A program that ends by itself is told by the link's last frame. In a session's unit
  the manager's client stands between the two and ends behind the unit. Played on one host, the run ended 2.4 to 5.1 ms
  behind the unit's last process, in three plays at the unit's memory limit and three at its time limit of 600 s.
- A session that hangs is ended by the limit of its unit or of its run, and so is a link that stops inside its last frame.
- The grant counts. The call of a whole turn is made, also where its document brings no report.
