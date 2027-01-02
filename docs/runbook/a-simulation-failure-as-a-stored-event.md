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
takes them off at the stop and reads that at the front, by its configuration and with no request. Until then the root
can take in another event, so a figure written down at a stop is old by the cleanup, which counts again.

**A stop at a pause that may no longer stand begins with the unit.** From point 4 of "The made roots and the pause" on,
a read shows it by `paused=no`, by `paused` `false`, by another `paused_at_ms` than point 3 wrote down, or, behind the
post, by a `triage` row with the three figures `accepted=1, pending=0, unread=0` in the same document. A paused
document with all three at zero can precede the post: take the reread of act 5. Behind the post the stop also holds
where neither `tod status` nor the health document gives the pause. The made root can then claim the event's task and
start a session. So stop the made
root's own unit at once, the one of point 1 there, by step 1 on its host, ahead of the handover and of every other read.
That needs nobody's word and removes nothing. Such an answer proves neither a lifted pause nor a session, and it can
also be another root's: stop no other unit for it. Hold off whatever starts the unit until the cleanup's count has
ended. Write down the read that showed it, and write each live read that the act still asks for as not read: start
nothing again for one. The stop keeps the unit from a further claim. It undoes no claim and no model call made before
it, and read 2 of act 6 tells whether a task was bound.

## Set the names

On the lane's host, in a clone of the repository:

    commit=0507a1da1332dfeee5667a48c8eb2a883de16310 && work=$(mktemp -d "${TMPDIR:-/var/tmp}/failure-XXXXXX") && echo "$commit $work"

On the host of each made root, once its first start has made the root:

    data=$(realpath -e "<made root>/var/tod/data") && test -d "$data/records" && echo "$data"

Good end of each: status 0 with one line. Write it down. At any other end correct the path and run the command again.

The acts set further names: `producer`, `tree`, `stage`, `events`, `copy`, `finding`, `id_hex`, `digest` and `out`.
Write each value down when it is set. A new shell sets what it needs as written down, such as
`commit="<the id>" work="<the path>"`: a second `mktemp` would name another directory. It exports `TOD_FRONT` and
`TOD_FRONT_REGION` with the two lines that point 4 of "The made roots and the pause" printed, whatever the deployment's
configuration names. A command that ends with `<name>: parameter null or not set` did not run: set the name, and run it
again.

**The user.** On a region's host run every command of this page as the user that the service runs as and with one
`PATH`, the reads ahead of point 1 among them: the directory of act 5, the record and the copy are private to that user.
Two take other rights: the read of the holders takes root's, and a stop or a start of the unit takes the manager's. The
sender's host and the lane's clone have users of their own.

## The ruling and the five conditions

The ruling is the decision panel's, and each condition is the deployment's to give. The play writes each read with its
date into the last column.

**This page is public.** A host, an address, a region, an account, a path or a person of a deployment stands in the
deployment's record alone. For a read that holds one, in this table or in any act, this page takes the date, what was
read and whether it came to its good end, and a quoted line keeps `<address>`, `<region>` or `<path>` in that place. The
event's `id`, the digests of the bundle and of the event file, the counts and the statuses stand here. The carry
record's SHA-256 covers the front's address, so it stands in the deployment's record, and this page says whether the two
sums of a region were equal. **A credential is written down nowhere,** here or there: it stands on no command line and
in no output that is kept. Of an environment that holds one read the names alone.

| | What has to stand | The read |
|---|---|---|
| Ruling | The decision panel has ruled on the producer's form as built. | Ruled on 29 December 2026, in the producer's decision file landed by #641. The invariant is the case name, one space and the failure id. The file is synced before rename. |
| 1 | A directory that a sender reads stands, and the bundle file of act 2 can be laid into it. The runs of the simulation whose failures the deployment is to hold pass `--bundles` with it and `--build` with their commit's id. While the play runs, no other run writes into it. | Not read. To read: the listing of the directory, and the command line of those runs. |
| 2 | The sender writes one event file for each bundle file it reads and says a line where it read none. A file it cannot parse fails no other file's send. | Not read. To read, ahead of the play, the sender's status and lines for three runs: over an empty directory; over one with a bundle file of another triple and a file that does not parse; and over that directory again, with the same record and the file that does not parse taken out. The third is a run with nothing new, and act 8 compares with its status. The runs use directories and a record apart from the play's, and no host copies from them. The deployment makes them, writes the other bundle by hand and removes what they leave. |
| 3 | The sender's record tells an event file that was written from an event that a region took, the second by the `202` line of the carry word's record in that region. | Not read. To read, behind act 5: the sender's record for this `id`. |
| 4 | On a host of each region the event files stand in a local directory, copied there under the identity that the host runs under. That identity may call the front's intake, operator and health paths. From point 4 of "The made roots and the pause" to act 6, or to a stop, the front hands the three to the made root's unit alone, and nobody else posts through it. Ahead of that point it hands the unit none of them. `TOD_FRONT` and `TOD_FRONT_REGION` are set where the word runs, and `TOD_FRONT_FOR` names the made root's `<data>` where a word on that root runs. | Not read. To read: the front's target for each of the three paths, at points 1 and 4, in each region right ahead of the word of act 5, and once they are taken off; the names in the environment of the word; and the deployment's own command for the signed `GET /v1/health` through that front. |
| 5 | The deployment states who may write an event file where the hosts copy from. That party sends under the feed word `dst`, and "which sender may use the feed word `dst` is a deployment's condition" (the entry on the finding). | Not read. To read: that statement with its date. |

