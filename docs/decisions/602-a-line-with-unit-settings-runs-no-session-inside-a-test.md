# A line with unit settings runs no session inside a test
Area: Sessions

Ticket 602. *Unit settings* are the options `--wrap`, `--hide`, `--cover` and `--show` of `tod peer`. They are *whole*
with at least one `--wrap`, one `--hide`, one `--cover` and any count of `--show`. *Inside a test* means that the peer's
environment holds `TOD_SESSION_TEST_NO_UNIT` at `1`. Before this ticket the peer inside a test hosted the link itself
for a line with unit settings as for one with none, and wrote nothing about it. The variable now sets no unit aside: a
line with unit settings is served by a unit or refused.

**The ruling.** The decision panel read the form twice on 28 December 2026 and passed it both times, two of two seats.
As built at `c51a06e0f305` it passed with the default on each of three named points:

- *The line form that moves.* Outside a test the one line form that moves is `--inputs` with no unit settings, from the
  usage text and the status 2 to the landed line and the status 1, and the service's launch never writes that form.
- *The hosting.* Behind the two refusals each line form that parsed at the base reaches the hosting it reached there.
- *The one-word spelling.* An option spelled as one word, such as `--wrap=/w`, ends the option loop and is read as a
  pair, as landed, which is a stated limit.

Behind the fix of round 1 of the review panel the form passed again, at `68488e1a9783`: one token of the usage text
names the existing requirement of an absolute program path, one doc line joined, and six sentences joined the list of
narrowed sentences below, each standing once in its source.

Both rulings leave the rest to its own gates: the cases' results and the planted wrong builds were the builder's and the
probe's, and the review rounds, the probe's cases and the bench host's measures answer to their own steps. A production
line changed behind `68488e1a9783` returns to the panel.

**What the peer does with a line that parsed.**

| Unit settings | `--inputs` | Inside a test | Outside a test |
|---|---|---|---|
| whole | with or without | refused: `tod peer: no session with unit settings runs inside a test` | the session runs in a unit, as before |
| none | with | the triage course, the link started by the peer itself | refused: `tod peer: no session runs outside a test` |
| none | without | the plain course, the link started by the peer itself, as before | the same refusal behind the wake context, as before |

**The two refusals of `peer::host::run`.** Each is the first act of the peer's run, behind the parser. The peer reads no
inputs file, sends the host no request, binds nothing, starts no link, no unit and no program, writes no file, writes
its one line to standard error and exits with the failed status 1. Each line is a constant: it holds no path, no value
of the environment and no word of the refused line.

- *Unit settings inside a test.* The line tells its reader that the peer's environment holds the test variable beside a
  line that asks for a unit, and one of the two has to go. It reaches a caller that starts `tod peer` itself with the
  variable set, such as a case or a hand at a shell.
- *`--inputs` with no unit settings outside a test.* The line tells its reader that such a line runs inside a test
  alone. It is the landed line of a peer with no unit settings, given ahead of the first request in place of behind it.
  A line with no option keeps the landed place: the peer asks for its wake context first.

**The hosting follows the unit settings.** `peer::host::run` hands a line with unit settings to `SessionUnit` and to no
other hosting. A line with none gets the link itself where the variable holds `1`, and no hosting elsewhere. Before, the
variable chose the hosting. So a later change that loses the first refusal starts a unit, and never the link alone.

**The parser runs first and reads no variable.** A line with some of the four options that are not whole, with
`--inputs` or without it, reads the usage text and the status 2 under every value of the variable. `--inputs` with none
of the four parses now, and the usage text shows the word outside the unit's group. The usage text also names the
program as `<absolute program path>`, which the parser requires as before.

**The one line form that changes outside a test.** `tod peer <two directories> --inputs <file> ... -- <program>` read the
usage text and the status 2. It reads the landed line and the status 1. It starts nothing in either form. In a build
with no child-process runner, which the default build is, the same line form moves from the usage text to that build's
own line, `tod peer: this build holds no child-process runner`, and the status 1, under every value of the variable.

