# The seek's cursor is the page's own last pair
Area: Worker loop

This replaces two clauses of `82-a-seeking-pass-reads-behind-a-full-page-of-refused-claims.md`; that file keeps its
bytes. `215-the-sentences-that-the-pause-and-the-bound-in-claim-end.md` ends one more of its sentences, "among the
kernel's verbs none writes a row that `claim` refuses for good", and its other sentences stand.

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
the cursor's read set the cursor to the renewed row's `ClaimableFrom` time, one millisecond past the renewed expiry
and ahead of the store's clock. The next pass read an empty page and dropped the cursor, and the pass after it
started at the first page. On the cases' listing of one full page that pass claimed the eligible task, one pass
late. Where the renewed task ended the j-th full page of a walk, the walk read the j-1 earlier pages again first
and claimed the eligible task j passes late. Rule CL-16 of ticket #215 says that a seeking worker "claims an
eligible task behind that page at its next pass". The late passes lost no work and wrote no row wrong. Both
reviewers of the second review of pull request 236 held the finding at high, and the decision panel ruled, three of
three, that the fix belongs to that pull request (`ask:pr236-seek-cursor-behind-a-late-renewal`).

**What the cursor is.** A position in the index as one page listed it. The next pass reads the rows that stand
behind that position at its own reading of the store's clock, whether or not a row still stands at the position:
the port's `records_due` takes `after` as "an exclusive bound that may name a pair that was never stored", and its
conformance suite holds that sentence for each adapter. A row of the page that a commit moves to a later time inside
the pass is read again once it is due and the walk reaches it, as the port says of rows that move between two pages
of a walk. For one schedule this narrows rule CL-16 of issue #215, whose first sentence reads "A seeking worker
whose page holds only tasks at the bound claims an eligible task behind that page at its next pass, with no
cancel." Where a late renewal lists a task at the bound again and the relisted row pushes the eligible task off the
page, that page is a further full page of refused claims. Each such page costs one idle pass ahead of the grant, as
the rule's second sentence prices a full page of refused claims, and the eligible task is claimed at the pass
behind the last such page. The limit needs two things. One is a renewal of a task that a page listed, whose commit
lands behind that page's read and more than a lease term behind the renewal's own clock read: `renew` stores that
read plus the lease term and checks no time at its commit, so the lease it writes has already expired, and the row
is due again at a later pair, ahead of each task whose pair sorts behind it. The other is a relisted row that
pushes the eligible task off the page: it sorts ahead of that task and takes the page's last slot, and at a page
limit above one the pass claims the eligible task behind the relisted row wherever the page still holds it. The
bound is one slot of one page for each such renewal: a second renewal of the task reads the store's clock behind
the first page's read, so its pair sorts behind each task that was due at that read.
`seeking_passes_at_a_page_of_one_claim_behind_each_listing_of_a_task_at_the_bound` of
`crates/tod-kernel/tests/acceptance_p5_loop.rs` holds the rule and the limit at a page of one task. With no
renewal it reads one refused claim and the grant at the second pass. Behind one such renewal, which the holder
makes through `renew`, it reads the refused task listed again, a second refused claim, and the grant at the third
pass and at no earlier one; no refused claim writes a task row. An idle pass loses no work.

**The cases.** Three cases of `crates/tod-kernel/tests/acceptance_p5_loop.rs` stand beside case 14 of
`215-the-fourteen-cases-of-the-pause-and-the-restart-bound.md` and take its listing: 64 expired tasks at the bound
ahead of one pending task, at a page of 64. Each plants one commit on the 64th task, through a second handle, inside
the first pass. `seeking_passes_claim_behind_a_full_page_whose_last_task_renews_after_its_refusal` plants a renewal
by the task's holder, under its last token, behind the applied commit of the 64th refusal's note, which is the last
call the pass makes of the store. `seeking_passes_claim_behind_a_full_page_whose_last_task_renews_inside_its_claim`
plants that renewal between the 64th claim's read of the task and its commit of the note, so that claim writes no
note. `seeking_passes_claim_behind_a_full_page_whose_last_task_is_cancelled_in_the_pass` plants a cancel behind the
applied commit of the note, so the 64th row holds no `ClaimableFrom` time when the pass sets its cursor: it is the
case of the second clause above. Each reads the first pass `Idle` with the planted commit granted and the 64th row
as that commit leaves it, its expiry past the store's clock or its state `Cancelled`; the second pass `Claimed` for
the pending task at a count of 1; and no read of a task row in the second pass but the pending task's. In each, the
store's clock stands one millisecond past the pending task's `ClaimableFrom` time from the first pass on, so a
cursor whose time is capped at the store's clock sorts behind the pending task. Each counts the first pass's reads
of the 64th task's row through the worker's store handle: one, the claim's own, and two where the renewal conflicts
the note's commit and the claim reads again. On #82's seek the two renewal cases read `Idle`, `Idle`, `Claimed` as
the fix's commit held them, and each of the three cases now fails at its count of the first pass's reads. The cases
draw the expiry from `TOD_SEED` and run over the in-memory store, and no case runs the worker's seek over another
adapter.
