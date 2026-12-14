# A step is refused TooLarge only where every row its commit names stands
Area: Tasks, ledger and gate

Decision 6 of the specification of the kernel's preconditions of the first deployment (#156) and its rules R9 and
R10 change when `commit_step` answers `TooLarge`. This entry replaces four passages of "The staged finish, a
completion beside its settled wait, and a handled mark that names its continuation"
(`58-the-staged-finish-a-completion-beside-its-settled-wait-and-a.md`): "Within one plan, every refusal the kernel
judges stands before the first blob put" becomes "Within one plan, every refusal the kernel judges before the size
rule stands before the first blob put, and the size rule's `TooLarge` follows the payload puts"; "or where
`TooLarge` comes from the store's answer to the commit, which comes last" becomes "or where an earlier plan over
the bound stored its payloads and its size check found a moved row, or where `TooLarge` comes from the step's
plan, which judges the size after its payload puts, or from the store's refusal of a commit that holds a body past
`MAX_BODY_LEN`, which comes last"; the sentence "A finishing commit past the transaction bound reads those scope
rows again in the same way before it goes to the store" gives way to the rule below; and the clause "or with
`TooLarge`" that follows it is dropped, since a peer commit confined to scope rows now moves a row that the size
rule reads again. The sentence of that entry "A `TooLarge` answer of `commit_step` or `register_wait` stands after
the fence accepts the lease once more" stays true: the second acceptance of the lease behind a `TooLarge` answer
keeps its place at both callers. In "Lease renewal, the work queue, the wake context and a cancel that reaches the
task tree" (`57-lease-renewal-the-work-queue-the-wake-context-and-a-cancel-t.md`), the sentence "One parks with
more new waits than the transaction bound holds: the step answers `TooLarge` and writes nothing" no longer holds
the arm `CommitError::Invalid` of the kernel's error mapping, since such a park never reaches the store. The case
`acceptance::p3::a_registration_past_the_body_bound_answers_too_large` holds that arm now: a registration binds an
unbound completion whose body fills `MAX_BODY_LEN`, the store refuses the commit as invalid, and the call answers
`TooLarge` after one commit attempt. The verb test of the park keeps its answer.

**The rule (R9, R10).** A step whose planned commit holds more than `TRANSACTION_BOUND` entries (`>`, not `>=`)
answers `TooLarge` only where every row that commit would check or put stands as the plan read it: each check, and
each put's expectation, the task row's put among them. Where one moved, the step plans again and answers what a
later plan gives, for a finish, a park and a continuing step alike. A task row changed under the same fencing
token between the plan's read of it and the helper's, as by a peer's `request_effect` under the same lease, is
such a moved row; a change that lands after the helper's read is ordered after the answer, and the second
acceptance of the lease reads the task row once more for a lost lease alone. This narrows R10's "between the plan
and the answer" to the helper's read of the task row. The step's plan makes the check once
its transaction is complete, in place of the second read of the scope rows that a finish alone made before. The
plan returns `TooLarge` as its error, and the list of refusals that the plan judges again under the task's version
keeps that error out, so the second acceptance of the lease runs behind it. A plan over the bound is never sent
to the store, so no commit attempt is made for it. No other verb makes the check, and `dispatch` keeps every
answer.

**The helper.** The kernel's private `stands` reads again, by key, each key that the transaction checks and then
each key it puts, in list order, and compares the key's stored version with the entry's expectation through
`Expect::holds`: the expected version, or absence. It stops at the first row that moved. It compares versions, not
content, so a row put again with equal content has moved. It reads no fence: the step's transaction puts the fenced
task's row under the version read with the lease's token, and a token changes only in a put of its task row, so a
moved token fails that put's expectation.

**Why the answer is true.** The argument rests on four properties of the store: each applied put raises its key's
version, no row is removed, a read holds every commit completed before it, and a token changes only in a put of
its task row. A row that shows the plan's version at its second read held that version from the plan's first read
of it through the second read. The second reads are a finish's point reads of its counted rows past the room, as
"A finish over more counted links than one commit holds commits"
(`172-a-finish-over-more-counted-links-than-one-commit-holds-commi.md`) defines the counted rows and the room, and
the helper's reads, and every first read of the plan comes before every second read, so the rows stood together at
one instant after the plan's last first read and before its first second read. A plan made at that instant from
those rows, and from the choices the plan made from its index reads, holds the same entries, so it would be over
the bound too. This narrows the sentence of decision 6 of #156 "a plan made from those rows at that instant holds
the same entries" to the plan's own index choices, for the reason the next paragraph gives.

**Its limit.** The argument covers the rows the commit names and a finish's counted rows, each as it stood at its
reads. It does not cover an index read as a whole: an index entry that arrived after the plan read that index is
ordered after the answer. Such entries are a pending completion of a new wait, an owner link or a result first
committed after the finish's walks and, until a registration puts its task's row, a registration that lands after
a finish's wait check. Where such an entry would change a choice the plan made from that index, such as which
pending completion a new wait takes, and the commit names its row, a plan at the instant above can choose
otherwise, and the step answers from the choice its plan made. The order these entries take after the answer is a
serial order of the commits and can differ from their real-time order: an unlisted completion that arrives after
the plan's lookup and before a peer settles another wait of the task is ordered after an answer that rests on the
plan's read of that settlement. A change to an existing row that the commit does
not name and the finish did not count, made after that row's last read, is ordered after the answer in the same
way: an uncounted result on a counted link's copy that turns `Disputed` after a single-read walk of results, and
the other rows that "What waits" of the staged-finish entry lists. The revision of the finding that Q10 of the
specification defers closes those cases.

**One budget.** A moved row spends one of the `ATTEMPTS` plans of the call, so a step cannot loop. The eight plans
are one budget shared by a conflict, a moved row under a refusal, a moved row under the size check and a moved
counted row past a finish's room. A step whose row moved answers what a later plan gives: `Ok`, a refusal by its
cause, `LeaseLost` where a plan remains, or `Contended` from the eighth plan, where the kernel answered `TooLarge`
before this change (row C8 of the specification's "What changes for a caller").

**What a refusal leaves.** A step refused `TooLarge` writes no record. The payloads its plan stored stay in the blob
store, as they do behind a conflict, a fence or a port failure. A park or a continuing step whose plan over the
bound stored its effects' payloads and then found a moved row can leave those payloads unnamed by any record where
a later plan answers for the call; a finish plans no effect and leaves none. Since the plan never reaches the
store, a stable
step over the bound on a handle that reads and refuses commits answers `TooLarge`, where the store's refusal of the
commit answered `Unavailable` before this change; the answer shows nothing on whether the handle can write, and a
read failure or a lost lease keeps its own answer. The runner port's `RunRefusal::TooLarge` is the wake context's
tag alone and is untouched by this rule.

**What decision 6 weighed.** One fresh plan on a size refusal: that plan's own reads can straddle a peer's commit,
so it can answer `TooLarge` where no committed state is over the bound. Two plans that agree: sound, but the call
then holds the first plan's entries across the second. The check of every row the commit names answers from one
instant at which those rows and a finish's counted rows stood together, within the limit above, with no state
carried between plans.
