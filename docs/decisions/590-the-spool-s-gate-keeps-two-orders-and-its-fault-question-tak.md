# The spool's gate keeps two orders and its fault question takes no lock
Area: Intake spool

This entry builds ticket 590, an addition under the specification of durable intake (issue 53). It narrows
sentences of five entries of this directory, which keep their bytes. "The sentences of landed files" quotes each one
with what holds now.

*The gate* is the mark of one holding thread that a process keeps for each spool file, the field `gate` of the
file's entry in `INDEXES`. An append and an advancing acknowledgement take it where they begin their write and give
it back where the call ends. An *asker* is a thread that asks the gate while another thread holds it or an earlier
asker waits. *The mark* is the entry's `faulted`. A handle *dies* where it closes its connection.

## The reason

One process holds two handles on the spool's file. The service's loop acknowledges through one. The listener's
workers append through the other. A search outside the repository read what happens while 16 sources post without
pause: the loop's thread stood 77 to 79 percent of its time at two places of the spool and finished 12 to 14 events
a second, where it finishes 95 with no post. Every post was answered 202 and nothing was lost.

- An acknowledgement that found the gate held slept 100 microseconds and asked again. Nothing ordered it against the
  next append, so it got the gate only where one of its questions fell between two appends.
- The loop's fault question, `is_dead`, took the producer handle's mutex, which a worker holds for a whole append
  with its sync.

## The fault question reads two flags

1. **The handle's flag, `dead`.** It is stored under the handle's mutex, behind the close of the connection, at two
   places: in `lock`, where a call's entry finds the handle lowered or the file marked, and at the end of `run`, where
   the call closed the connection. A call closes it by a fault, by a failed copy behind a commit, or because its
   rollback left the transaction open. Nothing clears the flag.
2. **The file's flag, `fault_flag`.** `Indexed::mark` sets the mark and this flag under one hold of the lock of
   `INDEXES`. It has two callers. `Indexed::meets` calls it where the engine answers an I/O error on a file that holds a
   lowered commit. The last close, in `IntakeSpool::drop`, calls it where its open or its sync of the emptied log fails
   on such a file. Nothing clears the flag. Every handle of the file holds a clone of it. A question asked behind the
   mark reads `true`. A question that races the mark may read either answer.
3. **`is_dead`** answers `true` where either flag stands. It takes no lock and closes no connection.

What a caller reads:

- A question during a call answers at once and reads `false`, also where the handle dies inside that call, unless the
  file is marked. From the mark on it reads `true`, also ahead of the call's return. The next question behind the
  return of a call in which the handle died reads `true`. The loop asks behind each step and each wait, so it reads a
  death one pass late at most, with no wait.
- A handle whose file is marked reads `true` with no call before it, as before. Its connection closes at its next
  call and no longer at the question.
- A handle that an unwound call left lowered reads `false` until its next call. That call closes the connection and
  answers the closed handle's text, as before. Only an acknowledgement lowers, so the producer's handle is never
  lowered. The loop's next call on its handle is its next read of the spool.

The file needs a flag of its own: without it, a handle whose file a peer marked would read `false` until its next
call. The ticket gave the last close's mark no flag, since no question follows it. A handle that joined inside that
close can still ask, so the lead's ruling of 28 December 2026 has that mark set the flag too.

## The gate's two orders

`Share::turn` holds both orders. `begin` calls it once, ahead of the first `BEGIN IMMEDIATE`. The entry gains the
queue of the threads of waiting appends and the count of waiting acknowledgements. One condition variable,
`RELEASED`, stands beside the list of files.

- **Appends keep the order of asking.** An append that finds the gate held by another thread, or free with an earlier
  append or a waiting acknowledgement, joins the back of the file's queue. The front of the queue alone takes a free
  gate.
- **An advancing acknowledgement stands in no queue.** At a free gate it takes the gate at once and reads the clock no
  more often than before. At a gate that another thread holds, it waits apart and takes the gate once it is free. The
  front of the queue stands back for it. So under appends without pause a waiting acknowledgement takes the gate at
  each release. Of two waiting acknowledgements either takes a free gate, and the other takes the next.
