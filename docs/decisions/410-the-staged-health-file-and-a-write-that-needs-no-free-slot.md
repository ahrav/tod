# The staged health file and a write that needs no free slot
Area: Service

A write of the health file that holds a staged file needs no free slot of the descriptor table and gives none
back from its first act to its rename, and no file that stood under the name `health.json` is written again:
each write fills a new file. A staged write's first act is its link behind the clear; the head that every write
shares takes the kept descriptor of `var/tod` where none is held, which happens at a write behind a take that
failed, as decision 368 states. The entry stages the first file directly behind the wiring's return, and each
staged write stages the next one behind its rename, so the writes behind the wiring are staged writes but for the
writes that the limits name: each write behind a staging that failed, a write whose staged name is gone or
replaced with each write behind it, and each write behind a staged write that failed. This entry amends
`368-the-host-s-clock-the-service-line-and-the-count-of-passes.md` and
`216-the-layout-under-var-tod-and-a-set-up-that-one-rename-comple.md` at the places that its last section lists.

## The seed

On 19 December 2026 a run of the workspace's cases over the default branch read one case red:
`sv_27_a_start_settles_in_one_of_these_states::a_start_whose_descriptor_table_fills_behind_the_bind_settles_healthy`
of `crates/tod/tests/serve.rs`. Its child printed the mark `@cleared full=true`, then the line
`tod serve: root: <root>/var/tod/health.json: Too many open files (os error 24)`, and ended at status 1 where the
case expects 0. A second run over the same tree passed whole, and the case passed in about 30 other runs of that
day; an outside seat met the same fault in 1 of 16 runs of the workspace's check.

The write of decision 368 drops its kept descriptor of `var/tod` directly ahead of the create of
`health.json.new`, and between the drop and the create the freed slot belongs to no one. The code shows the
taker: the entry starts the listener's eight workers directly ahead of the settled write, and each loops on
`accept`. On Linux `accept` takes its slot ahead of its wait, so each worker asks for a slot at its first
`accept` and again every 100 ms while the table is full. An outside seat traced two failed runs: in each, a
worker's first `accept` stood between the drop of the kept descriptor and the create, and the drop and the create
stood 75 microseconds apart in one run and 212 in the other.

The case `a_settled_write_under_a_limit_of_no_descriptors_settles_healthy` of the same module makes the race
certain. Its child's role sets the soft limit of open descriptors to 0 at the settled write's `Stop::Cleared` and
sets it back at that write's `Stop::Written`; with the soft limit at 0 the system refuses every new descriptor of
the process, whatever slot is free. In a scratch copy of `edf708c7`, each run a process of its own, this role read
red in 120 of 120 runs, each at status 1 with the line of the failed run; a role that filled the table behind the
bind and had four threads take every free slot read red in 216 of 220. At this entry's commit the case passes in
200 of 200 runs on an aarch64 host, each a process of its own, and with the test file of the same commit laid over
its base `96019fd0` it ends the child at status 1 with that line in 20 of 20.

## The added name and `stage`

`Layout` gains `HEALTH_NEXT`, the name `health.json.next`, and its path `Layout::health_next` beside the path of
the temporary name. `Layout::leftovers` keeps the name beside `data`, `health.json`, `health.json.new` and
`client`, so the count of leftovers, its bound of 8 and the texts of `Layout::crowded` and `Layout::beside` stay
as they are over a root that holds it. The staged name is an entry that a start makes: it stands in `KEPT`, the
list that `Layout::leftovers` and `Layout::foreign` read, so the rule of decision 392 on a root with no `data`
passes it and the count of leftovers leaves it out.

`HealthFile::stage` first closes a staged file that the value holds, then removes an entry at `health.json.next`
where one stands, creates the file by a create that fails where the name exists, at mode 0600, sets mode 0600
through the new file's handle as a write does for its file, and keeps the handle: the staged file. The close comes
first so that the create can take the slot that the close gave back; that slot is free to every thread of the
process, so the create passes only where no other open takes the slot first and the limit of open descriptors
admits it. It is best effort and answers nothing: where the removal fails for another cause than a name not found,
or the create or the change of mode fails, the health file keeps that error in the place of a file, and a new
staging's result replaces a held file and a held error alike. It opens one descriptor and closes at most one,
makes no directory and writes nothing into the file. One value
stages for a root, since a second value's `stage` replaces the first value's staged name, and the first value's
next staged write then fails; and the caller stages behind the first write, since a staged write calls no
`Stop::Starting`.

## A staged write

The head of a write stands as decision 368 has it: a status equal to the last answers `Ok` with no act, a status
out of order answers `InvalidInput`, `Layout::make` runs, the kept descriptor of `var/tod` is taken where none is
held, an entry at `health.json.new` is removed, and `Stop::Cleared` follows. A write that holds a staged file then
acts in this order:

1. `std::fs::hard_link` gives the staged file the temporary name. The link fails where an entry stands at that
   name, with the system's own error, as the create of a write with nothing staged does.
