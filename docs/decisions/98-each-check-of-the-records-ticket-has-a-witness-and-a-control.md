# Each check of the records ticket has a witness and a control, and two more runs read the start state and the second commit of a cancel
Area: Formal evidence

The records ticket adds four groups of checks: the model's lane with its reader, its probes and its scratch
directory; the model's corrections (the receipt row, four witnesses, the whole stored state in the directed
runs); the records (the digest comparison, `--record`, the subject list); and the runner's form check `--line`
with the launcher's fifth text, the source test's controls and the escaped `FAIL` detail. Its strength step asked
of each one a sentence, a run that reaches what the sentence speaks about, and a deliberate change that the
check must reject. Every run below was made on the aarch64 worker under Kani 0.68.0 with CBMC 6.11.0, Quint
0.35.0, Apalache 0.63.0 and Java 21, one `quint verify` at a time, and each once unless a count is given. A
lane's run went through the built runner in the checkout or in an archived copy of the revision under test; the model's whole
check and the variants' checks ran `quint verify` with the lane's arguments in a new user and network
namespace whose one interface is the loopback. The scratch copies, the variants and the logs are not
committed.

**The lane's verdicts on changed models.** The launcher of a scratch copy, called from another directory with
`model-i2`, answers 0 with `pass` on the head's model. With `renew`, `park`, `finish`, `reconcile` or
`recordReceipt` removed from `step` it answers 1 with `FAIL states 4563133`, `3538221`, `4854767`, `5680451`
and `5308623`, each `, pinned 5690695`: the three invariants hold on each of the five, so the pinned count is
the one check of the lane that rejects them. With a JVM option that no JVM takes (`JAVA_TOOL_OPTIONS`) it
answers 2 with `UNRUN no complete run, exit 1`. With each model row's ledger change it answers 1 with `FAIL
violation of q_inv`. During one run of the lane the host's listener table, read every quarter second (86
reads, the check's server alive at 77 of them), showed no listener on port 8822: the server listens in the
lane's namespace alone. The count is a count: a change that keeps the number of distinct states and violates no
invariant passes the lane. One such change was found, a start state whose task holds the expiry flag: the
flag stands until the first grant clears it, and the lane answered 0 with 5690695 distinct states, by count
the pinned figure, where the checker generated six states more (28670435 against 28670429), a figure the
reader does not hold. "Each check of the model has a witness and a control, and eight more runs pin what no
check rejected" lists that start state among the variants that pass every check; it is now rejected by a
directed run, below. The lane runs decision 7's check alone: the directed runs, the witnesses and the wrong
variants are run by the ticket that changes the model, by the rerun rule of "The receipt row, four more
witnesses and whole stored states in the model's directed runs", and a stale digest of the model is what
selects that ticket.

**One-change variants of the model.** The step wrote 140 variants of `module tod_kernel`, each one change in a
copy: 97 frame variants (an action also changes a stored variable it leaves as it is: the task's version tag,
expiry or holder, the wait or its version, every operation row's version, the held writes), 34 put variants (a
put, a version raise or a conflict's write changed), three of the receipt's observation, the five actions
`renew`, `park`, `finish`, `reconcile` and `recordReceipt` each removed from `step`, and the start state above.
Each ran through `quint test` under three texts of `module main`: the base's (the model's ticket, 52 runs),
this ticket's before the step (53 runs) and the present one (55 runs). An unchanged copy passes all three.

- The base's runs reject 64 of the 140. This ticket's runs reject 100: the 36 more each fail at a whole-store
  read (`stores(...)`) or, for a receipt observed late with no cancel, at `receiptBeforeCancelTest`.
- The two runs this step adds reject ten more, 110 in all. `startStateTest` reads the start state whole (the
  stored state, both workers, the history, the verdict) and rejects the start state with the expiry flag.
  `cancelSettlesOpenWaitTest` commits `cancelWaits` beside an operation row and reads the stored state whole:
  before it no directed run committed `cancelWaits`, the second commit of `cancel_task`, so its six variants
  (a retagged, expired or unheld task, raised operation versions, an added write, no version raise of the
  wait) passed every run, as did three frame variants of `cancelTask` and `requestEffect` beside an open wait
  or an operation row.
- The 30 that pass every run went through decision 7's check in the lane's namespace, read by the lane's
  rules: 17 read `FAIL violation of q_inv`, 7 read `FAIL states <n>, pinned 5690695` (the five actions removed
  from `step`, and every operation row's version raised by `registerWait` or by `park`), and 6 read `pass`
  with both of the checker's figures as on the model itself, 28670429 states generated and 5690695 distinct.
  Each of the 6 changes a line that another line makes idle: an open wait settled by `finish`, which needs no
  open wait; a write added for every row by `requestEffect`, which needs no row; a write added by `reconcile`
  or by `recordReceipt`, which need it held; a send again that stores `Dispatched` whatever the row's state,
  where a mark's source is `Intended` or `Dispatched`; and the receipt's observation handed a literal
  `Confirmed`. So no variant of the 140 passes the directed runs and the lane and changes the graph.
- One more variant was written for the one whole-store read that none of the 140 fails at, the read behind
  the second refused settle read of `settleRaceEqualPicksTest`: a refused read that writes once a refusal is
  logged fails at that read. With it each of the 26 whole-store reads of `module main` is failed by at least
  one variant at that read.

**The four witnesses and the receipt row.** On the model before the step (blob `a8d729c8382f`) and on the
present one (blob `2e365a3f632d`): each of the twenty witnesses is reached (`[violation]`, status 1), and with
its action removed from `step` each of `wRenewed`, `wParked`, `wFinished` and `wReconciled` is unreachable on
a complete search (status 0; 4563133, 3538221, 4854767 and 5680451 distinct states). A receipt that stores
`Failed` or `Unknown` fails `cancelThenLateReceiptTest` at its late-receipt expectation, since the observation
follows the stored row, and `receiptBeforeCancelTest` at its whole-store read; a receipt whose observation
leaves out the cancel fails `receiptBeforeCancelTest`. The observation handed a literal `Confirmed` again is
the one variant of the receipt that no check can reject: on every enabled step the stored row is `Confirmed`,
so the graph is the same. The control that tells the two observations apart is the receipt that stores
`Failed`, which "The receipt row, four more witnesses and whole stored states in the model's directed runs"
records.

**The records, on the real tools.** The unchanged run used `82491d71`. The changed subject and model, edited
record, cut subject list and change during `--record` used copies of `a5225396`. The changed cover and pin
controls used copies of `2ef6f792`. Each case ran all four lanes unless stated otherwise:

- unchanged: the four `pass` lines and `formal: digests current`, status 0;
- a line feed appended to `crates/tod-core/src/machines.rs` and a space to the model's first line: the four
  `pass` lines, then a stale line for `kani-i2` and for `kani-i3` with that path and one for the model's file,
  status 1;
- one digest of the record edited: a stale line with its lane and path; one claim prefix edited: its lane's
  line alone; status 1;
- a cover's condition changed in the harness file (`!after_grant && x == 0` to `!after_grant`): the three Kani
  lanes pass with their cover counts, the source test passes, and the record names
  `crates/tod-core/src/proofs.rs` stale for each of the three lanes, status 1. The record is the check that
  holds the harness file whole between two record runs;
- one subject cut from the first harness's line of the subject list: `formal: subjects stale:
  kani_i2_operation_identity` behind the lane lines, status 1, and `--record` there prints that line and
  `formal: digests recorded` with status 1;
- `--record` while the model's first line gains a space behind the first lane's line: four `pass` lines, then
  `formal: digests not recorded: a lane's file changed during the run`, status 1, the record's bytes kept;
