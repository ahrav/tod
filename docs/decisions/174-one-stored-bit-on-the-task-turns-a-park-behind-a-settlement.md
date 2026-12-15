# One stored bit on the task turns a park behind a settlement into a wake
Area: Tasks, ledger and gate

Decision 9 of the specification of the kernel's preconditions of the first deployment (#156), with its rules R13
and R14. Before this change a park committed `Waiting` after another wait of its task settled while the task
ran, and nothing woke the task before the open wait's deadline.

- **R13.** While a task is `Running`, a settlement of one of its waits leaves a record on the task, and so does a
  continuing step that stores a new wait `Completed` beside a completion it does not list. The next park of that
  task that commits stores it `Pending`, never `Waiting`, and clears the record. A task stored `Pending` is listed
  by `next_work` and claimed as a woken task is.
- **R14.** A settlement between a park's plan and its commit makes the park plan again where the bit was clear at
  the park's read of the task, or where the settled wait is the park's witness. Otherwise the park commits
  `Pending` on its first attempt. Both hold for a park that names no wait and for one that names the wait it
  registers, for a completion and for a timeout.

**The record's form (row C15).** `Task` gains `pub woken: bool`, its tenth own field, behind `exposed` and
`read_private` and directly ahead of the four common fields. `Task::new` keeps its five parameters and assigns
`false`, so every constructor gives the default that `4-the-nine-records-keep-one-plain-form-frozen-at-the-seal.md`
asks of a field added after the seal, and the decision panel passed the rows of this change. The field takes no
serde attribute, and the stored form stays positional at level 1, which
`34-the-rules-that-keep-stored-bytes-stable.md` allows until the first store that outlives a test run; no store
outlives a test run yet, the binary crate opens none, and no entry of this directory records a deployment. By the
same entry a golden changes before the first deployment only beside an entry that says why, and this is that
entry: the goldens `task_plain` and `task_full` each take one byte more, directly ahead of the scope's bytes, `00`
in the plain task and `01` in the full one, whose fixture sets the bit. The pinned field list of
`crates/tod-core/tests/records.rs` ends `exposed: bool; read_private: bool; woken: bool` and is the test that tells
the field's place, since the goldens show only a move across a field that is not one of the three flags. The
kernel does not detect a task body written before this change: the reader takes the first byte of the scope id as
the bit and reads the rest one byte late. A body that holds `exposed` and `read_private` and was written before
`woken` can decode with no error where the first byte of its scope id is 0 or 1, as it is for every id minted
before 2039, and then reads back as a different task: the bit from that byte and the later fields shifted one
byte. Another older body fails to decode, as a malformed or a truncated body. The earlier golden does not show
the misread: its ids are text, so the new reader refuses it. The change is compatible in neither direction for
any channel that carries a task's body, a runner's record reply and the task inside a wake context among them;
a host and its runner peer are built from the same change, as `136-scope-gains-four-fields-in-its-level-1-shape.md`
says of `Scope`. A store written before this change is discarded, as
`63-two-facts-on-a-task-record-what-it-took-in-and-read-and-read.md` says of the two facts.

**Decision 9 in four parts.**

- **Set.** Where the task that the settling plan loaded is `Running` and its bit is clear, the plan puts that row
  with the bit set and every other field as loaded, under the loaded version, in the same commit as the wait and
  in place of a check of the task. Where the bit is already set, and for a `Pending`, `Done` or `Cancelled` task,
  the commit keeps its check, and a `Waiting` task is put `Pending`, as before. `settle_wait`'s commit stays
  unfenced. The further look settles through the same plan under its verb's fence, so its commit under a live
  lease that settles an `Open` wait holds the fence, the event, the wait and the task's put or check, and the
  bit of a `Running` task is set there, by `register_wait`'s look and by `commit_step`'s; a look that finds the
  wait settled by another writer commits the event alone, as
  `170-the-further-look-settles-under-its-verb-s-fence.md` has it, and sets no bit, and behind a refused look no
  settlement happened and no bit is set. The continuing step of R13 sets the bit in its own task put, since its
  answer does not tell the run that its wait was born settled. Nothing else sets it: a step that lists the
  completion of its new wait and a registration that stores its wait `Completed` set no bit and put it as read, a
  commit that turns a wait `Cancelled` sets none and clears none, and a finish and a creating commit of a
  registration set none. A park still answers a bit that stands set, by the next part.