**What stays.** `main` holds the one read of the variable, and `LinkProcess::start` is the one production line that sets
it. The service's launch reads no variable and writes the unit settings for every session. The runner starts a peer with
the pairs of its launch alone, so a service whose own environment holds the variable still runs each session in its
unit. A build with no child-process runner answers each line that parses with its one landed line.

**The two forms that were weighed.** The cases of a triage session need a session with no unit, and the service's launch
writes unit settings for each session.

1. *The cases leave the unit settings out.* This form is built. A case sets the variable on the launch through the host
   value's function, and the case's stand-in for the service's image takes the four options with their values out before
   it becomes the built peer. A sketch over the draft of ticket 551 counted 26 changed production lines, none of them for
   the cases. The built form has 41, counted as additions and deletions of code lines: 13 in the parser and the usage
   text, 8 in `main`, 9 for the two refusals and 11 for the hosting that follows the unit settings, which the sketch did
   not hold. None is for the cases.
2. *A service inside a test writes no unit settings.* `main` would hand its read to the service's start. The sketch
   counted 47 lines more. A deployment whose service holds the variable would then run every session with no unit, and
   the specification stops a ticket that passes the variable on a production path.

**The sentences this decision narrows.** Each file and each published text keeps its bytes.

- `512-the-peer-stands-outside-the-program-inside-and-no-session-ru.md`, its heading "**No session runs outside a
  test.**" Ticket 545 ended it for a line with unit settings. The two halves are now apart: such a line runs its session
  outside a test alone, and a line with none runs one inside a test alone.
- The same paragraph: "Under it alone the peer hosts a link, and it hands the link the variable as the one pair of its
  environment." Under it the peer hosts a link for a line with no unit settings alone.
- `513-a-session-is-launched-by-its-task-into-two-directories-made.md`: "**The test variable belongs to the caller.** A
  caller that needs `TOD_SESSION_TEST_NO_UNIT` on the peer sets it in the peer's environment." It still does. A caller
  that sets it also leaves the unit settings out of the peer's words, or the peer refuses them.
- `545-a-session-of-a-real-program-runs-in-one-unit-behind-four-con.md`, the row "| the test variable at `1` | #513's
  hosting, whatever unit settings its words hold; no `names` frame is written or expected |". It holds for words with no
  unit settings. With unit settings the peer refuses the line.
- The same table: "| any other value or none, and no unit settings | the fixed line
  `tod peer: no session runs outside a test`, as before |". The line stands. Where the words hold `--inputs` it comes
  ahead of the first request.
- The same file, on the peer that hosts the link from its own image: "That holds under the test variable." It holds
  there for a line with no unit settings.
- `545-one-function-spells-the-unit-and-a-names-frame-opens-a-live.md`: "`main` now hands a `LinkProcess` and what
  `in_test` read to `peer::host::run`, which starts it only where that is `true`." It starts it only where that is
  `true` and the line holds no unit settings.
- `545-the-unit-s-network-namespace-authenticates-the-caller-of-the.md`: "**Under the test variable** nothing changes.
  No unit stands, the listener has no caller check, and the test bypass of
  `512-the-link-s-listener-has-one-path-three-statuses-and-no-calle.md` is its one ground." It holds for `tod link` and
  for a peer's line with no unit settings. A peer's line with unit settings gets no session and no listener there.
- `551-the-launch-hook-the-error-stream-s-setting-and-the-triage-ar.md`, the row "| `--inputs` | the path of the inputs
  file, whose last part is the task's id | at most one, and only beside the unit's settings |". At most one, beside the
  whole of a unit's settings or beside none of them.
- The same file: "It stands among the options `--wrap`, `--hide`, `--cover` and `--show`, in any order, directly behind
  the two directories." It also stands there alone.
- The same file: "A line with the four can also hold `--inputs`." So can a line with none of the four.
- The same file: "The word turns the triage arm on. A line without it runs the plain course as before." Both hold for a
  line that neither refusal above has ended.
