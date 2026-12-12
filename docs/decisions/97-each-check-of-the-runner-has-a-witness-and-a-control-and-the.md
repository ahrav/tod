# Each check of the runner has a witness and a control, and the tests hold each lane to its harness
Area: Formal evidence

The lanes ticket adds four kinds of check: the three lanes, the twelve verdict rules with the status rule and
the refusals, the launcher's answers, and the tests that hold the lane table to the ledger and the launcher. Its
strength step asked of each one a sentence, a run that reaches what the sentence speaks about, and a deliberate
change that the check must reject. Every run below was made on the aarch64 worker with Kani 0.68.0 and CBMC
6.11.0, in scratch copies of the commit `0be1eb7`, each once. The commit that adds this file changes tests
alone, so the runner's code and the launcher are the ones that ran. On the unchanged tree the three bare
commands passed in 32 s, 1 s and 2 s, the full run in 36 s, and the launcher answered 0 for each of the four
Kani rows.

- **A lane's `pass` reaches its rows' cases and turns red under broken code.** Each bare run lists every
  assertion of its harness with the status `SUCCESS` and every cover with `SATISFIED`: 8, 7 and 6. Seven
  one-line changes of the core, each called through the launcher by a row's id, end with status 1 and a `FAIL`
  line that holds the changed clause's message: the four ledger mutants, the `Open` arm without `Cancelled`, a
  finding that takes the task's id, and a successor that returns its own value; `<=` in `passes` lists both of
  its messages, joined by `; `. With the wait's mutant in the tree the row `i6-fencing` still answers 0, the
  full run prints `pass`, `FAIL`, `pass` with status 1, a third harness renamed beside it gives `pass`, `FAIL`,
  `UNRUN` with status 1, and the renamed harness alone gives status 2.
- **The pinned tool's own output reaches each rule of the reader.** Five of the seven stored cases were written
  from the tool's documents; each rule now has a run. Rule 5: the solver ended by SIGKILL during the `kani-i2`
  lane gives `UNRUN CBMC appears to have run out of memory`. Rule 6: a build error and a harness name that
  matches nothing give `UNRUN no complete run, exit 1`; a harness marked to expect a panic gives, on the
  wait's mutant, `VERIFICATION:- SUCCESSFUL (encountered one or more panics as expected)` with exit status 0
  and the summary 1, 0, 1, which the reader holds to `UNRUN no complete run, exit 0`, and on sound code a
  failure with no failed check, `exit 1`. Rule 8: a second harness whose name holds the lane's gives
  `FAIL 2 harnesses matched`. Rule 9: an unsatisfiable cover (`covers 6 of 7`), a removed cover
  (`5 of 5, pinned 6`), an added cover (`8 of 8, pinned 7`), a length bound narrowed to 3 (`7 of 8`) and an
  assumption that excludes every input, where Kani prints ` ** 0 of 6 cover properties satisfied
  (6 unreachable)` beside the success line (`covers 0 of 6`). Rule 10: an assertion behind a condition that
  never holds, in the harness and in a closure of it, and a row's own assertion made dead, each
  `FAIL unreachable assertion` with its message. Rule 11: the bare command of `kani_i2_operation_identity`
  with `--no-unwinding-checks` prints `**** WARNING: Use --unwinding-assertions to obtain sound verification
  results` on standard output beside 8 of 8 covers and the success line, and the runner, given that run by a
  stand-in for `cargo`, prints `FAIL unwinding checks off`. On a harness with no unwind bound the same flag
  prints no warning and changes nothing in the run, so for `kani-i3` and `kani-i6` rule 1 is what keeps the
  flag out. The stored cases of the build error, the two harnesses and the solver's end now hold the worker's
  lines; the other written cases stood in the worker's form already.
