# A finish's refused protected check is a refusal only beside a failing state inside the call
Area: Simulation rig

The rig's tenth case, `sim::i4::a_finish_reads_again_the_counted_rows_its_commit_has_no_room_for`, runs the
kernel's finish beside owner links whose results and read grants a reviewer slot moves, and the roles' shared
finish step judges a refused protected check by the states of the store inside the call. The case is evidence of
the rig's own judgment of a refusal and of no graded clause of invariant 4 in the core.

**The fixture's links.** `world::Fixture` gains `links`. Where it is above 0, `World::try_new` draws one scope id
as the links' compartment ahead of the root, and for each finding in subject order it mints `links` link ids,
sorts them, and stores for each a `Link` of kind `judges`, origin `Owner`, to the finding, in the root's scope and
the links' compartment, with one blob as its evidence, and a `Claim` in state `Verified` on the finding that cites
that blob, all in the fixture's commits of `Expect::Absent` puts. Every scope row of the fixture reads the
compartment; no scope row names it as its own. `World::judged()` answers `Some(Judged)` exactly where `links` is
above 0: the compartment, the grant every scope row holds, that grant without the read of the compartment
(`narrowed`), and for each finding the result of its last link in key order (`last`). With `links` at 0 no id is
drawn and the fixture stores the records it stored before, so every case of the base keeps its digest.

**The reviewer's move is a host's commit.** The role `roles::reviewer::Reviewer` holds one slot. Each move is
one commit through `SlotContext::store()` under the versions read: it disputes or verifies the results of
`Judged::last`, narrows or widens the read of the compartment on the source's scope (row 0) or the root (row 1),
or turns, which narrows the source's scope and disputes the results in one commit, so that a finish can read the
grant ahead of the move and the result behind it. From each state of the two rows and the results, `next` gives
the one move that leads back toward the fixture's rows; behind each of the three first moves (dispute, narrow the
root, turn) the chain of `next` ends there in 1, 5 and 2 steps. A new trip starts in the fault phase alone, while
trips are left (`TRIPS`, 9) and a task runs or a bind or a send is open; its pick is the decision kind
`KIND_REVIEW` (0x0601). A counter of `roles::reviewer::witness` rises by one for a move whose commit was made
and whose every written record reads back equal from the store.

**The window.** `ports::Window` holds two flags, `passed` and `refused`. The engine's start hook opens a slot's
window at a `CommitStep` mark that finishes under a lease, with the oracle on and links in the world, and its
first value is `slot::protected` of the world's snapshot at the mark; it removes the slot's window at the slot's
next start mark. `Run::judge` gives each open window `protected` of every snapshot it judges: a passing one sets
`passed` and a failing one sets `refused`, and a flag once set stays set. A valid refusal requires one store
state during the call that contains all rows supporting the refusal, so `roles::finish_class` takes
`Unproven(ProtectedCheck)` as `Class::Refused` where the world holds links and the window is absent or holds
`refused`; under a window of passing states alone the finish fails as `unclassified-error`. Every other input
goes to `classify(error, false)`. The window judges with the oracle on alone: with the oracle off no window opens,
so every `Unproven(ProtectedCheck)` of a finish in a world with links is a refusal, and both settings give one
digest for a run that satisfies the checks. The finish counts `finish.unproven` for each `Unproven(_)` it
classes.

**`protected`** is the rig's statement of the kernel's protected check on one snapshot. It is false where the
task is absent, and true for a task that serves the goal. For a task that serves a finding it is false where the
chain from the task's scope does not resolve, a counted link holds no blob or more than one, a result on the
link's blob is `Disputed`, or no result on it is `Verified`. A link counts where it points at the finding, its
origin is the owner, its kind is `judges`, and every scope of the chain reads its compartment; a result of a link
is a claim on the finding whose first evidence is the link's one blob.