- **The wake.** `Gate` gives the gate back where the call ends, on a return and on an unwind, and then wakes every
  waiter. A thread that waits for the gate sleeps until a wake or its own timeout, and polls nothing.
- **A nested call.** A thread that already holds the gate passes with no queue entry.
- **The timeout.** One clock from the write's begin bounds the wait at the gate and the tries on the engine's lock
  together. An append whose time has passed, and which stands behind an earlier append or at a held gate, leaves the
  queue, wakes the waiters and answers `Unavailable`, "begin the write failed with code 5", with its handle kept.
  An append at the front of the queue that stands back for an acknowledgement takes the free gate where its own time
  has passed. An acknowledgement whose time has passed takes a free gate, and answers busy only where another thread
  holds the gate at that instant.
- **The engine's own lock** stays as it was: a thread that holds the gate tries each 100 microseconds up to the
  handle's timeout where another connection holds the write lock, and keeps the gate meanwhile.
- **What takes no turn.** A read takes no gate. The last close takes a free gate or none and never waits.

What the gate leaves unordered: two waiting acknowledgements among themselves, an acknowledgement that finds the gate
free against the appends that wait, and every connection outside the process.

## The bound that is weighed and not built

The ticket asked for a bound on the loop's turn: an acknowledgement at a held gate takes it behind 16 appends, or 5
ms behind the last wake where the appends end. The lead's ruling of 27 December 2026 leaves both constants out. The
rows are an outside search's preview on scratch forms, one run each where one figure stands. They are no promise and no
measurement of this change. A day is 86,400 events that 16 sources lay without pause on a root of 50,000 events, read
until all are level. The default branch's row was read at `8257a110fe50`. The day of 1,140.0 s and the days of both
bounds were read at `4184deea1a34`.

| The form | Seconds to level | A post's longest while the events are laid |
|---|---|---|
| The default branch | 1,229.1 | 63.5 ms |
| A turn with no bound, two days | 1,140.4 and 1,140.0 | 286.7 and 264.2 ms |
| One turn in 4 appends | 1,138.2 | 275.0 ms |
| One turn in 16 appends | 1,160.1 | 49.6 ms |

The last column is the longest post of each day. It shows the direction of the cost and no share of the posts. This
entry holds no percentile of them.

- In these rows the bound of 16 is the better one for a post's longest: 49.6 ms against 286.7 and 264.2 ms with no
  bound.
- The turn with no bound, beside the three other forms of the same cycle, held 36 seconds with a post over 100 ms while
  the events were laid.
- Where the blob compartment's copy pass was put off while arrivals came, no second of three lays held such a post.
  Issue 600 states the longest post of three such lays: 46.8, 46.3 and 31.6 ms.
- Under that put-off, the search read a bound of 16 and of 24 appends. The listener's side stayed as it was, and the
  loop lost passes. This entry holds no figure of those runs: no seconds to level, no longest post, no count of
  passes and no count of runs.

The ruling rests on the last point: once the copy pass is put off, the bound costs the loop its turns and gives the
listener nothing. That is an outside preview of a build that this change does not hold. The put-off is issue 600, which
builds another form than the search's. Where issue 600 does not land, the bound returns as a ticket of its own.

The effect of this change on the service is unmeasured: no reading of this build stands with posts against a started
service. The measures `burst_intake` and `oldest_pending_age` come from one thread on one handle, so neither reaches the
wait at a held gate.

## Other forms weighed

- *An acknowledgement in the queue of the appends.* It waits behind every append that asked ahead of it. The loop
  then takes one turn for each append that stands in the queue.
- *An acknowledgement held at a free gate* until appends end. The search's form did so. It makes a loop with no
  posts beside it wait, so this form takes a free gate at once.
- *A condition variable for each file.* The list of files is one mutex, and a process holds one or two spools. One
  condition variable beside the list wakes each waiter of the process, and each looks at its own file again.
