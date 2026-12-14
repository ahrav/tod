# The digest record holds each lane's claim prefix and the hash of each file of its set
Area: Formal evidence

`verification/digests.json` is the text the runner renders from the lane table, the pins and the tree
(decision 11, `P-RUN-DIGEST`). It is one JSON array: line 1 is `[`, the last line is `]`, and one line feed ends
the file. Each entry is one line, `["<lane>", "<key>", "<value>"]`, with `, ` between its strings and a comma
behind every entry but the last; each string is written in Rust's debug form of a string, which quotes it and
escapes a quote and a backslash as JSON does. For each lane in table order the record holds the entry with the
key `claim` and the lane's claim prefix (the text of its line before the verdict), then one entry for each file
of its set, sorted by path as bytes, with the lowercase hex of the content hash of the file's bytes, or
`absent` where the file cannot be read. At this head the record holds seventeen entries in nineteen lines. The
claim prefix is rendered from the table and the pins, so a changed pin, bound or pinned count changes the
prefix of exactly the lanes that hold it and stales exactly their entries.

**The hash** is BLAKE3 through the core's `tod_core::records::ContentHash::of`, rendered as 64 lowercase hex
digits by the runner itself; a unit test holds the hex of the empty input to the digest that the core's own
test pins. `tod-core` is the script crate's one dependency, by path, for that one function: the core already
holds the workspace's BLAKE3 (its decision "BLAKE3 is the core's one dependency"), and a second copy of the
hash would be a second reading of the same bytes. `cargo tree -p xtask -e normal` shows 21 crates with the
script crate, all of them the core's own, and `cargo deny check` under the kit's rules passes; the lock file
gains the three lines of that dependency under the script crate's entry and no registry package.

**The file sets.** Each Kani lane's set is the harness file `crates/tod-core/src/proofs.rs` and the subjects of
its harness in the lane table (the subject list's line of that harness); the model's lane's set is
`quint/tod_kernel.qnt` alone. In no set stand the manifests and the scoping table (rule 1 reads them on every run),
the core's root module, the runner and the launcher (a tool, which `reach.py` classes as one), the ledger, the
sheets and the project file (the contract files, whose pins and counts enter through the claim prefixes), and
every kernel and port file: a call site selects no lane (decision 11's narrow reading).

**The comparison.** A full run renders the entries before its first lane and compares them with the file after
its last. Equal bytes print `formal: digests current`. Otherwise each difference prints one line, the record's
lines read without a trailing comma:

- `formal: digest stale: <lane>` for a `claim` entry that is missing or differs, and then no path line for that
  lane; an absent record gives one such line a lane.
- `formal: digest stale: <lane>: <path>` for a digest that differs, an entry the record lacks, and an entry of the
  record whose lane and key the rendering lacks.
- `formal: digest stale: verification/digests.json` for a line of the record that is no entry of the form above
  (the first `[` and the last `]` aside), and where the entries are equal as a set and the bytes differ, as for
  entries in another order or one entry twice.

The lines stand in table order: a lane's own line, then its paths sorted, then the record's entries that the
rendering lacks in the record's order, then the line of the file. A full run compares the rendering made before its first lane,
so a file changed during a full run is judged as it stood then; `--record` alone renders twice. A stale line gives status 1 (the half of
`P-RUN-STATUS` that a stale record gives 1), and the lanes still run. `--row` renders and compares nothing (the
half of `P-RUN-ROW` that a row run compares no digest), since a mutant's copy always holds a stale record.

**`--record`** (`P-RUN-RECORD`) runs every lane and the subject list's check and prints no stale digest line. It
writes the rendering, whole, only where every lane printed `pass` and the entries rendered before the first lane
equal those rendered after the last, a pure function of the verdicts and the two renderings; it then prints
`formal: digests recorded`. Otherwise it writes nothing and prints `formal: digests not recorded: a lane did not
pass`, with the status the lanes give, or `formal: digests not recorded: a lane's file changed during the run`,
with status 1: the record on disk is stale against that tree. A write that fails prints `formal: digests not
recorded: verification/digests.json: <the system's error>` and gives status 2 where nothing gives 1: no verdict
stands for the record, and the file may be cut. `formal: digests recorded` can stand beside status 1
from a stale subject list, since decision 10 names two conditions for the write and no third. No other path of
the program writes the file, and no program reads it but the comparison: `reach.py` reads a record by its path.

**What a current record shows.** That the bytes of each lane's files and its claim prefix are those of the
record's commit; never that a lane ran or passed. The run itself, its lines and its status, stand in the pull
request that records the digests; an updated record alone is no rerun (C8). Two runs at once in one checkout,
and a hand edit of the record that keeps it current, are observed by no check: review holds them.

`--record` with `--row` is refused with the usage line, now `usage: cargo xtask formal [--row <ledger row id> |
--record]`, and status 2. This entry changes the usage line and the status rule of "One runner, `cargo xtask
formal`": the status is 1 where a lane is `FAIL`, a stale line was printed or `--record` found a lane's file
changed; else 2 where a lane is `UNRUN`, the command line or the scratch directory is refused, or the record's
write failed; else 0. It
changes the last sentence of "No JSON or YAML reader enters the script crate": the crate keeps one dependency,
the core.