**The sentences this entry changes.** In `27-the-role-core-s-error-classes-come-from-the-reference-kernel.md`:
"`roles::classify(error, moved)` classifies every verb error of a role step in one function." and "Every other
value, `WrongTask`, `NotCorrelated`, `PayloadMissing`, `TooLarge`, `NotLeased`, `Unproven(_)`, `Trace(_)`,
`NotBuilt` and any value a later kernel adds to the `#[non_exhaustive]` enum, takes the wildcard arm." A finish's
`Unproven(ProtectedCheck)` in a world with links now has a class of its own ahead of `classify`, by the window;
every other value keeps its arm. In `28-the-oracle-switch-and-the-cost-of-a-snapshot.md`: "The switch turns off
the predicates, the call rules and the end conditions alone: every other failure, such as a bound, a panic,
`not-live` or an unclassified error of a role step, fails a run with the oracle off too." It no longer holds for
that class: with the oracle off such a finish is a refusal, and with the oracle on it is an unclassified error
where every state inside the call passed the check. The doc comment of `report::Oracle`, which states the same
sentence, keeps its text; this entry states the exception.

**Three rows** that the table of `28-the-engine-s-witness-counters.md` gains:

| Counter | Counted where |
|---|---|
| `finish.counted` | a finishing commit that applied and put the lease's task in a world with links, where the commit's checks hold a link's key |
| `finish.full` | a finishing commit that applied and put the lease's task in a world with links, whose fences, checks and puts number `TRANSACTION_BOUND` (64) or more |
| `authority.step_refused` | a port call of a slot inside a `CommitStep` mark that ended refused with a conflict on a scope key |

Together the first two show a finishing commit that checks a link's key and fills `TRANSACTION_BOUND`. The
kernel's read again of the rows past the commit's room happens inside the call, and a later unit that records a
call's reads observes it. The arm of `authority.step_refused` stands ahead of the arm of a
finishing mark in the hook `after`, so a finishing step refused on a scope key is counted there; it counts in
every world.

**The case.** `scenarios::authority::I4_ONE_TASK_SHAPE` is `I6_CRASH_SHAPE` with one task a run: two slots of the
tasks role, one task that serves a finding, mixed rows and a crash of the task's first holder. The case puts the
reviewer in as slot 0 and sets `links` to `LINKS_PAST_ROOM` (32), so the store holds 32 owner links and 32
`Verified` results for the one finding, more counted rows than one commit has room to check.

**Two seed lines.** Issue 425 lists a tried row's first failing seed in the pull request's description. By the
lead's ruling for this cycle, a tried row that fails in the walk of seeds 0 to 1,023 also takes a seed line at
its first failing seed, so `sim/seeds.txt` gains the lines of seeds 699 and 89 of the case.

**What the three new items were weighed against.** `ports::Window` against the landed `pm_week::Window`, an enum
of another meaning (where an action falls against a commitment due at a time); the rig's window names the states
of one port call, and the two stand in separate modules. `slot::protected` against the core's predicates, none of
which reads a link's kind or a result's state, and against the kernel's `protected_check`, which is the code under
judgment, so the rig states the check itself. The module `roles/reviewer.rs` against more moves of the `Operator`
of `424-an-operator-slot-moves-scope-rows-and-the-call-rule-admitted.md`: the operator moves one row and restores
it at its next step, while each trip of the reviewer moves two rows and the results in an order that `next` leads
back; the reviewer shares the operator's question of open work through `operator::open_work`. The operator and
the reviewer run in separate worlds: each writes a scope row's whole authority from its own model, and the first
case that runs both in one world makes each derive the new authority from the row as read.

**What this entry judges, and what waits.** It judges a refused finish alone. A finish that commits beside a
state that fails the check is judged by a call rule on a committed finish, which waits with a later unit, with
the list of the rows that a passing state counts. The window takes every state up to the role's read of it; a
later unit cuts it at the call's last new read. With the oracle off the window stays unjudged.
