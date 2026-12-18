# The sentences that a stand ending by time ends or narrows
Area: Kernel verbs

`337-claim-grants-a-task-at-the-restart-bound-behind-a-rest.md`, `337-one-stand-at-the-restart-bound-keeps-one-note-and-one-alert.md`
and `337-a-seeking-pass-reads-on-past-pages-of-resting-tasks.md` make these published sentences false. Each is
quoted here and ended or narrowed; every landed file keeps its bytes, and so do the specification's body and its
catalog, `docs/properties/tod-serve-first-deployment.md` at commit `91bc08de` of the branch `tod/tod-1/shape-25`.
The list is what a search of `docs/decisions/`, of the specification and of the rustdoc for the bound found, and
is no closed list.

**Of #209, amended by name.**

- R9: "A task takes at most 8 grants with no committed step between them; the claim that would be the ninth is
  refused, and one alert names the task." Amended: a task takes 8 grants with no committed step between them at the
  pace of its leases, and then one grant a rest; a claim inside a rest is refused, and one alert names the task for
  each stand.
- R10's proviso, "provided the task stays under the restart bound": a task at or past the bound is granted again
  behind each rest, so the proviso narrows to a task one of whose runs commits a step; a task whose runs end with no
  step for their own reason is started again for good, as
  `337-the-limits-of-a-stand-that-ends-by-time.md` states.
- D2's part (c): "A claim of a task whose count stands at or above `RESTART_BOUND`, 8, answers the new error
  `RestartBound`" ends; such a claim answers `RestartBound` while the task rests, and is judged as a claim below the
  bound behind the rest. Its "The bound stands above the greatest run of grants without a step in the workspace's
  tests, 5, and no stored byte holds it." ends for the first clause: the rig's listed cases reach the bound, and
  the entry of the rule states the sweep; no stored byte holds the bound or the rest's figures.
- D2's paragraph on the listing: "The task stays in the index until an operator cancels it or a step under its last
  grant commits" ends; the task stays in the index and is granted again behind its rest.
- CL-8's rule: "A task takes at most 8 grants with no committed step between them, and the claim that would be the
  ninth answers `RestartBound` (count at or above the bound). A refusal writes no task row, so the task stays in the
  claimable index until an operator's cancel or a committed step under the last grant's token." Amended: the claim
  that would be the ninth answers `RestartBound` while the clock stands inside the rest of the eighth grant's
  lease; a refusal writes no task row, and the task stays in the claimable index, granted again once the store's
  clock passes the rest.
- CL-9's "a count at or above the bound `RestartBound`" narrows to a resting task; the rest of the order stands.
- CL-11's "(one task at one token)" ends: one stand is one task from the grant that brings its count to the bound
  until its next committed step or its cancel, and its note stands at the stand's token.
- CL-16's rule: "A seeking worker whose page holds only tasks at the bound claims an eligible task behind that page
  at its next pass, with no cancel. k full pages cost k idle passes ahead of each grant, since a grant drops the
  seek's cursor." Amended: a seeking pass whose full page holds only resting tasks reads the next page in the same
  pass, up to four pages, and claims an eligible task behind k full pages with no idle pass where k is at most 3;
  the read-on's entry states the range of the old figure by phase.
- The limit "a task behind full pages of tasks at the restart bound waits one idle period a page", which
  `216-the-limits-of-the-service-and-its-loop.md` repeats, narrows to the take-in's wait of a batch's first claim
  and of a lone arrival, and to one idle pass for each four full pages behind more than three.
- "a way back to claimable for a task at the restart bound stays for later" ends: time is that way back.

**Of `215-claim-refuses-a-task-at-the-restart-bound.md`.**

- "A task takes at most `RESTART_BOUND`, 8, grants with no committed step between them." ends, as R9 above.
- "`claim` refuses a task whose count stands at or above the bound" narrows to a task inside its rest, as case 7,
  `claim_past_the_bound_is_refused_and_alerts_once`, still reads.
