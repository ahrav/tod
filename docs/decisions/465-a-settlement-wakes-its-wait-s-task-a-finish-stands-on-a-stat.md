# A settlement wakes its wait's task, a finish stands on a state that passed its protected check, and a stored answer holds at the call's last new read
Area: Simulation rig

The rig judges three more things about the kernel on the cases it lists: what a settlement makes of its wait's
task, whether a finishing commit beside owner links stands on a state that passed the protected check inside
the call, and whether an answer that a fenced verb reads from stored rows, and a dispatch's `Denied(Publish)`,
agree with the store at the call's last new read. The rules are obligations on the states that the listed cases
reach; the entry adds no record to the catalog of issue 17. With the oracle off no rule judges and no watch
opens, and both settings give one digest.

**The rule `woke`.** `slot::wakes(task)` returns the row that a settlement of one of the task's waits leaves: a
`Waiting` task is `Pending`, a `Running` task has `woken` set, and a task in any other state is unchanged.
`slot::woke(before, after)` reads the snapshots around a judged change. Each wait that is `Open` in `before` and
`Completed` or `TimedOut` in `after`, the two states that the kernel's settlement writes, counts one premise of
`woke` and judges two clauses. `woke.task`, at the key of the wait's task: its row in `after` equals `wakes` of
its row in `before`. `woke.put`, at the key of each task row whose store version differs between the two: only
a settled wait's task moves, and only where `wakes` changes its row; a change judges each moved row once. A change
that settles no wait, that cancels one, or that stores a wait already settled counts no premise. `Run::judge`
joins the rule for every judged change that has an earlier snapshot, under any verb's mark and under none.

**The clause `admitted.finish`.** `Rules` gains `finished`, which `Engine::after` sets in its arm of an applied
finishing step where the commit puts the lease's task and the world holds owner links, the condition under which
that arm counts its finish witnesses. For such a change `Run::judge` reads the window of the finishing slot's
held ground of stage `Protected`, behind that ground's take of the judged snapshot, and joins
`slot::finished(mark, window)`: one premise of `finished`, and a failure of `admitted.finish` at the key of the
lease's task where the window is present with `passed` clear, so that no state from the verb's start mark through
its own commit passed the protected check. An absent window fails nothing. This is the landed ground `Unproven`
read at the bit that `finish_class` does not read, and the rule adds no ground, stage or field of `Held` or
`Window`.

**The windows judged under the lock.** `Run::judge` tests each open `Held` against the judged snapshot inside the
lock scope in which it stores that snapshot as the run's last. The window read of `finished` and the watch's take
of its answer stand in that scope. From here on a predicate that `Run::judge` runs reads the snapshot alone and
calls no method of the engine. No digest of a listed case moves by this change. It replaces this sentence of
`426-a-size-refusal-of-a-bind-a-mark-and-a-finish-is-a-refusal-on.md`, which keeps its bytes:

> By the lead's ruling on finding C13 of round 1 on pull request 435, the judge takes the open windows out of the
> engine's core in one lock scope, tests their grounds against the snapshot with the lock released, and puts them
> back in a second scope, so the engine holds no lock across a predicate.

There are three reasons. One form serves the windows and the watch, and the watch takes its answer under the
lock. A predicate that reached the engine fails at its first run by `try_lock`, where a map taken out of the core
can be read empty with no word once a second thread exists. And it is the smaller code.

**The read hook.** `ports::Reading { asked, rows }` is one answered read of a slot's record store. `asked` is
`Asked::Row` for a read by key, or `Page(IndexEntry, Option<Key>)`, `Pending(CorrelationId, Option<EventId>)` or
`Open(TaskId, Option<CorrelationId>)` for a page: what was asked for and the key it was asked behind. `rows` holds
each returned key with its store version, and an absent key with none. Readings are equal by both, so the same
key at another version is a new reading. `Engine::reading(slot, read)` takes the reading as a closure and has an
empty default body, so a `Reading` is built only where an engine keeps it. `Gate::reading` calls it behind the
gate's pass, which admits a live slot alone, and `world::Watch` forwards it. The slot's record store wrapper
reports once behind each `Ok` of `get`, `pending_events_by_correlation`, `open_waits_of_task` and `records_with`:
each passes the gate as before, reports, then answers. A failed read and every other method report nothing.

**The watch and `Found`.** `ports::Found` is what the stored rows give a verb as its answer: `Sent`,
`Stored(WaitState)`, `Settled(OperationState)` or `Denied`. `slot::found(view, task, token, verb)` gives nothing
unless the task's row in `view` is well-formed, has a lease holder and holds the granted `token`. For
`RequestEffect(to)` it gives `Sent` where an operation of the task to `to` stands past `Intended`. For
`RegisterWait(id)` it gives `Stored(state)` where the wait is stored for the task. For `Dispatch(id)` of the
task's own operation in its compartment it gives `Settled(state)` in `Confirmed`, `Failed` and `Unknown`, and
else `Denied` where the store is paused, the chain from the task's scope does not resolve, one of its scopes is
paused or lacks the grant to publish to the operation's destination, or the task is exposed and has read a private
row. This is the kernel's admission of a send, stated on a snapshot; it reads no payload.

