# What the mutation runs of ticket 384 added
Area: Invariant tests

The mutation stage of this ticket ran cargo-mutants with `.cargo/mutants.toml`, one mutant at a time, each mutant
judged by the tests of `tod-kernel`. Its figure is the run over the lines of the ticket's diff against `97f853ec`:
31 mutants, of which 16 are caught, none is missed, none times out and 15 do not compile, before and after the
case this stage added. The run figures stand in the pull request's text. This entry records that case, the reading
of `lose`, the part of a run over whole files, and what the tool generates no mutant for.

**The case the stage added.** `each_whole_move_of_a_pending_event_reads_its_payload_once` of
`crates/tod-kernel/tests/verbs.rs` counts the `get` calls of the counting blob store over four moves: a step's
handled list, a registration whose wait is born `Completed`, a step that lists its new wait's completion, and a
settlement. Each move adds one to the count. The lead ordered the case ahead of the runs, since a second read is
no mutant of the tool: a second call of `payload_stands` in `new_wait` passed every case of `tod-kernel` and
failed one seed-pinned case of the rig, through a count of port calls that another ticket may move. The case
fails under a second call at each of the three places of the move.

**The reading of `lose`.** `lose` in `crates/tod-kernel/src/worker/inbox.rs` tests `contains` before it pushes.
The tool's two mutants of it, the body read as `()` and the `!` deleted, are caught. The form that pushes with no
test is a planted defect of the probe stage, and it passes every case. This entry reads it as equivalent over the
ports, with no case, since one take-in meets no key twice:

- `Worker::new` keeps each source once, and a `Pending` event stands in the index of one source, so the source
  pages of one take-in hold an event once.
- `in_contract` refuses a source page, a due page or a walk page whose rows do not rise strictly in place.
- `take_event` defers a completion whose settlement answered `PayloadMissing`, and `settle_due_page` passes a
  deferred event by and offers one completion for each wait of its page.
- The walk reads one page in a take-in and names a wait by its own key.

The configuration takes no entry and no skip attribute for it, by "Report equivalent mutants in the raw count".

**The run over whole files is a part.** A run over the five changed files of `tod-kernel` whole, 452 mutants, was
ended by the lead's ruling behind its 105th mutant: the 39 of `lib.rs` and the first 66 of `tasks/mod.rs`, up to
line 305 of `plan_leased`. Of those, 67 are caught, none is missed, 2 time out and 36 do not compile. The gate of
the first milestone ran every mutant of the workspace, and the lead ruled tickets from its gaps, so a second run
over the lines this ticket leaves reads those lines again. The two that time out are the loop end of `visit_rows`
in `lib.rs`, `<` read as `==` and as `>`, on a line this ticket leaves as it was, as "What the mutation runs of
ticket 70 added" lists them. A mutant that only times out stands outside the missed count, as the lead ruled for
ticket 63.

**What the tool generates no mutant for.** cargo-mutants 27.1.0 replaces a function's body, a binary or unary
operator and a guard of a match arm. On this ticket's lines it generates no mutant of a call of `payload_stands`
or of its place among the refusals around it, of the patterns that name `PayloadMissing` in `take_event` and in
`settle`, of the assignment that keeps the take-in's `lost` in the worker, or of a key that `lose` is given. The
body of `new_wait`, of `plan_leased` and of `settle_under` read as a default value does not compile, so `new_wait`
has no mutant that compiles on the guard's line. The planted defects of the probe stage cover those forms, and the
pull request's text gives their recall.

The file `.cargo/mutants.toml` keeps the test tool alone, and no skip attribute is written.
