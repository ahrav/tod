# The spool's open admits a standing file by its type, its owner, its one name and its schema
Area: Intake spool

This entry adds four refusals, one reason and one repair to the spool's `open`, and narrows sentences of nine
landed entries, which the table below quotes. The entries' read is the private function `sound`, which reads the
spool's entries by name: it runs first in `open`, ahead of every connection; again before the connection that
checks the file under the directory's lock opens; and again once the connection that the handle keeps has opened,
before that connection's first read. The check is the private function `check`, which reads the application id,
the layout number and the base in one read transaction: on the connection that checks the file under the lock, on
the kept connection, and once at the end of `create`.

**A second name of `spool.db`.** Where the metadata of `spool.db` counts more than one hard link, the entries'
read answers `Failed` at "find the spool file under one name" with code 0. A spool's directory that was copied by
hard links shares `spool.db` with the spool, and the engine ties a log to its main file by name alone, so an open
of the copy can pair the copy's older log with the spool's newer main file and checkpoint older pages into it.
Entry 183 gave that to the operator as a duty; the count now keeps it at each open. A count of 0, which a read
can report beside an unlink, is admitted, as entry 183 admits it for the log.

**A file of another owner.** `open` reads this process's user once, behind the directory's answers and ahead of
its read of the metadata of `spool.db`, as the owner of the read end of a pipe that it makes and closes. Where the
owner of `spool.db` is another user, `open` answers `Failed` at "find the spool's files under this process's user"
with code 0. It judges that owner on its own read of `spool.db` ahead of the group and other bits, so a file of
another owner is refused as that whatever its mode, and again in each run of the entries' read. A log of another
owner answers the same, whether it holds bytes or none: an empty log of another owner is refused and not
repaired. A pipe that cannot be made answers the same step with the system's code. The first deployment rests on
the condition that every process that opens a store runs as the owner of its main file; the check keeps that
condition. A file of another owner is refused and not handed over: the spool's own code changes no file's owner,
and the engine would open such a file with another user's mode bits deciding what this process may do with it.

**The log's owner bits.** A log that holds bytes and lacks its owner's read bit or its owner's write bit answers
`Failed` at "find the spool's log as a regular file" with code 0, the spool's answer for a log that is no regular
file or has a second hard link. For an opener that the mode bits bind, the engine cannot open a log without its
owner's read bit, so each open of such a spool failed with the engine's code. Without the write bit the engine
opens the log for reading alone: a first handle's open, and a joining open whose check passed, then failed at
"sync the spool's log" with the system's code, since the step that empties the log opens it for reading and
writing, and a joining open whose check met a live handle's lock returned a handle whose first append failed.
The refusal now comes ahead of every connection, for every opener, and the log keeps
every byte. An empty log
passes the entries' read whatever its owner's bits.

**The repair of an empty masked log.** A process that dies between the engine's create of the log under the
process's mask and the engine's own change of its mode leaves an empty log at another mode than 0600, and every
later open then met the engine's answer for that mode. In a first handle's open, behind a passed check and ahead
of the kept connection, `open` reads the log's metadata by name; where that read and a second read by name each
find a regular file of one name, 0 bytes and this process's user at a mode other than 0600, of one device and
inode, the private function `repair` sets 0600 by path. Any other state changes nothing and the open goes on: the
kept connection's own run of the entries' read judges what stands at the name. A failed change of mode answers
`Failed` at the log's step with the system's code, and a failed second read answers at "read the spool's
metadata". The repair opens no descriptor on the log, changes no length and removes no name. It runs while the
directory's lock is held exclusively, so no other handle of the spool lives, and the file held no byte at either
read, so it holds no frame; a log that holds bytes is never changed, whatever its mode. A change of mode by path
changes nothing for a descriptor that is open, and 0600 is the mode that `create` gives the spool's files; the
engine gives an empty log that it opens the low nine bits of the main file's mode where those bits are not 0 and
its change of mode succeeds, which are 0600 for a spool that
`create` made. A first handle's open that repairs a log so returns with the log at 0600 where `spool.db` stands
at 0600, and at the low nine bits of the mode of `spool.db` where it stands at another mode that the open admits,
such as 0700. An open under the shared lock runs no repair, since beside a live
handle the log is that handle's, and `create` runs none. The repair stands behind the passed check, so an open
that the check refuses leaves the log's mode as found. If `kept` fails, `open` restores the previous permissions
under the exclusive lock only if the same empty, single-link file of this user still has mode 0600. A failed
metadata read or mode change during restoration returns its own error. A refusal of `admit` behind a passed
`kept` gets the same undo, under the same conditions, while the open still holds the directory's lock
exclusively: a refusal at the hold on the close checkpoint, at the kept connection's check or its base, at the
size check's registration, at the synchronous setting, at the directory's sync or in the step that empties and
syncs the log; and, in a spool without a usable lock file, where the open never shares the lock, a refusal at
the automatic checkpoint's setting or at the release of the close checkpoint. The undo runs behind the kept
connection's close and ahead of the lock's release. In a spool with a usable lock file a first handle's open gives
no undo to its last three refusals, which stand at and behind its attempt to share the directory's lock: a failure
of that attempt, of the automatic checkpoint's setting or of the release of the close checkpoint. `admit` takes
the directory's descriptor from its caller at that attempt (`connection.live = held.take()`), whatever the attempt
answers, and `open` runs the undo only while it holds that descriptor (`live.is_some()`). The skip rests on the
descriptor's holder alone, whatever mode the lock then has, which the code leaves unread; behind that attempt a
refused open reads the log's entry no more and leaves the log's mode as it stands. The mode of `spool.db` is
none of the undo's conditions: where the engine has opened the empty log and given it a mode other than 0600,
the undo sets nothing, and where the same log still stands at 0600 beside a `spool.db` at another admitted mode,
the undo sets the log's earlier mode. Behind a failed sync of the directory, `admit` tries to release the hold on
the close checkpoint where the log's entry reads as 0 bytes, and the engine attempts to remove the empty log when
the last connection closes, as `open`'s doc states. The undo has nothing to set where the engine removed the log
or gave it a mode other than 0600; where the same eligible log still stands at 0600, the undo sets its earlier
mode. The
condition on the owner keeps the repair off a file of
another owner, which the kept connection's entries' read then refuses.

