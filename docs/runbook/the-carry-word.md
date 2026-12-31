# The carry word `tod carry`

## The state

A directory holds event files that a sender wrote, and they are to reach the intake of one deployment, at `/v1/intake` or
at the path of one project. Or a pass of `tod carry` ended at status 1 with one line `tod carry: <text>` on standard
error, or at status 2 with `usage: tod carry <directory> [<path word>]`, which says that the line held no directory, a
path word outside its rule or a third word.

An *event file* is a regular file at any depth below the directory whose name ends in `.json`. The word passes over a
link. It reads no byte of a file as JSON: the deployment's intake judges the body. Where a body names a build, its sender
writes it in one spelling, the commit's 40 hexadecimal digits in lower case: another spelling is another build to every
reader of the reports (`finding`, `crates/tod-core/src/ports/failure_bundles.rs`; not played).

## Set the names

    set --; IFS= read -r -d '' events < <(realpath -ez -- "<the sender's directory>") && test -d "$events" && printf '%q\n' "$events" && printenv TOD_FRONT TOD_FRONT_REGION

Run this command in Bash. Good end: status 0 with three nonempty lines: the shell-quoted path, the front's address and its region. `TOD_FRONT` opens
with `https://`, holds no `@`, and holds the stage where the front has one. A region does not open with `-`. Where the
path stands alone or a line is empty, a name is not in the environment: set and export it from the deployment's
configuration. Where no path is printed, correct the path. The word does not read `TOD_FRONT_FOR`. Name the sender's
directory and never `<data>`.

    word='<path word>' && set -- "${events:?}" ${word:+"$word"} && printf '%q to /v1/intake%s\n' "$1" "${2:+/$2}"

The *path word* is 1 to 64 bytes of lowercase letters, digits and `-`: the last part of the sender's path where the root
serves projects (point 2 of `a-configured-root-gains-projects.md`). Leave it empty, as `word=''`, for `/v1/intake`. Good
end: one line with the directory and its sender's path, both as the deployment's record has them. Compare both here: the
second command alone names the directory that the first one read last. Where no record stands beside a directory, a pass
takes each path word inside the rule and tells no wrong one. On a root that serves projects, a pass with no path word
lands each file under the one project that has none, whichever sender wrote it, and no line of the word tells of it.
Where every project has a path word, that pass lands no file: each post is answered 403, and each file is left.

Run both commands again for each directory and in each new shell, since every later command uses `events`. The first one
takes the earlier pair away, so that step 1 starts no pass for a new directory until the second one has run.

Run each pass as one user, the owner of the record, who can write beside the directory, on a host whose identity the
front admits to `POST /v1/intake`, or with a path word to `POST /v1/intake/<path word>`. The host runs Linux on aarch64,
arm, x86, x86_64 or riscv64 and shows the links under `/proc/self/fd`. The client reads the credential itself, so no
command here holds one.

## 1. The word

    tod carry "$@"

Type it as it stands: `"$@"` is the pair of "Set the names", for `/v1/intake` the directory alone. With no pair set,
`tod carry` prints its usage line, reads no file and makes no call: take "Set the names" again. If a pair with a path
word ends at `usage: tod carry <directory>` alone, no call was made: run a build that has issue 719's change.

Good end: status 0 with one line on standard output that ends with `left=0`:

    carry files=<n> retired=<n> posted=<n> accepted=<n> refused=<n> left=0

`retired` counts the files that an earlier pass retired, `posted` the calls made, `accepted` the answers of status 202
with `v` 1 that the record took, and `refused` the files above 1,048,576 bytes that it took, which are not posted. A
file that the front refused counts in `left`. Compare `files` with the count that the sender wrote: `files=0` at a
wrong directory is also status 0. Where `refused` is above 0, read step 2. The word removes no event file. Run it again
at any time: a retired file is not posted again while its bytes stand.

A pass takes the files one at a time, in the order of their paths' bytes, and starts the client once a post. It also
reads each retired file, so its time grows with the directory. The sender decides when a retired file leaves the
directory. Step 3 can post no file that has left it.

