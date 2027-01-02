# The walk of a trace entry's causal path and the failing case of invariant 11
Area: Invariant tests

Invariant 11 asks that each call, decision, effect, receipt and error has a trace entry with a complete path to
the event, verified message, timer or delivery attempt that started it. This entry records the oracle's walk of
one trace entry's path and the test file `crates/tod-core/tests/trace_path_i11.rs`, which states the invariant over
one fixed case and fails on the kernel of this increment with one line for each of five facts. Decision 9, the
conventions W1 to W7 and the names of F6 are those of specification #189, the parent of ticket 191; W1 to W7 stand
in full in "What the level 2 fields of Event and TraceEntry mean"
(`190-what-the-level-2-fields-of-event-and-traceentry-mean.md`), under "The conventions the writers of the causal
path honor", and in the rustdoc of `TraceEntry`.

## The walk

`tod_core::predicates::causal_root(snapshot, entry)` follows `cause` from the trace entry `entry` over a
`Snapshot` and answers `Result<Root, PathFault>`. Where every other function of the module returns a `Tally`,
the walk returns one entry's root or one fault. `Root::Record(key)` holds the key of the stored record the path
starts at; `Root::Legacy(id)` holds the id of the entry marked `Cause::Legacy` that ends the path, the starting
entry's own id where the walk began there. `PathFault` holds five faults, each with the id of the entry the walk
stood on:

- `NoEntry`: the starting entry is not in the snapshot. Only the starting id takes it; an absent entry further
  on is a dangling cause at the entry that names it.
- `NoCause`: an entry holds `Cause::Unrecorded`.
- `Dangling`: a cause, or a key of an entry's `inputs`, names no record of the snapshot.
- `NoRootKind`: a cause names a stored record that is no trace entry and of no root kind.
- `Cycle`: a cause names an entry the walk has passed. The entry named depends on where the walk began: a cycle
  is named at the entry whose cause closes it.

"Stored" means a key of the snapshot, which the caller builds from every record kind. The keys of `inputs` are
checked for presence at every entry on the path, the last one included, and never followed, so a cycle that closes
through an input alone passes. The walk names the first entry on the path that has a fault; which of two faults at
that entry it names is left open, and no test pins it. One rule, a match that lists every `RecordKind`, says which
records start a path: `Event` alone (W4). A cause that names a stored wait or a source's cursor answers
`NoRootKind`; the first writer that cites one adds its kind to the rule. `NoRootKind` covers a stored record of a
kind the walk does not follow and the rule refuses: a cause that names a trace entry is followed. The walk reads no
field of the root record, so a root event that is unbound, or bound to another task than its entries, is returned as
it is. It keeps the set of entries it has passed, so it ends within as many steps as the snapshot holds trace
entries. `Root` and `PathFault` carry no `#[non_exhaustive]`, since the test file matches on them. The snapshot's
table of typed reads gains `trace_entries` and `trace_entry(TraceId)`.

The rustdoc of `causal_root` states that a record counts as stored when the snapshot holds its key, and that a
caller that audits a store builds the snapshot from every record kind. The doc of `PathFault::NoRootKind` names the
rule's refused kinds by the rule; the builders' comment check refused five wordings that also set the followed trace
entry apart, so that part stands here alone.

The module doc of `predicates` names the walk and its result. A sentence there that names invariant 11 was refused by
the builders' comment check in five wordings, so it stands here alone: `causal_root` is the oracle's judge of
invariant 11 for one trace entry, and `trace_path_i11.rs` states the invariant with it.

This entry corrects two sentences. In "The oracle's predicates and end conditions"
(`24-the-oracle-s-predicates-and-end-conditions.md`), "Every function returns a `Tally`" now holds for every
function but `causal_root`. In "The oracle's value types" (`24-the-oracle-s-value-types.md`), the snapshot's one
method a record kind reads `events`, `tasks`, `waits`, `operations`, `trace_entries` and `cursors`, each with its
lookup by key. The rest of both entries stands.

## What the test file checks

The file plays decision 9's script of 19 verb calls over the in-memory ports, with four workers and the host each on
a store handle of its own: two tasks bound from two events; the first worker's dispatch killed after its mark's
commit, by `kill_after` set to the handle's `commits()` plus one; the second worker's response lost, by
`lose_next_response`; a takeover by a successor, who reconciles the first operation and requests and dispatches a
third; the wait's completion taken in and settled; and a takeover of the second task by a further worker, who
reconciles the second operation. An observer scans the operations after every call and collects five facts: an
error when an operation first reads `Failed`, `Unknown` or `Dispatched` (keyed by the operation and that state), a
receipt when its `receipt` is first set.

