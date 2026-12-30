# The comparison prints one table and reads it behind a gate
Area: Eval rig

Ticket 697, the last of the paired comparison of four triage arms (#684). *A part*, *an event* and *the freeze file* are those
of `694-the-frozen-set-of-the-triage-comparison-is-read-whole-or-ref.md`. *A record*, *a pass*, *the reports document*, *the
stronger rule* and the arms *A* to *D* are those of `695-four-arms-answer-one-frozen-event-list-in-one-record-form.md`. The
scores, *a report*, *a suppression*, the export and the marks file are those of
`696-the-judges-export-names-no-arm-and-each-item-takes-one-mark.md`. *R* is the stronger rule, A or B. *X* is the agent arm
that is read against R: D, or C where D ran in neither pass. *A unit* is one defect family of the labels, or the made flake.
*The companion* is `docs/properties/triage-comparison.md` at commit `1237a0799044681028d21ced0600587da7ecea65` of the branch
`tod/tod-1/shape-127`.

**The ruling.** The decision panel read the form as built at commit `3721bd492510` and admitted it on 30 December 2026 at 09:03
UTC with two changes, which the forms below hold:

1. A pair prints only where the gate gives no word.
2. Behind the words `no-ruling` and `rule`, over a held-back part, each figure of a pass of C and of D prints the word
   `kept-back`, on both texts. The rows of A and B stay whole: they rest on the frozen part alone, and a hand can compute them
   ahead of any run.

The reason: a comparison whose figures can be read ahead of the ruling on its bar keeps nothing back.

**The rule.** One inputs file holds the values that the decision panel ruled. The program reads it beside the freeze file that
holds its hash. It sums each arm's review minutes by unit, counts the sign patterns of the units' differences exactly, and
prints one table. It prints a reading of each pass of X and one of the run only where every condition of the gate holds. No
value of a made inputs file in the cases is a proposal for the run's. The run's inputs file, its freeze file, its marks and its
holdout stand outside this repository.

## The inputs file

`table::Inputs::read` takes the part and the file's bytes: one JSON object, closed at `v` 1. It reads the file beside a part that
has a freeze file, so beside a holdout part alone.

| Member | Value |
|---|---|
| `v` | 1 |
| `ruling` | the text that names the question put to the panel, 1 to 512 bytes, or `null`; the member is always written |
| `critical` | the severities that count as critical; the list holds `s1` |
| `deadline_ms` | the deadline of a defect's time |
| `budget_billionths` | the cap of each pass of C and of D |
| `rule` | `A` or `B`: R as its decision file states it |
| `minutes` | `useful`, `supported`, `unsupported`, `redundant`, `false` and `missed`: whole minutes, each at most 65,535 |
| `bar` | `ratio_per_mille`, from 1 to 1,000, and `on_miss`, which is `rule-wins` or `not-conclusive` |

| Word | The rule that fails |
|---|---|
| `frozen` | the part has a freeze file, and its `inputs` is the content hash of the file's bytes; judged ahead of every other rule |
| `inputs` | the bytes read as the form, with no other member and no unknown word, and each number is a whole one that its member's type holds: `v`, `deadline_ms` and `budget_billionths` from 0 to 2^64 - 1, and the ratio and each constant from 0 to 65,535 |
| `version`, `ruling`, `critical`, `ratio` | the member's rule above, for a value that the form admits: a `v` of 2 reads `version`, a ratio of 1,001 reads `ratio`, and a ratio of 65,536 reads `inputs` |
| `missed` | `missed` is at least `unsupported` plus seven times `redundant` |
| `supported` | `supported` is at most `useful` |
| `useful` | `useful` is at most `unsupported` |

The place of `inputs` is the JSON library's line and column, and that of every other word is the text `inputs`. The derived reader
takes the two spellings that the entry of ticket 694 names for its files, an array in an object's place and a word written as an
object, and neither changes a value.

The last three rules keep silence on a defect at least as dear as any answers to it, for an arm that reports an exact key once
at most and a family of at most 8 events that are not made. The member `rule` decides no reading: `table::Run::new` computes R
from the development part.

The `ruling` text of a run also holds 32 random hexadecimal digits that stay outside this repository, since every other value of
that file is public and the reading's line prints the file's content hash.

## The review minutes

`table::review_minutes` gives an arm's minutes by unit. A defect that is late or missed costs `missed`, whatever was reported
on it. On a found defect the arm's first report, in the manifest's order, costs `useful` where it states no cause, `supported`
where both families of judges marked its cause supported, and `unsupported` for any other cause. Every later report on it costs
`redundant`, on an event that is `repeat_ok` too. A report on the made flake costs `false`, whatever its cause. The malformed
event stands in no unit and costs nothing. An arm's total is the sum over its units. Where the function is handed no marks, each
first report costs `useful`. `Run::lines` does that for A and B alone, ahead of the marks file, and a rule arm states no cause.

## The paired counts

`paired::Paired::new` takes one whole number a unit: R's minutes less X's, so a number above 0 favours X. It refuses more than
40 units with the word `units` and their count as the place.

| Figure | Value |
|---|---|
| `n`, `k` | the count of units, and of those whose difference is not 0 |
| `sum` | the sum of the differences |
| `low`, `high` | how many of the 2^n subsets of the units, the empty one among them, sum to at most 0, and to at least 0 |
| `lo`, `hi` | the least whole number whose subtraction from every difference leaves `40 * low > 2^n`, and the greatest that leaves `40 * high > 2^n`; the word `none` below 6 units |

The interval lies wholly on X's side where `40 * low <= 2^n`, and wholly on R's where `40 * high <= 2^n`. `lo` can stand above
`hi`, and both are printed as computed. They describe, and the two tests decide. The counts go by a table from each subset sum
to its number of subsets. A walk over every subset of forty units does not end in the default run, and the table over forty
differences of one size does. The table grows with the count of distinct sums, and an end takes one table for each step of a
binary search over the differences' spread. Minutes of the ruled size keep both small. The function takes each difference as a
whole number of 32 bits, so no sum of forty of them overflows, also behind the subtraction of an end. A run whose two arms stand
further apart on one unit is refused with `overflow` at the place `minutes`; that takes more than 32,000 reports or defects of
one family. No rule bounds the table's size: forty differences near the bounds of 32 bits with no two equal sums would fill the
memory. The ratio clause, `ratio_holds`, is true where R's total is above 0 and 1,000 times X's total is at most
`ratio_per_mille` times R's.

## The gate and the readings

**The gate.** `table::gate` gives the first word whose condition fails, in this order: `dev-part` where the part is not the
holdout part, `no-ruling` where the inputs file's `ruling` is `null` or no inputs file is handed over, `rule` where its `rule` is
not R, and `no-arm` where no pass of C or of D ran. The output then ends with the bare line `none <word>`, which is no JSON, in the
reading's place. Behind `no-ruling` and `rule` a reader still sees the part's line, the whole rows of A and B, which passes of C
and D ran, the budget on the second text, and the word itself. Behind `no-arm` no pass of C or of D has a figure to keep back.
The case `a_pass_reads_by_the_first_rule_that_matches` compares both texts whole behind each of the three words, and the row of
the word `rule` runs a pass too. `Run` reads its inputs file beside a freeze file, so no run is made over a development part.

**A pass** reads by the first line that holds. "B wins" says that R wins, whichever letter R has; the reading's line names it.

| The pass of X | Reading | Reason |
|---|---|---|
| its root holds the note of a budget alert | not conclusive | `cap` |
| it left a critical defect late or missed that R found | B wins under `rule-wins`, else not conclusive | `critical-miss` |
| it found fewer defects than R | the same two | `recall` |
| `k` is below 6 | not conclusive | `few-units` |
| the interval lies wholly on R's side | B wins | `interval` |
| the interval lies wholly on neither side | not conclusive | `no-side` |
| the ratio clause fails | not conclusive | `bar-missed` |
| X is D | D wins | `bar` |
| X is C | not conclusive | `not-run` |

The companion lists the last four in another order. In both lists a line rests on the lines above it, and both give every pass
the same reading.

**The run** reads "D wins" or "B wins" with the reason `both` where both passes of X read it, by whatever reasons. Two passes that
read "not conclusive" with one reason give the run that reading and that reason. Any other two give "not conclusive" with
`passes-differ`. Where one pass of X did not run, the run reads "not conclusive" with `not-run`.

`not-run` always says that a planned run is missing. As a pass's reason, or the run's with two passes of one reason, it says that
D is missing. In a pass's place it stands bare and says that this pass is missing.

## The table

`table::Run::new` takes the development part, the part, the bytes of its inputs file and the passes C1, C2, D1 and D2, each a
record list with its root, or nothing for a pass that did not run. It reads the inputs file beside the part itself, so it refuses
with the words of that file, and it refuses a first part that is no development part with the word `part`. It computes R and the
records of A and B itself. Its caller answers for three things: that the first part is the development part that the part was read
beside, that no member of either part changed since its read, and that the passes stand in that order, each from a run of its own.
`Run::export` gives the judges' export over all of them, and `Run::lines` reads a marks file against that same export, where one
stands, and gives two texts. It refuses with a word of the marks file, with `records`, `overflow` or `one-id` as ticket 696
states them, or, in a run whose gate gives no word, with `overflow` for two arms too far apart or with `units`. It then gives no
text.

Each line of both texts is one JSON object with no white space between its tokens, but for the gate's line. So no line opens with
`tod-measure`, the word by which a cost line states a measure. No line holds a `v`, since no code reads one back: a change of a
line's members is a new entry that names this one. The `public` text holds, in this order:

1. **The part:** `part`, `digest`, `events`, `defects`, `families` and `units`.
2. **A row** for A, for B, and for passes 1 and 2 of C and then of D: `arm`, `pass` (`null` for A and B) and `figures`, which is
   the word `not-run` for a pass that did not run. Behind `no-ruling` and `rule` each member of the `figures` of C and D holds the
   word `kept-back`.
3. **The pair,** once for each pass of X that ran, where the gate gives no word: `arm`, `pass`, `rule` with R's letter, the seven
   figures of the paired counts and `ratio_holds`. No other two arms are paired.
4. **The reading,** or the gate's line: `rule`, `passes` with two places, `run`, the freeze file's `part`, `rubric` and `inputs`,
   `marks`, which is the content hash of the marks file, and `words`. A place holds a pass's reading and its reason as a list of
   two texts, or the word `not-run`. `run` is such a list. `words` is this text on every such line, also where a place holds
   `not-run`: "two passes of the agent arm, on planted defects of one simulation, through a host wrapper, under the release
   prompt, which names neither added member, with labels and marks by model seats and review minutes as a stand-in for a
   person's time; the reading admits a later ticket alone".

| Member of a row's `figures` | Value |
|---|---|
| `defects`, `found`, `late`, `missed` | the part's defects, and those of each outcome |
| `accepted` | the accepted defects; the word `none` where no marks file stands |
| `critical_misses` | the late or missed defects of a listed severity |
| `useful`, `redundant`, `false` | the reports by score |
| `supported`, `unsupported` | the stated causes that both families marked supported, and every other one, that of a report on the flake among them |
| `minutes` | the arm's total |
| `times`, `p95_ms` | how many defects have a time, and the 95th percentile of those times by the nearest rank, `(95 * times + 99) / 100`; the word `none` with no time |
| `right_ahead`, `right_behind`, `wrong_ahead`, `wrong_behind` | the suppressions by score, ahead of `shift_ms` and behind it; an event at exactly `shift_ms` is behind, and in a part with no `shift_ms` every event is ahead |
| `none` | the bundle events with no line in the pass's document |

**The `private` text** holds one line for each pass of C and of D: `arm`, `pass` and `figures`, which is `not-run` or holds
`spend_billionths` (the cost of the pass's root), `budget_billionths`, `over` (`true`, and only where the spend passes the budget),
`accepted`, and `quotient_billionths`: the spend over the accepted defects, rounded up, or the word `undefined` with none. Behind
`no-ruling` and `rule` each of them but the budget holds the word `kept-back`, and `over` then stands on every line, so its
presence tells nothing. No public text carries these lines.

No figure is summed or averaged over two passes. The owner of the specification ruled on 30 December 2026 that the table is
JSON lines and that these figures of the companion are not printed: the line on the judges, the percentile's rank, its maximum
and its two repeated counts, the counts of `refused` and of `replay`, the two bracket sums of the minutes and the bracket
readings. The kept files give each of them later. The brackets of the companion's limit L9 come from two more calls of the entry,
over a marks file in which every cause item is supported and then over one in which every cause item is unsupported, which is
the host's step.

Where no marks file stands, `lines` gives the part's line, the rows of A and B, and the gate's line where a word fails. The private
text is then empty.

## The entry of a holdout run

The case `comparison::the_entry` of the target `comparison_table` reads the run's files from variables and prints the public
text:

    TOD_COMPARISON_HOLDOUT=<directory> TOD_COMPARISON_FREEZE=<file> ... \
      cargo nextest run --locked -p tod-sim --test comparison_table --no-capture -E 'test(=comparison::the_entry)'

| Variable | Value |
|---|---|
| `TOD_COMPARISON_HOLDOUT`, `TOD_COMPARISON_FREEZE` | the holdout part's root and its freeze file, as in ticket 695 |
| `TOD_COMPARISON_RULED` | the inputs file; `TOD_COMPARISON_INPUTS` is ticket 695's directory of the host's inputs |
| `TOD_COMPARISON_C1`, `TOD_COMPARISON_C2`, `TOD_COMPARISON_D1`, `TOD_COMPARISON_D2` | for each pass, a directory that holds the saved document as `reports.json` and the copy of its root's data directory as `data`, or the word `not-run` |
| `TOD_COMPARISON_EXPORT` | a directory to write into |
| `TOD_COMPARISON_MARKS` | the marks file; absent ahead of the marks |

Each path is absolute and stands, and a path that two variables share is refused by the later one, in the order `HOLDOUT`,
`FREEZE`, `RULED`, `MARKS`, `EXPORT`, `C1`, `C2`, `D1`, `D2`. Links are followed for that comparison. The freeze file, the inputs
file, the marks file and each `reports.json` are regular files, also behind a link; no rule bounds their size. The case does not
judge whose pass a directory holds, so the host answers for that. It refuses the later of two passes whose roots share the id of
an event row, since a copy of a root keeps those ids and a root of its own mints others. Two roots with no event row are not told
apart. With no marks file the case writes the judges' two texts into the export's directory in one run: `export-reports.json` with
the list `reports` and `export-causes.json` with the list `causes`. No file holds both lists, and the one marks file covers both.
With a marks file it writes the private text there, as `costs.jsonl`, and the printed text holds no cost. The export's directory
is the host's own: no seat is shown it, ahead of the marking or behind it. The case refuses a name that another variable holds or
at which a directory stands, ahead of its first write. It writes each text to a new file in that directory and renames the files
once all of them are whole, so a link at a name is replaced and its target keeps its bytes, and a failed write leaves the earlier
files. With none of the nine variables it prints the line of the development part in this repository and `none dev-part`. A name
of the prefix `TOD_COMPARISON_` that is none of the nine fails the case.

A pass's `data` is the copy of a stopped root. The case holds that directory's lock from ahead of the first read of a store until
both stores are closed, and it refuses a store whose log does not fit its main file. So it refuses a root that a service holds. It
cannot tell that the copy was taken behind the pass's end, and the host answers for that.

A refusal names its variable. These fail the case ahead of the first read of a reports document: a variable of the set, but for
`TOD_COMPARISON_MARKS`, that is absent; one that is empty or no absolute path that stands; a path given twice; a freeze, inputs or
marks file that is no regular file; a refused inputs file, one of another hash among them; and a part that is refused beside the
freeze file, one of another digest among them, whose refusal names `TOD_COMPARISON_HOLDOUT by TOD_COMPARISON_FREEZE`. The marks
file's text is judged last, since its items are those of the
export, and a refusal of `Run::lines` names `TOD_COMPARISON_MARKS by TOD_COMPARISON_HOLDOUT`. The pairs come behind the marks and
the gate, so a part of more than 40 units is refused there: the host reads `units` of the part's line ahead of the run.
