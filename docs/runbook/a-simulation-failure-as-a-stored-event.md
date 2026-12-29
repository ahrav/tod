# A simulation failure as a stored event

## The state

One failing run of the repository's simulation is to be shown as one stored event under `triage`, once, on one made root
in each region. "What the play does not show" says what *once* leaves open. This page is a proof and no recovery. It
holds eight acts, taken in the order 1 to 5, then 7, 8 and 6: act 6 reads a copy of the stopped root, behind every send.
The play starts once the producer and the carry word stand on the default branch.

**No act of this page is played.** Each act says so until its reads stand under "What was measured".

- *The producer* is the pair of flags `--bundles` and `--build` of `tod-sim`
  (`docs/decisions/634-a-failed-run-of-the-simulation-leaves-one-bundle-file-named.md`). *A bundle file* is the one file
  that a failed run leaves under them. Its *triple* is its build, its seed and its invariant, and its *finding* is the
  id of that triple, by *the entry on the finding*
  (`docs/decisions/521-a-bundle-s-finding-is-an-id-of-its-build-seed-and-invariant.md`).
- *A sender* is a program outside this repository that writes *event files*. Each is one JSON object with the seven
  members `at`, `body`, `feed`, `id`, `port`, `source` and `v`.
- *The carry word* is `tod carry <directory>` with its record, by `the-carry-word.md`.
- *A made root* is a fresh root of a service configured for the agent
  (`docs/decisions/550-a-service-configured-for-the-agent-holds-two-sources-and-ano.md`), made for this play on a host
  of a deployment and removed behind its last read. It is never a root that serves.
- *The lane* is the builder's lane of ticket 636 and holds acts 1 to 3. *The operator* is the deployment's operator and
  holds the made roots and acts 4 to 8.
- *The first procedure* is `a-start-refused-by-the-word-rows.md`, and *step N* a step of it. *The page of a copy* is
  `a-copy-of-the-data-directory.md`. `README.md` says how to read `<data>`, `<unit>`, *status* and *stop*.

**The play stops** at each of these:

- ahead of act 4, the decision panel has not ruled on the producer's form as built, the invariant's text among it, or
  one of the conditions 1, 2, 4 and 5 is not met;
- behind act 5, condition 3 is not met;
- the read of an act differs from its good end, and the act names no cure;
- a step would name a root that serves, or a store other than a made root's.

Each is the *stop* of `README.md`, and a *stop* inside a step of another page stops the play too. Take first the reads
that the act asks for at its stop. Then send nothing further, remove nothing, and hand what was read to whoever owns the
deployment. A stop of acts 1 to 3 goes there too. Where the front hands a made root's unit its paths, the deployment
takes them off at the stop: until then the root can take in another event, so a figure written down at a stop is old by
the cleanup, which counts again.

## Set the names

On the lane's host, in a clone of the repository:

    commit=0507a1da1332dfeee5667a48c8eb2a883de16310 && work=$(mktemp -d "${TMPDIR:-/var/tmp}/failure-XXXXXX") && echo "$commit $work"

On the host of each made root, once its first start has made the root:

    data=$(realpath -e "<made root>/var/tod/data") && test -d "$data/records" && echo "$data"

Good end of each: status 0 with one line. Write it down. At any other end correct the path and run the command again.

The acts set further names: `producer`, `tree`, `stage`, `events`, `copy`, `finding`, `digest` and `out`. Write each
value down when it is set. A new shell sets what it needs as written down, such as
`commit="<the id>" work="<the path>"`: a second `mktemp` would name another directory. It exports `TOD_FRONT` and
`TOD_FRONT_REGION` with the values that point 4 of "The made roots and the pause" wrote down, whatever the deployment's
configuration names. A command that ends with `<name>: parameter null or not set` did not run: set the name, and run it
again.

## The ruling and the five conditions

The ruling is the decision panel's, and each condition is the deployment's to give. The play writes each read with its
date into the last column.

**This page is public.** A host, an address, a region, an account, a path, a person or a credential of a deployment
stands in the deployment's record alone. For a read that holds one, in this table or in any act, this page takes the
date, what was read and whether it came to its good end, and a quoted line keeps `<address>`, `<region>` or `<path>` in
that place. The event's `id`, the digests, the counts and the statuses stand here.

