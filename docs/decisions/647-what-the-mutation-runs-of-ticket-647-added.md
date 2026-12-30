# What the mutation runs of ticket 647 added
Area: Invariant tests

The mutation run of 29 December 2026 judged the kernel's crates at `c68eefe9b67e` with cargo-mutants 27.1.0, in the
listed order (`--no-shuffle`) and under `.cargo/mutants.toml`, each mutant by the tests of its own package. In sixteen
production files of `tod-intake-spool`, `tod-core`, `tod-kernel` and `xtask` it lists 38 missed mutants and 28 that
time out. Of the 66 at `aa7b66c22`, 12 have a case, 24 are equal builds on glibc, 2 are limits,
and 28 leave a loop open. Eight more mutants, on lines of the spool that landed after `c68eefe9b67e`, have their ends
below, apart from the 66: 5 are equal builds and 3 leave a loop open. The change is test lines and this file. A place
below is the tool's `line:column` at `aa7b66c22`, and a change stands as the tool prints it.

**The counts.** cargo-mutants 27.1.0 lists 1,980 mutants in the sixteen files at `aa7b66c22`. Sessions that built none
of the cases ran it on aarch64 at `6dd26c4e0`, the commit that adds the cases, and at `3af01ab34`, this ticket's last
commit that changes a case.

| The run at | Caught | Missed | Timed out | Unviable |
|---|---|---|---|---|
| `c68eefe9b67e` | not stated | 38 | 28 | not stated |
| `6dd26c4e0` | 1,629 | 32 | 11 | 308 |
| `3af01ab34` | 1,628 | 31 | 13 | 308 |

The run at `c68eefe9b67e` is recorded for these sixteen files by its 38 missed and 28 timed-out mutants alone, so its
caught and unviable counts are not stated. The list at `aa7b66c22` supplies no outcome counts. At `3af01ab34` the
31 missed are the 24 equal builds of the 66, the 2 limits and 5 of the later mutants. No missed mutant stands outside
this entry, and each of the 12 rows with a case is caught. The 13 that time out are 11 of the 28 and 2 of the later
mutants. The run at `6dd26c4e0` reads the same 31 as missed and `50:33` of `render_tool_result` beside them, since the
case of that row came behind the run. Of the 11 that time out there, 10 are among the 28 and one is a later mutant.

**The cases.** Each passes on the unchanged build and fails with its mutant applied.

| Function | Mutants | Case |
|---|---|---|
| `repair` of the spool | 4: `&` read as `^` and as `\|` in each of its two tests of a mode | `the_repair_leaves_an_empty_log_whose_low_nine_bits_read_0600_at_one_of_its_two_reads` in `crates/tod-intake-spool/src/tests/admission.rs` |
| the text of `IdTextError` | 1: the whole body | `an_id_errors_text_states_the_form_of_an_id` in `crates/tod-core/tests/records.rs` |
| `HeldAnswer::window`, `HeldAnswer::revision` | 2: the whole body of each | `a_held_answer_hands_on_the_window_and_the_revision_of_its_answer` in `crates/tod-core/src/retention.rs` |
| the debug texts of `Registered` and `HeldAnswer` | 2: the whole body of each | `a_registration_and_a_held_answer_print_their_declaration_and_no_content` in `crates/tod-core/src/retention.rs` |
| the debug text of `Kept` | 1: the whole body | `a_kept_answer_prints_its_note_and_its_length_and_no_content` in `crates/tod-kernel/src/connectors/mod.rs` |
| `read_model` of `xtask` | 1: `LIMIT + 1` read as `LIMIT * 1` | `a_file_one_byte_past_the_limit_is_refused_under_a_smaller_stated_size` in `crates/xtask/src/model.rs` |
| `render_tool_result` | 1: `50:33: replace + with * in render_tool_result` | `plain_job_output_keeps_capacity_below_twice_its_rendered_length` in the library tests of `tod-core` |

The case of `IdTextError` stands in the crate's integration tests, since `verification/digests.json` holds the hash of
`crates/tod-core/src/records/ids.rs`.

`render_tool_result` returns a `Vec<u8>`, so callers can observe its capacity as well as its bytes. For 4,096 plain
bytes the result has length 4,172. The unchanged build stays below twice that length; the mutant reserves 65,596
bytes. A focused cargo-mutants run passes the case on the unchanged build and fails it on the mutant.

