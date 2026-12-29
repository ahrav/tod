# A simulation failure as a stored event

## The state

One failing run of the repository's simulation is to be shown as one stored event under `triage`, once, on one made root
in each region. This page is a proof and no recovery. It holds eight acts, taken in the order 1 to 5, then 7, 8 and 6:
act 6 reads a copy of the stopped root, behind every send.

**No act of this page is played.** Each act says so until its reads stand under "What was measured".

- *The producer* is the pair of flags `--bundles` and `--build` of `tod-sim`
  (`docs/decisions/634-a-failed-run-of-the-simulation-leaves-one-bundle-file-named.md`). *A bundle file* is the one file
  that a failed run leaves under them. Its *triple* is its build, its seed and its invariant, and its *finding* is the id
  of that triple, by *the entry on the finding*
  (`docs/decisions/521-a-bundle-s-finding-is-an-id-of-its-build-seed-and-invariant.md`).
- *A sender* is a program outside this repository that writes *event files*. Each is one JSON object with the seven
  members `at`, `body`, `feed`, `id`, `port`, `source` and `v`.
- *The carry word* is `tod carry <directory>` with its record, by `the-carry-word.md`.
- *A made root* is a fresh root of a service configured for the agent
  (`docs/decisions/550-a-service-configured-for-the-agent-holds-two-sources-and-ano.md`), made for this play on a host of
  a deployment and removed behind its last read. It is never a root that serves.
- *The lane* is the builder's lane of ticket 636 and holds acts 1 to 3. *The operator* is the deployment's operator and
  holds the made roots and acts 4 to 8.
- *The first procedure* is `a-start-refused-by-the-word-rows.md`, and *step N* a step of it. *The page of a copy* is
  `a-copy-of-the-data-directory.md`. `README.md` says how to read `<data>`, `<unit>` and *status*.

**The play stops** at each of these. Write the read down, send nothing further, remove nothing, and hand the read to
whoever owns this play:

- ahead of act 4, the decision panel has not ruled on the producer's form as built, the invariant's text among it, or one
  of the conditions 1, 2, 4 and 5 is not met;
- behind act 5, condition 3 is not met;
- the read of an act differs from its good end, and the act names no cure;
- a step would name a root that serves, or a store other than a made root's.

## Set the names

On the lane's host, in a clone of the repository:

    commit=0507a1da1332dfeee5667a48c8eb2a883de16310 && work=$(mktemp -d "${TMPDIR:-/var/tmp}/failure-XXXXXX") && echo "$commit $work"

On the host of each made root, once its first start has made the root:

    data=$(realpath -e "<made root>/var/tod/data") && test -d "$data/records" && echo "$data"

Good end of each: status 0 with one line. Write it down. At any other end correct the path and run the command again. A
new shell sets the values as written down, `commit="<the id>" work="<the path>"` or `data="<the path>"`: a second
`mktemp` would name another directory.

## The ruling and the five conditions

The ruling is the decision panel's, and each condition is the deployment's to give. The play writes each read with its
date into the last column.

| | What has to stand | The read |
|---|---|---|
| Ruling | The decision panel has ruled on the producer's form as built. | Not given. To read: the ruling with its date, in the producer's decision file. |
| 1 | A directory that a sender reads stands, and the bundle file of act 2 can be laid into it. The runs of the simulation whose failures the deployment is to hold pass `--bundles` with it and `--build` with their commit's id. While the play runs, no other run writes into it. | Not read. To read: the listing of the directory, and the command line of those runs. |
| 2 | The sender writes one event file for each bundle file it reads and says a line where it read none. A file it cannot parse fails no other file's send. | Not read. To read: the sender's lines, ahead of the play, for an empty directory and for one with a bundle file of another triple and a file that does not parse. Both runs use directories and a record apart from the play's, and no host copies from them. |
| 3 | The sender's record tells an event file that was written from an event that a region took, the second by the `202` line of the carry word's record in that region. | Not read. To read, behind act 5: the sender's record for this `id`. |
| 4 | On a host of each region the event files stand in a local directory, copied there under the identity that the host runs under. That identity may call the front's intake, operator and health paths. The front hands the three to the made root's unit alone while the play runs, and nobody else posts through it. `TOD_FRONT` and `TOD_FRONT_REGION` are set where the word runs, and `TOD_FRONT_FOR` names the made root's `<data>` where a word on that root runs. | Not read. To read: the front's target for each of the three paths, and the environment of the word. |
| 5 | The deployment states who may write an event file where the hosts copy from. That party sends under the feed word `dst`, and "which sender may use the feed word `dst` is a deployment's condition" (the entry on the finding). | Not read. To read: that statement with its date. |

