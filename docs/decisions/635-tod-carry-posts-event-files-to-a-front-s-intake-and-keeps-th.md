# tod carry posts event files to a front's intake and keeps the sender's rule
Area: Operator commands

`tod carry <directory>` posts each event file below a directory, bytes unchanged, to `POST /v1/intake` of the front
that the environment names, one call of the platform's client a file. A file is retired when the front accepted it, or
when it is above the intake's bound. Every other end leaves it for the next pass. A record file beside the directory
holds the retired files, so a second pass posts none of them again. This is the sender's rule of
`219-the-four-endpoints-what-each-answer-promises-and-the-sender.md`, narrowed at the 400. The call takes the road of
`381-a-command-on-a-held-root-goes-through-the-named-front.md`, called *entry 381* here. The client is
`/usr/bin/aws` (`tod::serve::CLIENT_PROGRAM`). Entry 381 weighs its road against a signer in the workspace, `curl` and
a signing proxy, and that weighing stands for this word.

Ruled on 29 December 2026. Two seats of the decision panel voted on the form at `851c01b6bb7a`. One passed it as built.
The other voted for one change: no file is retired on the client's error line, since answers that are not the door's 400
bring the client to that line too. "A refusal leaves its file" lists the answers measured. The lead took the change in,
and it is built: a refusal leaves its file, and the word reads no error text of the client. The read of the record by
lines with a bound on one line, and the accepted end as round 1 of the review panel left it, stand behind that vote and go
to the panel in a short second asking at the head that holds them.

## The word, the front and the caller

`cli::line` answers the first word `carry` itself, as it answers `replace-spool`: one argument is the directory, and any
other count prints `usage: tod carry <directory>` at status 2. `cli::Command` and `cli::parse` do not know the word, so
the operator's endpoint refuses it, and `USAGE` keeps its bytes. The word asks no lease.

`main` reads `TOD_FRONT` and `TOD_FRONT_REGION` for the word and hands them in that order to `tod::carry::carry` with
`Client::system()`. The two reads are written `std::env::var_os::<&str>("...")`, a text apart from the reads in `held`,
since the closed list of the environment's reads counts each text once. `forward::front` holds the rule for an address
and a region. `forward::named` and this word both call it. The word takes no root, so it does not read `TOD_FRONT_FOR`.

The word posts under the identity that its host runs under. The client reads that credential and signs in its own
process. The word names no principal, and this ticket builds no grant and names none.

## The files

The word resolves the directory by `canonicalize` and lists it once, at the pass's start. An event file is a regular
file at any depth whose name ends in `.json`. The files are taken in the order of their paths' bytes. A link to a file
or to a directory is passed over and not counted. The walk lists a directory through its open descriptor after checking
its name. A directory that does not read whole ends the word with no call.

The word reads each file at its turn, through an open that refuses a link and returns at once on a pipe. The opened
descriptor has to name the listed path in `/proc/self/fd`, so a directory that became a link behind the listing hands the
word no file from outside. A path that is no UTF-8 or holds a control character, and a file that is gone or does not
read, is left and counted with no call. A line feed in a name would otherwise write a second line into the record, which
could rule another file.

The listing and the opens of an event file and the record use the flags of `SINK_FLAGS` and the links under
`/proc/self/fd`. The word works on Linux on aarch64, arm, x86, x86_64 and riscv64 with `/proc` mounted. Without these
flags or the descriptor links, the listing ends at `the directory did not read` before the record opens.

## The call

One file is one call of `tod_reference_reader::Reader::post`. The bound is judged first: a file above
`Action::Intake.bound()`, 1,048,576 bytes, is never posted. `post` runs through the runner that `read` and `operate`
use, so the home's check, the fixed environment, the null device as the child's standard error, the one request a call
and the deadline of `forward::DEADLINE` are theirs. It answers the pair `Operated`, as `operate` does. The home is one
directory a call, made by `load::within` under `/var/tmp`.

- `INTAKE_MODEL`, `crates/tod-reference-reader/src/intake-model.json`, is a model of its own with the one operation
  `Intake`. It stands at `MODEL_PATH` of the call's home. Its input holds one member, `event`, a blob bound as the
  payload. Its output holds `status`, the answer's HTTP status, and `answer`, the body bound as the payload, with the one
  member `v`. The model binds no content type, so the client sends none.
- The body stands under a member of its own because the client reads a body with no payload member over the whole output:
  with `v` beside `status`, a 200 whose body was `{"status":202,"v":1}` read as a 202. Measured with this model: that
  answer reads as 200, and a 202 whose body holds a member `status`, a number or a text, reads as 202. The output proves
  the HTTP status and not who answered, so a 202 with `v` 1 of a layer ahead of the door retires its file.
