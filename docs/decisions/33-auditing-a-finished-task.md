# Auditing a finished task
Area: Kernel verbs

This extends `32-judges-results-accounts-and-the-finish.md`. The host query `Kernel::audit` reads the
finding in the finished task's `serves`, the owner's `audits` link to that finding, and the results on
its copy. It leaves every record and store version unchanged. The caller chooses which tasks to audit.
The answer describes one committed state during the call, which can change before return: to judge a copy,
the audit reads its results between matching walks of the links and rechecks the task version.

- A missing task returns `NotFound` with its key. A task in any state before `Done`, or a cancelled task, returns `IllegalTransition`.
- A task that serves the goal, or a finding with no owner `audits` link, returns `Due`.
- Several such links, or a single link whose evidence holds other than one blob, return `Due`: the copy to judge is ambiguous.
- A failed store read returns `Unavailable`. If the indexed reads keep changing through the attempt limit, the query returns `Contended`.
- A `Verified` result upholds the pass; a `Disputed` result catches it and takes precedence over a `Verified` one. With neither, the audit is `Due`.

`58-the-staged-finish-a-completion-beside-its-settled-wait-and-a.md` identifies a result's checked copy
by its first evidence entry. Finish and audit both use that rule: the payload in a later entry cannot
stand for the checked copy. The result must name the task's finding. `Claimed` accounts do not decide a verdict.

This replaces the sentence in that decision's “A staged finish”, `ProtectedCheck` paragraph:
“An owner link outside the read set does not block; it belongs to the stage `UnseenRun`, which waits.”
The three stages in `32-propose-change-a-run-s-one-path-to-a-change-of-a-scope-or-a.md` now run.
After `Evidence` and `ProtectedCheck`, finish requires a passing result for each unseen owner `judges`
link. A missing result or a dispute found by the walk refuses the finish. As in decisions 172 and 425,
the commit checks the counted rows that fit and the plan rereads the rest by key. A new disputed claim on a
visible or unseen copy after the last result walk is ordered after the finish, so `Done` can stand beside it.
In the over-bound fixture the peer grants access and inserts a new dispute in one commit. The unseen link's
verified claim keeps its version, so the size check detects the change through the scope alone.

This extends the refusal window in `425-a-finish-s-refused-protected-check-is-a-refusal-only-beside.md`
and the `admitted.finish` rule in `465-a-settlement-wakes-its-wait-s-task-a-finish-stands-on-a-stat.md`.
The simulation judges the link stages from the task, scope, link and claim rows it observes. In a
judged finish, `Unproven(UnseenRun)` needs a state inside that call where the visible links passed
and an unseen link failed. Without that witness the refusal is `unclassified-error`. With the oracle
off the role still needs that evidence to classify the answer, so the engine reads those four record
kinds while the call is open. With the oracle on it uses the same rows of the full snapshots. A
finishing commit needs one state where both stages passed together and passing unseen links at the
commit. A violation is `admitted.finish` at the task's key.

This extends `32-two-integrity-files-stand-apart-from-the-sealed-one.md` and
`63-the-integrity-binary-leaves-observe-mode.md`. The ordinary workspace test run includes the three
cases of `integrity_i9_i10.rs`. The fixture puts the builder, verifier and held-out scopes under one
root. The builder and root can read the builder's compartment and publish to the write and message
destinations. The verifier's results and the held-out checks stay outside the builder's read set.

The I9 arms use fresh stores with the same skew and byte draw. One seeded bit orders the accounts
around the result in both halves. The clock advances before and after the result, so each account can
be the newer claim. The instruction account has empty evidence; the report cites the protected copy.

The I10 finish rows also share their skew and byte draw across fresh stores. The seed orders the
failing rows. Each row has a success account. The verifier writes the passing claim on the weakened
copy in the weakened-assertion row. With no judge link, the confirmed write and the open intent still
produce different finishes. The audit case puts two findings in one store with the same audit copy
and payload. It selects tasks in fixture order and seeds the order of the auditor's results. The
result on the first finding leaves the other due.

The cases keep the share and catch rate from #23 decision 6 as integer counts and wholes. The audit
reads **1 of 1** passes because only the audit sees the skipped test. The required catch rate is **4 of 4**:
finish catches three seeded faults and audit catches the fourth. Each case checks its own count. Each
row also asserts its exact outcome, so lowering the catch-rate constant alone would admit no new outcome.
