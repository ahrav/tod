# The frozen set of the triage comparison is read whole or refused by a word
Area: Eval rig

Ticket 694, the first of the paired comparison of four triage arms (#684). *The set* is the frozen, labeled failures of
the deterministic simulation that the arms answer. *A part* is one directory of it: the development part, which stands in
this repository, or the holdout part, which stands outside it. *An event* is one arrival of a part.
`crates/tod-sim/src/comparison/set.rs` reads a part, and `labels.rs` beside it reads the part's labels.

**The ruling.** Open. The decision panel rules on the form below at the ticket's draft, and this paragraph takes the
ruling with its date. No line lands ahead of it.

**The rule.** `set::read` admits a part whole or returns one `Refusal`: a word for the rule that fails, and the place.
It fixes one order: a listed file's hash is judged ahead of that file's parse. Where several rules fail, any one of their
words can come.

## The dependency

`serde`, with default features off and the features `derive` and `alloc`, becomes a normal dependency of `tod-sim`.

- Reason: four closed JSON forms read through derived types, where a walk by hand takes more lines than the rest of the
  reader.
- Count: no package is added, by `cargo tree -p tod-sim -e normal`, which lists 22 packages before and behind the change.
  The core and the package `tod` hold `serde` with the same features. The lock file gains one line.
- Check: `cargo deny check` with the campaign's configuration reads `advisories ok, bans ok, licenses ok, sources ok`.

`228-the-eval-rig-s-home-and-its-serde-json-dependency.md` says: "In `docs/decisions/25-the-crate-s-rules.md`, the words
"and on nothing else": `tod-sim` depends on `tod-core`, `tod-kernel` and `serde_json`." From this entry on `tod-sim`
depends on `tod-core`, `tod-kernel`, `serde_json` and `serde`, and on nothing else. The rest of that entry stands, its
reason for a walk by hand in the case reader among it: that reader takes a judge's input from outside and refuses an array
in an object's place. A derived reader takes such an array. The comparison's files are written by the run's own hands, and
an array that reads as the same members changes no figure.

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
| `shift_ms` | a number for the holdout part, `null` for the development part |
| `cases` | the digest of the part's cases as the eval rig's `CaseSet` gives it |
| `files` | `{path, hash}` for each file but the manifest and the README, in the byte order of the paths |

A `case` is `dev-` or `hold-` and four digits that count the events from 0001.

**`labels.json`** holds `v`, `defects` (`id`, `family`, `kind` of `own` or `planted`, `severity` of `s1`, `s2` or `s3`, and
`fix`), `events` (`case`, `defect` or `null`, `first`, `repeat_ok`, and `made` of `repeat`, `flake`, `malformed` or `null`)
and `agreement` (`agreed`, `third` and `again` for each of `defect`, `family`, `first`, `repeat_ok` and `severity`, with
`left`).

**A case file** is `eval::case::render` of the case that the manifest and the labels give, byte for byte. Its project is
`tod` and its `did` is empty. Its label is `quiet` for an event with no defect, `distinct` for the first actionable
occurrence of a defect and `duplicate` for every other event. Input 0 is the event's envelope, and each later input is the
envelope of an earlier event of the same build, seed and invariant, in arrival order. An envelope is
`{"v":1,"feed":"dst","id":"<case>","body":<bundle>}`, where `<bundle>` is the text that `Bundle::new` gives. The malformed
event's body is `{"build":<text>,"seed":<n>,"artifacts":[]}`, which lacks the member `invariant`. So a case input holds no
label, no fix and no evidence. A case stays within 65,536 bytes of text, 16 inputs and 32,768 bytes of inputs.

**An evidence text** is at most 65,536 bytes. Its first line is `tod-sim: case <sim_case> failed at seed <seed>`, and its
second opens with `failure: <failure>: `.

**The freeze file** holds `v`, `part`, `rubric` and `inputs`: the holdout part's digest, the content hash of the judges'
rubric and the content hash of the inputs file. The reader takes its bytes and carries `rubric` and `inputs` in
`Part::freeze`. The last ticket of #684 compares `inputs` with a file.

## The words

| Word | The rule that fails |
|---|---|
| `manifest`, `labels`, `freeze` | the file reads as its form; the place is the JSON library's line and column |
| `version` | `v` is 1 |
| `form` | a value has its form: the case ids count from 0001, a seed is a `u64` with no leading zero, the four values make a bundle, `malformed` is `true` and stands alone, `shift_ms` fits the part, a defect's id is `d` and digits and its family `f` and digits, a fix is 1 to 512 bytes, `rubric` and `inputs` are content hashes |
| `order` | `at_ms` never falls along the list |
| `files` | the list `files` holds each file that the events require, once, and no other |
| `moved` | a listed file stands and has its listed hash |
| `stray` | the directory holds no entry that the list does not name; a link and a directory other than `cases` and `evidence` are strays |
| `evidence` | an evidence text opens with its event's case, seed and failure, within its bound |
| `case` | a case file equals its derivation, within the eval rig's bounds |
| `cases` | the member `cases` is the digest of the part's cases |
| `events` | the labels hold one entry for each event, in the manifest's order |
| `unknown-defect` | an event's defect stands in `defects` |
| `defect-twice` | an id stands once in `defects` |
| `no-event` | a defect has an event |
| `no-first`, `two-firsts` | a defect has one event marked `first` |
| `late-first` | that event is the earliest of its defect |
| `repeat-ok` | `repeat_ok` is true only on an event that has a defect and is not `first` |
| `null-defect` | `defect` is `null` on an event made `flake` or `malformed`, and on no other |
| `made-malformed` | `made` is `malformed` where the manifest says so, and nowhere else |
| `made-repeat` | an event made `repeat` has an earlier event of the same build, seed, invariant and defect |
| `two-defects` | the events of one build, seed and invariant have one defect |
| `no-seeds` | a defect has events at two seeds of one build |
| `no-causes` | two defects of different families have an event each under one invariant text |
| `no-regression` | a family has two defects whose events share no build |
| `no-flake`, `no-malformed` | the part holds exactly one such event |
| `no-windows` | a window holds an event made `repeat`, a window holds no event, and no event in a window is `first` |
| `no-cap` | a family has at most 8 events that are not made |
| `alone` | a holdout part is read beside a development part and a freeze file |
| `frozen` | the freeze file's `part` is the holdout part's digest |
| `part` | the part ahead is the development part and the part read is the holdout part |
| `time` | every holdout time is later than every development time |
| `family` | no family stands in both parts |

A place is a path, a case id, a defect's id, a family or a member's name.

**What the reader leaves to the hands that lay a part.** Four rules of the companion's forms are not built, by the ruling
of the specification's owner of 30 December 2026: a window's length and overlap, the bounds of 1,048,576 bytes on the
manifest and the labels, the sums of `agreement`, and the rules on the text of a made repeat and of the flake. Two smaller
points stand beside them. The reader accepts `first: true` on an event with no defect, since no rule of the labels names
it; such an event's label is `quiet` all the same. And it compares no case id of two parts, since an id's prefix follows
its part's word.

## How a part is completed

The hands that lay a part write `labels.json`, the evidence texts and the manifest's members `v`, `part`, `events`,
`quiet` and `shift_ms`. One case writes the rest, each case file and the members `cases` and `files`, into the directory
that `TOD_COMPARISON_PART` names by an absolute path:

    TOD_COMPARISON_PART=<directory> cargo nextest run --locked -p tod-sim --test comparison_set \
      --run-ignored only -E 'test(=comparison::the_derived_files)'

It reads the completed part before it writes a byte, so a part that the reader refuses stays as it was laid. For a holdout
part, which has no freeze file yet, `alone` is the one word that the case lets pass. A second run over its own output
changes no byte. No hand writes a case text or a hash.

## What stands in public

The development part alone, whose build texts name a commit and no plant. A plant's place, the plan of the plants, the
rules that deal the holdout's arrival times, the names and reasons of the labellers, a judge's record, a cost, the budget
and every byte of the holdout part stay outside this repository.
