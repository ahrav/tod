# The seek's cursor is the page's own last pair
Area: Worker loop

This replaces two clauses of `82-a-seeking-pass-reads-behind-a-full-page-of-refused-claims.md`; that file keeps its
bytes and its other sentences stand.

- "read from the task's row as it then stands", of the cursor behind a full page of refused claims: the cursor is
  the pair as the page listed it, the `ClaimableFrom` time and the key of the page's last row. `claimable_page` of
  `crates/tod-kernel/src/worker/mod.rs` returns each task of the page with the time at which the page listed it, and
  `seek` sets the cursor from the last of them. The seek reads no task row for its cursor, and `listed_at`, which
  made that read, is gone.
- "and a last row that no longer holds a `ClaimableFrom` time", the last of the outcomes that end the walk: a full
  page whose every claim is refused sets the cursor whatever a commit has since written to the last task's row. The
  walk ends on the entry's other outcomes: a page shorter than the limit, an empty one among them, a grant, a failed
  read and a claim answered `Unavailable`.

**Why.** The reread took the cursor from a row that a commit inside the pass can move. The restart bound of
`215-claim-refuses-a-task-at-the-restart-bound.md` makes a full page of refused claims reachable through the
kernel's own verbs: `claim` refuses a task at the bound, the task stays listed, and the holder of its last grant can
still renew it under its last token. A renewal of the page's last task that committed between the page's read and
the cursor's read set the cursor to the renewed expiry, which lies ahead of the store's clock. The next pass read an
empty page and dropped the cursor, and the pass after it started at the first page and claimed the eligible task:
one pass late, where rule CL-16 of ticket #215 says that a seeking worker "claims an eligible task behind that page
at its next pass". The late pass lost no work and wrote no row wrong. Both reviewers of the second review of pull
request 236 held the finding at high, and the decision panel ruled, three of three, that the fix belongs to that
pull request (`ask:pr236-seek-cursor-behind-a-late-renewal`).

**What the cursor is.** A position in the index as one page listed it. The next pass reads the rows that stand
behind that position at its own reading of the store's clock, whether or not a row still stands at the position:
the port's `records_due` takes `after` as "an exclusive bound that may name a pair that was never stored", and its
conformance suite holds that sentence for each adapter. A row of the page that a commit moves to a later time inside
the pass is read again once it is due and the walk reaches it, as the port says of rows that move between two pages
of a walk.

**The cases.** `seeking_passes_claim_behind_a_full_page_whose_last_task_renews_after_its_refusal` and
`seeking_passes_claim_behind_a_full_page_whose_last_task_renews_inside_its_claim` of
`crates/tod-kernel/tests/acceptance_p5_loop.rs` stand beside case 14 of
`215-the-fourteen-cases-of-the-pause-and-the-restart-bound.md` and take its listing: 64 expired tasks at the bound
ahead of one pending task, at a page of 64. Each plants one renewal of the 64th task by its holder, under its last
token, inside the first pass. The first plants it behind the applied commit of the 64th refusal's note, which is the
last call the pass makes of the store. The second plants it between the 64th claim's read of the task and its
commit of the note, so that claim writes no note. Each reads the first pass `Idle` with the renewal granted and the
task's expiry moved past the store's clock, the second pass `Claimed` for the pending task at a count of 1, and no
read of a task row in the second pass but the pending task's. On #82's seek each case read `Idle`, `Idle`,
`Claimed`. The cases draw the expiry from `TOD_SEED` and run over the in-memory store, and no case runs the worker's
seek over another adapter.
