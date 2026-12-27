# eval::replay states the agent's stored word over a scripted session
Area: Eval rig

Decisions B11 and B27 of the specification in issue 517, for its requirements TR16 and TR17. The function `version` of
`crates/tod/tests/eval.rs` builds `Agent` of `crates/tod/tests/p7/version.rs`, the triage agent's version, at the world
seed 0. `eval::replay` prints one verdict line for each case whose first input is a failure bundle or an empty delivery of
at most 1,048,576 bytes.

**The version is test code.** `Agent` implements the rig's trait `Version`. Its `design` states the rule `triage-scripted`
and leaves the prompt and the model unset. It writes to neither stream.

**How it reads a case.**

1. It builds a new world of the judged cases, `crates/tod/tests/p7/world.rs`, for each attempt.
2. It gives each input the delivery key `input-<position>`, so two inputs of equal bytes are two deliveries.
3. It types each input of at most `ENVELOPE_MAX` bytes, 1,048,576, by `tod::triage::route::sort`. A bundle goes to the
   triage source with its finding as the subject, an empty delivery to the triage source with no subject, and every other
   input to the held source, where no worker binds it. A longer input goes to the held source whatever it types as.
4. It plays the later inputs in their order and then the first. It steps the worker to idle behind each input. It finishes
   an open replay job with the result line `exited 1` and steps to idle again.
5. It reads the first input's word from the confirmed operation of that input's task: the member `verdict` of the stored
   payload, by a JSON reader. A first input at the held source has no word.

`sort` types zero bytes as an empty delivery, and `route` refuses them. So the version builds the arrival itself.

**An input above 1,048,576 bytes is held.** The launch reads a delivery up to that bound, so a run over a longer one would
end with no step. A case whose first input is longer gets no line. A longer later input is judged by no run, so a first
input of the same finding reads `new`. The other cases of the directory keep their lines. In the service the listener's
gate refuses a request that declares a longer body, ahead of the door. The replay runs no gate.
`versioned::an_input_above_the_envelopes_bound_is_held` and
`versioned::a_case_above_the_envelopes_bound_leaves_the_other_lines` hold this at the bound and one byte over it.

**The scratch directory.** Each attempted case makes one directory `p7-<process>-<nanoseconds>-<count>` under
`CARGO_TARGET_TMPDIR`, a path that is fixed when the test binary is compiled. Each submitted run makes its task's two
directories and its `prompt.md` there. The world removes the tree when it drops, and a killed process leaves it. Where that
path refuses the directory, the replay ends with a panic, status 101 and no verdict line.

**The script comes from the input alone.** The version hosts one script for each input, and a session runs only where the
course asks for one: for a bundle whose finding has no confirmed report. A repeat, an empty delivery and a held input run no
session. For a bundle that names an artifact the session answers `replay` where its task holds no wait, and `new` behind the
wait. For every other bundle it answers `new`. Each session that runs posts one body of 100 bytes ahead of its document. The
script reads no label and no recording.

**A bundle whose build admits no replay still gets its word.** The course refuses a `replay` for such a build and ends the
run with no step. The version then moves the store's clock past the lease and hosts a session that answers `new`. Section
2.13 of the specification's companion fixes `replay` for a task's first session. This entry adds what the second session
answers there. The version takes this road where a run of a bundle that names an artifact leaves its task unfinished with no
open wait, and only for a build that the replay command refuses: for an admitted build it fails there.
`versioned::an_admitted_build_whose_run_leaves_no_wait_stops_the_version` holds that. The version writes the command's rule
for a build a second time, so a replay that breaks for an admitted build fails `eval::replay` and the bench.
`versioned::a_bundle_whose_build_admits_no_replay_gets_its_word` holds that a second delivery reads `repeat`, which needs the
confirmed report of the first, that no wait stands and that two sessions ran.
`versioned::the_word_is_the_first_inputs_behind_every_later_input` holds that an admitted build leaves one
`Completed` wait.

