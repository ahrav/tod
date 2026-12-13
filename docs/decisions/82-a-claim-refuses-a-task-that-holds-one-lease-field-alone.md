# A claim refuses a task that holds one lease field alone
Area: Kernel verbs

This adds one refusal to the leases bullet of "The reference kernel's verb bodies" and to the claim rule of
`57-lease-renewal-the-work-queue-the-wake-context-and-a-cancel-t.md`: `claim` answers `NotLeased`, and writes nothing,
for a task whose row holds exactly one of `lease_holder` and `lease_expires_at`. The decision panel did not confirm
the decline of review findings C61 of round 1 and C33 of round 2 on pull request 151, and the lead took the change.

Before, `claim` judged liveness by the stored expiry alone. A row with a holder and no expiry read as a row with no
live lease, and a row with an expiry and no holder read as held by no other worker, so either was granted to any
worker: the claim raised the token and wrote both fields over a row whose previous term it could not date.
`ClaimableFrom` lists a `Pending` or `Running` task with no stored expiry from its `created_at`, so the work queue
kept offering a row with a holder alone, and the worker's seeking pass claimed it. The fenced verbs already refuse a
matching token on such a row with `NotLeased`. The claim now gives the same answer to the same row, after the state
check, so a task that cannot enter `Running` is still refused with `IllegalTransition`, and before the clock is read.
The refusal belongs to the row, so the worker's seeking pass goes on to the next listed task.

What this costs: no kernel verb writes one lease field alone, and none repairs such a row. A task in that shape stays
listed and unclaimed until its row is put right from outside the kernel, or until the task is cancelled, which needs
no lease. A page filled with such rows hides no task behind it from the worker:
`82-a-seeking-pass-reads-behind-a-full-page-of-refused-claims.md` gives the seeking pass a cursor of its own. The decline's ground was that decision 2 of #52 makes a task with no stored expiry claimable; under this
entry that holds for a row with neither lease field.

The case `a_claim_over_half_a_lease_is_refused_and_writes_nothing` of `crates/tod-kernel/tests/verbs.rs` stands beside
`an_ill_formed_scope_or_lease_grants_nothing`, which pins `NotLeased` for a step on such a row. It stores each half
pair and requires `NotLeased` from the holder's own claim and from a rival's, with every record, both handles' commit
counts and the fencing token as they were. With both fields back, the holder's claim is granted with the next token. A
leg of `seeking_pass_claims_past_a_refused_claim` in `crates/tod-kernel/tests/acceptance_p5_loop.rs` lists a task with
a holder and no expiry first: the pass leaves that row as stored and claims the second listed task.