- *A flag for the handle alone.* A handle whose file a peer marked would then read `false` until its next call.
- *The question behind a try of the handle's mutex.* A failed try says nothing on a file that a peer marked.

## The cases and their red runs

The gate's cases stand in `crates/tod-intake-spool/src/tests/turns.rs` and the first case in
`crates/tod-intake-spool/src/tests.rs`. A call that a wrong build can stall runs on a thread of its own, and the case
waits for its answer on a channel for at most 10 s, which a passing run never reaches. Each wrong build ran alone in
a scratch copy.

| Row | Case | Red on |
|---|---|---|
| G1 | `is_dead_answers_during_a_call_in_flight_and_reads_the_call_s_end_behind_it` | the question under the handle's mutex; a flag that is never stored; a flag stored at a call's entry alone |
| G6 | `an_append_behind_an_earlier_asker_answers_busy_at_its_timeout_and_leaves_the_queue_as_it_stood` | a gate that lets an append pass one that asked ahead of it; the newest asker first; a busy answer at the gate that leaves the handle's busy timeout at 0 |
| G7 | `an_append_that_waits_goes_on_where_the_gate_s_holder_unwinds` | no wake where the holder ends by a panic |
| G8 | `a_zero_timeout_at_a_gate_that_no_thread_gives_back_answers_busy_and_queues_nothing` | a timeout that no longer answers |
| B1 | `a_waiting_ack_takes_the_first_release_and_the_appends_follow_in_the_order_they_asked` | an acknowledgement in the order of asking; the newest asker first; a wake that reaches one waiter |
| B2 | `a_waiting_ack_goes_on_at_a_release_that_no_append_waits_for` | a release that wakes the front of the queue alone |
| B3 | `an_ack_whose_time_has_passed_takes_a_free_gate_and_answers_busy_at_a_held_one` | busy at a free gate where the time has passed; a busy answer at the gate that leaves the handle's level at `NORMAL` |
| B4 | `an_ack_waits_at_no_gate_that_it_finds_free` | an acknowledgement that waits at a free gate for a wake, and one that waits 1 ms there |
| B5 | `an_append_that_finds_the_gate_free_stands_back_for_a_waiting_ack` | an append that does not stand back |
| none | `an_append_that_stands_back_takes_the_free_gate_at_its_timeout` | an append that stood back and answers busy at its timeout |
| none | `two_waiting_acks_each_take_a_release` | a count of waiting acknowledgements that never passes 1 |
| none | `an_append_whose_time_passed_at_the_gate_tries_the_engine_s_lock_once` | a second clock for the tries on the engine's lock |
| none | `a_question_inside_the_close_of_a_handle_s_connection_reads_false_and_true_behind_the_call` | a handle's flag stored ahead of the close of its connection |
| none | `a_question_inside_the_call_whose_fault_marks_the_file_reads_true_on_each_handle` | a file's flag stored at the end of the call that marks the file |
| none | `a_waiting_ack_goes_on_where_the_gate_s_holder_unwinds_beside_a_waiting_append_and_alone` | a wake that reaches one waiter where the holder ends by a panic; a wake there only where an append waits |
| none | `a_read_at_a_gate_that_no_thread_gives_back_answers_and_queues_nothing` | a read that takes the gate |
| none | `an_append_behind_an_earlier_asker_answers_busy_at_its_timeout_through_every_wake` | a timeout that a wake restarts |
| none | `an_ack_that_answers_busy_at_a_held_gate_leaves_the_other_waiting_ack_counted` | a count of waiting acknowledgements that is taken down twice |
| none | `a_last_close_whose_sync_fails_and_whose_restore_is_refused_leaves_the_file_s_flag_standing` | a file's flag that a later mark clears |