## Act 1. The failing run (the lane)

*Not played.* The seed list records seed 59079 of the case `sim::i2::one_action_one_write_across_workers` as failed with
`end_work(I6.i)` at the commit that `commit` names, and as passing behind a later change (`sim/seeds.txt`). So the run is
taken on a scratch copy of that commit, with the port's file of the default branch and the producer's change over it:

    git fetch origin main && producer=$(git log -1 --first-parent --diff-filter=A --format=%H origin/main -- crates/tod-sim/src/bundle.rs) && git show -s --format='%H %s' "${producer:?}"
    git worktree add --detach "${work:?}/copy" "${commit:?}"
    port=crates/tod-core/src/ports/failure_bundles.rs && git show "origin/main:$port" > "$work/copy/$port"
    git diff "$producer^1" "$producer" -- crates/tod-sim/src | git -C "$work/copy" apply
    cd "$work/copy" && cargo build --release --locked --bin tod-sim

`producer` is the merge that brought the producer to the default branch. Its change is applied by its lines, since two of
the simulation's files differ between the two commits by other lines too. Good end: each command ends at status 0.

**Where `cargo build` fails,** take the fallback: a defect planted in a scratch copy of the default branch's head, at
`$work/planted`, as `sim/seeds.txt` records such runs. Write down why the copy did not build, the plant and the text
given to `--build`. The commands of acts 1 and 3 then run there with that run's case and `--build` text. The seed and
the verdict of act 1, and the triple, the name and the hashed bytes of act 2, are that run's too, and act 3 takes a seed
that passes under the plant. Where another command fails, the play stops.

Then the run, in the copy:

    mkdir "${work:?}/bundles"
    cargo run --release --locked --bin tod-sim -- --seed 59079 --case sim::i2::one_action_one_write_across_workers --build "${commit:?}" --bundles "$work/bundles"; echo $?

- **Good end:** status 1. The report line opens with
  `tod-sim case=sim::i2::one_action_one_write_across_workers seed=59079 ` and holds `verdict=fail:end_work(I6.i)`, and
  no line opens with `tod-sim: bundle`. A written file gets no line.
- **Status 2,** with a line `tod-sim: <reason>` and the usage line: no case ran. Correct the flag that the line names, and
  run the command again.
- **Status 1 with a line** `tod-sim: bundle <finding>.json not written: <step>: <error>`: the run failed as wanted and
  its file was not written. Cure the directory and run the command again. A second run of one failure writes the same
  name.
- **Status 0, or another verdict:** the copy is not the build that the seed list names. The play stops.

## Act 2. The bundle (the lane)

*Not played.*

    ls -A "${work:?}/bundles"
    printf '%s' '{"build":"0507a1da1332dfeee5667a48c8eb2a883de16310","seed":59079,"invariant":"sim::i2::one_action_one_write_across_workers end_work(I6.i)","artifacts":[]}' | cmp - "$work/bundles/0000000000004f9da32cb6260f92c2d9.json"

Good end: `ls` prints that one name, and `cmp` ends at status 0 with no line. The file has no line end. Its name, less
`.json`, is the finding of its triple. The BLAKE3 command-line tool gives it from bytes that share no code with the
producer: the byte 1, the build's length, the build, the seed, the invariant's length and the invariant, each number as 8
little-endian bytes:

    { printf '\001\050\0\0\0\0\0\0\0'; printf %s 0507a1da1332dfeee5667a48c8eb2a883de16310; printf '\307\346\0\0\0\0\0\0\073\0\0\0\0\0\0\0'; printf %s 'sim::i2::one_action_one_write_across_workers end_work(I6.i)'; } | b3sum --no-names