At status 1, find the text here and do its act. Each new run posts the files left again. The event of a file that was
posted may stand at the service by then. A repeat with the same bytes to the same path of the same front stores no second
event while the root holds the first one and the path still stands for the same project, or for none on a root with no
project. It can be a second event, charged anew, where the path word was given to another project since, where
`/v1/intake` went to another project, and where the root gained its first project since (SL5 and SL7 of
`docs/decisions/606-one-intake-path-a-project-behind-the-gate-and-the-path-alone.md`). Where the root holds a report of that
failure already, such an event ends as a `repeat` that cites it, at no charge, and its project gets no `new` report.

| Text behind `tod carry: ` | The counts line | Act |
|---|---|---|
| `the front or the service answered with a refusal or an error` | printed | At least one file met an answer that is no 202 with `v` 1: a refusal, an error, a 200, or a 202 with another body. The pass went on, at one call for each file that it could post. Read the front's own log and the service's health, then run the word again. Where every pass leaves the same files, take "A file that the front refuses". |
| `no answer was read` | printed | A call ended with no answer, and the pass made no further call. Run the word again. Where each pass ends so, look at the host ahead of any file: the client also ends so where it finds no credential of the host and where it refuses the word's words or model. The client reads no profile, no credential file and no variable of your shell, so a call that works in your shell proves nothing here. Read that the host has its identity, that `/usr/bin/aws --version` prints 2.38.0, and that the front is in reach. The counts do not name a file at fault. Move a file out only where other evidence shows that this file alone ends the call, and keep it to post later. |
| `the client sent nothing` | printed | No call was made for the last file left. Read the third and the fourth list of "Which files are left": a name that is no UTF-8 or holds a control character is never posted, so have the sender rename it. A file that left or did not read is the sender's to put right. Where both lists are sound, read that `/usr/bin/aws` runs and that `/var/tmp` has room and takes a new directory. |
| `the record did not take a line` | printed | The record's file system failed a write or a sync, and the pass made no further call. Read the space and the health of that file system ahead of the next run. The word cuts a failed line off, and the next pass then posts its file again. Where that cut failed too, a whole line can stand: the next pass counts its file as retired with no post, and no later sync proves the line. |
| `the client's home was not removed` | printed | The pass stopped because its private directory could not be removed. An acceptance already recorded still counts. Check the files and permissions under the call's home before removing it, even when `left=0`. |
| `no front is named` | none | Set the two names as above. |
| `the directory did not read` | none | Run `find "${events:?}" -type d > /dev/null` as the user of the pass: each line on standard error names a directory that does not read. Correct the path or the rights, then run the word again. |
| `the record did not read` | none | Read step 2. The word made no call. |
| `the record is another front's` | none | Line 1 of the record names the front that it stands for. Set the names of that front, or take step 3. |
| `the record is another path's` | none | Line 1 of the record names the path that it stands for, by the read of step 2. Where that path is the sender's, run the second command of "Set the names" with the path word that line 1 names, or with an empty one where it names none, and run the word again. Else keep passes held off and take step 3, which says which files leave the directory first. Never edit line 1. |
| `another pass holds the record` | none | Read "A pass that runs", then run the word again. |
| `standard output failed` | none | The pass ran and its record stands. Run the word again, which posts the files left and prints the counts. |

### Which files are left

The word prints no path. These four lists do, on a host with the GNU tools. Run them as the user of the pass and while no
pass runs ("A pass that runs").

**First, the files whose path has no line in the record,** in the word's order:

    test -f "${events:?}.carried" && find "$events" -type f -name '*.json' -printf '%P\n' | LC_ALL=C sort | LC_ALL=C awk 'FILENAME == ARGV[1] { if (sub(/^[^ ]+ [^ ]+ /, "") && FNR > 1) held[$0]; next } !($0 in held)' "$events.carried" - | cat -v

Status 1 with no line: no record stands, so every file is left. A listed file was left at an answer, ended the pass, stood
behind that end or did not read. The list does not tell which. A name that holds a line feed stands on two rows, and a
byte outside ASCII shows as `M-` and a character. An empty list says that every path has a line and not that no file is
left: read the second list then.

