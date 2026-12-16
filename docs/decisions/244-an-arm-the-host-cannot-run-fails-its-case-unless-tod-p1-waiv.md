# An arm the host cannot run fails its case unless TOD_P1_WAIVED_ARMS lists its key
Area: Local blob store

This decision replaces `125-a-passed-over-arm-of-the-blob-store-s-cases-is-one-line-on-s.md`. Under that decision a
case whose host lacked an arm's condition passed the arm over, wrote one line to standard error and passed. The
grader keeps standard output alone, so a green run under that decision does not show which arms ran.

The variable `TOD_P1_WAIVED_ARMS` holds a list of keys separated by commas, each trimmed of spaces. Six keys name
arms:

| Key | Case | The host cannot run the arm where |
|---|---|---|
| `length` | `refused_compartment_files` | the host refuses a file of 2^41 bytes with `FileTooLarge`; a refusal of another kind fails the case whether or not the key is listed |
| `denied-open` | `refused_compartment_files` | the process reads a file without its read bit |
| `sync` | `a_failed_sync_is_reported` | the process opens a directory without its read bit |
| `filesystem-error` | `a_filesystem_error_is_unavailable_and_the_handle_stays_usable` | the process creates an entry in a directory without its write bit |
| `failed-building` | `a_failed_building_removes_its_files` | no shell starts the child, the child's file size limit fails no building, or the child sends no completion frame |
| `engine-count` | the record store's `quarantines_failed_writer` and the blob store's three quarantine cases | the target is other than Linux, as `244-a-refused-commit-or-put-enters-no-mutex-of-the-engine-on-the.md` states |

At each of the seven places of the five blob store arms, where the host lacks the condition, the case reads the
variable. Where it lists the arm's key, the case writes the line that decision 125 gives for that place, or at the
seventh place a line of the same form that ends `the child sends no completion frame`, with one
`eprintln!` whose only argument is one literal, `concat!` of `passed over: ` and the arm's text, and goes on as
before: it asserts what it asserted there.
Where the variable is unset, empty or lists other keys, the case fails with the message
`TOD_P1_WAIVED_ARMS does not list the key <key>: <arm>`, where `<arm>` is the line without its leading
`passed over: `, so the command below does not count a failed arm as a waived one. A key that names no arm waives
nothing. The case's own process judges every condition, so no child reads the variable.

A host that runs every arm is an ordinary user's process, which the permission bits bind, on a file system that
takes a sparse file of 2^41 bytes with no file size limit below it, with `sh` on its path. The grader and the local
gate set no such variable on such a host. A host that cannot run an arm names its key in the variable, in the
command it records, so the waiver names what the run gives up.

A list of keys, where one switch would waive every arm, lets a run under a file size limit waive `length` alone and
still fail on the four other arms. The macro `waived_arm!` of
`crates/tod-store-sqlite/tests/acceptance/engine_mutex.rs`, which both acceptance targets mount, keeps the line a
literal inside the one write, where a function would split the write in two.

What stays of decision 125: the six lines and their form, the one write, the reason that no case reads `ignored`
(a static `#[ignore]` stops the arm on every host, and a running test has no run-time ignore), and the command that
reads a run at one seed:

```sh
cargo test -p tod-blob-fs --test acceptance -- acceptance::p1::repeated_payload_stored_once --nocapture 2>&1 | grep -e 'passed over: ' -e '^test result: '
```

Where the result line counts every case as passed and no other line is printed, every arm ran. A line of the seven
forms stands for each arm that the variable waived, and on a target other than Linux with `engine-count` listed, a
line `passed over: <the case's name>: the count of the engine's mutex entries: the count stands on Linux targets
alone` stands for each of the three quarantine cases. A failed case's message names its key: the command keeps the
result line of such a run, and `--nocapture` without the `grep` shows the message. The record store's case reads
the same way, with `-p tod-store-sqlite` and the filter `acceptance::p1::store_refuses_malformed_quarantines_writer`
in the command, where one such line stands for `quarantines_failed_writer`.
