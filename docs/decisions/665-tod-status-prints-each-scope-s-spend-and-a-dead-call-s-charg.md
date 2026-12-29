# tod status prints each scope's spend and a dead call's charge is an entry
Area: Service

Ticket 665, an addition to the first deployment's service under issue #209. The stored cap of a scope is the deployment's
bound on money. Until now no operator's word printed what a scope had spent, what its calls reserve or its cap. The refusal
lines of a start alone printed a stored cap, and one of them the root's spend and holds as one sum. A call denied at a cap
raised a stored note that no word listed. A call that a kill cut was charged whole at a later start with no trace entry, so
the record lacked what the row charged. `tod status` now prints the figures and the alert, and the settle of such a call
writes one entry. No charge changes, no cap is written, and no stored form changes.

*The root* is the triage root, the scope of the source `triage`. *A project* is a scope below it whose cap is its share.
*A row* is a scope's `Spend` record.

## The figures

For a scope, *the spend* is its row's `settled`, *the reserved sum* is the sum of the amounts of the row's `holds`, and *the
cap* is the budget stored in the scope row. Each is in billionths of a dollar, as stored. A scope with no row reads 0 and 0.
A task spends on the row of its own scope, so the sessions of a project stand on the project's row, under its share, and the
root's row holds what tasks of the root spent.

## The lines of `tod status`

They stand behind the `store` line and ahead of the `service` line where one is printed: the root's line first, then one for
each stored project in the order of the `spool` lines.

```text
spend source=triage scope=<scope id> settled_billionths=<n> reserved_billionths=<n> cap_billionths=<n>
spend source=<label> scope=<scope id> settled_billionths=<n> reserved_billionths=<n> cap_billionths=<n> project=<name>
```

- `<scope id>` is the text of 32 hexadecimal digits that a budget alert's line prints as its subject.
- A root with no `triage` pair prints none of them, and so does a root that no service made. Every landed line keeps its
  bytes and its place. At the operator endpoint a damaged store whose `triage` cursor names no sound root scope, and which
  holds no project, counts as a root with no pair. On a stopped root the judgment of the root refuses such a store: the word
  ends at status 1 with `tod status: the stores did not open: <refusal>` on standard error and nothing on standard output.
- A read of a row that fails, and a row whose spend and holds sum past the range of an unsigned 64-bit integer, end the word
  with `tod status: the status read failed` at status 1 and nothing on standard output. At the operator endpoint a project
  that does not read, or a failed read of the root's cursor or scope, ends it in the same way. On a stopped root the judgment
  of the root runs first, and it can refuse such a store with its own line, as above.
- The rows are read one after the other, so the lines are of no single state of the store. Each line's spend and reserved
  sum come from one read of one row.

**Both roads print the same lines, by one function.** `serve::status::projects` reads the rows and writes the lines, and
`operator::run_over` prints them. A stopped root is read under its lease. A held root is read through the operator endpoint,
at the question: while a call is in flight the reserved sum of its scope holds that call's reservation, and behind the
answer the spend has risen by the charge.

**Who reads them.** The user that owns a stopped root, and on a serving root the caller that the managed front admits to the
operator endpoint (`218-a-managed-front-names-the-caller-and-the-gate-authenticates.md`). A line holds no account, no
provider and no path.

**What the word reads more.** `serve::status::projects` makes one get for each printed line. It takes the root from the
listing's own read of the `triage` pair. Each of the two `Kernel::status` calls of the word gets one note for each scope that
a source cursor names. A root with two projects takes 11 further gets. No pass of the service's loop calls either, and none
of the six measures runs the word, so none of them reads this cost.

## The health document gains nothing

It gains no member and no reason that reads the cap. No program of a deployment reads its members today, so a member would
have no reader. A reason at "the cap is reached" would read false on most roots that deny calls: a call is denied where the
spend, the reserved sum and that call's own quote together pass the cap, and the two stored figures alone can stand well
under it. The budget alert says that a call was denied, and the lines say how much room is left.

## The budget alert is listed

The kernel writes the note of `Alert::Budget` at the first denied reservation of a version of the scope row, as
`79-the-budget-alert-and-the-refusal-denied-budget.md` has it, and no production path listed it. `Kernel::status` makes that
alert for the scope of each listed source cursor, from the scope row that the read of the cursor's chain holds. It lists the
alert only where its note stands, behind that source's own alerts, and once for a scope that two sources share. The word
prints the landed form on both roads, on a root with no `triage` pair as well:

```text
alert kind=budget subject=<scope id> onset_ms=<the scope's creation> recorded=yes
```

- The line says that a call was denied at this cap since the scope row last changed. It says nothing of the room at the
  time of the read: a hold settled below its amount can leave room again while the line stands.
- It leaves when the scope row takes a new version, since the alert's id holds that version. The word that raises a cap, a
  later ticket's, gives the root's scope row one. Until then nothing writes the scope row of a root or of a project behind
  its making: the operator's pause and resume write the store's own scope.
- A cursor whose chain the kernel cannot resolve gets no budget alert, and neither does a scope that no cursor names.

## The roads on which a hold can be settled at its whole amount

| The road | What the record gains |
|---|---|
| a call's own end commit behind a fault of the class `server` or `unknown`, a call cut by a stop among them | one `fault` entry in the settle's commit: the class's word as its payload and the reservation as its `cost`. As landed |
| a run's start that finds a dead call's hold beside an end entry | nothing: the hold is settled at that entry's cost, at most its amount. As landed |
| a run's start that finds a dead call's hold beside its `request` entry alone, once the hold's age has reached the call bound | one `fault` entry in the settle's commit, and none where the `request` cannot be placed, by "What the pass compares". This road alone changes |
| the settle alone behind an end commit that failed unapplied or was refused | nothing. As landed |

The five other classes of a fault charge nothing. So a client's status 254 with `ServiceUnavailableException`, of the class
`overloaded`, and one with `InternalServerException`, of the class `server`, differ in the entry as they differ on the row:
0 against the reservation.

## The entry of a dead call

`Kernel::settle_unended` in `crates/tod-kernel/src/spend/mod.rs` makes the commit of the third road. It puts the settled row
at the version read, under the starting lease's fence, and one `TraceEntry` under `Expect::Absent`:

| Member | Value |
|---|---|
| `id` | the entry's own, minted from the worker's clock and one draw as `record_trace` mints one |
| `kind` | `fault` |
| `payload_ref` | the class word `unknown`, put into the compartment's blob store ahead of the commit |
| `cost` | the hold's amount |
| `inputs` | the key of the dead call's `request` entry, alone |
| `created_at` | the store's time at the settle |
| each other member | as the `request` entry holds it: the task, the run, the scope, the compartment and the two versions among them |

- **One commit or none.** Where the put of the word, the read of the clock or the commit fails, or the fence refuses, the
  hold stands with no entry and the pass ends, as at a failed settle. The next start of the scope runs the pass again. Where
  the row moved, the plan is made again from a fresh read. A commit whose outcome is unknown ends the pass too, and it leaves
  both the settled row and the entry or neither.
- **The id is not the call's `fault` id.** A first worker that returns behind the bound still stores its answer at the call's
  own ids, so its answer is kept and no charge changes
  (`acceptance::p5::a_first_worker_that_settles_behind_the_bound_changes_no_charge`).
- **The payload is the class word and no more.** The kernel knows of the call that no end is stored, which is the class
  `unknown`. It holds no provider's code.
- **What the pass compares.** It reads the call's `request` entry and its three end ids ahead of the commit, and it compares
  the task, the run and the kind of each with the dead call. The commit checks none of these ids. At the bound it then asks
  whether the `request` can be placed, which takes all three of these:
  - the scope of the owner task is the settled row's scope;
  - the scope of the `request` entry is the settled row's scope;
  - the compartment of the `request` entry is the owner task's compartment. It is not compared with the spend row's: a task
    takes its compartment from its event, and the two can differ in a sound store.

  Where one fails, the hold is settled at its whole amount by `Kernel::settle_applied`, as ahead of this change, with no put
  of the class word and no entry, and the pass goes on to the next hold. No verb of the kernel moves a task to another scope
  or compartment, so the state needs a damaged store. No output names such a hold, as none names the holds of limits 8 and 9
  of file 528. Each other sentence of this file on a hold settled at the bound speaks of one whose `request` can be placed.
- No other settle gains an entry, and `Kernel::settle_applied`, `Spend::settle` and a call's own end commit stand as they
  were.

## The two sums

A reader compares a row's `settled` with the sum of `cost` over the stored trace entries whose `scope` is the row's. Over calls
that ended answered, cut by a stop and cut by a kill the two are equal to the unit once a start has settled the last. The
fact `cost_billionths` of `GET /v1/reports` is that sum over one task's entries, so a task's fact now holds the reservation
of its dead call. The sums still differ in six cases:

- **An end entry that committed alone.** The record stands above the row by the entry's cost until a start settles the hold
  at it.
