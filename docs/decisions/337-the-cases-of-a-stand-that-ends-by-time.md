# The cases of a stand that ends by time
Area: Kernel verbs

Each case holds one sentence of `337-claim-grants-a-task-at-the-restart-bound-behind-a-rest.md`,
`337-one-stand-at-the-restart-bound-keeps-one-note-and-one-alert.md` or
`337-a-seeking-pass-reads-on-past-pages-of-resting-tasks.md`. Each runs on the store's made clock and draws its
times from `TOD_SEED`. The numbers go on from the fourteen of
`215-the-fourteen-cases-of-the-pause-and-the-restart-bound.md`, and 15 is not used. Cases 16 to 19 stand in
`crates/tod-kernel/tests/acceptance_claim_bound.rs` under `acceptance::claim_bound`, on that file's fixture; cases
20 and 21 stand in `crates/tod-kernel/tests/acceptance_p5_loop.rs` under `acceptance::p5`, beside case 14.

| # | Case | The sentence it holds |
|---|---|---|
| 16 | `the_rest_doubles_to_its_ceiling_and_a_step_sets_it_back` | At each count from 8 to 16 a claim on the last millisecond of the rest answers `RestartBound` and one millisecond later is granted, with no read of a note, and the grant stores the count one higher. The rests are 10, 10, 20, 40, 80, 160 and then 320 lease terms at the counts 8 to 14 and stay at 320; a committed step stores 0, and the next stand rests ten lease terms. |
| 17 | `a_stand_keeps_one_note_and_one_alert_across_its_rests` | One stand holds one note and one alert, at the token of the grant that brought the count to the bound: a grant writes none, a refusal at a later token finds it, and a refusal that follows a failed blob put writes it at the same id. |
| 18 | `a_pause_and_a_cancel_win_behind_the_rest` | Behind a rest's end a claim under the store's pause answers `Paused` and writes nothing, a cancelled task answers `IllegalTransition`, and the claim behind the resume is granted. |
| 19 | `a_count_at_its_greatest_value_rests_at_the_ceiling_and_stays` | A count at the type's greatest value rests 320 lease terms, the refusal's note of a row at token 8 stands at the id of token 0, and its grant stores the same count and the next token. |
| 20 | `seeking_passes_read_on_past_full_pages_at_the_restart_bound` | Behind 63, 64, 128 and 192 tasks at the bound, each of four eligible tasks is claimed with no idle pass, in a pass of 1, 2, 3 and 4 page reads; behind 256 each is claimed behind one idle pass of four page reads. |
| 21 | `a_task_parked_by_eight_failed_wakes_runs_to_its_end_behind_the_rest` | A task whose eight wakes each ended before a step is refused through its rest with its row unchanged, is claimed by the first pass behind the rest and runs to `Done` with a count of 0, with no cancel. |

