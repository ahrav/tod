# The subject list is the rendering of the Kani lanes' entries
Area: Formal evidence

`verification/kani/subjects.json` (decision 11, `P-RUN-SUBJECTS`) is held to the lane table on every full run
and every `--record` run. The runner renders the list from the entries of the tool `kani`: the constant first
line `{"harnesses": {"crates/tod-core/src/proofs.rs": {`, one line a harness in table order, `"<harness>":
[<its subjects, each quoted, sorted by path, joined by ", ">]` with a comma behind each but the last, and the
constant last line `}}}`. It compares that text byte for byte with the file. The lane table as this ticket
leaves it renders exactly the base's file, which this ticket does not change, and a unit test holds the
rendering equal to the file read through `include_str!`.

Where the bytes differ, a harness whose line the file lacks, compared without a trailing comma, prints
`formal: subjects stale: <harness name>`; an absent file, or a difference that leaves every harness's line in
place, prints `formal: subjects stale: verification/kani/subjects.json`. The file is read as the digest record's
files are: its type first, so a name that holds no regular file, or whose read fails, reads as absent, and the
bytes alone decide whether it equals the rendering. The stale lines stand behind the lane
lines and ahead of the digest record's lines, and give status 1; the lanes still run. So the list that
`reach.py` reads to find the harness's subjects names exactly the files whose digests the record holds for that
harness's lane, and a subject added to a harness enters the table, the list and the record together.