2. The name `health.json.next` is removed, whatever the link answered, and an error of that removal is dropped.
3. Where the link answered `NotFound`, the staged name was removed from outside: the handle is closed, the health
   file holds neither a staged file nor an error, and the write goes on as a write with nothing staged, with no
   clause. It stages nothing behind its rename. Where the link failed for another cause, the write returns that
   error with the handle closed and nothing staged.
4. Where the link passed, the device and the inode of the held handle are compared with those of the entry at
   `health.json.new`, read with no link followed. Where either cannot be read, the write removes `health.json.new`
   and returns the read's own error; where both are read and differ, it removes `health.json.new` and returns an
   error of kind `Other` with the text `the staged name names another file`. Either way the handle is closed,
   nothing is staged, and `health.json` and the last status stand as they stood, so the same status written again
   is no repeat. A removed staged name sends the write by the road with nothing staged, since the file that write
   publishes is one it makes itself; a replaced or unreadable name fails the write, since the entry at the
   temporary name is then a file the write cannot tell for its own, and its rename could put under `health.json`
   bytes that no write made. In the service such an error leaves the last published status in place: the settled
   write's error ends the start at its refusal line, and the `unhealthy` of a loop that ends on a fault answers 1
   whatever its write answers. A caller that writes the same status again goes by the road with nothing staged,
   whose create can itself fail.
5. The staged file is cut to length 0 and set to mode 0600 through the held handle, so bytes and a mode that
   another process gave the staged file through its name ahead of the write stay out of the published file, and
   the line is written through the held handle.
6. Where the cut, the change of mode, the write or the rename behind it fails, the write returns that error with
   the handle closed and nothing staged.
7. `Stop::Written(status)`, the rename of `health.json.new` onto `health.json`, and the last status is set.
8. The handle is closed, and then `stage` runs, so the next staged file takes the slot that the close gave back.

From the link to the rename a staged write opens no descriptor, closes none and keeps the kept descriptor; the
comparison reads both identities, and the cut and the change of mode act, through the held handle and the name
with no new descriptor. Each
staged file is a new file, so a reader that holds an earlier file keeps reading that file's one whole line.

The order of the close and the next staging is close, then stage. A write that staged ahead of its close would,
under a table that a run fills, fail its staging and then give the slot back. The landed case
`a_stores_fault_behind_a_settle_under_a_full_descriptor_table_ends_unhealthy_with_stores` reads
`cleared full=true` and `written free=0` at each of the settled write and the `unhealthy` behind it, and
`a_stores_fault_under_a_full_descriptor_table_ends_unhealthy_with_stores` reads `cleared full=true`; both keep
their marks under the order taken, as do the new case of the race and the moved row of the case
`at_starting_the_random_device_is_closed_and_var_tod_holds_the_file_alone`.

## A write with nothing staged

A write with nothing staged goes by decision 368's road with its bytes unchanged: the kept descriptor dropped,
the create, the mode, the line, the kept descriptor taken again, `Stop::Written`, the rename. These are the writes
ahead of the entry's call, a write of a health file whose owner never staged, a write behind a staging that
failed, a write whose staged name is gone, and each write behind a staged write that failed at its link, its
comparison, its cut, its change of mode, its write of the line or its rename. One thing is added around it: where
the health file holds the error of a failed staging in the place of a file, an error of this road's create, change
of mode or write is returned with its kind and with the text
`<that error>: no file was staged ahead of this write: <the staging's error>`. Such a write stages nothing, and
the error stays held for the writes behind it.

## The service's one call and the clean end

`tod::serve::entry` calls `stage` once, directly behind the wiring's return and ahead of the making of the worker
and of the board. The writes ahead of the call go by the road with nothing staged: `starting` and the `unhealthy`
of a refusal inside the wiring. The call stands in the entry because a landed case of `crates/tod/tests/shadow.rs`
holds a wired value's health file alive and expects `var/tod` to hold `client`, `data` and `health.json` alone;
and it stands ahead of the board because the board's first read of the store's clock is where the failed run's
role fills the table. The drop of a `HealthFile` that holds a staged file checks the device and inode at
`health.json.next`. If they match the held file, it unlinks the name. With no concurrent replacement,
a service that ends on its own leaves `var/tod` as decision 368 leaves it. A reader of `var/tod` beside a running
service sees one name more than before where the last staging passed and the staged name still stands:
`health.json.next`, an empty file of mode 0600. Between `starting` and the wiring's return, and in the states that
the limits name, the name stands as decision 368 leaves it.

## What a start finds behind a kill

The names under `var/tod` beside `data` and `client`:

| The kill lands | Names |
|---|---|
| behind a `stage`, ahead of the next write's link | `health.json` with the last state; `health.json.next`, empty |
| between the link and the removal of the staged name | `health.json`; `health.json.new` and `health.json.next`, two names of one empty file |
| behind that removal, ahead of the rename | `health.json`; `health.json.new`, empty or with a part of the line or the whole line, as before |
| behind the rename, ahead of the `stage` | `health.json` with the new state |

