# Scratch teardown checks each recorded directory's device and birth time
Area: SQLite record store

This entry adds to "The tests' scratch directories are new, and teardown removes what the case made by name" and
"The scratch helper takes single names and checks each directory before it goes in". Teardown bound only the
case's own directory to the device and inode that `Scratch::new` found, and entered any directory that stood at
a recorded name, so a mount or a directory moved in at a store directory's name lost its store file and engine
files to the unlinks (finding C5 of the record store's delta round). Teardown now enters a recorded directory
only where it stands on the case directory's device and, where the filesystem reports birth times, was born no
earlier than the case directory; any other directory at a recorded name fails the case with its path before any
unlink inside it. That stops a mount of another filesystem and a directory whose reported birth time is earlier
than the case directory's, moved or bind-mounted to the name. A directory on the same filesystem whose birth time
equals or follows the case directory's, one born in the same clock tick among them, is still entered, and so is
every same-device directory where the filesystem reports no birth time for the case directory: `std` offers no
removal relative to a directory descriptor, and the case records no directory's identity after `create` makes
it. A wall clock stepped back while a case runs can make teardown refuse a directory the case made, which leaves
the case's files in place. The unit case `an_older_directory_at_a_recorded_name_stops_teardown_before_any_unlink`
moves an older directory with a sentinel store file to a recorded store directory's name and to a recorded
directory that holds one, and finds the teardown refused with the path and the sentinel's bytes standing; it
failed before this change. The attached-log case `an_attachment_refusal_keeps_the_attached_log_beside_an_empty_main_log`
of `tests/admission.rs`, and `from_connection_refuses_schema_repair_mode` and
`a_refusal_before_full_is_verified_beside_no_log_keeps_an_adopted_connections_empty_log` of `tests/store_file.rs`,
which the fix of the delta round's C1 changed, make their directories through `Scratch` (finding C21 of the
second delta round, by the lead's ruling): the attached database stands at the store file's name in a second
recorded store directory, so teardown unlinks it, its log and its index by name. The other cases of those two
files are the store file unit's and keep the helpers `with_store`, `fresh` and `remove` and their recursive
removal; bringing them to this rule is an open item of the campaign's follow-ups.