`engine::Sought { task, token, verb, last, fresh, reads }` is the watch of one slot in `Core.sought`. With the
oracle on, the start mark of a leased `RequestEffect`, `RegisterWait` or `Dispatch` opens it with `last` and
`fresh` as `found` in the run's last judged snapshot, and every start mark drops the slot's earlier one. That
snapshot holds the store's records at the mark: the judge builds one behind every applied commit of a slot, and
every record change of a listed case is such a commit. A mark ahead of the run's first judged snapshot opens no
watch. `Run::judge` sets `last` to `found` in each judged snapshot. `Sought::read(reading)` is the cut: a reading
equal to none that the call has made sets `fresh` to `last` and is kept in `reads`, and a repeated reading changes
nothing. `Run`'s `reading` hands a reading to the watch of a slot that has a verb in flight. The watch ends at the
slot's own applied commit and at its `Deliver` or `Lookup` call, which `Engine::before` sees ahead of the grant:
behind either the verb's answer no longer comes from stored rows alone. The watch outlives the verb's end mark, so
the role reads its cut behind the call, and the next start mark of the slot drops it. `Engine::found(slot)` has
the default body `None`, and `SlotContext::found()` gives nothing where no watch stands, else `fresh`. A role's
check passes where no watch stands, as behind the call's own commit.

**The roles' checks.** `roles::found(ctx, answer)` fails the run with clause `answer.found` where a watch stands
and gives another answer than `answer`. The run role checks `Found::Sent` behind an `Ok` of its
`request_effect`, and `waits::register` checks `Found::Stored(state)` behind an `Ok(state)` of its
`register_wait`; a step that carries the intent or the wait is unchecked. `roles::settled(ctx, operation, sent)`
judges the run role's `dispatch` behind its fenced call: `Ok(state)` checks `Found::Settled(state)`,
`OutcomeUnknown` checks `Found::Settled(Unknown)`, and `Denied(Publish)` checks `Found::Denied` and else fails as
`unclassified-error` with the error's text. Every other answer is unjudged. `settled` judges no `Denied(Publish)`
where the stored operation's destination is owner-bound (`tod_core::message::is_owner_bound`): the kernel also
denies a send there where the payload's header names another task or scope, and `found` reads no payload. No
listed case sends there. This changes the sentence of the entry of issue 426 that reads

> The independent build's judge of a denied send waits with the unit that cuts a window at the call's last new
> read: no worded row fails by it at this head, and `Denied(Publish)` stays a refusal by `classify`.

A dispatch's `Denied(Publish)` now passes `roles::settled` ahead of `classify`, which still takes it as a refusal.
The same entry's two sentences on what waits with this unit read

> The key of a `Get` and the walk's counters wait with that unit's record of a call's reads, so no test of
> `ports.rs` moves.

and

> The window that opens on the last judged snapshot waits with the judges of a call's answer, so the engine builds
> one snapshot of its own at each bind, dispatch and finishing step.

The key of a `get` lands in `Reading`. The walk's counters and the window that opens on the last judged snapshot
still wait, each with the ticket that first changes its code, and no test of the test module of `ports.rs` moves.

**The oracle switch.** In `28-the-oracle-switch-and-the-cost-of-a-snapshot.md`, the exception that the entries of
issues 425 and 426 state holds for the roles' checks as well. With the oracle off no watch opens, `answer.found`
judges nothing, and a dispatch's `Denied(Publish)` is a refusal by `classify`. With the oracle on, a
`Denied(Publish)` where a watch stands and gives another answer than `Denied` is an unclassified error; a
denial that matches its watch, a denial where no watch stands and a denial of an owner-bound send stay refusals.
The doc comment of `report::Oracle` keeps its text, and this entry states the exception.

**The order of `dispatch`'s answers.** `24-the-oracle-stays-neutral-where-the-contract-is-open.md` ends with the
sentence

> No rule reads what the first `dispatch` that meets an unknown outcome returns, the order of `dispatch`'s
> refusals, or the result of a claim by the current holder or at the exact instant of expiry.

The denial judge and `answer.found` now read part of that order, as
`11-dispatch-answers-from-an-operation-s-state-only-while-its-ta.md` gives it for the reference kernel: the
fence stands ahead of the operation's state, and a stored `Confirmed`, `Failed` or `Unknown` answers from the
state alone ahead of `Denied(Publish)`, which `found` gives only beside an `Intended` or a `Dispatched`
operation. The sentence's other clauses stand: the watch ends at the slot's `Deliver` or `Lookup` call, so the
first `dispatch` that meets an unknown outcome stays unjudged, and no rule reads a claim's result. A kernel ticket
that moves `Denied(Publish)` in that order changes the arm of `Dispatch` in `found` with it.

