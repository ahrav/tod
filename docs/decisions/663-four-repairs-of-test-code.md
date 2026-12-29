# Four repairs of test code
Area: Invariant tests

Ticket 663 repairs test code, and no line that a program of the workspace calls changes. Each part below holds one
repair with its rule and its reason.

**A double of `tod-model-cli` that implements a port stands outside `src`.** A double is a type of a test that
implements a port to plant a fault. `tod-model-cli` is the adapter of the model access port. A reader that takes each
`impl <Port> for` below a crate's `src` as an adapter's claim also took the crate for an adapter of `Clock`, since three
doubles implemented `Clock` there. It then asked for the cases `conformance::clock::`, which the crate rightly lacks.

- `Probe` stands whole in `crates/tod-model-cli/tests/support/budget_doubles.rs`, which `src/budget.rs` loads as
  `doubles` by a `#[path]` at its top level.
- The blocks `impl Clock for Stepped` and `impl Clock for Appending` stand in
  `crates/tod-model-cli/tests/support/attempts_doubles.rs`, which `src/attempts/tests.rs` loads the same way. The two
  types and their other blocks stay in `src/attempts/tests.rs`, and the child module reads their private fields.
- Cargo makes no target of a directory below `tests/` that holds no `main.rs`, so both files compile only as modules of
  the library's own tests.

This command, run from the workspace's root, prints nothing while the rule holds for `Clock`:

    grep -rPzo 'impl\s+(?:[\w:]+::)?Clock\s+for' crates/tod-model-cli/src

The one port of the core that `src` implements is `ModelAccess`, by `ModelCli` in `src/lib.rs`. A new double of a port
in this crate goes to `tests/support/` in the same way.

**Each writer of `each_end_of_an_operator_child_reads_as_its_status_or_its_fault` has a pipe that no earlier child has
open.** The case of `crates/tod-reference-reader/tests/reads.rs` plays six rows and one later answer through the pipe
`pipes/operator`. In the fifth row the output passes `OPERATOR_BOUND`, so the reader takes the bound and one byte and
kills the shell that it started. That kill reaches the shell alone. The shell's `cat`, which is no child of the reader,
can live on for a moment with the pipe open and take bytes of the sixth row's writer. The sixth row then reads fewer
bytes than its writer sent, and its verdict `Fault::Long` is lost.

The case unlinks the name `pipes/operator` and makes a new pipe there ahead of each writer. An earlier `cat` keeps the
pipe that it opened, and the name gives the new one. The stand-in's text, `OPERATOR_BOUND` and every expected value stay
as they were.

**The retrieval playback refuses a call past `u32::MAX`.** `Play::call` of `crates/tod-core/src/ports/retrieval.rs`
draws a request id from the case's place, shifted left by 32 bits, plus the count of the case's calls. Call
`2^32 + 1` of case 1 had the id of its call 1. `Play::call` now panics with `the playback's request ids hold no further
call` ahead of the draw where the count passes `u32::MAX`, so the ids of a playback are distinct. Each call up to that
bound keeps the id that it had. The other form gives the count more bits and changes every id, so it is not taken.

This part gives a new end to sentences of `645-what-the-mutation-runs-of-ticket-645-added.md`, which keeps its bytes. The
first passage is on `Play::call`:

> For `1052:51` as `^`, `playback_keeps_the_case_bits_when_the_call_ordinal_reaches_bit_32`
> sets the count to `2^32 - 1` at place 1, then makes one call. The code gives `2^32`; the mutant gives 0.
> The case count is bounded, but the number of steps per case is not. At call `2^32 + 1` the unchanged suite
> reuses the first request ID of case 1. The ignored test
> `playback_uses_each_request_id_once_even_after_the_call_ordinal_reaches_bit_32` reproduces that separate defect.
> By scope item 8 of the ticket, the reuse, at line 1052 of `crates/tod-core/src/ports/retrieval.rs`, is a defect of
> landed code and becomes a ticket of its own, and the test stays ignored until that ticket makes it a case that runs.

