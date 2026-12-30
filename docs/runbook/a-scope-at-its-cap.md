# A scope at its cap

## The state

`tod status` prints the first line below, and with it the `spend` line that holds the same id behind `scope=`:

    alert kind=budget subject=<scope id> onset_ms=<n> recorded=yes
    spend source=<source> scope=<scope id> settled_billionths=<n> reserved_billionths=<n> cap_billionths=<n>

A call of that scope was denied. With `source=triage` it is the root, whose cap is `TOD_SPEND_CAP`. A line that ends
with `project=<owner>/<name>` is a project's, whose cap is the share in its entry `<owner>/<name>:<share>` of
`TOD_PROJECTS`. Or a start is refused by a line of step 3: set the name, take step 1, and go on at step 3.
Each figure is in billionths of a dollar. *The owner* is whoever owns the deployment. `README.md` says how to read
`<root>`, `<data>`, `<unit>`, *status* and *stop*. *The first procedure* is `a-start-refused-by-the-word-rows.md`.

## Set the name

    data=$(realpath -e "<root>/var/tod/data") && test -d "$data/records" && echo "$data"

Good end: status 0 with the path. Any other end: the path is wrong; correct it and run the command again.

## 1. The reads, the stop and the figures

**Ahead of the stop** read in the deployment's record what sets the unit's values, what reads those that its next start
receives, and what calls `tod status` at the operator's endpoint. Where it lacks one, stop: nothing is changed yet.
While the unit serves, take the `spend` lines there, tell by the two points below which caps have to move, and have the
owner name each new cap. Then stop the unit by step 1 of the first procedure, and write down each `spend` line of:

    env -u TOD_FRONT_FOR tod status "$data"

Good end: status 0 with the `spend` lines. Any other end: stop. Hold each named cap against these figures too:

- *The new cap* is above the scope's settled and reserved figures together by what its next calls can reserve: a call at
  most `TOD_REGION_UNITS` times the higher of `TOD_PRICE_IN` and `TOD_PRICE_OUT`, and a session makes at most 32 calls.
- *The sum,* for a project alone: add `cap_billionths` of each project's line, the new share in the place of its own,
  and the settled and the reserved figure of the line `source=triage`. Where the sum is above that line's
  `cap_billionths`, the root needs a new cap too, of the sum or more.

## 2. The word

Where the root is the scope, or where the sum asks for it, say the first line. For a project then say the second:

    tod spend "$data" cap <the root's new cap>
    tod spend "$data" cap <the new share> <owner>/<name>

Good end of each: status 0 with the `spend` line of the scope that you meant, the named cap behind `cap_billionths=`,
the cap read last behind `was_billionths=` and `written=yes`, or `written=no` where that cap stood. Write the line down.

| Status | Text behind `tod spend: ` | Act |
|---|---|---|
| 0 | none; the `spend` line has another scope or another cap than the one that was named | That cap stands now. Ahead of step 3 read the figures by the command of step 1, and say the word for that scope with its right cap: the named one or, for a scope that was not meant, the one that you wrote down in step 1. No cap goes below the settled and reserved figures of its scope together, and the root's none below the sum of the shares, so lower a share ahead of the root's cap. A share goes up again by the rule of the sum. Where the right cap is refused, stop. |
| 3 | `the root is not stopped: another process holds its lease` | Take step 1 again, and say the word again. |
| 2 | none; the line opens with `usage: tod spend ` | Type the figure in digits alone, above 0 and with no leading zero, and the name as `<owner>/<name>`. |
| 1 | `the root holds no project of that name` | Type the name as the `spend` line has it behind `project=`. |
| 1 | `the cap <figure> is below the stored spend with its reserved sum, <both> (...)` | Ask the owner for a cap as step 1 has it, above `<both>`. |
| 1 | `the cap <figure> is below the sum of the stored projects' shares, <sum>` | This is the root's cap. Where you meant a share, the name is missing: say the second line. Otherwise ask the owner for `<sum>` or more. |
| 1 | `the shares with this raise and the triage root's spend, <spent>, sum to more than its cap, <cap>` | Hold the share that you typed against the named one. Where it is right, have the owner name a root's cap of the sum of step 1 or more, say the first line with it, and say this word again. |
| 1 | `the store refused the commit, and nothing was written` | No cap moved at this word. A word with the same two figures for another scope, said just ahead of it, can cause this. Read the line `status` of the command of step 1. Where it holds `store_ahead_ms=0`, say the same word once more. At another figure, which is how far the host's clock stands behind the store, or at this line again, stop. |
| 1 | `the commit's outcome is unknown; tod status shows what stands`, or `standard output failed` | The cap can stand: read it by the command of step 1. Where it does not, say the word again. |
| any | any other end | Read the figures by the command of step 1, and stop. Hand them over with the line of each word that wrote. Where a cap moved, the unit starts no more with its former values: the way on is step 3 with the caps that stand, and the way back is the act of the first row. |

## 3. The settings and the start

Where a cap that stands is another than the owner named, take step 2 first. Set `TOD_SPEND_CAP` to the root's
`cap_billionths` and the share in the project's entry of `TOD_PROJECTS` to that of its line, digit for digit and nothing
else, by what step 1 read in the record, and write both down there. Start the unit by step 7 of the first procedure.
With a former value it ends at status 1 with `TOD_SPEND_CAP is unset or differs from the stored triage cap, <cap>`,
`in TOD_PROJECTS differs from the stored cap, <share>` or `the shares sum to more than TOD_SPEND_CAP`: set the new one,
and start again.

Good end: the unit has started healthy, and the scope's next report is written or, by `tod status` at the operator's
endpoint, its `settled_billionths` stands above the settled and reserved figures of step 1 together. The word itself
ended the alert, so its absence is no sign. At the alert, take step 1. A denied task is claimed again with no act of
yours. One that was claimed 8 times or more behind its last step rests first, at most 160 minutes behind its last
lease's end, and `tod status` lists it as `alert kind=restarts subject=<task id>`: wait for it.

## What the word does not do, and what was measured

It moves no cap of a running service, lowers no spend and takes no project out. A copy of `<data>` taken ahead of it
holds the former cap. Cases of `crates/tod/tests/start/intake_paths.rs` run the word. No step was played under a unit.
