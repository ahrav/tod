# No build that ships holds the test switch of a session
Area: Sessions

Ticket 652. *The variable* is `TOD_SESSION_TEST_NO_UNIT`. *The switch* is what the variable at `1` turns on: `tod link`
passes over its admission, and `tod peer` hosts a link with no unit. *The feature* is `test-no-unit` of the package
`tod`. *A build that ships* is a build without debug assertions.

**The rule.** No build that ships holds the switch. A build without the feature behaves, with the variable at any value,
as the landed binary does with the variable unset: each line and each status is the same to the byte.

**The ruling.** On 29 December 2026 the project's decision panel admitted the form as built at `ff39963c600e`, two seats
of two, on six points:

- *The feature.* `test-no-unit` lists no item, and no feature names it, `default` and `agent` among them. The parameter
  `test` stays in every build and reads a constant `false` without the feature.
- *The refusal of a release build.* The library holds a `compile_error!` under the feature with debug assertions off, and
  a case of `tests/features.rs` pins its text.
- *The conduct without the feature.* The variable changes nothing.
- *The assertions.* All nine below are back, and none is left out.
- *The target `start`.* It keeps the requirement that it had at the base, which holds `agent` and not `test-no-unit`. Its
  cases that need the switch stand under an attribute or a `cfg` of their own. This form stands in the place of what Scope
  items 5 and 6 of the ticket ask for: the feature in the target's requirement, and one line of `start` in `AGENTS.md`
  under both features. The reason: with the feature required, the cases that need no switch would run on no build that
  ships.
- *The peer's module.* Four lines of `crates/tod/src/peer/mod.rs` change by hand.

A change of a production line behind that head returns to the panel. A fix in test lines or in this file does not. At that
head 20 cases of `start` held the attribute. Four of them hold a `cfg` on their rows since, a change of test lines alone.
A comment line in `crates/tod/src/link/run.rs` came behind the head that the panel read and changes no conduct.

**What compiles under the feature.**

| Place | With the feature | Without it |
|---|---|---|
| `in_test` of `src/main.rs` | reads the variable | is `false` |
| `link::run::run` | passes over `admitted` where its parameter `test` holds | runs `admitted` under every parameter |
| `peer::host::run` | refuses unit settings and hosts the link itself where its parameter `test` holds | does neither under every parameter |
| `LinkProcess::start` of `src/peer/mod.rs` | sets the variable on the started link | sets nothing |

Either of `in_test` and the gate in a word's run holds that word's conduct alone. Both stand, so a later caller of a
word's run that passes `true` changes nothing in a build that ships. The gate in each run looks redundant beside
`in_test`; this paragraph is its reason. Where it leaves `link::run::run`, the case
`a_build_without_the_test_switch_ends_the_links_run_at_its_admission_where_test_is_true` turns red, and where it leaves
`peer::host::run`, the case
`a_build_without_the_test_switch_refuses_the_peers_run_ahead_of_its_input_where_test_is_true` does, both in
`tests/link.rs`. The variants of `Ended` and their lines stay in every build.

**What stays in every build.** The three refusals of the variable's name in a line that would reach a session: a wrapper
word in `cli.rs`, a pair of the agent's environment in `session.rs`, and a value of the agent's names in
`serve/agent.rs`. The closed list of environment reads in `tests/serve.rs` and `tests/serve_parts.rs` keeps its entry for
the variable. Those cases read the source text, where the read stands once under the feature's `cfg`.

**What a test that needs the switch does.** Its case names the feature by one `ignore` attribute, or by a `cfg` on each
of its rows that needs the switch where another row needs none, and it builds with debug assertions. No target requires
the feature, so the cases that need no switch go on running on the features of the build that ships.