## Act 1. The failing run (the lane)

*Not played.* The seed list records seed 59079 of the case `sim::i2::one_action_one_write_across_workers` as failed with
`end_work(I6.i)` at the commit that `commit` names, and as passing behind a later change (`sim/seeds.txt`). So the run
is taken on a scratch copy of that commit, with the port's file of the default branch and the producer's change over it:

    git fetch origin main && producer=$(git log -1 --first-parent --diff-filter=A --format=%H origin/main -- crates/tod-sim/src/bundle.rs) && git show -s --format='%H %s' "${producer:?}"
    git worktree add --detach "${work:?}/copy" "${commit:?}" && tree="$work/copy" && echo "$tree"
    port=crates/tod-core/src/ports/failure_bundles.rs && git show "origin/main:$port" > "${tree:?}/$port"
    git diff "${producer:?}^1" "$producer" -- crates/tod-sim/src | git -C "${tree:?}" apply
    git -C "${tree:?}" diff --quiet origin/main -- crates/tod-core/src/ports/failure_bundles.rs && test -s "$tree/crates/tod-sim/src/bundle.rs" && test "$(git -C "$tree" rev-parse HEAD)" = "${commit:?}" && cd "$tree" && cargo build --release --locked --bin tod-sim

`producer` is the merge that brought the producer to the default branch. Its change is applied by its lines, since two
of the simulation's files differ between the two commits by other lines too. Good end: each command ends at status 0.
The last one starts cargo only where both changes lie over the commit, which holds an earlier form of the port's file.
Where it ends with no line of cargo, a change is not laid or `tree` is another path, and that is no refusal of the
compiler. Where `git -C "$tree" rev-parse HEAD` does not print the commit, correct `tree`. Where
`crates/tod-sim/src/bundle.rs` is missing, run the fourth command again. Otherwise run the third again, since the port's
file is not the default branch's. Then run the last one again.

**Where the compiler refuses the copy,** by an error of its own on the tree with both changes, take the fallback: a
defect planted in a scratch copy of the default branch's head, as `sim/seeds.txt` records such runs. At any other
failure, such as a full disk, the play stops.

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
  no line opens with `tod-sim: bundle`. A written file gets no line.
- **Status 1 with no report line:** no verdict was read. A line of the shell on `cd` says that nothing ran: correct
  `tree`, and run the command again. At any other line, such as one that opens with `tod-sim: case `, the play stops.
- **Status 101 with an error of cargo:** cargo did not build the program, and no case ran. The build above had passed,
  so the play stops.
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
Until point 3 has ended, the front hands this unit no path. A stop in point 2 or 3 begins with step 1 on this unit, also
where step 7 leaves it as it runs, since it runs with no pause there.

**Ahead of point 1,** with nothing made, read the ruling and the conditions 1, 2 and 5, and that the deployment's
command for the signed health call stands. Then read this host, with the `tod` that the unit is to start:

    env sqlite3 -init /dev/null :memory: "CREATE TABLE probe (a INTEGER) STRICT; SELECT writefile('/dev/null', x'00'); SELECT hex(json_extract(CAST(readfile('/dev/null') AS TEXT) || '{\"id\":\"A\"}', '$.id'));" < /dev/null
    /usr/bin/aws --version
    tod carry; echo $?

Good end: the lines `1` and `41` at status 0; a version; and `usage: tod carry <directory> [<path word>]` at status 2, which
says that this `tod` has the word. On the sender's host `b3sum --no-names /dev/null` prints 64 digits. Read here too
what the points 1 and 2 of the page of a copy ask of a host, for act 6: root's rights for the read of the holders,
`uname -r`, XFS under `<made root>`, and `help syncfs` in `xfs_io`. At any other end cure the host and read again:
nothing is made yet.

1. Read in the deployment's record that `<made root>` was made for this play and serves nobody. It holds no `var` and
   meets the rules that point 4 of the page of a copy gives for `<new>`. Its path holds ASCII letters, digits and
   `/._-+@` alone, which the removal of the cleanup asks for. Read that
   `systemctl show -p WorkingDirectory <unit>` prints it behind `WorkingDirectory=`. The unit's program is a build with
   the feature `agent`, and its environment holds the agent's names
   (`docs/decisions/550-the-agent-s-names-the-construction-site-and-its-working-figu.md`). Read at the front that none
   of its three paths reaches this unit: until the pause stands, a post could start a session. Where one does, the
   deployment takes it off ahead of point 2. Where it cannot keep them off until point 3 has ended, the play stops.
