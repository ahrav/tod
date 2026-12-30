# The frozen set of the triage comparison is read whole or refused by a word
Area: Eval rig

Ticket 694, the first of the paired comparison of four triage arms (#684). *The set* is the frozen, labeled failures of
the deterministic simulation that the arms answer. *A part* is one directory of it: the development part, which stands in
this repository, or the holdout part, which stands outside it. *An event* is one arrival of a part. *The companion* is
`docs/properties/triage-comparison.md` at commit `1237a0799044681028d21ced0600587da7ecea65` of the branch
`tod/tod-1/shape-127`, which gives the forms in full.

**The ruling.** The decision panel admitted the form below as built on 30 December 2026, with one thing for every real
part: each build is exactly 40 hexadecimal digits. Three points name what a reader of the companion would miss:

- `alone` is judged behind every rule on the part by itself.
- Each build of a real part is 40 bytes, each `0` to `9` or `a` to `f`, on every event, the flake and the malformed one
  among them. The function `each_build_holds_40_hex_digits` of the target `comparison_set` checks it in two places: in the
  case that reads the fixture, and in `comparison::the_derived_files`, through which every real part passes, ahead of that
  case's first write. The reader takes any text of 1 to 256 bytes that a bundle takes, since a made part of ticket 695
  needs a build of 256 bytes, and it sets no length of its own on the malformed event's build.
- The join compares the families of the two parts for equality alone. The same ruling leaves the windows' order in time
  unjudged and lets the case ids behind the 9,999th event hold five digits.

**The rule.** `set::read` of `crates/tod-sim/src/comparison/set.rs` admits a part whole or returns one `Refusal`: a word
for the rule that fails, and the place. It takes the bytes of the part's files by path. Its second argument, `beside`,
holds the development part and the bytes of the freeze file, and a holdout part reads with it alone. Two orders are fixed:
a listed file's hash is judged ahead of that file's parse, and `alone` is judged behind every rule on the part by itself.
The rules of the join and of the freeze file (`freeze`, `frozen`, `part`, `time`, `family`, and that file's `version` and
`form`) need `beside`, so `alone` says nothing on them. Where several rules fail, any one of their words can come; the
cases assert the word of the present order.

**What a part gives.** A `Part` hands out a shared view, `PartData`: the digest, the manifest with its events in order, the
labels, the evidence text of each event but the malformed one by its case id, and the freeze file's hashes. Its one field
is private and it gives no mutable access, so code outside the module gets a `Part` from `set::read` alone, and a
development part that stands beside a holdout part passed the reader as it is. That departs from the rule of
`25-the-crate-s-rules.md` that a field another module reads is `pub`: the fields of `PartData` are `pub`, and the wrapper's
is not. The seal is on `Part` alone. A `Manifest`, a `Labels` or a `Freeze` that is parsed or copied outside a `Part` is
unjudged.

`Event::envelope` builds an event's envelope from the values that the event holds at the call, and gives nothing where they
make no body. It says nothing on whether the event stands in a part. `set::files` reads a directory into the map that
`set::read` takes. It gives an I/O error that names the path where the directory, its `cases` or its `evidence` does not
stand, and where a file other than `manifest.json`, `labels.json` and `README.md` holds more than 65,536 bytes. Those three
are read whole at any size.

**What the shell asks for.** `set::files` takes the kind of an entry from the directory's listing and then opens the entry
by its name. So the rule on links holds for a directory that no other process changes from the start of the read to the last
write of a completion. The hands that lay or read a part keep it to themselves for that time.

## The dependency

`serde`, with default features off and the features `derive` and `alloc`, becomes a normal dependency of `tod-sim`.

- Reason: three closed JSON forms are read through derived types, and by the ticket's count a walk by hand of each puts
  the change above its bound of 500 lines.
- Count: no package is added, by `cargo tree -p tod-sim -e normal`, which lists 22 packages before and behind the change.
  The core and the package `tod` hold `serde` with the same features. The lock file gains one line.
- Check: `cargo deny check` with the campaign's configuration reads `advisories ok, bans ok, licenses ok, sources ok`.

`228-the-eval-rig-s-home-and-its-serde-json-dependency.md` says: "In `docs/decisions/25-the-crate-s-rules.md`, the words
"and on nothing else": `tod-sim` depends on `tod-core`, `tod-kernel` and `serde_json`." From this entry on `tod-sim`
depends on `tod-core`, `tod-kernel`, `serde_json` and `serde`, and on nothing else. The rest of that entry stands, its
reason for a walk by hand in the case reader among it: that reader takes a judge's input from outside and refuses an array
in an object's place. A derived reader takes such an array, and a word written as an object, as in `{"dev": null}`. The
comparison's files are written by the run's own hands, and neither spelling changes a figure.

## The forms

Each form is closed at `v` 1: an unknown member is refused, and a change of its members takes another `v`. A content hash
is the core's `ContentHash`, written as 64 lowercase hexadecimal digits.

**A part's files.** `manifest.json`, `labels.json`, one `cases/<id>.json` for each event, one `evidence/<id>.txt` for each
event but the malformed one, and a `README.md` that the reader passes over. The part's digest is the content hash of the
bytes of `manifest.json`.

**`manifest.json`** holds:

| Member | Value |
|---|---|
| `v` | 1 |
| `part` | `dev` or `holdout` |
| `events` | the events in arrival order: `case`, `at_ms`, `build`, `seed` as decimal text, and either `sim_case` and `failure` or `malformed: true` |
| `quiet` | windows `{from_ms, to_ms}`; a window holds `from_ms <= at_ms < to_ms` |
| `shift_ms` | the time of the one change of the families' mix in the holdout part, `null` in the development part |
| `cases` | the digest of the part's cases as the eval rig's `CaseSet` gives it |
| `files` | `{path, hash}` for `labels.json` and each file that the events require, once, in the byte order of the paths, and no other |

A `case` is `dev-` or `hold-` and at least four digits that count the events from 0001. An event's invariant is
`<sim_case> <failure>`.

**`labels.json`** holds `v`, `defects`, `events` and `agreement`.

- A *family* is one cause, and a *defect* one span of a cause that needs one report. An entry of `defects` holds `id`,
  `family`, `kind` (`own` or `planted`), `severity` and `fix`, a summary of what the fix changed. `s1` is a broken safety
  invariant of stored state or of an effect, `s2` a broken liveness property or bound, and `s3` a wrong diagnostic alone.
- An entry of `events` holds `case`, `defect` or `null`, `first` (the first actionable occurrence of its defect),
  `repeat_ok` (a second report of the defect at this event is acceptable) and `made`: `repeat`, `flake`, `malformed` or
  `null`.
- `agreement` counts how each of `defect`, `family`, `first`, `repeat_ok` and `severity` was decided: by the two first
  labellers (`agreed`), by a third (`third`) or by three fresh ones (`again`). `left` counts the events that left the part.

A member left out reads as `null` where the form takes `null`: `defect`, `shift_ms`, `sim_case`, `failure` and `malformed`.
`made` is the exception and is always written, since a made repeat without it would read as an event that is not made.
`cases` and `files` stand from `set::complete` on; a part without one of them is refused by the word of that name.

**A case file** is `eval::case::render` of the case that the manifest and the labels give, byte for byte. Its project is
`tod` and its `did` is empty. Its label is `quiet` for an event with no defect, `distinct` for the first actionable
occurrence of a defect and `duplicate` for every other event. Input 0 is the event's envelope, and each later input is the
envelope of an earlier event of the same build, seed and invariant, in arrival order. An envelope is
`{"v":1,"feed":"dst","id":"<case>","body":<bundle>}`, where `<bundle>` is the text that `Bundle::new` gives. The malformed
event's body is `{"build":<text>,"seed":<n>,"artifacts":[]}`, which lacks the member `invariant`. So a case input holds no
member for a label, a fix or an evidence text. A case stays within 65,536 bytes of text, 16 inputs and 32,768 bytes of
inputs.

**An evidence text** is at most 65,536 bytes. Its first line is `tod-sim: case <sim_case> failed at seed <seed>`, and its
second opens with `failure: <failure>: `. The failure stands on one line and holds no `: `, so no later byte of the text
passes for a part of it.

**The freeze file** holds `v`, `part`, `rubric` and `inputs`: the holdout part's digest, the content hash of the judges'
rubric and the content hash of the inputs file. The reader takes its bytes and carries `rubric` and `inputs` in
`Part::freeze`. The last ticket of #684 compares `inputs` with a file.

## The words

| Word | The rule that fails |
|---|---|
| `manifest`, `labels`, `freeze` | the file reads as its form; the place is the JSON library's line and column |
| `version` | `v` is 1 |
| `form` | a value has its form: the case ids count from 0001, a seed is a `u64` with no leading zero, the four values make a bundle, `malformed` is `true` and stands without `sim_case` and `failure`, `shift_ms` fits the part, a defect's id is `d` and its family `f` with a number, a `u64` that has no leading zero, a fix is 1 to 512 bytes, `rubric` and `inputs` are content hashes |
| `order` | `at_ms` never falls along the list |
| `files` | the list `files` holds `labels.json` and each file that the events require, once, in the byte order of the paths, and no other |
| `moved` | a listed file stands as a regular file and has its listed hash; a link in its place is `moved`. The word also comes for `labels.json`, a case file or an evidence text that the events require and that does not stand, whatever hash is listed |
| `stray` | the directory holds no entry beside the listed files, `manifest.json` and a `README.md`; a link and a directory other than `cases` and `evidence` are strays, and their place ends in `/` |
| `evidence` | an evidence text opens with its event's case, seed and failure, the simulation case and the failure each stand on one line, the failure holds no `: `, and the text keeps its bound |
| `case` | a case file equals its derivation, and the derivation keeps the three bounds above |
| `cases` | the eval rig admits the derived cases as one set, which holds at least one case and at most 1,000,000 cases, 4,000,000 inputs and 2^30 bytes of inputs in all; and the member `cases` is the digest of that set |
| `events` | the labels hold one entry for each event, in the manifest's order |
| `unknown-defect` | an event's defect stands in `defects` |
| `defect-twice` | an id stands once in `defects` |
| `no-event` | a defect has an event |
| `no-first`, `two-firsts` | a defect has one event marked `first` |
| `late-first` | that event is the earliest of its defect |
| `repeat-ok` | `repeat_ok` is true only on an event that has a defect and is not `first` |
| `null-defect` | `defect` is `null` on an event made `flake` or `malformed`, and on no other |
| `made-malformed` | `made` is `malformed` where the manifest says so, and nowhere else |
| `made-repeat` | an event made `repeat` has an earlier event of the same build, seed and invariant; `two-defects` gives the two one defect |
| `two-defects` | the events of one build, seed and invariant have one defect |
| `no-seeds` | a defect has events at two seeds of one build |
| `no-causes` | two defects of different families have an event each under one invariant text |
| `no-regression` | a family has two defects whose events share no build |
| `no-flake` | the part holds exactly one flake, and its build and its seed stand on no other event |
| `no-malformed` | the part holds exactly one malformed event |
| `no-windows` | a window holds an event made `repeat`, a window holds no event, and no event in a window is `first` |
| `no-cap` | a family has at most 8 events that are not made |
| `alone` | a holdout part is read beside a development part and a freeze file |
| `frozen` | the freeze file's `part` is the holdout part's digest |
| `part` | the part ahead is the development part and the part read is the holdout part |
| `time` | every holdout time is later than every development time |
| `family` | no family stands in both parts |

A place is a path, a case id, a defect's id, a family, the member `shift_ms`, the word `freeze`, or a line and a column. A
part with no event is refused by `set::read` as `no-seeds` and by `set::complete`, which judges no control, as `cases`.

**What the reader leaves to the hands that lay a part.** Four rules of the companion are not built, by the ruling of the
specification's owner of 30 December 2026: a window's length and overlap, the bounds of 1,048,576 bytes on the manifest
and the labels, the sums of `agreement`, and the rules on the text of a made repeat and of the flake. These points stand
beside them:

- The windows' order in time is not judged, and no rule of this reader depends on it.
- A failure's build is any text that a bundle takes, and the malformed event's build is any text. A build stands in its
  case's inputs. The check of the ruling above judges the form of a real part's builds, and the laying hands answer for a
  build that is the commit at which the failure was made.
- The reader sets no bound of its own on the count of events, and the eval rig's bound on a set holds under the word
  `cases`. So the 10,000th id has five digits where the companion has four.
- `first: true` on an event with no defect is taken outside a quiet window, since no rule of the labels names it. Such an
  event's label is `quiet` all the same.
- The join compares the families of two parts for equality. It does not judge that the holdout's numbers continue the
  development part's, and it compares no case id, since an id's prefix follows its part's word.
- An evidence text names no build. The texts of two events of one simulation case, one seed and one failure on two builds can
  stand in each other's place, and the reader admits the part once the list's hashes follow.
- No input reaches the eval rig's pin check in the derivation, since each address is made from the bytes that the check
  compares. The check stays as a guard, since the ticket's Scope item 2 names it.

In two places this reader is narrower than the companion. The number of an id is a `u64` with no leading zero, so one
family has one spelling in both parts. A failure's text holds no `: ` and no line end, so the member `failure` can carry no
later byte of the evidence text into a case.

## How a part is completed

The hands that lay a part write `labels.json`, the evidence texts and the manifest's members `v`, `part`, `events`,
`quiet` and `shift_ms`. `set::complete` derives the rest: each case file and the members `cases` and `files`. It refuses a
part with no `labels.json` or without an evidence text that an event requires, as `moved` with the path, and a refusal leaves
the map as it was handed. It judges no control and no byte of an evidence text, so a completed part is admitted by
`set::read` alone. One case runs it over the directory that `TOD_COMPARISON_PART` names by an absolute path:

    TOD_COMPARISON_PART=<directory> cargo nextest run --locked -p tod-sim --test comparison_set \
      --run-ignored only -E 'test(=comparison::the_derived_files)'

The case judges the manifest's builds first and stops at one that is not 40 hexadecimal digits, ahead of any write. It
reads the completed part before it writes a file, so a part that the reader refuses keeps every byte as it was laid; an
empty `cases` can stay behind. For a holdout part, which has no freeze file yet, `alone` is the one word that the case lets
pass. It says that the part holds every rule on itself, and nothing on the join with the development part, which is first
judged at the read beside the freeze file. A second run over its own output changes no byte. No hand writes a case text or
a hash.

The case writes each file under a new name beside its place, syncs it and renames it over its place. So the laid manifest
stays whole until the new one takes its place, also where a write fails or the run is stopped, and a file outside the part
that shares its bytes with one of the part by a hard link keeps them. The swap is whole for one file and not for the part.
A name that a stopped run leaves is `stray` at the next run, or an I/O error that names it where it holds more than 65,536
bytes, and the hands take it away. No directory is synced, so a loss of power is outside this promise.

## The development part

`fixtures/triage-comparison/v1/` holds 44 events, 22 defects in 18 families, 43 evidence texts and 10 quiet windows. Its
digest is `29b21e0f2501ac367e009a8d6272757275904387e191af473a5f5438b9fdb6c9`. The case
`the_development_part_reads_whole_with_its_pinned_counts` pins that digest with the counts of events, defects and families.
The part's `README.md` gives the source of each event, how its text is taken again and which lines of the seed list left.

**How it was labelled.** Two labellers of two model families labelled the 44 events apart. For each field on which they
differed, a third labeller of each family gave a value, and a fixed rule on the event's case id chose which of the two
counted. The two first labellers agreed on `defect`, `family` and `first` at each of the 44 events, on `severity` at each of
the 22 defects and on `repeat_ok` at 40 of the 44 events. A third value decided the other four. Both had read each event's
fix, so their agreement on defects and families is no second finding of the causes.

**One cause stands on plants alone.** Every kept line of one cause, lines 17 to 24 of the seed list, plants a defect of the
run's own code again on a later commit. The two lines of that cause that failed as the code stood left the part, since no
commit holds their draft. The cause keeps the kind `own`, since the kind is read from the fix. So one cause with four
events is all that the part holds of failures that the run's own code met as it stood.

## What stands in public

The development part alone. Its build texts name a commit and no plant. Its labels and its `README.md` name the function
that each of its plants changed, as the fix of the event. The place of a holdout plant, the plan of the plants, the rules
that deal the holdout's arrival times, the names and reasons of the labellers, a judge's record, a cost, the budget and
every byte of the holdout part stay outside this repository.
