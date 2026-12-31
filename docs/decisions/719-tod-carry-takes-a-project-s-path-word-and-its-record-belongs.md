# tod carry takes a project's path word, and its record belongs to one path
Area: Operator commands

Ticket 719. On a root that serves projects the admitted path alone picks the project under which an event is stored,
bound and charged (`606-one-intake-path-a-project-behind-the-gate-and-the-path-alone.md`, *file 606* here). `tod carry`
of `635-tod-carry-posts-event-files-to-a-front-s-intake-and-keeps-th.md`, *file 635* here, posted to `/v1/intake` and to
no other path. Where every project has a path word, that path answers 403 and each file is left. Where one project has
none, each carried file is stored under that project, whichever sender wrote it, and the pass ends as good.

From this change on the word takes the path word of a project as an optional last word. It posts to that project's path,
and its record belongs to that path. A pass with no path word keeps each byte of file 635: the client's words, the model,
the record, the lines and the statuses. The one line that changes for it is the usage line.

## The word's line

`tod carry <directory> [<path word>]`. The rule of a path word is the one that a start judges `TOD_PROJECTS` by: 1 to 64
bytes of lowercase ASCII letters, digits and `-`. The function `worded` holds it. It stands in
`crates/tod/src/triage/projects.rs` beside `named`, where a build with no store features reaches it. Four functions call
it: `line` of `cli.rs`, the start's `project` of `serve/projects.rs`, and in `carry.rs` the word's own `carry`, which
ends at the usage line ahead of any read for each caller, and `named`, which reads line 1 of a record.

A path word outside the rule, an empty one among them, and a third word print
`usage: tod carry <directory> [<path word>]` at status 2, with no file read. So an operator's variable that is empty and
quoted ends the pass and does not send the files to `/v1/intake`.

The word does not ask whether the front or the root knows the path word. The answer tells: the root's gate answers 403 to
a path that no project has, and the word leaves the file, as at each refusal.

## The call

With a path word the client posts to `/v1/intake/<path word>`. `Reader::post` takes the path word or none. With one, the
model that it writes for that call is `INTAKE_MODEL` with `/v1/intake/<path word>` as its one `requestUri`. With none it
writes `INTAKE_MODEL` itself.

- The client's words at one front are the same with a path word and without one, so no word of the client's process names
  the path. The line of `tod carry` itself holds the path word, and the list of processes shows it there for the length
  of a pass.
- `post` takes the judged word and no path. The crate `tod-reference-reader` depends on no workspace crate, so it cannot
  reach the rule, and its caller judges the word first. No byte that the rule admits is escaped in JSON or in a request's
  path, so `post` writes the word as it stands.

## The record belongs to one path

Line 1 of the record is `tod-carry 1 <address> <region>`, and with a path word
`tod-carry 1 <address> <region> <path word>`. A region holds no space (`forward::front`), so each line has one reading. A
record with no path word is one of `/v1/intake`, so each record made before this change stays valid under a pass with no
path word.

A record holds what one path took. A file that `/v1/intake` retired is no file that the project `beta` holds, so a pass
that took the record of the other path would retire it unsent. The pass judges line 1 in this order, ahead of any call and
of any change of the record:

1. The form. Another opening, a front outside the rule of `forward::front` or a last part outside the rule of a path word
   ends at `the record did not read`.
2. The front. Another address or region ends at `the record is another front's`, whatever the path is.
3. The path. Another path word, or a path word on one side alone, ends at `the record is another path's`. Each comparison
   is of whole words, so `bet` and `beta` are two paths.

The third line is new. It is a line of its own because its act differs: the operator gives the word that line 1 names,
where the other line asks for the front's names.

**Beside a build of file 635.** It reads all behind the address as the region, and a region with a space is outside its
rule. So it ends at `the record did not read` on a record with a path word, with no call and no byte changed. It takes a
record with no path word as before, and this build takes that build's record. Each was run once on 30 December 2026, with
a build of `030b7999ccc6`, on a directory whose one file is above the bound.

## The forms weighed

- **A second operation of the model, with the word as a label of its `requestUri`.** The client takes the value of a label
  as a parameter of the command. The path would then stand in the client's words too, and the client would take two
  commands for one act.
