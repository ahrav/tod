# The judges' export names no arm, and each item takes one mark of each family
Area: Eval rig

Ticket 696, the third of the paired comparison of four triage arms (#684). *A part* and *an event* are those of
`694-the-frozen-set-of-the-triage-comparison-is-read-whole-or-ref.md`. *A record*, *a pass* and the arms *A* to *D* are those
of `695-four-arms-answer-one-frozen-event-list-in-one-record-form.md`. *A report* is a record whose decision is `new`, and *a
suppression* one whose decision is `repeat` or `quiet`. *An item* is one entry of the export that a judging seat marks. *A
family*, where a mark is meant, is one of the two model families of those seats, `a` and `b`. *The companion* is
`docs/properties/triage-comparison.md` at commit `1237a0799044681028d21ced0600587da7ecea65` of the branch
`tod/tod-1/shape-127`.

**The ruling.** Open. The decision panel rules on the forms below at the ticket's draft, and this paragraph takes the ruling
with its date. No line lands ahead of it.

**The rule.** The program computes what the labels and an arm's records decide: `scores::scores` gives each record's score and
each defect's outcome. What they do not decide, two families of judging seats mark in one export over every arm and pass,
which `marks::export` gives. `marks::Marks::read` takes exactly one mark of each family for each item, or refuses the file. No
line of the two modules reads a mark of the run or sets a bar: the deadline and the critical severities are arguments.

Both modules take an arm as the part and its records, one for each event in the manifest's order, and refuse any other list
with `records`. Neither takes an arm's name.

## The scores

A record's score is the first of these lines that holds, read in the manifest's order. *Reported* says that an earlier event
of the same defect holds a report of the same arm. A defect's first report is always `useful`, so this equals the companion's
"earlier useful report".

| Decision | The event | Score |
|---|---|---|
| `new` | has no defect | `false` |
| `new` | its defect is not reported, or the event is `repeat_ok` | `useful` |
| `new` | any other | `redundant` |
| `repeat`, `quiet` | has no defect, or its defect is reported | `right` |
| `repeat`, `quiet` | any other | `wrong` |
| `none`, `refused` | any | none |

The manifest's order decides, and no time does: a suppression reads `right` behind a report that settled later than the
suppressed event arrived.

**A defect.** Its time is the least, over the arm's reports on its events, of the event's `at_ms` plus the record's
`elapsed_ms`, less the `at_ms` of the defect's first event. It is `found` where that time is at or below the deadline, `late`
where it is above, and `missed` where no report stands. A sum past a `u64` is refused with `overflow`, whose place is the
report's event. `Judged` also gives the row of the defect's first report. The recall is the count of defects found.

**A critical miss** is a defect of a listed severity that is late or missed. It is new against a rule arm that found the same
defect.

**An accepted defect** is a found defect whose first report's item both families marked `actionable`. A later report's item
does not accept it, whatever its marks.

## The export

`Export::text` writes one JSON object with no white space between its tokens and no line end: `v`, which is 1, `reports` and
`causes`.

| Item | Members, in this order | Stands for |
|---|---|---|
| a report item | `item`, `bundle`, `defect` | each distinct content of bundle and defect among the reports |
| a cause item | `item`, `bundle`, `cause`, `fix` | each distinct content of bundle, cause text and fix among the reports that state a cause on an event with a defect |

`bundle` holds `build`, `seed` as the text of its digits, and `invariant`. `defect` holds the label's `kind`, `severity` and
`fix`, or is `null` for an event with no defect. A cause on such an event gets no item.

**An item's id** is the first 16 hexadecimal digits of the content hash of the item as written with the member `item` left
out, a text that opens with `{"bundle":`. Each list stands in the order of its ids alone. No id stands in both lists, so a mark
names an item by its id alone: two contents under one id, in one list or across the two, are refused with `one-id`. No case
reaches that refusal, since none can build two contents whose hashes share their first 16 digits.

**An item's records are found by its id,** which the program computes again from an event, its label and a record. It writes no
file that maps an item to an arm or an event.

**What an item tells a judge about the arm.** A report item tells nothing. Its members come from the manifest and the labels.
Arm A reports each distinct bundle once, so the report items are A's reports whatever the other arms did. A cause item tells
four things, and the first two are the companion's limit L9:

- It stands at all, so C or D wrote it: a rule arm states no cause.
- Its text can quote what D alone is handed, the extract or an earlier report's.
- Its text can quote the path of the session's file. The name of D's file, `<case>.bundle.json`, holds the event's case id.
- Its length can follow from what the session was handed.

No function here reads or changes a cause's text.

## The marks file

`Marks::read` takes the export and the bytes of one JSON object with `v`, which is 1, and `marks`: a list of `item`, `family`
(`a` or `b`) and `mark`. A report item takes `actionable` or `not-actionable`, and a cause item `supported` or `unsupported`.
The marks stand in any order. Where a family has several seats, the host merges their marks into the one mark of the file.

| Word | The rule that fails |
|---|---|
| `marks` | the bytes read as the form, with no member beside it; the place is the JSON library's line and column |
| `version` | `v` is 1 |
| `unknown` | the item stands in the export |
| `other-kind` | the mark is one of the item's kind |
| `twice` | a family marks an item once, whether or not two marks agree |
| `missing` | each item has a mark of both families |

But for `marks` and `version`, the place is the item's id. Where several rules fail, any one of their words can come. The
derived reader takes the two spellings that the entry of ticket 694 names for its files, an array in an object's place and a
word written as an object, and neither changes a mark.

**A mark counts where both families give it.** `Marks::actionable` and `Marks::supported` take a row of any arm or pass and
read the item that its content gives, so one mark counts for every record that gives the item. A report that states no cause,
or states one on an event with no defect, is not supported. A row whose item is not in the export that the marks were read
against ends the run with a panic, so every arm and pass that is scored stands in the one export.