A flag stored at a call's end alone is red in the two landed cases of a lowered handle and in the row `poll-first`
below. A file's flag that is never set is red in the landed case
`handles_that_joined_ahead_of_the_mark_close_at_their_next_call`. A last close that sets the mark and no flag is red in
the row `lowered-failing` of
`a_sole_owner_s_last_close_syncs_the_emptied_log_once_and_a_failed_sync_marks_a_lowered_file`, where the joined handle
is asked ahead of any call on it. A question that closes a lowered handle is red in the
row `poll-first`. B1 has one append that asks ahead of the acknowledgement and three behind it. With no append ahead of
it, an acknowledgement in the order of asking takes the first release too, and a wake that reaches one waiter reaches
it first.

Six cases need a process in which no other case releases a gate, since every spool file of a process shares
`RELEASED`. The third scene of B3 and the case of the append that stands back until its timeout free the gate by
hand with no wake. The red runs of G7, B1, B2 and
`a_waiting_ack_goes_on_where_the_gate_s_holder_unwinds_beside_a_waiting_append_and_alone` need a waiter that no other
release wakes. Nextest gives each case a process of its own, and the six are judged there. Under plain `cargo test` a
sibling case's release can wake such a waiter early, so a case can pass without the step it checks. The system can also
wake a waiter without a notification. B5 plants a pending acknowledgement at a free gate. It wakes the waiting append,
observes that the append waits again, and consumes the planted registration inside the acknowledgement's commit hook.
The acknowledgement's gate release then lets the append proceed.

Two landed cases change:

- `is_dead_on_a_shared_handle_waits_for_the_call_in_flight_and_reads_its_end` is replaced by row G1. It held that the
  question waits until the call gives the handle back and then reads `true`. Now the question answers inside the call
  and reads `false` there, and `true` behind the call.
- `a_handle_left_lowered_reads_as_closed_behind_its_first_call_which_changes_nothing_stored`, in its row `poll-first`
  alone. The row sets the handle's lowered mark by hand and asks with no call. It read `true`. Now it reads `false`
  with the connection kept, and `true` behind the handle's next call, which answers the closed handle's text. The case
  was named `a_marked_handle_reads_as_closed_at_once_and_its_first_call_changes_nothing_stored`. Entry 420 names it so
  and keeps its bytes.

A third landed case, `a_sole_owner_s_last_close_syncs_the_emptied_log_once_and_a_failed_sync_marks_a_lowered_file`,
gains one reading and keeps the others. A handle that joined inside the close answers `is_dead` with no call before
it: `true` in the row `lowered-failing`, `false` in the rows `lowered-passing` and `unlowered-failing`.

## The sentences of landed files

Each quoted text keeps its bytes where it stands.

`306-a-dead-spool-handle-ends-the-host-as-a-store-s-fault-does.md`:

> It reads the connection slot that the handle already keeps, under the handle's own lock, and changes nothing.

Now `is_dead` reads the handle's flag and the file's flag, takes no lock and changes nothing.

`219-the-handlers-handles-are-fields-of-the-wired-value.md`, on the read's wait:

> The read takes the handle's lock, so on the shared handle it waits until it holds that lock: behind the call in
> flight on a listener's worker, with its busy timeout, its commit and the checkpoints that follow the commit, and
> behind every call that takes the lock ahead of it. No deadline bounds that wait, and the lock keeps no order among
> its waiters. A case of the spool's unit tests holds the wait behind one call with no clock, ordered by a commit hook
> and by the reading thread's state.

Now the read waits for no call. A handle that dies inside a call reads `true` behind that call. The case G1 holds the
answer inside one call, ordered by the same commit hook. The handle's lock keeps no order among the calls that wait
for it, as before.

The same file, on the loop's check:

> From this change the idle period bounds the wait ahead of the loop's check alone: the check then takes the locks of
> the producer handle and of the record and blob store handles, which listener workers' calls hold or take first,
> with no deadline and no order among the waiters.

Now the check takes no lock of either spool handle. The sentence stands for the record and blob store handles.

`161-every-checkpoint-a-handle-runs-copies-every-frame-or-none.md`:

> The tries give no order among waiting writers; the pull request's figures show that an acknowledging handle beside a
> producer's burst gets the lock.

