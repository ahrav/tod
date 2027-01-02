# A source read judges its lease once more behind the connector's call
Area: Kernel verbs

Ticket 476 has `Kernel::read_connector` ask `Kernel::running` a second time, behind the connector's call and ahead of
the keep, and return its error. A claim or a cancel of the task inside the call then ends the read before anything of
the answer is stored or handed on. The source read stands in "The host's list holds each connector's declaration and
one host function reads a source" (`449-the-host-s-list-holds-each-connector-s-declaration-and-one-h.md`) and the
question in "A question answers from a task's kept reads under current access and states what it reused"
(`450-a-question-answers-from-a-task-s-kept-reads-under-current-ac.md`). This entry narrows the sentences of both that
it quotes below, and those files keep their bytes.

## The reason

The lease was judged once, as the read began, and a connector's call can take as long as its source does. The one later
check was the fence of the kept note's commit, which stands behind the put of the blob and which only a kept answer
reaches. An independent measurement on the default branch, which ticket 476 reports, laid a claim or a cancel inside the
call and found three effects:

- a part's or a lagging answer's bytes were handed to the old holder;
- a question wrote its statement under the old holder's run;
- a complete answer left its blob in the store with no note.

## The form

One line of `read_connector`, `self.running(lease)?;`, between `registered.read(read)` and the keep. The second judging
is the first one's function, so its errors are the same: `LeaseLost` for a token that a later claim replaced,
`TaskCancelled` for a cancelled task, `IllegalTransition` for a task that left `Running` under the same token. A failed
get of the task row ends the read in `Unavailable`, and so does a failed commit of the fence check that a replaced token
makes. The function also answers `NotFound`, `NotLeased` and `Contended`; no kernel path is known that reaches one of
them behind a passed first judging. A question that made the call ends in the same error, with no statement.

This holds for each cover and each declaration, since the line stands ahead of every branch on the answer. The
connector's log still holds the request, and the gate's fact that the read committed ahead of the call stands.

Three cases of the `connectors` target read it, with one test connector that runs a given step inside its `read` and then
answers. `a_claim_inside_the_call_ends_the_read_with_nothing_put` claims the task for a second worker behind the
lease's expiry while a complete answer of a `Durable` connector is on its way.
`a_cancel_inside_the_call_ends_the_question_with_no_statement` cancels the task while a question's part is on its way.
`a_park_inside_the_call_ends_the_question_with_nothing_kept_and_no_statement` parks the task under the same token
before the connector returns a complete answer. The question returns `IllegalTransition` and stores neither the answer
nor a statement. With the check omitted, the claim case puts one blob, the cancel case writes a statement, and the
park case keeps the answer and writes a statement.

## The cost

One get of the task row for each read that reaches its connector. The code gives that count, and it holds on every host.

The times are those that ticket 476 gives from an earlier measurement: 3.3 to 3.7 microseconds on the SQLite record
store, where a part's read went from 25.9 to 29.5 microseconds, and 0.11 to 0.15 microseconds in memory. The ticket
names no host, build profile or count of runs for them, and no time was read at this ticket's own head. No measure of
the repository runs a source read.

## The landed sentences

Each sentence is quoted whole.

### `449-the-host-s-list-holds-each-connector-s-declaration-and-one-h.md`

Lines 96 to 97, where the lease is judged:

> The lease is judged once, as the read begins, by `Kernel::running`, whose errors pass through as they are: a stale
> token gives `LeaseLost`.

The lease is judged twice, as the read begins and behind the connector's call, each time by `Kernel::running`, whose
errors pass through as they are. A read that a check of the host ends makes no call and is judged once.

Lines 111 to 116, the kernel error behind the call:

> A kernel error behind the call
> returns no reading: the connector's reply is dropped, and its log holds a request that no reading names. That error is
> `LeaseLost` where the fence refuses the note's commit, `Contended` where the note's key holds a row by the commit (a
> second keep of the same task, connection and resource under one lease took the position, and the read makes no second
> attempt), and `Unavailable` for a failed probe read, blob put, store clock read or commit; after an `Unavailable`
> commit the note may stand at its derived id, where a later probe finds it.

