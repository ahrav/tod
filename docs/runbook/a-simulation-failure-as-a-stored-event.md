# A simulation failure as a stored event

## The state

One failing run of the repository's simulation is to be shown as one stored event under `triage`, once, on one made root
in each region. This page is a proof and no recovery. It holds eight acts, taken in the order 1 to 5, then 7, 8 and 6:
act 6 reads a copy of the stopped root, behind every send.

**No act of this page is played.** Each act says so until the play writes its reads there.

- *The producer* is the pair of flags `--bundles` and `--build` of `tod-sim`
  (`docs/decisions/634-a-failed-run-of-the-simulation-leaves-one-bundle-file-named.md`).
- *The carry word* is `tod carry <directory>` with its record, by `the-carry-word.md`.
- *A sender* is a program outside this repository that writes *event files*. Each is one JSON object with the seven
  members `at`, `body`, `feed`, `id`, `port`, `source` and `v`.
- *A made root* is a fresh root of a service configured for the agent
  (`docs/decisions/550-a-service-configured-for-the-agent-holds-two-sources-and-ano.md`), made for this play on a host of
  a deployment and removed behind its last read. It is never a root that serves.
- *The lane* is the builder's lane of ticket 636 and holds acts 1 to 3. *The operator* is the deployment's operator and
  holds the made roots and acts 4 to 8.
- *The first procedure* is `a-start-refused-by-the-word-rows.md`, and *step N* a step of it. *The page of a copy* is
  `a-copy-of-the-data-directory.md`. `README.md` says how to read `<data>`, `<unit>`, *status* and *stop*.

**The play stops** at each of these. Write the read down, send nothing further, and hand it to whoever owns this play:

- the decision panel has not ruled on the producer's form as built, the invariant's text among it;
- one of the five conditions below is not met;
- the read of an act differs from its good end;
- a step would name a root that serves, or a store other than a made root's.

## Set the names

On the lane's host, in a clone of the repository:

    commit=0507a1da1332dfeee5667a48c8eb2a883de16310 && work=$(mktemp -d "${TMPDIR:-/var/tmp}/failure-XXXXXX") && echo "$commit $work"

On the host of each made root, behind its first start:

    data=$(realpath -e "<made root>/var/tod/data") && test -d "$data/records" && echo "$data"

Good end of each: status 0 with one line. Write it down. A new shell sets the same names first. At any other end correct
the path and run the command again.

## The ruling and the five conditions

Each is the deployment's to give, but for the ruling. The play writes the read that showed it, with its date, into the
last column. All but condition 3 stand ahead of act 4, and condition 3 stands behind act 5.

| | What has to stand | The read |
|---|---|---|
| Ruling | The decision panel has ruled on the producer's form as built. The ruling and its date stand in the producer's decision file. | not given |
| 1 | A directory that a sender reads stands, and the bundle file of act 2 can be laid into it. The runs of the simulation whose failures the deployment is to hold pass `--bundles` with it and `--build` with their commit's id. | not read |
| 2 | The sender writes one event file for each bundle file it reads and says a line where it read none. A file it cannot parse fails no other file's send. | not read |
| 3 | The sender's record tells an event file that was written from an event that a region took, the second by the `202` line of the carry word's record in that region. | not read |
| 4 | On a host of each region the event files stand in a local directory, copied there under the identity that the host runs under. That identity may call the front's intake, operator and health paths. The front hands its intake, operator and health paths to the made root's unit alone while the play runs. `TOD_FRONT` and `TOD_FRONT_REGION` are set where the word runs, and `TOD_FRONT_FOR` names the made root's `<data>` where a word on that root runs. | not read |
| 5 | The deployment states who may write an event file where the hosts copy from. That party sends under the feed word `dst`, and "which sender may use the feed word `dst` is a deployment's condition" (`docs/decisions/521-a-bundle-s-finding-is-an-id-of-its-build-seed-and-invariant.md`). | not read |

## Act 1. The failing run (the lane)