**The schema.** Between the layout number and the base, inside the check's read transaction, `check` reads the
rows of `main.sqlite_schema` as their type, name, table name and text, ordered by type and name, with a limit of
the layout's row count and one more, so that an extra object is seen and a file with thousands of objects is not
returned whole. It compares them with the rows that the layout's one step makes in an in-memory database, the form
of the blob store's check of a compartment's file. A cell longer than 1,024 bytes reads as a mismatch and is not
copied; a check at compile time keeps the text of `layout::STEP_1` shorter than that bound, and a later layout
step takes a check of its own, since a statement such as `ALTER TABLE` can leave a stored text longer than the
statement. A missing, a changed or an extra table, index, trigger or view
answers `OpenError::Schema`. The first check of a process builds the expected rows and keeps them, and later
checks reuse them: a build at each check, the blob store's form, cost about a quarter of an open's time on the
ticket's build. Checks that find no rows kept take a mutex and check again before building. Once a build succeeds,
later checks read the rows without taking the mutex. A failed build answers `Failed` at "build the scratch layout"
and leaves the next check free to retry. The comparison reads no row of `base`, `source` or `delivery`. It
runs wherever the check runs, ahead of the step that empties a log, so no checkpoint of an open copies a frame into
a file whose schema the open refuses; inside the check's transaction it judges the schema of the same snapshot
whose tags and base the check reads. A read of the schema that the engine fails answers `Failed` at the check's
step with the engine's code, as the check's other reads do.

**The answers and what each was weighed against.**

- `Failed` at "find the spool file under one name", against `NoSpoolFile`, which says that the path holds no
  spool file, and against the log's step string, which names another file: the step string tells a case and an
  operator which check refused, in the form of the spool's answer for a linked log.
- `Failed` at "find the spool's files under this process's user", against `ModeBits`, which names a group or
  other bit that the file's owner clears; a file of another owner is no such bit, and the owner's step names it.
- `OpenError::Schema`, against `Failed` at the check's step with code 0. That answer, for a base out of form, is
  one that an open under the shared lock repeats until the busy timeout has passed where the check of the file
  under the directory's lock gives it, since beside live handles a
  failed check can be a moment of another handle's write. A file whose schema differs is no such moment, so
  `Schema` returns at once on every route, as `ApplicationId` and `Layout` do; the record store's and the blob
  store's open errors each hold a reason of that name.
- `Failed` at "build the scratch layout", the blob store's string for the same failure, against the check's step,
  which an open under the shared lock repeats where the check of the file under the directory's lock gives it.
  A built row that the cell's bound cuts answers the same step with code 0 and is not kept. No case reaches it.

**How this process's user is read.** The owner of a new pipe is the user under which the process creates files,
and the binary's own set-up reads it that way (`run_user` of `crates/tod/src/stores.rs`); the layers keep an
adapter from calling into the binary's crate, so the spool holds those few lines of its own. Weighed against it:
the owner of `/proc/self`, which reads another user for a process that the kernel marks as not dumpable, and a
binding of the system call, which needs `unsafe` code or a dependency, where the crate keeps
`#![forbid(unsafe_code)]` and its dependencies.