2. Say `unset data`, and start the unit by the first command of step 7. This start makes the root. Set `data` by the
   second command of "Set the names". It ends at status 1 until the start has put the root in place, so run it again,
   with the path as it is, while the start is under way. Where the start was refused, read its lines by step 7, and
   stop. Then read the unit as started healthy by the rest of step 7.
3. Stop the unit by step 1, and pause the stopped root. Say no pause through the front: one that reaches another root
   would pause that root.

       env -u TOD_FRONT_FOR tod pause "${data:?}"

   Good end: status 0 with one line that opens with `status at_ms=` and holds `paused=yes paused_at_ms=<ms> sources=-`
   (`header`, `crates/tod/src/render.rs`). Write `<ms>` down. Only behind that good end start the unit again by step 7.
   At any other end it stays off, and the play stops.
4. The front hands this unit its three paths from here on: read each target. While the unit runs, read the pause through
   the front, with `TOD_FRONT` and `TOD_FRONT_REGION` exported:

       printenv TOD_FRONT TOD_FRONT_REGION && TOD_FRONT_FOR="${data:?}" tod status "$data"

   Good end: status 0. The first two lines are the address and the region that this call used, the third holds
   `paused=yes` with the `paused_at_ms` of point 3, and no line opens with `service `. The front then reaches this root,
   since the pause was said on the stopped root alone. A line that opens with `service ` says that no process held the
   root, so the word read it itself and asked no front (`crates/tod/src/main.rs`). At another `paused_at_ms`, or at
   `paused=no`, the front reaches another root. At status 1 with no line of `tod`, one of the two names is not exported.
   At another status 1 or at 3 the line names the cause (`crates/tod/src/forward.rs`). At each of these the play stops,
   with no event sent.

   Copy the two printed lines into the deployment's record: act 5 compares both. This read shows the operator path
   alone. That the intake path reaches this root rests on the target that the deployment's front names.
5. Read the health document, the answer of `GET /v1/health`, through the front, by the deployment's command. No landed
   line gives one, and `health.json` beside `<data>` holds no figure of a source. No credential stands on the command
   line or in what is written down. Good end: `pid` is the unit's `MainPID`, `paused` is `true`, and `sources` lists
   `triage` and then `intake`, which tells a configured service, each with `accepted` 0. Write the `pid` into the
   deployment's record. Where no such document comes, the play stops. A list of `intake` alone is a service that lost
   its names, and its root can never hold a `triage` source: the play stops, and a later one takes another fresh root.

**At every read of this document read `systemctl show -p MainPID <unit>` first: `pid` is that number, and at a later
read still the one of point 5.** At another number the play stops and the root is kept. Hand over both numbers and the
front's target for the health path, in the deployment's record. Where the unit's own `MainPID` changed, the unit was
started again: `accepted` comes from the spool's positions, so a document with the new number still speaks of this root.
Where `pid` is not the unit's `MainPID`, the document is of another process, and what it says of this root is open.
Neither says that a post failed.

**At every later read the row `intake` reads `accepted` 0.** At another figure there, or at one above 1 on the row
`triage`, the play stops and the root is kept. The figure does not say whose post it was:

- An event of another caller. Whoever owns the deployment has it back ahead of the cleanup.
- This play's event, which `route` holds under `intake` where the `body` is no bundle to it, such as one whose seed is
  written with a fraction. The lane writes a request.
- This play's event posted twice: `triage` then reads 2, and one event is stored.

Reads 1 and 3 of act 6, on a copy of the stopped root, list each stored event and each post that no pass took in, with
its source and whether its `id` is act 4's in bytes. An event of another `id` is another caller's. An equal `id` names
no caller, since everyone who carries the same event file has it: point 1 of the cleanup says what else it takes.

## Act 4. The send (the operator)

*Not played.* Lay the bundle file of act 2 into the directory that the sender reads. List the sender's event files with
`ls -gGA --full-time`, run the sender by the deployment's own command, read its status by `echo $?` directly behind it,
and list them again. On the new event file, on the sender's host:

    cat "<event file>"
    sha256sum "<event file>"
    b3sum --no-names "<event file>"

Good end: the sender names one new event of the feed `dst`, its record holds one line for it, and one event file more of
that feed stands. The file holds the seven members, with `v` the number 1, `feed` `dst` and a `body` that is an object,
no text, of the bundle's four members with equal values and no fifth. Compare it with `cat` on the bundle file: the seed
stands with the same digits, with no quote, no fraction and no exponent. The `id` holds no `\u0000`, where the command
of act 6 would cut it. Write down the `id`, the SHA-256, the BLAKE3 digest, and the sender's status and lines. At any
other end the play stops.

## Act 5. The carry, in each region (the operator)