- The target `start` requires `agent` alone of the two. Each of its 23 cases that needs the switch as a whole shows as
  ignored without the feature: 1 in `tests/start/bodies.rs`, 2 in `crossing.rs`, 6 in `intake_paths.rs`, 1 in
  `members.rs`, 1 in `no_result.rs`, 2 in `peer_loop.rs`, 2 in `session_unit.rs`, 4 in `triage_arm.rs` and 4 in
  `wired.rs`. The other 210 run under `agent`
  alone, the set that a deployment ships. Two cases in `triage_arm.rs` and two in `session_unit.rs` leave out the rows
  that need the switch there. The null-delivery row keeps its unit settings without the switch and runs in both builds.
  The section "Checks" of `AGENTS.md` runs the target on two lines, one for each set of features. A run under `agent`
  alone is a part of the check of `start` and no evidence for the 23 cases that show as ignored there, so the check needs
  both lines.
- The target `link` stays in the default run. Each of its 31 cases that needs the switch shows as ignored without the
  feature: 16 in `tests/link.rs`, 7 in `tests/link/placed.rs` and 8 in `tests/link/terminal_order.rs`. The section
  "Checks" of `AGENTS.md` runs them on a line of its own.
- `a_build_without_the_test_switch_answers_the_variable_at_1_as_it_answers_none` in `tests/link.rs` holds the rule on the
  built binary. It stands in builds without the feature. It runs one line of `tod link` and three of `tod peer`: with no
  option, with an inputs file, and with an inputs file beside a whole unit. In the default run the peer's three lines
  answer by the line of a build with no runner. The line of `AGENTS.md` that builds with `agent` names the target
  `link`, so they reach the runner there. The last one ends at its absent inputs file and starts no unit.
- `a_build_without_the_test_switch_answers_each_value_as_none_beside_unit_settings_too` in the same file holds the rule at
  six values of the variable, `1` among them, and on a line of `tod peer` with unit settings alone.
- `the_test_switch_is_a_feature_of_its_own` in `tests/features.rs` reads Cargo's metadata for `tod`. The feature must
  have an empty list, and neither another feature nor a dependency of `tod` on itself may enable it.
  `no_test_target_requires_the_test_switch` holds that no target requires it.
- `the_librarys_source_holds_the_refusal_of_the_test_switch_without_debug_assertions` in the same file pins the source
  text of the refusal in `src/lib.rs`. It builds no release build: `cargo build --release -p tod --features test-no-unit`
  shows that the text refuses one.

**What was weighed.** The parameter `test` and its arms could stand under the feature too. That form needs two call forms
in `main.rs` for each word, a gated parameter in both forms of `peer::host::run`, and gated variants of `Ended` with
their arms: about 30 lines by reading, against the 14 of this form. Both leave no arm that a `true` reaches in a build
without the feature.

**The sentences this decision ends or narrows.** Each landed file keeps its bytes. "Under the feature" below means in a
build that holds it.

- `512-the-peer-stands-outside-the-program-inside-and-no-session-ru.md`, its heading "**No session runs outside a
  test.**" In a build that ships no session of `tod peer` runs inside one either: the peer there hosts a session in a
  unit alone. A direct start of `tod link` whose parent writes the empty answer still runs with no unit in every build,
  as `545-the-unit-s-network-namespace-authenticates-the-caller-of-the.md` states.
- The same paragraph: "`TOD_SESSION_TEST_NO_UNIT` is on for the value `1` and off for every other value and where it is
  absent." So it is under the feature. In every other build it is off for every value.
- The same paragraph: "`main` reads it once, on one line, and hands the word's run whether it holds `1`." It reads it
  under the feature, and hands `false` in every other build.
- The same paragraph: "It authenticates no caller, and a process that can start `tod link` can set it." In a build that
  ships, setting it changes nothing.
- The same paragraph: "Under it alone the peer hosts a link, and it hands the link the variable as the one pair of its
  environment." Under the feature it does. In every other build the peer hosts a link in a unit alone.
- The same file: "The peer hosts the link from its own image, with an environment of one pair, two fresh pipes and its
  error stream dropped." Under the feature it does.
- The same file, on `main`: "Narrowed: `main` also reads the name `TOD_SESSION_TEST_NO_UNIT`, for the words of a session."
  It reads that name under the feature.
