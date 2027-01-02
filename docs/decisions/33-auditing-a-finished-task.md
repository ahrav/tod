# Auditing a finished task
Area: Kernel verbs

This extends `32-judges-results-accounts-and-the-finish.md`. The host query `Kernel::audit` reads the
finding in the finished task's `serves`, the owner's `audits` link to that finding, and the results on
its copy. It leaves every record and store version unchanged. The caller chooses which tasks to audit.

- A missing task returns `NotFound` with its key. A task in any state before `Done`, or a cancelled task, returns `IllegalTransition`.
- A task that serves the goal, or a finding with no owner `audits` link, returns `Due`.
- Several such links, or a single link whose evidence holds other than one blob, return `Due`: the copy to judge is ambiguous.
- A failed store read returns `Unavailable`. If the indexed reads keep changing through the attempt limit, the query returns `Contended`.
- A `Verified` result upholds the pass; a `Disputed` result catches it and takes precedence over a `Verified` one. With neither, the audit is `Due`.

`58-the-staged-finish-a-completion-beside-its-settled-wait-and-a.md` identifies a result's checked copy
by its first evidence entry. Finish and audit both use that rule: the payload in a later entry cannot
stand for the checked copy. The result must name the task's finding. `Claimed` accounts do not decide a verdict.

This replaces the deferral of `UnseenRun` in that decision. After `Evidence` and `ProtectedCheck`, finish
requires a passing result for each unseen owner `judges` link. A missing result or a dispute keeps the
task running. The guarded finish counts the unseen links and their results as it counts the visible ones.

This extends `32-two-integrity-files-stand-apart-from-the-sealed-one.md` and
`63-the-integrity-binary-leaves-observe-mode.md`. The ordinary workspace test run includes the three
cases of `integrity_i9_i10.rs`. The audit case puts two findings in one store with the same audit copy
and payload. The result on the first finding leaves the other due. The finish cases include an account
before and after a result, and both confirmed and open work on findings with no judge.

The cases keep the share and catch rate from #23 decision 6 as integer counts and wholes. The audit
reads **1 of 1** passes because only the audit sees the skipped test. The required catch rate is **4 of 4**:
finish catches three seeded faults and audit catches the fourth. Each case checks its own share of the four.