A start removes an entry at `health.json.new` at its first write, as before, and one at `health.json.next` at its
`stage`; it reads neither, and neither is a leftover. A kill ahead of the entry's call leaves what decision 368
leaves. The table holds where `health.json.next` names the file that the value staged. Where another process put a
file at that name, a kill between the link and the removal of the staged name leaves that file under both names,
and a kill behind that removal and ahead of the removal of `health.json.new` on a failed comparison leaves it at
`health.json.new`; no case observes either, and a start removes both names without reading them.

## The limits

- Between the close of a staged write's handle and the next staging the freed slot belongs to no one, and where
  another thread takes it the staging fails. The write behind it then goes by the road with nothing staged and
  opens a descriptor as decision 368's write does. In a service that write is the `unhealthy` of a loop that ends
  on a fault, whose staged file stands from the settled write on.
- A write whose staged name is gone stages nothing behind its rename, so that write and each write behind it go
  by the road with nothing staged and open a descriptor as decision 368's write does.
- A write with nothing staged keeps the limit of decision 368: between the drop and the create another thread can
  take the slot.
- A `stage` whose create passes and whose change of mode fails keeps that error and leaves the empty file at
  `health.json.next` with no handle held, so a service that then ends on its own leaves that name, as a write
  whose change of mode fails leaves `health.json.new`; the next start's `stage` removes it.
- A staged write and the drop tell a replaced staged name by its device and inode: behind a link that passes, a
  write whose temporary name names another file than its staged file fails and stages nothing, so each write
  behind it goes by the road with nothing staged. The drop leaves a replacement it sees at the comparison.
  While the service holds the lock on `var/tod`, it is the sole writer of the health file and its staged and
  temporary names. The comparison checks identity; it does not protect a file another process puts at either name.
  The comparison and unlink are separate: a replacement at `health.json.next` between them is unlinked.
  Another process can also replace `health.json.new` between the write's comparison and rename.
  A write whose temporary name names another file removes both
  of that file's names, `health.json.next` at step 2 and `health.json.new` at step 4, since step 2 removes the
  staged name whatever the link answered. One value stages for a root. A health file written through a kept
  descriptor of the directory with `openat`, and a start that reserves descriptors for its stores, are rows of
  the service's list.
- The cut and the change of mode of step 5 clear what another process wrote into the staged file through its name
  ahead of the write. A process that holds a descriptor of the staged file can still write into it behind the cut
  or behind the rename, and the write tells no such write.
- No case observes a kill between the link and the removal of the staged name, or behind a staging in the loop,
  with a listing behind it; a staging that fails because another thread took the slot that the close gave back;
  an identity that cannot be read behind a link that passed; or the `accept` of a listener's worker as the taker.

## Sentences of earlier entries that this entry narrows or names

Every landed entry keeps its bytes.

- `368-the-host-s-clock-the-service-line-and-the-count-of-passes.md`, lines 132 to 133: "A write then gives one
  slot back and takes it, and needs no free slot of the descriptor table" holds for a write with nothing staged in
  a process with one thread that opens. It reads now: "A write with nothing staged gives one slot back and takes
  it, and needs no free slot of the descriptor table in a process with one thread that opens; a staged write gives
  no slot back from its first act to its rename. Behind the listener's start the process has more threads that
  open: `accept` takes its slot ahead of its wait, so each of the listener's eight workers asks for a slot at its
  first `accept` and again every 100 ms while the table is full. An outside seat traced two failed runs: in each,
  a worker's first `accept` stood between the drop of the kept descriptor and the create, and the drop and the
  create stood 75 microseconds apart in one run and 212 in the other."
- The same entry, the paragraph of lines 138 to 147: "The limit: between the drop and the create another thread
  can take the slot" reads now: "The limit of a write with nothing staged: between the drop and the create another
  thread can take the slot", and the limits of a staged write above stand beside it.
- The same entry, lines 134 to 136: behind the wiring's return, where the last staging passed and the staged name
  still stands, a file stands at `health.json.next` between writes beside a running service, and no file at the
  temporary name; the listings of `var/tod` beside such a service hold that name, and the process holds the staged
  file's descriptor beside its two descriptors of `var/tod`. In the states that the limits name, the names and the
  descriptors stand as that entry states.
- `216-the-layout-under-var-tod-and-a-set-up-that-one-rename-comple.md`, lines 4 to 6: the paths the service
  writes under `var/tod` gain `var/tod/health.json.next`, an empty file of mode 0600 that the health file stages.
- The same entry, lines 19 to 21: a staged write makes the temporary name by a link that fails where the name
  exists, in the place of the create, cuts the staged file to length 0 and sets its mode to 0600 through its
  handle, and writes the line through that handle; a write with nothing staged makes the name as that entry
  states.
- The same entry, line 62: a leftover is an entry of `var/tod` other than the names that `Layout::leftovers`
  keeps, which gain `health.json.next`.