- **The settle alone** of the last road. The row stands above the record by the charge.
- **A first worker's late answer beside the dead call's entry,** with two workers on one store. The row holds the reservation
  once. The record holds it and the late end's cost, which is the reservation again where that end is a `server` or
  `unknown` fault. A reader counts the entry alone for a call whose `request` such an entry names as its input. The end can
  also come first: where it commits alone, by the table of file 563, between the pass's read of its id and the settle's
  commit, the settle still applies and the same two entries stand. The row is then charged the reservation, as it was ahead
  of this change.
- **A dead hold whose position the run's next call took.** A start charges it the cost of that call's end entry, at most its
  own amount, so the row stands above the record by that charge.
- **A dead hold that an earlier build settled at the bound.** The row stands above the record by its amount.
- **A dead hold settled at the bound whose `request` cannot be placed,** which needs a damaged store. The row stands above
  the record by its amount.

## Limits

- **A dead hold is settled at a run's start alone,** as landed. A scope with no later start keeps it, and the reserved sum of
  its line shows it.
- **A failure that several projects post is paid by one of them,** as landed. The line of that project shows the charge, on
  the row that paid it.
- **The entry stands in the dead call's own task and run,** also where the start that settles the hold is another task's. So
  the fact of a finished task can rise behind its report's line.
- **A reader tells the entry from a call's own `fault` entry** by its id, which `run_entry_id` does not give for any position
  of the run, and by its one input. A call's own entry holds no input.
- **The entry's time is the settle's,** and not the time at which the call was cut. Two dead holds at one position of a run
  each gain an entry, and both name the one `request`. A hold that names no call stays reserved, as landed.
- **A damaged row is met at the question.** The endpoint reads through the loop's own store handle, and a handle that met a
  damaged page or record keeps that fault. So the first `status` over a damaged spend row ends with the failed read, and the
  loop then ends the service `unhealthy` with `stores`, as it does behind each damaged row that it or an endpoint reads.
  Ahead of this change such a row was met at the scope's next call or run start, and the root's row also at a start of the
  service that gains a project. A scope that runs no more has neither a call nor a run start, so nothing else met its row:
  for example that of the triage root on a root that holds projects, once the root's own tasks have ended. Now each `status`
  at the endpoint meets it and ends the service at status 1. A start that gains no project reads no spend row and serves
  again, so a unit with a restart policy whose monitor asks the word restarts at each ask until the store is restored. The
  word then prints no line and does not name the row: standard error holds `tod status: the status read failed` alone, and
  the service's own last line names the record store.
- **The lines judge a row by its form alone.** The listing reads one page of 11 source cursors, as the `spool` lines do, and a
  start refuses a root with more than 8 projects. A spend row in another compartment than its scope's is printed as it
  stands, where `Kernel::reserve_spend` refuses each call of that scope.

## The sentences this file ends or narrows

Each landed file keeps its bytes. Behind each quoted sentence stands what holds now.

In `71-the-command-line-its-exit-statuses-and-its-lines.md`, which
`370-tod-status-judges-a-service-s-data-directory-as-a-start-does.md`,
`368-the-host-s-clock-the-service-line-and-the-count-of-passes.md` and
`215-the-sentences-that-the-pause-and-the-bound-in-claim-end.md` widened already:

- "Output is one record a line, in field order:" with its list of four forms. The list gains the two forms of the `spend` line.
- "`alert kind=stale|pending|pause subject=.. onset_ms=.. recorded=yes|no`". The word also prints the kind `budget`.
- "An alert's kind is `stale` for `StaleIntake`, `pending` for `OldWork` and `pause` for `Pause`, and its subject is the
  source's name or `store`." The kind `budget` of `Budget` has the scope id's 32 digits as its subject.

In `71-the-operator-s-value-types-stand-in-the-kernel.md`:

- "`alerts` holds the pause's alert first, then each source's stale-intake and old-work alerts in name order." Behind a
  source's own alerts stands the budget alert of its scope, where the note stands and no earlier source gave it.