*Not played.* The seed list records seed 59079 of the case `sim::i2::one_action_one_write_across_workers` as failed with
`end_work(I6.i)` at the commit that `commit` names, and as passing behind a later change (`sim/seeds.txt`). So the run is
taken on a scratch copy of that commit, with the port's file of the default branch and the producer's own lines over it:

    git fetch origin main && producer=$(git log -1 --first-parent --diff-filter=A --format=%H origin/main -- crates/tod-sim/src/bundle.rs) && git show -s --format='%H %s' "${producer:?}"
    git worktree add --detach "${work:?}/copy" "${commit:?}"
    port=crates/tod-core/src/ports/failure_bundles.rs && git show "origin/main:$port" > "$work/copy/$port"
    git diff "$producer^1" "$producer" -- crates/tod-sim/src | git -C "$work/copy" apply
    cd "$work/copy" && cargo build --release --locked --bin tod-sim

`producer` is the merge that brought the producer to the default branch. Its lines are applied as a change and no file
is copied whole, since `lib.rs` and `report.rs` of the simulation differ between the two commits by other lines too.
Good end: each command ends at status 0. Then the run:

    mkdir "$work/bundles"
    cargo run --release --locked --bin tod-sim -- --seed 59079 --case sim::i2::one_action_one_write_across_workers --build "$commit" --bundles "$work/bundles"; echo $?

- **Good end:** status 1. The report line opens with
  `tod-sim case=sim::i2::one_action_one_write_across_workers seed=59079 ` and holds `verdict=fail:end_work(I6.i)`, and
  no line opens with `tod-sim: bundle`. A written file gets no line.
- **The copy does not build:** take the fallback, a defect planted in a scratch copy of the default branch's head, as
  `sim/seeds.txt` records such runs. Write down here why the copy did not build, the plant and the build text. Acts 2
  and 3 then take the values of that run.
- **Status 2,** with a line `tod-sim: <reason>` and the usage line: no case ran. Correct the flag that the line names.
- **Status 1 with a line** `tod-sim: bundle <finding>.json not written: <step>: <error>`: the run failed as wanted and
  its file was not written. Cure the directory and run the command again. A second run of one failure writes the same
  name.
- **Status 0, or another verdict:** the copy is not the build that the seed list names. The play stops.

## Act 2. The bundle (the lane)

*Not played.*

    ls -A "${work:?}/bundles"
    printf '%s' '{"build":"0507a1da1332dfeee5667a48c8eb2a883de16310","seed":59079,"invariant":"sim::i2::one_action_one_write_across_workers end_work(I6.i)","artifacts":[]}' | cmp - "$work/bundles/0000000000004f9da32cb6260f92c2d9.json"

Good end: `ls` prints that one name, and `cmp` ends at status 0 with no line. The file has no line end. Its name, less
`.json`, is the finding of the three values. The BLAKE3 command-line tool gives it from bytes that share no code with
the producer: the byte 1, the build's length, the build, the seed, the invariant's length and the invariant, each number
as 8 little-endian bytes:

    { printf '\001\050\0\0\0\0\0\0\0'; printf %s 0507a1da1332dfeee5667a48c8eb2a883de16310; printf '\307\346\0\0\0\0\0\0\073\0\0\0\0\0\0\0'; printf %s 'sim::i2::one_action_one_write_across_workers end_work(I6.i)'; } | b3sum --no-names

Good end: a digest whose hexadecimal digits 13 to 32, behind twelve zeros, are the file's name. This command read no
file, so it was run ahead of the play. It gave
`ff45cd7c50bc4f9da32cb6260f92c2d9c5587b1409f1ffe49b0b8fa124c1034c`. At another name or other bytes the play stops.

## Act 3. The control (the lane)