- "so it counts the grants since the task last made progress" ends: it counts the grants since the task's last
  committed step, and a wake that makes progress with no committed step adds one.
- "The bound stands above the greatest run of grants without a committed step in the workspace's tests. That run
  was 5 in the workspace's tests and 2 in the sealed files when it was measured at commit `74ab22e`" ends for the
  rig's listed cases, which reach 8 at four seeds of 65,536; the figure stays a working figure beside the rest.
- "A stand at the bound is one task at one fencing token whose count is at or above the bound." ends, as CL-11
  above.
- "bring the task to the bound and to an operator's cancel" ends: they bring the task to the bound and to a rest.
- "the task stays in the claimable index until an operator's cancel or a committed step under the last grant's
  token" ends: it stays there, and a grant behind its rest takes it out while its lease is live.
- "so k full pages cost k idle passes ahead of each grant, since a grant drops the seek's cursor. Case 14 holds it
  for a page of 64." ends: case 14 reads one pass of two page reads.
- "until one of them is cancelled, steps under its last grant's token or renews to a later due time" ends for a
  caller of `next_work`: a task at the bound also leaves the first page while a grant behind its rest holds it.
- "A way back to claimable other than a cancel or a step is no ticket's yet." ends: a rest's end is that way back.

**Of `215-the-restart-alert-names-the-task-at-the-bound.md`.** "`token` is the task's fencing token at the
refusal, the token of its last grant" narrows: the token is the stand's, which is the last grant's at a count of 8,
as case 7 still reads. The rustdoc of `Alert` in `crates/tod-core/src/records/alert.rs`, a file that this ticket
leaves, says that "`token` is the fencing token of the task's last grant, so each stand of a task at the bound has
its own alert"; its first clause narrows the same way, and its second stands.

**Of `215-the-fourteen-cases-of-the-pause-and-the-restart-bound.md`.**

- Row 7's first clause, "A task takes at most 8 grants with no committed step between them", narrows to the grants
  ahead of the first rest, as case 7 still reads.
- Row 14's "at one idle pass a page ahead of each grant" ends: case 14 claims in one pass of two page reads.
- "Case 14 reads one lookup of each stand's note in the first pass, in the page's order, and none in the second"
  ends: case 14 reads the 64 lookups in the page's order ahead of the pending task's claim, in its one pass.
- "Each plants one renewal of the page's last task inside the first pass and reads the pending task claimed at the
  second pass" ends for `seeking_passes_claim_behind_a_full_page_whose_last_task_renews_after_its_refusal`, which
  reads the pending task claimed in the pass of the renewal, and stands for
  `seeking_passes_claim_behind_a_full_page_whose_last_task_renews_inside_its_claim`. The cancel case that "reads
  the same" reads as the first of the two.

**Of `215-the-seek-s-cursor-is-the-page-s-own-last-pair.md`.**

- "Each such page costs one idle pass ahead of the grant" ends: such a page costs one page read of the same pass.
- "and the eligible task is claimed at the pass behind the last such page" ends: it is claimed in the same pass.
- "With no renewal it reads one refused claim and the grant at the second pass. Behind one such renewal, which the
  holder makes through `renew`, it reads the refused task listed again, a second refused claim, and the grant at the
  third pass and at no earlier one" ends, by what the restated case reads: with no renewal it reads one refused
  claim and the grant in one pass of two page reads; a task listed again costs one page read of the same pass, and
  the grant comes at that pass's third page read and at no earlier one.
- For `seeking_passes_claim_behind_a_full_page_whose_last_task_renews_after_its_refusal` and
  `seeking_passes_claim_behind_a_full_page_whose_last_task_is_cancelled_in_the_pass`, "Each reads the first pass
  `Idle`" with "the second pass `Claimed`" ends: each reads one pass `Claimed` with two page reads.

