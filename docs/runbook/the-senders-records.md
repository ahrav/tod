# The senders' records

## The state

Another page, *the caller*, sends you here by this file's name, and this page is taken from such a page alone.
It compares what each sender posted with a stopped root, by `tod check <data> <record>`, so that an answered delivery is
neither lost nor sent twice. With no record of a sender the word passes a root that lacks a whole acknowledged
delivery in every store alike, and a whole copy of an earlier moment too.

**The caller sets two names and three values.** Write all five and the caller's file name into the deployment's record ahead of the
first command. With one of them missing go back to the caller (`README.md` lists the four), and run nothing here.

- `<checked>`: the data directory that is compared. The caller's own line sets `checked`. In a new shell, where you come back to this
  page, and where the shell answered with a line on `checked`, which ran no command: set `checked="<the path>"` as you wrote it down.
- `<back>`: the place in the caller that a good end goes back to, with what it asks first. `<stop>`: the caller's place for a stop.
- `<second>`: a second directory. Each file of this page stays outside it and outside `<checked>`.
- `<when>`: the caller's rule on which `absent` and `other` are sent, and from which moment. Send none outside it, and none ahead of it.
  What a caller bars is sent by no class and by no exception of this page.

*The run with no record* is the caller's `tod check` ahead of this page. Take its `tod` here. The pages of a first start and of the way
back have none: take the `tod` of the unit whose root is compared, and the kind of that root from the deployment's record. *The copy* is
the one that `<checked>` is. Where it is none, "ahead of the copy" and "when the copy was taken" mean the stop of its unit, "this copy" is
`<checked>`, and no line of a `<lacking>` counts as `absent`. A fault that `sed`, `sort`, `awk` or `wc` prints is no good end.

## The probe

On a root that holds projects each line of the record states `project`, and the word looks the delivery up by it.
The deployment's record of the configuration says whether a start named a project. Read that record whichever build served
`<checked>` or a root that its data came from. Where it does not say, take the root as one that holds projects. An older
`tod` can give classes on a root with projects. So first make a file of one line, the probe, and hand it to the `tod`:

    printf '%s\n' '{"id":"x","project":"tod"}' > "<probe>"
    tod check "${checked:?}" "<probe>"; echo "$?"

**Good end:** `tod check: the record: line 1: project` and status 2. The word refuses that file ahead of the root, so this
says nothing of a delivery. A configured start of such a `tod` can store projects and takes deliveries on their paths. On a
record with no `project` it ends by `not judged: a stored project` where the root holds one, and gives classes on any other.

**At any other end** make the probe anew by the first command, and run the second once more. **At `line 1: form` then,** or then at a usage
line that does not end with `[<record>]`, the `tod` is an older one, and its classes do not show that the root holds no project.
`tod version` can print one line for both, so this probe alone tells them apart. An older `tod` goes on only where it ended at `form`
and the deployment's record says that no start named a project, by lines that state none. Else take "Where no comparison is made", with
`project` left on the lines. **Any other second end** says nothing of the build: go to `<stop>`.

## What `project` holds

- **The project's name,** `<owner>/<name>`, for each delivery that a start took on a path while that path named the project.
  Read the name in the deployment's record of each start's `TOD_PROJECTS`. The landed path `/v1/intake` is a project's path
  too, where that start named a project with no path word.
- **`null`,** for each delivery that was posted while its path was no project's, as each one from ahead of the first start
  that named a project.
- **One line for each place where it can stand, one with `null` among them,** for a delivery that the sender cannot place:
  one with no answer read across such a start, or one behind a path word that moved. Each line past its first adds one to the
  count of the record's lines. Write down which lines are of one delivery, since the record does not say it.

**The rule of several lines.** A delivery with several lines is sent only where each of them reads `absent`, and then one
time. Its mark of 202 is a stop in that case alone: at `done`, `absent` and `absent` it is none, and nothing is sent. Take its
lines from every part of a split record. A line of a `<lacking>` counts as `absent` behind the proof of "Two ends", and a run
that ends as not judged gives no class. A line that reads `other` is not `absent`, and it does not show that the root holds the
delivery: settle that delivery by the identity check. Two deliveries that share an id on two paths are no such delivery.
Judge each by its own line, where `absent` with a 202 is the stop whatever the other line reads.