| | What has to stand | The read |
|---|---|---|
| Ruling | The decision panel has ruled on the producer's form as built. | Not read. To read: the ruling with its date, in the producer's decision file on the default branch. |
| 1 | A directory that a sender reads stands, and the bundle file of act 2 can be laid into it. The runs of the simulation whose failures the deployment is to hold pass `--bundles` with it and `--build` with their commit's id. While the play runs, no other run writes into it. | Not read. To read: the listing of the directory, and the command line of those runs. |
| 2 | The sender writes one event file for each bundle file it reads and says a line where it read none. A file it cannot parse fails no other file's send. | Not read. To read: the sender's lines, ahead of the play, for an empty directory and for one with a bundle file of another triple and a file that does not parse. Both runs use directories and a record apart from the play's, and no host copies from them. The deployment makes both runs, writes the other bundle by hand and removes what they leave. |
| 3 | The sender's record tells an event file that was written from an event that a region took, the second by the `202` line of the carry word's record in that region. | Not read. To read, behind act 5: the sender's record for this `id`. |
| 4 | On a host of each region the event files stand in a local directory, copied there under the identity that the host runs under. That identity may call the front's intake, operator and health paths. From point 4 of "The made roots and the pause" to act 6, or to a stop, the front hands the three to the made root's unit alone, and nobody else posts through it. Ahead of that point it hands the unit none of them. `TOD_FRONT` and `TOD_FRONT_REGION` are set where the word runs, and `TOD_FRONT_FOR` names the made root's `<data>` where a word on that root runs. | Not read. To read: the front's target for each of the three paths, at points 1 and 4; the environment of the word; and the deployment's own command for the signed `GET /v1/health` through that front. |
| 5 | The deployment states who may write an event file where the hosts copy from. That party sends under the feed word `dst`, and "which sender may use the feed word `dst` is a deployment's condition" (the entry on the finding). | Not read. To read: that statement with its date. |

## Act 1. The failing run (the lane)

*Not played.* The seed list records seed 59079 of the case `sim::i2::one_action_one_write_across_workers` as failed with
`end_work(I6.i)` at the commit that `commit` names, and as passing behind a later change (`sim/seeds.txt`). So the run
is taken on a scratch copy of that commit, with the port's file of the default branch and the producer's change over it:

    git fetch origin main && producer=$(git log -1 --first-parent --diff-filter=A --format=%H origin/main -- crates/tod-sim/src/bundle.rs) && git show -s --format='%H %s' "${producer:?}"
    git worktree add --detach "${work:?}/copy" "${commit:?}" && tree="$work/copy" && echo "$tree"
    port=crates/tod-core/src/ports/failure_bundles.rs && git show "origin/main:$port" > "${tree:?}/$port"
    git diff "${producer:?}^1" "$producer" -- crates/tod-sim/src | git -C "${tree:?}" apply
    test -s "${tree:?}/crates/tod-core/src/ports/failure_bundles.rs" && test -s "$tree/crates/tod-sim/src/bundle.rs" && test "$(git -C "$tree" rev-parse HEAD)" = "${commit:?}" && cd "$tree" && cargo build --release --locked --bin tod-sim

`producer` is the merge that brought the producer to the default branch. Its change is applied by its lines, since two
of the simulation's files differ between the two commits by other lines too. Good end: each command ends at status 0.
The last one builds only where both changes lie over the commit.

**Where the compiler refuses the copy,** take the fallback: a defect planted in a scratch copy of the default branch's
head, as `sim/seeds.txt` records such runs. At any other failure, such as a full disk, the play stops.

    git worktree add --detach "${work:?}/planted" origin/main && tree="$work/planted" && echo "$tree"

Each literal of acts 1 to 3 belongs to the run on the copy. So run nothing on this tree until this page holds, for the
planted run: why the copy did not build, the tree's commit, the plant, the text for `--build`, the case, the failing
seed, a seed that passes under the plant, and the commands of acts 1 to 3 with these. Act 2's name then comes from its
digest command with that run's lengths, seed and texts, and never from the file that the run wrote.

Then the run:

    mkdir "${work:?}/bundles"
    cd "${tree:?}" && cargo run --release --locked --bin tod-sim -- --seed 59079 --case sim::i2::one_action_one_write_across_workers --build "${commit:?}" --bundles "${work:?}/bundles"; echo $?