**Of `215-the-sentences-that-the-pause-and-the-bound-in-claim-end.md`.**

- "`RESTART_BOUND`, 8 grants with no committed step between them, bounds a task's restarts" ends: it paces them, 8
  grants at the pace of the leases and then one grant a rest.
- "writes a row that `claim` refuses until an operator's cancel or a committed step under the last grant's token"
  ends: the row is refused while the task rests.
- "a count at the bound answers `RestartBound` to the holder's own claim and to another worker's past the expiry"
  narrows to a task inside its rest, as cases 7 and 12 still read.

**Of #216's entries.** "`claim` refuses a task whose count of grants with no committed step stands at
`RESTART_BOUND`" of `216-how-each-part-of-72-s-blocking-condition-is-met.md` narrows to a task inside its rest; the
restarts are bounded as a throttle, as the rule's entry states. Of `216-the-limits-of-the-service-and-its-loop.md`,
"and stands at the restart bound", of a task that is refused at its commit on each claim, narrows: such a task is
started again once a rest.

**Of `306-a-dead-spool-handle-ends-the-host-as-a-store-s-fault-does.md`.** "a task at `RESTART_BOUND`, 8, stays
refused by `claim` after the cause is repaired, since only a committed step sets the count back to 0" ends: once the
cause is repaired, the task is granted behind its rest and its step sets the count back.

**Of `82-a-seeking-pass-reads-behind-a-full-page-of-refused-claims.md`.** "Each seeking pass reads one page of
`ClaimableFrom` at the worker's page limit" and "Each seeking pass reads one page of claimable tasks and stops at its
first grant." both narrow to every page but a full one of `RestartBound` answers, as
`seeking_passes_claim_behind_a_full_page_of_refused_claims` and `worker_keeps_a_task_it_parked_across_a_busy_store`
still read.

**Three sentences stand as written.** "a granted claim stores the count it read plus one", which holds below
`u32::MAX` and which the rustdoc of `Task` repeats in a file that this ticket leaves; "A later stand of the same
task, at a higher token behind a step and eight more grants, takes another note", since a stand ends at a step; and
the rustdoc of `AlertKind::RestartBound`, which names the refusal that the alert reports, in a file that this ticket
leaves.

**The rustdoc.** The change edits the module line of `crates/tod-core/src/verbs.rs` to say that `RESTART_BOUND` and
the `REST_*` figures pace a task's grants, documents `REST_TERMS`, `REST_BASE_RESTS` and `REST_CEILING_TERMS`, and in
`crates/tod-kernel/src/leases/mod.rs` gives `restart_alert` the stand's token and the new `resting` its rule. The
worker's comment check refused two or three wordings each of the other rustdoc that the change touches, so these
landed sentences keep their bytes and are narrowed or ended here:

- Of `RESTART_BOUND`, "`RESTART_BOUND` limits grants per task between committed steps" ends, as the sentence of
  #215 above that the bound "bounds a task's restarts": it paces them. Its "`claim` refuses a task whose
  `grants_since_step` is at least `RESTART_BOUND`" narrows to a task inside its rest; `rest_ms` carries no rustdoc,
  and the rule's entry states its schedule.
- Of `claim`, "a `grants_since_step` at or above `RESTART_BOUND`, `RestartBound`" narrows to a resting task, and
  "A grant stores the count plus one" to a count below `u32::MAX`, where the raise saturates.
- Of `claim`, "A stand is one task at one fencing token whose count is at or above `RESTART_BOUND`", and of its
  refusal, "(one task at one fencing token)", end as CL-11 above.
- Of `KernelError::RestartBound`, "The first such answer at one fencing token of the task follows the commit of the
  restart alert's note" ends: the first such answer of a stand follows that commit.
- The seek of `crates/tod-kernel/src/worker/mod.rs` carries no rustdoc of its read-on; the read-on's entry states
  it.