Beside its sentence, case 16 starts its first rest behind a renewal under the last grant's token, so the rest
counts from the renewed expiry, and claims once at a drawn time inside each rest; its grants read one clock and
make one commit with no blob put. At the expiry of its first grant behind a rest, another worker's claim answers
`LeaseHeld` with no commit attempt and no blob put, and the holder's own `RestartBound`, and neither writes. Behind the step it follows the next stand past
its first grant behind a rest: a refusal one millisecond past that lease's expiry looks up the note at the token of
the grant that brought the count to the bound again and writes nothing, and `status` lists that alert recorded.
Case 17 reads `status` under the live lease of a grant behind a rest, which lists no
restart alert for the task, at that lease's expiry, which lists none, and from one millisecond past it, which lists
the stand's alert again; one millisecond past each of its first two rests, ahead of the grant, it lists the stand's
alert unrecorded and then recorded. Case 18 also reads a task inside its rest under the pause, which answers `Paused`, and a
pause that commits inside the grant's commit behind a rest, which fails it with `Paused` and a conflict on the
store's row. `a_takeover_behind_the_rest_names_its_worker_and_fences_the_last_holder`, beside case 18, takes the
grant behind a rest from a second worker, whose claim on the rest's last millisecond answers `RestartBound` and
writes the stand's note: the row names a holder other than the last one at the next token, a count of 9 and one
lease term from the claim's store time; under that lease the last holder's claim answers `LeaseHeld` and writes
nothing, its renewal and its step under its own token answer `LeaseLost`, the second worker's own claim answers
`RestartBound`, and its step stores 0.
Case 19 also reads a pending row at the bound with no lease, which rests at every reading and takes
the stand's note, beside the same row one below the bound, which is granted.
`a_count_at_its_greatest_value_moves_the_stand_s_token_with_a_high_token`, beside case 19, starts at a count and a
token both at `u32::MAX`: the first refusal writes the note at token 8, the grant behind the ceiling's rest writes
none and moves the stand's token to 9, `status` lists the token-9 alert unrecorded, and the next refusal writes its
note, two notes in all. Case 20 reads each row at the bound as stored and counts the notes, one for each stand, and
one refused submit of the claimed task in each wake; case 14 reads the
notes' keys. Behind 100 tasks at the
bound and no eligible task, a claim answered `Unavailable` on the second page and a short second page each end the
pass `Idle` with the cursor dropped, so each next pass reads two pages from the first. Behind 64 tasks at the bound
and one eligible task, a failed read of the second page ends the pass `Idle` with the cursor dropped, and a full page
whose first listed task answers `NotLeased` ends the walk behind that page with 63 notes in all and the cursor
kept. A full page under the store's pause, one whose first listed task's claim answers `Contended` at each of its
eight commits, and one whose last listed task is cancelled inside the pass and answers `IllegalTransition` each end
the walk the same way: the pass is `Idle` with one page read, the eligible task stays `Pending`, and the next pass
reads one page behind the kept cursor and claims it. Case 21's runner refuses eight
submits, one in each wake, and then answers; each pass inside the rest reads one short page and looks up the stand's note
once, and the rest leaves one note; the delivery that woke the task stays `Pending` through the rest and behind the
recovered run's context, which names the task and that one delivery, and is `Handled` behind the finish. The
kernel's cases state no equality of the rest's function.

The unit case `the_rest_of_a_count_doubles_from_ten_lease_terms_to_its_ceiling` in the test module of
`crates/tod-core/src/verbs.rs` holds the rest's table against the three constants: each count from 0 to 9 gives ten
lease terms, each from 10 to 13 doubles the one before it, and each from 14 to 80 and `u32::MAX` give 320, past the
counts where its multiplication and its power saturate. It is the one copy of
the function's values and the one a mutant of that file meets, since the mutation run judges a mutant by the tests
of its own package. The rig's unit case stands in
`337-the-rig-s-clock-moves-past-the-rest-of-a-task-at-the-bound.md`.

**The six landed cases whose expectation changes.** Every other landed case passes unedited. Four pin the hold that
the read-on ends, a first pass that reads `Idle` behind one full page of `RestartBound` answers and a second that
reads `Claimed`. Each keeps its assertions on the rows, the notes, the texts and the cursor, at the pass in which
the read now falls; the assertions that name a second seeking pass leave with that pass.

