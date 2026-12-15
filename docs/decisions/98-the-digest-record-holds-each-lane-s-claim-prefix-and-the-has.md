# The digest record holds each lane's claim prefix and the hash of each file of its set
Area: Formal evidence

`verification/digests.json` is the text the runner renders from the lane table, the pins and the tree
(decision 11, `P-RUN-DIGEST`). It is one JSON array: line 1 is `[`, the last line is `]`, and one line feed ends
the file. Each entry is one line, `["<lane>", "<key>", "<value>"]`, with `, ` between its strings and a comma
behind every entry but the last; each string is written in Rust's debug form of a string, which quotes it and
escapes a quote and a backslash as JSON does. That form is JSON for a string with no control character and no
other character the debug form writes as `\u{..}`: the table's texts, the paths and the digests hold none, and a
pin that holds one fails its lane's probe, so no written record holds it. For each lane in table order the record
holds the entry with the key `claim` and the lane's claim prefix (the text of its line before the verdict), then
one entry for each file of its set, sorted by path as bytes, with the lowercase hex of the content hash of the
file's bytes. A file the tree lacks has the value `absent`, as the issue names; a name that holds no regular file
(a directory or a named pipe among them) or whose read fails has the value `unreadable`. The runner reads a
name's type before it opens the name, so a named pipe is never opened; that check holds for a path that stays in
place while it runs. `unreadable` equals no digest and no `absent`, so a full run names the file's lanes stale,
and `--record` refuses to record it, below: a record holds only bytes the runner read. At this head the record
holds seventeen entries in nineteen lines. The claim prefix is rendered from the table and the pins, so a
changed pin, bound or pinned count changes the prefix of exactly the lanes that hold it and stales exactly their
entries.

**The hash** is BLAKE3 through the core's `tod_core::records::ContentHash::of`, rendered as 64 lowercase hex
digits by the runner itself; a unit test holds the hex of the empty input to the digest that the core's own
test pins, and the hex of `abc` to BLAKE3's published digest of it, whose byte `03` holds a leading zero.
`tod-core` is the script crate's one dependency, by path, for that one function: the core already holds the
workspace's BLAKE3 (`3-blake3-is-the-core-s-one-dependency.md`, which
`34-serde-and-postcard-join-blake3-in-the-core.md` replaced and which keeps `blake3` beside `serde` and
`postcard`), and a second copy of the hash would be a second reading of the same bytes. On the aarch64 host,
`cargo tree -p xtask -e normal` shows 17 distinct crates with the script crate and `cargo tree -p xtask -e
normal,build` shows 21, all of them the core's own; `cargo deny check` under the kit's rules passes, and the lock
file gains the three lines of that dependency under the script crate's entry and no registry package.