*Not played.* Make a private directory for this play on the host, outside `<data>`, and copy that event file, and no
other, into its `events`:

    stage=$(mktemp -d "${TMPDIR:-/var/tmp}/play-XXXXXX") && mkdir "$stage/events" && echo "$stage"

Set `events` to `$stage/events` by the first command of `the-carry-word.md`. Good end: its second and third line are the
address and the region that point 4 printed. At any other value the play stops ahead of the word. Then the file:

    find "${events:?}" -type f -name '*.json' -exec sha256sum {} +

Good end: status 0 with one line, the SHA-256 of act 4. With no line, with a second one or at another sum the play stops
ahead of the word. Write down what `/usr/bin/aws --version` prints.

Then read the front and the pause again, in each region and in the shell that takes the word, since both can have
changed since point 4 of "The made roots and the pause". First read at the front that each of its three paths still has
this unit as its target. Then take the command of that point 4 to its good end once more: the same address and region,
`paused=yes` and the same `paused_at_ms`. At any other end the play stops ahead of the word. The two reads show an
earlier change and keep off no later one: condition 4 does that. Only behind both good ends, and right behind them:

    tod carry "${events:?}"; echo $?
    cat "$events.carried"
    sha256sum "$events.carried"

- The word ends at status 0 with `carry files=1 retired=0 posted=1 accepted=1 refused=0 left=0`.
- The record holds two lines: `tod-carry 1 <address> <region>`, with the two values of point 4, and
  `202 <digest> <path>` with the BLAKE3 digest of act 4. The word takes the digest from the bytes that it posts
  (`Event::read`, `crates/tod/src/carry.rs`), so equal digests say that act 4's bytes were posted. Write the digest
  down as `digest`, and the record's SHA-256 into the deployment's record.
- The row `triage` of the health document reads `accepted` 1: a post reached this root. The document is of the loop's
  last pass, so where it reads 0, read it once more, with the row `intake`. If the second sample still shows zero,
  stop with intake unconfirmed. Those zeros alone do not show that the pause lifted. Do not post again.

This is the first call of the word over the network to a deployment's front. Write down the client's version and each
end that was not the good one. At another end read the cause in the table of step 1 of `the-carry-word.md`, and take
none of its acts: the play stops, with no second post. The event may stand at the service behind an answer that is no
202, at `no answer was read`, at `the record did not take a line`, at `standard output failed`, at
`tod carry: the client's home was not removed` at status 1 (the word prints it behind a call whatever that call's answer
was, so read the `202` line of the record and the count `accepted=`, and where there is no line and the count is 0,
treat the event as one whose answer was not read) and where the word was
killed. So read the health document once more at the stop, and write down `accepted` and `append_failure_kind` of both
rows. An `accepted` of 1 says that a post reached the spool. A 0, or no document, leaves it open, also beside a `202`
line: the count of the cleanup, on a copy of the stopped root, says whether this root took the event, and its point 1
says what follows. By the code, a second post takes a second position of the spool.

Of the files that the word posts, the record holds the accepted ones alone. A file that the door refuses gets no line
and stays in the directory: each later pass posts it again, and says so by its text and its status, until an operator
takes the file out. The play takes no such pass. For one such file, with the client and cleanup otherwise successful,
the word prints `tod carry: the front or the service answered with a refusal or an error` on standard error and exits
at status 1 (`carry`, `crates/tod/src/carry.rs`).

Then bring each region's `202` line to the sender's record as the deployment does it, and read condition 3 there.

## Act 7. The route, while the unit runs (the operator)

*Not played.* Read the health document again, and take the command of point 4 of "The made roots and the pause". Good
end: `paused` is `true` and the command comes to its good end with the same `paused_at_ms`, so the pause stands.
`sources` lists `triage` and then `intake`, and the row `triage` reads `pending` 1 and `unread` 0: the paused store took
the event in. This is the play's first read of that. The print of `tod status` says the same: `pending=1` on the line
`source=triage` and `unread=0` on the line `spool source=triage`. A bound event reads `pending` 1 too, so this figure
shows no pause, and read 2 of act 6 is the one that
shows no task. At `unread` 1 the store did not take the event in. At `pending` 0 beside `unread` 0 it took the event in,
and the event no longer waits, as behind a pause that was lifted: stop the unit first, as "The state" says. At either
the play stops here, the figures are written down, and the lane writes a request.

## Act 8. Once (the operator)

*Not played.* On the sender's host list the sender's event files with `ls -gGA --full-time`, run the sender a second
time, read its status by `echo $?` directly behind it, list them again, and take the sum of act 4's event file:

    sha256sum "<event file>"

Write down the status and the lines. If the sender archived the bundle, compare its status and line with the
empty-directory run of condition 2. If the bundle still stands, compare with the third run of condition 2 instead.
In both cases it names no new event of the feed `dst`. The second listing holds no event
file of that feed that the first lacks, and the sum is the SHA-256 of act 4. A new file of another feed is no failure.
The sender's record still holds one line that names the event as written. The regions' `202` lines, which act 5 brought
there, are counted apart. At any other end the play stops. Then, on each region's host, take the `find` of act 5 to its
good end again, and read the record:

    sha256sum "${events:?}.carried"