- `acceptance::p5::seeking_passes_claim_behind_a_full_page_at_the_restart_bound` (#215's case 14). Old: the first
  pass reads `Idle` with one page read, the 64 lookups and the 64 notes, and the second reads `Claimed` with one page
  read and no lookup. New: one pass reads `Claimed` with two page reads, the 64 lookups in the page's order ahead of
  the pending task's claim, the 64 notes and texts, the pending task `Running` at a count of 1 and each row at the
  bound equal. Leaving: "the next pass reads no stand's note", "the second pass writes no note" and "and puts no
  blob".
- `acceptance::p5::seeking_passes_claim_behind_a_full_page_whose_last_task_renews_after_its_refusal` and
  `..._whose_last_task_is_cancelled_in_the_pass`. Old: the first pass reads `Idle` with one page read and the
  planted commit granted inside it; the second reads `Claimed` with one page read and no read of a task of the first
  page. New: one pass reads `Claimed` with two page reads; the planted renewal or cancel is granted inside it, behind
  the 64th refusal's note; the pass reads the second page behind the first page's last pair as that page listed it,
  and reads no task row behind the 64th claim but the pending task's. Their helper
  `claims_behind_a_full_page_whose_last_task_moves` also serves `..._whose_last_task_renews_inside_its_claim`, which
  keeps both passes and its expectations: its 64th claim answers `LeaseHeld`, so its page is not one of
  `RestartBound` answers alone.
- `acceptance::p5::seeking_passes_at_a_page_of_one_claim_behind_each_listing_of_a_task_at_the_bound`, through its
  helper `claims_at_a_page_of_one_behind_a_task_at_the_bound`. Old, with no renewal: the first pass reads `Idle`
  with one page read, the reads of the task at the bound and of its note, and the note's put; the second pass
  grants. New: one pass reads `Claimed` with two page reads, those reads and the pending task's, and the puts of
  the note and of the pending task. Old, behind a late renewal: the first pass runs inside the renewal's commit, the
  second reads the task listed again and is refused at the stand's note, and the grant comes at the third pass and
  at no earlier one. Under the read-on that plant reads what the leg with no renewal reads, so the leg is planted
  anew where the list changes between two page reads of one pass: the pass starts at the store's clock of the
  case's start, the holder's renewal under its last token is granted behind the applied commit of the first
  refusal's note through the test support's commit hook, and the store's clock then stands past the renewed expiry
  and the pending task's claimable time. New: one pass reads `Claimed` with three page reads: the task at the bound,
  refused with its note's put; the task listed again, refused at the stand's note with no put; the pending task,
  granted. The renewed row stands ungranted and the text is put once. Leaving: the assertions on a second and a
  third seeking pass, with "no pass ahead of the last grants the pending task". Three assertions keep their texts,
  each on a read that the commit hook takes inside the one pass. "the first refused claim leaves the task's row at
  its stored version" compares, in both legs, the row and version read directly behind the applied commit of the
  first refusal's note. "the renewal's commit moves the task's expiry, one version on, and nothing else" compares
  the row read directly behind the renewal. "the renewed task is due again, one millisecond past its expiry and
  ahead of the pending task" compares the listing of `next_work` behind the renewal and the clock's set, beside the
  due read. The case's last assertion compares the whole row and its version once more at the walk's end, with the
  text put once.

Two forge rows that no verb writes, a count past the bound at the token 8, and read the alert at the row's own
token. Each forged row becomes one the kernel can write, its token raised with its count, and each expectation is
an exact equality at the stand's token. The file's fixture gains one helper, `alert_at`, that gives a task's alert
at a stated token.

- `acceptance::claim_bound::a_live_lease_answers_lease_held_ahead_of_the_bound`. Old: the rows "token 8, count 9"
  and "token 8, count `u32::MAX`" answer `RestartBound` and the note stands at the id of token 8, the row's own.
  New: the rows are token 9 at the count 9 and token `u32::MAX` at the count `u32::MAX`, and the note of each stands
  at the id of token 8. Unedited, the head writes the notes at the tokens 7 and 0, and the case fails at its row
  "token 8, count 9".
- `acceptance::claim_bound::status_lists_a_task_at_the_bound_until_its_cancel`. Old: the walk past the first page
  forges each task at token 8 with the counts 8, 9 and `u32::MAX` and expects token 8 in each alert. New: each task
  is forged at the token equal to its count, and each alert is expected at token 8. Unedited, the head lists the
  tokens 8, 7 and 0.