- **Good end:** status 1. The report line opens with
  `tod-sim case=sim::i2::one_action_one_write_across_workers seed=59079 ` and holds `verdict=fail:end_work(I6.i)`, and
  no line opens with `tod-sim: bundle`. A written file gets no line. Status 1 with no report line is no run: the `cd` or
  the build failed.
- **Status 2,** with a line `tod-sim: <reason>` and the usage line: no case ran. Correct the flag that the line names,
  and run the command again.
- **Status 1 with a line** `tod-sim: bundle <finding>.json not written: <step>: <error>`: the run failed as wanted and
  its file was not written. Cure the directory and run the command again. A second run of one failure writes the same
  name.
- **Status 0, or another verdict:** the copy is not the build that the seed list names. The play stops.

## Act 2. The bundle (the lane)

*Not played.*

    ls -A "${work:?}/bundles"
    printf '%s' '{"build":"0507a1da1332dfeee5667a48c8eb2a883de16310","seed":59079,"invariant":"sim::i2::one_action_one_write_across_workers end_work(I6.i)","artifacts":[]}' | cmp - "${work:?}/bundles/0000000000004f9da32cb6260f92c2d9.json"

Good end: `ls` prints that one name, and `cmp` ends at status 0 with no line. The file has no line end. Its name, less
`.json`, is the finding of its triple. The BLAKE3 command-line tool gives it from bytes that share no code with the
producer: the byte 1, the build's length, the build, the seed, the invariant's length and the invariant, each number as
8 little-endian bytes:

    { printf '\001\050\0\0\0\0\0\0\0'; printf %s 0507a1da1332dfeee5667a48c8eb2a883de16310; printf '\307\346\0\0\0\0\0\0\073\0\0\0\0\0\0\0'; printf %s 'sim::i2::one_action_one_write_across_workers end_work(I6.i)'; } | b3sum --no-names

Good end: a digest whose hexadecimal digits 13 to 32, behind twelve zeros, are the file's name. This command reads no
file, so it was run ahead of the play. It gave
`ff45cd7c50bc4f9da32cb6260f92c2d9c5587b1409f1ffe49b0b8fa124c1034c`. At another name or other bytes the play stops.

## Act 3. The control (the lane)

*Not played.* On the tree of act 1. Seed 177 is the first of the seed list at that commit, whose checks replay each
listed seed for every case:

    ls -gGA --full-time "${work:?}/bundles"
    cd "${tree:?}" && cargo run --release --locked --bin tod-sim -- --seed 177 --case sim::i2::one_action_one_write_across_workers --build "${commit:?}" --bundles "${work:?}/bundles"; echo $?
    ls -gGA --full-time "${work:?}/bundles"

Good end: status 0 with `verdict=pass`, and the two listings are equal. At any other end the play stops.

## The made roots and the pause (the operator)

*Not played.* Take this on one host of each region, ahead of act 4. The pause keeps the play from every session and
every model call: the loop of a paused store takes arrivals in and claims no task (`Stepper::step`,
`crates/tod/src/serve/run.rs`; the case `under_the_pause_a_seeking_worker_takes_in_alone`, `crates/tod/tests/serve.rs`).
Until point 3 has ended, the front hands this unit no path.

**Ahead of point 1,** with nothing made, read the ruling and the conditions 1, 2 and 5, and that the deployment's
command for the signed health call stands. Then read this host, with the `tod` that the unit is to start:

    env sqlite3 -init /dev/null :memory: "CREATE TABLE probe (a INTEGER) STRICT; SELECT writefile('/dev/null', x'00');" < /dev/null
    /usr/bin/aws --version
    tod carry; echo $?

Good end: the line `1` at status 0; a version; and `usage: tod carry <directory>` at status 2, which says that this
`tod` has the word. On the sender's host `b3sum --no-names /dev/null` prints 64 digits. Read here too what the points 1
and 2 of the page of a copy ask of a host, for act 6: root's rights for the read of the holders, `uname -r`, XFS under
`<made root>`, and `help syncfs` in `xfs_io`. At any other end cure the host and read again: nothing is made yet.