**The equal builds.** On the glibc target of the mutation run, no caller tells either build of a row below from the
other. The musl exception at `2528:29` has a regression case. The configuration takes no entry and no skip attribute
for a row, by "Report equivalent mutants in the raw count". Each mutant was laid by hand, and the two builds gave the
same answers on the two inputs that its row names.

In `crates/tod-intake-spool/src/lib.rs`, 7: 2 in `admit_as`, 1 in `connect` and 4 in `quiescent`.

- `955:21: replace | with ^ in IntakeSpool::admit_as` and `956:21: replace | with ^ in IntakeSpool::admit_as`. The three
  function flags `SQLITE_UTF8`, `SQLITE_DETERMINISTIC` and `SQLITE_DIRECTONLY` share no bit. Inputs: a call of
  `spool_check_size` with six lengths of 1 under a budget of 6, which answers true, and under a budget of 5, which
  answers the engine's code 18.
- `2194:51: replace | with ^ in connect`. `CONNECTION_FLAGS` joins the no-mutex, the private-cache and the no-follow
  flag, and `SQLITE_OPEN_READ_WRITE` shares no bit with them. Inputs: the path of a spool file, which opens
  read-write, and a link to that file, which the engine refuses with code 1550.
- `2503:38: replace | with ^ in quiescent`. The operands are those of `connect` in the other order. Inputs: a spool
  whose log holds one append and one whose log holds two.
- `2536:30: replace | with ^ in quiescent` and `2536:65: replace | with ^ in quiescent`. `SQLITE_OPEN_READ_ONLY` and
  `SQLITE_OPEN_URI` share no bit with `CONNECTION_FLAGS` or with each other. Inputs: a spool with no log in a
  directory named `plain`, and one in a directory named `a b%2F?x=1#é`.
- `2528:29: replace || with && in quiescent`. No byte is both `/` and alphanumeric, so the mutant writes every byte
  of the path as an escape, and the engine decodes the escapes to the same bytes. The two names are equal where the
  path opens with one `/`: behind `file:` the engine reads `//` as the start of an authority. Each caller of
  `quiescent` passes a path that `resolve` made. On a build that links glibc that path opens with one `/`, since
  glibc's `realpath` answers one. Inputs: those of the row before, with each connection's file name read back equal
  to the path. On Linux with musl, `IntakeSpool::last_as_found` reads a closed spool at `/tmp/spool` but returns
  SQLite code 1 at `//tmp/spool`: musl preserves both slashes, and SQLite reads `tmp` as the authority. The case
  `the_last_position_as_found_accepts_two_leading_slashes` exercises the public call and is ignored on musl for
  this defect.

In the same file, on lines that landed after `c68eefe9b67e` and outside the 66, 5: 3 in the constant `READ_FLAGS`, 1 in
`told` and 1 in `varint`. The builds were compared on aarch64.

- `120:12: replace | with ^`, in the branch of `READ_FLAGS` for aarch64 and arm. `0o4000` and `0o100_000` share no bit.
  Inputs of `held_log`: a regular log of 40 bytes, which it opens, and a link to that log, which it refuses with code 0.
- `126:12: replace | with ^`, in the branch for x86, x86_64 and riscv64. `0o4000` and `0o400_000` share no bit, and both
  forms give `0o404000`. An aarch64 build does not take this branch, so the inputs of the row before compare the
  constant of the first branch, `0o104000` in both builds.
- `126:12: replace | with &`, in the same branch. The constant takes its arm by the build's target. The run is built for
  Linux on `aarch64`, and the arm of line 126 gives that build no value, so the inputs of line 120 compare `0o104000`
  in both builds. On `x86_64` the constant would be 0, and the same change of line 120 fails
  `tests::held_log::a_handle_opened_beside_no_log_reads_the_length_of_the_log_that_it_makes` on `aarch64`; no run was
  made on another target, where this change is a mutant like any other and is not judged here.
- `1938:49: replace | with ^ in told`. The low eight bits of `high << 8` are 0, and the other operand is one byte.
  Inputs: a page with one row whose stored position is 258, and that page with -258 in its place.
- `1946:45: replace | with ^ in varint`. The low seven bits of `high << 7` are 0, and the other operand is
  `byte & 0x7f`. Inputs: the byte 0x05, which gives 5, and the bytes 0x85, 0x83, 0x7f, which give 82,431.

