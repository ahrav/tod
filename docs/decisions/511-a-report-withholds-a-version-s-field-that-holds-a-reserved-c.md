# A report withholds a version's field that holds a reserved case's id
Area: Eval rig

Ticket 511 is an addition to the eval and replay rig (#212) ahead of the package's acceptance. It changes
`crates/tod-sim/src/eval/report.rs` in three places and pins one reading by a row of
`crates/tod-sim/tests/acceptance_p9_report.rs`. A reserved case is one of the split `holdout` or `probe`. Decision
231 is `231-the-report-s-states-and-what-each-withholds.md`.

- **What it replaces.** Decision 231 says: "The `version` lines and the `change` line print the two versions'
  `prompt`, `rule` and `model` as the versions state them." The rule below replaces that sentence.
- **The rule.** Where a version's `prompt`, `rule` or `model` holds the id of a reserved case of the set as a
  substring, the report holds `report::WITHHELD`, the text `[withheld]`, in place of the whole field: in its
  `report::Design` and, under one changed field, in that version's value of `Change::One`. So neither
  `render::text` nor the derived `Debug` form of `report::Report` shows the field. The whole field goes, since the
  text around an id can tell which case it names.
- **The change comes first.** The change is derived from the fields as stated, and the withholding follows it. Two
  prompts that hold two reserved ids are one changed field. Two withheld values of one changed field need not be
  equal: both print as `[withheld]`, and the `change` line says that the stated values differ.
- **Every state.** The withholding stands in the private `scored`, which `report::report` and `report::assemble`
  share, so it holds in a valid and in an invalid report, under each kind of change, and where a split is marked.
- **What it completes.** Four sentences of decision 231 stand with this rule behind them.
  - "can hold the id of a reserved case from the set's cases", said of a report that `report::assemble` made: the
    versions' fields were the one way left for an id that a version states. The limits below list the other texts
    that can spell one.
  - "the two versions' fields are the ones handed in": each is the one handed in, an empty one as an absent one, or
    `[withheld]`.
  - "the two `version` lines show both designs whole": each field but a withheld one.
  - "An invalid report keeps the design": with the same fields withheld.
- **The limits.** The rule reads a field as the version states it, so an id that another text spells is outside it.
  - A reserved id can be a fixed word or a figure of a line, or a part of the digest.
  - It can be spelled by a field's escape, such as `x5c` for a backslash.
  - The text `[withheld]` spells the ids `withheld`, `with` and `held`.
  - A `dev` case whose own id contains a reserved id stands on the `recovered` and `regressed` lines.
  - `report::Refused` holds an input's address, which can be a reserved case's id.
  - An input's address or a project's name in a version's field stands as stated. A rule for either waits.
  - A version may state `[withheld]` itself, and the report does not tell that from a withheld field.
- **The cost.** Each field is searched once for each reserved case, up to the first id found, and the two values of
  one changed field a second time. So the work is the count of reserved cases times the length of the fields.
  `MOST_CASES` bounds the first and nothing bounds the second. No run has timed it, since only tests make a report
  today. Where a long prompt makes the search slow, a look-up of the field's own substrings in the set's sorted ids
  can take its place.
- **The do-nothing arm is handed in.** `report::report` is one call of the private `report_with`, which takes the
  three versions that run, in the order of `ARMS`, and holds the body that `report::report` held.
  `report::report` hands it `version::DoNothing` as the third. The arm is silent, so no line of a report tells a
  replay of it that was skipped from one that ran. A row hands `report_with` a third version that counts its calls.
- **A threshold is at most 1,000,000 parts per million.** Decision 231 says: "The design holds at most one threshold
  a split". Each is now at most `interval::MILLION`, since no lower end of an interval lies above it and a row under
  a larger threshold would read `not-met` whatever the version did. One private check, `check_thresholds`, panics on
  a larger one, with the split and the figure, as in `the threshold of probe is 1000001 parts`.
- **Where the check stands.** `report_with` calls it behind `replay::check` and ahead of any run, so a set with a
  changed input is still refused as `report::Refused`, whatever the thresholds. A row sees that it stands ahead of
  both versions. No row sees that it stands behind `replay::check`. Decision 231 says: "The assembler checks a
  caller's input in this order". The threshold's check is the last of that order, behind the set's digest. It is a
  panic, as the assembler's other checks are: a threshold is a caller's constant and no content of a set, and
  `report::Refused` keeps its one field.
- **Two rows whose ends touch.** Decision 230 says that touching ends read as not different, and no row of a report
  showed it. A row in `acceptance_p9_report.rs` now hands `report::report` the fixture as recorded at the literal
  seed 0 with two test-side versions. The current is wrong on `alder-03`, `alder-10`, `alder-11` and `alder-16`,
  and reads 0.550000..0.950000. The candidate is wrong on `alder-01` to `alder-14`, and reads 0.100000..0.550000.
  - It is a pinned row in the sense of `230-the-interval-s-arithmetic-its-draw-order-and-its-union.md`. Its two
    intervals pin the generator and the draw order at seed 0 and no rule, so a change of the draw order moves them.
    Its reading is decision 230's rule over the two.
  - New figures alone do not repair it, since the two ends would no longer touch. The search is to be run again.
    Take the pattern of right and wrong on the sixteen `dev` cases that a first input tells apart, with the four
    `quiet` cases as one block. Compute `interval::suite` at the seed for every pattern. Take two patterns where the
    upper end of one is the lower end of the other and the replay's rate, 1 of 20, lies inside neither, so that
    `dev` is unmarked.
  - At seed 0 four pairs of intervals meet that. A program that shares no code with the rig ran the search and
    computed the ends of the pair above.
- **The two named tests stay as they are:** `recursive_inference_finds_more_evidence` and
  `current_fact_used_changed_fact_superseded`. The specification's D18 has the first show a method's claim over
  scripted peers, and it exercises no kernel code. A run through the kernel's model path behind the rig's seam is
  the fourth part of the triage agent's cycle. Ticket 511 names no issue for that part, so this entry names it by
  what it does.