## The record, the run and the classes

**The record.** For each sender take these in this order: the fresh record, from "Start a fresh record in a private directory" on, with one
extraction for each body, and its count by `wc -l`; on a root that holds projects the counts by `project`, ahead of any split; then
"The run". On such a root run these two in the place of the two extractions there, with the name in both. For `null` write
`--argjson project null` in the place of `--arg project "<owner>/<name>"`:

    jq -cse --arg project "<owner>/<name>" 'if length == 1 then .[0] | {id,feed,project:$project,status:202} else error("expected one posted body") end' "<posted body>" >> "$record"
    jq -cse --arg project "<owner>/<name>" 'if length == 1 then .[0] | {id,feed,project:$project} else error("expected one posted body") end' "<posted body>" >> "$record"

A line with the wrong project's name, or with `null` in the place of a name, reads `absent` although the root holds the
delivery, or takes the class of another delivery of that id. So the name comes from the deployment's record and never from
memory. An `absent` delivery is sent on the path that names its project now, and one whose line holds `null` or that has
several lines on the path that its sender posts on now.

On a root that holds projects count the lines of the whole record by what `project` holds, ahead of any split, and print each id with
more than one line. `<projects>` and `<ids>` are new files beside `<record>`:

    jq -r 'if has("project") then .project // "null" else "no member" end' "<record>" > "<projects>"; echo "$?"
    sort "<projects>" | uniq -c
    jq -c .id "<record>" > "<ids>"; echo "$?"
    sort "<ids>" | uniq -d

**Good end:** each `jq` prints 0, no line has `no member`, and the sender can account for each line with `null`: a delivery from
ahead of the first start that named a project, or one line of a delivery with several. A program that writes `null` where it
knows no name passes the word, and the root's deliveries then read `absent`. The count does not show that a line is right. Read
all lines of an id that the last command prints ahead of any sending, since `<absent>` holds one of them also where the
root holds the delivery by another.

**Two ends** at status 1 of "The run" ask for another record. Neither is the "Any other end" of its list:

- **`tod check: not judged: a stored project`:** the root holds a project, and a line has no `project`. Write the member on
  each line, and run the word again.
- **`tod check: not judged: a project of the record`:** the root lacks a project that a line names. Print the names of the
  record, and set them beside those of the deployment's record:

      jq -r '.project // empty' "<record>" > "<names>"; echo "$?"
      sort -u "<names>"

  At any status but 0 the list is not whole. Correct a name that differs, in the case of a letter too, and run the word again.
  Where they agree, the root shows no cursor of one of these projects at least. The word does not say which, and each try is a
  run. At status 0 `env -u TOD_FRONT_FOR tod status "${checked:?}"` prints each stored project behind `project=` in one read, and
  the root is then no longer as laid. Take one name at a time, first one that this read lacks. The proof stays the word on
  `<lacking>` alone, with the deployment's record. `<lacking>` and `<rest>` take new names at each:

      name="<owner>/<name>"
      jq -c --arg project "$name" 'select(.project == $project)' "<record>" > "<lacking>"; echo "$?"
      jq -c --arg project "$name" 'select(.project != $project)' "<record>" > "<rest>"; echo "$?"
      for file in "<record>" "<lacking>" "<rest>"; do awk 'END { print NR }' "$file"; done

  **Good end:** both `jq` print 0, `<lacking>` holds a line at least, and the last two counts add up to the first. At any other
  end use neither file: correct the cause, and run all of it again. The counts do not show that the root lacks this name. Run
  the word on `<lacking>` alone, with a `<told>` of its own:

      tod check "${checked:?}" "<lacking>" > "<told>" 2>&1; echo "$?"

  - **`tod check: not judged: a project of the record` at status 1:** each line of `<lacking>` counts as `absent` in `<checked>`, and in no
    other root, where the deployment's record shows that this copy was taken ahead of the start that first named the project. Else stop, and hand the
    root to whoever owns the deployment: a project's cursor under another valid kind gives the same line. The file stands beside
    `<absent>`: take the second look for it, read the sender's marks in its own `<send>`, where a 202 is the same stop, and
    send its deliveries as those of `<absent>`, both under the rule of several lines. `<rest>` is the `<record>` of the next
    run, with a `<told>` of its own. Where `<rest>` is empty there is no further run.
  - **Counts, at status 0 or 1:** the root holds this project. Use neither file, and take another name of the record.
  - **Any other end** says nothing of the name: go by the list of "The run".

