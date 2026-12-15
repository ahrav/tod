# Task's count of grants joins its level 1 shape
Area: Stored form

`Task` gains `grants_since_step: u32` as an in-place change of its level 1 shape, by
`34-the-rules-that-keep-stored-bytes-stable.md` and in the pattern of
`70-the-goldens-of-scope-and-sourcecursor-change-at-level-1.md` and of ticket 174's `woken`
(`174-one-stored-bit-on-the-task-turns-a-park-behind-a-settlement.md`). The field stands behind `woken`, the last
of the record's own fields, and ahead of the four common fields, so `Task`'s level stays 1 and each stored body
grows by the count's varint, one byte for a count below 128. A store written before this change is discarded,
which #189 admits until the first store that outlives a test run: the reader takes the first byte of the scope id
as the count and reads the rest one byte late. `Task::new` keeps its five parameters and assigns 0.

This is the entry beside which the goldens change. In `crates/tod-core/src/records/form/tests.rs` the golden
`task_plain` gains the byte `00` directly ahead of the scope's bytes, behind the `00` of `woken` that ticket 174
added, and `task_full` gains the byte `03` behind its `01` of `woken`, since its fixture `full` sets the count to
3; `seeded` draws the count, and `shape`'s pattern of `Task` names it. The literal of `task_builds_empty_and_full`
in `crates/tod-core/src/records/record_tests.rs` gains the default 0, and the field list of
`nine_records_keep_the_plain_form` in `crates/tod-core/tests/records.rs` ends with `grants_since_step: u32`, the
test that tells the field's place. The change is compatible in neither direction for any channel that carries a
task's body, as the entry of ticket 174 says of `woken`.
