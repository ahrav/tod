# The carry word `tod carry`

## The state

A directory holds event files that a sender wrote, and they are to reach the intake of one deployment. Or a pass of
`tod carry` ended at status 1 with one line `tod carry: <text>` on standard error, or at status 2 with
`usage: tod carry <directory>`, which says that the line held no directory or more than one.

An *event file* is a regular file at any depth below the directory whose name ends in `.json`. The word passes over a
link. It reads no byte of a file as JSON: the deployment's intake judges the body.

## Set the names

    events=$(realpath -e "<the sender's directory>") && test -d "$events" && echo "$events" "$TOD_FRONT" "$TOD_FRONT_REGION"

Good end: status 0 with the path, the front's address and its region. `TOD_FRONT` opens with `https://` and holds the
stage where the front has one. Where one of the two is missing, set and export it from the deployment's configuration.
The word does not read `TOD_FRONT_FOR`. Name the sender's directory and never `<data>`.

Run the word as a user that can write beside the directory, on a host whose identity the front admits to
`POST /v1/intake`. The client reads the credential itself, so no command here holds one.

## 1. The word

    tod carry "$events"

Good end: status 0 with one line on standard output that ends with `left=0`:

    carry files=<n> retired=<n> posted=<n> accepted=<n> refused=<n> left=0

`retired` counts the files that an earlier pass retired, `posted` the calls made, `accepted` the answers of 202 and
`refused` the answers of 400 and the files above 1,048,576 bytes. Where `refused` is above 0, read step 2. Where every
file of a first pass through a front is refused, suspect the front ahead of the sender: one that hands the service
another body than it was sent gives a 400 for each file. Put the front right, then take step 3. The word
removes no event file. Run it again at any time: a retired file is not posted again while its bytes stand.

At status 1, find the text here and do its act:

| Text behind `tod carry: ` | The counts line | Act |
|---|---|---|
| `the front or the service answered with a refusal or an error` | printed | At least one file met an answer other than 202 and the door's 400. The pass went on. Read the front's own log and the service's health, then run the word again. Where every pass leaves the same files, read whether the front admits this host's identity. |
| `no answer was read` | printed | A call ended with no answer, and the pass made no further call. The event may stand at the service. Read whether the front is in reach, then run the word again: a repeat stores no second event. Where each pass ends so at one file, have the sender move that file out, since the files behind it wait. |
| `the client sent nothing` | printed | No call was made for the last file left. Read the names below the directory first: a name that is no UTF-8 or holds a control character is never posted, so have the sender rename it. A file that left or did not read is the sender's to put right. Where the names are sound, read that `/usr/bin/aws` runs and that `/var/tmp` has room and takes a new directory. |
| `the record did not take a line` | printed | The record's file system took no write. The file's event may stand at the service. Free the space, then run the word again. |
| `no front is named` | none | Set the two names as above. |
| `the directory did not read` | none | Correct the path or the rights, then run the word again. |
| `the record did not read` | none | Read step 2. The word made no call. |
| `the record is another front's` | none | Line 1 of the record names the front that it stands for. Set the names of that front, or take step 3. |
| `another pass holds the record` | none | Wait for the other pass to end, then run the word again. |
| `standard output failed` | none | The pass ran and its record stands. Run the word again to read the counts. |

## 2. The record

The record is the file `$events.carried`, beside the directory:

    cat "$events.carried"

Line 1 is `tod-carry 1 <address> <region>`. Each later line is `<outcome> <token> <path>`:

- `202`: the intake took the file. The token is the BLAKE3 digest of its bytes.
- `400`: the intake refused the file. The token is that digest.
- `over`: the file is above 1,048,576 bytes and was not posted. The token is its length in bytes.

The last line of a path rules. A refused file is the sender's to correct: with other bytes it is a new file, and the next
pass posts it. Where a file has to come again under an `id` that the intake took before, the kernel keeps the first event.

At `the record did not read`, look for a link or a directory at the record's path, for a mode that keeps this user out,
for a parent directory that this user cannot read, for a full disk, and for a line of another form. The word changes no
byte of a record with such a line. Correct what does not belong there, or take step 3.

## 3. A record that no longer fits

Take this step where the root behind the front was made anew or lost answered events to a power cut, where the directory
is to go to another front, where a front spoiled the bodies of a pass, or where a record cannot be corrected. Run it while
no pass runs:

    at=$(date -u +%Y%m%dT%H%M%SZ) && test ! -e "$events.carried-$at" && mv -- "$events.carried" "$events.carried-$at"

Good end: status 0. The next pass makes a new record and posts every file again. Each repeat takes one position of the
spool, and the kernel stores no second event for an `id` that the root holds.

## Cleanup

A pass that was killed inside a call leaves its directory `tod-<pid>-<number>` under `/var/tmp`. It holds the client's
model and a copy of one event. Remove it once no `tod carry` runs with that process id. A record that step 3 moved away
is kept as long as its deployment is of interest.

## What was measured

- **The word with a made client:** the cases in `crates/tod/tests/endpoints.rs` play each end of step 1, each line of the
  record and the posts to a service's own listener on loopback.
- **The client apart from the word:** on 29 December 2026, version 2.38.0 on one host (aarch64) with the word's words and
  model against a loopback peer over plain HTTP, with made credentials, one run a row. Bodies of five forms arrived equal
  by `cmp`, one of them of 1,048,576 bytes. The client ended at 0 for 202 and 200, at 254 for 400, 403, 429, 502, 503 and
  504, and at 255 for a closed connection and a read timeout. A 400 with 0 bytes gave the one line that the word takes as
  a refusal:

      aws: [ERROR]: An error occurred (400) when calling the Intake operation (reached max retries: 0):

  A 400 with a message and a 400 with an error type in a header gave other lines, which leave the file. Five bodies with
  no message gave that one line too, so the word retires the file: `{}`, `{"error":"x"}` and one line feed behind a 400,
  and `{"code":"400"}` and `{"code":400}` behind a 403. The service answers none of them. Where a layer ahead of it
  answers a refusal of its own in such a form, read `refused` at each pass and the record's `400` lines against the
  service's own count.

*Not played:* the word whole with the platform's client, a front of a deployment, what a deployment's layers ahead of the
service answer for a refusal of their own, the host's own identity, the commands of step 3 and the cleanup, and a client
of another version.
