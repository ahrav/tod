# The replacement word `tod replace-spool`

## The state

`tod status <data>` on a stopped root prints a line that opens with `spool source=intake` and holds `range=low` or
`range=ended` (`range`, `crates/tod/src/serve/status.rs`): the spool's positions run out, and at `ended` every post is
refused. `tod replace-spool <data>` puts a new spool in place. This file is for the word's ends at status 1 or 3, each
with one line `tod replace-spool: <text>` on standard error, and for a name `spool-next-<ms>` left under `<data>`.
`<ms>` is the time of a word in milliseconds.

**A state that the word does not cure.** Posts are answered 503 with no byte, while `health.json` reads `healthy` and the
health document (`GET /v1/health`) reads `"status":"healthy"` with `"state":"stale"` and `unread` above 0. This is a spool
at its size budget (`FILE_FULL`, `crates/tod-intake-spool/src/lib.rs`) behind a record log that a reader holds (measured).
Do not run the word. End the reader: `fuser -v <data>/records/store.db` names each process that has the record store
open, and the unit's `MainPID` is the service. The posts come back by themselves, and nothing answered is lost (measured).
No read names the budget in this state. `unread` tells a full spool; the size of the spool's file does not, and
`append_failure_age_ms` does not tell how long posts were refused (measured).

## Set the name

    data=$(realpath -e "<root>/var/tod/data") && test -d "$data/records" && echo "$data"

Good end: status 0 with the path. Any other end: the path is wrong; correct it and run the command again.

## Steps

### 1. Stop every program that opens the spool

Stop the unit by step 1 of `a-start-refused-by-the-word-rows.md`, and then each other program that opens
`<data>/spool`. The lease does not bind a program that opens the spool by its path: while the word runs, such a writer
can be answered a position for a delivery that then stands unread in the retired spool
(`docs/decisions/491-tod-replace-spool-replaces-a-drained-spool-on-a-stopped-root.md`, "The limits"). So keep each retired
spool, `spool-retired-<ms>`, until a word or a rule of the binary reads what it holds.

    fuser -v "$data" "$data/spool" "$data/spool/spool.db"

Good end: no process is named. A process that is named: end it, and run the command again.

### 2. The word

    tod replace-spool "$data"

The word takes the lease itself, so run it without `flock`. Good end: status 0 with one line on standard output that opens
with `spool source=intake` and holds `retired=spool-retired-<ms> found=<list>`. `found=` lists the names under `<data>`
that opened with `spool-` ahead of the word. With a `spool-next-<ms>` in it, take step 3. Then start the unit by step 7 of
`a-start-refused-by-the-word-rows.md`.

At status 1 or 3, find the text here, do its act, and run the word again. The texts of `replaced` and `exchanged`
(`crates/tod/src/serve/replace.rs`) end with ` found=<list>`.

| Status | Text behind `tod replace-spool: ` | Place | Act |
|---|---|---|---|
| 3 | `the root is not stopped: another process holds its lease` | `main`, `crates/tod/src/main.rs` | End the holder. `fuser -v "$data"` names it. |
| 1 | `<n> deliveries of the spool are not acknowledged (acknowledged=<acked> last=<last>); start the service, stop it once it has taken the spool in and tod status reads unread=0, and say the word again` | `replaced` | Start the unit and read it as started healthy, stop it, and read `unread=0` in the `spool` line of `tod status "$data"`. At another count, start it again. |
| 1 | `the spool's whole range is left (left=<n>); nothing is to replace` | `replaced` | None: the spool is new. Read a name in `found=` by step 3. |
| 1 | `the stores did not open: spool: <data>/spool: hold the live spool failed with code 0` | `LIVE`, `crates/tod-intake-spool/src/lib.rs` | A program holds the spool's lock: end it. `fuser -v "$data/spool" "$data/spool/spool.lock"` names it. No name was made. |
| 1 | `the stores did not open: stores: <file>: no sole lease stood on <file> or its log`, or `spool: ` for `stores: ` where the file is the spool's | `stores::Error::Held`, `crates/tod/src/stores.rs` | A program has that file open: end it. `fuser -v <file> <file>-wal` names it. No name was made. |
| 1 | `the stores did not open: stores: <data>/records/store.db: the main file and its log are not of one life (rows); lay the whole directory of one copy` | `HostFns::read_pairs`, `crates/tod/src/serve/host.rs` | The procedure of `a-start-refused-by-the-word-rows.md`. |
| 1 | `no exchange; the replacement stands unused at spool-next-<ms>: another open handle holds the spool` | `exchanged` | Keep every other program off the spool: step 1. |

At any other line change nothing, and read the line in the entry of issue 491 that step 1 names: it holds each text.

### 3. A name `spool-next-<ms>`

The name is an unused replacement or the old spool, and nothing in the directory's names tells which (`exchanged`). Where
a word ended with this name left, or was killed, run the word again at once, ahead of any start. Its answer is the only
tell, for the name that the word ahead of it left:

| Answer of the word run at once | The name is | Act |
|---|---|---|
| status 0, with the name in `found=` | an unused replacement | Behind the next start that reads healthy, `rm -r "$data/spool-next-<ms>"`. |
| status 1, `the spool's whole range is left ...` | the old spool | Keep it, as a retired spool is kept. |
| any other answer, or a start ran first or may have run | not known | Keep it, as a retired spool is kept. |

An unused replacement that is kept costs two small files. An old spool that is removed with a delivery unread costs an
answered arrival.

## What was measured

Each row is an outside measurement of 24 or 25 December 2026 through the built binary of the default branch at
`7ca134c7b9d6`: one host, one file system (XFS), `flock` of util-linux 2.37.4.

- **The lines (step 2).** Each of five refusal lines of the word was met once, and its act brought the word to status 0.
- **The left-over name (step 3).** The two answers of the table held for a word run ahead of any start. Behind a start
  that took arrivals, the word ended at status 0 and named the left-over in `found=` in both cases, for an unused
  replacement and for the old spool.
- **The state that the word does not cure.** One row on that commit, and one on it with ticket 223's open change laid.
  16,367 posts of 1 MiB filled the spool to its budget. Then every post of any size was answered 503 with no byte, 700 of
  700 and 300 of 300 small posts, each inside 6 ms. One second behind the reader's end posts were answered 202 again, 600
  of 600, and 29,167 of 29,167 keys were handled in each row. The spool's file kept its size behind the drain, about
  17.18 GB with `unread` 0. The one look at the document between the last 503 and the first 202 read
  `append_failure_kind` `unavailable` with an age of 502 ms behind 41 s of refusals, and 473 of 474 looks read no failed
  append.