- The row `1052:51` as `^` is gone, since the draw adds and holds no `|`. The tool's rows of the new operator are `+` as
  `-` and `+` as `*`, and `playback_keeps_the_case_bits_when_the_call_ordinal_reaches_bit_32` fails both. That case now
  sets the count to `2^32 - 2` at place 1, makes call `2^32 - 1` and requires `(1 << 32) | u32::MAX`.
- Ticket 663 is the ticket of its own. `playback_uses_each_request_id_once_even_after_the_call_ordinal_reaches_bit_32`
  runs. It sets the count to `u32::MAX` and requires the panic at the next call.
- Both cases keep their names, by which the entry of ticket 645 finds them. Each name is older than the bound: call
  `2^32 - 1` is the last one below bit 32, and call `2^32`, the first to reach it, is the one refused.
- The tool's rows of the refusal are `>` as `==`, as `<` and as `>=`. The first two fail the case of the refusal, and the
  third fails the case of the last call.

The second passage is on the counts of two runs:

> In the run at `87aa8cf28bca` the missed mutants are the 19 equal builds and the 2 limits of this entry and no
> other, and each of the 32 rows with a case is caught; the earlier run read 20 equal builds and 31 cases, since the row
> `1052:51` as `^` of `Play::call` took its case between the two runs.

It stands as the record of those two runs. A run from this change on lists no such row.

**A full descriptor table is read by links.** In `crates/tod/tests/serve.rs` a child under the limit `TABLE` of 256
descriptors fills its table and prints the marks `cleared full=` and `written free=`. Both probes opened `/dev/null`. A
worker of the listener takes a number at the start of `accept` and gives it back when the wait of 100 ms ends, and then
takes one again. A probe that opened in that gap got the number and read a full table as free, with no fault of the
service.

The probes now read the link `/proc/self/fd/<number>` of each number below `TABLE`, which takes no descriptor.

- `full` takes the count of numbers that waiting workers can hold at the mark as its threshold and is true where no more
  numbers than that show no link. A number that a waiting worker holds shows none. The roles `fault full` and
  `fault behind a full settle` fill the table behind the start of the workers and pass `tod_listener_https::WORKERS`, 8.
  Two marks pass 0, so one free number there reads as a table that is not full. The role `fault ahead of the listener`
  is refused before a listener runs. The role `full at bind` fills the table behind the bind and ahead of the start of
  the workers, so at its mark `cleared` each `accept` was refused and no worker holds a number. Its mark `stepped`
  stands behind the release of the filling files and passes 8. The case asks for `full=false` there, and with a
  threshold of 0 one waiting worker would give that in a table with no free number. On Linux 6.18 with a table filled
  beside 8 threads in `accept`, each open was refused and 8 numbers showed no link. Behind one connection the number of
  its thread showed a link.
- `free` is the count of links to anything but a socket at the mark `cleared`, less the same count at the mark behind the
  write. A file that the service closes in between reads as 1, also where a worker takes its number at once. In the role
  `fault ahead of the listener`, which runs no worker, both counts hold every link, so a socket that the service closes
  in between reads as 1 too. The threshold that a role gives `full` also chooses its count.
- `filled` still opens files, since that is how it fills the table. The role `limited at the clear` still opens
  `/dev/null` to read its limit of 0: that limit refuses every open, and the files that stand open keep their links.

Two limits of this reading hold for the marks `cleared` and `written` of the roles whose workers wait there,
`fault full` and `fault behind a full settle`. Up to eight free numbers read as full, since a free number and a number
that a waiting worker holds look the same. In the second role `written free=` leaves each socket out, since a worker
that accepts a connection gains one, so a socket that the service closes between the two marks reads as 0. A worker
that waits for a readable socket ahead of `accept` would hold no number while it waits. That is a change of the
listener, and this ticket makes none.
