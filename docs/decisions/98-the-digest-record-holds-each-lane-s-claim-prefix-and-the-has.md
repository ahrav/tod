# The digest record holds each lane's claim prefix and the hash of each file of its set
Area: Formal evidence

`verification/digests.json` is the text the runner renders from the lane table, the pins and the tree
(decision 11, `P-RUN-DIGEST`). It is one JSON array: line 1 is `[`, the last line is `]`, and one line feed ends
the file. Each entry is one line, `["<lane>", "<key>", "<value>"]`, with `, ` between its strings and a comma
behind every entry but the last. Every string the record holds is printable ASCII with no quote and no
backslash: the table's texts and paths (a unit test holds each to that alphabet), the digests, and the pins,
since a pin whose version holds any other character is no pin, which leaves its lanes `UNRUN no pin for <tool>`
(this widens the rule of `97-read-verdicts-only-from-complete-text-results.md` that a version with a NUL gives no
pin). For such a string Rust's debug form, which the runner writes, is its JSON form. For each lane in table
order the record holds the entry with the key `claim` and the lane's claim prefix (the text of its line before
the verdict), then one entry for each file of its set, sorted by path as bytes, with the lowercase hex of the
content hash of the file's bytes. A file the tree lacks has the value `absent`, as the issue names: no entry
stands at its name, and a link on a directory of its path whose target is missing counts as none. Every other
read that fails has the value `unreadable`: a name that holds no regular file (a directory or a named pipe among
them), a link at the name whose target is missing, or a read that fails. The runner reads a name's type before
it opens the name, so the runner's own reads never open a named pipe; that check holds for a path that stays in
place while it runs. A lane's checker opens its files itself, and a checker that waits on such a file holds its
caller, since the runner sets no time limit (decision 10). The digest reader follows links. It applies the
model lane's 1 MiB limit when hashing the model; a larger model reads as `unreadable`. Other lane files are
hashed in full. `unreadable` equals no digest and no `absent`, and an `unreadable` file is stale against every record,
one that holds `unreadable` for it included, so a full run names its lanes stale; `--record` refuses to record
it, below: a record holds only bytes the runner read. At this head the record holds seventeen entries in
nineteen lines. The claim prefix is rendered from the table and the pins, so a changed pin, bound or pinned count
changes the prefix of exactly the lanes that hold it and stales exactly their entries.

**The hash** is BLAKE3 through the core's `tod_core::records::ContentHash::of`, rendered as 64 lowercase hex
digits by the runner itself; a unit test holds the hex of the empty input to the digest that the core's own
test pins, and the hex of `abc` and of the one byte 0 to BLAKE3's published digests of them, each with a byte
below 16. `tod-core` is the script crate's one dependency, by path, for that one function: the core already
holds the workspace's BLAKE3 (`3-blake3-is-the-core-s-one-dependency.md`, which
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
its last. Equal bytes, beside a rendering with no `unreadable` file, print `formal: digests current`; the bytes
alone decide, and the record's lines are then read as text with each invalid byte replaced, which no `plain`
string holds. A record that stands in the tree and cannot be read prints the file's line alone. Otherwise each
difference prints one line, the record's lines read without a trailing comma:

- `formal: digest stale: <lane>` for a `claim` entry that is missing, differs or stands twice with two values,
  and then no path line for that lane; an absent record gives one such line a lane.
- `formal: digest stale: <lane>: <path>` for a digest that differs or stands twice with two values, a file that
  reads `unreadable`, an entry the record lacks, and an entry of the record whose lane and key the rendering
  lacks.
- `formal: digest stale: verification/digests.json` for a line of the record that is no entry of the form above
  (the first `[` and the last `]` aside), and where the sets of entries match but the bytes differ, as for entries
  in another order or a missing final line feed. This diagnostic can accompany an unreadable path's own line.
  A line is an entry only where each of its three strings is `plain`, so a
  line with an invalid byte, a control character or a character outside ASCII is no entry, and no such text is
  printed.

The lines stand in table order: a lane's own line, then its paths sorted, then the record's entries that the
rendering lacks in the record's order, then the line of the file. A full run compares the rendering made before
its first lane, so a file changed during a full run is judged as it stood then; `--record` alone renders twice.
A stale line gives status 1 (the half of `P-RUN-STATUS` that a stale record gives 1), and the lanes still run.
`--row` renders and compares nothing (the half of `P-RUN-ROW` that a row run compares no digest), since a
mutant's copy always holds a stale record. The comparison reads the checkout's files as they stand, so its
result speaks for the record's commit at a checkout of that commit that no edit changed.