- both pins changed to versions the worker does not hold: four `UNRUN` lines, then `formal: digest stale:
  <lane>` for each lane, status 1, and `--record` there prints `formal: digests not recorded: a lane did not
  pass`, status 2, the record's bytes kept.

**The tests of the tool code.** A mutation run (cargo-mutants 27.1.0 through nextest) over the lines of
`crates/xtask/src` that the ticket changed against its base made 278 changes: 244 failed a test, 19 did not
build, one hung on a FIFO read until the time limit, and 14 passed every test. The 14 were five rules with no
case, and each now has one: the refusal of a scratch directory under a parent another account can change,
which had no test and is now one function of the mode, the owner and the runner's account with a table of
cases; the line a scratch removal prints for an entry it cannot read, and none for an entry that is gone; the
import rule's word boundary and its string literal; the staging name's form; and a `quint` ahead on the `PATH`
that is a directory or has no execute bit. The same run on the tree with those cases: 280 changes, 260 failed
a test, 19 did not build, the one hung, none passed.

**The launcher's text.** Eighteen one-change variants of `verification/judges/formal.sh`, each in a scratch
copy judged by the crate's tests: 15 failed a test, and three passed every test. Two of the three had no case,
a failed `dirname` passed over and a failed `cd` passed over; one case now holds both, under `sh` and `sh -e`:
the launcher answers 2 and starts no runner. With that case `crates/xtask/tests/launcher.rs` holds 16 tests,
its count at the top of the ticket's set of pull requests. The third, the `cd` with its output kept, passes
every test, since with `CDPATH` empty this worker's `sh` prints nothing there; the discard guards a shell that
would.

