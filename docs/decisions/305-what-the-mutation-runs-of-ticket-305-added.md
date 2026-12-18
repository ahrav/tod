# What the mutation runs of ticket 305 added
Area: Invariant tests

The mutation stage of this ticket ran cargo-mutants with `.cargo/mutants.toml` over the whole of each production
file that the ticket's diff touches, each mutant judged by the tests of the package `tod`: `main.rs`,
`operator.rs`, `serve/setup.rs`, `serve/wire.rs` and `stores.rs` of `crates/tod/src`. The run figures stand in the
pull request's text. This entry records the cases the runs added, the mutant this ticket reads as equivalent, the
two passes of a run, one mutant that reads caught or timed out, and what the tool generates no mutant for.

**The cases the runs added.** The runs added two cases to `sv_05_setup_acts_by_what_it_finds` of
`crates/tod/tests/serve_parts.rs`, and each failed under its mutants. The merge of the default branch at `9eeb3c66`
removes the first, and the second stands.

- `a_var_or_var_tod_with_every_owner_bit_keeps_its_mode`, removed by that merge. In `make_owned_dir` of
  `stores.rs`, a line this ticket leaves as it was, `found.mode() & 0o700` read with `|` or with `^` in the place
  of `&` sends every standing directory through the restore of mode 0700, since a directory's mode holds the bits
  of its kind. The case built under a `var` at mode 0755 and under a `var/tod` at mode 0750 and read each mode
  back. `304-a-start-refuses-four-states-of-a-root-and-the-set-up-s-syncs.md` refuses both modes, and on that
  base `make_owned_dir` refuses every bit of `0o077` ahead of that line and `restore_private` returns a directory
  whose mode reads `0o700` as it stands, so the two mutants leave every mode as it was. This entry reads them as
  equivalent on that base, from the code, with no run behind the reading.
- `a_data_whose_path_the_system_refuses_answers_stores_and_draws_no_staging_name`. In `set_up`, the guard
  `error.kind() == io::ErrorKind::NotFound` read as `true` starts a build wherever the read of the kind of `data`
  fails. The case nests directories under its own until `var/tod` of the root is 4,095 bytes long, so the system
  takes the path of `var/tod` and refuses the path of `data`. The set-up answers `stores`, `var/tod` stays empty
  and the entropy's first value is still undrawn. Both forms answer `stores` at such a root, since the staging
  name is longer still, and the draw tells them apart. The case is built on Linux alone, where the system takes
  a path of 4,095 bytes. A read that fails by an I/O error, or under a `var/tod` that another process changes
  between `Layout::make` and the read, has no case.

The guard `found.is_dir()` of `set_up` read as `true` passes the suite without this ticket's cases and fails the
ticket's link case, `a_data_that_links_to_a_directory_is_refused_and_its_target_never_opens`, whose watch of the
link's target holds the open that the mutant's lease makes.

**Equivalent mutant.** The configuration takes no entry and no skip attribute for it, by "Report equivalent
mutants in the raw count". In `cancel` of `crates/tod/src/operator.rs`, a line this ticket leaves as it was, the
guard `id == task` read as `true` stands as "What the mutation runs of ticket 215 added" reads it.

**The two passes of a run.** The cases of the test binaries `load` and `burst` write durable stores, and on a
host whose volume bounds them a mutant's suite takes minutes. A run there judges every mutant first by the
package's cases without those two binaries and then, with `--iterate`, judges each mutant that the first pass
leaves by the whole package. A case that fails in the first pass is a case of the whole package, so a mutant
counts as missed only on the whole package's pass.

**A mutant that reads caught or timed out.** The `!` deleted in the kind check of the spool's index, in `open` of
`serve/setup.rs`, a line this ticket leaves as it was: seven landed cases failed under it in one pass, and
`a_spool_index_that_is_a_named_pipe_is_refused_ahead_of_every_open` then opens the named pipe and waits without
end. The run reads the mutant caught where nextest's first failure comes before that case starts, and timed out
where the case has started.

**What the tool generates no mutant for.** cargo-mutants 27.1.0 replaces a function's body, a binary or unary
operator and a guard of a match arm, and deletes an arm of a match that holds a wildcard arm. On this ticket's
lines it generates no mutant of the arms of `stores::lock`, of `leased` or of the service's lock in `wire`, of
the place of a lock call against the calls around it, of the order of the fields `lease` and `lock`, or of the
binding that keeps a command's lease to the end of its arm. The planted defects of the probe stage cover those
forms, and the pull request's text gives their recall.

The file `.cargo/mutants.toml` keeps the test tool alone, and no skip attribute is written.