*Not played.* In `$work/copy`. Seed 177 is the first of the seed list at that commit, and that commit's checks replay
each listed seed for every case:

    ls -lA --full-time "${work:?}/bundles"
    cargo run --release --locked --bin tod-sim -- --seed 177 --case sim::i2::one_action_one_write_across_workers --build "$commit" --bundles "$work/bundles"; echo $?
    ls -lA --full-time "$work/bundles"

Good end: status 0 with `verdict=pass`, and the two listings are equal. At any other end the play stops.

## The made roots and the pause (the operator)

*Not played.* Take this on one host of each region, ahead of act 4. The pause keeps the play from every session and
every model call: the loop of a paused store takes arrivals in and claims no task (`Stepper::step`,
`crates/tod/src/serve/run.rs`; the case `under_the_pause_a_seeking_worker_takes_in_alone`, `crates/tod/tests/serve.rs`).

1. Read in the deployment's record that `<made root>` was made for this play and serves nobody. It holds no `var` and
   meets the rules that point 4 of the page of a copy gives for `<new>`. Read that
   `systemctl show -p WorkingDirectory <unit>` prints it behind `WorkingDirectory=`. The unit's program is a build with
   the feature `agent`, and its environment holds the agent's names
   (`docs/decisions/550-the-agent-s-names-the-construction-site-and-its-working-figu.md`).
2. Start the unit by step 7 and read it as started healthy. This start makes the root. Then set `data`.
3. Stop the unit by step 1. Pause the stopped root, and start the unit again by step 7. Say no pause through the front:
   one that reaches another root would pause that root.

       env -u TOD_FRONT_FOR tod pause "${data:?}"

   Good end: status 0 with one line that opens with `status at_ms=` and holds `paused=yes paused_at_ms=<ms> sources=-`
   (`header`, `crates/tod/src/render.rs`). Write `<ms>` down.
4. While the unit runs, read the pause through the front, with `TOD_FRONT` and `TOD_FRONT_REGION` exported:

       TOD_FRONT_FOR="${data:?}" tod status "$data"

   Good end: status 0, and the first line holds `paused=yes` with the `paused_at_ms` of point 3. The front then reaches
   this root, since the pause was said on the stopped root alone. At another `paused_at_ms`, or at `paused=no`, the
   front reaches another root: the play stops, and no event was sent. At status 1 or 3 the line behind `tod status: `
   names the cause (`crates/tod/src/forward.rs`): the play stops.
5. Read the health document, the answer of `GET /v1/health`, through the front. No landed line gives a command for that
   signed call. Good end: its `pid` is the unit's `MainPID`, `paused` is `true`, and `sources` lists `triage` and then
   `intake`, which tells a configured service. A list of `intake` alone is a service that lost its names, and its root
   can never hold a `triage` source: the play stops, and a later one takes another fresh root.

The rows `accepted`, `pending` and `unread` of a source stand in this document alone. The file `health.json` beside
`<data>` holds none of them (`HealthFile::line` and `HealthFile::listing`, `crates/tod/src/serve/health.rs`).

## Act 4. The send (the operator)

*Not played.* Lay the bundle file of act 2 into the directory that the sender reads, and run the sender. Its command is
the deployment's. On its event file:

    sqlite3 -init /dev/null -noheader -list -separator '|' :memory: "SELECT key, value FROM json_each(readfile('<event file>')) ORDER BY key;" < /dev/null
    sha256sum "<event file>"

Good end: the sender names one new event of the feed `dst`, and its record holds one line for it. The first command
prints the seven members, one a line, with `feed|dst`, and behind `body|` the four members of the bundle with equal
values and no fifth. Where that `sqlite3` knows no `json_each`, read the members in the file itself. Write down the `id`
and the SHA-256. At any other end the play stops.

## Act 5. The carry, in each region (the operator)

*Not played.* Copy that event file, and no other, to a local directory of the host, outside `<data>`. Set `events` by
the command of `the-carry-word.md`, which prints the front and its region too. Then:

    find "${events:?}" -type f -name '*.json' -exec sha256sum {} +
    /usr/bin/aws --version
    tod carry "$events"; echo $?
    cat "$events.carried"
    b3sum --no-names "<event file>"

