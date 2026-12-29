# The carry word `tod carry`

## The state

A directory holds event files that a sender wrote, and they are to reach the intake of one deployment. Or a pass of
`tod carry` ended at status 1 with one line `tod carry: <text>` on standard error, or at status 2 with
`usage: tod carry <directory>`, which says that the line held no directory or more than one.

An *event file* is a regular file at any depth below the directory whose name ends in `.json`. The word passes over a
link. It reads no byte of a file as JSON: the deployment's intake judges the body.

## Set the names

    events=$(realpath -e -- "<the sender's directory>") && test -d "$events" && echo "$events" && printenv TOD_FRONT TOD_FRONT_REGION

Good end: status 0 with three lines, none of them empty: the path, the front's address and its region. `TOD_FRONT` opens
with `https://`, holds no `@`, and holds the stage where the front has one. A region does not open with `-`. Where the
path stands alone or a line is empty, a name is not in the environment: set and export it from the deployment's
configuration. Where no path is printed, correct the path. Run the command again in each new shell, since every later
command uses `events`. The word does not read `TOD_FRONT_FOR`. Name the sender's directory and never `<data>`.

Run each pass as one user, the owner of the record, who can write beside the directory, on a host whose identity the
front admits to `POST /v1/intake`. The host runs Linux on aarch64, arm, x86, x86_64 or riscv64 and shows the links under
`/proc/self/fd`. The client reads the credential itself, so no command here holds one.

## 1. The word

    tod carry "$events"

Good end: status 0 with one line on standard output that ends with `left=0`:

    carry files=<n> retired=<n> posted=<n> accepted=<n> refused=<n> left=0

`retired` counts the files that an earlier pass retired, `posted` the calls made, `accepted` the answers of 202 and
`refused` the answers of 400 and the files above 1,048,576 bytes. Compare `files` with the count that the sender wrote:
`files=0` at a wrong directory is also status 0. Where `refused` is above 0, read step 2. Where every
file of a first pass through a front is refused, suspect the front ahead of the sender: one that hands the service
another body than it was sent gives a 400 for each file. Put the front right, then take step 3. The word
removes no event file. Run it again at any time: a retired file is not posted again while its bytes stand.

A pass takes the files one at a time, in the order of their paths' bytes, and starts the client once a post. It also
reads each retired file, so its time grows with the directory. The sender decides when a retired file leaves the
directory. Step 3 can post no file that has left it.

At status 1, find the text here and do its act:

| Text behind `tod carry: ` | The counts line | Act |
|---|---|---|
| `the front or the service answered with a refusal or an error` | printed | At least one file met an answer other than 202 and the door's 400. The pass went on, at one call for each file that it could post. Read the front's own log and the service's health, then run the word again. The event may stand at the service: a repeat stores no second event, and each repeat that the service stores takes a position of the spool. Where every pass leaves the same files, read whether the front admits this host's identity. With a client of another version than 2.38.0, read whether it writes the line under "What was measured" at a 400: with another line, each refused file is left. |
| `no answer was read` | printed | A call ended with no answer, and the pass made no further call. The event may stand at the service, and a repeat stores no second event, so run the word again. Where each pass ends so, look at the host ahead of any file: the client also ends so where it finds no credential of the host and where it refuses the word's words or model. The client reads no profile, no credential file and no variable of your shell, so a call that works in your shell proves nothing here. Read that the host has its identity, that `/usr/bin/aws --version` prints 2.38.0, and that the front is in reach. The counts do not name a file at fault. Move a file out only where other evidence shows that this file alone ends the call, and keep it to post later. |
| `the client sent nothing` | printed | No call was made for the last file left. Read the names by the second command of "Which files are left": a name that is no UTF-8 or holds a control character is never posted, so have the sender rename it. A file that left or did not read is the sender's to put right. Where the names are sound, read that `/usr/bin/aws` runs and that `/var/tmp` has room and takes a new directory. |
| `the record did not take a line` | printed | The record's file system failed a write or a sync. The file's event may stand at the service. Read the space and the health of that file system, then run the word again: it posts the file again. |
| `no front is named` | none | Set the two names as above. |
| `the directory did not read` | none | Correct the path or the rights, then run the word again. |
| `the record did not read` | none | Read step 2. The word made no call. |
| `the record is another front's` | none | Line 1 of the record names the front that it stands for. Set the names of that front, or take step 3. |
| `another pass holds the record` | none | Wait for the other pass to end, then run the word again. |
| `standard output failed` | none | The pass ran and its record stands. Run the word again to read the counts. |

