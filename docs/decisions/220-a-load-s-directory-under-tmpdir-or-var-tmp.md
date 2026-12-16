# A load's directory, under TMPDIR or /var/tmp
Area: Drills and loads

Each load runs in a directory of its own, and this is the one rule for the directory of a load and of a drill.
It stands beside `40-each-run-of-a-bench-or-an-on-disk-case-makes-a-scratch-direc.md` and
`69-burst-bench-checks-its-root-before-intake.md`, whose scratch directories the drivers keep making inside it.

`main` reads one name from the environment, `TMPDIR`, and `tod::load::parent` takes its value: an absolute path
is the parent, and a value that is absent, empty or relative reads `/var/tmp` (`load::FALLBACK`). The deployment
runs the command as the superuser with no directory argument, so its loads stand under `/var/tmp`, a directory
of mode 1777. `tod::load::within(parent, run)` is the function that makes the directory and removes it. Ahead of
the create it reads each directory from the filesystem root down to the parent with no link followed, by the rule
that the removal of a `stores::Scratch` reads for the directories above its scratch root: each is a directory and
no link, owned by the run's user or by user 0, and writable by a group or by others only where its sticky bit is
set. A parent chain that fails the rule, a parent of mode 0777 with no sticky bit among them, makes nothing and
reads `directory`. It then makes `<parent>/tod-<process id>-<nanoseconds since the Unix epoch>` with mode 0700
by `DirBuilder::create`, which fails where the name exists, so it adopts no directory that another process or an
earlier run left at the name, and reads the new name with no link followed. Where the process's umask took a bit
of the mode, it sets mode 0700 by path and reads the name again: it requires a directory that the run's user owns,
with the same device and inode, at mode 0700 in its permission bits, and refuses any other with
`PermissionDenied`. Beneath a parent chain that passes the rule, no other account can rename or remove the new
entry, so the change of mode by path reaches the directory that the create made. It then calls `run` with the
path. After `run` returns `Ok`, it removes
the directory by `fs::remove_dir`, which walks nothing and fails where the directory still holds an entry; after
an error of `run`, and after a failed removal, the directory stays where it is, at mode 0700, with what the run
left in it. A load writes under that directory alone.

The directory is no `stores::Scratch`. The removal of a `Scratch` refuses a scratch root that a group or another
user can write, whatever its sticky bit, so a `Scratch` made straight under `/var/tmp` could never be removed. The
existing drivers each check that their scratch root is writable by its owner alone and make their own `Scratch`
inside it, so the load's directory of mode 0700 is the scratch root they check: `load burst` calls the burst
driver under it, `load recovery` the recovery driver, `load growth` the footprint's run, and `load concurrent`
makes a `Scratch` named `concurrent` for the service's layout and removes that layout's files by name, as the
burst driver removes its spool and its stores. The removal of a `Scratch` reads each directory above the scratch
root and passes one that a group or another user can write only where its sticky bit is set, the rule that
`within` reads ahead of the create, so a load under a parent of mode 1777 measures and its directory is gone, and
a parent of mode 0777 with no sticky bit takes no directory at all.

The cases of `ld_4_private_directory` in `crates/tod/tests/load.rs` hold the rule: the parent's table of
`TMPDIR` values; a failed run under a parent of mode 1777 leaves one more entry, named for the process and a
nanosecond reading between two readings of the case, at mode 0700 with its file; a measured run leaves the
parent's listing as it found it, and a run that leaves an entry in the directory fails with `directory` and keeps
the entry and its bytes; a parent of mode 0700 beneath a directory of mode 0777 takes no directory and calls no
run; `load recovery` under the umask 0777 measures and leaves the parent as it found it. The built binary's cases of
`ld_3_one_line_and_status` hold the listing of a parent of mode 1777 and of the working directory unchanged across
each measured load, an empty parent of mode 0777 after a refused `load recovery`, and one more entry at mode 0700
under a sticky parent whose path is too long for the record store after a failed `load recovery`; in process, one
more entry at mode 0700 under a parent of mode 1777 after a `load concurrent` whose set-up the case made fail.