**The memory words.** The version reads no memory byte, so a case gets one word under `reset`, `frozen` and `updating`, with
a memory file or without one. A pass of a memory reading over this version says nothing about an agent that reads memory.

**The fixtures.** `crates/tod/tests/eval_cases/` keeps its bytes. Its case `dev-q0` holds zero bytes and gets `quiet`. The
inputs of `dev-d0` and `dev-r0` are texts and no bundles, so they get no line. The new directory
`crates/tod/tests/eval_cases_p7/` holds three cases of invented envelopes and no memory file: `p7-d0` gets `new`, `p7-q0`
gets `quiet`, and `p7-r0` gets `repeat`. The scripted baseline states `new` for the last two.

**The pairs.** `crates/tod/tests/p7/pairs.rs` builds twelve pairs, `p01` to `p12`, each an act case and a hold case of the
split `dev`, from five invented envelopes. There are four kinds of three pairs:

| Pairs | The hold case | The agent's words | The baseline's words |
|---|---|---|---|
| `p01` to `p03` | the same bundle again | `new`, `repeat` | `new`, `repeat` |
| `p04` to `p06` | the same bundle again, with no artifact | `new`, `repeat` | `new`, `repeat` |
| `p07` to `p09` | the same failure under another id and another artifact | `new`, `repeat` | `new`, `new` |
| `p10` to `p12` | an envelope with a `null` body | `new`, `quiet` | `new`, `new` |

The baseline reads zero bytes as `quiet` and an envelope with a `null` body as a finding. So the choice of that envelope
decides three of its six misses.

`acceptance::p7::paired::act_and_abstain_are_reported_beside_the_scripted_baseline` replays the 24 cases under the version
and under `Scripted::MatchKnown`. It writes three lines to standard error, each in one write: a line for each version with its
three counts and the interval of `interval::suite` at the seed 0 over one value a pair, and a line that states the scope.

**What the figure says.** The agent passes 12 of 12 pairs and the baseline 6 of 12. The pairs are built from the rule that
they test, over a scripted session and the model stand-in. The figure shows that the path stores its rule's word and that
the version returns it to the rig. It is no grade of triage on a live model. The three pairs of a kind hold equal inputs and
pass or fail together, so there are at most four independent units. Both printed intervals are too narrow for that, and this
entry reads neither against the other.

**The sentences that this entry ends.** `229-the-wire-of-eval-replay-writes-every-line-to-standard-error.md` keeps its bytes.

- "It calls `run` with the version that the function `version` builds, which `eval::replay` alone calls and which returns
  `DoNothing`; no variable selects the version." `version` now returns the agent's version. The rest of the sentence stands.
- "So `eval::replay` prints no verdict line, and the grader's `eval` and `memory` verbs read it as fail (Q13)." It prints the
  lines above.
- "The triage agent's cycle changes the body of `version` and replaces the wire test that pins the silence of `eval::replay`
  itself, `acceptance::p9::child_runs::eval_replay_ends_zero_with_its_summary_and_no_verdict_line`, whose rows expect 0 judged
  and no verdict line." This is that change. The case is now
  `acceptance::p9::child_runs::eval_replay_ends_zero_with_a_verdict_line_for_each_judged_case`. It keeps its six settings over the
  landed directory, with one line and `judged=1`, and runs the same six over the new one, with three lines and `judged=3`.
- The row of its table "The endings", "every case reads, every pin holds or expires", with status 0. It was written over
  `DoNothing`, which has no step that fails. This version has one at a scratch path that refuses its directory, and the
  replay then ends with status 101.

**A sentence of ticket 523 that a judged case ends.** `523-a-task-makes-one-tool-call-the-replay-of-its-bundle.md` says of a
`quiet` behind a run that failed: "A unit row holds the suppression, and no case holds that both rows stay." The case
`acceptance::p7::replay::a_quiet_behind_a_failed_exit_is_one_suppression_beside_the_settled_wait` now reads the wait
`Completed` at version 2 and its completion event `Handled` beside the one suppression.