- `post` writes the bytes that the word read to the file `event` of the home, which it makes with mode 0600. The client
  takes it as `--event fileb://event`, relative to its working directory, which is the home. So the bytes sent are the
  bytes whose digest the record holds, also where the sender changes its file during the call.
- The client's words are `INTAKE_ARGUMENTS`, the region, `--endpoint-url` and the front.

Three other forms of the request were measured and are not used. A request handed as one argument holds at most 131,071
bytes. A payload of the kind string turns each CRLF into LF and refuses bytes that are no UTF-8. A structure, the form
of the operator's call, arrives written anew, as an equal JSON value.

## A refusal leaves its file

At every answer outside 200 to 299 the client ends at 254, so its status does not tell a 400 from a 403 or a 503. Its
error text does not tell the door's 400 either. The client takes the code of its error line from the header
`x-amzn-errortype` or `x-amzn-query-error` or from the body's `code`, `Code` or `__type`, and from the HTTP status where
none of them stands. So each answer outside 200 to 299 whose code reads 400 and that has no message brings the client at
2.38.0 to the line that the door's 400 with 0 bytes brings it to. Measured so: 400 with `{}`, with `{"error":"x"}` and
with one line feed; 403 with 400 in one of the three members or in one of the two headers; 302 and 503 with 400 in the
body's `code`.

So every end at 254 leaves its file, and the pass goes on. The word reads no error text: the child's standard error is
the null device from its start, so no byte of that text, which can hold the caller's name, reaches a stream, a file or
the record.

The kernel stores no second event for a file that is posted twice. So a refused file that stays costs one call a pass,
and the pass's text and status tell of it. A file that is retired wrongly is an event that no triage reads. A refused
file stays in the directory until the operator takes it out or corrects what the front refuses.

## The rule

| The client's end | The file | The pass |
|---|---|---|
| status 0, and its output is an object that holds `status` 202 and `answer` with `v` 1 | retired as accepted | goes on |
| none: the file is above the bound | retired as refused with no call | goes on |
| status 0 with another output, or 254 | left | goes on |
| any other status, a signal, the deadline, or an output over `OPERATOR_BOUND` | left | makes no further call |
| the home is refused, the model or the copy is not written, or the client does not start | left | makes no further call |

Only a 202 retires a posted file. Behind an end with no answer the front may be out of reach, so the pass spends no
further deadline on it. Behind that point it opens the files that have a line in the record and no other, so the count of
the retired files holds.

## The record

The record is the file at the directory's canonical path with `.carried` appended. It is opened with no link followed,
and an entry of another kind than a regular file is refused. So is a record that belongs to another user than the pass's,
that its group or others can write, or that has a second name: its lines could be another's, and a line retires a file.
This is read on the descriptor ahead of the lock and of any change. It does not cover a parent directory that another
user can write, since that user can rename the record. It does not see a process that opened the file for writing ahead of
a change of its owner or mode, so the page replaces such a record by a copy and does not repair it. A directory above the
record that becomes a link while the word opens it can gain an empty file there, ahead of the refusal and of any call. The
word holds an exclusive lock on the record for the pass.

- Line 1 is `tod-carry 1 <address> <region>`. Each later line is `<outcome> <token> <path>` with one space between.
- The outcome is `202` or `over`. The token is the BLAKE3 digest of the posted bytes (`ContentHash::of`) in 64 lowercase
  hexadecimal digits, and for `over` the file's length in decimal. The path is the file's below the directory.
- The last line of a path rules. A `202` retires a file whose bytes have that digest, and an `over` retires a file above
  the bound. A file whose bytes differ from its line is a new file.
- The record is read under the lock line by line, in pieces of 4,096 bytes (`PIECE`), and the offset behind the last
  complete line is kept. Each complete line is validated, also one whose path the listing does not hold. The pass keeps
  the newest ruling of each listed path and drops every other line. The record as a whole has no size cap, so one that
  grew over many passes is still read.
- One line holds at most 8,260 bytes with its line end (`LINE`): 3 of the outcome, 64 of the token, two spaces, the line
  end and a path of 8,190. A listed path is a directory below the event directory, `/` and a name. The listing opens that
  directory by a path of at most 4,095 bytes, the event directory's `/` among them, so it holds at most 4,094, and 4,095
  are admitted for the name. A file whose whole path is above 4,095 bytes takes no open, so it is left and has no line.
  Line 1 holds the front's names, so where the pass's own line 1 is longer than 8,260 bytes, its length is the bound of
  line 1 alone, and each later line keeps the bound of 8,260 bytes, as the decision panel's second asking named it on
  29 December 2026.
- A line that passes the bound ends the word at `the record did not read` with no call and no byte changed, also where the
  file is another program's, and also where the line is line 1 of another front whose names are longer than this bound
  admits. The page tells that one apart.