1. Read in the deployment's record that `<made root>` was made for this play and serves nobody. It holds no `var` and
   meets the rules that point 4 of the page of a copy gives for `<new>`. Read that
   `systemctl show -p WorkingDirectory <unit>` prints it behind `WorkingDirectory=`. The unit's program is a build with
   the feature `agent`, and its environment holds the agent's names
   (`docs/decisions/550-the-agent-s-names-the-construction-site-and-its-working-figu.md`). Read at the front that none
   of its three paths reaches this unit: until the pause stands, a post could start a session. Where one does, the
   deployment takes it off ahead of point 2. Where it cannot keep them off until point 3 has ended, the play stops.
2. Say `unset data`, and start the unit by the first command of step 7. This start makes the root. Set `data` by the
   second command of "Set the names". It ends at status 1 until the start has put the root in place, so run it again,
   with the path as it is, while the start is under way. Where the start was refused, read its lines by step 7, and
   stop. Then read the unit as started healthy by the rest of step 7.
3. Stop the unit by step 1. Pause the stopped root, and start the unit again by step 7. Say no pause through the front:
   one that reaches another root would pause that root.

       env -u TOD_FRONT_FOR tod pause "${data:?}"

   Good end: status 0 with one line that opens with `status at_ms=` and holds `paused=yes paused_at_ms=<ms> sources=-`
   (`header`, `crates/tod/src/render.rs`). Write `<ms>` down.
4. The front hands this unit its three paths from here on: read each target. While the unit runs, read the pause through
   the front, with `TOD_FRONT` and `TOD_FRONT_REGION` exported:

       TOD_FRONT_FOR="${data:?}" tod status "$data"

   Good end: status 0, the first line holds `paused=yes` with the `paused_at_ms` of point 3, and no line opens with
   `service `. The front then reaches this root, since the pause was said on the stopped root alone. A line that opens
   with `service ` says that no process held the root, so the word read it itself and asked no front
   (`crates/tod/src/main.rs`). At another `paused_at_ms`, or at `paused=no`, the front reaches another root. At status 1
   or 3 the line names the cause (`crates/tod/src/forward.rs`). At each of these the play stops, with no event sent.

   Write the front's address and its region into the deployment's record: act 5 compares both. This read shows the
   operator path alone. That the intake path reaches this root rests on the target that the deployment's front names.
5. Read the health document, the answer of `GET /v1/health`, through the front, by the deployment's command. No landed
   line gives one, and `health.json` beside `<data>` holds no figure of a source. No credential stands on the command
   line or in what is written down. Good end: `pid` is the unit's `MainPID`, `paused` is `true`, and `sources` lists
   `triage` and then `intake`, which tells a configured service, each with `accepted` 0. Where no such document comes,
   the play stops. A list of `intake` alone is a service that lost its names, and its root can never hold a `triage`
   source: the play stops, and a later one takes another fresh root.

**At every later read of this document `pid` is the unit's `MainPID`, and the row `intake` reads `accepted` 0.** At
another figure there, or at one above 1 on the row `triage`, the play stops and the root is kept. The figure does not
say whose post it was:

- An event of another caller. Whoever owns the deployment has it back ahead of the cleanup.
- This play's event, which `route` holds under `intake` where the `body` is no bundle to it, such as one with the seed
  `59079.0`. The lane writes a request.
- This play's event posted twice: `triage` then reads 2, and one event is stored.

The spool and the `id` tell them apart, read on a copy of the stopped root. This gives the posts that each source took,
and each post that no pass took in, which stands in the spool alone:

    env sqlite3 -readonly -init /dev/null -noheader -list -separator '|' "${copy:?}/spool/spool.db" "SELECT CAST(name AS TEXT), last - (SELECT position FROM base) FROM source; SELECT CAST(source AS TEXT), CAST(key AS TEXT) FROM delivery;" < /dev/null

Read 1 of act 6 gives the `id` of each stored event of `triage`, and with `x'06696e74616b65'` in the place of the seven
bytes that of `intake`.

## Act 4. The send (the operator)

*Not played.* Lay the bundle file of act 2 into the directory that the sender reads. List the sender's event files with
`ls -gGA --full-time`, run the sender by the deployment's own command, read its status by `echo $?` directly behind it,
and list them again. On the new event file, on the sender's host:

    cat "<event file>"
    sha256sum "<event file>"
    b3sum --no-names "<event file>"