- **Answered.** The step's plan reads the bit where it builds its one task put, after the handled events, the
  unlisted completion and the witness are judged. A park judges its refusals as before, so the bit turns no
  refusal into `Ok`. Where the bit is set, the park's one put stores the task `Pending` with the bit clear and
  every other field as read, its holder, expiry and token among them; where it is clear, the park stores
  `Waiting`. The plan calls the task machine for `Running` to `Waiting` with the witness and then for `Waiting` to
  `Pending`, so the edge list of `11-the-state-machines-edges-are-pure-functions-of-the-core.md` stands as the set
  of single moves, and one commit stores the composition `Running` to `Pending`. A park refused for its size
  commits nothing.
- **Carried.** Every other commit that puts the task row puts the bit as read: a claim, a renewal, a continuing
  step, a finish, a cancel, `request_effect`, `read`'s fact commit and a registration. So a set bit stands only on
  a `Running`, `Done` or `Cancelled` task, and on the last two it means nothing and nothing reads it. A
  settlement of a `Pending` task's wait sets no bit.
- **What the bit is.** It tells a settlement from none, names no wait, and gives one wake for any number of
  settlements. It does not tell whether a run read them, and a host reads no meaning into the field in a wake
  context or a runner frame.

**The wake.** The task is `Pending` at once, so its holder may claim it at once, and it is eligible for
`next_work` from one millisecond past the stored expiry, which the park keeps: up to 30,001 ms behind the park,
since a claim sets the expiry one term past the store's time. `next_work` reads one page, so an earlier due task
can take a slot. The park's answer does not tell `Pending` from `Waiting`. The cost is one more wake of a run
behind a settlement it had already read. The host's rule, the order of #52's wake path: after each claim and
before its park a run reads its task's waits, and a `Contended` answer of `wake_context` is repeated; no kernel
check holds that rule.

**What changes for a caller.**

- **Row C11.** Where the wait's task is `Running` with the bit clear, `settle_wait`'s commit puts the task row
  with the bit set where it checked the task's version; with the bit set it checks the version as before. The
  answer is the same, and an adapter that stores rows writes the task's row in that commit where it read the
  row's version before. Every call that read the task row before the bit's setting and checks or puts that row
  plans again while plans remain of the kernel's eight, and answers `Contended` past them, as before; among them
  are a claim, a settlement of another wait of the task, a first send's dispatch mark, a renewal, an intent,
  `read`'s commit of a fact, a registration, a cancel and a step. A send again of `dispatch` whose lookup has
  run commits its mark once, and a conflict of that commit answers `Contended` at once, with no second plan and
  no second lookup, as `63-a-send-again-raced-behind-its-lookup-answers-contended.md` has it. A finish or a step
  refused because that wait was `Open` is judged again and may answer `Ok`. At a task version with no successor
  in the adapter (`u64::MAX` in memory, `i64::MAX` in SQLite) the put conflicts where the check passed, and the
  call answers `Contended`.
- **Row C12.** A park of a task whose bit is set, whatever waits it names, answers `Ok` as before and stores the
  task `Pending` with the bit cleared, where it stored `Waiting`.
- **Row C14.** `wake_context` answers `Contended` where a registration, or a settlement that sets the bit, lands
  between its task read and its version recheck; the verb is a single pass, commits nothing and is safe to
  repeat. A settlement that finds the bit set moves no task row, and the call answers `Ok` as before.
- **Row C16.** A continuing step that stores a new wait `Completed` beside a completion it does not list answers
  `Ok` as before, and its task put carries the bit set.

No caller loses an id or a row it held: a park that stores `Pending` keeps the task's waits, marks and intents,
and a task that was `Waiting` before the change is woken by `settle_wait` as before.

**The published sentences this entry amends.**

- #52's decision 8: "A `Park` step commits only where, after the commit, a wait of the task is `Open`; it need
  name no request" stands. The decision gains one fact on the task record: a wait of the task settled while the
  task was `Running`, and no park has answered it. Rows C11 and C16 say which commits set it, and row C12 what a
  park does with it; the edge list stands, and one commit stores the composition of two of its edges. A refused
  park, a continuing step, a finish, a claim, a renewal and a cancel keep the fact, and a settlement of a task
  that is not `Running` sets none. The fact gives a wake and does not tell whether a run read the settlement:
  after each claim and before its park, a run reads its task's waits, which is the host's rule, and no kernel
  check holds it.