- **The path in `TOD_FRONT`.** The path of that address is the front's own stage, and the client puts the operation's
  `requestUri` behind it. The same name also serves the operator's words on a held root, which would then miss
  `/v1/operator`.
- **A name of the environment.** It would stand in no usage line, and a value left over in a shell would send a directory
  to another project with no sign. A last word is seen where the pass is started.

## What stays out

- One pass serves one path. An operator with two projects runs two passes over two directories.
- No directory names its project, and the word reads no configuration of the service.

## The sentences this decision narrows

Each is quoted whole from file 635, which keeps its bytes.

- "`tod carry <directory>` posts each event file below a directory, bytes unchanged, to `POST /v1/intake` of the front
  that the environment names, one call of the platform's client a file." Narrowed: with a path word it posts to
  `POST /v1/intake/<path word>` of that front.
- "`cli::line` answers the first word `carry` itself, as it answers `replace-spool`: one argument is the directory, and any
  other count prints `usage: tod carry <directory>` at status 2." Narrowed: a second argument is the path word. A path
  word outside the rule and any other count print `usage: tod carry <directory> [<path word>]` at status 2.
- "It stands at `MODEL_PATH` of the call's home.", of `INTAKE_MODEL`. Narrowed: with a path word the model at that place is
  `INTAKE_MODEL` with that word's path as its `requestUri`. Its operation, its shapes and its place stand.
- "The kernel stores no second event for a file that is posted twice." Narrowed: twice to one project. A file posted to the
  paths of two projects can be an event at each.
- "Line 1 is `tod-carry 1 <address> <region>`." Narrowed: that is line 1 of a pass with no path word. With one it is
  `tod-carry 1 <address> <region> <path word>`.
- "Line 1 holds the front's names, so where the pass's own line 1 is longer than 8,260 bytes, its length is the bound of
  line 1 alone, and each later line keeps the bound of 8,260 bytes, as the decision panel's second asking named it on
  29 December 2026." Narrowed: line 1 holds the path word too, and its length counts in that bound.
- "A line that passes the bound ends the word at `the record did not read` with no call and no byte changed, also where the
  file is another program's, and also where the line is line 1 of another front whose names are longer than this bound
  admits." Narrowed: also where the line is line 1 of the same front with a longer path word, on a front whose line 1
  passes 8,260 bytes. The page tells that one apart too.
- "A line of another form or of another outcome, or a record of another front, ends the word at status 1 with no call and
  no byte changed." Narrowed: so does a record of another path.
- "These end the word at status 1 with nothing on standard output: `no front is named`, `the directory did not read`,
  `the record did not read`, `the record is another front's` and `another pass holds the record`." Narrowed: and
  `the record is another path's`.
- "A retired file is posted by no later pass while its bytes stand." Narrowed: by no later pass to the same path. A pass
  to another path makes no call while the record stands, and posts each file once the record is moved away.
- "A record stands for one front and the root behind it." Narrowed: it stands for one path of one front and the root
  behind it.

File 606 says of a path word: "No stored row, report line, health member, refusal or log line holds one, so a start cannot
tell that a word moved from one project to another (SL5)." It stands. The record is a file of the sender's host and no row
of the service.

## The limits, and what is not measured

- The record holds the path word and no project's name. Where a deployment gives the word to another project, the record
  still fits the path, and its lines retire files that the new project never got. No line tells of it, as no start tells
  of a moved word (SL5 of file 606). The operator moves the record away with such a change.
- With no path word on a root that serves projects, a pass posts to the one project that has no word, whichever sender
  wrote the files. The word cannot see it, since it reads no configuration of the service. The page says it.
- A mistyped path word that the rule admits, `--help` among them, is posted to. Where no project has that word, the gate
  answers 403 and each file is left. Where another project has it and the front admits the host to that path, that
  project takes the files, and no line tells of it. The record that the pass made names that word, so a pass with the
  right word ends at `the record is another path's` until the operator moves the record away.
- The cases run the word with a made client, which reads the path from the model of its call's home. The word with a path
  word did not run with the platform's client, and no deployment's front was measured.
