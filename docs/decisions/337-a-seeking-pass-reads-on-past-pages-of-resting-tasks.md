# A seeking pass reads on past pages of resting tasks
Area: Worker loop

This amends the seek of `82-a-seeking-pass-reads-behind-a-full-page-of-refused-claims.md` and of
`215-the-seek-s-cursor-is-the-page-s-own-last-pair.md`, which keep their bytes; it amends rule CL-16 of #209 by
name, as `337-the-sentences-that-a-stand-ending-by-time-ends-or-narrows.md` quotes it.

**The read-on.** A seeking pass whose page is full and whose every claim answered `RestartBound` reads the next page
behind that page's own last pair inside the same pass, up to `SEEK_PAGES`, four, pages in one pass
(`seek` of `crates/tod-kernel/src/worker/mod.rs`).

- A page that is short, or that holds a claim refused for another cause (`Paused`, `LeaseHeld`, `NotLeased`,
  `Contended`, `IllegalTransition`), ends the walk as before: the pass is `Idle`, with the cursor behind the page
  where it was full. A grant ends the pass `Claimed` and drops the cursor. A page read that fails and a claim
  answered `Unavailable` end the pass `Idle` with the cursor dropped, at any page as at the first.
- Behind four full pages of resting tasks the pass is `Idle` with its cursor behind the fourth page, and the next
  pass reads on from there. An eligible task behind k full pages of resting tasks is claimed with no idle pass where
  k is at most 3, and behind one idle pass for each four full pages from there: on the service, one idle wait of
  5,000 ms a claim for each 256 resting tasks, for as long as they rest, since a grant drops the cursor.
- A task listed again between two page reads of one pass, by a renewal that commits between them, costs one page
  read of the same pass: at a page of one, the grant comes at that pass's third page read and at no earlier one.

The two landed cases of a page refused for another cause hold the first bullet unedited:
`seeking_passes_claim_behind_a_full_page_of_refused_claims` (half leases, `NotLeased`) and
`worker_keeps_a_task_it_parked_across_a_busy_store` (`Contended`). With a read-on past every refused page both
failed in the ticket's trial.

**Why four pages.** On the measurement branch's rows of the service's loop (the branch
`tod/tod-1/outside/explore-measure-sensitivity/bet-15` at `9ab626f3`), a batch of four arrivals behind 64, 128 and
192 tasks at the bound is claimed behind 1, 2 and 3 idle waits for each of its four claims, and behind 256 behind
5, 6, 7 and 8, where the default branch gives k, 2k, 3k and 4k behind k pages; behind 63, in the trial, with no
idle wait. The one wait a page that stays is the take-in's, which
`337-the-limits-of-a-stand-that-ends-by-time.md` states. Four pages cover the rows of 63, 64 and 128 tasks with one
page to spare and bound an idle pass at 256 refused claims.

**The listing that was built and not taken.** Moving the listing's time of a resting task to its rest's end changes
a sentence of the record store's port, since `status` and the note's writer read the listing, and it failed nine
landed cases: #215's cases 7, 8, 12, 13 and 14, and the four cases of the seek beside case 14. Reading on inside
the pass changes no port and no record.

**CL-16's figure.** CL-16's "k full pages cost k idle passes ahead of each grant" is one end of a range by phase, as
the measurement branch's rows read the default branch: a batch that meets a new worker waits k idle waits a claim
behind k full pages; one arrival or one completion on a running service waits between k and 3k - 1 where the tasks
at the bound fill whole pages (4 to 11 behind four pages over 20 landings, 2 to 5 behind two), and between 0 and k
where they do not (0 to 2 behind 130 tasks).

**The cost.** A seeking pass that meets k full pages of resting tasks ahead of an eligible task, k at most 3, makes
k page reads and 64 k refused claims more than a pass that starts at that task, and ends `Claimed`; a pass that
meets four reads four pages, makes 256 refused claims and ends `Idle`. On the measurement branch's row of the
service's loop, an idle pass over 256 tasks at the bound makes 898 and 130 point reads of the record store in turn
under the read-on (mean 514), where the default branch makes 322 four times in five; behind 64, 322 a pass against
322 and 130 in turn. A pass over resting pages makes these claims at every seeking pass while they rest.
