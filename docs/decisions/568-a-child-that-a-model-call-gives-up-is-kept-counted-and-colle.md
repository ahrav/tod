# A child that a model call gives up is kept, counted and collected later
Area: Model access adapter

Ticket 568. `crates/tod-model-cli/src/attempts.rs` holds the count of a client value's attempts, the children that
returned attempts left behind and the reap of a child. `ChildClient` holds it as its fifth public member, `attempts`.
The given values stay four.

**What this ends.** Three limits of `544-a-model-call-starts-the-platform-s-client-as-one-child.md`:

1. "A child that the system holds in an uninterruptible wait past the reap's last poll, or whose kill was refused, is
   reaped by nobody until the host process ends." Such a child is now kept, and a later attempt collects it.
2. "Nothing counts what such attempts leave, so their processes, threads, descriptors and buffers add up across calls
   with no bound." The attempts in flight and the kept children are now counted against a bound. The rest of the
   sentence stands for the threads of a pipe and for a process that the client started.
3. "The reap's bound counts polls: it is about one second on an idle host and longer on a loaded one." The reap now also
   ends by a figure on the given clock.

**What this narrows.** In the same entry:

- "It starts the platform's command-line client once for each attempt." An attempt that ends `Held` starts no client.
- "On every way out, a panic of the clock among them, the child's state is read, the child is killed where it still
  runs, and its exit is then polled every millisecond, at most 1,000 times." From the 250th poll on, the clock can end
  the polls earlier.
- "Behind a refused kill nothing is polled." That stands, and the child is now kept.
- "So an attempt can outlast its deadline by the start and by the reap, and the ticket that constructs the adapter
  leaves room for both under the kernel's bound." The reap's share now has a figure, below.
- "No case observes that bound." A case now ends a reap at its 1,000th poll, and one ends a reap at the figure.
- "No case observes that, nor the return behind a refused kill: a case would have to count the signals or refuse one,
  which takes a new seam." The seam stands: a switch under `#[cfg(test)]` that a unit case sets for its own thread. The
  crate's one function that sends a kill reads it. Cases now observe the return behind a refused kill. No case observes
  the failed wait that the first half names.
- "Two cases observe that a child that still runs is killed, at the deadline and behind a panic of the clock." A third
  case now observes the kill that a later attempt sends to a kept child.
- "It is `None` where the hold of the text reached 16,385 bytes, where its read failed, and where the attempt ended
  `Killed` or `NotStarted` with no text read." The same holds for `Held`.

In `543-an-answer-costs-at-most-its-quote-and-each-ending-has-a-clas.md`:

- "It returns an `Exchange`: how the client ended (`Exited(status)`, `Killed` or `NotStarted`), its output and its error
  text." The endings are now four, with `Held`.
- "No lock is held while `attempt` runs, so a second `forward` or `call` under the id of an exchange in flight answers
  `Invalid` at once." `ChildClient::attempt` now takes the lock of its `attempts` at its admission and again where it
  leaves the count. The answer under a spent id stands.
- "So a code that the table does not list charges the hold, and the seam's implementor returns `NotStarted` only where
  it sent nothing." The same duty holds for `Held`.

In `544-a-region-s-budget-admits-a-call-before-its-child-starts.md`:

- "The ticket that constructs the adapter sets any limit on callers at the same time." The client value now sets one.
- "A call counts as started at the reading that records it. The child starts a moment later, on the same thread." A call
  that ends `Held` counts as started there too, and no child starts.
- "`Overloaded` reads the same for a full budget here and for a service that is not ready." It also reads the same for a
  held call. The fault's detail tells the three apart, to the port's caller alone.

**The bound.** `LIVE_ATTEMPTS` is 8. An attempt judges its form first. Then, under one lock, it serves the kept children
and compares the attempts in flight plus the kept children with the bound. At the bound or above, it starts nothing and
ends `Held`. Below it, the attempt counts itself in flight. On every way out, a failed start and a panic among them, it
leaves the count, or its child becomes one kept entry in the same step. So one client value holds at most eight
children. The service's loop steps one worker, which makes one provider call at a time, so 8 leaves seven places for
what attempts left behind. It is a working figure until a host run of a deployment names another.

**The new ending.** `Held` says that the implementation sent nothing, for a cause that passes. The class table of ticket
543 gains one row, and each landed row stays:

| The exchange ended | Class |
|---|---|
| held ahead of the client's start | `Overloaded` |

The call charges zero, and its recovery is `BackOff`. The fault's detail is "the host held the call ahead of its
client's start". It names no cause, since a later ticket ends a second cause `Held`. The call keeps its units in its
region's window and its id stays spent, as for a call that ends `NotStarted`.

**The kept children.** An attempt gives its child up where it returns while the child still runs. The entry holds the
child's handle and whether a kill of it succeeded. It holds no pipe end, since an attempt takes all three from the
handle ahead of its first thread. Each later attempt that passes the checks of form reads each kept child's state. One
that has exited is collected and its entry goes. One that runs and whose kill never succeeded is sent the kill. No
thread serves the entries: a kept child is rare, and a thread would be one more thing to own.