- "The read, in order: the store's clock once, which is `at` and judges every age and alert condition; the store's scope once,
  through the gate's `load_store_scope`, for `paused_at` and the pause's alert, built with `expected` set to the stored
  record's version less one, where a row out of `Scope::store`'s shape answers `Unavailable`; every page of
  `IndexEntry::Source`; then for each cursor in name order `intake_health` as it stands, the chain's pause through
  `judged_chain`, the helper `bind` uses, with the store's scope as read once (the chain walk stops at the store's id before it
  loads that row, so a cursor whose scope is the store's own, or a chain that reaches it, takes its pause from that one read),
  and the two cursor conditions through `conditions`, the function `raise_alerts` uses, from the health answer's last good
  check and oldest pending time and the page's row for the cursor's creation, its two bounds and its stored old-work onset, so
  the alert and the printed check age rest on one check; then, for each condition that holds, a read of the note at its id,
  where an id out of range reads as not recorded." Its last clause is narrowed. The note of a budget alert is read for the
  scope of each cursor with no condition ahead of it. An alert of that kind with no note, or with an id out of range, is left
  out.

In `79-the-budget-alert-and-the-refusal-denied-budget.md`:

- "The status printer names the kind `budget` and prints its subject as `store` for the store's scope and as the scope id's 32
  hexadecimal digits otherwise; `tod status` lists no budget alert in this increment." The first half stands. The word lists
  the alert of each scope that a source cursor names, where its note stands. No cursor's chain resolves at the store's own
  scope, so the word lists none with the subject `store`.

In `79-what-a-verb-puts-notes-trace-entries-and-the-spend-row-and-n.md`:

- "This entry takes the wider reading: the kernel's verbs also put notes (`raise_alerts` and a budget refusal's alert), trace
  entries (the trace verbs) and the spend row (`reserve_spend` and `settle_spend`), and no verb puts a `Scope`." The pass of a
  run's start puts a trace entry too, beside the spend row that it settles at the bound. No verb puts a `Scope`, as before.

In `190-what-the-level-2-fields-of-event-and-traceentry-mean.md`:

- "The kernel's verbs store each trace entry with its level 2 fields as `TraceEntry::new` sets them, `Cause::Unrecorded`,
  empty `inputs` and no `outcome` among them; the trace writer copies `model_version` and `instruction_version` from the
  trace context." File 205 narrowed it to the entries of a run. It holds for each of them but the entry of a dead call, whose
  `inputs` holds one key and which copies the two versions from the call's `request` entry.

In `205-the-verbs-write-a-task-s-first-trace-entry-and-an-outcome-s.md`:

- "That sentence now holds for the entries of a run; the entries of the causal path that `bind` and an outcome's commit write
  set `cause`, `inputs` and `outcome` as "What each commit puts" states." The entry of a dead call is an entry of a run, and
  its `inputs` holds the key of the call's `request` entry. Its `cause` and `outcome` are those of that `request` entry, which
  the kernel writes with `Cause::Unrecorded` and no `outcome`.
- "`begin_run`, `model_call` and the two host calls of the kernel's trace module (`record_trace`, `record_model_request`) put
  the entries of a run, as the entries of ticket 80 state, and keep them as they were; the crate summary points to this entry
  for the entries of the causal path." The pass of a run's start puts one more entry of a run, the `fault` of a dead call.

In `241-a-dead-run-s-hold-is-left-standing.md`:

- "So a reader classes a dead call from the trace alone: a `request` entry with no terminal entry may have been sent and
  billed, by at most its quote." It stands until a start settles the hold. Behind that settle an entry of the kind `fault`
  names the `request` as its input and holds the charge, at an id that is none of the call's own.

In `241-a-provider-answer-is-stored-up-to-1-048-577-bytes.md`:

- "Such an entry reads the same as a lost reply: both are a `fault` named `unknown`, charged the hold." The entry of a dead
  call is a third `fault` with that word and that charge. Its id and its one input tell it apart.

In `337-one-stand-at-the-restart-bound-keeps-one-note-and-one-alert.md`:

- "The line keeps its bytes, `alert kind=restarts subject=<task id> onset_ms=<the task's creation time> recorded=yes|no`, and
  states neither the count nor the time of the next grant; a figure in it returns with a ticket that changes `status`." This
  ticket changes `status` and adds no such figure, so the figure stays open.

In `370-tod-status-judges-a-service-s-data-directory-as-a-start-does.md`:

- "`status` on a service's data directory, and the answer of the operator's endpoint to `status`, print two lines behind the
  fleet's lines and ahead of the `service` line:" On a root with a `triage` pair the `spend` lines stand behind those two and
  ahead of the `service` line.
- "The list of the records' forms gains `spool`, `store` and `version`." It gains `spend` too.

In `528-a-run-s-start-clears-the-holds-that-dead-runs-left.md`:

- "Each cleared hold takes one commit: the settled row at the version read, under the lease's fence." A hold that is settled at
  the bound takes one commit as well, which holds the entry beside the row.