Good end: the record's SHA-256 of act 5. At another sum, or with no record, stop. Keep the local directory unchanged
between this check and the word. Compare the single file's relative path with the path in the verified record too:

    relative=$(find "${events:?}" -type f -name '*.json' -printf '%P\n') && receipt=$(tail -n +2 -- "$events.carried") && test "$receipt" = "202 ${digest:?} $relative"

Good end: status 0. At any other end stop before the word: even with the same bytes, a renamed file is due for a post.
Only behind that good end:

    tod carry "${events:?}"; echo $?
    sha256sum "$events.carried"

Good end: status 0 with `carry files=1 retired=1 posted=0 accepted=0 refused=0 left=0`, and the same sum again. The
health document still reads `accepted` 1 for `triage` and 0 for `intake`: write both down. The command of point 4 of
"The made roots and the pause" still comes to its good end, with the same `paused_at_ms`: a pause that was lifted and
said again has another time, and there too the unit is stopped first, as "The state" says. At any other end the play
stops. Where the second word printed no `carry` line, or one with another `posted` than 0, take the reads that act 5
asks for at its stop.

## Act 6. The stored event, in each region (the operator)

*Not played.* This root is not started again. So first the deployment takes the front's three paths off the unit, and
takes the unit out of what starts it, at a boot too. Read at the front that none of its paths has this unit as its
target, by the front's own configuration and with no request, and write both down with the time. Then set `data` and
`at` by "Set the names" of the page of a copy, with the made root as `<root>`, and take its points 1 to 3 up to the end
of the read back. Leave out the word that closes the taking. The copy then holds all that this root took.

The reads below open the copy with `-readonly`: its main files, and the logs that stand ahead of the read, keep their
bytes. A read can make or change a `-shm` file, and beside a store with no `-wal` it can make an empty one. Both can
stay behind it, so from here on it is a copy to read and none to lay. Never read the root itself.

    copy="${data:?}-aside-${at:?}" && test -f "$copy/records/store.db" && test -f "$copy/spool/spool.db" && test -d "$copy/blobs" && echo "$copy"

Take the first command of "Ahead of point 1" in this shell: status 0 with `1` and `41`. It checks STRICT tables,
the shell's file functions and the JSON extraction of an ID. At any other end the play stops. Then set the bytes of act 4's `id`, from the event file of act 5:

    finding="<the name of act 2, less .json>"
    id_hex=$(env sqlite3 -init /dev/null -noheader -list :memory: "SELECT hex(json_extract(CAST(readfile('/dev/stdin') AS TEXT), '$.id'));" < "<the event file below events>") && test -n "$id_hex" && echo "$id_hex"

Good end: status 0 with one line, the `id` of act 4 in hexadecimal digits, with each escape of its JSON resolved. An
`id` is text of its sender: another one can print as act 4's, so the reads compare bytes. Then the four reads. A read
that ends at another status than 0 has read nothing: the play stops.

1. Each stored event, of every source:

       env sqlite3 -readonly -init /dev/null -noheader -list -separator '|' "${copy:?}/records/store.db" "SELECT source, id = x'${id_hex:?}', pending, subject, iif(subject, payload, '-'), iif(id = x'$id_hex', CAST(id AS TEXT), hex(id)) FROM (SELECT iif(substr(delivery,1,7) = x'06747269616765', 'triage', iif(substr(delivery,1,7) = x'06696e74616b65', 'intake', 'other')) AS source, iif(substr(delivery,1,7) IN (x'06747269616765', x'06696e74616b65'), substr(delivery, iif(substr(delivery,8,1) < x'80', 9, 10)), delivery) AS id, pending_source IS NOT NULL AS pending, hex(substr(body, 1, 43 + length(delivery))) = '02' || hex(key) || hex(delivery) || '01' || upper('${finding:?}') || '08666565642E647374' AS subject, lower(hex(substr(body, 44 + length(delivery), 32))) AS payload FROM record WHERE kind = 2);" < /dev/null

   Good end: one row, `triage|1|1|1|<digest>|<id>`, with the BLAKE3 digest and the `id` of act 4. Judge each column:

   - The source. The seven bytes are the length 6 and `triage`, so the row stands under that source. `route`
     (`crates/tod/src/triage/route.rs`) puts a `dst` event whose `body` is not `null` there only as a bundle, with its
     finding as subject. `other` is a source that this service does not have.
   - `1` where the `id` is act 4's in bytes. At `0` the last column holds the `id` in hexadecimal digits, behind `other`
     the whole delivery: the event is another caller's.
   - `1` where the event waits for a task.
   - `1` where the event has one subject, the finding of act 2, and the kind `feed.dst`. A stored event opens with its
     form level 2, its key, its delivery, the count 1, the subject and the kind (`Event`,
     `crates/tod-core/src/records/day_one.rs`). At `0` read `finding` against act 2 first, since a mistyped one gives
     `0` too. Where it is right, the event is of another triple.
   - The digest under which the event names its payload, and `-` where the column ahead of it is `0`. At another digest
     than act 4's the event names other bytes.

   At any other end the play stops, and the root and the copy are kept.
