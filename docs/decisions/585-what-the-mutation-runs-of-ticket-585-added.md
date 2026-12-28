# What the mutation runs of ticket 585 added
Area: SQLite record store

The mutation stage of this ticket ran cargo-mutants 27.1.0 with `.cargo/mutants.toml` at `a5aea2d6`, over the
production lines that the ticket changes in the record store, the blob store and the intake spool, each mutant judged
by the cases of its package under nextest. It planted 36 wrong builds by hand, one build each, judged by every case of
the planted package. Each build ran once, on Linux on aarch64. This entry records the tool's counts, the reason for
each mutant that no case fails, the plants with their red cases, and the two cases that the plants added.

**The tool's counts.**

| Package | Mutants | Caught | Missed | Timed out | Unviable |
|---|---|---|---|---|---|
| `tod-store-sqlite` | 7 | 5 | 0 | 0 | 2 |
| `tod-blob-fs` | 15 | 9 | 3 | 0 | 3 |
| `tod-intake-spool` | 22 | 13 | 3 | 1 | 5 |

Missed over viable is 6 of 34. A second run of the blob store's and the spool's mutants behind the two added cases
read the same six missed and the timed-out mutant as caught. Two caught mutants stand at line 983 of the spool's
`lib.rs`, which the ticket leaves as it was.

**The six missed mutants build the code's constant.** Each stands in `READ_FLAGS` of the blob store's `file.rs` or of
the spool's `lib.rs`.

- `|` to `^`, in the arm of aarch64 and arm and in the arm of x86, x86_64 and riscv64, two mutants a store. The two
  flags of an arm share no bit, so the exclusive or gives the arm's value on every target.
- `|` to `&` in the arm of x86, x86_64 and riscv64, one mutant a store. On aarch64 `cfg!` takes the arm above it, so
  the constant keeps its value. On a target of the mutated arm the constant is 0, which is the build of the next
  paragraph. No run of this stage judged it on such a target.

**The mutant that timed out** is `|` to `&` in the spool's arm of aarch64: the held open and the header read carry no
flag. With every case run under a bound of 90 seconds, H1 and H2 fail and
`a_pipe_at_the_log_s_name_holds_no_append_and_no_acknowledgement` waits for a writer of the pipe until the bound ends
it. The tool stops at the first failed case and waits for the cases that run at that moment, so its verdict is
`caught` where the pipe's case has not started and `timeout` where it has.

**The plants at `a5aea2d6`.** Each cell gives the count of failed cases of the package, landed ones included, and the
cases of `src/tests/held_log.rs` among them. H1 to H4 are the rows of the ticket's decision file. P is the case that
reads the held descriptor's place behind a write, S the case of a failed seek and of a handle with no log, and F the
spool's case `a_pipe_at_the_log_s_name_holds_no_append_and_no_acknowledgement`.

| Wrong build | Record store | Blob store | Spool |
|---|---|---|---|
| The seek goes to the start | 13: H1, H2, H3, P | 21: H1, H2, H3, P | 31: H1, H2, H3, F |
| The seek goes to one byte short of the end | 5: H1, H2, H3, P | 8: H1, H2, H3, P | 169: H1, H2, H3, F |
| The seek goes to one byte past the end | 4: H1, H2, H3, P | 6: H1, H2, H3, P | 1, a landed case |
| A handle with no descriptor answers 1 byte, in the spool 2^20 bytes | 1: S | 1: S | 1: S |
| A failed seek refuses the write, in the spool it counts as 0 | 1: S | 1: S | 3: H2, S |
| Each read judges the kind at the log's name again and answers 0 for another kind | 1: H3 | 1: H3 | 3: H3, F |
| `held_log` negates its judgement of the kind | 367 | 244 | 286 |
| `held_log` answers an opened entry of another kind as a regular file whose open fails, and the reverse | 2: H1 and `settle`'s case | 1: H1 | |
| `held_log` answers no entry as a regular file whose open fails, and the reverse | 2: H1 | 1: H1 | |
| `held_log` answers no entry as an unopened entry of another kind, and the reverse | | | 3: H1 |
| `held_log` negates its guard of a regular file | | | 1: H1 |
| `held_log` answers at the step `CHECK`, one build for each of its three refusals | | | 1 each: H1 |
| `room` answers a failed seek at the step `HEADER` | | | 3: H2, S |
| A connection is installed behind a retire with the retired compartment's descriptor | | 1: H4 | |
| `install` answers the stored error of `adopt`'s first metadata read ahead of the held open's error | | 0 | |
| The header read opens with the no-follow flag alone | | | 1: F waits until the bound ends it |
| The header read opens with the no-wait flag alone | | | 0 |
| The header read leaves its handle open | | | 0 |

In the spool a length under 568 bytes holds no whole frame at any page size, so its plant of a handle with no
descriptor answers 2^20 bytes. The spool's seek to one byte past the end fails
`a_write_that_could_carry_the_log_past_the_bound_is_refused_before_it_writes` alone: its cases of `held_log` count
whole frames. One of the 31 cases under the spool's seek to the start is a landed case that the bound ended.

**The three plants that no case failed.** Of the 36 plants, 33 turned a case red. Each of the other three has a case
in its store's `src/tests/held_log.rs`.

- *The header read with the no-wait flag alone* and *the header read that leaves its handle open*.
  `the_header_read_follows_no_link_at_the_log_s_name_and_leaves_no_descriptor_of_its_own` of the spool turns both red.
  An append that reads the header of the handle's own log leaves one read-only descriptor on the log. With a link to a
  file, a link to nothing, a directory or a socket at the log's name, the append answers at the step "read the log's
  header" with the system's code 40, 40, 21 or 6, the handle closes, no read-only descriptor stands at the name, and a
  second connection takes the write lock.
- *The stored error ahead of the held open's.*
  `an_adopt_beside_a_pipe_at_the_log_s_name_refuses_it_ahead_of_its_failed_first_metadata_read` of the blob store
  turns it red: an `adopt` whose first metadata read failed, beside a named pipe at the log's name, answers
  `NotRegularFile`.

**No plant equals the code.** With these two cases, each of the 36 plants turns at least one case red or leaves one
waiting.

This entry ends no sentence of a landed file.