Now the gate orders the writers of one process ahead of their first try, as "The gate's two orders" states. The tries
give no order among writers of several processes.

The same file:

> With four producers on one spool, a writer that has just committed can try again immediately while a waiting writer
> sleeps between tries. The policy does not guarantee an order among writers or an upper bound on a producer's tail
> latency.

Now the first sentence holds for producers in several processes. In one process an append that has just committed
joins the queue behind the appends that wait. The second sentence holds across processes. No upper bound on a
producer's tail latency is added.

The same file, on a write's own tries:

> An `append` and an advancing `ack` read their connection's busy timeout immediately ahead of `BEGIN IMMEDIATE`, so an
> acknowledgement that returns ahead of its write transaction reads no timeout; they set it to 0 and run
> `BEGIN IMMEDIATE`, and while the answer's primary code is busy and less than that timeout has passed since the first
> try, they wait one step of 100 microseconds and try again.

Now the take of the gate stands between the read of the timeout and the first `BEGIN IMMEDIATE`, and the clock starts
ahead of the gate. The tries and their step stand.

`67-append-read-and-ack.md`, on a held lock:

> Every connection waits on a held lock through the engine's default busy handler, which sleeps with a growing backoff
> and keeps no queue, so under producer load an `ack` can wait its whole busy timeout and answer `Unavailable`; the
> kernel's next chunk acknowledges again.

Now this holds against the writers of another process, with the crate's own tries in the place of the engine's handler,
as entry 161 has them. Against the appends of its own process a waiting acknowledgement takes the next release.

> Calls on one handle run one at a time behind its mutex, and the busy timeout bounds each call's wait for the engine's
> lock alone, so each producer thread takes a handle of its own.

Now the timeout bounds the wait at the gate and the wait for the engine's lock together, and still not the wait at the
handle's mutex. Entry 219 ended the last clause for the service's intake.

`420-the-spool-s-acknowledgement-commits-with-no-sync-of-its-own.md`, on the gate:

> At each try of the busy loop `begin` takes the gate for the calling thread, or finds it its own, and reads the mark,
> and only then runs `BEGIN IMMEDIATE`; a gate that another thread holds answers as the engine's busy lock does, so the
> loop tries again each `STEP` until the connection's busy timeout has passed and answers `Unavailable`, "begin the
> write failed with code 5", with the handle kept.

Now `begin` takes the gate once, through `Share::turn`, and reads the mark as it takes it, ahead of the first
`BEGIN IMMEDIATE`. The thread then holds the gate through every try. At a held gate the call waits for a wake instead
of a try each `STEP`, up to the same timeout and with the same answer.

The same file, on the handle's own marks:

> *Two marks.* `IntakeSpool` holds two `AtomicBool` fields, each `false` from `admit_as`, the one constructor, also for
> the handle that `create` returns.

Now the handle holds a third, `dead`, and a share of the file's `fault_flag`. The two marks keep their meaning.

The same file, each sentence that has `is_dead` take the handle's lock or close a connection:

> A handle whose level does not read back as `FULL` is closed inside the lock, and a handle that a call left lowered is
> closed at its next call or at `is_dead`.

Now such a handle is closed at its next call or at its drop.

> Narrows it: `is_dead` takes `lock`, which closes a connection whose file is marked or whose lowered section is open,
> so such a poll closes the connection.

Now `is_dead` takes no lock, and no question closes a connection.

> Where `lock` finds the mark standing, an earlier call of the handle did not reach its set-back (it unwound inside its
> lowered section, and `lock` takes a poisoned lock as it is), so `lock` drops the connection, `is_dead` reads `true`,
> and `run` answers the closed handle's `Unavailable`: no call of the handle runs on a connection that was left at
> `NORMAL`.

Now `is_dead` reads `true` behind the call that found the mark standing, and `false` ahead of it.

> Its rows hold that `is_dead` reads a marked handle as closed with no call before it, and that an `append` or an
> acknowledgement as the first call on a marked handle answers the closed handle's text and leaves `last` and `acked`
> as they stood.