Good end: the sender names one new event of the feed `dst`, its record holds one line for it, and one event file more of
that feed stands. The file holds the seven members, with `v` the number 1, `feed` `dst` and a `body` that is an object,
no text, of the bundle's four members with equal values and no fifth, the seed as the digits `59079`. Write down the
`id`, the SHA-256, the BLAKE3 digest, and the sender's status and lines. At any other end the play stops.

## Act 5. The carry, in each region (the operator)

*Not played.* Take this act, the word of act 8 and act 6 as the user that the service runs as. Make a private directory
for this play on the host, outside `<data>`, and copy that event file, and no other, into its `events`:

    stage=$(mktemp -d "${TMPDIR:-/var/tmp}/play-XXXXXX") && mkdir "$stage/events" && echo "$stage"

Set `events` to `$stage/events` by the command of `the-carry-word.md`. Good end: its second and third line are the
address and the region that point 4 wrote down. At any other value the play stops ahead of the word. Then the file:

    find "${events:?}" -type f -name '*.json' -exec sha256sum {} +

Good end: status 0 with one line, the SHA-256 of act 4. With no line, with a second one or at another sum the play stops
ahead of the word. Only behind that good end, and right behind it:

    /usr/bin/aws --version
    tod carry "${events:?}"; echo $?
    cat "$events.carried"
    sha256sum "$events.carried"

- The word ends at status 0 with `carry files=1 retired=0 posted=1 accepted=1 refused=0 left=0`.
- The record holds two lines: `tod-carry 1 <address> <region>`, with the two values of point 4, and
  `202 <digest> <path>` with the BLAKE3 digest of act 4. The word takes the digest from the bytes that it posts
  (`Event::read`, `crates/tod/src/carry.rs`), so equal digests say that act 4's bytes were posted. Write the digest and
  the record's SHA-256 down.
- The row `triage` of the health document reads `accepted` 1, which tells that the post reached this root. The document
  is of the loop's last pass, so where it reads 0, read it once more, with the row `intake`.

This is the first call of the word over the network to a deployment's front. Write down the client's version and each
end that was not the good one. At another end read the cause in the table of step 1 of `the-carry-word.md`, and take
none of its acts: the play stops, with no second post. The event may stand at the service behind an answer that is no
202, at `no answer was read`, at `the record did not take a line`, at `standard output failed` and where the word was
killed. So read the health document once more at the stop, and write down `accepted` and `append_failure_kind` of both
rows. An `accepted` of 1 says that a post reached the spool. A 0, or no document, leaves it open, and the cleanup's
count on a copy of the stopped root answers it. By the code, a second post takes a second position of the spool.

The record holds accepted files alone. A file that the door refuses stays in the directory: each later pass posts it
again, and says so by its text and its status, until an operator takes the file out. The word's text at that end is owed
here: a later step of the lane quotes it from the word as built.

Then bring each region's `202` line to the sender's record as the deployment does it, and read condition 3 there.

## Act 7. The route, while the unit runs (the operator)

*Not played.* Read the health document again. Good end: `sources` lists `triage` and then `intake`, and the row `triage`
reads `pending` 1 and `unread` 0: the paused store took the event in. This is the play's first read of that.
`tod status` by the command of point 4 says the same on its line `source=triage`: `pending=1`. A bound event reads
`pending` 1 too, so read 2 of act 6 is the one that shows no task. At `unread` 1 the store did not take the event in. At
`pending` 0 beside `unread` 0 it took the event in, and the event no longer waits, as behind a pause that was lifted. At
either the play stops here, the figures are written down, and the lane writes a request.

## Act 8. Once (the operator)

*Not played.* Ahead of it the deployment writes down which status its sender gives for a run with nothing new. Run the
sender a second time, and write down its status and lines. Good end: the status is that one, no line says that it read
no bundle file, it names no new event of the feed `dst`, its record still holds one line that names the event as
written, no new event file holds that feed, and the event file of act 4 keeps its SHA-256. Then, on each host, take the
`find` of act 5 to its good end again, and read the record:

    sha256sum "${events:?}.carried"

Good end: the record's SHA-256 of act 5. At another sum, or with no record, the play stops ahead of the word, which
would post the event again. Only behind that good end:

    tod carry "${events:?}"; echo $?
    sha256sum "$events.carried"