The record is a file that the sender writes. It holds one line for each delivery that it sent to this root ahead of the copy, and for
each that it sent to a root that this data came from, by one copy or by several, ahead of the copy that was taken of that root, those
whose answer it never read among them. The deployment's record alone names those roots. The count below is of these deliveries
and no other. Start a fresh record in a private directory outside `<checked>` and `<second>`. Keep the path that this prints as `<record>`:

    record=$(mktemp "<private directory>/sender.XXXXXXXX") && printf '%s\n' "$record"

For each posted body, in send order, run exactly one extraction. Where the sender read the answer 202 ahead of the copy:

    jq -cse 'if length == 1 then .[0] | {id,feed,status:202} else error("expected one posted body") end' "<posted body>" >> "$record"

Every other delivery takes the plain line, whether its answer was another one, came later or was never read:

    jq -cse 'if length == 1 then .[0] | {id,feed} else error("expected one posted body") end' "<posted body>" >> "$record"

Good end of each of the three: status 0. At any other end the line prints its fault: leave the partial record unused,
correct the cause, and start with a fresh record from the first delivery.

The word passes over `status`, which is the sender's own mark for the class `absent`: the JSON number 202, and no text.
Where a sender marked none, write into the deployment's record that its answers were not compared. Behind the last line
count them with `wc -l < "<record>"`. Go on only where the sender's own log holds as many deliveries to those roots, each up to its copy.
There is one record for each sender that the deployment's record names. A sender with none goes by "Where no comparison is made".

The word's memory grows with the record's lines too. Three readings each on one host, by the build of `2e6014d36`, on
a root with no event, gave a peak of 361 MB at 1,048,576 lines with ids of 14 bytes, 394 MB where each line holds a short
`feed` too, and 885 MB with ids of 256. That is no bound: the stored events that the lines name add to it, beside the rows and
the tasks of the store ("Limits" of `docs/decisions/626-the-word-check-accounts-for-a-sender-s-record-of-its-deliver.md`).
Where the host lacks that room, split the record at its line ends ahead of the run, and take each part as a record of its own,
with its lines counted from 1. A part lowers the share of the lines and of their events. Each part still walks the whole store
and holds its tasks. A line with a project's name and an id of 14 bytes holds keys of 42 and 99 bytes, where a plain line
holds 22 and 22: about 115 MB more at 1,048,576 lines, by two readings and no bound
(`docs/decisions/707-the-word-check-accounts-for-a-sender-s-record-by-project.md`).

**The run.** Run the word once for each record, with both of its streams in a file that you keep:

    tod check "${checked:?}" "<record>" > "<told>" 2>&1; echo "$?"

`<record>` and `<told>` are absolute paths outside `<checked>` and `<second>`, and `<told>` is a new name at each run. The number
that this prints is the word's status, and `tail -n 1 "<told>"` prints its last line. Write both into the deployment's record,
beside the two paths. Keep the two files with it and change neither, since the rows hold no more than the numbers of the
record's lines. The word reads the record ahead of the root, takes the root's lease and changes no file.

- **Status 0,** with one line that opens with `check records=whole` and ends with `other=0 done=<n>`: each line matched a
  done task. Apply the identity check before withholding any delivery. Then go on with the next record, and at last at `<back>`.
  `hashed=<n>` on that line counts the lines that hold a `hash`, which the word compares with the event's own: no line here
  writes one.
- **Status 1 with a last line that opens with `tod check: ids=`:** ahead of it stands one line `line=<n> class=<class>` for
  each line of the record that is not `done`. Take the lines of `absent` below, on a root that holds projects the second look, "The
  marks" and "The classes", in this order, and then go on as at status 0.
- **Status 2 with `tod check: the record: `:** the word read no file of the root. Correct the record, and run the command
  again. `line <n>: ` names the first line at fault. `long` is a line past 4,096 bytes, and `many` a record past 1,048,576
  lines, which the sender splits. `form` is a line that is no JSON object, has no `id`, holds `id`, `feed`, `hash` or
  `project` twice, or holds one of them as no text, where `project` can also be null. `id` is an id of no byte or of more
  than 256. `project` is a name that is not `<owner>/<name>`, each part 1 to 100 ASCII letters, digits, `-`, `_` and `.`.
  `hash` is one of other than 64 lowercase hexadecimal digits. With no line named, `no line` is an empty file, and
  `a read failed: <kind>` one that does not open or read.
