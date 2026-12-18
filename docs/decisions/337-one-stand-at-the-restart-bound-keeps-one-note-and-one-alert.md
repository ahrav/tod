# One stand at the restart bound keeps one note and one alert
Area: Kernel verbs

This replaces the definition of a stand in `215-claim-refuses-a-task-at-the-restart-bound.md` and narrows the
token of `215-the-restart-alert-names-the-task-at-the-bound.md`; both files keep their bytes.

**The stand.** A stand is one task from the grant that brings its count to `RESTART_BOUND` until its next
committed step or its cancel. #215 defined a stand as one task at one fencing token. Each grant raises the token, so
under that definition a task that never steps would take a note at each grant behind a rest: a scratch form with a
fixed rest wrote 262 notes a day for one task.

**The stand's token.** The restart alert of a task carries the stand's token, the fencing token of the grant that
brought the count to the bound: the row's token less the count's excess over the bound, as `restart_alert` of
`crates/tod-kernel/src/leases/mod.rs` reads it. Each grant raises the count and the token by one, and no other put
of a claimable task's row moves the token, so the read finds the stand's token on every row that the kernel
writes. For a row whose excess stands above its token, which no verb writes, the read saturates at token 0. At a
count at `u32::MAX` a grant raises the token alone, so where the row's token stands above the count's excess the
stand's token rises with each grant and a refusal behind each rest can write a note, and where it stands below, as on a row at token 8,
the read stays at token 0 and the stand keeps one note. A row that the kernel writes reaches that count only behind
`u32::MAX` grants with no step, more than a million years of the store's clock at the ceiling's rest; such a row's
token stands above the excess, so from then on each grant moves the stand's token and a refusal behind each rest
can write a note.
The
alert's code, text and id frame stand as #215 has them: the id still hashes the token, so a later stand of the
task, behind a step and eight more grants, takes another id.

**One note a stand.** A refusal looks up the note at the stand's id and, where it is absent, writes it as #215
writes it: the text's blob first, then the note, expected absent, under checks of the store's row and of the task's
version. A grant writes no note. So while the count and the token rise together a stand holds at most one note
however many grants it sees, and a later stand of the task takes another; at a count at `u32::MAX` with a token
above the excess each grant moves the stand's id, and a refusal whose note commit applies at the new id writes a
further note (case 19's second leg). Where the blob store fails through a stand's first rest, no note is written
while it fails; the first refusal behind the store's recovery whose note commit applies records the stand's note,
at the same id. A note commit that answers `Unavailable` can have applied, and a commit that conflicts sends the
claim to fresh reads. A stand that sees no refusal whose note commit applies, or that ends by a step first, leaves
none.

Weighed and not taken: a note at each token; and a rule that gives a row whose count exceeds its token its own
token, which was built first and kept the two forged cases of `acceptance_claim_bound.rs` unedited by a branch of
production code that forged rows alone reach.

**The listing and the `restarts` line.** `Kernel::status` lists a task as #215 has it: a task whose count is at or
above the bound and whose claimable time is at or before the read's clock, by the walk of the claimable index. Its
alert carries the stand's token, so `recorded` reads the one note through every rest of the stand while the count
and the token rise together. The line keeps
its bytes, `alert kind=restarts subject=<task id> onset_ms=<the task's creation time> recorded=yes|no`, and states
neither the count nor the time of the next grant; a figure in it returns with a ticket that changes `status`.
Under the live lease of a grant behind a rest the task is running and is not listed, as #215's rule has it for
every live lease; it is listed again from one millisecond past that lease's expiry. While both counters rise,
the alert keeps its id. After a grant at a saturated count, the new id can read `recorded=no` even though
the previous alert's note still exists. For a
task that reached the bound by grants whose answers were lost, `tod status` prints the same line: `recorded=no`
until a refusal's note commit applies, then `yes`. The listing reads the task's row and the note and no checkpoint
entry, so a task with no checkpoint entry reads as any other.

A `restarts` line reports a due task of the claimable index whose count stands at or above the bound, and whether
its stand's note stands; it says nothing on whether the task's rest has ended. For a row with a stored expiry whose
rest the store's clock can pass, time ends the refusal at the bound: `claim` grants the task again once the clock
passes that expiry plus the rest and the claim's other checks and its commit pass. A row with no stored expiry, or
whose expiry plus the rest reaches `u64::MAX`, rests at every reading, as the rule's entry states. The line's bytes
are the same at a first rest and at a stand of hours. The source's oldest pending age, with the `pending` alert,
grows while the task's event stays pending; where that event arrived ahead of the grant that brought the count to
the bound, the age bounds how long the stand can have lasted, and no figure of the status read shows which rest a
task is in. Resting changes no health of its own: the health file reads as the service's other inputs set it. The
count on the kernel's status value is for a ticket of the service's status and alerts.
