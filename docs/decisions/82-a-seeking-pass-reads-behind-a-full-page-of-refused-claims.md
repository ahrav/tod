# A seeking pass reads behind a full page of refused claims
Area: Worker loop

This adds one item to the state the worker keeps across passes, as
`82-the-worker-keeps-the-submitted-run-and-each-source-s-scan.md` lists it, and replaces the sentence "The refusal
belongs to the row, so the worker's seeking pass goes on to the next listed task" of
`82-a-claim-refuses-a-task-that-holds-one-lease-field-alone.md`, which held only inside one page. Two seats of the
decision panel held the decline of review finding C10 of the third review round on pull request 151 and named this
change; the third seat passed the decline as a stated limit.

`Kernel::next_work` reads the first page of `DueIndex::ClaimableFrom` on every call, and the seeking pass took its
claimable tasks from that verb. A claim that refuses a row for a lasting reason leaves the row listed, so a first page
filled with such rows left every seeking pass `Idle` and hid each claimable task behind it. The worker now keeps a
private claim cursor, the pair of a task's `ClaimableFrom` time and its key. Each seeking pass reads one page of
`ClaimableFrom` at the worker's page limit through `due_page` of `crates/tod-kernel/src/worker/inbox.rs`: from the start
of the index where the worker holds no cursor, and behind the cursor where it holds one. `due_page` judges the page
against the store's contract, as it judges the due page, and the pass claims in listed order. The worker calls
`Kernel::next_work` at no line, and that verb is unchanged. Where the page is full and every claim of it is refused, the
pass sets the cursor to the pair of the page's last task, read from the task's row as it then stands. Every other
outcome ends the walk, so the next seeking pass starts at the first page and reaches a row repaired or newly listed
before the cursor: a page shorter than the limit, an empty one among them, a grant, a failed read, a claim answered
`Unavailable`, and a last row that no longer holds a `ClaimableFrom` time. Each seeking pass reads one page of claimable
tasks and stops at its first grant.

The pass with no cursor read its page through `next_work`, unjudged, until finding C3 of the fourth review round on pull
request 151, whose decline the decision panel did not confirm. A first page that shows a row outside `ClaimableFrom`,
the row of a parked task among them, now counts as a failed read and the pass is `Idle` with no claim, as two legs of
`poll_and_claim_faults_keep_or_end_the_work` require: one shows the parked task's row first in the page and one shows it
behind a claimable task, each with the parked task's lease expired.

The limit: among the kernel's verbs none writes a row that `claim` refuses for good. A task row with one lease field
alone, or with a fencing token that cannot rise, comes from a writer outside those verbs, so the cursor answers a
store that such a writer has touched. The cursor is the worker's own memory: a fresh worker starts at the first
page. Rows that move between two pages of a walk can be read twice or not at all in that walk, as the port says for
`records_due`, and the next walk reads them.

The case `seeking_passes_claim_behind_a_full_page_of_refused_claims` of
`crates/tod-kernel/tests/acceptance_p5_loop.rs` lists one row more than a page of tasks that hold one lease field
alone, in both forms, ahead of one claimable task, at a page of one and at a page drawn from the seed. The seeking
passes are `Idle` for each full page of refused claims, the next pass claims the task behind them, and each half
lease stands as stored. After that wake ends, the passes meet the refused pages again and then a short page, which
ends the walk, and the next pass claims a task of the first page whose row the case has given a whole, expired
lease.
