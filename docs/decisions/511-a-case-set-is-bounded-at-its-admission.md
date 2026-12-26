# A case set is bounded at its admission
Area: Eval rig

Ticket 511 is an addition to the eval and replay rig (#212) ahead of the package's acceptance. It bounds a case
set in the one function that makes a `CaseSet`, `CaseSet::new` of `crates/tod-sim/src/eval/case.rs`.

- **What it replaces.** `231-the-report-s-states-and-what-each-withholds.md` says: "The report bounds each split's
  interval and holds no budget for the whole set, and the admission of a set by a whole-set budget is the first
  ticket of the package's next cycle." The first half stands for the report's own code. The budget for the whole
  set now stands at the set's admission, ahead of every report.
- **The refusals.** `CaseSet::new` refuses a set of more than `MOST_CASES` cases as `SetRefusal::Cases`, of more
  than `MOST_INPUTS` inputs over its cases as `SetRefusal::Inputs`, and of more than `MOST_BYTES` bytes over its
  inputs as `SetRefusal::Bytes`. An input with no bytes counts as one input and adds no byte. Each refusal carries
  the total of the set and the bound, as in `Bytes { found: 1073741825, most: 1073741824 }`, so the text of
  `replay::Refusal::Set` shows both. None of the three names a case, by the reason that decision 231 gives for a
  changed input: "the changed case may stand in a reserved split, so the refusal names no case".
- **The order.** The admission judges the cases, then the inputs, then the bytes, and then sorts the cases and
  checks their ids. The count of cases is one read of a length, the other two walk the cases once each, and a set
  past any bound is refused with no sort. The refusal then frees the set it was handed. No row sees where the bounds
  stand against the sort alone. A row sees that they stand ahead of the check of ids.
- **What it completes.** `228-a-recorded-case-is-one-json-file-at-v-1.md` says: "A `CaseSet` holds one or more
  cases and each id once". It now holds at most the three bounds too. Decision 231 says of an interval's bound:
  "so a split with more replayable cases is marked and has no row". No set that `CaseSet::new` admits holds such a
  split, since `MOST_CASES` is `interval::MOST_RUNS` by name and a report runs each case once a version. A constant
  assertion beside `report::ATTEMPTS` fails the build where the cases of a full set times the attempts pass
  `interval::MOST_RUNS`. `interval::suite` keeps its own check.
- **`MOST_CASES` is 1,000,000,** the value of `interval::MOST_RUNS`, so the two move together. A split of more
  replayable cases has no interval. The bound counts every case of the set, the unreplayable ones too, so it also
  refuses a larger set whose splits would each have an interval.
- **`MOST_INPUTS` is 4,000,000 and `MOST_BYTES` is 2^30.** Both are working figures, and three points hold for each.
  - No figure of the code gives it. `Limits` holds a caller's bounds for one case and no figure.
  - `MOST_INPUTS` is four inputs a case at the bound on cases, chosen against the two inputs a case of the report's
    fixture. `MOST_BYTES` is chosen against the report's four pins of a case, one in `replay::check` and one in
    the replay of each of the three versions, each of which clones the bytes of a replayable case.
  - The readings of the first set of labeled cases recorded from runs replace it, by a later decision file.
- **A case holds at least one input,** so a constant assertion fails the build where `MOST_INPUTS` lies below
  `MOST_CASES`. A full set of one input a case is therefore never refused as `Inputs`.
- **What the bound on bytes leaves out.** It counts the bytes of the inputs and no input's address. An address is 64
  bytes of text, so the bound on inputs holds the addresses at 256,000,000 bytes. A case's id and its project are at
  most 64 bytes each, so the bound on cases holds those at 128,000,000. `MOST_BYTES` is no bound on a report's
  memory: `CaseSet::digest` renders each case whole, and a byte of an input can take six in that text.
- **Who is held.** No reader of a set (`report::report`, `report::assemble`, `replay::check`) is reached by a set
  past a bound. `replay::directory` hands the refusal back in `Refusal::Set`.
- **The form.** The admission is one private function, `admit`, over the bounds as a value, so its unit row reaches
  each bound at small figures. `CaseSet::new` hands it one private array, `BOUNDS`, built from the three public
  constants. One row compares the array with the three figures, and one hands `CaseSet::new` a case of 2^30 zeroed
  bytes that no code reads. That row reserves 2^30 bytes twice, one after the other and never both at once. It needs
  the address space, and the commit charge where the host counts one. A host that refuses the reservation aborts the
  test process with no failed assertion. One row hands `CaseSet::new` 1,000,000 and 1,000,001 blank cases, and one
  case of 4,000,000 and of 4,000,001 blank inputs, so a `CaseSet::new` that hands over a bound on cases or inputs
  of one more or one fewer turns it red.
- **What waits.** The case reader takes a file of any size, and `replay::directory` reads every case of the
  directory with no limit ahead of the admission. A figure for one case waits with the readings above.