**The sentences of landed entries that this entry narrows.**

| Sentence | How this entry reads it |
|---|---|
| `67-the-spool-takes-six-file-rules.md`: "the record store's further rules (the journal-mode, schema, engine-file and file-length checks, the adoption of a caller's connection) wait for their evidence" | The schema check no longer waits: the check compares the stored schema with the fixed layout and refuses a difference as `OpenError::Schema`. The journal-mode check and the adoption of a caller's connection still wait. |
| `162-replace-a-spool-through-one-checked-call-on-its-handle.md`: "`OpenError` has eight reasons; `NowNotLater` is the eighth, and only `replacement` answers it, while `create` and `open` answer the seven earlier ones." | It has nine, with `Schema`, which `create` and `open` answer; `NowNotLater` stays `replacement`'s alone. |
| `67-what-the-spool-defends.md`: a writer that is no spool handle "changes no counter, delivery, id, layout number, base or schema object, triggers and foreign keys included" | That duty stands; a changed, missing or extra schema object is now also refused at the next open. A foreign-key setting is no row of the schema and stays the writer's duty. |
| `183-the-spool-s-open-refuses-a-log-or-an-index-with-a-second-har.md`: "A copy of the directory by hard links also shares `spool.db` with the spool, and no way out above makes it a second spool" and "The copy is not opened, and every name of it is removed, `spool.db`'s included." | `open` now refuses a spool whose `spool.db` has a second name, so an open of such a copy, and of the spool beside it, answers `Failed` at "find the spool file under one name" while `spool.db` has a second name. Removing every name of the copy, the way out that entry gives, ends it. |
| `183-the-spool-s-open-refuses-a-log-or-an-index-with-a-second-har.md`: "`open` refuses the spool while the name of its log or index has a second link, and the refusal ends once each such name is gone or has one link, which the next `open` reads." | Where the copy also shares `spool.db`, the refusal ends once `spool.db` has one name as well; a log or an index with a second link keeps its own answer at the log's step. |
| `245-without-its-store-watch-the-burst-fails-unless-tod-p2-waived.md`: "The variable has one key, `store-watch`.", "The package 2 acceptance tests alone read the variable. Its one reader is `unwatched` of `shared.rs`" and "no case outside package 2 reads this one" | The variable has a second key, `other-owner`, for the arm of the spool's case of a file of another owner: the host gives the process no user namespace with a mount over a file of another owner. A unit case of the spool's crate reads the variable inline, in the case's own body. The key `store-watch`, the variable's form and the failure's message stand as written. |
| `161-an-opener-holds-spool-lock-for-the-length-of-open.md`, of the case of a lock file with a second hard link: it "puts a second name of `spool.db` at the lock file's name while no handle is open" and "The handle that `open` returns holds the lock that a handle under a lock file of one link holds" | That fixture is now refused at the one-name step; the case holds its assertions on an admitted handle over a lock file of its own inode with a second name. |
| `161-an-opener-holds-spool-lock-for-the-length-of-open.md`: "A copy of a spool directory made of hard links leaves `spool.lock` with two links, and each of the two directories then admits one handle at a time until a new empty file replaces its `spool.lock`." | Such a copy also shares `spool.db`, so both directories now answer `Failed` at "find the spool file under one name" while `spool.db` has a second name, whether or not `spool.lock` is replaced; removing every name of the copy, as entry 183 gives it, is the way out. A `spool.lock` with a spare name beside a `spool.db` of one name still admits one handle at a time. |
| `161-an-opener-holds-spool-lock-for-the-length-of-open.md`: "is a regular file with more than one hard link, or cannot be opened, for any error of the kind's read or of the open, `open` works under the directory's exclusive lock alone, one handle at a time." | A `spool.lock` that is a second name of `spool.db` is refused at the one-name step ahead of that course; a lock file of its own inode with a spare name still takes it. |
| `216-the-layout-under-var-tod-and-a-set-up-that-one-rename-comple.md`: "a log or index that a kill left in the masked moment is refused at the next open until its mode is repaired." | For the spool's log, a first handle's open now sets an empty log at a masked mode, of this process's user and of one name, to 0600 behind a passed check and goes on. An open under the shared lock runs no repair and keeps the engine's answer that limit 3 gives. The limit stands for the spool's index, for a log that holds bytes and for the record store. |
| `163-a-spool-at-its-size-budget-refuses-an-append-and-every-store.md`: "with a repeated delivery row and no unique index", and `67-the-spool-s-tests.md`: "replace the two tables with ones that carry no CHECK constraint" | Those cases keep their rows and their assertions under the layout's own schema text, since an open now refuses the changed schema: a repeated row stands under an index whose text says `UNIQUE`, and a base or a source row that the layout's checks forbid is written with the engine's check constraints switched off for the writing connection. |
| `67-what-the-spool-defends.md`, the list that opens "At admission `open` refuses a directory or `spool.db` that is missing, no directory or no regular file, or carries a group or other mode bit" | The list gains a `spool.db` with a second name or of another owner, a log of another owner, a log that holds bytes without an owner's bit, and a schema that differs from the layout's. |