- `sha256sum` prints one line, with the sum of act 4. At another sum or a second line the play stops ahead of the word.
- The word ends at status 0 with `carry files=1 retired=0 posted=1 accepted=1 refused=0 left=0`.
- The record holds two lines: `tod-carry 1 <address> <region>`, and `202 <digest> <path>` with the digest that `b3sum`
  prints. Write the digest down.
- The row `triage` of the health document reads `accepted` 1, which tells that the post reached this root. The document
  is of the loop's last pass, so where it reads 0, read it once more.

This is the first call of the word over the network to a deployment's front. Write down the client's version and each
end that was not the good one. At another end read the cause in the table of step 1 of `the-carry-word.md`, and the play
stops: at `no answer was read` the event may stand at the service, and a second post takes a second position of the
spool, which act 6 counts.

## Act 7. The route, while the unit runs (the operator)

*Not played.* Read the health document again. Good end: `sources` lists `triage` and then `intake`, and the row `triage`
reads `pending` 1 and `unread` 0. The paused store took the event in and bound it to no task. This is the play's first
read of that. A second read of the count is the line of `TOD_FRONT_FOR="$data" tod status "$data"` that opens with
`source=triage ` and holds `pending=1`.

Where the row still reads `unread` 1, or `pending` 0, the paused store did not take the event in: the play stops here,
the figures are written down, and the lane writes a request.

## Act 8. Once (the operator)

*Not played.* Run the sender a second time. Good end: it names no new event and writes no event file. Then, on each
host:

    sha256sum "${events:?}.carried"
    tod carry "$events"; echo $?
    sha256sum "$events.carried"

Good end: status 0 with `carry files=1 retired=1 posted=0 accepted=0 refused=0 left=0`, and two equal sums. Then run the
command of point 4 of "The made roots and the pause" again: its first line still holds `paused=yes` with the same
`paused_at_ms`. At any other end the play stops.

## Act 6. The stored event, in each region (the operator)

*Not played.* Take points 1 to 3 of the page of a copy on the made root, up to the end of the read back. Leave out the
word that closes the taking: this root is not started again. The reads below open the copy, and the host's `sqlite3` can
write to it, so from here on it is a copy to read and none to lay. Never read the root itself.

    copy="$data-aside-${at:?}" && test -f "$copy/records/store.db" && test -f "$copy/spool/spool.db" && test -d "$copy/blobs" && echo "$copy"

Here `at` is the time that the page of a copy sets. Take the first command of step 4 to its good end, and then the four
reads:

1. The event:

       sqlite3 -init /dev/null -noheader -list -separator '|' "$copy/records/store.db" "SELECT CAST(substr(delivery, CASE WHEN substr(delivery,8,1) < x'80' THEN 9 ELSE 10 END) AS TEXT) AS id, pending_source IS NOT NULL AS pending FROM record WHERE kind = 2 AND substr(delivery,1,7) = x'06747269616765';" < /dev/null

   Good end: one row, `<id>|1`, with the `id` of act 4. The seven bytes are the length 6 and `triage`, so the row stands
   under that source. `route` (`crates/tod/src/triage/route.rs`) puts a `dst` event whose `body` is not `null` there
   only as a bundle, with its finding as subject.
2. No task:

       sqlite3 -init /dev/null -noheader -list "$copy/records/store.db" "SELECT count(*) FROM record WHERE kind = 3;" < /dev/null

   Good end: `0`. No task was bound, so no session ran.
3. The spool:

       sqlite3 -init /dev/null -noheader -list -separator '|' "$copy/spool/spool.db" "SELECT last, acked, last - (SELECT position FROM base) AS appended FROM source WHERE name = CAST('triage' AS BLOB);" < /dev/null

   Good end: one row whose first two numbers are equal and whose third is `1`: one position appended, and acknowledged.