- The same file: "A file that is absent, longer or out of its form ends the run ahead of the loop with no request and
  the word `host`." It does so for a line that neither refusal has ended. A refused line's file is not read.
- The same file: "**Every ending of the triage arm with no step leaves its line.**" Each still leaves one line. The two
  refusals leave a fixed line that names no task.
- The same file, on an exit ahead of the wake context: "Under the triage arm the task is known and the line is written."
  It is so for a line that neither refusal has ended.
- `546-a-session-with-no-result-leaves-one-line-with-its-task-and-o.md`: "An exit ahead of the wake context, which knows
  no task and returns `Ended::NoStep`." Each refusal is also an exit ahead of the wake context. It returns
  `Ended::UnitInTest` or `Ended::OutsideTest` and writes its fixed line.
- The same file: "A peer that hosts nothing writes the fixed line
  it wrote before: words out of their form, a launch outside a test, a build with no runner." A line with unit settings
  inside a test is one more, with a line of its own.
- The same file quotes the check of EX-C18 of the companion of #533: "`always`: each is one of the fixed texts (four
  lines of `Unstarted`, two of `Ended`, the usage texts, two documents)." The fixed lines of `Ended` are now three.
- Issue #513: "Where it holds `1` the arm passes the real hosting to the loop. Otherwise it passes none: the peer asks
  the wake context, writes `tod peer: no session runs outside a test` to its standard error behind the reply, hosts
  nothing and exits with the failed status." The first sentence holds for a line with no unit settings. The second holds
  for a line with no option. A line with `--inputs` and no unit settings gets that text ahead of the first request.
- Issue #545: "A peer under the variable hosts as #513's draft does, whatever unit settings its words hold." It does so
  where its words hold none.
- Issue #551: "**The words of `tod peer`** gain the triage arm with the inputs' path, beside the unit's settings of the
  session-unit ticket and the limit word of the link's ticket, a word that holds the policy's output limit." The service
  still writes them so. The parser also takes the inputs' path with no unit settings.
- Issue #551: "A file that is absent, over the bound or unreadable ends the run with no step under the word `host`." It
  does so for a line that neither refusal has ended.

**The cases that change,** none under a judged prefix.

| Case or helper | Change and reason |
|---|---|
| `the_built_peer_hosts_by_the_variable_with_settings_and_nothing_else_where_no_unit_starts`, now `the_built_peer_refuses_a_units_settings_at_1_alone_and_hosts_nothing_where_no_unit_starts` | the row at `1` read a hosted session and reads the refusal; a row at `0` joins |
| the helper `arm_under` of `tests/start/triage_arm.rs` | inside a test the line holds `--inputs` alone, since the peer refuses the unit settings there. The five cases behind it keep every assertion |
| the stand-in `become_tod` of the same file | it takes the four options with their values out of the service's words, for the same reason |
| `the_triage_arm_starts_no_program_outside_a_unit_that_does_not_start_and_ends_with_the_word_unit` | its row at `1` holds no unit settings, by the helper. No line of the case changes |
| `the_word_peer_takes_one_inputs_file_that_a_task_id_names_beside_a_units_settings_alone`, now `the_word_peer_takes_one_inputs_file_that_a_task_id_names_beside_a_whole_unit_or_none_of_it` | the word alone parses; beside each part of a unit it is refused |

The crossing case of ticket 552 is not at this ticket's base. Its sessions run through the same stand-in.

**The limits.**

- *The variable is no credential.* A process that can start `tod peer` can set it and leave the unit settings out. The
  peer then hosts a session with no unit, as before this ticket.
- *An option asks for a unit as two words alone.* `--wrap=/w` is a pair of the program's environment, as before, and
  asks for no unit. So `--wrap=/w --hide=/h --cover=/c` inside a test is hosted with no unit. Behind `--inputs <file>`
  these words read the usage text before. They parse now: inside a test such a line runs the triage course with no unit,
  and outside one it is refused. The service's launch writes each option as two words.