The check runs once, after call 19. An entry stands for a fact where its `task` is the fact's task, its `inputs`
hold the operation's key, and it has the kind label `receipt` and no failed outcome for a receipt, or a failed
outcome for an error. A standing entry meets W7 where its walk returns a stored event whose id is the id of the
event the script passed to the `bind` call that returned the fact's task, and whose stored `task` is that task. The
check gives one line for a fact with no standing entry, one for each standing entry whose walk misses, and one for
each further stored entry whose walk returns no stored event. The lines of the facts come first, in call order, a
fact's standing entries in key order; the further entries' lines follow in key order. W5 to W7 reach the five facts
alone: a further entry may end at any stored event.

The main case, `invariant::i11::every_new_receipt_and_error_walks_to_the_event_that_started_its_task`, asserts no
line as its last assertion. On this increment's kernel, which writes no trace entry in any call of the script, its
one panic holds the case's name, the seed, "the fixed case", the count 5 and five lines, each ending "no trace entry
stands for it". Two controls judge planted entries alone: an entry of a writing kernel that stands for a fact would
give that fact the standing entry that a planted defect takes away (rows 1 to 7 below), while the walk of each judged
entry still reads the whole snapshot. `planted_paths_pass_the_same_check` plants, for each fact, an entry caused by
the event the fact's task was bound from and behind it the entry that stands for the fact, whose `inputs` hold the
fact's task key beside the operation's key, before it for a receipt and after it for an error; the check gives no
line. The same case plants the whole paths three more times, each time with the entry of one receipt holding no
outcome, and the check gives no line: W5 takes a receipt's entry with no outcome or with `Completed`.
`each_planted_defect_is_named` plants one of eighteen defects for one fact at a time and asserts the count of
lines and the reason of the first line. Rows 1 to 12 are the ticket's table. In row 12 the entry with no cause sorts
before the whole path's entry for the first, third and fifth fact and after it for the second and fourth. Rows 13 to
15 give the planted first entry a cause that names an absent event, the fact's stored task, or the entry itself, so
the reasons of `Dangling`, `NoRootKind` and `Cycle` each stand in the fact's line and in the first entry's line.
Row 16 plants the whole paths and one more entry of the fact's task that names the fact's operation in `inputs`,
holds the kind `planted-step`, no outcome and no cause, and stands for no fact; the check gives its one line. Row 17
adds to the `inputs` of the entry that stands for the fact the key of an absent event; the check gives the fact's one
line with the reason of `Dangling`, so a check that starts its walk behind the standing entry fails the row. Row 18
plants, for an error, the whole paths and one more entry of the fact's task that names the fact's operation, holds
the label `receipt` and a failed outcome, and is caused by the other task's event; it stands for the error under any
kind label, and the check gives its one line, "an event of another task".

The check reads one snapshot after call 19. It shows which entries stand for each fact and where every path ends; the
writer's duties on which call writes an entry, in which commit, and in what order the first send's mark and the
destination's call run stand as the writer's obligations below, beside decision 9's limits of the test.

## What the file fixes for the next increment's writer

The file is to be sealed by its digest, so the next increment's writer makes the main case pass with no change to
it. It fixes:

- W5 to W7 for the five facts, and a path to a stored event for every entry the 19 calls store (W1 to W4 as one
  snapshot shows them). W5: for each receipt stored on an operation, an entry has the kind label `receipt` and no
  failed outcome, names that operation in `inputs`, and has the operation's task as its `task`. W6: for each
  operation that enters `Failed` or `Unknown`, and for each operation that a call left `Dispatched` and a later call
  settles, an entry has an `outcome` of `Failed`, names that operation in `inputs`, and has the operation's task as
  its `task`; the call that stores the outcome writes it, and for an attempt left open, the call that settles it
  does. W7: following `cause` from an entry that stands for a receipt or an error ends at the stored event that
  started the operation's task, the event from which `bind` made the task, compared by its id; an event bound to
  that task later, such as a wait's completion, never ends such a path. The check reads W7 as the event id the
  script passed to the `bind` call that returned the fact's task, at a stored event that names the task.
- The kind label text `receipt`, a constant of the file, for an entry that stands for a receipt.
- That the call which stores `Failed` or `Unknown` writes the failure's entry, and that the call which settles an
  attempt left open writes its entry (W6). The one snapshot shows that the entries stand, and the writer owes the
  call that writes each.
- That a first send's `dispatch` applies the mark as its one commit ahead of the destination's call: the kill lets
  exactly one more commit of the handle land, and after call 9 the file asserts the mark, one held write and the
  killed handle.
- That the stores admit an entry with any cause.
- That a takeover's `claim` changes the task alone: the file's copy of the takeover helper compares the whole store
  around it, so `claim` writes no entry.
- Its compile surface: the signatures of the verbs it calls (`intake`, `bind`, `claim`, `commit_step`, `dispatch`,
  `reconcile`, `request_effect`, `settle_wait`), `TraceEntry::new`, the names of F6 (`cause`, `inputs`, `outcome`,
  the three variants of `Cause`, `Outcome::Completed` and `Outcome::Failed`), `causal_root` with the variants of
  `Root` and `PathFault`, `Snapshot::new`, and `Outcome::failed` with `FaultClass::UnknownOutcome` and one code
  label.