Good end: a digest whose hexadecimal digits 13 to 32, behind twelve zeros, are the file's name. This command reads no
file, so it was run ahead of the play. It gave
`ff45cd7c50bc4f9da32cb6260f92c2d9c5587b1409f1ffe49b0b8fa124c1034c`. At another name or other bytes the play stops.

## Act 3. The control (the lane)

*Not played.* In the copy again. Seed 177 is the first of the seed list at that commit, whose checks replay each listed
seed for every case:

    ls -lA --full-time "${work:?}/bundles"
    cargo run --release --locked --bin tod-sim -- --seed 177 --case sim::i2::one_action_one_write_across_workers --build "${commit:?}" --bundles "$work/bundles"; echo $?
    ls -lA --full-time "$work/bundles"

Good end: status 0 with `verdict=pass`, and the two listings are equal. At any other end the play stops.

## The made roots and the pause (the operator)

*Not played.* Take this on one host of each region, ahead of act 4. The pause keeps the play from every session and
every model call: the loop of a paused store takes arrivals in and claims no task (`Stepper::step`,
`crates/tod/src/serve/run.rs`; the case `under_the_pause_a_seeking_worker_takes_in_alone`, `crates/tod/tests/serve.rs`).
Until point 3 has ended, the front hands this unit no path.

1. Read in the deployment's record that `<made root>` was made for this play and serves nobody. It holds no `var` and
   meets the rules that point 4 of the page of a copy gives for `<new>`. Read that
   `systemctl show -p WorkingDirectory <unit>` prints it behind `WorkingDirectory=`. The unit's program is a build with
   the feature `agent`, and its environment holds the agent's names
   (`docs/decisions/550-the-agent-s-names-the-construction-site-and-its-working-figu.md`).
2. Say `unset data`, and start the unit by the first command of step 7. This start makes the root. Set `data` by the
   command above, again while the start is under way, and read the unit as started healthy by the rest of step 7.
3. Stop the unit by step 1. Pause the stopped root, and start the unit again by step 7. Say no pause through the front:
   one that reaches another root would pause that root.

       env -u TOD_FRONT_FOR tod pause "${data:?}"

   Good end: status 0 with one line that opens with `status at_ms=` and holds `paused=yes paused_at_ms=<ms> sources=-`
   (`header`, `crates/tod/src/render.rs`). Write `<ms>` down.
4. The front hands this unit its three paths from here on. While the unit runs, read the pause through it, with
   `TOD_FRONT` and `TOD_FRONT_REGION` exported:

       TOD_FRONT_FOR="${data:?}" tod status "$data"

   Good end: status 0, the first line holds `paused=yes` with the `paused_at_ms` of point 3, and no line opens with
   `service `. The front then reaches this root, since the pause was said on the stopped root alone. A line that opens
   with `service ` says that no process held the root, so the word read it itself and asked no front
   (`crates/tod/src/main.rs`). At another `paused_at_ms`, or at `paused=no`, the front reaches another root. At status 1
   or 3 the line names the cause (`crates/tod/src/forward.rs`). At each of these the play stops, with no event sent.
5. Read the health document, the answer of `GET /v1/health`, through the front. `health.json` beside `<data>` holds no
   figure of a source. No landed line gives a command for that signed call. Good end: `pid` is the unit's `MainPID`,
   `paused` is `true`, and `sources` lists `triage` and then `intake`, which tells a configured service, each with
   `accepted` 0. A list of `intake` alone is a service that lost its names, and its root can never hold a `triage`
   source: the play stops, and a later one takes another fresh root.

**The row `intake` reads `accepted` 0 at every later read of this document.** Another figure there, or one above 1 on the
row `triage`, is an event of another caller: the play stops, and the root is kept until whoever owns the deployment has
those events back.

## Act 4. The send (the operator)

*Not played.* Lay the bundle file of act 2 into the directory that the sender reads. List the sender's event files with
`ls -lA --full-time`, run the sender by the deployment's own command, and list them again. On the new event file, on the
sender's host:

    cat "<event file>"
    sha256sum "<event file>"