Here a marked handle is one whose own `lowered` stands. Now the row `poll-first` reads `false` with no call before it
and `true` behind the next call. The other two rows stand.

> `is_dead` calls `lock`, and `lock` drops the connection of a handle whose `lowered` stands, so the slot's reading is
> the one that holds that `settle` closed the connection inside the call.

Now `is_dead` drops no connection. The slot's reading holds what it held.

> the set-back on every return, `Fault::Lowered`, and the mark `lowered` that `lock` reads for `run` and `is_dead`: a
> call that unwinds inside its lowered section releases the lock with the mark standing, and the handle's next call
> closes it

Now `lock` reads `lowered` for `run` and for the drop.

> `lock`, which every call and `is_dead` take, reads the mark at the call's entry, and a write reads it again inside the
> gate ahead of its transaction, where `begin` answers `Fault::Closed`.

Now every call and the drop take `lock`. `is_dead` reads the flag that is set beside the mark, and it leaves the
connection to the handle's next call.

> The handle's next call, or `is_dead`, reads the mark in `lock`, drops the connection inside the lock, and the call
> answers `Unavailable`, "the spool handle closed after an engine error"; so does every later call.

Now the handle's next call does so, or its drop, and no question does.

> An ordinary call on a live handle takes the process-wide `INDEXES` mutex three times for a read, four for an `append`,
> five for an advancing acknowledgement and six where its handle has synced and `ack` reads the mode, and once more for
> each further try of `begin`; the cost of those takes is unmeasured.

Now a further try of `begin` takes that mutex no time, and a call that waits at the gate takes it once more behind each
wake. The other counts stand.

## Limits

- The order is among threads of one process at one file's gate. Against another process's connection the tries keep no
  order.
- A lowered acknowledgement holds its handle and its lowered level while it waits for the gate, as it held them
  through the sleeps.
- One wake at a gate's release wakes every waiter of the process. Each looks and waits again.
- The workers' order among themselves is unchanged. In the service a worker takes the mutex `appending` of the health
  state ahead of its append, and that mutex admits one append at a time in no order of arrival. So the wait may move
  there. Callers that share one handle wait at the handle's mutex, which keeps no order either.
- Under appends without pause a waiting acknowledgement takes the gate at each release, and one that finds the gate
  free takes it ahead of the appends that wait. A thread that acknowledges again and again with no work between two
  calls can so keep an append waiting up to the append's timeout. The service's loop does the work of a step between
  two acknowledgements.
- Two or more threads that acknowledge again and again, each through a handle of its own, can have an acknowledgement
  waiting at every release. An append then goes on only at its own timeout: it takes a gate that is free at that
  instant and answers busy at a held one. The service acknowledges from one thread.
- An acknowledgement whose timeout is shorter than the hold it meets reads busy. The service's timeout is 5 s.
- The listener's tail is the price of a loop that takes the spool while posts arrive. The length of a hold and the
  posts' wait are unread on this build. In the outside search, whose form also held an acknowledgement at a free gate,
  one hold over 156,400 posts reached 50 ms. In its slow seconds the loop's syncs of the blob compartment's main file
  shared the volume with the appends' syncs of the spool's log, and the posts waited at `appending`.
- No case plants a holder that ends without a return or an unwind. Such a gate answers each asker busy at its timeout.
- B4 counts entries into the condition-variable wait for its file over twenty uncontended append and acknowledgement
  pairs. The counter exists only in unit-test builds. It detects even a wait that ends before another thread runs.
- No case tells the wake that an append gives where it leaves the queue at its timeout. From the code, no waiter rests
  on it: an append leaves only a held gate, whose release wakes every waiter, or a place behind an earlier append.
- Untested, each a later row: a second process at the spool; `appending` handed on in the order of arrival; fewer than
  16 posting sources; a checkpoint of the blob compartment at another threshold.

The formal map selects none of the change's paths. The change alters no record's stored shape, no stored enum, no
record kind and no stored field's meaning.