**The way out of each refusal**, which runs while no handle is open:

- a second name of `spool.db`: the last paragraph of the spool's entry of ticket 183. The refusal ends once
  `spool.db` has one name, which the next `open` reads;
- a file of another owner: the spool stays unopened until a person who may change a file's owner has put the files
  under the user that the spool's processes run as;
- a log that holds bytes without an owner's bit: its owner sets the bit;
- a schema that differs: the spool stays unopened, its file and log are kept as found, apart from what limit 9
  gives for an opener at effective user 0, for a person to read with
  the engine's own tools, and the producers write to a replacement spool.

**The limits.**

1. An index, a lock file or a directory of another owner, and any hand-over of a file between users, keep the
   answer they have today, and the spool's own code changes no file's owner; limit 9 gives the engine's change of
   an owner for an opener at effective user 0. They come back when a deployment names a process
   that opens a store as another user than the main file's owner.
2. The checks read names. A name that changes between the kept connection's entries' read and its first read
   reaches the engine unchecked; the caller keeps the directory and its entries as they are for the span of the
   call, as `open`'s doc states.
3. An open under the shared lock repairs nothing: beside a live handle the log is that handle's. Such an open keeps
   the engine's answer, which for an opener that the mode bits bind is this: at a mode without the owner's read
   bit it fails at the check's step with the engine's code,
   and at 0400 it passes with a handle whose first append fails and closes that handle, while the first handle
   still appends. The engine itself gives an empty log that it can open the main file's mode, so such a log's mode
   stands behind a joining open only where the engine cannot open it.
4. The schema is compared as text. Two schemas that the engine reads alike and that differ in a space or in the
   case of a keyword differ for the comparison. Every spool that this crate created holds the layout's own text,
   so none is refused; a file on which another program ran `ANALYZE`, which adds tables of statistics, or renamed a
   table and renamed it back, is refused, and one that it only compacted is not.
5. The comparison reads the schema and no row. A file whose schema is the layout's and whose rows another program
   changed is judged by the landed checks of each call. Settings that are no row of the schema, a foreign-key
   setting or a journal mode other than the write-ahead log, are not judged. The limit bounds the rows the read
   returns; the engine still scans the schema table into its sort, so a file with many extra entries costs a scan
   of them, whatever the count of deliveries. A schema entry that the engine cannot load, such as a cell past the
   connection's row limit of 4,194,304 bytes or a text it cannot parse, answers `Failed` at the check's step with
   the engine's code and not `Schema`, and an open under the shared lock tries that answer again until the busy
   timeout has passed where the check of the file under the directory's lock gives it; the same answer from the
   kept connection returns at once.
6. A second name is counted, not found: the refusal names no path of the other name, and the operator finds it by
   the inode number.
7. A file's owner is read from its metadata by name. Where the spool's directory stands behind a mount that maps
   owners, the check judges the owner as that view shows it. In a user namespace that maps neither this process's
   user nor the file's owner, both read as the kernel's overflow user, and the check passes the file; the kernel
   then decides the engine's access by the process's own credentials and not by the numbers that the namespace
   shows. Where a namespace maps this process's user to the number of
   the overflow user and leaves the file's owner unmapped, the two read alike as well, and the check passes a file
   of another owner.
