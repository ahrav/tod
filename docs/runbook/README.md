# Runbook

The procedures that an operator follows by hand on a host that runs the service of the package `tod`. One file holds
one procedure:

- `a-start-refused-by-the-word-rows.md`: a start or `tod status` is refused because a main file and its log are not of
  one life: `rows` on the record store, or `cover`, `index` or `tail` on a file of any store.
- `the-replacement-word.md`: `tod status` reads `range=low` or `range=ended`, posts are answered 503 with no byte,
  `tod replace-spool` ends at status 1 or 3, or it leaves a name `spool-next-<ms>`.

A procedure holds, in this order: its state as an operator sees it, with the status and the line; one command that
sets `data`, the name that every later command uses; the steps, each with its command, its good end and what its other
ends mean; a cleanup, where the steps leave paths behind; and "What was measured". A place such as
`HostFns::read_pairs`, `crates/tod/src/serve/host.rs` names the code that a sentence was read in.

- `<unit>` is the name of the service's unit under `systemd`, whose main process is the service itself. A unit of a
  user's manager takes `--user` behind `systemctl` and `journalctl`.
- `<root>` is the directory that the unit starts the service in: `systemctl show -p WorkingDirectory <unit>` prints it
  behind `WorkingDirectory=`. `<data>` is `<root>/var/tod/data`, and the usage lines of `tod` call it `<root>`. Where the
  command prints anything but one absolute path, such as nothing or `~`, take `<data>` from a line of this unit that
  names a file below it. With no such line, stop.
- *Status* is the exit status of a command, which `echo $?` prints directly behind it.
- Run every command on the root as the user that the service runs as: a start, `tod status` and `tod replace-spool`
  refuse a data directory of another user (`kept`, `crates/tod/src/serve/setup.rs`). Run the `tod` that the unit starts.
- *The read of the holders* is `fuser -v` on the paths that a step names. Run it with root's rights, since without them
  it can pass by a process of another user. Each row names a process that has the path open, with two exceptions. A `c`
  under `ACCESS` marks a process whose current directory is that path, such as your own shell: leave the directory, and
  read again. A row with `kernel` under `PID` and `mount` under `ACCESS` names a mount point and no process. A line that
  a name ending in `-wal` does not exist says that this log is absent, which is no fault.
- *Stop* means: where a start of these steps was refused, or its process ended, first stop the unit by step 1 of
  `a-start-refused-by-the-word-rows.md`, since a restart policy can start it again. Then run no further command, start
  nothing, remove nothing, and hand the command, its status and its lines to whoever owns the deployment. Where the text
  names a cure for an end, do the cure and run the same command again in place of the stop.
