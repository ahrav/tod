# Each run of a bench or an on-disk case makes a scratch directory that is new
Area: Workspace

Each run of the benches `bytes_per_event` and `hot_bytes`, and each on-disk case of the package `tod` that keeps
stores (those of `tests/mix.rs` and `tests/acceptance.rs`), makes its scratch directory with
`stores::Scratch::new(root, name)` under the build's scratch root, `CARGO_TARGET_TMPDIR`, as the unit cases of the
module `stores` make theirs under the test binary's directory; the cases of `crates/tod/tests/decisions.rs` and
`crates/tod/tests/publisher.rs`, which keep no store, follow the same rule by their own calls: where one of them
makes a directory, it makes it under `CARGO_TARGET_TMPDIR` with a new name that holds the process id and the time,
through `fs::create_dir`, which fails where the name exists, and removes what it made by name.
The directory's name is the given name, which holds the measure and the seed (`hot_bytes-0`, `bytes_per_event-0`)
or the case (`mix-<case>`, and `prompt-rebuilt-exactly-on-disk-<seed>` for the acceptance case), followed by the
process id, the time in nanoseconds since the epoch and a count that rises with each call in the process.
`DirBuilder::create` makes it with mode 0700 and fails where the name exists, so the making adopts no directory
that an earlier run, a person or another process left at the name; `new` then takes the step that `stores::create` takes for a
new root: it reads the name with no link followed and requires a directory that the run's user owns, keeps a
directory that this read shows at mode 0700 as it stands, and only for another mode (a umask that takes an owner
bit) sets mode 0700 by path, which follows a link at the name, and reads the name again for the same device and
inode. So the directory is owner-only whatever the process's umask. The run's user is the process's user, taken
from a source that no path can redirect: the owner that the metadata of the read end of `std::io::pipe()`
reports, which `stores::run_user` reads ahead of the directory's making. Where the directory at the new name has
another owner, the step returns `PermissionDenied` ahead of both branches, the one that keeps mode 0700 and the
one that corrects, and changes no mode. So a directory of another owner that stands at the name behind the making is
refused, and so is every new directory on a filesystem that gives a new directory another owner than the
process's user, as a FAT mount with a fixed `uid` does for a process of any other user, user 0 among them: there
`new`, and `create` and `footprint` for a root they make, return `PermissionDenied` and leave the new directory
empty, as they made it. `Scratch` keeps the run's user for its removals. For that one step, the change of mode by
path, the scratch root stays in place, owned by the run's user and writable by that user alone; the wiring's
decision states the duty without the owner for the parent of a root that `create` makes, and
`footprint::footprint` takes the same step for a `dir` it makes, under the same duty on the parent of `dir`. The
rustdoc of `Scratch::new` states the duty with the run's user as the root's owner and names the refusal by the
owner's id, and the rustdoc of `footprint::footprint` states the duty as the wiring's decision words it. Ahead of
the change of mode the step reads the chain: each directory from the filesystem root down to the new directory's
parent passes the rule the removal reads, stated below, with the parent in the scratch root's place, judged
against the run's user. Where one fails, the step returns `PermissionDenied`, changes no mode and leaves the new
directory at the mode the umask gave it. A directory that the first read shows at mode 0700 takes no read of the
chain, so a run beneath a scratch root of mode 0770 is made as before, and its removal refuses. The comparison
reads the permission bits, so on the path that keeps the directory as it stands, a set-group-id bit that the new
directory took from its parent stays; a correction sets mode 0700, which clears that bit. The unit case
`stores::tests::a_directory_made_at_0700_takes_no_change_of_mode` passes the step a
change of mode that moves the directory aside and plants a link to another directory at its name behind the read:
for a directory of mode 0700 it requires no call of that change and the other directory's mode 0750 unchanged, and
for a directory of mode 0600 one call that ends at mode 0700. The unit case
`stores::tests::a_correction_beneath_a_group_writable_parent_changes_no_mode` passes the step the same change of
mode for a directory of mode 0600 beneath a parent of mode 0770: it requires the other directory's mode 0750
unchanged, `PermissionDenied`, no call of the change and the directory still at mode 0600. Then, with the
parent at mode 0700, where the chain passes, it passes a change that moves the directory aside and plants a link at
its name and changes no mode, once with the link to the other directory and once to the directory moved aside: it
requires `NotADirectory`, the failed second read, one call, and both modes unchanged; and last one call of the
plain change that ends at mode 0700. That leg holds the second read alone: a change by path that ran behind the
planted link would follow it, the limit stated above. The unit case
`stores::tests::a_new_directory_of_another_user_than_the_runs_is_refused` passes the step another user's id as the
run's user, planted since the worker makes no directory that another user owns, with the same change that moves
the directory aside and plants a link: for a directory of mode 0700 and for one of mode 0600 it requires
`PermissionDenied`, no call of the change, the other directory's mode 0750 and the directory's own mode
unchanged. The case
`a_new_directory_is_owner_only_whatever_the_umask` runs the test binary as a child under the masks 0100 and 0400
and reads 700 on both directories. `new` refuses with `InvalidInput` a name that, with its
suffix, is more than one plain path component, so no name places the directory outside the scratch root.