Good end: status 0 with `carry files=1 retired=1 posted=0 accepted=0 refused=0 left=0`, and the same sum again. The
health document still reads `accepted` 1 for `triage` and 0 for `intake`: write both down. The command of point 4 of
"The made roots and the pause" still comes to its good end, with the same `paused_at_ms`: a pause that was lifted and
said again has another time. At any other end the play stops. Where the second word printed no `carry` line, or one with
another `posted` than 0, take the reads that act 5 asks for at its stop.

## Act 6. The stored event, in each region (the operator)

*Not played.* This root is not started again. So first the deployment takes the front's three paths off the unit, and
takes the unit out of what starts it, at a boot too, and writes both down with the time. Then set `data` and `at` by
"Set the names" of the page of a copy, with the made root as `<root>`, and take its points 1 to 3 up to the end of the
read back. Leave out the word that closes the taking. The copy then holds all that this root took.

The reads below open the copy with `-readonly`: its main files and logs keep their bytes, and a `-shm` file can be made
or changed, so from here on it is a copy to read and none to lay. Never read the root itself.

    copy="${data:?}-aside-${at:?}" && test -f "$copy/records/store.db" && test -f "$copy/spool/spool.db" && test -d "$copy/blobs" && echo "$copy"

Take the first command of step 4 and the first of "Ahead of point 1" to their good ends in this shell, and then the four
reads. A read that ends at another status than 0 has read nothing: the play stops.

1. The event, with the name of this play's bundle file:

       finding="<the name of act 2, less .json>"
       env sqlite3 -readonly -init /dev/null -noheader -list -separator '|' "${copy:?}/records/store.db" "SELECT CAST(substr(delivery, CASE WHEN substr(delivery,8,1) < x'80' THEN 9 ELSE 10 END) AS TEXT) AS id, pending_source IS NOT NULL AS pending, hex(substr(body, 1, 34 + length(delivery))) = '02' || hex(key) || hex(delivery) || '01' || upper('${finding:?}') AS subject FROM record WHERE kind = 2 AND substr(delivery,1,7) = x'06747269616765';" < /dev/null

   Good end: one row, `<id>|1|1`, with the `id` of act 4. The seven bytes are the length 6 and `triage`, so the row
   stands under that source. `route` (`crates/tod/src/triage/route.rs`) puts a `dst` event whose `body` is not `null`
   there only as a bundle, with its finding as subject. The third column reads that subject: a stored event opens with
   its form level 2, its key, its delivery, the count 1 and the one subject (`Event`,
   `crates/tod-core/src/records/day_one.rs`). At `0` there the event is of another triple than act 2's, and the play
   stops.
2. No other stored event, and no task:

       env sqlite3 -readonly -init /dev/null -noheader -list "${copy:?}/records/store.db" "SELECT count(*) FROM record WHERE kind = 2; SELECT count(*) FROM record WHERE kind = 3;" < /dev/null

   Good end: two lines, `1` and `0`. No task was bound, so no session ran.
3. The spool, and no other accepted post:

       env sqlite3 -readonly -init /dev/null -noheader -list -separator '|' "${copy:?}/spool/spool.db" "SELECT last, acked, last - (SELECT position FROM base) AS appended FROM source WHERE name = CAST('triage' AS BLOB); SELECT count(*) FROM source; SELECT count(*) FROM delivery;" < /dev/null

   Good end: three lines. The first has two equal numbers and then `1`: one position appended, and acknowledged. The
   second is `1` and the third `0`: no other source ever took a post (`append`, `crates/tod-intake-spool/src/lib.rs`),
   and no delivery waits. A unit that stops can still take a post behind its loop's last pass: it answers 202, and the
   post stands here alone. At any other end the play stops, and the root and the copy are kept.