In `crates/tod-core/src/records/form.rs`, 5: 1 in the constant `FORM_LEVEL`, 2 in the compile-time block, 1 in
`BoundedSize::finalize` and 1 in `DeliveryId::to_bytes`, each as "What the mutation runs of ticket 190 added" reads it.
Its sentences on these five hold at `aa7b66c22`. Its figures of a level, 2 and "1 or 2", are older than the level 3 of
`RecordKind::Spend`.

- `29:24: replace > with >=`, in the loop of `FORM_LEVEL`.
- `39:14: replace < with ==` and `39:14: replace < with >`, in the loop of the compile-time block. The two loops run
  at compile time over the one list `RecordKind::ALL`, so for these three the builds were compared at run time, by
  the value of `FORM_LEVEL`, which is 3, and by `encode`. Inputs: a note with one subject, which gives 101 bytes, and
  a note with 70,000 subjects, which gives `TooLarge`.
- `214:9: replace <impl Flavor for BoundedSize>::finalize -> postcard::Result<Self> with Ok(Default::default())`.
  Inputs: a commit of a note with one subject, which lands, and of a note with 70,000 subjects, which is `Invalid`.
- `440:47: replace | with ^ in DeliveryId::to_bytes`. Inputs: a source of 128 bytes with a key of 1 byte, and a source
  of 200 bytes with a key of 256.

In the other files of `tod-core`, 9: 1 in `mint_bits` and 8 in `run_entry_id`.

- `13:70: replace | with ^ in mint_bits` of `records/ids.rs`, as "What the mutation runs of ticket 70 added" reads it.
  The sentence holds at `aa7b66c22`. Inputs: 1 ms with a draw of 128 set bits, and 2^48 - 1 ms with a draw below 2^80.
- Eight in `run_entry_id` of `trace.rs`: `84:27: replace + with *`, `84:31: replace * with +`,
  `84:31: replace * with /`, `84:35: replace + with *`, `84:56: replace + with *`, `84:56: replace + with -`,
  `84:61: replace + with *` and `84:61: replace + with -`. Each changes the length of the zeroed frame, and the digest
  reads the frame up to `end` alone. The shortest of the eight frames holds 81 bytes, and the longest label,
  `late-output`, needs 60. Inputs: `TraceLabel::LateOutput` at position 0, and `TraceLabel::Input` at position 2^64 - 1.

In `tod-kernel`, 3: 1 in `cover`, 1 in `KeptRun::keep` and 1 in `Worker::reached_note`.

- `466:60: replace < with <= in cover` of `connectors/mod.rs`. The mutant keeps an empty side of a cut. `span` answers
  `None` for each later cut of an empty side and for the side itself at the end, so it takes no part and is not listed
  as missing. Inputs: a kept window that starts where the question starts, beside an older one that overlaps that
  start, and a kept window equal to the question, beside two older ones inside it.
- `72:35: replace * with / in KeptRun::keep` of `model/provider.rs`. The mutant cuts the kept bytes shorter, and the
  next line copies the rest from `body`. The two are equal where `shared` counts parts that the kept bytes and `body`
  share, which the doc of `keep` states, `record_body` counts, and the debug assertion of `keep` checks by the result.
  Inputs: a body of three parts and 7 bytes kept again with 4 shared parts, and that body with one byte of its third
  part changed and 2 shared parts.
- `329:23: replace < with <= in Worker::reached_note` of `worker/inbox.rs`. The sources of a note come from `asked`,
  which holds an answer of `last_positions` for each of the three callers: `walk_open_calls` passes one, and for the
  two others `reached_note` fills an empty slot from it. That answer names sources of the worker alone, and
  `Worker::new` keeps each source once. So a note with as many sources as the worker has holds each of them, and the
  fill adds none. Inputs: a worker with one source whose wait is noted twice, and a worker with two sources that are
  reached one after the other.

**The limits.** Two of the 66, each with the same fault and the same absent seam.

- `1613:41: replace < with <= in run_checkpoint`, in `crates/tod-intake-spool/src/lib.rs`.
- `2084:65: replace < with <= in begin`, in the same file.

The fault is a clock reading equal to the busy timeout, to the nanosecond: there the mutant waits one `STEP` more. The
absent seam is a clock. Each function reads the system's clock inside its body, by `Instant::now` and `elapsed`, where
`until` of the same file takes its clock as a value.

