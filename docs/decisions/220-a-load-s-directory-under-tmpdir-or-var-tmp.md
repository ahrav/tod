# A load's directory, under TMPDIR or /var/tmp
Area: Drills and loads

Each load runs in a directory of its own, and this is the one rule for the directory of a load and of a drill.
It stands beside `40-each-run-of-a-bench-or-an-on-disk-case-makes-a-scratch-direc.md` and
`69-burst-bench-checks-its-root-before-intake.md`, whose scratch directories the drivers keep making inside it.

`main` reads one name from the environment, `TMPDIR`, and `tod::load::parent` takes its value: an absolute path
is the parent, and a value that is absent, empty or relative reads `/var/tmp` (`load::FALLBACK`). The deployment
runs the command as the superuser with no directory argument, so its loads stand under `/var/tmp`, a directory
of mode 1777. `tod::load::within(parent, run)` is the function that makes the directory and removes it. It
resolves a relative `parent` against the working directory, as `stores::Scratch` resolves its root; `main` hands
it an absolute parent alone. Ahead of
the create it reads each directory from the filesystem root down to the parent with no link followed, by the rule
that the removal of a `stores::Scratch` reads for the directories above its scratch root: each is a directory and
no link, owned by the run's user or by user 0, and writable by a group or by others only where its sticky bit is
set. A parent chain that fails the rule, a parent of mode 0777 with no sticky bit among them, makes nothing and
reads `directory`. It then makes `<parent>/tod-<process id>-<nanoseconds since the Unix epoch>` with mode 0700
by `DirBuilder::create`, which fails where the name exists, so it adopts no directory that another process or an
earlier run left at the name, and reads the new name with no link followed. The create and the checks behind it
stand in the private function `load::made`, which takes the path that `within` names; the unit case
`a_name_that_stands_is_refused_and_keeps_its_entry` calls it twice on one name and reads `AlreadyExists`, with the
directory's mode and entry as they stood. A new directory that the run's user
does not own is refused with `PermissionDenied` and stays. A new directory whose mode holds a bit for the group or
for others is removed by name, and the call then returns `PermissionDenied`, or the removal's own error where the
removal fails and the entry stays; a load reads `directory` in both cases.
Where the process's umask took an owner bit of the mode, or the parent's set-group-id bit passed to the new
directory, it sets mode 0700 by path and reads the name again: it requires a directory that the run's user owns,
with the same device and inode, at mode 0700 in all twelve mode bits, and refuses any other with
`PermissionDenied`. Beneath a parent chain that passes the rule, no other account can rename or remove the new
entry, so the change of mode by path reaches the directory that the create made. It then calls `run` with the
path. After `run` returns `Ok`, it removes
the directory by `fs::remove_dir`, which walks nothing and fails where the directory still holds an entry; after
an error of `run`, and after a failed removal, the directory stays where it is, at mode 0700, with what the run
left in it. A load writes under that directory alone.

The directory is no `stores::Scratch`. The removal of a `Scratch` refuses a scratch root that a group or another
user can write, whatever its sticky bit, so a `Scratch` made straight under `/var/tmp` could never be removed. The
burst and recovery drivers check with `stores::check_private_root` that their scratch root is writable by its
owner alone before they make their own `Scratch` inside it. The footprint's run makes its `Scratch` first and
judges its scratch root at the removal, so `load::growth`, like `load::open_on_host`, checks the directory it is
given before any write: a directory that the run's user owns, writable by its owner alone, under a chain of
directories that passes the rule `within` reads, or `workload`. Under a load each scratch root is the load's
directory of mode 0700: `load burst` calls the burst driver under it, `load recovery` the recovery driver,
`load growth` the footprint's run, and `load concurrent` makes a `Scratch` whose name starts `concurrent-` for
the service's layout and removes that layout's files by name, as the burst driver removes its spool and its
stores. The removal of a `Scratch` reads each directory above the scratch
root and passes one that a group or another user can write only where its sticky bit is set, the rule that
`within` reads ahead of the create, so a load under a parent of mode 1777 measures and its directory is gone, and
a parent of mode 0777 with no sticky bit takes no directory at all.

A load's stores stand beneath its directory, and the directories above it include a parent such as `/var/tmp`,
which others can write under its sticky bit. These landed sentences ask that every directory above a live store
be writable by its owner alone; each is quoted and ends here for a store beneath a load's directory, and the
landed files keep their bytes:

- "keeps the store directory and its ancestors in place, writable by the owner alone, for the life of the
  handle" of `36-one-host-and-the-compiled-in-engine-alone-on-a-live-store.md`;