- **Status 2 with a line that opens with `usage: `:** no word ran on the root. Where the line ends with `[<record>]`, the
  shell handed over other than two values: put both in quotes, and run the command again. Any other usage line is that of a
  `tod` that takes no record, or of a mistyped word: go by "The probe".
- **Any other end** but the two of "Two ends" and `not judged: layout <n>`, an end by a signal among them: go to `<stop>`. What
  `<told>` holds then says no class.

`<n>` is the number of the line, and `sed -n '<n>p' "<record>"` prints it. Behind status 1 with the line of the counts, this
writes the record's lines of one class, here `absent`, into a new file and counts them. It reads the kept files, so it serves
behind a start on the root too, where the word is not run again:

    sed -n 's/^line=\([0-9]*\) class=absent$/\1/p' "<told>" | awk 'NR==FNR {n[$1]; next} FNR in n' - "<record>" > "<absent>"
    wc -l < "<absent>"; tail -n 1 "<told>"

`<absent>` stands beside `<told>`, under a new name at each run. **Good end:** the count is the `absent=<n>` of the last line: write it down.
At any other count one of the files did not open or is of another run: correct the paths, and run both lines again. An equal
count does not show that the two files are of one run, so go by the two paths that the deployment's record holds for it.

**A second look at each `absent` line, on a root that holds projects.** A line with the name of another
project that the root holds reads `absent` too, and no class tells it. So take this look behind the runs of all records, ahead
of any sending and ahead of the stop that a mark of 202 names. A run of `tod status` at status 0 uses the logs, so the root is then no longer as
laid, and a compartment's log of 4,096 frames or more stays beside its main file. At a refusal ahead of the stores' writes each
main file and each log that holds bytes stands as laid, and an index can change.
Take it for `<absent>` and for each `<lacking>`. Where `<absent>` holds no line there is none for it, since the word refuses a
record of no line, and the look at `other` below is owed all the same. Where the first status is another than 0 go to `<stop>`, since
`<status>` can be empty then. The last command reads the projects from the root once more, writes the lines of `<elsewhere>` anew from them
and from `<absent>`, and compares: a list that lacks a project or holds one twice can have the right count, and so can the lines of another
`<absent>`. Its `set -o pipefail` lets the last status tell a fault of each of its parts:

    env -u TOD_FRONT_FOR tod status "${checked:?}" > "<status>"; echo "$?"
    sed -n 's/^spend .* project=//p' "<status>" > "<held>"
    jq -c --rawfile held "<held>" '. as $line | ($held / "\n" - [""] + [null])[] | select(. != $line.project) | $line + {project: .}' "<absent>" > "<elsewhere>"; echo "$?"
    wc -l "<absent>" "<held>" "<elsewhere>"
    (set -o pipefail; env -u TOD_FRONT_FOR tod status "${checked:?}" | sed -n 's/^spend .* project=//p' | jq -c --rawfile held /dev/stdin '. as $line | ($held / "\n" - [""] + [null])[] | select(. != $line.project) | $line + {project: .}' "<absent>" | cmp - "<elsewhere>"); echo "$?"

**Good end:** the three statuses are 0, `cmp` prints nothing, the first count of `wc` is the one that you wrote down, and the count
of `<elsewhere>` is that of `<absent>` times that of `<held>`, or for a
`<lacking>` times one more. Then `cat "<held>"` prints each project that the root holds. At any other end correct the paths, and run all five
again, ahead of any word on `<elsewhere>`, any mark and any sending. At a second one go to `<stop>`, and so at once where the root is known
to hold a project that `<held>` lacks. On each other root, also where the deployment's record does not say, an empty `<held>` is good. Where
`<elsewhere>` then holds no line, run no word on it, and go on as where no second look was taken.
Where `<elsewhere>` would pass 1,048,576 lines, split `<absent>` at its line ends ahead of the
look, and take each part by itself, with an `<elsewhere>`, a `<told>` and a `<send>` of its own.
`<elsewhere>` holds each line once for each other place where the root can hold it. Run the
word on it as on a record, with a `<told>` of its own. A hit whose work is done has no line there: its one sign is `done=<n>` on the last
line. This prints each line of `<elsewhere>` that `<told>` does not name, with its number, as many as that `<n>`:

    awk -F '[= ]' 'NR == FNR { if ($1 == "line") n[$2]; next } !(FNR in n) { print FNR ": " $0 }' "<told>" "<elsewhere>"

