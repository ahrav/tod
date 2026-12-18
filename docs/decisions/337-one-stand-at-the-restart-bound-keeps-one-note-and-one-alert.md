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
stand's token rises with each grant and each rest writes a note, and where it stands below, as on a row at token 8,
the read stays at token 0 and the stand keeps one note. A row that the kernel writes reaches that count only behind
`u32::MAX` grants with no step, more than a million years of the store's clock at the ceiling's rest; such a row's
token stands above the excess, so from then on each grant moves the stand's token and each rest can write a note.
The
alert's code, text and id frame stand as #215 has them: the id still hashes the token, so a later stand of the
task, behind a step and eight more grants, takes another id.

**One note a stand.** A refusal looks up the note at the stand's id and, where it is absent, writes it as #215
writes it: the text's blob first, then the note, expected absent, under checks of the store's row and of the task's
version. A grant writes no note. So a stand holds at most one note however many grants it sees, and a later stand
of the task takes another. Where the blob store fails through a stand's first rest, no note is written while it
fails, and the first refusal that finds the blob store answering writes the stand's note, at the same id. A stand
that sees no refusal that can write it, or that ends by a step first, leaves none.

Weighed and not taken: a note at each token; and a rule that gives a row whose count exceeds its token its own
token, which was built first and kept the two forged cases of `acceptance_claim_bound.rs` unedited by a branch of
production code that forged rows alone reach.

**The listing and the `restarts` line.** `Kernel::status` lists a task as #215 has it: a task whose count is at or
above the bound and whose claimable time is at or before the read's clock, by the walk of the claimable index. Its
alert carries the stand's token, so `recorded` reads the one note through every rest of the stand. The line keeps
its bytes, `alert kind=restarts subject=<task id> onset_ms=<the task's creation time> recorded=yes|no`, and states
neither the count nor the time of the next grant; a figure in it returns with a ticket that changes `status`.
Under the live lease of a grant behind a rest the task is running and is not listed, as #215's rule has it for
every live lease; it is listed again from one millisecond past that lease's expiry, with the same alert. For a
task that reached the bound by grants whose answers were lost, `tod status` prints the same line: `recorded=no`
until a refusal's note commit applies, then `yes`. The listing reads the task's row and the note and no checkpoint
entry, so a task with no checkpoint entry reads as any other.

A `restarts` line now means that time ends the task's refusal at the bound: `claim` grants it again once the
store's clock passes its rest and the claim's other checks pass. Its bytes are the same at a first rest and at a
stand of hours. The source's oldest pending age, with the `pending` alert, grows while the task's event stays
pending, so it bounds how long a stand of the source's oldest task can have lasted; no figure of the status read
shows which rest a task is in. The health file reads `healthy` beside resting
tasks. The count on the kernel's status value is for a ticket of the service's status and alerts.
