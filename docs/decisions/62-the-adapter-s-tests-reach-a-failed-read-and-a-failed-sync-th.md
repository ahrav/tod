# The adapter's tests reach a failed read and a failed sync through procfs files
Area: File destination

Two cases of `crates/tod-destination-file/tests/conformance.rs` run the adapter's verbs over files of the
Linux process filesystem, and both stand under `#[cfg(target_os = "linux")]` in `conformance::destination`.
`a_failed_read_is_unavailable_from_both_verbs` opens `/proc/self/mem`, a regular file that opens for reading
and appending, takes the file lock and fails a read at its start, since no memory is mapped at address 0: a
`lookup` and a `deliver` each answer `Unavailable`, and neither reaches a write.
`a_failed_sync_of_an_appended_line_is_an_unknown_outcome` opens `/proc/thread-self/comm`, the calling thread's
name: a regular file that takes the file lock, reads as one short line of no key, accepts every byte of a write
and has no sync. A `deliver` over it answers `OutcomeUnknown`, which shows that the append's sync runs before
the receipt returns and that its failure is an unknown outcome; the case then writes the thread's name back.

The reason is a measurement of the ticket's probe step. Four planted adapters passed every test of the crate
and the wired case: one that reads a failed read as an empty file, so a `lookup` answers `None`; one that
answers `OutcomeUnknown` for a failed read; one that drops the append's sync; and one that ignores the append's
error. The unit tests of the append judge its two functions with a scripted writer, and the call that passes
the file's own sync to them, where the defects were planted, stood under no test. With the two cases each of
the four fails.

An I/O seam inside the adapter was weighed and left: a seam moves the call that passes the real file and its
sync to another line and leaves that line untested, while the two files exercise the verbs as a caller does,
with no change to the adapter. What the cases leave: on a target other than Linux the rule of the append's sync
stands on the unit test of the append alone and the rule of a failed read has no test; the sync of a found line,
a failed file lock and the type read after the open have no test, since no file the tests can make fails those
steps alone. A failed write has no test through `append_synced` or `deliver` on any target; the unit test of the
byte boundary calls `append_all` alone.

Both cases need a host where `/proc/self/mem` and `/proc/thread-self/comm` open for reading and appending, and
the sync case one where `/proc/thread-self/comm` also opens for writing, to put the thread's name back: where a
process file does not, as under a read-only or masked `/proc`, its case fails at that open with a message that
names the need. The sync case reads the thread's name behind its `open`, so a host without the file reaches
that message first.

Both cases stand under `conformance::destination::`, the filter by which the adapter is graded, as
`conformance::destination::a_failed_read_is_unavailable_from_both_verbs` and
`conformance::destination::a_failed_sync_of_an_appended_line_is_an_unknown_outcome`. They are the only cases
that fail an adapter which reads a failed read as an empty file or drops the sync behind the append, so the
filter judges both rules through them. Under the graded filter, then, two cases open a file of the process
filesystem on Linux, and each fails with a message that names the host need where the host masks that file: on
such a host the filter fails over a correct adapter. One more case of the filter,
`open_takes_a_regular_file_alone`, passes `open` a directory on every target and, on Unix, a device and a link.
For one commit of this ticket the two cases stood in a sibling module outside the filter, which kept the filter
green on a host with a masked `/proc` and left it with no case for either rule; they stand under the filter
again, since a grade that passes an adapter with either defect is the larger loss.