Nothing is removed before use. `footprint::run` takes no lock, removes nothing before the take-in and holds no
measure allowlist: the removal before the run, the lock `stores::claim`, the removal's own type and mode checks in
`stores::remove` and the allowlist that guarded that removal have left the library, and so has the case
`the_bench_refuses_another_name_a_held_lock_and_an_unexpected_file`, which asserted that the removal before the
run deleted a marker the run had not written. A measure outside `MEASURED` now takes the mix in and fails at the
line step, since `measured_line` returns no line for it. A pair of stores, or any other entry, at a name an
earlier bench used (`<scratch>/hot_bytes`) stands unchanged through a run; the case
`a_run_makes_a_new_directory_and_leaves_a_pair_at_the_measures_name` holds it.

After the run, the run removes what it made, by name. `Scratch::remove_stores(dir, compartments)` removes the
files the two stores make: `records/store.db` with its `-wal`, `-shm` and `-journal` names, `blobs/LAYOUT`,
`blobs/.new-LAYOUT`, and each compartment's file with its three log names; then `records`, `blobs` and `dir`,
each with `fs::remove_dir`, which removes an empty directory. `Scratch::remove(files, dirs)` removes the other
names a case made, files first, then directories in order. An absent name below the run's directory counts as
removed; the run's own directory, where it is absent, fails the removal, as stated below. The removal walks no
tree, follows no link (`fs::remove_file` on a link removes the link), changes no mode and calls no recursive
removal. `footprint::run(measure, scratch, take)` takes the footprint step as a value, which each bench passes as
`footprint` over the whole mix, and chooses the removal by what the step returned. A failed create of either
adapter keeps every byte beneath the run's directory, and the run fails and leaves the path: where the step
returned `footprint::Error::Dir`, `Records` or `Blobs`, whatever the error inside, the run removes its own
directory alone, with `fs::remove_dir`, which fails on a directory that holds entries, and unlinks no file beneath
it, and the line names the take-in. `footprint` returns each of the three from the part ahead of the take-in
alone, `Dir` ahead of both creates and `Records` and `Blobs` from an adapter's `create`, where a store's create
did not finish, so the run cannot name the files beneath that store as its own. A store path that already stood
there (`Dir(AlreadyExists)`, or an adapter's `PathExists` for the records or the blobs) holds a pair of another's
making, and the pair keeps every byte. A blob directory that stands at the adapter's create and that its owner
cannot list (mode 0300) fails `FsBlobStore::create` at its read of the root, `Blobs(Failed)`, ahead of any file of
the create's own, and a `LAYOUT` file and a compartment's file in it stand as they were. After a `Blobs` error the
record store that the step made stays there too, and so does each file that a create made before it failed.
After every other outcome the run removes its stores by name, and where the take-in and the removal both fail, its
line names the take-in. The cases `a_run_keeps_every_byte_of_a_pair_its_take_in_refused`,
`a_run_removes_its_stores_behind_a_failed_take_in` and `a_run_reports_the_take_in_where_the_removal_fails_too`
hold these three rules, each through a step that the case passes to `run`; the second takes `Mint`, and
`a_run_removes_its_stores_behind_each_error_past_the_creates` takes `Text`, `Put`, `Clock`, `Commit`, `LogRemains`,
`Unexpected` and `Walk`, the other errors of the take-in and of the count, each returned after the step made the
run's stores, and requires the take-in's line and an empty scratch root.
`a_run_keeps_every_byte_beneath_a_blob_root_its_create_cannot_list` passes a step that makes the run's record
store, plants a directory `blobs` of mode 0300 with a `LAYOUT` file and a compartment's file in it, and returns the
error of the real `FsBlobStore::create` on it. It requires that error to be the failed read of the root, with the
error number that a listing of the same directory gives, the take-in's line, both planted files and the record
store's files with their bytes, the directory's mode 0300, and the run's directory with those two stores alone. A
process that lists a directory of mode 0300, as a privileged user does, takes `PathExists` from that create: the
case then prints that it holds nothing there and returns. `a_run_keeps_the_stores_behind_another_error_of_a_create`
takes `Records(NotRegularFile)` and `Blobs(NotDirectory)`, each returned after the step made the run's stores, and
requires the take-in's line and every file of the stores with its bytes.
`a_run_returns_the_line_of_a_whole_footprint` passes a step that returns a whole footprint and
requires, for each name of `MEASURED`, the line `measured_line` gives and an empty scratch root.

The removal runs only beneath a chain of directories that no other account can change. Before its first
deletion, `remove` reads, for each path it is given, each directory above the path, from the filesystem root
down to the path's parent, with `fs::symlink_metadata`, and stops at the first one that fails, so a refusal
carries the label of the highest directory at fault. Each one from the scratch root down to the path's parent,
the root included, is a directory and no link, writable by no group and no other (the check `stores::create` and
`stores::open` hold for a store's root), and owned by the run's user, which `new` read from the pipe and
required as the owner of the run's directory. A scratch root that is absent at the read fails the removal with
`Unremoved(Root, NotFound)`: with the root or a directory above it renamed behind the run, every read and every
unlink meets an absent name, and the run's files stand at the moved place. A run's directory that is absent
fails it with `Unremoved(Run, NotFound)` for the same reason, at the read for a path beneath it and at the
`fs::remove_dir` of the run's directory itself. A directory strictly below the run's directory that is absent is
passed, and so is an absent name the call takes there, since `remove_stores` is called where one store or none
was made: the removal's `Ok` says that each name it was given is absent beneath the run's directory. Each
directory above the scratch root is a directory and no link, owned
by that same user or by user 0, the system's root user, and writable by a group or by others only where its
sticky bit is set, where an account renames and unlinks only the entries it owns. A directory above the root
that another account can change fails the removal with `Unremoved(Root, PermissionDenied)`; a link or another
file there fails it with `NotADirectory`, and a failed read with the read's kind. The directories above the root
are the prefixes of the root's path as it is spelled, so for a root spelled with a `..` the read takes in the
directory that the `..` passes through. A path outside the run's directory, or whose
part below the run's directory holds a `..`, is refused with `InvalidInput`; the test reads that part alone, so a
scratch root spelled with a `..` (a relative `CARGO_TARGET_DIR` such as `../t` gives one) keeps its removals, and
the chain check reads each directory of the root's chain as the system resolves it. The case
`a_scratch_root_spelled_with_dotdot_removes_what_its_run_made` makes a run under `<case>/sub/../tmp`, takes one
chunk in there and removes the run's stores and its directory, with nothing left under the root, and a `..` below
the run's directory is refused. Where a read fails, `remove` removes nothing and returns
`Unremoved(Place, ErrorKind)`, a tuple struct whose first field is a label of the refused place, as constraint C7
of issue 19 asks of every error value and log line: `Root` for the scratch root or a directory above it, `Run`
for the run's directory,
`Records` and `Blobs` for a store's directory or one of its files, `Compartment(i)` for a file of the compartment
at index `i` of the list `remove_stores` takes, `Stores` for the directory `remove_stores` takes where it differs
from the run's directory, `Named(i)` for the name at index `i` of the files and then the directories `remove`
takes, and `Above` for a directory between a name the call takes and the run's directory, where the call takes that
directory under no name of its list; `remove_stores` passes `Above` through as `remove` gives it, so a directory
between the run's directory and the one `remove_stores` takes reads `Above` and no store's label. The bench fails
with the line "the bench failed to remove the run's directory after the run" followed by that value, and leaves the
directory. The case `a_run_beneath_a_group_writable_directory_removes_nothing` runs the bench's call under a
scratch root of mode 0770 with a distinctive name and requires the line "the bench failed to remove the run's
directory after the run: Unremoved(Root, PermissionDenied)", with no `/` and no part of that name, and each file of
the run's stores, the compartments' files among them, with the bytes its step read at the take-in's end; it then
reads `Above`, with every file of the stores and every byte in place, from `remove_stores` on the run beneath that
0770 directory, which stands between the case's directory and the run's, and from `remove` on a file beside the
run, `Compartment(2)` for a directory planted at a compartment's log name and `Run` for a run's directory that
holds an entry, each kind read from a failing probe on the same directory. The case
`a_removal_fails_where_the_scratch_root_is_absent` makes a run with one chunk taken in under `<case>/above/root`,
renames `above` and then `root` ahead of `remove_stores`, and requires `Unremoved(Root, NotFound)` and every file
of the run with its bytes at the moved place; with the directory back, the same call removes the run. It then
runs the bench's call with a step that renames `above` behind the take-in and requires the line "the bench failed
to remove the run's directory after the run: Unremoved(Root, NotFound)" and every file at the moved place.
`a_removal_beneath_a_directory_another_account_can_change_removes_nothing` sets `above` to mode 0770 and to mode
0707 and requires `Unremoved(Root, PermissionDenied)` with the run's directory, every file and every byte in
place, and `Unremoved(Root, NotADirectory)` for a run under the root spelled through a link to `above`.
`a_removal_beneath_a_sticky_directory_runs` sets `above` to mode 1777 and requires the removal to run and leave
nothing under the root. The case `a_removal_fails_where_the_runs_directory_is_absent` renames the run's directory
and requires `Unremoved(Run, NotFound)` from `remove_stores` and from `remove` on the run's directory alone, the
call that follows a failed create, with every file of the run and its bytes at the moved place; it then runs the
bench's call with a step that renames the run's directory behind the take-in and requires the line "the bench
failed to remove the run's directory after the run: Unremoved(Run, NotFound)" and every file at the moved place.
The case `a_file_in_the_chain_takes_the_label_of_its_place` moves `above`, and then `root`, aside and plants a
regular file at its name: it requires `Unremoved(Root, NotADirectory)` from the run's `remove_stores` and from its
`remove`, and `Unremoved(Above, NotADirectory)` from `remove_stores` of the case's own directory on the run's
directory, where the file stands between the two, with every file of the run and its bytes at the moved place.

What is left: the read and the unlink resolve their paths apart, and the removal's `Ok` says that each name it
was given is absent beneath the run's directory. The read covers each directory as it stands at
the read, and each unlink resolves its path again, so a change of a trusted directory behind the removal's read
still passes. A directory that a process of the run's user or of user 0 put at the run's, the records' or the
blobs' name ahead of that read passes the check where the run's user owns it and no group and no other can write
it, and the files the call names beneath it are unlinked. A process of the run's user or of user 0 that moves a
store or a file out of the run's directory at any time ahead of its unlink leaves `Ok` with the bytes at the
other name, as such a process can keep or unlink them itself. The case
`stores_renamed_out_of_the_runs_directory_read_as_removed` holds that last sentence: with
`records` and `blobs` renamed out of the run's directory behind a take-in of one chunk, `remove_stores` answers
`Ok`, the run's directory is gone, and every file of both stores stands at the moved names with its bytes. A
failed create of either adapter stands outside what is
left: the run then unlinks no file, keeps every byte beneath its directory, fails and leaves the path. The
worker makes no directory that another user owns, so the unit case
`stores::tests::a_directory_of_another_owner_is_refused` holds the owner comparison with planted owner ids, and
prints that it does: `closed`, the rule for one directory, refuses a directory that a user other than the run's
owns, above the scratch root and from the root down, passes a directory of user 0 above the root and refuses one
at or below the root of another user's run; and a `Scratch` that carries another user's id as the run's user
takes `Unremoved(Root, PermissionDenied)` from `remove`, with its file kept. The rule refuses every removal in
two settings: in a user namespace that maps the run's user to user 0, the system's directories read as another
account's, and a scratch root whose path holds a link is refused at the link with `NotADirectory`.

A removal that cannot finish fails the run with the label of the place it could not remove, and leaves it. A failed or killed
run leaves its directory under the build's scratch root, where the build's own clean (`cargo clean`) removes it,
and the making of a later run meets no leftover at its name, since that name is new. The same holds after a failing case under a mutation
run, so a red case no longer turns the cases behind it red.

This replaces the words "remove their directory before and after" of decision 11 of the records-and-store
specification (issue 19) and "removed before use and after success" of issue 40's acceptance line A9, for these
directories, by the lead's ruling behind the decision panel's three holds on finding C19 of the second review
round of this ticket's pull request, and the seat's ruling on finding C20 that named the chain rule. It replaces
in part `40-the-footprint-takes-the-mix-in-as-intake-will-and-its-counti.md` (the bench's lock, its removal
before the take-in, its measure allowlist, and the call `footprint::run(measure, scratch, 100,000)` with its
removal after the take-in, which `run(measure, scratch, take)` above replaces), `40-the-package-tod-wires-the-two-stores-behind-two-features.md`
(`stores::remove` and `stores::claim`) and the last sentence of
`40-the-wiring-refuses-a-quarantined-record-store-handle.md` (its case now removes its directory through
`Scratch::remove_stores`). The step `40-scratch-new` had the removal's error and the bench's line carry the
refused path; by the lead's ruling in the step `40-refused-pair`, constraint C7 of issue 19 holds for the wiring
too, and both carry the label. The step `40-failed-create-keeps` widened the keeping removal from `Dir` and the two
`PathExists` to every `Dir`, `Records` and `Blobs`, behind the decision panel's two holds on finding C3 of the
second delta round of this ticket's pull request: until then, after a `Blobs(Failed)` on a blob directory of mode
0300, the run removed by name a `LAYOUT` file and a compartment's file that it never made. The case
`a_run_removes_its_stores_behind_another_adapter_error`, which required an empty scratch root behind
`Records(NotRegularFile)` and `Blobs(NotDirectory)`, left with that rule. The step `40-absent-root-2` added the
refusal of an absent scratch root, behind the decision panel's ruling on a finding of ticket 69's benches: with a
directory above the scratch root renamed behind the take-in, the removal answered `Ok` and the run's files stood
at the moved place. The same step added the read of the directories above the scratch root, by the lead's ruling
on finding 1 of the second review of this ticket's pull request: until then the chain check stopped at the
scratch root, so an account that could rename a directory above it could turn the removal to another tree. The
step `40-removal-last` made the last changes of the removal, behind the decision panel's ruling on its course
after findings C3, C7, C8 and C11 of the third delta round of this ticket's pull request: until then a run's
directory renamed behind the run read as removed while its files stood at the moved name, the read went from a
path's parent upward and gave a file high in the chain the label of the store beneath it, the change of mode ran
ahead of any read of the chain, and this entry said that a set-group-id bit stays without the limit to the path
that keeps the directory as it stands. The step `40-run-user` took the run's user from the pipe and added the
refusal of a new directory of another owner, behind finding C1 of the fourth delta round of this ticket's pull
request: until then the step judged the chain against the owner of whatever directory its first read found at
the new name, and `Scratch` kept that owner for its removals, so a privileged run beneath a scratch root of
another account could be brought to judge the chain, and each later removal, against that account, and to set
mode 0700 on the target of a link that the account planted. The same step added to what is left the sentence on
a directory that stands at a name ahead of the removal's read, which finding C6 of that round named.
