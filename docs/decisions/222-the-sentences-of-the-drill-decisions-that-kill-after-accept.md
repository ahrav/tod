# The sentences of the drill decisions that kill-after-accept ends
Area: Drills and loads

These landed passages turn false with the drill `kill-after-accept`, its holder and the hooked form; each is
quoted and ends here, and the landed files keep their bytes.

From `221-the-command-drill-its-words-its-statuses-and-its-line.md`:

- "The binary takes `tod drill NAME --destination test --json`, where `NAME` is `stop-intake` or `cancel-wait`."
  In its place: `NAME` is `stop-intake`, `cancel-wait` or `kill-after-accept`.
- "the usage line of `drill` on standard error, `usage: tod drill stop-intake|cancel-wait --destination test
  --json`". In its place: the usage line of `drill` is
  `usage: tod drill stop-intake|cancel-wait|kill-after-accept --destination test --json`.
- "A missing `--json`, a destination other than `test`, a name outside UTF-8 and the name `kill-after-accept` are
  such lines." In its place: a missing `--json`, a destination other than `test` and a name outside UTF-8 are such
  lines, and `kill-after-accept` is a drill's name. The case `every_other_line_of_drill_reads_status_2_and_the_usage_line_of_drill`
  no longer reads `kill-after-accept` as usage, and reads `Kill-After-Accept` and `kill_after_accept` as usage in
  its place.
- "`invariants` holds the drill's invariant, `I5` for `stop-intake` and `I3` for `cancel-wait`; `faults` holds the
  deployment's fault word of the drill, `delay` and `reorder`". In its place: `invariants` holds `I5`, `I3` or `I2`
  for `stop-intake`, `cancel-wait` or `kill-after-accept`; `faults` holds the deployment's fault words of the drill,
  `delay`, `reorder`, or `crash` and `duplicate`.
- "every line whose first word is neither `load` nor `drill` goes to `cli::parse`" and "`cli::line` routes the line
  to one of three arms". In their place: a line whose first word is the hidden word `drill-holder` takes exactly
  its three arguments, as `222-the-holder-the-hidden-word-its-three-arguments-and-the-marke.md` states, and reads
  the existing usage line in every other form; every line whose first word is none of `load`, `drill` and
  `drill-holder` goes to `cli::parse`. `cli::line` routes the line to one of four arms, and a line of the hidden
  word calls `drill::kill::hold`.
- "The library function `drill::world::run(drill, seed, parent, recovery, out, err)` takes any `u64` seed as an
  argument". In its place: the library function is
  `drill::world::run(drill, seed, parent, recovery, holder, out, err)`, where `holder` is the path of the binary
  the drill starts as its holder; it still takes any `u64` seed as an argument, and `drill::world::play`, `played`
  and `judge` take the same path. The two writers are #221's: `out` takes the drill's line and `err` takes the one
  line `tod drill: DIRECTORY was not removed`, or for `kill-after-accept` the one line
  `tod drill: the last state was not read`, which this entry states below; the first follows a `pass` and the
  second a `fail`, so a run writes one of them at most. A `pass` is written and flushed after `World::remove` removed the
  run directory's names, the marker `drill` of `kill-after-accept` among them; a failure of that removal reads
  `invalid` and writes nothing to `err`. The removal of the outer directory, the one `load::within` made under
  the parent, follows the flushed `pass`; where it fails, `run` writes that one line to `err` and answers `Ok`, so
  the `pass` line and the status 0 stand.

From `221-a-drill-s-directory-and-its-world.md`:

- "The kernel is `Kernel` over `serve::wire::service_ports` of the opened root and the fixed peer's in-memory parts,
  the ports the service builds." In its place: the kernel is `Kernel` over `serve::wire::service_ports` with its
  destination replaced by a hooked form over the handle of the sink that set-up opened, `HookedDestination::over`
  with a closure that does nothing; the world opens the sink once and holds one descriptor of it.
- "the kernel with its clones of the set-up's four handles, then the set-up's handles with the lease on the data
  directory last of them, then the descriptor the world keeps on the sink". In its place: the kernel with its
  clones of the record store's, the blob store's and the spool's handles and of the hook, then the hook with its
  clone of the sink's handle, then the set-up's four handles with the lease on the data directory last of them.
  The declaration order of `World` holds that order for a world dropped whole, with `hook` between `kernel` and
  `opened`, and `World::remove` drops the three in that order. The world keeps no descriptor of its own on the
  sink. Its descriptor on the run directory takes no lock and stands outside that order: `World::remove` closes
  it behind the lease, and a world dropped whole closes it first.
- "and whose sends are empty". In its place: the log's sends are the holder's reported write, where the drill
  started a holder, followed by each operation id of a `deliver` in the hook's record, in call order; for
  `stop-intake` and `cancel-wait`, which send nothing, they stay empty.
- "and the log of the destination `test`, whose held writes are the sink's complete lines in file order". In its
  place: the held writes are the complete lines, in file order, of the bytes that the hooked form's `read`
  returns: one read of at most `HookedDestination::BOUND` bytes from the file's start, through the descriptor
  that set-up opened, under the file's shared lock. The snapshot fails where that read fails, as it does for a
  sink longer than the bound, and where the sink's path, read with no link followed, names another device and
  inode than that descriptor's file. The holder is a second process that reaches the sink by that path, so a
  path that names another file means the holder's write and the parent's reading are of two files. The cases
  `a_sink_whose_path_names_another_file_fails_the_snapshot` and
  `a_sink_longer_than_the_bound_fails_the_snapshot` hold both; the second is the case of #221, which reads the
  hooked form's bound.
- "so a position past the last append keeps its own count and `Position::START` reads 0, while a position
  below the base fails the snapshot". In its place: `Position::START` reads 0, and a stored cursor or an
  acknowledged position below the base or past the spool's last position for the source (`IntakeSpool::last`,
  the base for a spool with no append, which reads 0) fails the snapshot. The drill moves the cursor through its
  own take-in alone, and the end condition `end_intake` reads a cursor at or past the pushes as full cover, so a
  cursor past the spool's end means the record store and spool disagree. The judge checks `i1_a` against the
  observed source and records before rejecting the snapshot. It retains the violation and its last good state. The
  evidence is the scanned rows with the source's pushes and the stored cursor's count, with the acknowledged
  count 0: the read hands it to the judge ahead of its read of the acknowledged position, so an acknowledgement
  that cannot be read leaves the overrun's `I1.a` in the tally. The case
  `an_overrun_with_an_acknowledgement_that_cannot_be_read_gives_i1_a` holds it for an acknowledged position
  below the base. The
  case `a_stored_cursor_one_past_the_spools_last_position_fails_the_snapshot` reads 0 for a cursor at an empty
  spool's base, a failed snapshot one past it, the count 1 at the last position after one append and a failed
  snapshot one past that; `each_snapshot_goes_to_check_state_with_the_spools_ordinals` keeps the acknowledgement
  ahead of the stored cursor, which reads `I1.b`, and ends there.
- "A drill whose verdict is `pass` drops its handles, removes the run directory's files and directories by name
  with `load::removed`". In its place: a drill whose verdict is `pass` drops its handles, removes the marker file
  `drill` by name where its own `World::mark` made it, and then removes the run directory's files and directories by
  name with `load::removed`. A world that made no marker removes no such name: a `stop-intake` or `cancel-wait`
  world runs the removal of ticket 221 as it stands, so a file at the name `drill` keeps the run directory and the
  line reads `invalid`. The case
  `a_stop_intake_world_with_a_file_at_the_markers_name_keeps_it_and_reads_invalid` holds it.

From `221-the-verdict-s-order-and-why-a-pass-needs-a-premise.md`:

- "The named predicates are `i5_e` and `end_intake` for `stop-intake`, and `i3_c` and `end_waits` for
  `cancel-wait`." In its place: those, and `i2_a` and `end_operations` for `kill-after-accept`. `i2_a` counts a
  premise for each operation of the earlier snapshot of each step, and `end_operations` one for each operation of
  the last snapshot, so theirs show that the stores held the operations invariant 2 speaks of.
- "The facts as `drill::verdict::Judge` and the two scripts read them". In its place: the three scripts; the facts
  of `kill-after-accept` stand in `222-what-kill-after-accept-claims-and-what-it-leaves-to-the-seal.md`, and
  *unbuilt* also holds where the world could not open its run directory, whose handle it keeps for the marker.

From `221-what-each-drill-claims-and-what-it-leaves-to-the-sealed-case.md`:

- "`end_intake` for `stop-intake` and `end_waits` for `cancel-wait`". In its place: and `end_operations` for
  `kill-after-accept`.
- "at the end it hands the last snapshot to its invariant's end condition". In its place: at the end it hands the
  last snapshot to its invariant's end condition, except where `kill-after-accept` left its fault unseen, which
  ends that drill's script before the successor and runs no end condition.
- "A step is one act of the script: an append to the spool, a call of a kernel verb or a health reading." In its
  place: a step is one of those acts, or the holder's start, report and kill, which the drill observes as one step.

From `221-the-drill-s-cases-remove-their-case-directory-whole.md`:

- "and one case builds a service's root". In its place: three cases build a service's root by the shared fixture
  `service_root`: the case of DR-1 and the hidden word's two, whose private `wired` calls the fixture and then
  reads the registered cursor from the stores and the status `starting` from the health file.

The drill's world and the unit fixtures of `crates/tod/src/drill/kill.rs` and `crates/tod/src/drill/world.rs`
use `stores::Scratch::fresh`. A directory name includes the case name, process id, per-process serial number and
attempt number. The serial number is a count of `fresh` alone: `Scratch::new` keeps the count it landed with,
which rises by one with each call of `new` in the process, and a call of `fresh` spends none of it; the case below
holds that a call of `fresh` between two calls of `new` leaves their counts in sequence. Exclusive directory
creation decides whether the name is available. An occupied name stays
untouched. `fresh` tries 16 names of one prefix, the constant `stores::ATTEMPTS`, and answers `AlreadyExists`
where each of them stands; the case
`fresh_takes_the_first_free_name_of_its_prefix_and_leaves_each_occupied_one` holds it. The helper of the file
destination's cases, `scratch_dir`, tries 16 names for one case and process and then panics. This replaces the
time field for these callers in:

- `40-each-run-of-a-bench-or-an-on-disk-case-makes-a-scratch-direc.md`: "process id, the time in nanoseconds
  since the epoch and a count that rises with each call in the process."

Benchmarks and the service's shared fixture, `Case::new` of `crates/tod/tests/service/case.rs`, keep the
timestamped names from `stores::Scratch::new`, so the service's cases keep the directory names they had, and the
sentences of `216-the-service-s-cases-remove-their-case-directory-whole.md` and
`221-the-drill-s-cases-remove-their-case-directory-whole.md` on that fixture stand as landed.

Two related descriptions change with these rules:

- `221-the-command-drill-its-words-its-statuses-and-its-line.md`: "the drill's end condition, which judges a
  script that reached its end, is not called." For `kill-after-accept` behind a seen kill, a script that an
  error ended runs the end check where a snapshot read the state that the script's last act left. Each step of
  the recovery is one act and then a snapshot. Where the step's own snapshot read and the script then rejected
  the step's answer, the script holds the current state: the end check judges that snapshot directly and the
  stores are read no further, so a reading that stalls or fails behind the error withholds neither the verdict
  nor its end clauses. Where the step's own snapshot failed, the script holds nothing of the last act, and one
  more snapshot is read. Where that one reads, the end check judges it. Where it fails as well, the last act may
  have committed and its state is unread: the end check is not run and no row of an older snapshot is blamed.
  `World::finish` carries that reason out as a value of its own, `Unread`, `Played` holds it, and `run` writes
  one line for it on `err`, `tod drill: the last state was not read`. The line on standard output keeps its form
  and its status: it reads `fail` by the missed answer, with the clauses of the step checks alone. The two lines
  are read together. A `fail` on standard output with that line on `err` says that the script's last act was not
  read and the end check did not run. A `fail` with no violation and nothing on `err` says that the kill was
  seen, the state behind the script's last act was read and the end check judged it clean: the failure is then
  a missed answer alone, a call log that departs from the expected one among them. The case
  `behind_a_seen_kill_a_failed_read_keeps_the_end_clauses_of_a_read_state_and_blames_no_unread_one` holds
  both rows: a snapshot of a killed write still `Dispatched` behind a claim the script rejected reads `fail` with
  `I2.m` and `I2.i`, with no further read of the stores and nothing on the error writer; a failed read behind the
  successor's first claim, with the one more read failed as well, reads `fail` with no clause and that line on
  the error writer. The other drills, and `kill-after-accept` ahead of a seen kill, retain their error behavior:
  one more snapshot behind a script error and no end check.
- `221-a-drill-s-directory-and-its-world.md`: "One function builds the snapshot that the judge reads,
  `World::snapshot`." `World::observe` and `World::snapshot` share `World::read`; observation forwards cursor
  overrun evidence to the judge even when the read rejects the snapshot.
