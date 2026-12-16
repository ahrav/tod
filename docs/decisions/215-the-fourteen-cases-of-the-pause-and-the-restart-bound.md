# The fourteen cases of the pause and the restart bound
Area: Kernel verbs

Each case holds one sentence of `215-claim-refuses-under-the-store-s-pause.md` or
`215-claim-refuses-a-task-at-the-restart-bound.md`. Cases 1 to 13 stand in
`crates/tod-kernel/tests/acceptance_claim_bound.rs` under `acceptance::claim_bound`, over one fixture whose claimant
runs over the acceptance support's hooked store, which records each applied commit with its guards and puts, and
over a blob store that can refuse its puts. Case 14 stands in `crates/tod-kernel/tests/acceptance_p5_loop.rs`
under `acceptance::p5`, beside the worker's case of a full page of refused claims, on that file's fixture. Each
case draws its times from `TOD_SEED`.

| # | Case | The sentence it holds |
|---|---|---|
| 1 | `paused_store_refuses_every_claim` | While the store's own scope row holds a pause time, `claim` answers `Paused` for every task id, ahead of every other answer, after one read of that row, with no clock read and no commit. |
| 2 | `a_granted_claim_reads_the_stores_row_once_and_checks_it` | A granted claim reads the store's scope row once, ahead of the task, and its one commit checks that row at the version read, or as absent, beside the task's put. |
| 3 | `pause_racing_a_claim_wins` | A pause that commits between a claim's read of the store's row and its commit fails that commit, and the call answers `Paused` with the task row unchanged. |
| 4 | `a_pause_on_the_tasks_own_scope_refuses_no_claim` | `claim` reads the store's own scope row alone: a pause on a scope of the task's chain refuses no claim. |
| 5 | `claim_propagates_a_failed_or_misshapen_store_row` | A failed read of the store's scope row, and a row out of the store's own shape, each answer `Unavailable` with nothing written. |
| 6 | `a_lease_taken_before_the_pause_renews_and_steps` | `renew` and `commit_step` read no pause, so a lease granted before a pause renews and commits its steps under it. |
| 7 | `claim_past_the_bound_is_refused_and_alerts_once` | A task takes at most 8 grants with no committed step between them; the claim that would be the ninth answers `RestartBound`, the first such claim writes one note that names the task, and a later one writes nothing. |
| 8 | `a_committed_step_sets_the_count_back` | `Task` holds a count of grants since its last committed step: a granted claim raises it by one and a committed step sets it to zero. |
| 9 | `park_and_wake_cycles_pass_the_bound_in_tokens_and_are_never_refused` | The fencing token does not serve as the count, since it rises on every grant of a task's life: a task that parks and wakes more than 8 times is never refused. |
| 10 | `renewals_and_effect_requests_keep_the_count` | Every other write of a task row, a renewal, an effect request and a read mark among them, leaves the count as it stands. |
| 11 | `a_live_lease_answers_lease_held_ahead_of_the_bound` | `LeaseHeld` answers ahead of `RestartBound`: a claim against another worker's live lease writes no note, whatever the count. |
| 12 | `a_step_racing_the_refusal_wins` | The note's commit checks the task's version, so a step that commits between a refused claim's read and its commit wins: the next attempt reads a count of zero, and no note stands. |
| 13 | `status_lists_a_task_at_the_bound_until_its_cancel` | `status` lists each claimable task at the bound as a standing alert of the kind `restarts` that names the task, by a walk of the claimable index, until the task is cancelled or a step sets its count back. |
| 14 | `seeking_passes_claim_behind_a_full_page_at_the_restart_bound` | A task at the bound stays in the claimable index, and a seeking worker reads behind a page whose every claim is refused: with a page of 64 it claims an eligible task behind 64 tasks at the bound with no cancel, at one idle pass a page ahead of each grant. |