- **A line reads any other class, `done` among them:** the root holds that id at the other place. Find the posts of the id in the
  sender's own log. But for a delivery with several lines, the record holds one line for each post:
  - *One post, on the other path:* the name was wrong. Send nothing for the line, and take its 202 for no stop. Correct the name from the
    deployment's record by the two lines at the end of this entry, and run the word on the corrected record.
  - *One delivery with several lines:* the hit is another of them, and their rule holds.
  - *A post on both paths:* the hit is the other delivery's, and the line stands. The command for `<send>` leaves it out, and the one behind
    that command adds it, ahead of the marks.
  - *No log shows which:* send nothing for either. Write the id of each with its project into the operator's record, and hand both over.

  With this look left out and a wrong name sent, the root
  takes a second delivery: with equal bytes its destination gets one line more at no charge, and with other bytes the wrong
  project pays a session and the destination gets a second finding under that key (each played once).

  The first line writes the corrected record, and the second counts the lines changed. `<id>` is the text behind `"id":` with
  its quotes, each `'` in it typed `'\''`. For null write `--argjson from null` or `--argjson to null`:

      jq -c --argjson id '<id>' --arg from "<former name>" --arg to "<owner>/<name>" 'if .id == $id and .project == $from then .project = $to else . end' "<record>" > "<corrected>"; echo "$?"
      jq -c . "<record>" | diff - "<corrected>" | grep -c '^>'

  **Good end:** 0, then 1. `<corrected>` is the `<record>` of the next run, and the old one stays. At any other end do not use
  it. Above 1 more lines hold both: add `and .feed == "<feed>"` behind `$from`.
- **Each line of a delivery reads `absent`:** the root holds it nowhere, which no single line shows. With the `<told>` of this
  run, this writes the lines of `<absent>` to send, by the marks and the rule of several lines, into a new file, `<send>`:

      sed -n 's/^line=\([0-9]*\) class=absent$/\1/p' "<told>" | jq -nc --slurpfile first "<absent>" --slurpfile second "<elsewhere>" 'def key: del(.project) | tojson; (reduce inputs as $n ([]; .[$n - 1] = true)) as $read | (reduce range($second | length) as $at ({}; .[$second[$at] | key] |= (. != false and $read[$at]))) as $send | $first[] | select($send[key])' > "<send>"; echo "$?"

  **Good end:** 0 with no line of `sed`. `<told>` is the one that the deployment's record holds for the run on this `<elsewhere>`, and
  `ids=<n>` on its last line is the count of `<elsewhere>`: an equal count alone is no proof. Write down `wc -l < "<send>"`. It is the
  count of `<absent>` where each line of `<elsewhere>` reads `absent`, and else a lower one, 0 only where each line of `<absent>` has a hit.
  Lines of one delivery with several stand in it together: its body is sent one time, on the path that its sender posts on now. Two posts
  of one id on two paths are sent once each, each on the path of its own line. At any other end send nothing by `<send>`
  and read no mark in it: correct the path, and run the line again. By its source jq 1.6 takes a time that grows with the square of the
  deliveries here: split a long `<absent>` as above.

  This adds the lines of two posts of one id on both paths, once, by their numbers in `<absent>` (`cat -n`), and counts `<send>`:

      added=$(printf '%s\n' '<n>' '<n>' | awk 'NR == FNR { n[$1]; next } FNR in n { print; delete n[FNR] } END { for (left in n) exit 1 }' - "<absent>") && printf '%s\n' "$added" | tee -a "<send>"; echo "$?"; wc -l < "<send>"

  **Good end:** those lines, 0, and a count that is higher by as many: write it down. A number that names no line ends it at 1, and nothing is
  added.