**The witnesses' equality.** The landed test `every_dev_seed_passes_and_restores_each_move` of
`tests/authority.rs` compared the two runs of each sweep seed by their digests alone. It now also asserts that
their witnesses are equal, as the span case's test does. The wrong build that shows why lowers, with the oracle
off, the witness count `authority.send_denied` by one at the run's end where it stands at 3 or more. The trace
holds no witness count, so every digest stays equal under it, and before this line every test of the package
passed it. At this head it makes the two runs' witnesses unequal at 8 of the 64 sweep seeds, where the
unchanged rig holds them equal at all 64.

**The control.** `engine::tests::rules::a_send_to_the_owner_that_its_header_alone_denies_is_left_unjudged` runs
one slot with the pump and a role that binds and claims the first arrival's task, at seed 0 under `calm`, where no
fault is drawn. The host puts each scope row of the task's chain again with the grant to publish to the owner, the
role requests an effect to the owner, the host puts the nine bytes `no header` as a blob and names it as the
operation's payload, and the role's dispatch is denied by the header check alone while the watch stands on no
answer. The host's commits go through the unwrapped host handle and are not judged, so the watch opened on the
snapshot of the request's commit, which holds the grant; the swap changes a field that `found` does not read. The
control ends by `cancel_task`, since the kernel has no verb that cancels an operation, and the end rule accepts
the operation left `Intended` beside its cancelled task. Its twin,
`a_denied_send_whose_stored_rows_admit_it_fails_as_an_unclassified_error`, takes the same acts to another
destination, where the role's dispatch answers `Denied(Publish)` under its mark without calling the kernel while
the stored rows and the judged snapshot both grant the send: the watch stands on no answer, and `settled` fails as
`unclassified-error` with `Denied(Publish)`. The twin shows the judge's failing branch on a wrong answer.

**The cost.** With the oracle on, a watched call builds one `Reading` for each of its answered reads, and each
judged snapshot takes one `found` for each slot's watch. With the oracle off no watch opens and no `Reading` is
built.

**Limits.** The watch ends at the slot's applied commit and at its `Deliver` or `Lookup` call, so an answer that
rests on a commit or a destination call inside the verb is unjudged. The owner-bound arm leaves a denied send to
the owner unjudged. A commit through the host handle is not judged, so a watch that opens behind one stands on the
snapshot ahead of it, and `woke` counts a task row that such a commit put ahead of a judged settlement as moved.
A dispatch's stored answer is judged in few lines: an earlier text counted 7 of 11,264. At this head a scratch
build that prints each comparison of a role's check counts a dispatch's `Ok` against a stored `Settled` in 7 lines
of 11,264 and a `Denied(Publish)` against a stored `Denied` in 484, all of the second in
`sim::i4::a_bind_and_a_send_commit_under_the_stored_authority`; no witness of the repository counts them. Two states that no listed case reaches give
`found` nothing while the unchanged kernel answers a request `Ok` with no commit: an `Intended` row with too few
store versions left for a send, and a sent operation that another task of the same finding stored. A scenario that
reaches one brings its arm.

**What waits.** Each has no line here. The clause `reads.room`, on a finishing commit's reads of the counted rows
past its room, waits for the probe of the rig's rows once both tickets of this round have landed, or sooner for a
kernel ticket that changes what a finishing step reads. A role that steps one worker of the kernel over its slot's
gated ports waits for a later ticket of the round. A clause on a timeout stored beside an unread answer waits for
the decision panel's words, asked on a built clause and its rows with the worker role's ticket. A scenario with a
stray role waits for a scenario of the landed rig. The other rows of the rig's list of later work wait each for
the ticket that first changes its code.

**Doc comments the comment check refused.** Each was refused by the worker's comment check, so it is left out or
stands at its base wording, and this entry says what it would have said. `slot::finished` has no doc comment: it
judges a finishing commit beside owner links by the `Protected` window of its slot as the commit's judged
snapshot leaves it, as the paragraph "The clause `admitted.finish`" states. `Engine::found`, `ports::Found` and
the field `Core.sought` have none: the paragraph "The watch and `Found`" states each, and the lifetime of a watch
that the doc of `Sought` would add. The doc comment of `Run::judge` and the module doc of `engine.rs` keep their
base wording, which says the engine releases its lock before a predicate; the paragraph "The windows judged under
the lock" states the exception, and the start mark's `found` stands under the lock as well. The doc of
`Rules.finished` names the locals `done` and `self.world.judged()` of `Engine::after`: it holds the mark of a
finishing step whose applied commit puts the lease's task in a world with owner links. The doc of
`Engine::reading` says the wrapper calls it behind a successful key or page read: the paragraph "The read hook"
names the four methods that report.
