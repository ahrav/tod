# A seeking pass reads on past pages of resting tasks
Area: Worker loop

This amends the seek of `82-a-seeking-pass-reads-behind-a-full-page-of-refused-claims.md` and of
`215-the-seek-s-cursor-is-the-page-s-own-last-pair.md`, which keep their bytes; it amends rule CL-16 of #209 by
name, as `337-the-sentences-that-a-stand-ending-by-time-ends-or-narrows.md` quotes it.

**The read-on.** A seeking pass whose page is full and whose every claim answered `RestartBound` reads the next page
behind that page's own last pair inside the same pass, up to `SEEK_PAGES`, four, pages in one pass
(`seek` of `crates/tod-kernel/src/worker/mod.rs`).

- The walk of the index follows the take-in, which ends no seeking pass whatever it answers, and the walk of kept
  tasks, whose grant, failed read or claim answered `Unavailable` ends the pass first.
  Inside a page, a grant ends the pass `Claimed` and drops the cursor, a claim answered `Unavailable` ends it `Idle`
  with the cursor dropped, and every other refusal moves on to the page's next task, so a later task of the page
  can still be granted. A page read that fails ends the pass `Idle` with the cursor dropped, at any page as at the
  first. A page read through with no grant ends the walk where it is short, with the cursor dropped, or where any of
  its claims answered other than `RestartBound`, with the cursor behind its last listed pair: the pass is `Idle`.
- Behind four full pages of resting tasks the pass is `Idle` with its cursor behind the fourth page, and the next
  pass reads on from there. From a dropped cursor, with every claim of each full page ahead answered `RestartBound`
  and no kept task or fault ending the pass, an eligible task behind k full pages of resting tasks is claimed with no
  idle pass where k is at most 3, and behind one idle pass for each four full pages from there: on the service, one
  idle wait of 5,000 ms a claim for each 256 resting tasks, for as long as they rest, since a grant drops the
  cursor. A kept cursor can add one pass for a task listed ahead of it and save one for a task listed behind it.
- A task listed again between two page reads of one pass, by a renewal that commits between them, costs one page
  read of the same pass: at a page of one, the grant comes at that pass's third page read and at no earlier one.

The landed case `seeking_passes_claim_behind_a_full_page_of_refused_claims` (a full page of half leases,
`NotLeased`) holds the last clause unedited, and failed in the ticket's trial under a read-on past every refused
page; `worker_keeps_a_task_it_parked_across_a_busy_store`, which the ticket names beside it, holds a kept task's
claim answered `Contended` or `Unavailable` ahead of the page and also failed there. Case 20 adds a full page whose
first listed task answers `NotLeased` ahead of 63 `RestartBound` answers, and a failed read of the second page.
The probe of this ticket found that no case held a full page with a claim answered `Paused`, `Contended` or
`IllegalTransition`: a seek that read on past each passed every case. Case 20 now reads one such page for each of
the three, and `seeking_passes_claim_behind_a_full_page_whose_last_task_renews_inside_its_claim` holds `LeaseHeld`.

**Why four pages.** On the measurement branch's rows of the service's loop (the branch
`tod/tod-1/outside/explore-measure-sensitivity/bet-15` at `9ab626f3`), a batch of four arrivals behind 64, 128 and
192 tasks at the bound is claimed behind 1, 2 and 3 idle waits for each of its four claims, and behind 256 behind
5, 6, 7 and 8, where the default branch gives k, 2k, 3k and 4k behind k pages; behind 63, in the trial, with no
idle wait. The one wait a page that stays is the take-in's, which
`337-the-limits-of-a-stand-that-ends-by-time.md` states with its range by the phase of the take-in's cursor. Four
pages cover the rows of 63, 64 and 128 tasks with one page to spare and bound an idle pass at 256 refused claims.

**The listing that was built and not taken.** Moving the listing's time of a resting task to its rest's end changes
a sentence of the record store's port, since `status` and the seek read the listing and the seek's claims write
the note (`claim` itself takes a task id), and it failed nine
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
under the read-on (mean 514), where the default branch makes 322 four times in five (mean 284 over its cycle of five
passes, derived from those figures); behind 64, 322 a pass against 322 and 130 in turn. A pass over resting pages
makes these claims at every seeking pass while they rest. Derived from the code and those figures, with no
measurement: behind 255 resting tasks whose notes stand, every idle pass reads four pages, the last one short, and
makes 255 refused claims of three gets each, about 895 point reads a pass, where the default branch makes about 321
a pass over its cycle of four pages; behind 256 the empty page of every second pass halves the head's mean. An
empty claimable page removes the indexed claims alone: the take-in's reads and the pass's other point reads stay.
The mean of refused claims per idle pass stands highest just below a multiple of 256, at about 255.