### Which files are left

The word prints no path. The first command lists the files whose path has no line in the record, in the word's order. The
second lists each name with a byte that does not print:

    find "${events:?}" -type f -name '*.json' -printf '%P\n' | LC_ALL=C sort | LC_ALL=C awk 'NR == FNR { if (sub(/^[^ ]+ [^ ]+ /, "") && FNR > 1) held[$0]; next } !($0 in held)' "$events.carried" - | cat -v
    find "${events:?}" -type f -name '*.json' -exec env LC_ALL=C.UTF-8 ls -bd {} + | LC_ALL=C grep '\\[^ ]'

Run both while no pass runs. A listed file is one of these: left at an answer, the file whose call ended the pass, a file
behind it, or a file that did not read. The list does not tell which, so the first one is not always the one that ended
the pass. A file whose bytes changed behind its line is posted again and stands in no list. A name that holds a line feed
stands on two rows of the first list. The second command ends at status 1 with no line where every name prints. It shows a
backslash in a name as `\\`, and such a name is sound.

## 2. The record

The record is the file `$events.carried`, beside the directory. Read the entry and its parent first, and the lines only
where the entry is a regular file:

    ls -ld -- "${events:?}.carried" "$(dirname -- "$events")"
    test ! -L "${events:?}.carried" && test -f "$events.carried" && cat -- "$events.carried"

Line 1 is `tod-carry 1 <address> <region>`. Each later line is `<outcome> <token> <path>`:

- `202`: an answer of status 202 with `v` 1 retired the file. The token is the BLAKE3 digest of its bytes.
- `400`: the client's line of a 400 with no message retired the file as refused. The token is that digest. "What was
  measured" says which other answers give that line.
- `over`: the file is above 1,048,576 bytes and was not posted. The token is its length in bytes.

The last line of a path rules. A refused file is the sender's to correct: with other bytes it is a new file, and the next
pass posts it. Where a file comes again under an `id` that the intake took before, the kernel keeps the first event of that
`id` in its source. On a service configured for the agent the body picks the source, so a corrected body that goes to the
other source is a second event under the same `id`.

At `the record did not read`, the entry or the host is at fault:

- No entry stands at the path: this user cannot make a file there. Read `test -w` on the parent as the user of the pass,
  whether the file system is mounted to be written and whether it is full. There is no record to move.
- The entry is a link or a directory (`l` or `d` in front of its mode), belongs to another user, can be written by its
  group or by others, or has a second name (a count above 1 behind its mode). The word trusts no such record. Find out
  who made it so. A line that the word did not write can retire a file that no service took, so take step 3 unless you
  know that each line is the word's. Where you know it, give the file this user, mode 0600 and its one name.
- A line has another form, or a whole line holds bytes that are no UTF-8. Correct that one line where you can, ahead of
  step 3, which posts every file again.
- The file system takes no lock, the parent cannot be read, or the host is none that "Set the names" admits.

The word changes no byte of a record that it refuses. An entry that holds no line feed at all is no record: the word
makes it anew.

## 3. A record that no longer fits

Take this step where the root behind the front was made anew or lost answered events to a power cut, where the directory
is to go to another front, where a front spoiled the bodies of a pass, or where a record cannot be corrected.

The next pass posts every file again. Each repeat that the service stores takes a position of the spool, which holds
1,048,576 in all, and behind the last one every post is answered 503. So count the files first by
`find "${events:?}" -type f -name '*.json' -printf x | wc -c`, and compare the count with `left=` of the source's `spool`
line in `tod status`. Another sender can use positions behind that read. Where too few are left, read
`the-replacement-word.md`.

Hold off whatever starts a pass, such as a timer, and wait until no pass runs. The lock below tells a pass that is
running. It does not hold off a pass that starts during the move. Then:

    at=$(date -u +%Y%m%dT%H%M%SZ) && test -f "${events:?}.carried" && test ! -L "$events.carried" && test ! -e "$events.carried-$at" && flock -n "$events.carried" mv -T -- "$events.carried" "$events.carried-$at" && sync "$(dirname -- "$events")" && echo moved

Good end: status 0 with the line `moved`. At any other end, read both names by `ls -ld -- "$events.carried"*` ahead of
the next act:

- The record stands at its old name, and no line was printed: a pass holds it, it is no regular file, or the new name was
  taken. Wait for the pass and run the command again. A link, a directory or a record that this user cannot open is moved
  by the `mv` and the `sync` of the command alone, by a user who can.
- The record stands at its old name behind a line of `flock` or `mv`: read that line. Often the parent takes no change.
- The record stands at the new name and `moved` was not printed: the sync failed. Run `sync "$(dirname -- "$events")"`
  until it ends at status 0. Without it a power cut can bring the old record back.
- `events: parameter null or not set`: run "Set the names" in this shell.

Then let passes start again. The first pass behind the move prints `retired=0`. Another count says that the old record
stands again: stop, and read both names. The kernel stores no second event where a file comes again with the same bytes
and the root holds its event.

To take a mistaken move back, while no pass ran since the move:

    test ! -e "${events:?}.carried" && test ! -L "$events.carried" && mv -T -- "$events.carried-${at:?}" "$events.carried" && sync "$(dirname -- "$events")" && echo back

Good end: status 0 with the line `back`. Where the root was made anew or lost events, leave the old record away: it
retires events that the root does not hold. Where a new record stands, leave both: the new one holds lines that the old
one lacks.

## Cleanup

A pass that was killed inside a call leaves its directory `tod-<pid>-<number>` under `/var/tmp`. It holds the client's
model and a copy of one event. The forwarded words, `tod load` and `tod drill` use names of the same form, and a drill
keeps its directory on purpose, so take one directory by its whole name:

    ls -l /proc/[0-9]*/cwd 2>/dev/null | grep -F '/var/tmp/tod-<pid>-<number>'
    test ! -e /proc/<pid> && test -f /var/tmp/tod-<pid>-<number>/event && grep -q '"Intake"' /var/tmp/tod-<pid>-<number>/.aws/models/tod-front/2026-12-19/service-2.json && rm -r -- /var/tmp/tod-<pid>-<number>

Run them as the user of the pass. Where the first command prints a line, a client still works in the directory: wait for
its end. Good end of the second: status 0 with no line. At status 1 it removed nothing: a process has that id, or the
directory is not shown to be a home of `tod carry`. Keep it then, and look again once no process has the id.

A record that step 3 moved away is kept as long as its deployment is of interest.

## What was measured

- **The word with a made client:** the cases in `crates/tod/tests/endpoints.rs` play each end of step 1, each line of the
  record and the posts to a service's own listener on loopback.
- **The client apart from the word:** on 29 December 2026, version 2.38.0 on one host (aarch64) with the word's words and
  model against a loopback peer over plain HTTP, with made credentials, one run a row. Bodies of five forms arrived equal
  by `cmp`, one of them of 1,048,576 bytes. The client ended at 0 for 202 and 200, at 254 for 400, 403, 429, 502, 503 and
  504, and at 255 for a closed connection and a read timeout. A 400 with 0 bytes gave the one line that the word takes as
  a refusal:

      aws: [ERROR]: An error occurred (400) when calling the Intake operation (reached max retries: 0):

  A 400 with a message and a 400 with an error type in a header gave other lines, which leave the file. The line does not
  prove who answered: the client takes the code from a header or from the body ahead of the HTTP status, so any answer
  outside 200 to 299 whose code reads 400 and that has no message gives it too. Measured so: 400 with `{}`, with
  `{"error":"x"}` and with one line feed; 403 with 400 in the body's `code`, `Code` or `__type` and in the headers
  `x-amzn-errortype` and `x-amzn-query-error`; 302 and 503 with 400 in the body's `code`. The service answers none of them.
  Where a layer ahead of it answers a refusal of its own in such a form, the word retires the file, so read `refused` at
  each pass and the record's `400` lines against the service's own count.

- **The commands of this page:** on 29 December 2026 on one host (aarch64), in a made directory: "Set the names", "Which
  files are left", step 2, step 3 with its way back and with a lock held, and the cleanup of a made directory.
- **A sync that fails:** a run of the binary with an injected failure of the record's sync ended at `the record did not take
  a line` with the line cut off, and the next pass wrote it.

*Not played:* the word whole with the platform's client, a front of a deployment, whether a front hands the service a body
with no content type unchanged, the same for bytes that are no UTF-8, what a deployment's layers ahead of the service
answer for a refusal of their own, the host's own identity, a power cut, the cleanup behind a killed pass, and a client of
another version.