Good end: the sender names one new event of the feed `dst`, its record holds one line for it, and one event file more of
that feed stands. The file holds the seven members, with `v` the number 1, `feed` `dst` and a `body` that is an object,
no text, of the bundle's four members with equal values and no fifth. Write down the `id` and the SHA-256. At any other
end the play stops.

## Act 5. The carry, in each region (the operator)

*Not played.* Copy that event file, and no other, to a local directory of the host, outside `<data>`. Set `events` to it
by the command of `the-carry-word.md`, which prints the front and its region too. Then:

    find "${events:?}" -type f -name '*.json' -exec sha256sum {} +
    /usr/bin/aws --version
    tod carry "$events"; echo $?
    cat "$events.carried"
    b3sum --no-names "<the event file below events>"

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

Then bring each region's `202` line to the sender's record as the deployment does it, and read condition 3 there.

## Act 7. The route, while the unit runs (the operator)

*Not played.* Read the health document again. Good end: `sources` lists `triage` and then `intake`, and the row `triage`
reads `pending` 1 and `unread` 0: the paused store took the event in. This is the play's first read of that. A bound
event reads `pending` 1 too, so read 2 of act 6 is the one that shows no task. At `unread` 1 or `pending` 0 the store
did not take the event in: the play stops here, the figures are written down, and the lane writes a request.

## Act 8. Once (the operator)

*Not played.* Run the sender a second time. Good end: it ends as in act 4, no line says that it read no bundle file, it
names no new event of the feed `dst`, no new event file holds that feed, and the event file of act 4 keeps its SHA-256.
Then, on each host:

    sha256sum "${events:?}.carried"
    tod carry "$events"; echo $?
    sha256sum "$events.carried"

Good end: status 0 with `carry files=1 retired=1 posted=0 accepted=0 refused=0 left=0`, and two equal sums. The health
document still reads `accepted` 1 for `triage`. The command of point 4 of "The made roots and the pause" still comes to
its good end, with the same `paused_at_ms`: a pause that was lifted and said again has another time. At any other end
the play stops.

## Act 6. The stored event, in each region (the operator)

*Not played.* Set `data` and `at` by "Set the names" of the page of a copy, with the made root as `<root>`. Take its
points 1 to 3 up to the end of the read back, and leave out the word that closes the taking: this root is not started
again. The reads below open the copy, and the host's `sqlite3` can write to it, so from here on it is a copy to read and
none to lay. Never read the root itself.

    copy="${data:?}-aside-${at:?}" && test -f "$copy/records/store.db" && test -f "$copy/spool/spool.db" && test -d "$copy/blobs" && echo "$copy"

Take the first command of step 4 to its good end, and then the four reads:

1. The event:

       sqlite3 -init /dev/null -noheader -list -separator '|' "$copy/records/store.db" "SELECT CAST(substr(delivery, CASE WHEN substr(delivery,8,1) < x'80' THEN 9 ELSE 10 END) AS TEXT) AS id, pending_source IS NOT NULL AS pending FROM record WHERE kind = 2 AND substr(delivery,1,7) = x'06747269616765';" < /dev/null

   Good end: one row, `<id>|1`, with the `id` of act 4. The seven bytes are the length 6 and `triage`, so the row stands
   under that source. `route` (`crates/tod/src/triage/route.rs`) puts a `dst` event whose `body` is not `null` there
   only as a bundle, with its finding as subject.
2. No other event, and no task:

       sqlite3 -init /dev/null -noheader -list "$copy/records/store.db" "SELECT count(*) FROM record WHERE kind = 2; SELECT count(*) FROM record WHERE kind = 3;" < /dev/null

   Good end: two lines, `1` and `0`. No task was bound, so no session ran.
3. The spool:

       sqlite3 -init /dev/null -noheader -list -separator '|' "$copy/spool/spool.db" "SELECT last, acked, last - (SELECT position FROM base) AS appended FROM source WHERE name = CAST('triage' AS BLOB);" < /dev/null

   Good end: one row whose first two numbers are equal and whose third is `1`: one position appended, and acknowledged.
