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
4. `prompt.md` is written.
5. The words are returned: `peer`, the two paths, each pair as `<name>=<value>`, `--` and the program's words.

A failed removal, create or write is the launch's error, with nothing started. The mode is the create's, so a process
mask that holds a bit of 0700 makes a narrower directory.

**No pair of an environment is returned.** The answer is a list of words, so a caller that wants the test variable on
the peer names it itself, and only a case does.

**One directory for one task.** A second session of a task reads no file of a first whose processes ended, so a fresh
session finishes the task from the record alone. A program of a dead session that still runs can write into the remade
working place by its path; the sandbox unit of a later increment ends such a program.

**A tree that the removal cannot remove.** `remove_dir_all` changes no mode. Where the program left a directory that
its owner cannot write to, with an entry inside, the launch fails with `Directory(PermissionDenied)`, and each later
launch of the task fails the same way until a hand clears the path. The session directory is gone by then, since it is
removed first. #509 fixes the removal and writes no case for such a tree. The limit ends with the sandbox unit, under
which host code walks no tree that a program wrote.

**One caller, a case.** A case hands the launch to the runner with the landed `ChildRunner::set_launch`, ahead of the
pass that submits the run. No command of the binary calls `launch`. The runner's hook that builds a launch at a submit,
`ChildRunner::on_submit`, will take a function from a task's id to a `Launch` and call it behind the duplicate check of
`submit`, so a repeated submit runs nothing and a failed function accepts nothing. It lands with its first caller, in
the ticket that wires the child-process runner into the service. That ticket's configuration also gives the two roots,
and the removal of the directories of a task that ended is its work.