**Second, the files that changed behind their line,** which the next pass posts:

    test -f "${events:?}.carried" && find "$events" -type f -name '*.json' -printf '%P\n' | LC_ALL=C awk 'FILENAME == ARGV[1] { if (FNR > 1) { sum = $1 == "202" ? $2 : ""; sub(/^[^ ]+ [^ ]+ /, ""); due[$0] = sum } next } due[$0] { print due[$0] "  " $0 }' "$events.carried" - | (cd -- "$events" && b3sum --check --quiet -)
    test -f "${events:?}.carried" && find "$events" -type f -name '*.json' -size -1048577c -printf '%P\n' | LC_ALL=C awk 'FILENAME == ARGV[1] { if (FNR > 1) { over = $1 == "over"; sub(/^[^ ]+ [^ ]+ /, ""); due[$0] = over } next } due[$0]' "$events.carried" - | cat -v

The first command takes the newest line of each path and prints `<path>: FAILED` where the file's bytes are not the
retired ones. It needs `b3sum`, the BLAKE3 project's own program, which a base system does not hold. With none it ends at
`b3sum: command not found`, and no list names a file that was written anew behind its `202` line: the next pass posts it, as
it should. Go on with the second, which prints the
files that were above the bound and no longer are. A file found so changed since its line. That alone is no refusal, since
a pass that ended early may not have reached it.

**Third, the names with a byte that does not print:**

    test -d "${events:?}" && find "$events" -type f -name '*.json' -exec env LC_ALL=C.UTF-8 ls -bd {} + | LC_ALL=C grep '\\[^ ]'

Status 1 with no line: every name prints. The list needs the locale `C.UTF-8`, which stands where
`env LC_ALL=C.UTF-8 locale charmap` prints `UTF-8`. Without it the command also lists each sound name that holds a
character outside ASCII, by octal escapes. A backslash in a name shows as `\\`, and such a name is sound.

**Fourth, the files that this user cannot read:**

    test -d "${events:?}" && find "$events" -type f -name '*.json' ! -readable -printf '%P\n' | cat -v

The status of each list is that of its last command. So a directory that did not read shows as a line of `find` on
standard error alone, and the list is then short.

### A pass that runs

A pass holds the record from the end of its listing to its own end. It waits up to 40 s for each call, makes one call
behind the other and reads every listed file, so its time has no fixed bound. Hold off whatever starts a pass, such as a
timer, ahead of any wait. Then take *the read of the holders* (`README.md`) at the record:

    fuser -v "${events:?}.carried"

Each row names a process that has the record open: a pass is one whose command is `tod`. A pass that still lists the
directory has not opened the record, and without root's rights the read can miss a pass of another user. So status 1 with
no row is no proof that none runs: read again a little later.

A pass can be ended: stop the unit that started it, or `kill <pid>` a pass that you started. The lines that it wrote stand,
and the next pass posts the file of its last call again: a kill between a post and its line sends that one file twice
to its own path. The client that it started works on and can still deliver it: wait for its end too, by "Cleanup".

### A file that the front refuses

A refused file stays in the directory. Each pass posts it again, at one call, and ends at status 1. The line is the first
text of the table where that file is the last one left. The word does not say which refusal it met. Where every file stays,
suspect the front ahead of the sender: read whether the path of "Set the names" is this sender's, whether the front admits
this host's identity to it, and whether it hands the service the body that it was sent. Where the front's log shows a 202
for the files that stay, the events stand at the service: read whether the front hands back the service's answer with its
body `{"v":1}`, and whether `/usr/bin/aws --version` prints 2.38.0.

Where single files stay while others are accepted, find each one by the first two lists of "Which files are left". A file
that was retired once and then written anew stands in the second alone. Read it against the event's form, which
`docs/decisions/219-the-four-endpoints-what-each-answer-promises-and-the-sender.md` gives under `POST /v1/intake`: the
service answers 400 to a body that it will never take. Do one act while no pass runs. Good end: a pass with `left=0`.

- Take the file out of the directory, and keep it for its sender.
- Correct what the front refuses: have the sender write the file anew, or put the front right. The next pass posts it.

## 2. The record

The record is the file `$events.carried`, beside the directory. Read the entry and its parent first, and the lines only
where the entry is a regular file:

    ls -ld -- "${events:?}.carried" "$(dirname -- "$events")"
    test ! -L "${events:?}.carried" && test -f "$events.carried" && cat -- "$events.carried"