**The timeouts.** A mutant that only times out stands outside the missed count, as "What the mutation runs of ticket 215
added" counts it. nextest puts no bound on a case of these packages, so a case that waits under the change runs to the
tool's bound, whatever fails beside it. Landed entries name the loops of ten, each in the function that holds it now:

- "What the mutation runs of ticket 70 added" and "What the mutation runs of ticket 215 added": the loop ends of
  `visit_rows` (`430:35: replace < with ==` and `with >`, `lib.rs`) and of `completion_of` (`576:40: replace < with ==`
  and `with >`, `602:26: replace || with &&`, `tasks/mod.rs`). "What the mutation runs of ticket 384 added" names the
  loop end of `visit_rows` again.
- "What the mutation runs of ticket 215 added": the walk of `restart_alerts` (`215:35: replace < with ==` and `with >`,
  `operator/status.rs`) and the walk of `scope_chain` (`321:37: replace || with &&`, `gate/mod.rs`).
- "A stored tool call whose job is gone is served again": the loop end of `walk` (`235:35: replace < with ==` and
  `with >`, `tasks/wake.rs`).

The eighteen others were each laid by hand under a bound of 20 seconds a case, and cases that end within it on the
unchanged build stood at the bound under each. The loops that they leave open:

- The wait of `Share::turn` in a second thread: `338:9: replace <impl Drop for Gate>::drop with ()`,
  `341:75: replace == with != in <impl Drop for Gate>::drop` and `1236:70: replace != with == in IntakeSpool::run`. The
  gate keeps the thread that left it, and the second thread waits for its whole busy timeout, which
  `a_commit_asked_while_another_handle_is_inside_its_failing_checkpoint_answers_behind_the_mark` sets to 3,600 s.
- The engine's calls of the busy handler of `run_checkpoint`, which go on while the handler answers true. Under
  `1613:20: replace && with ||` the handler of a patient checkpoint always does. Under `1613:41: replace < with >` it
  does from the timeout on, so a connection with a busy timeout of 0 waits from its first call.
- The piece loop of `compare`: `1823:14: replace < with <=`. At the last frame's end the piece is empty and `at` stays.
- The retry loop of `begin`: `2084:31: replace match guard busy(&error) && started.elapsed() < timeout with true` and
  `2084:44: replace && with ||`. A lock that another connection keeps is asked for without end.
- The lock loop of `until`: `2646:46: replace match guard wait_to_retry(&elapsed, std::thread::sleep) with true`.
- The retry loop of the open, in `enter_as`, while another holder keeps the directory's lock:
  `2655:5: replace sleep_to_retry -> bool with true`. With `2659:5: replace wait_to_retry -> bool with true` the loop
  of `until` stays open as well.
- The `while` of `DeliveryId::to_bytes`: `439:23: replace >= with <`, `records/form.rs`. The shifted length reaches 0,
  stays below 0x80 and adds a byte at each turn.
- The loop of `Kernel::intake_into` over `Taking::take`, `intake/mod.rs`:
  `84:9: replace Taking::take -> Result<bool, KernelError> with Ok(true)`, `87:21: replace > with ==`,
  `87:21: replace > with >=` and `87:25: replace && with ||`. A chunk that consumes no delivery asks for another. The
  entry of ticket 70 names the loop end of `intake`, and `226-a-chunk-s-new-payloads-are-stored-by-one-batch-put.md`
  and `385-the-rule-on-a-chunk-s-error-stands-in-intake-alone.md` read this condition so, each ahead of the condition's
  move into `Taking::take`. So these four count among the eighteen.
- The loop of `Worker::seek` over `Worker::take_chunks`: `45:9: replace Worker::take_chunks -> usize with 1`,
  `worker/inbox.rs`. The replaced body closes no slot and never answers 0, so the loop goes on to a claim, a failed
  clock read or the seek's bound of store time, and the clock of the in-memory store stands.
- The loop of `Worker::take` over the sources: `127:35: replace + with *`, `worker/inbox.rs`. The index stays 0.

Outside the 66, on lines of the spool that landed after `c68eefe9b67e`, 3: 1 in `not_as_written` and 2 in `walk`.

- `1990:23: replace - with / in not_as_written`. Behind a run of zero frames `at` becomes a quotient in the place of the
  frame's start, so the `while` reads the same run again. Under the bound of 20 seconds three cases stood at it, among
  them `a_run_of_zero_frames_is_read_in_pieces_up_to_the_next_frame_that_holds_a_byte`.