- The same file, on the cases of a refused kill: "They run on aarch64, arm, riscv64, x86 and x86_64 and show as ignored
  elsewhere." They also show as ignored in a build without the feature.
- The same file, on the prompt: "The link reads it once, whole, as UTF-8 text, behind the test variable and ahead of the
  bind, and the program receives the text in `session/prompt`." And on the default action: "So behind the test variable
  and just ahead of the start the link restores the default action, by `tod_host_os::sigchld::restore_default`." In a
  build without the feature each stands behind the peer's empty answer alone.
- The same file, a limit: "No sandbox unit stands. The program runs as the host's user, reads that user's files and
  reaches any network address." Under the test variable that is so under the feature alone.
- `512-the-link-s-listener-has-one-path-three-statuses-and-no-calle.md`: "By the third the listener stands only where
  `TOD_SESSION_TEST_NO_UNIT` holds `1`." The bypass stands under the feature alone. In every other build the listener
  stands only behind the peer's empty answer.
- The same file, its heading "**No caller check, under the test bypass alone.**" and, on the bind: "The function
  `link_listener` holds the call, and the word's run calls it on one line behind the test variable; the case
  `one_bind_call_stands_in_the_workspaces_sources` pins that line." The bypass is the feature's. The case still pins the
  line.
- The same file: "The binary opens the link's listener for the word `link` alone, on `127.0.0.1` alone, at a port the
  system chooses, under the test variable alone." The same holds of it.
- `512-the-front-speaks-the-agent-client-protocol-in-shapes-of-the.md`: "`tod link` itself binds nothing and starts
  nothing without the test variable." In a build without the feature the variable is no ground for either act.
- `513-a-session-is-launched-by-its-task-into-two-directories-made.md`: "**The test variable belongs to the caller.** A
  caller that needs `TOD_SESSION_TEST_NO_UNIT` on the peer sets it in the peer's environment." Such a caller also builds
  the peer with the feature. The launch refuses the name in a pair in every build, as before.
- `513-one-loop-reads-one-frame-at-a-time-and-one-refusal-ends-the.md`, on the read: "It stands now in the function
  `in_test` of `src/main.rs`, which both arms call." The read stands in the function's form under the feature. The other
  form is `false`.
- The same file, in its table: "the link stands beside the program under the test variable, with no sandbox". It does so
  under the feature.
- `513-the-word-peer-stands-behind-the-feature-runner-child-in-one.md`: "The real hosting, `LinkProcess`, hands the link
  the variable at `1` with no read of its own, so the link admits every session that it starts." It hands it under the
  feature.
- The same file: "The gate's command keeps its words, and the guide's sentence on it changes." The guide's command for
  the target `start` under `agent` keeps its words here too. A second command beside it names `agent` and
  `test-no-unit`, for the cases that need the switch.
- The same file: "The gate's two nextest commands for the package `tod` build that binary with two feature sets at one
  path, so they run one after the other in one target directory, never at one time." The guide now holds four feature
  sets for that binary: the default one, `agent` with `test-no-unit`, `test-no-unit` alone and `agent` alone. The reason
  holds for the four.
- `545-a-session-of-a-real-program-runs-in-one-unit-behind-four-con.md`, the row "| the test variable at `1` | #513's
  hosting, whatever unit settings its words hold; no `names` frame is written or expected |". It holds under the feature
  for words with no unit settings. In every other build the variable at `1` reads as the next row, "any other value or
  none".
- The same file, on the peer that hosts the link from its own image: "That holds under the test variable." It holds there
  under the feature.
- The same file: "The link under the test variable reads no such file." In a build without the feature it reads
  `/proc/self/status` under every value.
- The same file: "`main` still reads the variable once." It does so under the feature, and in every other build it reads
  it at no place.
- The same file, on the check inside the unit: "This holds for a wrapper that runs the words it is handed." In a build
  without the feature no wrapper switches the check off by the variable.