- A record that is absent or holds no whole first line is made: line 1 and a sync of the file. So a file of another
  program at that path that ends inside the bound with no line feed loses its bytes. Each pass gives a record that it
  takes mode 0600, syncs it, so that a line which a killed pass left unsynced is synced ahead of the first call, and
  syncs the directory that holds it. Where one of these steps fails, the word ends at `the record did not read` with no
  call, and a cut or a line 1 can stand by then. A sync that failed, here or at a line, is not healed by the sync of a
  later pass. Each later line is one write and one sync ahead of the next call.
- A last line with no line end that ends inside the bound is a cut write, whatever its bytes are. It is dropped at the
  read and cut off ahead of any append. A line whose write or sync failed is cut off at once, so the next pass posts its
  file again. Where that cut fails too, or the pass is killed ahead of it, a whole line can stand unproven: the next pass
  takes it, retires its file with no post, and does not prove it. The line was written behind a 202 or for a file above
  the bound, so what a power cut can then cost is the line and a repeat of the post.
- A line of another form or of another outcome, or a record of another front, ends the word at status 1 with no call and
  no byte changed.
- No pass removes a line whose write and sync succeeded.

## The lines and the statuses

Where the pass ran, one line goes to standard output:

    carry files=<n> retired=<n> posted=<n> accepted=<n> refused=<n> left=<n>

`files` is the sum of `retired`, `accepted`, `refused` and `left`. `retired` counts the files that the record had
retired already, `posted` the calls made and `refused` the files above the bound. A file that the front refused counts in
`left`. Status 0 requires `left=0` and successful cleanup. Otherwise the status is 1, with one line on standard error behind `tod carry: ` for the
last file left at its turn:

| Line | When |
|---|---|
| `the front or the service answered with a refusal or an error` | behind an answer that is no accepted end |
| `no answer was read` | behind a call with no answer |
| `the client sent nothing` | no call was made |
| `the record did not take a line` | the record's write or its sync failed, which ends the calls |
| `the client's home was not removed` | removing the call's directory failed; the pass keeps the call's outcome and makes no further call |

The first three texts are the ticket's. The fourth is this decision's: the front may have accepted the file, so none of
the three is true there. The files behind the pass's end count as left and choose no line.

These end the word at status 1 with nothing on standard output: `no front is named`, `the directory did not read`,
`the record did not read`, `the record is another front's` and `another pass holds the record`. A failed write of
standard output prints `standard output failed` at status 1, as the other words do.

No line holds a path or a byte of a file.

## Once, and no root

A retired file is posted by no later pass while its bytes stand. A pass killed between a 202 and its line posts the file
again. The kernel stores no second event for a source and key, and the repeat takes one position of the spool.

The word opens no entry of a data directory, takes no lease and binds no socket.

## The forms weighed against the word

- **A sender that posts to each front.** Each sender would hold a signing client, each front's address and a record of
  its own. The rule on 202 would be built once a sender.
- **A service that reads a directory.** A service would take events from a path that no gate stands before, and its
  loop would gain file work. The intake keeps one way in, whose caller the front names.
- **A function on a store's notification.** A deployment would hold a store, a function and their grants for each front.
  A notification can come twice, so the function would need the same record.

## The limits, and what is not measured

- A record stands for one front and the root behind it. Where that root is made anew, the operator moves the record away
  first, and the next pass posts every file again.
- Under a front that refuses every post, a pass costs one call a file, and a single refused file costs one call at every
  pass until it leaves the directory. Where such an answer comes late, the calls add up, each at most the 40 s of
  `forward::DEADLINE`, and the pass holds the record's lock for all of them. The service may have stored an event behind
  such an answer. Each repeat that the service stores takes one more position of the spool.
- Files are posted one at a time, each with a client start of its own, so a pass's time grows with the files left. Entry
  381 gives about 0.3 s for the operator's call on loopback. The time of a file under `tod carry` was not measured.
- A pass opens and reads every listed file, also where it posts nothing, since the digest decides. Its time grows with the
  directory, and it holds the record's lock for that time.
- A pass keeps the listing in memory, with the newest ruling of each listed path and one file's bytes at a time. The
  listing has no bound. The record grows by a line for each retirement, with no bound of its own.
- A file that a pass reads while its sender still writes it can be posted cut. A refused one stays, and the next pass
  posts the whole file. A sender that writes under another name and then renames avoids the extra post.
- A pass that is killed inside a call leaves the call's home, with the model and the copy of the event, under `/var/tmp`.
- A record's line is synced, and the 202 behind it holds across a kill of the service and claims nothing for a power cut,
  as `219-the-four-endpoints-what-each-answer-promises-and-the-sender.md` states. An event that the service's host loses
  so stays retired here until the operator moves the record away.