**The same look at a line that reads `other`,** on a root that holds projects: a wrong name reads so where its project holds another
delivery of that id. Take it behind the runs of all records and ahead of any new id, one by the identity check too. With no such line
pass it over. Write the lines into `<other>` by the two commands for `<absent>`, with `other` in the place of `absent`. Then take the
second look's commands from `tod status` on, with a new name for each file and with `<other>` in the place of `<absent>`, also where no
line read `absent`. Each end is as there. Where that `<elsewhere>` holds a line, run the word on it. Where it holds none at a good end,
run no word, and go by the first entry here:

- **Each line there reads `absent`, or there is none:** the name stands. The word looks under two sources and does not say which of them holds
  the id (`least_far`, `crates/tod/src/serve/account.rs`; played). So find in the senders' logs each body of another feed that was posted
  under this id on this path, and the source that it goes to, by the identity check. Where one goes to the source of this body, this body
  takes its new id as `other` has it. Where each goes to the other source, the root does not hold this delivery: judge it as an `absent` one,
  where its 202 is the stop. Where no log tells, send nothing, and hand both over.
- **One reads `other` too:** settle the delivery by the identity check, with no new id ahead of it.
- **One reads any other class, or has no line, so `done`:** a wrong name, or the post of that id on the other path: go by the first entry above.

No line of `<other>` goes into `<send>`, and its mark of 202 is no stop but at the first entry, as it says.

**The marks.** Read the sender's marks in `<send>`, behind its good end, or in `<absent>` where no second look was taken, ahead of any sending and of
any start but the one start of the pending layout steps. `<absent>` and `<lacking>` stay as they are, as evidence. Ahead of each of these lines
see that `wc -l` of its file is the count that you wrote down for it. A file of 0 lines is a good end only where that count is 0:

    jq -c 'select(.status == 202)' "<send>"; echo "$?"
    jq -c 'select(has("status") and .status != 202)' "<send>"; echo "$?"

**Good end:** each prints 0 as its last line. At any other status its output says nothing: correct it, and run it again. A
line that the first prints is the stop at `absent` of "The classes", and for a delivery with several lines by their rule alone. A
line that the second prints holds a mark of another form: settle with the sender what it read ahead of the copy, and act on
that. Neither shows a delivery with no mark or with one of another name.

**Identity check, at status 0 and at status 1 with counts.** Compare the original posted bodies across senders and records,
including split parts, before using a class to send or withhold a delivery. One `dst` bundle and a `dst` envelope with `body:1`
can share an id but route to `triage` and `intake` respectively. If only the bundle is present and done, both lines of `id` and
`feed` read `done`. For such a collision, use independent delivery evidence that identifies the source and body. If it does
not settle each delivery, stop before sending or withholding either one and record the unresolved ids for the operator.

A line of `id` and `feed` does not tell two bodies of one feed apart. Of the bodies that a sender posted under one id and that
go to one source, a root takes in the one that its service stored first, whatever their feeds, and drops the others. A later
body of another feed reads `other`. A later one of the same feed reads the class of the first, `spooled` and `done` among
them, behind a start too. Where its bytes are not those of the first, it takes an id of its own, as at `other`. Where they
are, it is a repeat and is not sent beside the first. Where the sender does not know which one the service stored first, hand
them to whoever owns the deployment ahead of any sending. On a root that is configured for the agent, a bundle and an empty
delivery of the feed `dst` go to one source and every other body to the other, and a start takes in the first of each. On a
root that holds projects judge the bodies of each path apart: one id on two paths is two deliveries, and the root keeps both.

**The classes.** What each class says of sending the delivery again. Beside its five the caller says what these ends mean there:

- `done` and `published` are not sent: the root ended the work, or published for it.
- `absent` is sent as `<when>` has it: no store of this root holds the id, by the line's `project`
  where it states one. There is one exception, and it is a stop. Where the first command on the marks prints a line, the
  sender read the answer 202 ahead of the copy: send nothing. A delivery with several lines is sent, and is that stop, by the rule of
  several lines alone. Where `<checked>` is no copy go to `<stop>`. Else run the word once with the same record on the root that the copy
  was made from, still stopped, and ahead of `<stop>`: `tod check "<its data directory>" "<record>"`. Its lines have the same numbers.
  - *The delivery reads `absent` there too:* the loss is older than the copy, which is no worse than its root. Hand the id over, say so, and
    start `<checked>` only once whoever owns the deployment has answered.
  - *Any other class, no line at counts (`done`), or an end with no counts:* the copy lacks it, or nothing tells. Go to `<stop>`.
