# Admission reuses stored operation ids across encoding versions
Area: Records

One logical action keeps one stored operation id across every encoding version of the id, on both paths that
create an operation, a request and a delegated task, and in both directions of a version change, an upgrade and a
rollback. Admission under any encoding version first looks for a stored operation of the same action under every
retained encoding version and reuses its id where it finds one, a confirmed operation included; only an action
with no stored operation takes an id in the admitting version. Two stored ids for one action must be impossible by
the store's own records, since a repeat under a second id would pass the destination's dedupe. The ticket that
builds a second encoding states how: what excludes overlapping admissions of one action under two versions, what a
writer fence is beyond the lease of one task, and which id an admission takes should two stored ids of one action
ever be found. Until that ticket, the workspace holds one encoding version, version 1, and nothing here builds a
second. An earlier form of this entry held a cutover procedure, a guard set of versions with a writer fence and a
drain, and review withdrew it for three gaps: a commit prepared before a version joined its writer's guard set
landed unguarded, the store's fence holds one task's lease and never a writer, and nothing said which id the next
request takes where two stored ids of one action are found.