4. The payload, by the digest of act 5's `202` line, written into a new directory:

       digest=$(awk '$1 == "202" { print $2 }' "${events:?}.carried") && echo "$digest"
       out=$(mktemp -d "${stage:?}/stored-XXXXXX") && echo "$out"
       for db in "${copy:?}"/blobs/*.db; do echo "$db"; (cd "${out:?}" && env sqlite3 -readonly -init /dev/null -noheader -list -separator '|' "$db" "SELECT length(data), writefile('payload', data) FROM blob WHERE hash = x'${digest:?}';" < /dev/null); echo "status $?"; done
       cmp "<the event file below events>" "${out:?}/payload" && sha256sum "$out/payload"

   Good end: `digest` is the one of act 4, each file reads `status 0`, one line `<n>|<n>` stands under one file alone,
   `cmp` prints nothing, and the sum is the SHA-256 of act 4. The stored payload is then act 4's event file to its last
   byte, and by act 4 its `body` holds the bundle's triple, whose finding is the name of act 2.

   This read comes from the code alone: the intake stores a payload under the BLAKE3 digest of its bytes. Where each
   file reads `status 0` and none gives a row, list what stands there:

       for db in "${copy:?}"/blobs/*.db; do echo "$db"; env sqlite3 -readonly -init /dev/null -noheader -list -separator '|' "$db" "SELECT lower(hex(hash)), length(data), CAST(data AS TEXT) FROM blob;" < /dev/null; echo "status $?"; done

   A text there with the event's `id`, in whatever spelling JSON gives it, is the event in other bytes: the play stops,
   and the root and the copy are kept. With no such text, say here that the read gave no row, and claim the payload's
   equality no further than reads 1 to 3 and the digests of act 5 carry it: act 4's bytes were posted, and the stored
   bytes were not read. At rows under two files, another sum, a difference by `cmp` or another status, the play stops.

## The one id

The play fills this table. All its cells are equal at the good end.

| Where the event's `id` stands | First region | Second region |
|---|---|---|
| The sender's record (act 4) | not played | the same record |
| The event file on the host (act 5) | not played | not played |
| The stored row under `triage` (act 6) | not played | not played |

## What the play does not show

- Bytes that are no UTF-8, through a front. Read 4 of act 6, where it gives its row, shows what a front hands on for a
  body sent with no content type.
- A second post of the event. The second word of act 8 makes no call, so the play shows that the sender's record and the
  carry word's record keep a repeat away. What the service does with a repeat stands in the code and in the landed cases
  `ep_5_intake_repeat_is_one_event` (`crates/tod/tests/endpoints.rs`): one source and `id` give one event on one root,
  and each repeat takes a position of the spool.
- A session, a judgment or a report for the event. A paused store claims no task: that is the reason, and no measured
  row.

## Cleanup

*Not played.* Behind the last read, remove what this play made and nothing else, in this order. At a stop remove nothing
until whoever owns the deployment has said so on record. Each path is typed out as it was recorded.

1. **The count (the operator):** a root is removed only behind reads 1 to 3 of act 6 on a copy that holds all that it
   took. Where the play stopped ahead of act 6, take the head of act 6 now, the front and the starter first. Take it
   again where the deployment's record does not show that the unit stayed off since that copy. Go on at one of two ends:
   - the three good ends of act 6, with the `id` of act 4;
   - nothing was posted: read 1 gives no row, read 2 gives `0` twice, and read 3 gives no first line and `0` twice.

   At any other count the two reads behind point 5 of "The made roots and the pause" say what stands there. Go on only
   where each stored event and each waiting delivery has the `id` of act 4, and the sources took no more posts than acts
   5 and 8 wrote down, one with no answer read among them. Otherwise, or where a read fails, remove nothing and hand the
   root over to whoever owns the deployment. No health figure and no word on record stands in the place of this count.
2. **The copies (the operator):** by the command of "Cleanup after recovery" of the first procedure, which the page of a
   copy names, on the recorded word of whoever owns the deployment. Its condition of a healthy start does not apply,
   since this root is not started again.
3. **The made roots (the operator):** with the unit still stopped, behind the count of point 1. Read in the deployment's
   record once more that the path is the made root and serves nobody:

       made="<recorded absolute path of the made root>" && test "$made/var/tod/data" = "${data:?}" && test -d "$data" && copies=$(find "$made/var/tod" -maxdepth 1 -name 'data-aside-*') && test -z "$copies" && flock -n "$data" rm -r -- "$made/var"

   Good end: status 0. Status 1 with no line: the path is another one, a copy still stands beside `<data>`, or a process
   holds the root. Remove nothing then. At a line of `rm` a part of the root can be gone: keep the unit off, run the
   command no second time, and hand the path and the lines to whoever owns the deployment.
4. **The directory of act 5 (the operator),** `stage`, with the event file, the record and what read 4 of act 6 wrote:

       gone="<recorded absolute path>" && case "$gone" in /*/play-??????) ;; *) false ;; esac && find "$gone" -maxdepth 2 -type f \( -name '*.json' -o -name events.carried -o -name payload \) -delete && find "$gone" -type d -empty -delete && test ! -e "$gone"

   What a killed pass left under `/var/tmp` goes by "Cleanup" of `the-carry-word.md`.
