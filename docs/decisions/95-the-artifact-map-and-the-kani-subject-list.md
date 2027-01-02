# The artifact map and the Kani subject list
Area: Formal evidence

`verification/artifact-maps.json` is the campaign's default map with the statement ledger moved from `maps` to
`records`, so `reach.py` selects no file for being the source of a quote the ledger cites at a fixed commit, this
decision file among them. It adds three entries: `verification/conformance/*.json` under the kind of model
links, a record entry for the digest record `verification/digests.json`, and a tool entry, `formal runner`, for
`crates/xtask/**` and `.cargo/config.toml`. The map lands whole here, so no later ticket of the enrollment renames
a kind.

`verification/kani/subjects.json` names the harness file and, by harness, the files it proves from the
repository's root: the state machines', the operation id's, the value types', and the files of the state enums,
the ids and the references whose items the harnesses build. The list and the harness file's comments cite by
path only those subjects and name every other file in words, so `reach.py` selects the subjects and no call
site. The formal stage is taken by a change to the harness file or to any listed subject, and by a change to the
model once its lane is enrolled. Before the runner lands, that ticket runs all three bare commands at a head that
holds both changes. Once PR1b's lanes ticket lands the runner, it runs every lane through the runner at such a
head. Once PR1b's records ticket lands the digest record, it also brings that record up to date there; an
updated digest alone is no rerun.