The first sentence stands. The errors behind the call gain those of the second judging, which come first and leave no
blob. `LeaseLost` from the note's fence stays for a claim or a cancel that lands between the second judging and that
commit: a cancel advances the token too. The fence answers that the token moved and not why, so a cancel there reads
`LeaseLost`, as it did before this ticket, and a cancel inside the call reads `TaskCancelled`.

Lines 185 to 186, the source read's `# Errors` section:

> The `# Errors` section of `Kernel::read_connector`, three wordings refused, so it keeps the check's own suggestion,
> the mapping of `commit_error`; the section "The source read" above states every error behind the call.

That section and this entry together state every error behind the call.

### `450-a-question-answers-from-a-task-s-kept-reads-under-current-ac.md`

Lines 29 to 30, a question's lease:

> The lease is judged by `Kernel::running`, under both values of the switch. A lost lease ends the question in the
> kernel's lease error, with no statement entry.

Both sentences stand. The question's lease is also judged by each of its source reads, as each begins and behind its
call, so a lease lost inside a call ends the question the same way. Notes that earlier calls of the question kept stand,
as L19 of that entry says.

## The companion's deferral

Section 2.19 of the specification's companion, its property catalog, defers this as item 14, "The lease judged again
behind a connector's call", until the first adapter whose read can outlast a lease term. The lead ruled on 22 December
2026, on the measurement above, that it is built now. The row that the companion lets wait with it, a takeover ahead of
the note's commit that leaves one blob and no note, stands in the landed case `a_durable_read_keeps_the_answer_whole`.

The companion words that row as a takeover "between the call and the keep", and two outcomes stand there now:

- A takeover ahead of the second judging ends the read in `LeaseLost`, with no blob put and no commit of the keep. The
  gate's fact, committed ahead of the call, stays. The case
  `a_claim_inside_the_call_ends_the_read_with_nothing_put` lays its claim inside the connector's call.
- The row's one blob and no note hold for a keep that put its blob and then lost the note's fence. The landed case
  lays its claim at the note's commit.

This entry narrows these sentences of the companion:

- Section 2.6 says twice that the lease is judged once, in its step 1 and in its last lines. Both read as the first
  landed sentence above.
- Section 5.4, "A lease lost between the call and the keep leaves one blob and no note (RT-9)", holds behind the second
  judging alone, as the second outcome above.
- EX-6, "A lease lost between the call and the keep is not played", and RT-9, "A takeover between the call and the
  note's commit is not played": the two cases above play one takeover each.

## Limits

- A claim or a cancel between the second judging and the note's commit ends the read in `LeaseLost` and can still leave
  a blob with no note, which a walk of the task's notes does not find.
- An answer that is not kept meets no check behind the second judging. A claim or a cancel after it still hands the
  answer to the old holder, and a question's statement is written behind its last read with no fence.
- A question that is all reuse makes no call and gets no second judging.
- `Kernel::running` reads the token and the task's state and no clock. A source slower than the lease's term, with no
  other claim inside the call, is kept and reused as before.
- The second judging reads the lease alone. The task's `exposed` fact, the grant and the connection's state are judged
  ahead of the call and not again.
- The three cases use `Durable`: a claim and a park during a complete answer, and a cancel during a part. They cover
  `LeaseLost`, `IllegalTransition` and `TaskCancelled`, respectively. A store failure returning `Unavailable` from the
  second check remains untested.

## Doc comments that stand here

The worker's comment check judges each doc comment, and this sentence stands here in place of the one it refused:

- The `# Errors` section of `Kernel::read_connector`, three wordings refused, so it keeps its landed lines:
  "`read_connector` asks `Kernel::running` as it begins and once more between the connector's call and the keep, and
  returns its error."