**The file sets.** Each Kani lane's set is the harness file `crates/tod-core/src/proofs.rs` and the subjects of
its harness in the lane table (the subject list's line of that harness); the model's lane's set is
`quint/tod_kernel.qnt` alone. In no set stand the manifests and the scoping table (rule 1 reads them on every run),
the core's root module, the runner and the launcher (a tool, which `reach.py` classes as one), the ledger, the
sheets and the project file (the contract files, whose pins and counts enter through the claim prefixes), and
every kernel and port file: a call site selects no lane (decision 11's narrow reading).

**The comparison.** A full run renders the entries before its first lane and compares them with the file after
its last. Equal bytes print `formal: digests current`; the bytes alone decide, and the record's lines are then
read as text with each invalid byte replaced. Otherwise each difference prints one line, the record's lines
read without a trailing comma:

- `formal: digest stale: <lane>` for a `claim` entry that is missing, differs or stands twice with two values,
  and then no path line for that lane; an absent record gives one such line a lane.
- `formal: digest stale: <lane>: <path>` for a digest that differs or stands twice with two values, an entry the
  record lacks, and an entry of the record whose lane and key the rendering lacks.
- `formal: digest stale: verification/digests.json` for a line of the record that is no entry of the form above
  (the first `[` and the last `]` aside), and where every entry is current and the bytes differ, as for entries
  in another order, one entry twice or an invalid byte. A line is an entry only where each of its three strings
  is the text of its own debug form, so a string with a quote, a backslash, a control character or another
  character the debug form escapes makes the line no entry, and no such text is printed.

The lines stand in table order: a lane's own line, then its paths sorted, then the record's entries that the
rendering lacks in the record's order, then the line of the file. A full run compares the rendering made before
its first lane, so a file changed during a full run is judged as it stood then; `--record` alone renders twice.
A stale line gives status 1 (the half of `P-RUN-STATUS` that a stale record gives 1), and the lanes still run.
`--row` renders and compares nothing (the half of `P-RUN-ROW` that a row run compares no digest), since a
mutant's copy always holds a stale record. The comparison reads the checkout's files as they stand, so its
result speaks for the record's commit at a checkout of that commit that no edit changed.

**`--record`** (`P-RUN-RECORD`) runs every lane and the subject list's check and prints no stale digest line. It
renders the entries before the first lane and again after the last, the second time from the project file's
pins as they read then. It writes the rendering, whole, only where the two renderings are equal, the verdicts
are one `pass` for each lane of the table, and no file of the sets reads `unreadable`: a pure function of the
verdicts and the two renderings. It then prints `formal: digests recorded`. Otherwise it writes nothing and
prints the first cause that holds, in this order:

- `formal: digests not recorded: a lane's file changed during the run`, with status 1: the record on disk is
  stale against that tree. A changed pin changes a claim entry and takes the same line. The cause stands ahead
  of a lane that did not pass, so a changed file gives status 1 beside an `UNRUN` lane too. The two renderings
  are compared at the two ends of the run, so a file changed and restored between them is unseen.
- `formal: digests not recorded: a lane did not pass`, with the status the lanes give.
- `formal: digests not recorded: a lane's file cannot be read`, with status 2 where nothing gives 1: no reading
  of the file stands for the record.

The write makes a new file beside the record, `verification/.digests.json.<process id>`, by `create_new`, which
fails where the name exists, writes it whole, syncs it, and renames it over the record's name. The rename
replaces the name, a link there included, and opens nothing that stood there, so a link at the record leaves its
target's bytes as they were. The write is refused where a link stands on the path of the record's directory below
the canonical root. A write, a sync or a rename that fails removes the new file, leaves the record as it was,
prints `formal: digests not recorded: verification/digests.json: <the system's error>` and gives status 2 where
nothing gives 1: no verdict stands for the record. A reader of the record's name sees the old bytes or the new;
the steps make no promise across a power loss, and a process that a signal ends between them leaves the new
file, which `git status` shows. `formal: digests recorded` can stand beside status 1 from a stale subject list,
since decision 10 names two conditions for the write and no third. No other path of the program writes the file,
and no program reads it but the comparison: `reach.py` reads a record by its path.

**What a current record shows.** That the bytes of each lane's files and its claim prefix are those of the
record's commit; never that a lane ran or passed. The run itself, its lines and its status, stand in the pull
request that records the digests; an updated record alone is no rerun (C8). A record taken by `--record` rests on
its lanes' verdicts: a Kani lane's pass comes from the prover's build in the target directory of
`97-run-the-prover-in-the-checkout-that-built-the-runner.md`, whose freshness cargo judges by file times, so a
subject whose bytes change while its file time stays older than that build's is judged by the earlier build.
The record holds the bytes the runner hashed. Two runs at once in one checkout, and a hand edit of the record that keeps it
current, are observed by no check: review holds them.

**Earlier entries this one changes.** `--record` with `--row` is refused with the usage line, now `usage: cargo
xtask formal [--row <ledger row id> | --record]`, and status 2; `--record` alone is a mode of its own, so the
sentence of `97-one-runner-cargo-xtask-formal.md` that lists `--record` among the refused forms gives way to that
one. The same entry's status rule becomes: 1 where a lane is `FAIL`, a stale line was printed or `--record`
found a lane's file changed; else 2 where a lane is `UNRUN`, the command line or the scratch directory is
refused, or the record could not be taken (a file that cannot be read, or a write that failed); else 0. Its
sentence that standard output holds the lane lines alone becomes: a full run and a `--record` run print the lane
lines, then the subject list's stale lines, then the comparison's lines or the write's line, all on standard
output; a `--row` run that runs its lane prints its one lane line alone, which the launcher reads; and a lane's
captured tool output stays on standard error. The last sentence of
`97-no-json-or-yaml-reader-enters-the-script-crate.md` becomes: the crate keeps one dependency, the core; and
the sentence of `97-the-script-crate-xtask-seven-crates.md` that the crate has no dependency gives way to the
same, as that entry foresaw.
