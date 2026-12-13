# A passed-over arm of the blob store's cases is one line on standard error
Area: Local blob store

Five arms of the cases under `acceptance::p1::repeated_payload_stored_once` are each passed over under a condition
of the host. Where the condition holds, the case passes the arm over, still asserts what it asserts there, and
writes one line to standard error, with one `eprintln!` whose only argument is the whole line as a literal with no
placeholder, so the line reaches standard error in one write. The form is
`passed over: acceptance::p1::repeated_payload_stored_once::<case>: <arm>: <why>`, and the six places write:

```text
passed over: acceptance::p1::repeated_payload_stored_once::refused_compartment_files: a compartment file of 2^41 bytes is refused with its length: the host refuses a file of that length
passed over: acceptance::p1::repeated_payload_stored_once::refused_compartment_files: the engine's failed open of a file without its read bit: the process reads a file without its read bit
passed over: acceptance::p1::repeated_payload_stored_once::a_failed_sync_is_reported: the parent sync and the building handle's root sync: the process opens a directory without its read bit
passed over: acceptance::p1::repeated_payload_stored_once::a_filesystem_error_is_unavailable_and_the_handle_stays_usable: every filesystem error the case plants: the process creates an entry in a directory without its write bit
passed over: acceptance::p1::repeated_payload_stored_once::a_failed_building_removes_its_files: the failed building and its cleanup: no shell starts the child
passed over: acceptance::p1::repeated_payload_stored_once::a_failed_building_removes_its_files: the failed building and its cleanup: the child's file size limit fails no building
```

The host refuses a file of 2^41 bytes with the error `FileTooLarge` through its file system, or through the
process's file size limit where the process ignores the file size signal (`trap '' XFSZ` in `sh`); a refusal of
another kind fails the case. The failed building has two conditions, and a run reaches at most one of them. An arm
that runs writes no such line.

The compiler fixes `ignored` from an attribute when it builds a test, and each arm's condition is known only when
the case runs on the host of the run; on the pinned toolchain a running test has no run-time ignore
(rust-lang/rust#68007). A static `#[ignore]` would stop the arm on every host, since neither the grader's command
nor the local gate passes `--include-ignored`, and an arm that fails its case where the host passes it over would
turn the cases red on hosts where they pass today. The line names the arm on the host of the run and leaves every
case line as it is.

A run has two readings. The campaign's grader reads the case lines of standard output and keeps no standard error,
so a case that passes over an arm still ends with `test <name> ... ok` and counts as passed. A reader on the host
in question runs, at one seed:

```sh
cargo test -p tod-blob-fs --test acceptance -- acceptance::p1::repeated_payload_stored_once --nocapture 2>&1 | grep -e 'passed over: ' -e '^test result: '
```

Where the result line counts every case as passed and no other line is printed, every arm ran; otherwise one line
of the six forms above stands for each arm passed over. A run that prints no result line says nothing on which arms
ran. Under `--nocapture` libtest streams the lines as the cases run; under its default capture it shows a passing
case's lines only with `--show-output`. The pattern is unanchored, since a line can begin behind an unfinished line
of a child.
