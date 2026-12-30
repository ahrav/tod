# A scope at its cap

## The state

`tod status` prints the first line below, and with it the `spend` line that holds the same id behind `scope=`:

    alert kind=budget subject=<scope id> onset_ms=<n> recorded=yes
    spend source=<source> scope=<scope id> settled_billionths=<n> reserved_billionths=<n> cap_billionths=<n>

With `source=triage` the scope is the root, whose cap is `TOD_SPEND_CAP`. A line that ends with `project=<owner>/<name>`
is a project's, whose cap is the share in its entry `<owner>/<name>:<share>` of `TOD_PROJECTS`. A call of that scope was
denied: the unit's journal holds `tod peer: task <task id> ended with no result: call-denied`.

Each figure is in billionths of a dollar. Whoever owns the deployment names the new cap. `README.md` says how to read
`<root>`, `<data>`, `<unit>`, *status* and *stop*. *The first procedure* is `a-start-refused-by-the-word-rows.md`.

## Set the name

    data=$(realpath -e "<root>/var/tod/data") && test -d "$data/records" && echo "$data"

Good end: status 0 with the path. Any other end: the path is wrong; correct it and run the command again.

## 1. The stop and the figures

Stop the unit by step 1 of the first procedure. Then read the figures, and write down each `spend` line:

    env -u TOD_FRONT_FOR tod status "$data"

Good end: status 0 with the lines of "The state". Any other end: stop.

- *The new figure* is above the scope's settled and reserved figures together by what its next calls can reserve: each at
  most `TOD_REGION_UNITS` times the higher of `TOD_PRICE_IN` and `TOD_PRICE_OUT` (`crates/tod-model-cli/src/budget.rs`),
  and a session at most 32 calls (`crates/tod/src/triage/course.rs`). A call that was cut can cost all that it reserved.
- *The sum,* for a project alone: add `cap_billionths` of each project's line, with the new figure in the place of this
  project's own, and the settled and the reserved figure of the line `source=triage`. Where the sum is above that line's
  `cap_billionths`, as where the shares were set to sum to the cap, the root needs a new cap too, of the sum or more.

## 2. The word

Where the root is the scope, or where the sum asks for it, say the first line. For a project then say the second:

    tod spend "$data" cap <the root's new cap>
    tod spend "$data" cap <the new share> <owner>/<name>

Good end of each: status 0 with the scope's `spend` line, with the figure behind `cap_billionths=` and `written=yes` at its
end, or `written=no` where that cap stood. Every other end but the row on `outcome` wrote nothing. At any other text, stop.

| Status | Text behind `tod spend: ` | Act |
|---|---|---|
| 3 | `the root is not stopped: another process holds its lease` | Take step 1 again, and say the word again. |
| 2 | none; the line opens with `usage: tod spend ` | Type the figure in digits alone, above 0 and with no leading zero, and the name as `<owner>/<name>`. |
| 1 | `the root holds no project of that name` | Type the name as the `spend` line has it behind `project=`. |
| 1 | `the cap <figure> is below the stored spend with its reserved sum, <both> (...)` | Ask for a figure as step 1 has it, above `<both>`. |
| 1 | `the cap <figure> is below the sum of the stored projects' shares, <sum>` | The root's cap: ask for `<sum>` or more. |
| 1 | `the stored shares and the triage root's spend, <spent>, sum to more than its cap, <cap>` | Raise the root's cap to the sum of step 1, and say the word again. |
| 1 | `the commit's outcome is unknown; tod status shows what stands`, or `standard output failed` | The cap can stand: read it by the command of step 1. Where it does not, say the word again. |

## 3. The settings and the start

Set `TOD_SPEND_CAP` to the root's `cap_billionths`, and the share in the project's entry of `TOD_PROJECTS` to that of its
line, digit for digit, and change nothing else. The deployment's record names what sets the unit's values and what reads
those that its next start receives: stop where it does not. Write both values into the record.

Start the unit by step 7 of the first procedure. A start ends at status 1 where the unit still holds a former value: set
it, and start again. Its line holds `TOD_SPEND_CAP is unset or differs from the stored triage cap, <cap>`,
`the share of <owner>/<name> in TOD_PROJECTS differs from the stored cap, <share>` or, where the share was set and the
root's new cap was not, `the shares sum to more than TOD_SPEND_CAP`. The word itself ended the alert, so its absence is no
sign. Good end: the unit has started healthy, and behind the next session `settled_billionths` stands above the settled
and reserved figures of step 1 together, since a call passed. Read it by `tod status` at the operator's endpoint; the
deployment's record names what calls it. At the alert, take step 1.

**A denied task can rest first.** It is claimed again with no act of yours. One that was claimed 8 times or more behind its
last step rests ahead of its next claim, at most 160 minutes behind its last lease's end (`rest_ms`,
`crates/tod-core/src/verbs.rs`), and `tod status` lists it as `alert kind=restarts subject=<task id>`. Wait for it.

## What the word does not do, and what was measured

It moves no cap of a running service and none of another scope, lowers no spend, takes no project out and sets no value
of the unit. A copy of `<data>` taken ahead of it holds the former cap: say it again where that copy is laid. The cases in
`crates/tod/tests/start/intake_paths.rs` run the word by the built program. No step was played under a unit.
