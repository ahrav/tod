# bytes_per_event and hot_bytes are measured; the budget table holds four rows
Area: Measures

This entry replaces in part "Bench targets print budgets, and a budget only tightens" and "No entry loosens a
budget": the budget table `BUDGETS` and its unit test shrink from six rows to four (`burst_intake`,
`recovery_throughput`, `oldest_pending_age`, `cost_per_accepted_report`), whose bench targets still print their
budgets, and `bytes_per_event` and `hot_bytes` are measured. The constant `MEASURED` names the two measured
targets, and the unit test `each_measure_has_a_bench_target` compares the manifest's bench targets with the four
rows and the two measured names, requires the feature set `store-sqlite` and `blob-fs` on the measured targets
and no required feature on the four others, and checks that the default features hold both. The check reads the
manifest line by line, so it refuses a manifest with a line that holds a backslash or opens a multi-line string,
whose escape or extent a line reader cannot follow, and a `[[bench]]` table with a `path` key, so each target
builds `benches/<name>.rs`; the unit tests `the_manifest_check_refuses_a_backslash`,
`the_manifest_check_refuses_a_multi_line_string` and `the_manifest_check_refuses_a_bench_path` each change a
fixture that `the_fixture_passes_the_manifest_check` passes at one place, and require that refusal. Cargo reads
a bench target from a `[[bench]]` header with spaces or tabs inside the brackets or with the key in either quote
character, and from an inline array under a `bench` key of the root table. The check counts a table under each
of those header spellings and refuses a `bench` key of the root table, so a target that one of those forms
declares stands in its count or fails it: `the_manifest_check_counts_a_bench_under_each_header_spelling` adds a
seventh target under each of five spellings and requires the count to differ, and passes the fixture with one
header respelled, and `the_manifest_check_refuses_a_bench_key_of_the_root_table` puts the inline array ahead of
`[package]`.

| Measure | Budget it replaces | First reading, twice, on the aarch64 build host | Split |
|---|---|---|---|
| `bytes_per_event` | 4,096 bytes | 3812.47488 and 3812.47488 | records 52,682,752 bytes; blobs 328,564,736 bytes |
| `hot_bytes` | 409,600,000 bytes | 381,247,488 and 381,247,488 | distinct payloads 307,200,000 bytes (75,000); blobs beyond them 21,364,736 bytes |

Both readings stand under their budgets, so no lever of the specification moved them. The readings were taken in
`CARGO_TARGET_TMPDIR` on an XFS filesystem with 4,096-byte blocks and no compression, the local filesystem the
counting rule names, and the same two lines stood after the review fixes, which read the store's clock before each
commit. A budget still only
tightens: the budgets of 4,096 and 409,600,000 bound the measurements, and every other line of the two replaced
entries stands.