- A file whose call never gets an answer ends each pass at its place, and the files behind it wait. Where the service
  stored its event, each pass takes one more position of the spool.
- The case `a_failed_sync_of_the_record_or_of_its_directory_ends_the_pass` has the system refuse the sync of a written
  line, of a standing record and of its directory. It shows that each sync is asked for and that its failure is handled,
  and nothing on a power cut. No case shows a cut that fails behind a failed sync. The case of another user's record hands
  the check another user's number: no file of a second user was played.
- The word did not run whole with the platform's client: the cases run it with a made client, and the client ran apart
  with the word's words and model against a loopback peer. The first run whole is the play of the page of issue 636.

Not measured: the same call over the network to a deployment's front; whether a front hands the door a body with no
content type unchanged; the same for bytes that are no UTF-8; a client of another version than 2.38.0. No deployment's
front was measured.

## The sentences this decision narrows

Each is quoted whole, and each landed file keeps its bytes. Entry 381 is
`381-a-command-on-a-held-root-goes-through-the-named-front.md`.

- Entry 381: "`operate` writes the client's service model of the one operation, `MODEL` of
  `crates/tod-reference-reader/src/operator-model.json`, at `.aws/models/tod-front/2026-12-19/service-2.json` under the
  call's home, where the client loads an added model, so the client takes the words `tod-front operator`." It stands for
  `operate`. Narrowed: `post` writes a second model, `INTAKE_MODEL`, at the same path of its own call's home, so the
  front has two operations in two models and no home holds both.
- Entry 381: "`main` reads `TOD_FRONT_FOR`, `TOD_FRONT` and `TOD_FRONT_REGION`, each once, on a held root alone, and hands
  them in that order to `tod::forward::held` with `Client::system()`." Narrowed: `main` reads the last two for `tod carry`
  too, with no root and no lease asked.
- Entry 381: "Narrowed: `Reader` holds two functions, `read` and `operate`, over one runner." Narrowed: it holds three,
  with `post`, over the same runner.
- Entry 381: "And the three names are trusted as the deployment's configuration: they hold a path, an address and a
  region, none of them a secret, and they cannot change the program or the request's body, but a wrong address receives
  one request signed for that address's host, with the role's session token in a header and no secret key." It stands for
  a command on a held root. Narrowed for `tod carry`: a wrong address receives one such request for each file that the
  pass posts, with the event's bytes as its body, and a 202 with `v` 1 from it retires the file. Line 1 of the record names
  that address, so a later pass under the right one ends with no call.
- Entry 381, on `218-the-reader-of-referenced-values-is-a-child-of-the-platform-s.md`: "Narrowed: `operate` makes that
  check ahead of its own write of the model, so at the start of its child the one entry under `.aws/models` is its own."
  and "Narrowed in the same way: `operate` checks the resolved home ahead of its write, and writes the model under it
  ahead of the start." Narrowed: `post` does the same with its own model, and writes the file `event` of the home there
  too.
- Entry 381: "Narrowed: the crate's role is reading referenced values and making the operator's call through the client,
  whose output it accepts up to 1,048,576 bytes; it still depends on no workspace crate and forbids unsafe code."
  Narrowed: the crate also makes the intake's call of `tod carry` through the client, with the same bound on its output.
- Entry 381: "Narrowed: `main` reads four names, `TMPDIR` for the load and the drill, and `TOD_FRONT_FOR`, `TOD_FRONT` and
  `TOD_FRONT_REGION` for a command on a held root alone." Narrowed: `main` reads `TOD_FRONT` and `TOD_FRONT_REGION` for
  `tod carry` too. `TOD_FRONT_FOR` stays with the held root alone.
- `219-the-four-endpoints-what-each-answer-promises-and-the-sender.md`: "The repository's side assumes the sender's rule:
  only 202 retires an event at its sender, and 400 retires it as refused." Narrowed for `tod carry` alone: a 400 leaves
  the file, since the client's end does not tell the door's 400 from another answer, so each pass sends the event again
  until the operator takes the file out of the directory. That only a 202 retires a posted event stands. So does the
  sentence behind it, on every other outcome.

The child of `post` has the null device as its standard error, and the word reads the child's exit status and output and
nothing else. So the sentences of entry 381, of `544-a-model-call-starts-the-platform-s-client-as-one-child.md` and of
`218-the-reader-of-referenced-values-is-a-child-of-the-platform-s.md` on the error text and the null device stand for
this call too.

An entry that counts the binary's words, the reads of the environment in `main` or the names of
`the_sources_read_the_environment_by_the_closed_list_alone` counts this word's beside them. That list gains two rows,
`std::env::var_os::<&str>("TOD_FRONT")` and `std::env::var_os::<&str>("TOD_FRONT_REGION")`.