Line 1 is `tod-carry 1 <address> <region>` for the path `/v1/intake`, and with a path word it is
`tod-carry 1 <address> <region> <path word>` for `/v1/intake/<path word>`. Each later line is `<outcome> <token> <path>`:

- `202`: an answer of status 202 with `v` 1 retired the file. The token is the BLAKE3 digest of its bytes.
- `over`: the file is above 1,048,576 bytes and was not posted. The token is its length in bytes.

The last line of a path rules. A file that the front refused has no line for that refusal. A file above the bound is the
sender's to correct: with 1,048,576 bytes or fewer the next pass posts it. Where a file comes again under an `id` that the
intake took before, the kernel keeps the first event of that `id` in its source. On a service configured for the agent the
body picks the source, so a corrected body that goes to the other source is a second event under the same `id`.

At `the record did not read`, the entry or the host is at fault. Find the state of the entry here:

- No entry stands at the path: this user cannot make a file there. Read `test -w` on the parent as the user of the pass,
  whether the file system is mounted to be written and whether it is full. There is no record to move.
- The entry is a link or a directory (`l` or `d` in front of its mode), belongs to another user, can be written by its
  group or by others, or has a second name (a count above 1 behind its mode). The word trusts no such record. Find out
  who made it so. A line that the word did not write can retire a file that no service took, so take step 3 unless you
  know that each line is the word's. Where you know it and the entry is a regular file, take "A copy in the record's
  place". A new owner or mode on the old file is not enough: a process that opened it before can still write to it.
- The entry is a regular file of this user with one name that no group and no other can write, and its mode lacks the
  owner's read or write bit. The word opens the record for both. Run `chmod 600 -- "${events:?}.carried"`, then run the
  word again.
- A line behind line 1 has another form or another outcome, a whole line holds bytes that are no UTF-8, or a line is
  longer than 8,260 bytes with its line end, also where its line end is missing. Find the line by the read below and
  correct it by "A copy in the record's place", ahead of step 3, which posts every file again. Where the long line is
  line 1, read it whole by the `cat` above, since the print of one line below cuts at 200 characters: with five parts it
  ends in the path word, and with four it names none. Where it names this front and this path, it is no fault, since its
  length is the bound of line 1 alone and each later line keeps the bound of 8,260 bytes; where it names another front,
  it is no fault either: take the act of `the record is another front's`; where it names this front and another path
  word, take the act of `the record is another path's`.
- Line 1 has another form and its line end: the read below prints `1: another form`. Take step 3. No edit of line 1 is
  safe, and without it the next line is read as line 1.
- Line 1 is sound and names a path word, and `tod carry` with nothing behind it prints the shorter usage line of step 1:
  run a later build. Step 3 would post every file again.
- The entry is empty or each of its lines is sound, and none of the above holds: the file system failed at the pass's
  start. It is mounted to be read alone, or a change of the mode, a cut, the write of line 1 or a sync failed. Read the
  mount, the space and the health of that file system, then run the word again. Step 3 cures nothing here. A later sync
  does not prove what a failed one left, so a power cut can still take lines, whose files are then posted again.
- The file system takes no lock, `test -r` on the parent fails for the user of the pass, or the host is none that "Set
  the names" admits.

This read prints the number of each line at fault, first by its form and then by its bytes:

    test ! -L "${events:?}.carried" && test -f "$events.carried" && LC_ALL=C awk 'length($0) > 8259 { print FNR ": too long"; next } FNR == 1 && !/^tod-carry 1 https:\/\/[!-?A-~]* [!-,.-~][!-~]*( [a-z0-9-]{1,64})?$/ { print "1: another form" } FNR > 1 && (!/^(202 [0-9a-f]{64}|over (0|[1-9][0-9]*)) .*\.json$/ || /[\001-\037\177]/ || /\302[\200-\237]/) { print FNR ": another form" }' "$events.carried"
    test ! -L "${events:?}.carried" && test -f "$events.carried" && LC_ALL=C.UTF-8 grep -naxv '.*' -- "$events.carried" | cut -d : -f 1