5. **The scratch copy (the lane),** in the clone:

       gone="<recorded absolute path>" && case "$gone" in /*/failure-??????) ;; *) false ;; esac && for tree in copy planted; do test ! -e "$gone/$tree" || git worktree remove --force "$gone/$tree" || break; done && test ! -e "$gone/copy" && test ! -e "$gone/planted" && find "$gone" -maxdepth 2 -type f -path '*/bundles/*.json*' -delete && find "$gone" -type d -empty -delete && test ! -e "$gone"

Good end of points 4 and 5: status 0. Each takes away the files that this play made, by their names, and then the empty
directories. At any other end the path is another one, or something else stands there: keep what is left, and hand its
path over as at a stop.

Last read: `ls -d` on each recorded path but `<made root>`, one path a call and copied from the record, ends at status
2, and `git worktree list` names no copy. `<made root>` stands with no `var`. The bundle file in the directory that the
sender reads, the sender's event file and its record are the deployment's. So is what the runs of condition 2 left, and
the deployment removes it, since its event file names a failure that no run gave. The deployment notes in its record
that the roots which took this event are removed.

## What was measured

Nothing of the play. *Run ahead of it,* on 29 December 2026 on one host (aarch64, `sqlite3` 3.40.0, `b3sum` 1.8.9), one
run a row. A later change of a command here, of the producer's lines or of a store's layout asks for a new run:

- **The change of act 1:** the lines of the producer's open draft at `94f7e9c0206f` passed `git apply --check` on the
  tree of the commit that `commit` names. The row is of that draft and of no landed change. With `echo` in the place of
  `cargo`, the guard ahead of the build ended at status 1 with the port's file alone and at 0 with both changes. No
  other command of act 1 was run, and nothing was built.
- **The digest of act 2:** the same bytes for three other triples gave the ids that the entry on the finding pins,
  `00000000000054f99d4d7da291ef1360`, `000000000000be7d2180a04044e4c087` and `00000000000075f6373749e7fc345f0f`.
- **The `cmp` of act 2,** on a file made by hand: status 0, and status 1 with one line end more. No producer wrote it.
- **The reads of act 6,** as they stand here with `-readonly`, on copies of seven roots that the service's own code
  wrote. Scratch cases over the test harness of `crates/tod/tests/start/configured.rs` at `a13fe2d94466` started a
  configured service, paused it, posted act 2's bundle as an event file to its door and let the loop take it in. They
  are no act of the play: no front, no sender, no word and no unit was there.
  - The event alone, and one with an `id` of 200 bytes: each read came to its good end. For the first the main files and
    logs kept their bytes.
  - A bundle of another build under the same `id`: the third column of read 1 gave `0`.
  - The event posted twice: `accepted` read 2, read 2 gave `1`, and the first line of read 3 ended with `2`.
  - The seed as `59079.0`: read 1 gave no row for `triage` and the `id` for `intake`, whose `accepted` read 1.
  - A second event of another feed: read 2 gave `2`, and read 3 gave `2` sources.
  - A post to `intake` that no pass took in, appended behind the service's end: reads 1 and 2 came to their good ends,
    and read 3 gave `2` and `1`. The read behind point 5 of the made roots gave one post for each source and the `id`
    that waits.
  - Read 4 with the digest of other bytes gave no row at `status 0` three times, and the list then showed the event's
    text. With a malformed digest no file read `status 0`.
- **Read 3 on a spool whose second source stands in the log alone,** made with `sqlite3`: it gave `2` and `1`, and the
  main file and the log kept their bytes. At a path of no file `sqlite3` ended at an error and made none.
- **The guards of the cleanup's points 3 to 5,** on made directories, with `echo` in the place of `rm` in point 3:
  status 1 with nothing removed at a parent's path, at a path cut short, at a value left empty, at a held root and
  beside a copy. Where git refused to remove the scratch copy, the bundle stayed. A file of another name stayed, at
  status 1.
