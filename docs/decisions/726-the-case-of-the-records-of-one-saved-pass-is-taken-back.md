# The case of the records of one saved pass is taken back
Area: Eval rig

`721-one-case-prints-the-facts-and-the-records-of-one-saved-pass.md` no longer holds. It gave the test target `comparison_table` a second
reader of a saved pass, the case `comparison::the_records_of_a_pass`, which printed the facts and the records of one saved pass by the
variables that open with `TOD_PASS`, and a case that tried it, `comparison::a_saved_pass_is_read_by_its_three_variables`.

**The reason.** The reader that the case was written for has no use for it since the evening of its landing, 30 December 2026.
No other text or program of the repository calls it, and a case with no user is code to keep for nothing.

**What holds instead.** `crates/tod-sim/tests/comparison_table.rs` reads as it did ahead of that landing. The case `comparison::the_entry`
is the one reader of a saved pass there, by `697-the-comparison-prints-one-table-and-reads-it-behind-a-gate.md`. The guide for agents
names the variables that open with `TOD_COMPARISON_` alone.

A later need for one pass's records brings the two cases and the guide's sentence on `TOD_PASS` back in a commit of its own,
beside what the test file gained since, with a new decision file that names this one. This file and that of 721 stay.
