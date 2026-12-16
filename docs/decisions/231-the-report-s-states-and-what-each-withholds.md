# The report's states and what each withholds
Area: Eval rig

Ticket 231 is ticket 3 of the specification of the eval and replay rig in its first form (#212), units U6 and
U7. It fills `crates/tod-sim/src/eval/report.rs` with the score, the baselines, the set's validity, the
design, the change, the report's value and its function, and `crates/tod-sim/src/eval/render.rs` with the
report's text, and this entry records the specification's decisions D8 to D11, D13 to D16 and its form F4 as
the code holds them. Every state below is computed when a report is made, from the set, the design and the
outcomes of the five arms; no state is kept on a case, on a set or from one report to the next.

- **The pass rule (D8).** `report::passes(label, verdict)` holds where the stated verdict equals the contract's
  word for the label (`distinct` to `new`, `duplicate` to `repeat`, `quiet` to `quiet`), which
  `report::expected` gives. An absent verdict fails every label, so a do-nothing run fails a `quiet` case: a
  run that judged the case and held back states `quiet`, which is its act.
- **The five arms (D9).** `current` and `candidate` are the two versions handed in, and `do-nothing` is
  `version::DoNothing` behind the seam; each runs once on each replayable case under `Reset` through
  `replay::replay`, the rig's one call site of a version's run. `reference` and `replay` are functions of the
  case inside the report's function: the reference is the label's word and the replay is the recorded
  verdict, so neither a label nor a recording passes through the seam. A case with an expired input is
  counted as unreplayable in its split and reaches no version, and every row that stands for a split counts over
  one denominator, its replayable cases. Each suite stands in the order of its ids' bytes, since `CaseSet` holds
  its cases in that order whatever order they were handed over in: the order is the set's invariant, and the
  report's code holds no order of its own. Each version runs as the caller hands it in, and `Reset` is the
  memory condition each attempt receives: the report resets no state a version holds. A difference between the
  two versions' rows reads as the effect of the one recorded field where the caller starts both versions in
  equal conditions and gives them no shared mutable state that moves a verdict; neither `report::report` nor
  `report::assemble` can observe either condition.
- **A changed input is a refusal, and no state of a report.** `report::report` calls `replay::check`, the check
  of every pin that the directory replay calls, before any version runs. A changed input ends the call with
  `report::Refused`, which holds the first changed input's address in id order alone: the changed case may
  stand in a reserved split, so the refusal names no case. No report value exists for such a set, and no
  version has run. The refusal keeps its derived `Debug` form and has no `Display`. Since the pin check is a
  pure function of the case, every replay after that check answers replayable or unreplayable, and the report's
  function holds a refused answer of a replay as unreachable.
- **The assembler.** `report::assemble` is one pure function of the set, the design and, for each case in the
  set's order, the verdicts of the five arms (`report::Outcomes`, in the order of `report::ARMS`) or `None` for
  an unreplayable case. It applies the pass rule itself. The report's function builds the design and the
  outcomes of all five arms from the set and scores them with the private scoring that the assembler calls;
  it holds no stop on a baseline breach. Tests reach the two breaches by handing the assembler outcomes of
  their own, since no set's content reaches a breach under D8's rule. The assembler checks a caller's input in
  this order and panics at the first fault: the count of the outcomes against the set's cases; each case's
  pin, where a changed input panics with its address alone ahead of every other fault of the loop; each
  entry's presence against its case's pin (`Some` for a replayable case and `None` for an unreplayable one)
  and each present entry's replay verdict against the case's recording; the design's `scorer`, `attempts` and
  `resamples` against the rig's constants; and the design's `cases` against the set's digest. The checks bind
  the outcomes to the set's pins and recordings; the verdicts of the current, the candidate, the do-nothing
  row and the reference stay the caller's.
- **The two breaches (D9, F4).** A set is invalid where, over every replayable case of every split, the
  do-nothing row passes a case (`do-nothing-passed`) or the reference fails one (`reference-failed`), and valid
  otherwise. An invalid report keeps the design, the thresholds, the two versions' fields, the change, the
  holdouts, one `invalid` line for each kind and split whose count is 1 or more (in the order of the kinds and
  then of the splits), each split's `split` line with its two counts alone, and the rows of the three
  baselines whose interval exists. It
  withholds every figure of a version: no row of `current` or `candidate`, no `paired` line, no list, no
  reading and no `usable` word. A breach line names no case.
- **What `valid=yes` says (D9).** Under D8's rule no set's content reaches a breach: the do-nothing version
  states no verdict, and the reference states the label's word. So `valid=yes` says that the scorer held, and
  nothing about a set's labels, its recordings or its versions.
- **The mark and its two causes (F4).** A split of a valid set is marked where it has no replayable case, or
  where the replay's rate lies inside the current's or the candidate's interval, by `interval::inside`, closed
  at both ends. The mark is judged whatever the change. A replay whose passes on a split equal a version's
  passes lies inside that version's interval at every seed. An absent interval counts as inside under D11, and
  at one attempt a case a split's intervals exist for 1 to 1,000,000 replayable cases (`interval::MOST_RUNS`),
  so a split with more replayable cases is marked and has no row; the count is over replayable cases, and the
  set stays valid.
- **The reading by precedence (F4).** A split's reading is the first that applies: `no-controlled-comparison`
  where the change is none or several; `not-usable` where the split is marked; `differs` where the two
  versions' intervals share no point, by `interval::differ`; `not-different` otherwise. The reading is never
  taken from the two point rates or from the wins and losses. A marked split keeps its rows whose interval
  exists and, in a valid set under one changed field, its paired line and, for `dev`, its lists; it states
  neither a difference nor a threshold reading.
- **`usable` (F4).** The first line of a valid set reads `usable=no` where any split is marked, whatever the
  change and whatever the readings, and `usable=yes` otherwise.
- **The threshold reading (D11).** The design holds at most one threshold a split, in whole parts per million,
  as `[Option<u32>; 3]` in the order `dev`, `holdout`, `probe`. A row of `current` or `candidate` reads
  `threshold=met` where its lower end reaches the threshold and `threshold=not-met` otherwise, and only where
  the design holds a threshold for the split and the split is unmarked.
- **The design (D13).** `report::Design` holds the six fields of the evaluation and the three design fields of
  each version. The report's function writes it in place: `cases` is the set's digest (F1), `scorer` is
  `report::SCORER` (`label-map/1`), `attempts` is `report::ATTEMPTS` (1), `resamples` is
  `interval::RESAMPLES` (999), and `seed`, `thresholds` and the two versions' fields are the ones handed in.
  The design has no public maker: a test that hands the assembler outcomes of its own writes the fields itself
  with the same public constants.
- **The seed (D10).** The seed is a field of the design, set before the report is computed. Every interval of
  the report is the suite interval of its row at that seed as it stands, and each reading holds at that seed
  alone. A caller computes a report once at its seed and does not compute it again at another seed to change a
  reading.
- **The derived change (D13).** The change is derived from the two versions' `prompt`, `rule` and `model`,
  where an absent field and an empty one are one value: none, one field with both values, or several. The
  scoring writes an empty field of either version as an absent one before it compares them, so the report's
  design holds one value for the two. The
  comparison destructures both `version::Design` values by field name, as `InMemoryModelAccess::call`
  destructures a request, so a field added to the design fails the build until it is compared. The change
  reads the designs alone and no outcome. Under none or several the report states no difference in any
  place: every split of a valid set reads `no-controlled-comparison`, no `change`, `paired`, `recovered` or
  `regressed` line stands, and the value holds no paired counts and no lists, so an unrecorded change cannot
  yield a stated result. The rows, the mark and `usable` stand as they would under one changed field. The
  names of several changed fields stand on no line; the two `version` lines show both designs whole.
- **The pairs and the lists (D11).** Under one changed field in a valid set each split holds the paired counts
  of the two versions (`interval::pairs` over their suites in id order): wins, losses and the count of pairs.
  Behind the `paired` line of `dev` alone stand its `recovered` and then its `regressed` lines, each in id
  order, with the label's word and the word each version stated, empty for no verdict. `report::Dev` holds
  the two lists as `lists`, which is `Some` exactly where its tally's paired counts are, so a report that
  withholds the pairs holds no empty list in their place.
- **The parts of `holdout` and `probe` hold counts alone (D14, R11).** Case names exist only in the part of the
  value that belongs to `dev`, `report::Dev`, whose lists name its cases. The parts of `holdout` and `probe`
  are `report::Tally`, which holds the counts, the rows, the reading and the paired counts, so neither the
  text nor the value's debug form of a report that `report::assemble` made can hold the id of a reserved case
  from the set's cases. The `version` lines and the `change` line print the two versions' `prompt`, `rule`
  and `model` as the versions state them. A case id and an input's address share an alphabet (F1). The
  `recovered` and `regressed` lists leave out a `dev` case whose id equals an input address of a reserved case
  of the set, and that case's pairs still count in the paired counts; a `dev` id that equals the address of a
  `dev` case's input stands on its line. The fields of `eval::report::Report` are private to the rig's `eval` module: code
  outside it obtains a report only from the report's function or the assembler and reads each part through
  an accessor that returns a copy or a shared reference, so no caller changes a part of a report the rig
  made. Apart from a `dev` id that spells the address of a `dev` case's input and the versions' own fields, no
  part holds an input's address,
  and a project's name stands in a report only inside the id of a `dev` case or in the versions' fields.
- **The projects (D15).** A project with a `holdout` case and no `dev` case is held out whole, judged over the
  whole set, replayable or not. The `holdouts` line counts the projects held out whole, the `holdout` cases of
  such projects and the `holdout` cases of projects that hold a `dev` case. `probe` cases stand outside the
  partition, and no line prints a project's name.
- **The fixed order of the lines (F4).** `render::text` writes one `key=value` line a record, in F4's order: the
  summary (`report`, `design`, each `threshold` line in split order, the `version` line of `current` and then
  of `candidate`, the `change` line under one changed field, `holdouts`, the `invalid` lines of an invalid set,
  and each split's `paired` line with the lists of `dev` behind its own), and then each split's `split` line
  followed by its rows in the order `current`, `candidate`, `do-nothing`, `reference`, `replay`. Splits stand in
  the order `dev`, `holdout`, `probe` in both passes, each where the set holds a case of it, and a row stands
  only where its interval exists, so a `split` line can stand with fewer than five rows. Each line ends in one
  line feed, the last too. A text value passes through the escape of
  `escape` in `crates/tod/src/render.rs`, written again in the rig's `render.rs`, since the rig cannot name the
  package `tod`, whose tests depend on the rig. The escape keeps a byte from `0x21` to `0x7e` other than a
  backslash and writes every other byte as `\x` and two lowercase hex digits. The `scorer`, `prompt`, `rule`
  and `model` values and the `change` line's three values pass through it; every other value is a count, a
  bound, a hex digest, a fixed word or a case id, whose bytes it keeps, so every value of every line meets its
  byte rule. An absent field is an empty value, and a bound renders as six
  decimal places of its parts per million.
- **The fixture's inputs (D16).** The test file builds T9-1's forty cases and fixes their input bytes. The
  finding of a `duplicate` or a `distinct` case `<project>-<nn>` is the text `<project> finding <nn>`; the
  first input of a `quiet` case is the empty bytes; the second input of every case holds the findings of the
  `duplicate` cases of its project and split, joined by line feeds with none behind the last. So
  `match-known` is right on all forty cases and `ignore-known` on 10 of 20 in each split, each `duplicate` and
  `distinct` case has a finding of its own, and a version can tell `alder-11` by its first input alone. The
  scripted versions state no `prompt` and no `model`, so both `version` lines of the T9 report carry empty
  values for both. No version of this ticket calls a model.
- **Counts.** A tally's counts and a row's passes are `usize`; the paired counts are the `u64` counts of
  `interval::pairs`, and a rate meets the interval module's `u64` counts at `interval::inside`.
- **Courses not taken.** The refusal names no case id, where the directory replay's refusal names its entry,
  since the changed case may stand in a reserved split and no reader of a report repairs a set. The report
  holds no stop ahead of the two versions on a baseline breach: no version of this increment spends or
  writes, and a stop would leave the breach with no way for a set to reach it. The lists are built for `dev`
  alone and never for a reserved split, so no value of a reserved split holds a name even for a moment. The
  assembler panics on a changed input where the report's function returns `report::Refused`: Scope item 4 of
  the ticket has the assembler return the report value, and a caller whose outcomes come from replays meets
  the pin check's refusal before it holds any outcome, so a changed input reaches the assembler only by its
  caller's fault.