2. The counts:

       counts=$(env sqlite3 -readonly -init /dev/null -noheader -list "${copy:?}/records/store.db" "SELECT count(*) FROM record WHERE kind = 2; SELECT count(*) FROM record WHERE kind = 3;" < /dev/null) && printf '%s\n' "$counts"

   Good end: two lines, `1` and `0`. The first is the number of rows that read 1 printed. No task was bound, so no
   session ran.
3. The spool, with each source that ever took a post (`append`, `crates/tod-intake-spool/src/lib.rs`) and each post that
   waits there:

       env sqlite3 -readonly -init /dev/null -noheader -list -separator '|' "${copy:?}/spool/spool.db" "SELECT 'source', CAST(name AS TEXT), last, acked, last - (SELECT position FROM base) FROM source; SELECT 'waits', CAST(source AS TEXT), key = x'${id_hex:?}', hex(key) FROM delivery;" < /dev/null

   Good end: one line, `source|triage|<n>|<n>|1`, with two equal numbers: one position appended, and acknowledged. A
   line that opens with `waits` is a post that no pass took in, with `1` in its third column where its `id` is act 4's
   in bytes. A unit that stops can still take a post behind its loop's last pass: it answers 202, and the post stands
   here alone. At any other end the play stops, and the root and the copy are kept.