The second command needs the locale `C.UTF-8`, as the third list of step 1 does. Print one line by
`sed -n '<number>p' -- "${events:?}.carried" | cut -c 1-200 | cat -v`. A last line with no line end that is no longer than
8,260 bytes is no fault, line 1 among them: the word drops it. The two commands are a screen, and the word's own read
decides. They judge no form of a line that is too long.

A record that the word refuses for its kind, its owner, its mode, its names, its lock, its front, its path or a line keeps
every byte. Where the file system failed at the pass's start, the record can have mode 0600 by then, a last line with no
line end can be cut off, and an entry with no whole first line can hold line 1 or nothing. Whole lines of earlier passes
stay. An entry of at most 8,260 bytes that holds no line feed at all is no record: the word makes it anew.

### A copy in the record's place

Take a copy to correct a line, or to keep the lines of a record that another user could write. Hold off whatever starts a
pass and wait until none runs ("A pass that runs"), from here until the copy stands at the record's name. Run this as the
user of the pass:

    test ! -L "${events:?}.carried" && test -f "$events.carried" && from=$(mktemp -- "$events.copy.XXXXXX") && cat -- "$events.carried" > "$from" && echo "$from"

Good end: status 0 with the name of the copy, a new file of this user with mode 0600. It keeps other users out only
where no other user can write the parent directory. Where this user cannot read the record, a user who can prints it
into the file that `mktemp` made.

1. Read every line of the copy, and not of the old record, which another process may still write. Correct the line at
   fault. Where you do not know its true form, take the line out by its number in the copy. Take all such lines out in one
   command, each number once, since a removal moves each later number: `sed -i '<n>d;<m>d' -- "${from:?}"`. Print each ahead of
   it, by the `sed -n` above on `$from`. The next pass posts those files again. Good end: status 0, and `wc -l < "$from"`, run
   ahead of it too, prints less by the count of those lines. `sed` puts a new file at the name, which act 2 reads. Never take
   line 1 out: where it is at fault, take step 3 and no copy. Never write a digest that you did not compute, and never
   write this front's names or this path's word over those of another record.
2. Read the copy's entry by `ls -l -- "${from:?}"`, since an editor can put another file in its place: a regular file of
   this user, mode 0600, one name.
3. Move the old record away by the move of step 3. The count of step 3 is not needed, since the lines are kept.
4. Put the copy in place by "Put a record in place" of step 3.

## 3. A record that no longer fits

Take this step where the root behind the front was made anew or lost answered events to a power cut, where the directory
is to go to another front or to another path, where its path was given to another project, where a front spoiled bodies
that the service took, or where a record cannot be corrected.

The next pass posts every file again. Each repeat that the service stores takes a position of the spool, which holds
1,048,576 in all, and behind the last one every post is answered 503. So count the files first:

    test -d "${events:?}" && find "$events" -type f -name '*.json' -printf x | wc -c

A line of `find` on standard error says that the count is short. Compare the count with `left=` of the source's `spool`
line in `tod status`: on a root that serves projects that line ends with `project=<owner>/<name>` of the path's project.
A sender's host has no `<data>`: whoever runs the service reads it. Another sender can use positions behind that read.
Where too few are left, read `the-replacement-word.md`.