- `1870:16: replace < with <= in walk` and `1870:16: replace < with == in walk`, on a line that issue 587 brought. The
  `while` of `walk` goes on where `next` equals `end`: the piece is then empty and equals the blank one, the seek behind
  it finds no data, and `next` comes back to `end`. With `==` the loop is entered only where the range behind the
  admitted frames holds no whole frame. The case
  `a_first_open_makes_no_positioned_call_at_the_end_of_the_admitted_frames`, run alone, fails under each laid by hand.

**What the two runs read for these rows.** In the run at `6dd26c4e0` the first failure ended a mutant's cases
(`--max-fail=1:immediate`), but for 73 mutants of `tod-core` and the spool, so a mutant that fails one case and hangs in
another reads caught. The run at `3af01ab34` has that form for every mutant and bounds the test threads at 8
(`--test-threads=8`). Of the 28 it reads 11 at the tool's bound and 17 as caught:

- In `tod-core` and the spool, where the bound was 401 s, 2 of 12 reach it: `1613:20` and `2646:46`. The host's memory
  limit of 48 GiB ended `439:23` of `records/form.rs` and `1823:14`, which read caught by no assertion. A case fails
  under each of the other 8: `338:9`, `341:75`, `1236:70`, `1613:41` with `>`, `2084:31`, `2084:44`, `2655:5` and
  `2659:5`.
- In `tod-kernel`, where the bound was 60 s, 9 of 16 reach it with no failed case: `84:9`, `87:21` with `>=` and
  `87:25` in `Taking::take`, `430:35` with `>` in `visit_rows`, `215:35` with `==` and with `>` in `restart_alerts`,
  `576:40` with `>` in `completion_of`, and `235:35` with `==` and with `>` in `Kernel::walk`. The memory limit ended
  `235:35` with `==` in the run at `6dd26c4e0`.
- The other 7 of `tod-kernel` read caught, each by the landed case that failed first. The cases of `tasks::tests` are
  library tests, and the others stand in the targets `acceptance_p2`, `acceptance_p5_loop` and `acceptance_p8_alerts`:
  - `321:37` in `scope_chain`: `acceptance::p8::paused_chain_binds_no_new_task`.
  - `87:21` with `==` in `Taking::take`: `acceptance::p2::a_contended_commit_behind_a_committed_chunk`.
  - `430:35` with `==` in `visit_rows` and `576:40` with `==` in `completion_of`:
    `tasks::tests::a_walk_over_a_page_that_repeats_returns_unavailable`.
  - `602:26` in `completion_of`:
    `tasks::tests::one_page_stops_at_the_bound_and_the_read_to_the_end_finds_the_match`.
  - `45:9` in `Worker::take_chunks`:
    `acceptance::p5::a_page_with_a_run_out_task_s_goal_event_ends_the_read_on_and_the_pass_claims`.
  - `127:35` in `Worker::take`:
    `acceptance::p5::a_later_round_s_take_ends_its_read_on_at_a_pending_task_s_goal_event`.

Of the 3 outside the 66, the run at `3af01ab34` reads both of `walk` at the bound of 401 s and `1990:23` as caught, by
the memory limit. The run at `6dd26c4e0` reads `1990:23` at the bound. With no bound on the test threads it reads both
of `walk` as caught by the case that their row names.

**The rows that no longer stand.** None: each of the 66 changes stands in the tool's list at `aa7b66c22`. Two lines
changed their text since the run's commit, both by `18ac56c09`, with the changed expression as it was: the guard of
`begin`, with three rows, and the comparison of `Gate::drop`, with one. The four rows of `check_quiescent` stand in
`quiescent`, which `cca86c3ac` split off, and the tool lists them under that name.

**What the tool generates no mutant for.** The joins of `CONNECTION_FLAGS` in the spool are calls of `union`, and the
tool changes operators, so the constant has no mutant where the `|` of `connect` has two. For a debug text the tool
replaces the whole body and changes no single field, so the cases of the three debug texts compare the whole text.

This entry ends one sentence of `311-the-spool-s-open-admits-a-standing-file-by-its-type-its-owne.md`, on the count
alone: "Sixteen unit cases stand in `crates/tod-intake-spool/src/tests/admission.rs`." With the case of `repair` above,
seventeen stand there.