Beside its sentence, case 3 plants a pause ahead of a refusal's note at the bound, which answers `Paused` with no
note. Case 7 grants a task whose compartment differs from its scope's, so the note and the text stand in the
task's own compartment, and pins the figure 8. Case 8 reads `status` list the task at the bound and list it no
more behind a step under the last grant's token. Case 10 reads the count behind a registration and a settlement as
well. Case 11 reads, over forged rows, `NotLeased` ahead of the bound, the bound ahead of the token's
`OutOfRange`, the token's `OutOfRange` under the bound, and counts above 8. Case 12 also holds the claim under a
failing blob store and under a failed lookup of the note, each `Unavailable` with no note. Case 13 reads `status`
twice ahead of the first refused claim, each reading `recorded=no` with nothing written and behind the source's
alert; reads two tasks at the bound in the index's order, which is not their ids' order; reads that a task at the
bound under a live last lease is listed only once that lease expires; and reads 65 tasks at the bound across two
pages of the walk, at counts 8, 9 and `u32::MAX`, with a task at 7 among them unlisted. A cancelled task at the
bound answers `IllegalTransition` in case 13, and a done task answers `IllegalTransition` under no pause in case 1.

The review of the pull request added these readings to the cases above. Cases 1 and 7 pin the printed texts of
`Paused` and `RestartBound`. Case 3 plants seven conflicts on the task's version and then a pause ahead of the last
of the kernel's eight attempts, for a grant and for a note, each answering `Contended` with nothing granted and no
note. Case 4 pauses one scope a row. Case 8 brings the task to a second stand behind a step and eight more grants:
the stand takes another id, `status` lists it alone and unrecorded, its first refusal writes a second note and
leaves the first as written, and a later refusal writes nothing. Case 12 reads an onset past the id range, which
answers `OutOfRange` with no lookup, no put and no commit; a note's commit that conflicts on every attempt, which
answers `Contended` with the count kept; a note's commit that applies and loses its reply, which answers
`Unavailable` with the note standing and listed as recorded, and whose next refusal writes nothing; a grant that
loses its reply, whose count, token and version each rose once; and a note's commit that the store refuses before
it applies, which answers `Unavailable` with no note, behind which a live handle's claim writes it. Case 13 reads
each listing from the measured reading; reads `status` under the store's pause, behind the pause's alert, with the
expired task alone listed and nothing written; and, over a store that bends the walk's pages, lists once a task
whose row a commit moves behind the first page, keeps the first clock reading as the cutoff while the clock moves
between two pages, answers `Unavailable` with nothing written for a page longer than its limit, a row due past the
cutoff, a row with no index time and a second page that repeats the first, and lists a task at the bound behind a
full page of tasks below it. Case 14 reads one lookup of each stand's note in the first pass, in the page's order,
and none in the second, and compares every note and every blob put across both passes.

The probe of the pull request planted defects in a scratch copy, one at a time, and added these readings for the
ones that turned no case red. Case 10 reads the count behind a tool call's commit and behind a question's commit,
and reads a renewal under the last grant of a task at the bound, which is granted and keeps the count. Case 11
reads that half a lease answers with no clock read; that a done task with half a lease answers `IllegalTransition`
with no clock read; and, with the store's clock at the first time at which no lease's expiry fits, that a task
below the bound answers `OutOfRange` while a task at the bound answers `RestartBound` and writes its note. Case 13
reads that the cancelled task answers with no clock read. Two unit cases hold the sorts that no verb reaches:
`is_refusal_holds_neither_refusal_of_claim` in the kernel's tasks module, and
`map_sorts_the_two_refusals_of_claim_with_lease_held` in the worker's relay.

The mutation runs of the pull request added one reading, of `Kernel::store_scope_row`, the read through which
the binary's `pause` and `resume` take the store's row. Case 2 reads that it gives `None` where no row stands and,
behind a pause and a resume, the row with the store version that the claim's commit checks. Case 5 reads that it
answers `Unavailable` for a failed read and for each row out of the store's shape that `claim` refuses, and that
it gives a row of the store's own shape with its version.
"What the mutation runs of ticket 215 added" names the mutant that passed every case before.

The fix of the seek's cursor added two cases beside case 14, on its listing:
`seeking_passes_claim_behind_a_full_page_whose_last_task_renews_after_its_refusal` and
`seeking_passes_claim_behind_a_full_page_whose_last_task_renews_inside_its_claim`. Each plants one renewal of the
page's last task inside the first pass and reads the pending task claimed at the second pass. A third case on that
listing, `seeking_passes_claim_behind_a_full_page_whose_last_task_is_cancelled_in_the_pass`, plants one cancel of
that task inside the first pass and reads the same.
`215-the-seek-s-cursor-is-the-page-s-own-last-pair.md` states what the three hold and how each reads on #82's seek.