- `545-one-function-spells-the-unit-and-a-names-frame-opens-a-live.md`: "`main` now hands a `LinkProcess` and what
  `in_test` read to `peer::host::run`, which starts it only where that is `true`." It starts it under the feature alone.
- `545-the-unit-s-network-namespace-authenticates-the-caller-of-the.md`: "**Under the test variable** nothing changes. No
  unit stands, the listener has no caller check, and the test bypass of
  `512-the-link-s-listener-has-one-path-three-statuses-and-no-calle.md` is its one ground." It holds under the feature.
  In a build that ships the variable leaves the unit and its caller check in place.
- The same file, on a wrapper that starts the link itself: "A wrapper that does not run those words could itself start the
  link with that variable set, which would switch the check off inside the unit." Under the feature it could. In every
  other build the variable switches no check off. Such a wrapper can still write the link's empty answer itself, so it
  stays trusted configuration.
- `602-a-line-with-unit-settings-runs-no-session-inside-a-test.md`: "*Inside a test* means that the peer's environment
  holds `TOD_SESSION_TEST_NO_UNIT` at `1`." It now also means that the build holds the feature.
- The same file, its table "**What the peer does with a line that parsed.**" The three rows read as they did:
  "| whole | with or without | refused: `tod peer: no session with unit settings runs inside a test` | the session runs in a unit, as before |",
  "| none | with | the triage course, the link started by the peer itself | refused: `tod peer: no session runs outside a test` |" and
  "| none | without | the plain course, the link started by the peer itself, as before | the same refusal behind the wake context, as before |".
  In a build without the feature the column "Outside a test" holds under every value of the variable.
- The same file: "A line with none gets the link itself where the variable holds `1`, and no hosting elsewhere." In a
  build without the feature it gets no hosting.
- The same file: "`main` holds the one read of the variable, and `LinkProcess::start` is the one production line that sets
  it." Each stands under the feature.
- The same file, a limit: "A process that can start `tod peer` can set it and leave the unit settings out. The peer then
  hosts a session with no unit, as before this ticket." The limit ends in a build that ships.

Decision files of other tickets also speak of a session under the test variable. What they say of it holds under the
feature.

**The nine assertions.** Earlier changes removed them from cases that the reads of packages 7 and 9 judge. The count is
five assertions of package 7, rows 1 to 5, and four lines of package 9, row 6. Each is back as it stood, in the names of
the tree. Rows 1 to 5 stand in `crates/tod/tests/acceptance_p7.rs`, and row 6 in
`crates/tod-kernel/tests/acceptance_p9_recursion.rs`.

| # | Case | Removed by | What is back |
|---|---|---|---|
| 1 | `acceptance::p7::replay::two_tasks_of_one_finding_leave_one_report` | `1bbcddabb` | the one operation at the report's id belongs to the task that reported |
| 2 | `acceptance::p7::replay::a_kill_at_each_commit_ends_in_the_unkilled_runs_records` | `1bbcddabb` | of the two submits around the kill inside the submit, the first did not reach the sandbox and the second did |
| 3 | the same case | `1bbcddabb` | the unkilled run's outcome equals the one that `unkilled` builds from the drawn values |
| 4 | `launched::a_task_with_a_stored_judgment_and_a_completed_replay_is_launched_with_the_prompt_alone` | `1bbcddabb` | the whole case with its three assertions: the stored judgment by its id and its payload's hash, the replay's exit of 1, and the delivered inputs |
| 5 | `versioned::a_bundle_whose_build_admits_no_replay_gets_its_word` | `8c04a01e2` | one input alone gets the word `new` and leaves no wait |
| 6 | `acceptance::p9::recursive_inference_finds_more_evidence` | `9a741179d` | the cap admits the quote of a call one item past a slice |

In row 3 the tree's `Outcome` holds less than the one the assertion was written for. It names a write by its operation
and a submission by its command, and `Run::outcome` itself compares the events, the report's bytes and the job's id. So
`unkilled` states the task, the wait, the operation, its write and the command.
