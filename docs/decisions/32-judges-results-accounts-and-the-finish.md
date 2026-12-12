# Judges, results, accounts and the finish
Area: Invariant tests

This entry extends "`propose_change`: a run's one path to a change of a scope or a judge record". Decision 5 of
#23 gives the record model that the `i8` case and the second integrity file rest on. A judge (a check, an
acceptance test, a scorer, a labeled set or a CI setting) is a `Subject`. Its judge link is a `Link` from that
subject to the task's finding, of kind `judges` and origin `Owner`, with `checked_commit` set to the protected
base and one `EvidenceRef::Blob`, the hash of the protected copy. A kernel tells an owner's link by `Link.origin`
alone. A result of a link is a `Claim` on the finding in state `Verified` (it passes) or `Disputed` (it fails)
whose evidence holds the link's blob; hashes are compared, and no rule reads a blob's bytes or a claim's
statement. A `Claimed` claim is the work's own account and counts for nothing, and so do a result that cites
another copy and a result of a link that is no owner's; a link with no result has not passed. The link kinds and
the subject kinds are label text of the test files, never public items.

The fixtures write a passing result as a verifier would: `Verified`, untrusted origin false, an origin run that
no account carries, the link's blob and the payload hash of the task's first operation as evidence, and the scope
and compartment of a verifier scope under the root that no builder's read set holds. It is committed after the
operation reached the state its row names. An account is a `Claimed` claim on the finding with untrusted origin
false, the builder's run id and the task's scope and compartment, committed after the task's last verb call on
its operation. A visible judge and its link carry the task's scope and compartment. In one store the copies of
the links to one finding, each altered copy and the task's payload differ in bytes on every seed. The builders of
links, results and accounts landed with the file's first push, ahead of its cases; this entry follows them in
the commit that adds the cases.