**The source test, on the harness file.** Seven changes of `crates/tod-core/src/proofs.rs` in a scratch copy
each fail `each_lanes_harness_text_holds_its_covers_unwind_assumptions_messages_and_fixed_blocks`: an
assumption removed, an assumption added, an assertion's condition replaced by `true`, a cover removed, the
unwind bound raised, a message changed, and `if false {` put on an assertion's first line. A changed
cover condition passes it, the limit that "Each check of the runner has a witness and a control, and the tests
hold each lane to its harness" states; the record's stale line above is what names that change. Three changes
of a message there (an escaped line feed, a raw tab, a raw string) each fail the single-line message test. Five
changes of the model's file each fail the test that holds each model row's statement and its mutant's target
in the model: a fixed line of each of the three rows changed, a target standing twice, and a comment between
two fixed lines.

**Agreement with the code.** The model's link to the code is no part of this increment, and the row
`model-code-link` keeps no lane. Two things tie the artifacts to the production code today. The three Kani
lanes that this ticket's runner judges and records are harnesses over the production functions themselves,
exhaustive within each row's bounds. The model's three edge functions were compared again with
`machines::wait`, `machines::operation` and `machines::task` on all 91 inputs (16, 25 and 50 with the open-wait
flag): a scratch test printed the core's answers, and one directed run an input held the model's function to
it. They agree on 90; the one difference is `Running` to `Done` beside an open wait, which `taskEdge` admits
and the core refuses, as "The receipt row, four more witnesses and whole stored states in the model's directed
runs" records with the guard of `finish` that keeps the model's paths off it. With three of the core's answers
flipped the run names those three inputs as well. The comparison is exhaustive over the inputs of three pure
functions and is no link: no check compares the model's actions and their guards with the kernel's verbs.

**What a pass leaves unestablished.** The lane's `pass` shows one complete search with the pinned count and no
violation, on the translation the pinned Apalache gave; TLC's own estimate that two states shared a
fingerprint was 7.1E-6 (calculated) on both whole checks. It does not show that the directed runs or the
witnesses pass, that the model follows the code, or that a change which keeps the count is harmless. A current
digest record shows equal bytes and never that a lane ran. The subject list is held to the lane table, not to
what a harness compiles. The listener probe was shown on a stand-in `ss` alone, since a wildcard listener on
the host is what the policy forbids. Each real-tool run above was made once on one worker.

**The model's change and its whole check, before and after.** The two runs are the step's one change of
`quint/tod_kernel.qnt`: `module tod_kernel` keeps its bytes, so no fixed line, bound or assumption of a row
changes, and `module main` held 215 of its bound of 220 lines at this step; at the top of the ticket's set of
pull requests it holds 225 of 225, the later bound that "The receipt row, four more witnesses and whole stored
states in the model's directed runs" states. Of the 13 variants that "Each check of the model has a
witness and a control, and eight more runs pin what no check rejected" leaves passing every check, the four
actions removed from `step` are rejected by this ticket's witnesses and by the lane's count, the start state
by `startStateTest`, and the eight lines that another line implies stay. By the rerun rule, on the blob before
(`a8d729c8382f`) and on the blob after (`2e365a3f632d`), under the pins and the namespace above:

| Check | Before | After |
|---|---|---|
| `quint typecheck` | status 0 | status 0 |
| `quint test --main main` | 53 passing | 55 passing |
| decision 7's check | status 0; 28670429 states generated, 5690695 distinct, 0 left on queue | the same |
| the twenty witnesses | each `[violation]`, status 1 | each `[violation]`, status 1 |
| the four controls of this ticket's witnesses | each complete, status 0: 4563133, 3538221, 4854767 and 5680451 distinct states | the same |
| the sixteen red runs of the ten wrong variants | each `[violation]`, status 1 | each `[violation]`, status 1 |

At the tree that holds the two runs `cargo xtask formal` printed the four `pass` lines and `formal: digest
stale: model: quint/tod_kernel.qnt`, status 1, and `cargo xtask formal --record` then printed the four `pass`
lines and `formal: digests recorded`, status 0; the record's commit holds the file that run wrote, whose one
changed entry is the model's digest.

**Two things for the lead's list.** The reader pins the distinct-state count and not the count of states
generated, which stood at 28670429 on each complete run of the model that the step read and told the start state with the
expiry flag apart. And the lane runs neither the directed runs nor the witnesses, so their evidence rests on
the rerun rule. Both are changes of the lane's line or command, which decision 10 fixes, so they go to the lead
in a request and nothing of them is built here.
