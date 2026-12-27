# eval::replay states the agent's stored word over a scripted session
Area: Eval rig

Decisions B11 and B27 of the specification in issue 517, for its requirements TR16 and TR17. The function `version` of
`crates/tod/tests/eval.rs` builds `Agent` of `crates/tod/tests/p7/version.rs`, the triage agent's version, at the world
seed 0. `eval::replay` prints one verdict line for each case whose first input is a failure bundle or an empty delivery.

**The version is test code.** `Agent` implements the rig's trait `Version`. Its `design` states the rule `triage-scripted`
and leaves the prompt and the model unset. It writes to neither stream.

**How it reads a case.**

1. It builds a new world of the judged cases, `crates/tod/tests/p7/world.rs`, for each attempt.
2. It gives each input the delivery key `input-<position>`, so two inputs of equal bytes are two deliveries.
3. It types each input by `tod::triage::route::sort`. A bundle goes to the triage source with its finding as the subject, an
   empty delivery to the triage source with no subject, and every other input to the held source, where no worker binds it.
4. It plays the later inputs in their order and then the first. It steps the worker to idle behind each input. It finishes
   an open replay job with the result line `exited 1` and steps to idle again.
5. It reads the first input's word from the confirmed operation of that input's task: the member `verdict` of the stored
   payload, by a JSON reader. A first input at the held source has no word.

`sort` types zero bytes as an empty delivery, and `route` refuses them. So the version builds the arrival itself.

**The script comes from the input alone.** A bundle that names an artifact gets a session that answers `replay` where its
task holds no wait, and `new` behind the wait. Every other input gets a session that answers `new`. Each session posts one
body of 100 bytes ahead of its document. The script reads no label and no recording.

**A bundle whose build admits no replay still gets its word.** The course refuses a `replay` for such a build and ends the
run with no step. The version then moves the store's clock past the lease and hosts a session that answers `new`. The
specification fixes `replay` for a task's first session. This entry adds what the second session answers there. The case
`versioned::a_bundle_whose_build_admits_no_replay_gets_its_word` holds it.

**The memory words.** The version reads no memory byte, so a case gets one word under `reset`, `frozen` and `updating`. A
pass of a memory reading over this version says nothing about an agent that reads memory.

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
| `p10` to `p12` | an empty delivery | `new`, `quiet` | `new`, `new` |

`acceptance::p7::paired::act_and_abstain_are_reported_beside_the_scripted_baseline` replays the 24 cases under the version
and under `Scripted::MatchKnown`. It writes three lines to standard error, each in one write: a line for each version with its
three counts and the interval of `interval::suite` at the seed 0 over one value a pair, and a line that states the scope.

**What the figure says.** The agent passes 12 of 12 pairs and the baseline 6 of 12. The pairs are built from the rule that
they test, over a scripted session and the model stand-in. The figure shows that the path stores its rule's word and that
the rig prints it. It is no grade of triage on a live model. Three pairs of a kind pass or fail together, so the independent
units are nearer four than twelve, and this entry reads neither interval against the other.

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