**What counts as an exit.** A place falls free only behind an exit code, a signal that ended the child, or the error
`ECHILD`, which says that the system holds no such child. The wait of an attempt takes an exit code or such a signal as
the child's end. At any other status, and where the state read fails, it gives up at once, and the attempt ends
`Killed`. A child that asked to be traced reports its stops to the host process as well, and std keeps the first status
it reads. Such a child stands, so it is kept and counted. No kill is recorded for it, since std's kill then does
nothing, and its attempt's reap ends at its first reading, as behind a refused kill. A state read that fails with
another error also keeps the child's place.

**The end of a reap.** Behind a kill that succeeded, the child's exit is polled every millisecond. The reap ends at the
first of three:

1. the child's exit;
2. the 1,000th poll;
3. from the 250th poll on, a reading of the given clock that is `REAP_MS` or more past the attempt's last reading. That
   is the reading that reached the deadline, unless the attempt gave up ahead of it.

`REAP_MS` bounds when polling stops on the given clock. If the clock stands still or steps back, polling still ends at
the 1,000th poll. After polling, the attempt takes the state lock to release its place or transfer its child. If another
caller holds the lock, the attempt waits for it. The polling limit therefore gives no deadline for the attempt's return.
`REAP_MS` is 2,000, the figure that the child-process runner gives a kill and its reap.

**Why the first 249 polls read no clock.** Three landed cases count the clock's readings while a killed child dies:

- `a_child_that_never_ends_is_killed_and_reaped_at_the_deadline`
- `a_deadline_beyond_the_clock_range_ends_at_its_last_reading`
- `a_deadline_counts_from_the_reading_ahead_of_the_start`

A killed child needed up to 63 polls on a loaded host, so 250 is about four times the longest count read. A reap on the
clock alone would change those three cases. A figure read behind all 1,000 polls would only lengthen a reap.

Two more landed cases count the clock's readings up to a deadline of 50, and their child ends by itself ahead of it:

- `a_pipe_held_past_the_childs_exit_keeps_the_attempt_until_it_ends_or_the_deadline`
- `a_body_still_unread_behind_the_childs_exit_gives_no_answer_at_the_deadline`

A reap follows a kill there only where the child has not exited by the 50th reading. A process that holds a pipe behind
the child's exit causes no reading in the reap.

**On a way out by a panic** the clock is read no more. The clock can be what panicked, in the wait or in the reap, and a
second panic while the first unwinds would abort the host process. The child is killed, the 1,000 polls run, and a child
that outlives them is kept.

**Limits.**

- A reap whose first 250 polls take longer than `REAP_MS` is bounded by those polls.
- A step forward of the clock by `REAP_MS` or more ends a reap at its next reading of the clock, at the 250th poll at
  the earliest. A child that still runs is then kept.
- The three cases named above turn red where a killed child still runs at its 250th poll. The two behind them turn red on
  the same condition, and only where their child had not exited by the deadline.
- A kept child that never exits holds its place for the value's life. Eight of them refuse every call until the host
  process ends. Each refused call still takes its units in a region's window, so a caller that tries again can fill the
  window and then reads the budget's refusal instead.
- A child whose stop std has kept as its status holds its place for the value's life too, also once it has exited: no
  later attempt collects it or kills it. The platform's client is not known to ask for a trace.
- No case starts a traced child, since the call that asks for a trace needs `unsafe` or a dependency. Two cases give
  each kind of status and error to the two judgements of a reading: whether a child keeps its place, and whether a wait
  goes on. None observes that a wait, a reap or a later attempt judges a real stop that way.
- A panic of the clock inside the reap leaves the child to the 1,000 polls of a way out by a panic. The polls made ahead
  of that panic are not counted among them, so the child's state is then read up to 2,000 times behind its kill.
- No case counts the 1,000 polls of a way out by a panic, so a build that ends them at the 250th turns no case red. Two
  cases observe the rest of that way. In one, the clock panics inside the reap, the child outlives the polls and is
  kept, and a further reading of that clock would abort the case. In the other, the reap's look at the figure panics
  once the child has ended, and the way out collects the child.
- No case makes the start of a thread fail. So none observes that an attempt takes its three pipe ends ahead of its
  first thread: the case that reads the pipe ends of an entry runs an attempt whose three threads started. None observes
  either that the figure counts from an earlier reading where an attempt gives up ahead of its deadline.
- No case observes that the bound's check and its count stand under one lock, nor that a child leaves the count and
  becomes an entry under one lock. Calls that overlap would show a build without that by chance alone.
- The three threads of a child's pipes stay uncounted until the ticket behind this one. A process that the client
  started can hold a pipe, and with it a thread and its buffer, after the client itself was collected.
- A start that fails for a passing shortage of the host still ends `NotStarted`, as each failed start does.
- Only an attempt that passes the checks of form serves the kept children. Without one, a child that has exited stays
  uncollected.
- A client value that is dropped collects none of its kept children.
- The bound is one client value's. A process that builds two values has two bounds.
- The gap between a reading of the child's state and its kill, which entry 544 names for a host that ignores `SIGCHLD`,
  also stands ahead of the kill that a later attempt sends. There, a kept child's id can also pass to another child of
  the host process before a later attempt reads it, and the kill then reaches that child. A host that sets
  `SA_NOCLDWAIT`, or that has another waiter on the adapter's children, opens the same gap. The doc of `ChildClient`
  asks the host for neither.
- Tod's trace stores the class alone, so it does not show how many calls the bound refused. The crate does not record
  how a reap ended or how many polls it took. A host run that revises one of the three figures takes both from outside
  the crate.
