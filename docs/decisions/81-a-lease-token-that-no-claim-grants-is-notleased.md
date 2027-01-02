# A lease token that no claim grants is `NotLeased`
Area: Kernel verbs

This entry adds to the rule of `NotLeased` in "The reference kernel's verb bodies"
(`docs/decisions/11-the-reference-kernel-s-verb-bodies.md`) and in
`docs/decisions/57-lease-renewal-the-work-queue-the-wake-context-and-a-cancel-t.md`. Both answer `NotLeased` for
a lease whose token equals the stored one on a task with no lease holder, or with one of its two lease fields
set alone. That rule stands, and one cause joins it.

`claim` grants the tokens from 1 to `u64::MAX - 1`. A task row starts at token 0, each grant raises the token,
and a grant that would reach `u64::MAX` is refused `OutOfRange`, which leaves the last value to a cancel. So no
claim returns a lease that carries 0 or `u64::MAX`. The shared lease check, `Kernel::fenced`, now answers
`NotLeased` where the lease's token equals the stored one and is 0 or `u64::MAX`, whatever the row's holder and
expiry. The reason: a row that holds both lease fields beside one of those two tokens passed a lease that
carried the same token, and under it `run_tool` committed a call and submitted a job that no claim had granted.
No verb writes such a row for a task that runs; a damaged or rewritten row can hold one.

What stays. Every token a claim returns passes as before. An unequal token goes to the store's fence as before,
so `LeaseLost` still comes from the store, also for a lease that carries 0 or `u64::MAX` against another stored
token. The order of `renew`'s refusals stands: `NotFound` for an absent task, `TaskCancelled` for a cancelled
task whatever the token, a task cancelled at `u64::MAX` included, then `LeaseLost` or `NotLeased`. The token's
type and the store's fence are unchanged. The check proves no grant: a caller that presents a row's current
granted token passes, as before.

What changes beyond the two malformed rows. `commit_step`, `register_wait` and `request_effect` judge the lease
before the task's state and have no test for a cancelled task ahead of it. On a task cancelled at `u64::MAX`,
a lease that carries `u64::MAX` was answered from the task's state or from a stored row, and is now `NotLeased`.

The case `a_lease_token_no_claim_grants_is_not_leased` of `crates/tod-kernel/tests/acceptance_p5_tools.rs` holds
the rule for `run_tool`, `ask_person`, `job_log`, `renew` and `request_effect` at both tokens, the pass at
`u64::MAX - 1`, `TaskCancelled` for `run_tool` and `renew` on a task cancelled at `u64::MAX`, and `NotLeased`
for `request_effect` there. It rules on a finding of the review of ticket 81's pull request, by the lead's
ruling behind the decision panel's answer.