4. The payload, with the digest of act 5's `202` line:

       digest="<the 64 digits>"
       for db in "$copy"/blobs/*.db; do echo "$db"; sqlite3 -init /dev/null -noheader -list -separator '|' "$db" "SELECT length(data), writefile('<a new file outside the copy>', data) FROM blob WHERE hash = x'${digest:?}';" < /dev/null; done
       cmp "<the event file below events>" "<that new file>"

   Good end: one line `<n>|<n>` under one file alone, and `cmp` at status 0 with no line. The stored payload is then the
   event file to its last byte, and by act 4 its `body` holds the bundle's triple, whose finding is the name of act 2.
   This read comes from the code alone: the intake stores a payload under the BLAKE3 digest of its bytes. Where it gives
   no row, say so here, and claim the payload's equality no further than reads 1 to 3 and the digests of act 5 carry it.
   At rows under two files, or a difference by `cmp`, the play stops.

## The one id

The play fills this table. All its cells are equal at the good end.

| Where the event's `id` stands | First region | Second region |
|---|---|---|
| The sender's record (act 4) | not played | the same record |
| The event file on the host (act 5) | not played | not played |
| The stored row under `triage` (act 6) | not played | not played |

## What the play does not show

- Bytes that are no UTF-8, through a front. Acts 5 to 7 show what it hands on for a body sent with no content type.
- A session, a judgment or a report for the event. A paused store claims no task: that is the reason, and no measured
  row.

## Cleanup

*Not played.* Behind the last read, remove what this play made and nothing else, in this order. At a stop remove nothing
until whoever owns this play has said so on record. Each path is typed out as it was recorded.

1. **The front (the operator):** the deployment takes the front's three paths off the made root's unit. Then read the
   health figures of act 8 once more in the record: where a row held an event of another caller, remove nothing and hand
   the root over.
2. **The copies (the operator):** by the command of "Cleanup after recovery" of the first procedure, which the page of a
   copy names, on the recorded word of whoever owns the deployment. Its condition of a healthy start does not apply,
   since this root is not started again.
3. **The made roots (the operator):** with the unit stopped by step 1 and taken out of what starts it. Read in the
   deployment's record once more that the path is the made root and serves nobody:

       made="<recorded absolute path of the made root>" && test "$made/var/tod/data" = "${data:?}" && test -d "$data" && test -z "$(find "$made/var/tod" -maxdepth 1 -name 'data-aside-*')" && flock -n "$data" rm -r -- "$made/var"

   Good end: status 0. Status 1 with no line: the path is another one, a copy still stands beside `<data>`, or a process
   holds the root. Remove nothing then.
4. **The local directories of act 5 (the operator):** each directory, its record `<directory>.carried` and the file that
   read 4 of act 6 wrote. What a killed pass left under `/var/tmp` goes by "Cleanup" of `the-carry-word.md`.
5. **The scratch copy (the lane):** in the clone, `git worktree remove --force "${work:?}/copy"`, the same for
   `$work/planted` where the fallback was taken, and then `rm -r -- "$work"`.

Last read: `ls -d` on each recorded path but `<made root>` ends at status 2, and `git worktree list` names no copy.
`<made root>` stands with no `var`. The bundle file in the directory that the sender reads, the sender's event file and
its record are the deployment's. The deployment notes there that the roots which took this event are removed.

## What was measured

Nothing of the play. *Run ahead of it,* on 29 December 2026 on one host (aarch64, `sqlite3` 3.40.0, `b3sum` 1.8.9):

- **The change of act 1:** the producer's own lines passed `git apply --check` on the tree of the commit that `commit`
  names. The other commands of act 1 were not run.
- **The digest of act 2:** the same bytes for three other triples gave the ids that the entry on the finding pins,
  `00000000000054f99d4d7da291ef1360`, `000000000000be7d2180a04044e4c087` and `00000000000075f6373749e7fc345f0f`.
- **The `cmp` of act 2 and the reads of act 6:** on files made by hand, the databases from the landed layouts. No service
  wrote them. Read 1 gave a row for each event of `triage`, one with an `id` of 200 bytes, and none for the event of
  `intake`. Read 2 gave the counts that the file held. Reads 3 and 4 came as their good ends state them.
