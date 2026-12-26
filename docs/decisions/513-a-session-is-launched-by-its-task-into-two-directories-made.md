# A session is launched by its task into two directories made anew
Area: Sessions

`tod::session::launch` builds the launch of one session: it takes the settings, a task's id and a prompt, writes the
session's files and returns the words of `tod peer` (KTD15 of #509). It names no item of the child-process runner; its
caller wraps the words in a `Launch` and sets the grace.

```text
<sessions' root>/<32 hex of the task id>/   mode 0700; host code writes every file here
  prompt.md                                 the prompt, at most PROMPT_MAX bytes of UTF-8
<working root>/<32 hex of the task id>/     mode 0700, made empty; the program's working place
  result.json                               written by the program, read by the link
```

The 32 digits are the task id as its `Display` writes it. `PROMPT_MAX` is 65,536.

**The steps, in order.**

1. A prompt over `PROMPT_MAX`, a prompt that is no UTF-8, and a working root that is no UTF-8 or no absolute path are
   refused, with nothing removed and nothing made. The working root is judged because the working place becomes the
   session's `cwd`, a JSON text that the protocol asks to be an absolute path. The link's front fails each turn over a
   root that is no UTF-8 or a relative one, as `512-the-front-speaks-the-agent-client-protocol-in-shapes-of-the.md`
   says. The sessions' root reaches no JSON and is not judged. The prompt's size is judged here alone, at its one
   writer; the link also refuses a prompt that is no UTF-8. The words are built in this step and read back by the
   parser of `tod peer`. They are refused where that parser refuses them (no program, a program that is no absolute
   path, a pair with an empty name) and where it reads another pair, as it does for a name that holds `=`. A peer that
   refuses its words exits ahead of its first request, and under the runner its usage line has no reader.
2. What stands at the task's two paths is removed by `std::fs::remove_dir_all`, which removes a symbolic link as a link.
   An absent path counts as removed. A regular file there is a failed removal.
3. Both directories are made with mode 0700, by a create that fails where the name stands.
4. `prompt.md` is created with `File::create_new`, which fails where a file or a link stands at the name, and is
   written through the returned handle.
5. The words are returned: `peer`, the two paths, each pair as `<name>=<value>`, `--` and the program's words.

A failed removal, create or write is the launch's error, with nothing started. The mode is the create's, so a process
mask that holds a bit of 0700 makes a narrower directory.

**What the create of the prompt file claims.** The launch claims the last path component alone. The session
directory's name is still resolved twice, by the create of the directory and by the create of the file. So under a
directory that another process swapped, the launch still creates a file named `prompt.md` where the name leads, and
truncates none. That no process swaps it rests on one condition: the sessions' root and its ancestors are the host's
own, with no other writer, and a placed program of an earlier session counts as a writer. The condition is a row of the
ticket that wires the launch into the service.

**The test variable belongs to the caller.** A caller that needs `TOD_SESSION_TEST_NO_UNIT` on the peer sets it in
the peer's environment. The launch refuses that name in `settings.pairs` with `Unlaunched::Words` before it removes
either directory, since the link gives those pairs to the program.

**One directory for one task.** A second session of a task reads no file of a first whose processes ended, so a fresh
session finishes the task from the record alone. A program of a dead session that still runs can write into the remade
working place by its path; the sandbox unit of a later increment ends such a program.

**A tree that the removal cannot remove.** `remove_dir_all` changes no mode. Where the program left a directory that
its owner cannot write to, with an entry inside, the launch fails with `Directory(PermissionDenied)`, and each later
launch of the task fails the same way until a hand clears the path. The session directory is gone by then, since it is
removed first. #509 fixes the removal and writes no case for such a tree. The limit ends with the sandbox unit, under
which host code walks no tree that a program wrote. Two limits more each end with the unit of the sandbox adapter. A
tree nested deeper than the process's free descriptors fails every later launch of the task. A file system mounted
below the working place is walked too. This ticket builds no bound in code: a depth and a device check on the handles
of the removal are a row of the ticket that launches a session in such a unit.

**A tree of any depth.** `remove_dir_all` calls itself once for each level of a tree and holds one open directory a
level. Where the program left a chain deeper than the process's free descriptors, the launch fails with
`Directory(TooManyOpenFiles)`, and a later launch over that tree under the same limits fails the same way. Where the
stack runs out first, the process that called `launch` aborts, and the caller reads no `Unlaunched`. The session
directory is gone by then in both cases. Only a case calls `launch` today. The ticket that wires the launch into the
service bounds the removal itself or runs it outside the worker's process, since a depth that is read ahead of the
removal can grow behind the read.

**A mount under a task's path.** The removal follows no symbolic link, and it compares no device. So it walks into a
file system that is mounted at either path or below one, can delete the entries there, and then fails at the mount
point. A failed launch puts nothing back. The caller owes two paths with no mount point at any depth, bind mounts
included, and `launch` checks none of that. No code of this increment mounts one.

**The time of the removal.** The launch removes the old trees on its caller's thread, so its time grows with the entries
that the program left. This ticket bounds neither and measured neither. A case calls `launch` ahead of the pass that
submits the run. The hook named below calls it inside `submit`, under the lock of the starts and in the worker's pass.
The ticket that builds the hook first reads the wall time of `launch` over a populated working place, with the count of
entries and the state of the cache controlled, and holds it against the lease's renewal point and its term.

**Settings that step 1 passes and no launch can carry out.** Equal roots, two spellings of one directory and an absent
working root fail at a create, behind the removal. A NUL byte in the working root fails at the removal of the working
place. A NUL byte in a pair or in a word of the program passes the launch, and the start of the peer fails. None of
them starts a session, and what is removed is what every launch of the task removes. The create that fails where the
name stands is the guard on the two roots, and it also catches two spellings, which a comparison of the paths would
miss. The ticket that wires the launch into the service reads these settings and judges them once, at its start.

**One caller, a case.** A case hands the launch to the runner with the landed `ChildRunner::set_launch`, ahead of the
pass that submits the run. No command of the binary calls `launch`. The runner's hook that builds a launch at a submit,
`ChildRunner::on_submit`, will take a function from a task's id to a `Launch` and call it behind the duplicate check of
`submit`, so a repeated submit runs nothing and a failed function accepts nothing. It lands with its first caller, in
the ticket that wires the child-process runner into the service. That ticket's configuration also gives the two roots,
and the removal of the directories of a task that ended is its work.
