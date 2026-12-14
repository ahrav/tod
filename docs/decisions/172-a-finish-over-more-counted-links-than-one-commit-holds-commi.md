# A finish over more counted links than one commit holds commits
Area: Tasks, ledger and gate

Decision 7 of the specification of the kernel's preconditions of the first deployment (#156) and its rule R11 let
a finish commit for any number of counted links where its fixed part fits. This entry replaces four passages of
"The staged finish, a
completion beside its settled wait, and a handled mark that names its continuation"
(`58-the-staged-finish-a-completion-beside-its-settled-wait-and-a.md`): in "Its commit puts the task under the
version read first, which guards the set of the task's operations, and checks each scope of the chain and each
counted link with its counted claim", the clause "and checks each scope of the chain and each counted link with
its counted claim" becomes "and checks each scope of the chain, then each counted link and result while the commit
has room, and the plan reads every other counted row again by key before the commit"; the sentence "A moved guard
starts a fresh judgment, so a counted result that turns `Disputed` under the finish gives
`Unproven(ProtectedCheck)`" becomes "A moved guard, or a counted row past the room that moved before its point
read, starts a fresh judgment, which gives `Unproven(ProtectedCheck)` where it still finds the counted result
`Disputed`; a counted row past the room that the commit does not also check and that moves after its last point
read is ordered after the finish"; the
sentence "A verdict over more links than the transaction bound holds, about thirty under a chain of two, is refused
`TooLarge` where the chain's scope rows still hold the versions the finish read" gives way to the rule below; and
in "What waits", the sentence "Its commit checks each scope of the chain, each counted link and its counted claim,
so a change to one of those rows stops that attempt" becomes "Its commit checks each scope of the chain and each
counted row it has room for, and the plan reads every other counted row again by key before the commit, so a
change to one of those rows before its last read stops that attempt".

It also amends decision 6 of the tasks, ledger and gate specification (#52) and its catalog record W-5. "The
finishing commit guards what the verdict counted" becomes "guards the chain's scopes and the task row, and each
counted link and result while the bound leaves room; a counted row past the room is read again before the commit",
and such a row that the commit does not also check and that moves behind its last read is ordered after the
finish. The size rule's `TooLarge` of a finish stands for its fixed part alone.

**The rule (R11).** A counted link is an owner `judges` link to the task's finding whose compartment every scope of
the chain can read. Its result is the first `Verified` claim on the task's finding, in key order, whose first
evidence entry is the link's blob, and a `Disputed` claim on that finding whose first evidence entry is that blob
fails the link, as the staged-finish entry states; a claim on another finding counts for nothing. The counted rows
are the counted links and their results. The fixed part of a finishing commit is its
fence, its task, the step's own puts and a check of each scope of the chain, and the room is what the bound of
`TRANSACTION_BOUND` entries leaves beside it. The step's plan builds the fixed part first. It then adds each
counted row as a check, one row at a time in the order the finish's judgment returns them behind the scope keys, a
repeated key included, while the transaction holds fewer than `TRANSACTION_BOUND` entries; a link's check may stand
in the commit while its result is read by key. The plan reads every counted row that the commit does not hold
again by key, in the same plan, after the judgment and ahead of the size rule of "A step is refused TooLarge only
where every row its commit names stands" (`172-a-step-is-refused-toolarge-only-where-every-row-its-commit-n.md`)
and the commit, and a moved row starts a fresh plan, which walks again. Where `d + 2L + w + e <= 62`, in the terms
below, the commit holds every counted row, the plan adds no point read, and the commit and its reads are as
before. A goal-serving finish holds no scope check and no counted row.

For a chain of `d` scopes, `L` counted links, `w` new waits and `e` events put, a finishing commit holds every
counted row where `d + 2L + w + e <= 62`, and commits for any `L` where `d + w + e <= 62`. Past that, the fixed
part alone passes the bound and the finish answers `TooLarge` by the size rule, after the counted rows are read
again by key, so a counted row that moved gives the answer of a fresh plan. These bounds count entries: the store
still judges each body, so a finish within them whose commit holds a body past `MAX_BODY_LEN` makes one commit
attempt that the store refuses as invalid and answers `TooLarge`, as a registration does for a completion stored
past intake's check whose bound body passes `MAX_BODY_LEN`.

**The instant.** The finish's walks read each counted row at one version, and each point read shows a row still
at that version. A row held that version from the walks through its point read, and a row the commit checks holds
it through the commit. So the counted rows, the scopes of the chain and the task row held the versions the plan
read together at one instant after the finish's walks and no later than its first point read, and the rows the
commit checks also hold them at the commit. The walks of the two indexes share no snapshot, and the verdict also
rests on rows it read and did not count: for those, the escapes that "What waits" of the staged-finish entry
lists, such as an uncounted result on a counted link's copy that turns `Disputed` after a single-read walk of
results, or index membership that moves across the pages of two equal walks, stand as that entry states them,
until the revision of the finding that Q10 of the specification defers. This narrows the sentence of decision 7 of
#156 "The verdict is then true of one committed state after the finish's walks and no later than its first point
read" to the counted rows, the scopes and the task row. The case
`acceptance::p3::a_finish_commits_beside_an_uncounted_result_disputed_behind_its_walk` pins the answer for a row
the verdict read and did not count: `Ok(())`, with `Done` stored beside the disputed result.

**The order rule.** A counted row past the room that the commit does not also check, and that moves after its last
point read, is ordered after the finish, as decision 6 of #52 already orders a link or a result first committed
after the finish's reads. A key the commit checks stays guarded through the commit, and a change between two point
reads of one key starts a fresh plan at the later read. The order is sound
while no writer of links or results decides from a row the finish puts, and no kernel verb writes either. So after
an `Ok` the store can hold `Done` beside such a row. The rule orders the finish against the writer of that row
alone: a third commit that reads the moved row, and the task as `Running` before the finish commits, sees a
history that no serial order of the three gives; this narrows decision 7's "the order is sound while no writer of
links or results decides from a row the finish puts" to the writer of the moved row. The case
`acceptance::p3::a_finish_commits_beside_a_third_commit_that_read_a_moved_row` pins the answer beside such a third
commit: `Ok(())`, with `Done` stored beside the disputed result. The first ticket that writes owner links or results decides the
finding's revision and the cap on owner links of one finding (Q10 of the specification); that revision closes the
case of the third commit as well, and until then the rule holds by its condition.

**What decision 7 weighed.** A limit on counted links as a stated rule, refused at the write that passes it: no
kernel verb writes a link or a claim, so the rule has no write to refuse. One guard for each link, with its result
read by key: it leaves a limit near 60 links. A finish in several commits: the task would stand between commits
with a verdict no single commit judged. The finish that checks what fits and reads the rest by key commits in one
transaction for any number of counted links where its fixed part fits, and a task that the kernel left `Running`
for good, behind about thirty counted links, can end `Done`.