- "The pass ends at the first of these: a refused lease check ahead of the first hold; a read that the store fails; a settle's
  commit that fails, that the fence refuses or that still conflicts at the last attempt; and a settle whose sum passes the
  range of the row's settled spend." A refused put of the class word ends it too, and so does a worker's clock past the
  range of an id.
- "The pass puts the spend row too, and it puts no other record." Its second half ends: beside a row settled at the bound it
  puts one `TraceEntry`.
- "A change that lets it watch such a start admits, for a cleared hold, exactly one `Guard::Fence` of the starting lease's task
  and token, and keeps the rule for every other settle." Such a change also admits the entry beside the row of a hold that is
  settled at the bound.
- "A hold that the pass goes to settle adds a read of the row, and a commit where it is settled." At the bound each plan also
  makes a put of the blob store, a reading of the worker's clock, one draw and a reading of the store's clock. No run
  of the simulation makes a provider call, so its count of a start stands. The measure `cost_per_accepted_report` runs the
  pass at each run's start and leaves no hold for it, so none of the six measures runs a settle at the bound.
- "A first worker that settles behind the bound finds no matching hold and changes nothing." It holds of the row. The record
  then holds the late end beside the dead call's entry, the third case of "The two sums".

In `528-what-the-mutation-runs-of-ticket-528-added.md`:

- "`Turn::settle` is the one writer of an `output`, `fault` or `late-output` entry at a run's position, and each of its writes
  commits with the ids of the two other labels checked absent." It holds of the ids that `run_entry_id` gives. The entry of a
  dead call has the kind `fault` and stands at no such id, so the pass reads it at no position and the order of the reads still
  changes no charge.

In `563-a-call-s-end-entry-commits-with-the-settle-of-its-hold.md`:

- "`Kernel::settled_row` in `crates/tod-kernel/src/spend/mod.rs` plans the row for the end commit and for `settle_applied`
  alike." It plans the row for `Kernel::settle_unended` as well.
- "A run's start still clears it at the entry's cost, so `Kernel::clear_dead_holds` and its class stay as they are." The class
  *settle lost* stands. The class *end unknown* gains its entry at the bound.
- "In the last two the scope can pay the charge while the trace holds the `request` entry alone." It stands: the settle alone
  leaves no hold for a start to meet, so no entry follows it.
- "The judge refuses an end commit with a further record, a fence or a further check, a settle of a hold of another task or of
  another provider call, a spend put with no version, and an end entry beside a put that adds a hold." It holds of a call's own
  end commit. The commit of a run's start at the bound also puts an entry of the kind `fault` beside a spend row, and carries
  the starting lease's fence as its one guard.

In `539-the-reports-read-adds-each-line-s-time-and-its-task-s-cost.md`:

- "**`cost_billionths`** is the sum of `cost` over the trace entries whose task is the operation's task: every run of that task,
  entries of the kind `fault` with a charge included, and no entry of another task." It stands, and the entry of a dead call is
  one of those entries.
- "A line can stand ahead of its operation's confirmation, and its task can be paid again behind the line." The figure can
  also rise by the reservation of a call that a kill cut, once a start of the scope settles it.

In `583-a-whole-copy-of-the-data-directory-is-taken-with-the-service.md`:

- "The entry has an operator drain a scope's holds on the earlier build, and no command of `tod` settles a hold or reads one."
  Its last words end: `tod status` reads the holds of a row and prints their sum. No command settles a hold.

In `606-one-intake-path-a-project-behind-the-gate-and-the-path-alone.md`:

- The row of the table under "The readers of a source": "`tod status` and the operator's `status`", "raise and show each
  project's alerts, and print one further `spool` line for each project, which ends with `project=<name>`". They also print one
  `spend` line for each project, with the same ending.
- "`operator::run_over` takes the projects with the readings of their sources. `None` says that the stored projects did not
  read, and an empty list says that the root holds none." It takes an `operator::Listing`: `named` is that list, and
  `spend_lines` holds the `spend` lines. `None` also says that a row of the lines did not read.
- "`status` alone reads that argument, and it prints a project's line only where `Beside::spooled` is set. `run_with` passes the
  empty list, so on a root with projects it prints no project's `spool` line." It passes an empty `Listing`, so it prints no
  `spend` line either.

In `607-each-judgment-names-its-task-s-project-and-the-projects-whos.md`:

