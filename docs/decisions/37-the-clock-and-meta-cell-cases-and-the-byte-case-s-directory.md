# The clock and meta cell cases, and the byte case's directory, come under the scratch rule
Area: SQLite record store

This entry replaces, in "Scratch teardown checks each recorded directory's device and birth time", the sentence
that the other cases of `tests/admission.rs` and `tests/store_file.rs` are the store file unit's, and in "A
refused `open` finds the log by the path it took", the parent directory that its case made outside `Scratch`.
The record store's merge of the store file unit changed `readings_hold_against_a_host_clock_that_steps_back` and
`a_meta_row_with_a_cell_out_of_range_is_refused` of `tests/store_file.rs`, so by "The tests' scratch directories
are new, and teardown removes what the case made by name" they make their directories through `Scratch`: the
clock case records its store, and the meta case records its base store, each refused store and the `in_range`
control by name (finding C6 of the record store's third delta round). `Scratch::new` takes the case's name as
one native path component whose bytes need not be UTF-8, and checks that it is one normal component; the names
a case records inside its directory stay UTF-8. The case
`a_refused_open_beneath_a_directory_whose_name_is_no_utf8_creates_nothing` puts its byte 0xff, or its UTF-8
control, in the name of the case's own directory, which `Scratch::new` makes at mode 0700 by a call that fails
where the name exists, and teardown removes it by name with no directory outside `Scratch` (finding C7 of that
round). The cases of those two files that the record store's unit neither added nor changed keep the helpers
`with_store`, `fresh` and `remove`.