- #52's decision 7: `settle_wait` also puts the row of a `Running` task whose bit is clear.
- #52's decision 3: the sentence on `wake_context`, whose value equals a filter over the store where no commit to
  the task's records completes during the call, is now enforced for a registration and for a settlement that
  puts the task row: the call answers `Contended` (row C14).
- #1's sentence on `commit_step`, "park into `Waiting`", now reads "park into `Waiting`, or into `Pending` where
  the task's bit is set", and its sentence on the settlement as the one taker of `Waiting` to `Pending` gains the
  park of a task whose bit is set, which stores that composition in one commit. The same holds for "a park into
  `Waiting`" in `11-commit-step-refuses-two-steps-by-the-decision-panel-s-ruling.md`, and for the row of
  `StepEnd` in `7-the-verbs-types-are-plain-values-in-tod-core-verbs.md`, "`Park` (into `Waiting`)": the park's
  own commit stores `Waiting` where the task's bit is clear and `Pending` where it is set. A third taker of
  `Waiting` to `Pending` stands beside the settlement and that park since ticket 81: its fenced cancel of a
  refused or unavailable submit puts a `Waiting` task `Pending` in the commit that cancels the open tool wait,
  as `81-job-log-authority-and-waking-a-parked-tool-caller.md` has it, and that cancel sets no bit and clears
  none.
- `58-a-park-takes-no-completion-that-its-step-leaves-unlisted.md`: "A park that lists the completion as handled
  commits: the run has acted on it in that step, and the task waits on its other open wait" holds where the
  task's bit is clear; where it is set, the park stores the task `Pending`.
- `11-the-reference-kernel-s-verb-bodies.md`, its bullet on `settle_wait`: "A settlement that reads the task in
  another state checks the task's version" now reads "A settlement that reads the task `Running` with the bit
  clear puts it with the bit set; one that reads it in another state, or `Running` with the bit set, checks the
  task's version". A park that lands first still makes the settlement read the task again. Where that park
  stored `Waiting`, the settlement's next plan puts the task `Pending` and wakes it; where the park met a set bit
  and stored `Pending`, the next plan checks the task's version and puts no task row, since the park already
  answered the bit.
- `96-the-model-keeps-the-verbs-commit-boundaries-and-claim-and-se.md`, in its list of what the model leaves out:
  "a step of `commit_step` with `StepEnd::Continue`, which puts the task unchanged under its version" no longer
  holds of the continuing step of R13, whose put sets the bit. The model `quint/tod_kernel.qnt` and its statement
  file stay as they are, as #156 leaves both to #98: the model's `registerWait` keeps the task's version where
  the kernel's registration puts the task row, its settlement puts no row of a `Running` task, and its park
  stores `Waiting` alone. Its one-wait instance reaches no park beside a set bit, so its checks observe none of
  R12, R13 and R14.

**The takeover cases (#59's entry).** `59-the-takeover-cases-script-host-loop-and-clock.md` says that "every
case's sweep holds a park and a wake". That stays true. At the seeds whose script completes a wait inside the call
that stored it, the further look sets the bit, and the run's one park stores the task `Pending`. The host loop's
closing step reads the task's bit ahead of its park and holds the park to it, `Pending` where the bit was set and
`Waiting` where it was clear, and it gains one branch: a holder whose park stored `Pending` claims its task again
at once, through the loop's own claim step, so the clock rule and the tally of #59's entry apply to that claim as
to every claim; it reads its waits by `wake_context` and parks again beside the open wait. A holder's claim under
its own live lease is granted and raises the token. The second park meets a clear bit and stores `Waiting`, and
the open wait then settles at its deadline inside the new term, which is the wake. The type that records the park
and wake boundaries is unchanged, and no assertion of the sweep is removed: the run with no kill of
`park_needs_registered_wake` holds a kill after a park and a wake in the parker's term at every seed 0 to 63. The
other two takeover cases share the host loop, so the
second park also runs in their scripts, whose sweeps gain its commits as kill points; both pass with no edit of
their own. The case's row `with only settled waits` expects the park to store `Pending` and `next_work` one
millisecond past the expiry to list the task; its five other rows keep `Waiting` and an unlisted task.

**What decision 9 weighed.**

- A rule with no stored field. It leaves the state reachable by a park that names only the wait it registers,
  since such a park reads no other wait of its task.
- A refused park. A refused park's second act, the run's next call, races with the settlement as the park does.
- A bit cleared by a claim. A claim would then change a field that the graded case
  `wake_context_projects_task_record` holds equal across a takeover.