- "`tod status` and `replace-spool` keep `serve::projects::project_sources`, which ticket 606 added." `replace-spool` alone keeps
  it. `tod status` reads the same list by the two functions under it, `admitted` and `Listed::named`, since it needs each
  project's scope beside its source. So it still gives no list where two scopes carry one name.

In `627-a-first-configured-start-takes-a-fresh-root-a-typed-drain-an.md`:

- "The first configured start stores `TOD_SPEND_CAP` for the life of the root, and the word prints no cap." The word prints the
  cap of the root and of each project. It still prints no cap on a root that no configured start made, so what a unit is to
  receive is compared with the record ahead of its first start, as that file says.
- "`TOD_SPEND_CAP` is the deployment's bound on money and is meant to hold across a restore, and no operator's word prints a
  root's spend or carries it onto a laid root." The word prints the spend of a root. No word carries it onto a laid root.

## The runbook's sentences that the lines end

This change adds one entry at the end of the list in `docs/runbook/README.md`: a service whose document reads `healthy` and
that writes no report is asked `tod status`. It changes no page of a procedure. A later ticket of the pages takes these:

- `a-first-configured-start-on-a-fresh-root.md`, point 8: "The word prints no cap, and act 4 tells what the unit was to receive at
  the time of that read alone." The word at that point prints `cap_billionths=` in its line `spend source=triage`, so the
  cap that the root stored can be compared with the record there.
- `a-start-refused-by-the-word-rows.md`, step 6: "No operator's word prints a root's spend or carries it onto a laid root." Its
  first half ends. The word prints the spend of the laid root. It prints that of the root moved aside only where that root
  opens, and the page's lines say on which refused roots no word is run.
- `a-first-configured-start-on-a-fresh-root.md`, point 10: "**Alerts** are read beside a running service at the operator's
  endpoint." It stands, and a budget alert is among them. The new entry of the README names that alert, and no page of a
  procedure does yet.
- `a-first-start-that-raises-the-record-store.md`, step 1: "No command of `tod` makes that call or reads a row's holds (`Line`,
  `crates/tod/src/cli.rs`), so these lines give none." Its first half stands. `tod status` reads a row's holds and prints
  their sum as `reserved_billionths=`.

## The cases

- `dead_holds` of `crates/tod-kernel/tests/acceptance_p5_takeover.rs` holds the entry member by member with a kill at its
  commit, the four roads that gain none, a failed put, a failed clock and a refused fence, a commit whose reply was lost, a
  row that moved, a hold that is gone at the plan, two holds at one position, a settle by another task's start, a `request`
  that cannot be placed in four damaged stores, and the sum over a scope.
- `budget_alerts` of `crates/tod-kernel/tests/acceptance_p8_status.rs` holds where the alert is listed and where it is not.
- `crates/tod/tests/start/intake_paths.rs` holds the lines on both roads, a call held open by the client, rows that do not
  read, a call denied at a share, and a root with no `triage` pair.
- `serve::projects::tests` compares the lines to the byte in the default build, fails each read of the listing in turn over a
  root with no project and one with two, counts the reads, and gives no list where two scopes carry one name.

No case stands under a judged prefix. One landed case changed: `the_word_status_lists_each_project_of_a_stopped_root_and_raises_its_alert`
of `crates/tod/tests/start/projects.rs` counts four lines with a project's label, where it counted three.

## Rustdoc that this entry holds

The builders' comment check refused the wordings of four comments, so this entry holds what they leave out.

- `Kernel::status`: `alerts` holds a source's budget alert behind its old work, where the note stands, and once for each scope.
- `operator::Listing`: `named` pairs each project's name with its source reading. `spend_lines` holds the `spend` lines, which
  `status` prints where `Beside::spooled` is set. `None` in its place ends the word with `the status read failed`.
- `Kernel::clear_dead_holds`: a failed put of the class word ends the pass, as a failed read or commit does.
- `serve::status::projects` gives no list where `Listed::root_unread` is set. The other readers of the listing take a failed
  read of the root for an absent one. In the word that would leave out the root's line at status 0 on a root with no project.

## The ruling

The decision panel ruled on 29 December 2026 that the four points are admitted as built: the lines of `tod status`, the
listing of the budget alert by its note, what the settle of a dead call at the bound commits with the entry at an id of its
own, and that the health document gains no member and no reason that reads the cap. The merge waits for an outside reading of
a line with a project's name and of the alert at a cap. A failing one of the two returns the form to the panel.

The decision panel ruled on 29 December 2026 that a dead call whose stored `request` cannot be placed is settled with its
charge and with no entry.