4. The payload, with the digest of act 5's `202` line:

       digest="<the 64 digits>"
       for db in "$copy"/blobs/*.db; do echo "$db"; sqlite3 -init /dev/null -noheader -list "$db" "SELECT length(data) FROM blob WHERE hash = x'${digest:?}';" < /dev/null; done
       sqlite3 -init /dev/null -noheader -list "<the file with a row>" "SELECT writefile('<a new file outside the copy>', data) FROM blob WHERE hash = x'${digest:?}';" < /dev/null
       cmp "<event file>" "<that new file>"

   Good end: a length under one file alone, and `cmp` at status 0 with no line. The stored payload is then the event
   file to its last byte, and by act 4 the triple of its `body` is the bundle's, whose finding is the name of act 2.
   This read comes from the code alone: the intake stores a payload under the BLAKE3 digest of its bytes. Where it gives
   no row, say so here, and claim the payload's equality no further than reads 1 to 3 and the digests of act 5 carry it.

At another end of reads 1 to 3 the play stops. The counts are read behind both sends and both carries.

## The one id

The play fills this table. All its cells are equal at the good end.

| Where the event's `id` stands | First region | Second region |
|---|---|---|
| The sender's record (act 4) | not played | the same record |
| The event file on the host (act 5) | not played | not played |
| The stored row under `triage` (act 6) | not played | not played |

## What the play does not show

- Bytes that are no UTF-8, through a front. A body sent with no content type is part of the play: act 5's `202`, the row
  of act 7 and read 4 of act 6 show what the front handed on.
- A session, a judgment or a report for the event. A paused store claims no task: that is the reason, and no measured
  row.
- The subject of the stored event, which no word of the binary prints.

## Cleanup

*Not played.* Behind the last read, and at a stop once its read is written down, remove what this play made and nothing
else. Each path is typed out as it was recorded.

1. **The copies (the operator):** by "Cleanup" of the page of a copy, on the word of whoever owns the deployment. They
   stand below the `var` that point 2 removes, so take them first.
2. **The made roots (the operator):** with the unit stopped by step 1 and taken out of what starts it. Read in the
   deployment's record once more that the path is the made root and serves nobody:

       made="<recorded absolute path of the made root>" && test "$made/var/tod/data" = "${data:?}" && flock -n "$data" rm -r -- "$made/var"

   Good end: status 0. Status 1 with no line: the path is another one, or a process holds the root. Remove nothing then.
3. **The local directories of act 5 and their records (the operator):** the directory, `<directory>.carried` and the
   file that read 4 of act 6 wrote. What a killed pass left under `/var/tmp` goes by "Cleanup" of `the-carry-word.md`.
4. **The scratch copy (the lane):** in the clone, `git worktree remove --force "${work:?}/copy"`, and then
   `rm -r -- "$work"`.

The bundle file in the sender's directory, the event file at the sender and the sender's record are the deployment's.

## What was measured

Nothing of the play. The lines of the producer were read at `247a2bdeeb09`, those of the carry word at `851c01b6bb7a`,
each the head of an open draft, and every other line at `bafeda5c614d`. *Run ahead of the play,* on 29 December 2026 on
one host (aarch64, `sqlite3` 3.40.0, `b3sum` 1.8.9):

- **The lines of act 1:** `git apply --check` took the producer's four files on the tree of the commit that `commit` names.
  The copy was not built.
- **The digest of act 2:** the same bytes for three other triples gave the ids that the entry on the finding pins,
  `00000000000054f99d4d7da291ef1360`, `000000000000be7d2180a04044e4c087` and `00000000000075f6373749e7fc345f0f`.
- **The `cmp` of act 2 and the statements of acts 4 and 6:** on a bundle file, an event file and database files made by
  hand, the last from the landed layouts. The record store's file held an event of each source and, under `triage`, an
  `id` of 200 bytes beside a short one. The rows came as the good ends state them. No service wrote these files.

*Not played:* acts 1 to 8, the made roots and the pause, and the cleanup.
