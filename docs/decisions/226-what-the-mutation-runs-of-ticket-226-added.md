# What the mutation runs of ticket 226 added
Area: Invariant tests

The mutation stage of this ticket ran cargo-mutants with `.cargo/mutants.toml` over the five production files the
ticket changes, each whole: `src/ports/blob_store.rs` of `tod-core`, `src/intake/mod.rs` of `tod-kernel`, and
`src/lib.rs`, `src/port.rs` and `src/write.rs` of `tod-blob-fs`, each mutant judged by the tests of its own
package. The run figures stand in the pull request's text. Every mutant that compiles on a line the ticket adds or
changes failed a case before the stage added one; under three of them the run then reached its time limit. This
entry records the case the runs added, the bound they gave a case of the base, the mutants this ticket reads as
equivalent, and the two timeouts that stay. A line number below is the file's at this ticket's head.

**The case the runs added.** `a_rollback_the_engine_skips_once_is_ended_by_the_write_paths_own` in `tests/adopt.rs`
of `tod-blob-fs`. `retire` is the write path's last step behind a failed write: it rolls back a connection that
still stands inside its transaction, and the handle closes a connection that the rollback left there. With its
first test read without the `!` (`write.rs`, line 159), `retire` runs its rollback only outside a transaction, so
the handle closes a connection that the code frees. The cases of the base reach `retire` behind a transaction guard
whose rollback worked, or with every rollback ignored, and each answers the same under the mutant. The new case
adopts a connection whose authorizer ignores the commit and the first rollback behind it, which is the guard's. The
authorizer then counts two rollbacks, the connection stays installed (a second `adopt` answers `AlreadyOpen`), the
staged row is absent and another handle takes the file's write lock. The mutant stands on a line this ticket leaves
as it was, in the write path that a batch now shares with `put`.

**A bound for a fill loop of the base.**
`a_second_chunked_connection_that_takes_no_page_keeps_the_file_under_the_bound` puts payloads of 4,000 bytes until
the file's page count passes 160. Its loop had no bound on its puts, where the four other fill loops of
`src/tests.rs` fail at 1,024. Under three mutants on this ticket's lines of `write.rs` no put stores a row: `holds`
read as `Ok(true)` (line 140), its `==` read as `!=` (line 145), and `!held` read as `held` in `write` (line 101).
Under them 25, 26 and 24 cases failed inside 1.2 seconds and the loop ran on; nextest waits for a running case, so
each run reached the tool's time limit of 127 seconds and read a timeout. The loop now fails at 1,024 puts, in
under half a second, and the three mutants read caught.

**Equivalent mutants.** The configuration takes no entry and no skip attribute for them, by "Report equivalent
mutants in the raw count". Each stands on a line this ticket leaves as it was.

- `blob_store.rs`, line 81, `conformance`, `|` read as `^` in `(u128::from(run) << 16) | u128::from(draw)`: the low
  16 bits of the left operand are 0 and `draw` is a `u16`, so the operands share no bit and both give one id.
- `intake/mod.rs`, line 60, `Kernel::intake`, the guard `outcome.stored.is_empty() && outcome.duplicates == 0` of
  the `Err` arm read as `true`, and its `&&` read as `||`: `intake_into` returns `Err` at one place, under the same
  guard over the same outcome with no step between, so the guard holds wherever the arm's pattern matches.
- `intake/mod.rs`, line 80, `Kernel::intake_into`, the same guard read as `true`, and its `&&` read as `||`: behind
  a failed chunk that follows a consumed delivery the mutant returns `Err(error)` where the code returns `Ok(())`,
  and it changes nothing else. The function has two callers. `Kernel::intake` reads the guard again over the same
  outcome and answers `Ok(outcome)` where it fails; the worker's inbox read in `worker/inbox.rs` drops the result.

By the lead's answer to the request `226-mutation-equivalents` the five stand as equivalent, with no case and no
production line changed in this ticket. The guard read as `false` is caught at both places, so the cases hold the
contract of `intake`'s return. The guard stated once, with `Kernel::intake` mapping the result of `intake_into`, is
a change of landed code outside this ticket's put loop and stands on the list of the kernel's next hardening cycle.

**Timeouts.** Two mutants time out, both in the loop end of `Kernel::intake_into` (`intake/mod.rs`, line 86),
`consumed == 0 || remaining == 0`, on a line this ticket leaves as it was. With `||` read as `&&` the loop of
chunks has no end for a call that consumes nothing with room left: the cases that make such a call run to the
time limit and no case fails first, in both runs. With `consumed == 0` read as `!=` an empty chunk loops the same
way and a chunk that consumes ends the call early. Cases then fail inside a second, 2 in the run before this
stage's changes and 10 in the run behind them, and the run ends only where none of the cases that nextest had
started stands in the loop: the first run read the mutant caught and the second read a timeout. A mutant that
only times out stands as a timeout, outside the missed count, as "What the mutation runs of ticket 70 added"
states for the loop end of `intake`.

The file `.cargo/mutants.toml` keeps the test tool alone, and no skip attribute is written.