- `other` is sent as `<when>` has it: the root holds the id with another feed, or with another body where the line
  holds `hash`. A root that holds an id under the same source drops a repeat of it, whatever its bytes, so such a body takes
  an id of its own there. A delivery with several lines goes by their rule.
- `spooled`, `open` and `unbound` wait: the next start takes them up. They are sent only where this root starts no more,
  and the write of an `open` one can stand at its destination already. There are three exceptions:
  - Where a bundle and an envelope of the feed `dst` were posted under one id and a start took both in, both lines read
    `unbound`, the done bundle's too, ahead of the next start and behind `tod resume`. That is no undone work.
  - While the store is paused, an `unbound` event waits for the pause to lift.
  - On a root that is configured for the agent, a `spooled` or an `unbound` body that is neither a bundle nor an empty
    delivery of the feed `dst` is never handled: the start takes a `spooled` one in as an `unbound` event and binds no task to
    it. Unless the caller names a root for it, hand it to whoever owns the deployment, with its id and its feed, and send it nowhere until
    they name one. The word prints no source, so judge by the body that was posted. The line of
    the run with no record tells which root this is, where each build that served `<checked>` or a root that its data came from ends "The probe"
    well. `cursors=1` is one that is not configured for the agent. A configured one reads 2, and one more for each project that the root held
    when the copy was taken, by the deployment's record. A lower count is a source whose cursor is gone. `tod check` passes it
    at status 0, and `tod status` prints no line for that project: hand the root to whoever owns the deployment ahead of any
    sending. At a higher count, or where another build served either, go by that record. Where it does not say, hand each such
    body to whoever owns the deployment ahead of any sending.
- `halted` and `cancelled` are settled first by whoever operates the deployment: a pause of the store, a task at the restart
  bound, or a cancel.

**Where no comparison is made.** Where a sender has no record, for that sender, where the `tod` takes none or "The probe" sends an older one here,
where the names of the root's projects cannot be found, or where the run with no record ended at a line of an older `tod`, write into
the deployment's record that this comparison was not made, apart from the reads that the word did not make. Then go on at
`<back>`, unless the caller stops there. So do at `not judged: layout <n>`, but where the caller compares behind the start of
the pending layout steps.

## What was measured

*Played* on 31 December 2026 by the release build of `0bb44927d`, once each on one host, on a made root of two projects: every command
line of this page, over a record with `done`, `absent`, `other` and `unbound`, a wrong name, a delivery with three lines and a project
that the root lacks, and three bad records, at `form`, `no line` and `a read failed: `. Once each on further roots of that kind: the
probe at an absent, an empty and a malformed file; `<send>` by the right `<told>`, by that of the first run and by none; the lines of
`<elsewhere>` with none in `<told>`; the look at `other`; and at a marked `absent` the word on the root of the copy. *Walked* on that day by
outside readers from the page of a copy and the first procedure, as written: on roots of no project, of two and of eight, once in units and
twice without. *Played outside* once each, on made roots: a split record, an older `tod` at the probe, and the entry from the page of a
first start. Earlier plays stand in "What was measured" of two pages: a comparison by a build that refuses `project` in
`a-copy-of-the-data-directory.md`, and `cursors=` in `a-start-refused-by-the-word-rows.md`. No record names the build of the two sendings
under a wrong name. *Played* on 2 January 2027 by a release build of `683f0152c` on two made roots of one host, once each: the five commands
of the second look at an `absent` line with `null`, at a made `other` one and at a `<lacking>`, on the root of no project and on that of
two, and at two and three lines of several places on the latter. The last command alone told a `sed` over a kept read with one project's
line twice or three times, a `jq` over an earlier list of one name twice, over the `<absent>` of another run and over two lines with their
projects exchanged, and a `tod status` or a `jq` of its own that was made to fail. Once each too: a `jq` at status 2, a `tod status` at
status 1, copies of the second root where a hand had taken out the cursor of one project, and of both, and an id that stands under
`intake` alone, at a line of the feed `dst` and at one of a third feed. **Not played** here: any other sending,
two posts of one id behind `added=`, and other classes and ends.
