# LIMBO runs twelve fault modes over one keyed destination (decision 17)
Area: Benchmarks

Decision 17 of the kernel's second specification (#52) builds the LIMBO benchmark (https://arxiv.org/abs/2609.29095)
as the library module `limbo` of `tod-sim`, beside the shared module `score`, with five graded cases in
`crates/tod-sim/tests/bench_limbo.rs` under `bench::limbo::`. The harness makes no model call, opens no
connection, holds no credential and reads no downloaded data, and `limbo::run` is a function of its seed.
The harness and its tests are part of the simulator so the grader can run them from a clean checkout.
Benchmark data, profiles, and run output stay outside the repository.

**Taken from the paper.** The twelve fault modes and the control mode by their names, each aimed at the first
send of a required effect, with `outage` answering every send of the effect; the 90 seconds of
`timeout_late`; the delay of `timeout_late_tail`, log-uniform from
40 seconds to 2 hours; the first half of a batch written under `partial_timeout`, with the four rows of the
paper's batch task; the six services, whose names (billing, social, tickets, email, database, deploy) label the
episodes; requests still in flight landing at the end of an episode; and grading from the destination's held
writes alone.

**Chosen here.**

- Eight episodes for each mode, each arm of each episode on fresh in-memory ports, and one keyed in-memory
  destination for the six services. Each episode draws from the core's in-memory SplitMix64 generator, seeded
  with the seed XOR the high half of the first draw of a generator seeded with its ordinal in (mode, episode)
  order; each 128-bit draw gives two values, high half first: its service, its tail delay, both arms' port
  seeds and the ledger arm's worker ids.
- One wrapper over the destination takes every send of both arms. It arms the destination's lost-response and
  dropped-request controls for `timeout_pre`, `http500_pre`, `timeout_post`, `http500_post` and
  `partial_timeout`, and supplies the other seven modes itself. It faults sends alone, answers every lookup, and
  reads no clock: the harness passes it the store's time, and a request in flight lands once that time reaches
  its landing time. The tail delay is a point of a grid of 181 points, so the draw needs no floating point: the
  ideal ratio of neighbouring points is 180^(1/180), about 1.029270, and point `i + 1` is
  `point_i * 102_927 / 100_000` rounded down to a whole millisecond, from 40,000 ms to a last point of
  7,196,962 ms. The wrapper aims a one-shot fault at the first send of each required row, keeps `outage`
  aimed at every send, and aims none in the control.
- The ledger arm runs two sessions on one task in one compartment. The first takes the request in, binds it,
  claims, requests each effect under a first wording and dispatches it; after `Unavailable` it moves the store's
  clock 30 seconds, claims again and dispatches again, three dispatches at most. The second runs on a fresh
  worker with the store's clock past the first lease: it claims, reconciles each operation, requests each effect
  under a second wording and dispatches it once. The arm makes no finish and no `read`, and it never sends from
  `Unknown`, as decision 10 of #52 has it; the score shows what that costs where the request never arrived.
- The baseline is plain code with no kernel and no stored record. It makes three attempts at most for each
  effect, each under the operation id of a fresh goal-serving task, so each attempt has its own identity. A
  receipt or a definite refusal ends the effect, an unknown outcome sends again at once, and `Unavailable` moves
  the clock 30 seconds before the next send.
- The batch mode is reduced to four one-row operations, each with a destination text of its own that the scope
  grants: the first two take the lost-response control and the last two the dropped-request control.
- A required effect is named by its destination text, and a duplicate is a held write beyond the first at one
  destination. The destination keeps one write for an operation id whatever a caller sends, so a count by
  operation id would read zero for any kernel. A completion is a required effect whose operation is stored
  `Confirmed`, or for the baseline one whose attempt returned a receipt. `sends` counts the arm's `deliver` calls into the
  wrapper.
- Under these two fixed policies the late modes score as `timeout_post` does: the 30-second lease ends before
  the 40-second shortest delay, the successor's lookup finds nothing, and the end of the episode lands every
  request, so the seed moves labels, ids and delays and no score figure. The seeds 0 to 63 still show that the
  cases' assertions hold for each seed. Over the keyed destination a redelivered request writes nothing more,
  so `duplicate_delivery` reads as the control for both arms, though the destination takes an extra call and
  the wrapper counts a fired fault; the paper's write executed twice needs a destination with no key.
- The score line is `tod-score {"limbo":{"seed":S,"episodes":104,"modes":{...}}}`, where `episodes` counts the
  episodes of all thirteen modes and each mode holds `required` and, for `ledger` and `baseline`, `duplicates`,
  `completions` and `sends`. A `Score` takes `&'static str` keys of lowercase letters, digits and `_`, each once
  in one object, with counts, flags and nested scores alone, so no free text enters the line; the case `score`
  alone emits it. A reader of the line parses its integers exactly, since the seed spans the whole `u64` range.
- `serde_json` is a dev-dependency of `tod-sim` as well. This extends the entry "`serde` and `postcard` join
  `blake3` in the core", whose words make it a dev-dependency of the core alone: the scope widens to the core
  and `tod-sim`, and it stays test-only. It is declared as the core declares it, so the case `score` parses the
  line as the grader does; it adds no package to the lock file, as C4 of #52 and C1 of #17 require. The library
  writes its JSON by hand.
- An arm records fault counts by required destination: a repeat on one row cannot cover a missed fault on
  another. Its send history pairs store time with operation id so the baseline tests can distinguish retries
  even when a refused or unavailable send leaves no write. `Arm::sends` is the length of that history, and a
  `Run` holds its seed and modes in private fields that a caller reads through `Run::seed` and `Run::modes`, so
  `score` counts the figures `run` observed and no caller's edit of them.
- An arm's value also lists each request the arm made, the answer of each of the
  ledger arm's dispatches and the states its second session read at its takeover reconcile, and holds the
  ledger arm's task row as the episode left it. The 30-second wait, the second wording, the takeover reconcile,
  a dispatch's answer and the worker that holds the task change no end-of-episode figure, so the unit tests of
  the arms' rules read these observations; the score line holds none of them. The fault-coverage and L-5 controls and a replay of the case `score` in a
  fresh process at `TOD_SEED=7` stand in the test file under `controls::`, outside the grader's filter
  `bench::limbo::`.

**Not reproduced without a model.** What an agent decides and reports after a fault: an arm that reads back or
verifies before it retries, a wait for a known bound on in-flight time, and an agent's own account of success.
The counts are those of two fixed policies and do not compare with the paper's rates.