- **Rules 1 to 4 refuse before any run.** A flag table in the core's manifest, a top-level `[kani.flags]`
  table and a key behind `package` each give `UNRUN kani table` with the manifest and the line. A flag table
  in another crate's manifest is not read by a prover that starts at the root: under it an unwind bound of 10
  still fails with `unwinding assertion loop 0`, so the two manifests of rule 1 are the ones a flag reaches the
  run through. A pin of `kani 0.69.0`, of `cbmc 6.12.0` and a missing pin give their `UNRUN` lines on all three
  lanes with status 2. The model rows, the link row and an id that begins with a dash answer 2.
- **The tests reject a changed runner.** `cargo mutants` 27.1.0 over the script crate makes 123 mutants, 9 of
  which do not build. Before this step the tests caught 112 and missed 2: a command line of three words whose
  first is not `formal`, or whose second is not `--row`, selected a lane. Of 74 hand-written changes (a rule
  dropped or loosened, a stream or an order changed, the child's directory and environment, the lane table, the
  launcher's lines) the tests caught 69 and missed 5: a manifest that is no regular file, read all the same;
  the core manifest's text passed over; the launcher's `cd` under a caller's `CDPATH`; the launcher's arm for
  the model rows; and the launcher's status capture inside its command substitution. The tests now hold a
  named pipe in a manifest's place to `unreadable`, a tree whose core manifest breaks the rule to its line, a
  call under `CDPATH` to the launcher's own checkout, the model rows to their lane's line, and the two command
  lines to the usage line. After the step `cargo mutants` reports 114 caught and none missed, and 87 of 88
  hand-written changes fail a test. The one left is the status capture: the worker's `sh` is bash, which keeps
  `-e` off inside a command substitution on the left of `||`, so the change shows nothing there. Under dash,
  the `sh` of the prover's image, the changed launcher answers 1 for a `FAIL` line with an empty second line
  where the launcher answers 2, and the test's new case holds that on a host whose `sh` is dash. The launcher's
  eleven answers of its retained test ran under dash as well, plain and with `-e`: 22 of 22 as under bash.
- **A lane judged its harness by a name and a cover count.** Two changes of the harness file printed `pass`: a
  third assumption `ca == cb` in the identity part, under a line that reads `every id` and `2 assumptions`, and
  an assertion weakened beside the wait's ledger mutant. The harness file is PR1a's and the digest record is
  the records ticket's, but the claim is this ticket's line. The test
  `each_lanes_harness_holds_its_rows_assertions_and_the_bounds_its_line_names` now reads the harness file and
  the ledger: a lane's harness stands once, carries no attribute beside the proof attribute and an unwind
  bound, holds as many covers as the lane pins, states its unwind bound and its count of assumptions as
  the lane's bounds text does, and holds each row's assertion message and each row's fixed block of the ledger
  line for line. Ten changes of the harness file fail it, the two above among them, and so does a lane that
  names another lane's harness. The lane's own run still prints `pass` on such a file: that the lane judges
  the ledger's statement rests on this test in the same gate and, from the records ticket on, on the digest
  record.
- **The texts the runner's files never hold** had a search and no check. A test now reads every file under
  `crates/xtask`, `verification` and `.cargo` and fails the proof attribute's text in any of them and
  `cfg(kani)` in a source file of the crate; `reach.py` refuses a copy with the attribute in a string constant
  with status 2, naming the file as a harness that stands in no list.

What a pass still leaves unestablished: everything outside the rows' bounds and assumptions, as "Results of the
four Kani rows" states them; a line of Kani that no control and no stored case holds; a cover whose condition
is changed and stays satisfiable, since the covers' text stands in the statement sheets and no test compares
it; a check that is unreachable in called code, which rule 10 passes by its rule; the run's own version lines
against a second installation, which the worker lacks, so that clause rests on the stand-in; a tool that hangs;
and the launcher under a shell other than bash and dash. Each control is one run. No row's statement, bound,
cover, witness, mutant or pin changed, no contract file, and no line of the runner or the launcher.
