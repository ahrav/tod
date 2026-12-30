# Four arms answer one frozen event list in one record form
Area: Eval rig

Ticket 695, the second of the paired comparison of four triage arms (#684). *A part* and *an event* are those of
`694-the-frozen-set-of-the-triage-comparison-is-read-whole-or-ref.md`, and *a bundle event* is an event that the manifest does
not mark malformed. *Arm A* reports each new exact key once. *Arm B* also groups events by a key of the failure's extract.
*Arm C* is the shipped triage agent, and *arm D* the same agent handed one more file. *A pass* is one run of C or of D over a
part on a root of its own. *The reports document* is a service's answer to `GET /v1/reports`. *The companion* is
`docs/properties/triage-comparison.md` at commit `1237a0799044681028d21ced0600587da7ecea65` of the branch
`tod/tod-1/shape-127`.

**The ruling.** The decision panel admitted the forms below on 30 December 2026, with two rules of its own: `page` also refuses
a document whose count of lines differs from its `cutoff.lines` or that has no `cutoff`, and `ahead` refuses D's file from a
document that answers the event or a later one. The lead of the run added four things on the same day: `part` in the stronger
rule, the digest of a line under `judgment`, the payload hash of an event's row under `no-row`, and the word `early`. Each
stands in its section with its reason.

**The rule.** The four arms give one `Record` for each event, in the manifest's order. A and B compute theirs from the part.
Those of C and of D are read, for each pass, from the saved reports document and from the rows of a copy of the pass's
stopped root. The program starts no real session. The cases play C and D through the landed test support of the triage
course with scripted sessions, over a part made in code and over the development part. That course's
in-memory store stands in the stopped root's place, and test code builds the document from the course's writes. The commit
that lands this entry freezes the extract, B's key, D's file and the stronger rule: no failure of the holdout part is made
ahead of it.

**What a session is handed stays as it is.** `551-a-triage-session-is-handed-the-prompt-and-three-typed-values.md` says: "A
later commit returns to the panel where it changes what a session is handed, the seed's text form included, the publish
set's check, the hook's place in `submit`, the inputs file's form or bound, or a byte of the goal file; a review round's fix
under the form, with its case, does not." D's file is no part of what a service's session is handed. This program writes it
for a host that runs D on a scratch root.

## The record

`arm::lines` writes one line of JSON for each record, with these members in this order:

| Member | Value |
|---|---|
| `event` | the event's case id |
| `decision` | the text of a `Decision`: `new`, `repeat`, `quiet`, `none` or `refused` |
| `with` | for a `repeat`, the case id of the event it was grouped with; else `null` |
| `cause` | for a `new` whose judgment holds a cause, its text; else `null` |
| `elapsed_ms` | the fact's `at_ms` less `created_at` of the event's row; 0 for A and B, and for `none` and `refused` |
| `cost_billionths` | the fact's `cost_billionths`, the cost of the answer's task; 0 for A and B, and for `none` and `refused` |

`none` says that the reports document holds no line of the event. `refused` says that the manifest marks the event
malformed: the door holds its body, and no task binds it. The form has no `v` of its own, since `Record` derives a writer
alone and no code reads a written line back. A change of its members is a new entry that names this one.

## The rule arms

Each arm starts a part with an empty history of its own. A malformed event reads `refused` and enters no history. The two
functions take what their arm may read and nothing more, so no label reaches A or B. An event's build, seed and invariant are
read from its members at the call.

- **A** (`arm::exact`) takes the events. It answers `repeat` with the first earlier event of the same build, seed and
  invariant, else `new`.
- **B** (`arm::grouped`) takes the events and the evidence texts. It answers `repeat` with that same event where one stands.
  Else it answers `repeat` with the earlier event that B answered `new` under the same key of the extract, else `new`. Each
  bundle event needs its text, as an admitted part gives it, and the function panics where one is missing.

**The extract** (`extract::extract`) is a function of the event's build and its evidence text. First, each byte that is
neither printable ASCII nor a line end is written `?`. The lines are then, in this order:

1. `build <build>`, where a space or a line end of the build is also `?`.
2. `case <name>`, from the text's first line.
3. `failure <id>`, from the second line, up to the first `: ` behind `failure: `.
4. `at <function> <clause>` for each violation row, cut to 48 bytes behind `at `, each cut text once, in the order of its
   first place, at most 8. A violation row is two spaces, a name of `a` to `z`, `0` to `9` and `_`, a space, and a clause
   that ends at the row's first `: `. Every line of the text is read for this form. The lines behind the detail that open
   with two spaces go on with `#`, so none of them has it.
5. With no such row, `detail <text>`: the rest of the second line, each run of digits as one `#` and then cut to 160 bytes.
6. `faults <words>`: the last line that opens with `words: ` right ahead of a line that opens with `digest: `, cut to 34
   bytes, or `none`.

An event that the part reader admits gives at most 991 bytes, so the companion's cut at 1,024 bytes has no input to act on
and is left out. A text without its two opening lines gives an empty `case`, `failure` and `detail`; the part reader admits
none.

**B's key** (`extract::key`) is the extract without its line `faults`, since the fault words follow the seed. A text with no
such line is its own key. The build stays in it: across two builds, equal symptoms can be a regression, which needs a report
of its own.

## The stronger rule

`arm::stronger` takes the development part and gives the rule that the agent must beat, as a `Rule` whose JSON text is `"A"` or
`"B"`. It is A where some defect has a `new` record of A on one of its events and none of B's. Else it is B. No deadline and
no mark enters it. A part whose own word is not `dev` is refused by `part`, the word of the set's reader for a part in the
wrong place, with the place `manifest.json`. The last ticket of #684 holds both parts as one type, and a letter chosen from
the holdout's labels would break the comparison with no sign. The rule reads the part's own word alone: it does not say that
the part is the one that stands in this repository. Where a bundle event's text is missing the function panics as
`arm::grouped` does.

**The letter, and what B's key does to the development part's defects.** Over `fixtures/triage-comparison/v1/`:

The stronger rule is A: B's key holds 20 defects whole and splits 2.

Three defects have a `new` record of A and none of B's, since B's key joins each of them to an event of another defect. A
defect is held whole where all its events have one key. The case
`the_stronger_rule_is_b_unless_b_swallows_a_defect_that_a_reports` computes the line and fails unless it stands here, alone on
its line.

## The reports document

`reports::records` takes the part, the document's bytes and a `Root`, and gives one record for each event or one refusal. It
reads `v`, `reports`, `facts`, `cutoff.lines` and `next` of the document; `key`, `payload` and `payload_hash` of a line;
`key`, `at_ms` and `cost_billionths` of a fact; of a judgment `v`, `verdict`, `delivery`, `suspected_cause` of a `new` and
`repeats.operation` of a `repeat`; and of a delivery `key`, `event` and `payload`. It passes over every other member. A line
belongs to the event that its judgment's `delivery.key` names, whatever its place, and a fact belongs to the line of its
`key`.

| Word | The rule that fails |
|---|---|
| `document` | the bytes read as the document's shape, `facts` and each figure of a fact among it |
| `version` | `v` of the document and of each judgment is 1 |
| `page` | `next` is absent or `null`, and the count of `reports` is `cutoff.lines`; a document with no `cutoff` is refused |
| `facts` | the two lists have one length, each line has a fact of its key, and no two lines share a key |
| `judgment` | a line's `payload` is the lowercase hexadecimal text of one judgment, and its `payload_hash` is the content hash of the decoded bytes; a line with no `payload_hash` is refused |
| `unknown` | the delivery's key is an event of the part |
| `malformed` | no line stands for an event that the manifest marks malformed |
| `envelope` | the delivery's payload hash is that of the event's frozen envelope |
| `twice` | an event has at most one line |
| `repeats` | the operation of a `repeat` is the key of a `new` line of the document, ahead of it or behind it |
| `no-row` | the root holds the event row that the delivery names, and that row's own payload hash is the delivery's |
| `early` | the fact's time is not below that row's |

A refusal of these twelve also names a place: the JSON library's line and column for `document`, the text `next` or `cutoff`
for `page`, and the line's `key` for `judgment`. For `version` it is the text `document` or the `key` of the line at fault,
and for `facts` the text `facts` or that `key`. For the other seven it is the delivery's `key`.

An event with no line reads `none`, or `refused` where the manifest marks it malformed. An absent `next` also refuses
nothing. An absent `cutoff` is refused by `page` and an absent `payload_hash` by `judgment`. Every other member that the
reader names is required, and an absent one is `document` or, inside a payload, `judgment`. The derived readers take two
spellings that the service never writes. A JSON array of the members that the reader names, all of them and in their order,
`cutoff` and `next` included, passes for the document, a line, a fact, `cutoff`, a delivery and `repeats`; a judgment is read
from an object alone. A verdict's number passes for its word: 0 for `new`, 1 for `repeat` and 2 for `quiet`.

**Why these words.** `page` stands for both signs of a list that is not whole. A document joined by hand could switch the rule
off by leaving `cutoff` out, so its absence is refused too. A payload under another hash is not the judgment that the sink
wrote, so it has the word `judgment`, ahead of the parse. A row of another payload is not the row of this delivery, so it has
the word `no-row`. `early` is this reader's own word, since `time` is the set reader's for a holdout that starts too soon.

**What the digest tells.** A payload that changed under its old hash is refused, in this reader and for D's file. The hash
authenticates no line: a hand that writes both members passes. It covers neither the line's `key` nor its fact.

**What the host saves.** The document must hold every line of the pass, since a missing line would read `none`. The rule on
`next` sees a document that ends ahead of the last line, and the rule on `cutoff.lines` one that starts behind the first: in
the paged form of #667 the last page of a walk also has `next` at `null`, and its `cutoff` counts the whole list. A line that
landed behind that cutoff stays unseen, so the host saves the document once the pass has ended. The service writes `cutoff`
from #667 on, so the pass runs on a build that holds it: `page` refuses the answer of an earlier build. The answer to a
request with no cursor holds at most 256 lines, or up to 1,024 where the request names a `limit`; the host of a longer pass
joins the pages of one walk into one document with the `cutoff` that they share and a `next` that is `null`. A cost that no
scan has reached yet is `null` in that form and reads as `document`, and the host saves again later.

**A root's rows.** `Root::read` takes the record port of a store, so the module names no type of the package `tod`. Its
`cost_billionths` is the sum of `cost` over every trace entry, each once. `capped` says that a note's body is the hash of the
budget alert's text, which the kernel writes where a call's hold would pass the scope's cap. `arrivals` holds each event row's
`created_at` and payload hash by the text of its id. A failed read is refused with `root`, and a sum past a `u64` with `cost`.
The sum also holds the charge of a task that ended with no line, which no fact shows.

The cases open the copy through `tod::stores::open_as_found`, which keeps the store's form level. The copy keeps the root's
modes: the opener refuses a root that a group or another user can write, and a record store with any group or other mode bit.
It also refuses a root with a pending layout step.

## D's file

`arm::handed` gives one JSON object, with no white space between its tokens, for a bundle event: `build`, `seed` as the text
of its digits, and `invariant`, which are the bytes that the service's launch writes, then `extract` and `reported`. `extract`
is the event's own extract. `reported` lists the extracts of the events that the pass's document answers `new`, the last line
first and each text once, at its newest place. It takes them while their own bytes, ahead of JSON's escapes, sum to at most
32,768, and leaves out the first one that would pass and every older one.

The document is read as above but for `no-row` and `early`, since the service still runs. A refused document gives no file. A
document with a line of the event itself or of a later one is refused by `ahead`, whatever the line's verdict, and the place is
that line's event: D would else read its own failure as reported. A later event is one behind it in the manifest. The word is
this file's alone, since the document of an ended pass answers every event. A document of earlier events in any order gives a
file, and one with no line gives an empty `reported`. A malformed event is refused with `no-file`. So is an event whose
evidence text the part does not hold, or that stands in no line of the manifest, and a document that answers `new` for an event
with no text, where the list reaches it; the place names that event. `Event::invariant` gives `<sim_case> <failure>`, and
nothing for a malformed event. No text that a session wrote enters the file. The function takes one document, and `ahead` does
not say whose: a document of another pass that stops ahead of the event is taken. So the host hands it the document of that
pass as it stands ahead of the event's post.

## The host's inputs

The case `comparison::the_host_s_inputs` of the target `comparison_arms` writes them. Into one directory go
`<case>.envelope.json` for each event, whose names sort in the manifest's order up to 9,999 events, and
`<case>.bundle.json`, D's file for one bundle event. A set of variables is whole in three forms:

| Set | What the case writes |
|---|---|
| no variable whose name opens with `TOD_COMPARISON_` | the development part's inputs under Cargo's temporary directory for the target, with D's file of the first bundle event over a document that holds no line; it reads them back and removes them |
| `TOD_COMPARISON_INPUTS`, `TOD_COMPARISON_EVENT`, `TOD_COMPARISON_DOCUMENT` | the development part's inputs, for the rehearsal |
| those three, `TOD_COMPARISON_HOLDOUT` and `TOD_COMPARISON_FREEZE` | the holdout part's inputs |

`TOD_COMPARISON_INPUTS` is the directory to write into, `TOD_COMPARISON_EVENT` the case id of the bundle event that gets D's
file, and `TOD_COMPARISON_DOCUMENT` the reports document so far of that pass of D. `TOD_COMPARISON_HOLDOUT` is the root of the
holdout part and `TOD_COMPARISON_FREEZE` its freeze file. Each path is absolute and stands. For a pass of C and for the first
event of a pass of D, the document is the service's answer ahead of the first post, which holds no line. The directory of a
pass of C then also holds one file of D, which its host hands to no session.

The host makes that directory new for each pass, where no other user and no session can write, and calls the case again in it
for each later event of the pass. Ahead of its first write the case refuses a directory with an entry that is no regular file,
a link among them, or whose name is no envelope of the part and no file of D of one of its bundle events. The refusal names
`TOD_COMPARISON_INPUTS` and the entry. So the files of an earlier call of the same pass stay and are replaced, and those of the
other part stop the case. Two passes over one part write the same names, so the case does not tell them apart.

    TOD_COMPARISON_INPUTS=<directory> TOD_COMPARISON_EVENT=<case id> TOD_COMPARISON_DOCUMENT=<file> \
      cargo nextest run --locked -p tod-sim --test comparison_arms -E 'test(=comparison::the_host_s_inputs)'

A variable that is absent from its set, empty, or no absolute path that stands fails the case with its name ahead of the first
write. So does an event that is no bundle event of the part, a refused document, a refused part, and a directory that the
paragraph above refuses. Any other variable of the prefix, such as `TOD_COMPARISON_PART` of ticket 694, also turns the case
to the named sets: alone, it fails the case by `TOD_COMPARISON_INPUTS`. With no variable the case also writes and reads back
the inputs of a part made in code. So the ordinary run of the workspace's cases needs every variable of the prefix unset.

## One rule more in the set's reader

`694-the-frozen-set-of-the-triage-comparison-is-read-whole-or-ref.md` says in the row of the word `form`: "`shift_ms` fits the
part". From this entry on `set::read` also asks that the `shift_ms` of a holdout part is no earlier than its first event and
no later than its last one, both ends included, by the word `form` with the place `shift_ms`. A change of the mix ahead of the
first event or behind the last one is no change within the part. The rule stands behind the controls, so a part with no event
stays `no-seeds`, and `set::complete` does not judge it. The rest of that entry stands.