**`--record`** (`P-RUN-RECORD`) runs every lane and the subject list's check and prints no stale digest line. It
renders the entries before the first lane and again after the last, the second time from the project file's
pins as they read then; the project file is read through the same reader as the lanes' files, so a name there
that holds no regular file gives no pins. After the last lane and before the second rendering, the runner attempts
scratch cleanup. If removal fails, it reports the error and continues. The run writes the rendering, whole, only
where the two renderings are equal, the lanes are the table's own, in its order and known by their claim prefixes,
with one `pass` each, and no file of the sets
reads `unreadable`: a pure function of the lanes, the verdicts and the two renderings. It then prints `formal:
digests recorded`. Decision 10 names two conditions for the write, every lane's pass and equal renderings; this
entry adds the third, that every file was read or is absent, since a record holds only bytes the runner read.
Otherwise it writes nothing and prints the first cause that holds, in this order:

- `formal: digests not recorded: a lane's file changed during the run`, with status 1: the two renderings
  differ, so the record, which the run leaves as it was, is stale against at least one of the trees the run saw.
  A changed pin changes a claim entry and takes the same line. The cause stands ahead of a lane that did not
  pass, so a changed file gives status 1 beside an `UNRUN` lane too. The two renderings are compared at the two
  ends of the run, so a file changed and restored between them is unseen.
- `formal: digests not recorded: a lane did not pass`, with the status the lanes give for a run of the table's
  lanes (1 for a `FAIL`, else 2), and status 2 where nothing gives 1 for lanes other than the table's.
- `formal: digests not recorded: a lane's file cannot be read`, with status 2 where nothing gives 1: no reading
  of the file stands for the record.

The write makes a new file beside the record, `verification/.digests.json.<process id>-<nanoseconds since the
epoch>`, by `create_new`, which fails where the name exists and names it in the error; it writes the file whole,
syncs it, and renames it over the record's name. The rename replaces the name, a link there included, and opens
nothing that stood there, so a link at the record leaves its target's bytes as they were. The write is refused
where a link stands on the path of the record's directory below the canonical root; the runner's reads follow
such a link. A write, a sync or a rename that fails leaves the record as it was, attempts the new file's
removal, prints `formal: digests not recorded: verification/digests.json: <the system's error>` and gives status
2 where nothing gives 1: no verdict stands for the record. These steps hold for a directory that stays in place
and that no other writer changes while the write runs, as decision 97 asks of the checkout: a writer that
replaces the new file between its sync and the rename publishes its own bytes. A reader of the record's name sees
the old bytes or the new; the steps make no promise across a power loss, and a process that a signal ends
between them, or a removal that fails, leaves the new file, which `git status` shows and which no later run
takes. `formal: digests recorded` can stand beside status 1 from a stale subject list: the subject list is no
condition of the write. No other path of the program writes the file, and no program reads it but the
comparison: `reach.py` reads a record by its path.

**What a current record shows.** That the bytes of each lane's files and its claim prefix are those of the
record's commit; never that a lane ran or passed. The run itself, its lines and its status, stand in the pull
request that records the digests; an updated record alone is no rerun (C8). A record taken by `--record` rests on
its lanes' verdicts: a Kani lane's pass comes from the prover's build in the target directory of
`97-run-the-prover-in-the-checkout-that-built-the-runner.md`, whose freshness cargo judges by file times, so a
subject whose bytes change while its file time stays older than that build's is judged by the earlier build.
The record holds the bytes the runner hashed. A ticket that records after such a change (a copy that keeps file
times, as `cp -p`, `rsync -a` or an archive does) runs `--record` with a fresh, empty `CARGO_TARGET_DIR`. Two runs at
once in one checkout, and a hand edit of the record that keeps it current, are observed by no check: review holds
them.

**Earlier entries this one changes.** `--record` with `--row` is refused with the usage line, now `usage: cargo
xtask formal [--row <ledger row id> | --record]`, and status 2; `--record` alone is a mode of its own, so the
sentence of `97-one-runner-cargo-xtask-formal.md` that lists `--record` among the refused forms gives way to that
one. The same entry's status rule becomes: 1 where a lane is `FAIL`, a stale line was printed or `--record`
found a lane's file changed; else 2 where a lane is `UNRUN`, the command line or the scratch directory is
refused, or the record could not be taken (a lane that did not pass, a file that cannot be read, or a write that
failed); else 0. The sentences of `97-the-runner-reads-its-pins-from-the-project-file-and-probes-e.md` and of
`98-the-model-s-lane-runs-decision-7-s-check-in-a-scratch-direct.md` that a host without a tool gets status 2
hold for a run where no line reads stale: a full or `--record` run with a stale line or a changed file ends with
status 1. The sentence of `97-one-runner-cargo-xtask-formal.md` that standard output holds the lane lines alone
becomes: a full run and a `--record` run
print the lane lines, then the subject list's stale lines, then the comparison's lines or the write's line, all
on standard output; a `--row` run that runs its lane prints its one lane line alone, which the launcher reads;
and a lane's captured tool output stays on standard error. The last sentence of
`97-no-json-or-yaml-reader-enters-the-script-crate.md` becomes: the crate keeps one dependency, the core; and
the sentence of `97-the-script-crate-xtask-seven-crates.md` that the crate has no dependency gives way to the
same, as that entry foresaw.