8. Each of the two changes of a log's mode, the repair's and the undo's, is a change by path behind a read by
   name: the repair's behind its second read, the undo's behind its one read. Between that read and the change
   the name can come to hold another file, and the change follows a symbolic link that stands there. The undo's
   conditions (the same empty file of one name and of this process's user, at 0600) are what its read observed
   and no guarantee at the instant of the change, as the repair's are. The caller keeps the directory and its
   entries as they are for the span of the call, as for limit 2, and keeps the directory closed to other
   writers: no other writer of the spool's directory stands beside an open.
9. An opener at effective user 0. The engine's open of a log by a process at effective user 0, where the low nine
   bits of the mode of `spool.db` are not 0, and its first attachment of an index in a process, try to set that
   file's owner and group to those of `spool.db`, also in an open that the check then refuses, and the engine
   ignores a failure of that change. For a log that holds bytes such a refusal can so change the log's group, its
   change time and a set-id bit, while its owner and its bytes stay, since the entries' read admits a log of this
   process's user alone; for an index it can change the owner too. An opener whose credentials override the mode
   bits, as effective user 0 usually does, is not bound by them, so the engine's answers for a log's mode that
   limit 3 and the paragraph on the log's owner bits give are those of an opener that the mode bits bind; the
   spool's refusal of a log that holds bytes without an owner's bit holds for every opener. For an opener at
   effective user 0 the entries' read is no bar to that attempt: it judges the owner's read bit and write bit of a
   log's mode alone and admits a log whose mode holds a set-id or sticky bit, and the engine's change of the owner
   and group, where it is made and succeeds, can clear a set-id bit of such a log.

**The cases.** Sixteen unit cases stand in `crates/tod-intake-spool/src/tests/admission.rs`. The case of another owner
starts its own test binary once as a driver, which runs that case alone and makes every further launch, so that
no other case of the test process meets a launch that copies its descriptors, and their locks, into a child for
the span of the child's start. The driver starts the test binary again through
`unshare --user --map-root-user --mount`: the command that `unshare`
starts in the new namespaces binds `/etc/passwd`
over `spool.db` and over a log that holds bytes, and `/proc/version`, whose metadata reports 0 bytes, over an
empty log. If `/sys/devices/system/cpu/online` also binds and has bytes by metadata but lacks its owner's write
bit, the command binds it over a third log to check that `open` judges the owner ahead of the log's mode.
The command then runs the test binary. The child takes its handoff only where its mount and user namespace
links differ from the values that the parent hands it and its user map is not the initial one. It checks the
bound files and compares all five spool directories immediately before and after each refusal by `open` or
`sound`, while the bindings are visible. It compares entry names, modes (including kinds), inode numbers,
link counts, lengths and every regular file's bytes. The parent separately compares the underlying entries
around the driver's run. The driver's probe binds each source over a file of the case and reads the bound file
there, as the user that the child runs as in those namespaces, so a source that binds and refuses that read
counts as one that does not bind. The child prints one line once it has judged the third log, and the driver
requires that line where its probe bound the third file and no such line where it did not.
The `/etc/passwd` and `/proc/version` fixtures are required for the arms inside those
namespaces; the arm of the owner judged ahead of the log's mode needs the third file to bind and to read there,
and where the host does not give that the case runs the other arms and fails unless `TOD_P2_WAIVED_ARMS` lists
`other-owner`.
If the host gives no such namespace, either required source cannot bind, refuses the probe's read or lacks the
required metadata,
or the case runs as the host's root, the case fails with `TOD_P2_WAIVED_ARMS does not list the key other-owner: <arm>` unless
`TOD_P2_WAIVED_ARMS` lists `other-owner`; with the key it writes `passed over: <arm>` to standard error and runs
its controls. The driver also starts the test binary through `unshare --user` for two rows of the repair: the
child reads the metadata of an empty file at 0400, the driver writes the child's user map, and the child reads
the metadata again, so the first read shows the kernel's overflow user and the second this process's user, for
one device and inode. `repair`, called with the first read's metadata, changes nothing where the first read
alone shows another owner and where the second read alone does, and a control with the second read's metadata
sets 0600. Where the host starts no such child or refuses the write of the map, the case fails unless
`TOD_P2_WAIVED_ARMS` lists `other-owner`.
Ten landed cases of `crates/tod-intake-spool/src/tests.rs` change: nine keep the forms that ticket 311
gives them, and `the_size_check_runs_in_no_view_of_the_spool_file` stores its view through a connection of its own
while the handle lives, since an open now refuses a file with an extra view, and keeps every assertion. An
eleventh, `an_owed_step_without_the_directory_handle_refuses_the_open`, passes `admit` its absent directory
handle by reference and keeps every assertion. The old fixture of the size check's case, that view stored in a
closed spool's file ahead of `open`, is the first change of the schema case, which
expects `OpenError::Schema` for it. The same case expects `OpenError::Schema` when `delivery.position` is nullable
at open. `a_delivery_without_a_position_is_damage_in_every_call` opens six handles before it makes `position`
nullable and inserts a delivery with a NULL position. Each call reports damage and closes its handle. The case
then restores the layout's schema text, leaving the NULL on disk. Fresh handles pass the schema check and give
the same answers. Neither set of calls changes the source counters or the delivery counts.