- "The caller therefore keeps the root and its ancestors in place, writable by the owner alone, for each call and
  for the life of a handle" of `38-the-root-s-namespace-and-the-engine-files-that-travel-togeth.md`;
- "The caller keeps the root, `root/records`, `root/blobs` and every directory above them in place and writable by
  its owner alone" of `40-the-package-tod-wires-the-two-stores-behind-two-features.md`;
- "the removal relies on the caller keeping `scratch` and every directory above it in place and writable by the
  owner alone through the call" of `60-recovery-throughput-is-measured-over-the-sqlite-store-the-bu.md`;
- "the caller keeps the spool directory and its ancestors in place and writable by the owner alone for each call
  and for each handle's life" of `67-one-host-one-user-the-three-stores-restore-as-one-unit.md`;
- "The caller of `burst::on_disk` keeps the run directory and every directory above it in place and writable by
  the owner alone until `burst::remove` returns" of `69-burst-intake-and-oldest-pending-age-are-measured-the-budget.md`.

For a store beneath a load's directory the caller's duty reads: the load's directory and every directory beneath
it stay in place and writable by their owner alone; each directory above the load's directory is owned by the
run's user or by user 0 and writable by a group or by others only where its sticky bit is set, which `within`
reads ahead of the create; and each path stays in place from its create or open until every handle drops and
the last removal by name has run. Under a
sticky parent no other account can rename or remove the load's directory, so the paths beneath it stay in place
as the quoted sentences require. The module rustdoc of `crates/tod/src/stores.rs` and the rustdoc of the adapter
crates keep their words, and this file states the exception for a load; this change touches no adapter crate.

The cases of `ld_4_private_directory` in `crates/tod/tests/load.rs` hold the rule: the parent's table of
`TMPDIR` values; a failed run under a parent of mode 1777 leaves one more entry, named for the process and a
nanosecond reading between two readings of the case, at mode 0700 with its file; a measured run leaves the
parent's listing as it found it, and a run that leaves an entry in the directory fails with `directory` and keeps
the entry and its bytes; a parent of mode 0700 beneath a directory of mode 0777 takes no directory and calls no
run; `load recovery` under the umask 0777 and under the umask 0022 measures and leaves the parent as it found it,
and the leg under 0022 keeps the group and other bits of a wider create whatever the test runner's umask; a
relative parent takes
the directory beneath it and removes it; a directory under a parent of mode 2700 stays at mode 0700 in all
twelve bits after a failed run. The cases of `ld_5_concurrent_ends_300_runs` hold that `load::open_on_host` and
`load::growth` refuse a directory of mode 0777, a directory of mode 0700 beneath it, and a regular file with
`workload` and write nothing there. The
built binary's cases of
`ld_3_one_line_and_status` hold the listing of a parent of mode 1777 and of the working directory unchanged across
each measured load, an empty parent of mode 0777 after a refused `load recovery`, and one more entry at mode 0700
under a sticky parent whose path is too long for the record store after a failed `load recovery` and a failed
`load burst`; in process, one
more entry at mode 0700 under a parent of mode 1777 after a `load concurrent` whose set-up the case made fail.

The cases of `crates/tod/tests/load.rs` remove what they made by name, as
`40-each-run-of-a-bench-or-an-on-disk-case-makes-a-scratch-direc.md` asks of an on-disk case, by the decision
panel's ruling on this pull request. Their fixture, `Fixture` of that file, makes the case's directory with
`stores::Scratch::new` beneath `CARGO_TARGET_TMPDIR`, records its device and inode, and records each name that
the case makes: a directory or a file of the case's own, the directory that `load::within` hands the run, a run
directory of `load::open_on_host`, and for a root of the service's set-up the layout's directories, the health
file, the sink, the spool's files, the record store's files and the blob files of the registered scope and of
the store's scope, each engine file with its `-wal`, `-shm` and `-journal` names. The teardown reads the
case's directory with no link followed, requires the recorded device and inode, and removes each recorded name
by that name, the deepest first, a file with `fs::remove_file` and a directory with `fs::remove_dir`, and last
the case's directory; it lists no directory. A recorded file that is absent passes. An entry that no case
recorded stays with its content, and the removal of the directory that holds it fails the case, which the case
`the_teardown_removes_each_recorded_name_and_leaves_an_entry_that_no_case_recorded` holds with a file below an
unrecorded directory. Two names come from a listing that a case reads for its own assertion: the directory
that a failed load of the built binary leaves, named for the child's process id and a nanosecond reading, and
the burst driver's run directory inside it. The fixture of the service's cases,
`crates/tod/tests/service/support.rs`, keeps the removal of
`216-the-service-s-cases-remove-their-case-directory-whole.md`; the load's cases call that file's other
helpers and make no case directory through it.