4. The payload, by the digest of act 5's `202` line, written into a new directory:

       digest=$(awk '$1 == "202" { print $2 }' "${events:?}.carried") && echo "$digest"
       out=$(mktemp -d "${stage:?}/stored-XXXXXX") && echo "$out"
       for db in "${copy:?}"/blobs/*.db; do echo "$db"; (cd "${out:?}" && env sqlite3 -readonly -init /dev/null -noheader -list -separator '|' "$db" "SELECT length(data), writefile('payload', data) FROM blob WHERE hash = x'${digest:?}';" < /dev/null); echo "status $?"; done
       cmp "<the event file below events>" "${out:?}/payload" && sha256sum "$out/payload"

   Good end: `digest` is the one of act 4, each file reads `status 0`, one line `<n>|<n>` stands under one file alone,
   `cmp` prints nothing, and the sum is the SHA-256 of act 4. The stored payload is then act 4's event file to its last
   byte, and by act 4 its `body` holds the bundle's triple, whose finding is the name of act 2.

   This read comes from the code: the intake stores a payload under the BLAKE3 digest of its bytes. Ahead of the play it
   found its row on a root that the service's own code wrote ("What was measured"), and what a front hands on is still
   unread. Where each file reads `status 0` and none gives a row, the play stops, and the root and the copy are kept.
   Read 1 then says that the stored event names act 4's bytes, and no read found them. Say so here, and claim the
   payload's equality no further than reads 1 to 3 and the digests of act 5 carry it: act 4's bytes were posted, and the
   stored bytes were not read. At rows under two files, another sum, a difference by `cmp` or another status, the play
   stops.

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

1. **The count (the operator),** for each root by itself. It is taken on a copy of the stopped root whose flush and
   whose read back came to their good ends, with the unit and its starters off since. Where no such copy stands, as at a
   stop ahead of act 6 or inside its head, or behind a start since, take the head of act 6 now with a new `at`, the
   front and the starter first. A discarded copy is none to count on, whatever its files read. Then take reads 1 to 3 of
   act 6 to status 0. Where act 5 laid no event file on this host, set `id_hex=00` in the place of its command: each row
   is then another caller's. In the same shell, check the second count of read 2 before considering either end or any
   exception below:

       test "$(printf '%s\n' "${counts:?}" | tail -n 1)" = 0

   Continue only at status 0. If the task count is not zero, keep the root and every copy, leave the unit stopped and hand over the count.
   Evidence that accounts for the post does not release a root that holds a task.

   Go on at one of two ends:
   - *Each post is accounted for.* Each word of acts 5 and 8 on this host ended at status 0 with its `carry` line. Read
     1 prints one row, under `triage`, with `1` for the `id`, `1` for the subject and act 4's digest, and the first
     count of read 2 is `1`. Read 3 prints one `source` line, of `triage`, and no `waits` line, and its last figure is
     the sum of `accepted` in those `carry` lines, which is 1 at the good ends of the acts.
   - *Nothing was posted.* No word of act 5 made a call on this host, no record holds a `202` line, read 1 and read 3
     print no line, and read 2 prints `0` twice.

   The first end rests on condition 4 too. Equal counts and an equal `id` name no caller: that this post is the play's
   rests on the reads of the front that act 5 takes ahead of the word, and on a front that nobody else posts through.
   Where the deployment's record shows another post through that front since point 4, this is not that end.

   At any other end, or where a read fails, remove nothing. Keep the root, its copy and `stage` with its record, take no
   further point for this root, and hand them over to whoever owns the deployment:
   - *A row of another source, `id`, subject or digest, or a `waits` line:* an event of another caller, this play's
     event in another form, or a post that no pass took in.
   - *A post where the play made no call on this host, or more posts than its `accepted`:* another caller's, or one that
     the next item names.
   - *A call of the play with no `202` on record,* such as one with no answer read, a line that the record did not take
     or a word that was killed: no read of the root tells the play's post from another carrier's, and none says that no
     other root took it. That takes evidence from outside the root: the front's targets and its log for the whole time
     from point 4 until its paths were taken off, with this host's call among the posts that it handed to this unit.
     That no other record holds a `202` line is no such evidence, and neither are equal bytes. Where that evidence
     accounts for each post on the root and whoever owns the deployment says so on record, points 2 and 3 are open for
     this root. `stage` with its record and the evidence are kept.
   - *A `202` line of this host and no post on its root:* this root did not take the event, and the line does not say
     which one did. The front's three targets have to be read. Keep the line until the event is found, and post nothing
     for it.

   No health figure stands in the place of this count, and no word on record does alone. The word that a stop asks for
   says that the root may go, and not whose post it holds.
2. **The copies (the operator):** each one, a discarded one too, by its own recorded path and by the command of "Cleanup
   after recovery" of the first procedure, which the page of a copy names, on the recorded word of whoever owns the
   deployment. Its condition of a healthy start does not apply, since this root is not started again.
3. **The made roots (the operator):** with the unit still stopped and its starters off, behind the count of point 1.
   Read `MainPID=0` by the last command of step 1, and read in the deployment's record once more that the path is the
   made root and serves nobody:

       made="<recorded absolute path of the made root>" && case "$made" in *[!A-Za-z0-9/._+@-]*) false ;; esac && test "$made/var/tod/data" = "${data:?}" && test -d "$data" &&
         beside=$(find "$made/var" -mindepth 1 -maxdepth 2 ! \( -path "$made/var/tod" -o -path "$made/var/tod/data" -o -path "$made/var/tod/health.json" -o -path "$made/var/tod/health.json.new" -o -path "$made/var/tod/health.json.next" -o -path "$made/var/tod/client" -o -path "$made/var/tod/agent" \)) && test -z "$beside" &&
         mounts=$(awk -v at="$made/var" '$5 == at || index($5, at "/") == 1' /proc/self/mountinfo) && test -z "$mounts" &&
         flock -n "$data" rm -r --one-file-system -- "$made/var"

   Good end: status 0. The command goes on only where nothing stands beside `<data>` but the names that a start leaves
   there (`crates/tod/src/serve/layout.rs`), and where no mount stands at `var` or below it. Status 1 with no line: the
   path is another one, a process holds the root, or `ls -A "$made/var/tod"` shows a further name. Remove nothing then.
   A copy goes by point 2. A `data-moved-<time>`, a `data-answered-<time>` or the mark `restoring` is of a recovery,
   whose posts the count of point 1 did not read: keep it, and hand the root over. At a line of `rm` a part of the root
   can be gone: keep the unit off, run the command no second time, and hand the path and the lines to whoever owns the
   deployment.
4. **The directory of act 5 (the operator),** `stage`, with the event file, the record and what read 4 of act 6 wrote:

       gone="<recorded absolute path>" && case "$gone" in /*/play-??????) ;; *) false ;; esac && (cd -- "$gone" && find . -type f \( -path './events/*.json' -o -path './events.carried' -o -path './stored-??????/payload' \) -delete) && find "$gone" -type d -empty -delete && test ! -e "$gone"

   What a killed pass left under `/var/tmp` goes by "Cleanup" of `the-carry-word.md`.