Hold off whatever starts a pass until the last act of this step has ended, and wait until no pass runs ("A pass that
runs"). The lock below tells a pass that is running, and does not hold off one that starts during the move.

Then choose the files, unless a copy goes in place of the record. A file that a path took can be a second event, charged
anew, where it is sent to another project's path and in the cases that step 1 names. Ahead of the move, take each such
file that is not to be sent again, at any depth, out of the directory by `mv -n -- "$events/<file>" <a kept directory>`,
and keep it for whoever decides on it. The kept directory exists and stands outside `$events`. Read that each has gone:
one whose name is taken there stays, also at status 0. The `202` lines of the record name files that the path took. It
can have taken a posted file with no line too: behind `no answer was read`, an answer that was no 202 with `v` 1, a line
that the record did not take, or an ended pass. Where you cannot tell, take that file out too. A mistyped path word
names such a path where another project had it. No file has to leave where the root was made anew or lost its events,
where no project had the first path's word when the passes ran, or where the other path is the same project's new one.

What another project's path took by mistake stands as that project's events, is worked and charged on its share. No act
here takes it back. Where the right project's path takes the same file later, tell its sender which project's report to read
(step 1). The `202` lines of the moved record name the files. Hand them to whoever decides for that project.

Then move the record:

    at=$(date -u +%Y%m%dT%H%M%SZ) && test -f "${events:?}.carried" && test ! -L "$events.carried" && test ! -e "$events.carried-$at" && flock -n "$events.carried" mv -T -- "$events.carried" "$events.carried-$at" && sync "$(dirname -- "$events")" && echo "moved $events.carried-$at"

Good end: status 0 with one line, `moved` and the record's new name. Keep that name: a second run of the command sets
another one. At any other end, read the names by `ls -ld -- "${events:?}.carried"*` ahead of the next act:

- The record stands at its old name, and no line was printed: a pass holds it, it is no regular file, or the new name was
  taken. Wait for the pass and run the command again.
- The entry is a link, a directory or a record that this user cannot open. For this user's own record take the `chmod` of
  step 2 first. Any other entry is moved by a user who can, behind "Set the names" in that user's shell:

      at=$(date -u +%Y%m%dT%H%M%SZ) && test ! -e "${events:?}.carried-$at" && mv -T -- "$events.carried" "$events.carried-$at" && sync "$(dirname -- "$events")" && echo "moved $events.carried-$at"

- The record stands at its old name behind a line of `flock` or `mv`: read that line. Often the parent takes no change.
- The record stands at the new name and `moved` was not printed: the sync failed. Read the health of the file system, then
  run `: "${events:?}" && sync "$(dirname -- "$events")"` until it ends at status 0. A sync that passes behind a failed
  one does not prove the rename, and a power cut can still bring the old record back. So behind a power cut read the names
  again ahead of the next pass.
- `events: parameter null or not set`: run "Set the names" in this shell.

Then export the `TOD_FRONT` and `TOD_FRONT_REGION` of the directory's new place, run both commands of "Set the names",
and compare the front, the region, the directory and the path with that deployment's record: no record stands now that
would refuse a wrong one. Then let passes start again, unless a copy or the old record is to go in place first. The
first pass then prints `retired=0`. Another count says that the old record stands again: stop, and read the names.

### Put a record in place

This takes a mistaken move back, or puts the copy of step 2 at the record's name. Take a move back only where no pass
ran since the move, the root behind the front still holds its events and the path still stands for the project that
it stood for: an old record retires events that a new root or another project does not hold. Where another user could
write the old record, put a copy of it in place and not the record. With passes held off, set `from` to the whole
printed name. Where several old records stand and you do not know which one this move made, put none in place.

    from='<the printed name>'
    test -f "${from:?}" && test ! -L "$from" && test ! -e "${events:?}.carried" && test ! -L "$events.carried" && sync "$from" && mv -nT -- "$from" "$events.carried" && test ! -e "$from" && sync "$(dirname -- "$events")" && echo placed

Good end: status 0 with the line `placed`. Then let passes start again. At any other end, read both names by
`ls -ld -- "${events:?}.carried"* "${from:?}"` ahead of the next act:

- A record stands at both names: a pass made a new one. Leave both, since the new one holds lines that the other lacks.
- The record stands at `from` alone: it is no regular file, its sync failed, or the parent takes no change. Read the line
  that was printed.
- The record stands at its own name alone and `placed` was not printed: the last sync failed. Do not run the command again.
  Take the act that the move above has for a failed sync.

## Cleanup

A pass that was killed inside a call leaves its directory `tod-<pid>-<number>` under `/var/tmp`. It holds the client's
model and a copy of one event. The forwarded words, `tod load` and `tod drill` use names of the same form, and a drill
keeps its directory on purpose, so take one directory by its whole name:

    ls -l /proc/[0-9]*/cwd 2>/dev/null | grep -F '/var/tmp/tod-<pid>-<number>'

Run it as the user of the pass, alone. **Good end:** status 1 with no line. Where it prints a line, a client of the ended pass
still works in the directory, and the tests of the second command do not tell it. Wait for its end, which its own limits
bring, 2 s for the connection and 30 s for a read, and run this command again. Only behind its good end type the second:

    test ! -e /proc/<pid> && test -f /var/tmp/tod-<pid>-<number>/event && grep -q '"Intake"' /var/tmp/tod-<pid>-<number>/.aws/models/tod-front/2026-12-19/service-2.json && rm -r -- /var/tmp/tod-<pid>-<number>

Good end of the second: status 0 with no
line. At status 1 it removed nothing: a process has that id, or the directory is not shown to be a home of `tod carry`.
Keep it then, and look again once no process has the id. A record that step 3 moved away is kept as long as its
deployment is of interest.

## What was measured

- **The word with a made client:** the cases in `crates/tod/tests/endpoints.rs` play each end of step 1, each line of the
  record and the posts to a service's own listener on loopback.
- **The client apart from the word:** on 29 December 2026, version 2.38.0 on one host (aarch64) with the word's words and
  model against a loopback peer over plain HTTP, with made credentials, one run a row. Bodies of five forms arrived equal
  by `cmp`, one of them of 1,048,576 bytes. The client ended at 0 for 202 and 200, at 254 for 400, 403, 429, 502, 503 and
  504, and at 255 for a closed connection and a read timeout. Each row at 254 leaves its file.
- **The commands of this page:** on 29 December 2026 on one host (aarch64) with GNU tools, bash and `b3sum` 1.8.9, in a
  made directory, each as it stands here but for "Set the names", the command of step 1, the first read of step 2 and
  the `mv -n`, which the next item holds. The first list with no record, an empty one, line 1 alone and a record with
  lines; the second with a file written anew, one that shrank to 1,048,576 bytes and unchanged ones; the third with the
  locale and with an absent one; the fourth; the read of the holders on a made holder. Step 2 on a sound record and one
  with eight lines at fault, and the copy up to a pass that reads it. Step 3 with a lock held, a second attempt behind a
  good move, several old records, a record and a link at the old name, another shell and a last sync that failed. Each
  command with `events` unset and empty in another directory: none ended at status 0. The cleanup of a made directory.
- **The path word, by this change's own rehearsal:** on 30 December 2026 on one host (aarch64), each command as it
  stands here, in an interactive Bash and in two made directories with one file above the bound each, so with no call to
  a front. Step 1 in a new shell, behind the first command of "Set the names" alone, behind a second one that failed,
  and with a `word` of two parts or of `*`: each ended at the usage line with no record made. A pass to `beta`, one with
  an empty `word`, and one to `gamma` of another front behind the move of step 3. The record of `beta` under no path
  word. The first read of step 2 over 17 made records: nothing on four sound forms of line 1, `1: another form` on
  eleven others, `1: too long` on a long one, and `2: another form` on a bad line 2. The `mv -n` of step 3 in a script.
- **This page by an operator who built none of it:** on 30 December 2026 at `78e2d685d1cb`, ahead of the places mended
  since, five rows once each on one host, on a root of three projects with a made client in the place of the platform's:
  two directories and two paths in one shell with each command left out once; a directory from one project's path to
  another's; a mistyped word that another project had, and the way back; a word given to another project; the build
  ahead of this change and this one on one directory in turn, both ways. Not played there: the platform's client, an
  interactive shell, the second to the fourth list, "A copy in the record's place" and "Put a record in place".
- **A sync that fails:** the case `a_failed_sync_of_the_record_or_of_its_directory_ends_the_pass` has the system refuse the
  sync of a written line, of a standing record and of its directory, and reads the text, the calls and the record's bytes.
- **Later on 30 December 2026, once each:** the cleanup beside a process at work in a made directory and behind its end; the
  `sed` on one line and, a day later, on two, up to a pass that reads the copy; and one file on two projects' paths in turn, the second report a `repeat`.
  An outside operator played the cleanup and "A copy in the record's place" too, at `32798ce13`, once each.

*Not played:* the word whole with the platform's client, whose first run is the play of the page of issue 636; a path word
under the platform's client; a front of a deployment; whether a front hands the service a body with no content type
unchanged; the same for bytes that are no UTF-8; the host's own identity; a power cut; an end of a pass that runs and the
cleanup behind it; an entry or a parent of another user; a cut that fails behind a failed sync; and a client of another
version.