That writer may put an entry, without changing a sealed report, in `bind`, in a step that handles an event or names
an effect, in `request_effect` and in an outcome's commit; in a registration and in a settlement it rides inside the
commit that stores the wait or the settlement. The kernel's own unsealed cases pin the kinds a verb puts
(`crates/tod-kernel/tests/acceptance_p6.rs` and the put list of a registration in `crates/tod-kernel/tests/verbs.rs`);
the next increment changes them.

## The texts sealed with the file

- The code label of a planted failed outcome: `planted-unknown-outcome`, under the class `UnknownOutcome`. The check
  reads neither the class nor the code.
- The kind labels of the planted entries: `planted-step` for an entry the event causes and for the entry of row 16,
  `planted-error` for an entry that stands for an error, beside `receipt` for an entry that stands for a receipt.
- The reasons of a line: "no trace entry stands for it"; "its path ends at an event of another task"; "its path
  ends at a later event of its own task"; "its path ends at a legacy root"; "its path ends at a record that is no
  event", which no case reaches while events alone start a path; and one for each fault: "its path starts at an
  entry the snapshot lacks", "its path stops at an entry with no cause", "its path stops at an entry that names a
  key the snapshot lacks", "its path stops at a cause of no root kind", "its path returns to an entry it has
  passed", and "its path stops at a fault this file has no words for" for a fault added later. The reason is chosen
  by `matches!` on the fault's variant in an `if` chain that ends in an `else` with that last text: a `match` that
  lists every variant of a closed enum and ends in a catch-all arm meets the compiler's unreachable-pattern warning,
  which the workspace's clippy run refuses.
- The five calls' labels: "call 9, the killed dispatch", "call 10, the dispatch whose response is lost", "call 13,
  the successor's reconcile", "call 15, the successor's dispatch" and "call 19, the further worker's reconcile". A
  line reads `the <receipt|error> on <operation key> of task <task> after <label>: <reason>`, with `entry <id>`
  before the reason for a standing entry; a further entry's line reads `entry <id>, standing for no fact: <reason>`.

## What a test file beside the sealed ones builds

This extends the list of "One sealed file tests against the contract alone"
(`9-one-sealed-file-tests-against-the-contract-alone.md`) for a test file beside the sealed ones: such a file may
build trace entries through `TraceEntry::new` and set `cause`, `inputs` and `outcome` on them, and builds a failed
outcome through `Outcome::failed`. `trace_path_i11.rs` copies the helpers it needs from the sealed files (the seed's
parser, `Call`, the fixture's registration, the workers and the takeover), implements no port, writes no struct
literal of a workspace type, reads no `.0`, and reads `Outcome` by a partial match that a later field of `Failed`
leaves compiling.

This entry also corrects the first sentence of that entry, that `crates/tod-core/tests/invariants.rs` holds every
invariant case: it holds the cases of invariants 1 to 6, under `invariant::i1::` to `invariant::i6::`, and
`trace_path_i11.rs` holds the cases of invariant 11, under `invariant::i11::`. `invariants.rs` stays the one file of
the workspace that matches `crates/*/tests/invariants*.rs` or `tests/invariants*.rs`.

## The filter line and its end

`.config/nextest.toml` holds `nextest-version = "0.9.77"` at its top and, under `[profile.default]`:

    default-filter = 'not (binary_id(=tod-core::trace_path_i11) & test(=invariant::i11::every_new_receipt_and_error_walks_to_the_event_that_started_its_task))'

This extends "A new gate starts in observe mode" (`9-a-new-gate-starts-in-observe-mode.md`) to one case, and
replaces the sentence of "The integrity binary leaves observe mode" (`63-the-integrity-binary-leaves-observe-mode.md`)
that `.config/nextest.toml` holds the profile's heading alone: it holds these two lines. Then
`cargo nextest run --workspace` skips that one case and runs the file's two controls; the mutation configuration runs
each mutant's tests under this profile, so the line keeps the mutation baseline green. A bare `cargo test -p tod-core`,
or `cargo test --workspace`, runs this binary behind the core's other integration targets and stops there while the
case fails (`--no-fail-fast` runs the targets behind it), so the core's doc tests run through
`cargo test --doc -p tod-core`. The next increment, whose writers make the case pass, removes the filter line. The
setting needs cargo-nextest 0.9.77 or later: from 0.9.55 on, an older nextest stops at the version line with an
error before it runs a test. The build host runs 0.9.152.

## The decisions this ticket made

The main case's name says "the event that started its task", the ticket's alternative to the proposed
`every_new_receipt_and_error_walks_to_an_event_of_its_task`, since an event bound to the task later fails W7. The code
label, the two kind labels, the reasons other than the first and the five calls' labels are the texts above.