5. **The scratch copy (the lane),** in the clone:

       gone="<recorded absolute path>" && case "$gone" in /*/failure-??????) ;; *) false ;; esac && { test ! -e "$gone/copy" || git worktree remove --force "$gone/copy"; } && { test ! -e "$gone/planted" || git worktree remove --force "$gone/planted"; } && find "$gone" -maxdepth 2 -type f -path '*/bundles/*.json*' -delete && find "$gone" -type d -empty -delete && test ! -e "$gone"

   At a status of `git` a tree can be gone in part or whole, and the bundle stays. Read git's line and
   `git worktree list` ahead of any second run, which passes over a tree that is gone.

Good end of points 4 and 5: status 0. Each takes away the files that this play made, by their names, and then the empty
directories. At any other end the path is another one, or something else stands there: keep what is left, and hand its
path over as at a stop.

Last read: `LC_ALL=C ls -d` on each recorded path but `<made root>`, one path a call, copied from the record and by the
user that owned it, ends at status 2 with `No such file or directory`. `Permission denied` is status 2 as well and shows
no removal. `git worktree list` names no copy. `<made root>` stands with no `var`. The bundle file in the directory that
the sender reads, the sender's event file and its record are the deployment's. So is what the runs of condition 2 left,
and the deployment removes it, since its event file names a failure that no run gave. The deployment notes in its record
that the roots which took this event are removed.

## What was measured

Nothing of the play. *Run ahead of it,* on 29 December 2026 on one host (aarch64, `sqlite3` 3.40.0, `b3sum` 1.8.9), one
run a row. A later change of a command here, of the producer's lines or of a store's layout asks for a new run:

- **The change of act 1:** the lines of the producer's open draft at `94f7e9c0206f` went by `git apply` over the tree of
  the commit that `commit` names, at status 0. The row is of that draft and of no landed change. With `echo` in the
  place of `cargo`, the last command ended at status 0 with both changes. It ended at status 1, with no line, with
  neither, with the port's file alone, with the producer's change alone and with an empty port's file. The third
  command, run again behind the empty file, brought it to status 0. Nothing of the simulation was built. A made package
  that does not compile gave status 101 under `cargo run`, and a `cd` to no directory gave status 1.
- **The digest of act 2:** the same bytes for three other triples gave the ids that the entry on the finding pins,
  `00000000000054f99d4d7da291ef1360`, `000000000000be7d2180a04044e4c087` and `00000000000075f6373749e7fc345f0f`.
- **The `cmp` of act 2,** on a file made by hand: status 0, and status 1 with one line end more. No producer wrote it.
- **The first half of the command of point 4:** with both names exported it printed two lines, and with one of them
  unset it ended at status 1 ahead of `tod`. No status word ran there.
- **The SQL reads of act 6,** on copies of 16 roots that the service's own code wrote. Scratch cases
  over the test harness of `crates/tod/tests/start/configured.rs` at `0b3753719519` started a configured service, paused
  it, posted to its door and let the loop take the posts in. They are no act of the play: no front, no sender, no word
  and no unit was there. The event file and `events.carried` were made by hand, the record with the digest that `b3sum`
  gave for that file, and `cmp` compared the stored payload with it.
  - The event alone, one with an `id` of 200 bytes, and one whose `id` holds a quote, a `|` and escapes: each of the
    four reads came to its good end.
  - No post: read 1 and read 3 printed no line, and read 2 gave `0` twice, each at status 0.
  - Another caller's `id` that is act 4's with a NUL and a letter more, and one with a line feed and more: one row each,
    with `0` in its second column and the `id` in hexadecimal digits.
  - The same JSON value in other bytes: `1` for the `id` and the subject, and another digest than act 4's. Read 4 gave
    no row. With act 4's payload taken out of a copy by hand, read 1 kept act 4's digest, and read 4 gave no row.
  - A bundle of another build under the same `id`, and a mistyped `finding`: `0` in the fourth column, and `-` behind
    it.
  - The event posted twice: `accepted` read 2, read 2 gave `1`, and the line of read 3 ended with `2`.
  - The seed as `59079.0`: read 1 gave one row under `intake`, whose `accepted` read 1.
  - A second event of another feed: two rows in read 1, `2` in read 2, and two `source` lines in read 3.
  - A post that no pass took in, appended behind the service's end: a `waits` line, with `1` for act 4's `id` and `0`
    for the `id` `1`, for another one, and for act 4's with a line feed and more. Under a third source its line named
    it.
  - The main files, and the logs that stood, kept their bytes. Each store that had none got a `-shm` and an empty
    `-wal`.
- **The command of `id_hex`:** an `id` `a\u0000b` gave `61`, the letter ahead of the NUL alone. An empty `id`, a file
  with none and one that is no JSON ended at status 1.
- **Read 3 on a spool whose second source stands in the log alone,** made with `sqlite3`: it gave two `source` lines and
  one `waits` line, and the main file and the log kept their bytes. At a path of no file `sqlite3` ended at an error and
  made none.
- **The cleanup's points 3 to 5,** on made directories:
  - Point 3 with `echo` in the place of `rm` came to it beside the names that a start leaves. It ended at status 1 ahead
    of it beside a `data-aside-1`, a `data-moved-1`, a `data-answered-1`, a `restoring`, a `setup-1`, a further name and
    a name beside `tod`; at another path, an empty one and one with a space; at a held root; and at a listing that
    failed. A made table in the place of `/proc/self/mountinfo` stopped it for a mount at `var` and for one below it.
    With `rm` it removed one made `var` and nothing beside it. No root of a service was removed.
  - The earlier point 4 ended at status 0 with a flat event directory gone, and at status 1 with a file of another
    name left. The command above also removed a scratch stage whose sole JSON file stood below `events/dst/`.
  - Point 5 ended at status 0 with the directory gone and no copy listed: with a bundle, with no `bundles`, with both
    trees and with neither. Where `git` failed, with the tree left standing and with the tree gone, it ended at status
    128 and the bundle stayed. The name `tree` kept its value. At a parent's path, a path cut short and an empty value
    it ended at status 1 and removed nothing.
