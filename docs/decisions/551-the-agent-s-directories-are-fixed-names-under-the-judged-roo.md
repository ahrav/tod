# The agent's directories are fixed names under the judged root
Area: Service

Ticket 551. Issue 509 left the roots of the session directory and of the working place to the configuration of the
ticket that wires the launch. They are fixed names under the root that the set-up judged, and no name of the
configuration moves them.

```text
var/tod/agent/                        mode 0700; the directory that a session's unit covers
  sessions/<32 hex of the task's id>/ prompt.md, and bundle.json for a bundle's task
  work/<32 hex of the task's id>/     empty; the unit mounts its capped place there
  inputs/<32 hex of the task's id>    the inputs for tod peer, mode 0600; no unit shows it to a program
```

A configured start makes the four directories where they are absent and judges each by `stores::make_owned_dir`, the
function that judges `var`, `var/tod` and `var/tod/client`: a directory of the service's user with no permission bit of
the group or of others. A link in the place of one is refused. A refusal ends the start `unhealthy` with `stores` and
one line that names the directory. The start makes them behind the comparison of the stored cap, so no refusal ahead of
it leaves them. A start with no agent configuration makes none.

Beside an absent `data` a start refuses an entry that no start makes. A configured start admits `agent` there, and a
start with no agent configuration refuses it as before.

## The roots and the words are judged once, at the start

`513-a-session-is-launched-by-its-task-into-two-directories-made.md` names settings that pass its first step and fail
behind the removal: "Equal roots, two spellings of one directory and an absent working root fail at a create, behind the
removal." and "A NUL byte in a pair or in a word of the program passes the launch, and the start of the peer fails." On
a service none of them reaches a launch.

- The two roots are two names under one directory, and the start made and judged both.
- A value of the nine names that holds a NUL byte is outside its form, and the start ends at status 1 with the line that
  names its key.
- So is a value that holds the name of #509's test variable. The launch refuses that name in a pair and the peer's
  parser refuses it in a wrapper word, each at every session, so a service with such a value would start none.
- So is a value of `TOD_UNIT_WRAP` whose first word no unit takes, whatever the root and the program are: a path with a
  byte or a part that the unit's spelling does not admit, or one at or below a fixed cover of the unit. The start hands
  that word to the unit's rule as the shown path too, so it also refuses `/var`, `/dev` and `/dev/null`, each above a
  fixed cover or above the stand-in `data` and `agent` of `hosted`, a path at or below those two, and a home itself.

## The paths the start resolves, and the roots it does not refuse

The unit compares paths by their text. The peer refuses a session directory, a working place, a hidden or covered
directory or a shown path that differs from the path it resolves to. So the start resolves `<root>/var/tod` once and
derives from the result every path that it hands on: the hidden data directory, the covered agent's directory, the
session directory, the working place and the inputs file. A root that is reached through a link starts sessions. The
start also resolves the program's path, the first word of `TOD_AGENT`, and hands the result as the one shown path. The
program's own words stay as configured. Where that path does not resolve at the start, it is handed on as it stands.

The start asks the unit's own rule, `Unit::words`, whether it takes that path under the configured wrapper. `hosted` in
`crates/tod/src/serve/launch.rs` gives it stand-in paths in the place of the root's, so the answer does not depend on
where the root stands. Where the unit takes none, the start ends `unhealthy` with `stores`, ahead of the agent's
directories, and its line names `TOD_AGENT` and `TOD_UNIT_WRAP` and no value. The set-up has built a fresh root by then,
and that root keeps its mode and its cap. The refusal covers a program's path below a fixed cover or out of the unit's
spelling, and a wrapper below a home that the program's path does not hold.
`a_start_refuses_a_wrapper_and_a_program_that_each_session_s_unit_would_refuse` reads both refusals, and
`a_start_judges_the_program_by_the_path_that_its_name_leads_to` reads that the resolved path is the one judged.

The rule compares text and reads no file, so a value that passes can still end each session with no result:

- The peer refuses a program's path that does not resolve at the session.
- The peer hands the wrapper's words on as configured, and a link in the wrapper's path is no refusal. A wrapper that is
  missing, or that leads to a place which the unit covers or hides, fails the unit's command.
- The manager can refuse the unit.

**Limit: a start does not refuse a root for its place.** A root below a home, or under one of the unit's fixed covers
(`/run`, `/tmp`, `/var/tmp`, `/dev/shm`, `/dev/mqueue`), or with a byte in its path that the unit's spelling does not
admit, starts no session: the peer's judgement refuses the unit, and each session leaves the line with the word `unit`.
A root whose path is no UTF-8 fails each launch, which leaves the service's own line. The restart bound then raises its
alert. The start does not repeat that judgement, because the repository's own cases start configured services on roots
below Cargo's target directory, which can stand below a home, and a switch that turns a refusal off for them would be
one more seam of the entry.

**Limit: the program's path is resolved once, at the start.**

- A program below a home shows the unit its one file and no other file of its install.
- A program below a home that is configured by a link does not start: the unit shows the file it leads to, and the link
  itself stands under the unit's cover of the homes. Each session leaves the line with the word `link`. A deployment
  names the file itself. The same holds for a link below one of the fixed covers.
- The start does not judge the path of the service's own image, nor whether a program or a wrapper stands below the
  root's own `data` or `agent`. Where the unit refuses one of those paths, each session leaves the line with the word
  `unit`. The start could judge both without judging the root's place: a test root below a home is the reason for the
  limit on the root alone. A later ticket builds these two refusals.
- The start judges the program's resolved path alone. A link in the middle of the configured name is not judged: where
  it stands below a home or a fixed cover, the unit does not show it, and each session leaves the line with the word
  `link`.
- Where the path does not stand at the start, the start hands on its configured text, and each session leaves the line
  with the word `unit`. A file that later stands at that exact path ends this with no restart. A link that later stands
  in the path does not: the peer refuses the path, which differs from the one it resolves to, until the service starts
  again and resolves it anew.
- Where an upgrade removes the file that the path led to, each session leaves the same line until a file stands again at
  the path that the start handed on, or until the service starts again.
- A start again judges the new path by the same rule, and the limits above hold for it.

## The launch walks no tree

The decision panel bound this row on 26 December 2026: whether the launch under a unit of the sandbox adapter still
removes a host path that a placed program could have written.

It does not. `Unit::words` of `tod-sandbox-unit` writes `TemporaryFileSystem=<working place>:size=1073741824`, so what a
program writes there stands in a file system of the unit's own, and the manager discards it when the unit ends. The
directory `work/<task>` on the host stays empty. The session directory is bound read-only into the unit
(`BindReadOnlyPaths=<session>`), and every other name under `var/tod/agent` stands under an empty read-only cover. So a
program in an admitted unit has no path by which it could write one of them. That rests on the manager's properties,
which a deployment's lines DH-4 and DH-5 of issue 533 read.

The launch holds the rule without resting on them. `cleared` in `crates/tod/src/serve/launch.rs` removes `prompt.md` and
`bundle.json` from the session directory by name and then each of the two directories by the call that removes an empty
one. Any other entry fails the launch with that entry, and what a link among them leads to, unharmed. A link in the
place of one of the two directories fails it too. The launch then makes the host reads and calls
`session::launch_into_absent`, which creates the two directories and removes nothing. An entry that another process made
at either path in between fails the create and stays with what it holds: a directory with a tree, an empty one, a file
or a link. So the service's launch walks no tree, whenever one came to stand there.

The two directories leave ahead of the host reads, so a launch that fails at a read leaves the task with neither. One
that fails at the second create leaves an empty session directory, which the next launch removes. `session::launch` and
the triage launch keep the form that replaces what stands, for a caller outside the service.

- *What this bounds.* A launch makes the same few calls whatever stands in the two directories. `ChildRunner::submit`
  calls it under the lock of its starts and in the worker's pass, so the time of a removal would stand there. No tree is
  walked, so its depth, a mount below it and a directory without its owner's write bit do not matter.
- *What this does not bound.* The removals by name in `cleared`, the create of `bundle.json` and the append to
  `prompt.md` still resolve their paths by name. A directory that is swapped for another between two of these calls is
  outside the rule, and the condition on the sessions root below covers it.
- *What it costs.* A task whose directory holds a foreign entry gets no session until a hand removes that entry. Each
  such launch leaves one line on the service's error stream with the task's id and the kind of the failure. Under a
  unit no program can bring that about. A session under the test variable has no unit, and there a second session of one
  task needs the first one's files removed ahead of it.

`an_entry_that_no_launch_wrote_fails_the_launch_and_stays_with_what_it_leads_to` plants a link in each of the two
directories, and one in the place of each, and reads the target unharmed.
`an_entry_made_during_the_host_reads_fails_the_launch_and_stays_with_what_it_holds` plants each of the four entries at
each of the two paths from the store's read of the payload, reads it unharmed, and launches the task again behind it.

## The condition on the sessions root

The decision panel bound this row on the same day. The create of `prompt.md` is exclusive and truncates no file, and it
is safe against a swapped directory only where no other writer holds the sessions root.

- *Who makes it.* The service's start, as `var/tod/agent/sessions`, mode 0700, owned by the service's user. It refuses
  one of another owner or with a bit of the group or of others.
- *Who writes it.* The launch alone, on the worker's thread. The service's lock on `var/tod` keeps a second service out.
- *A placed program of an earlier session is no writer.* Its unit covers `var/tod/agent` with an empty read-only file
  system and binds its own session directory read-only. The unit is named by its task, so the next session of that task
  starts only once that unit has ended. The condition holds inside an admitted unit, and the lines DH-4 and DH-5 read it
  on a host.
- *What stays outside.* Another process of the service's user outside every unit can write there, and so can root. The
  ticket of the session's unit states the same precondition for its paths.

The launch opens `prompt.md` once more by its path and appends the line that names `bundle.json`. That open rests on the
same condition.

**The working root and the inputs root stand under the same condition.** The start makes and judges `var/tod/agent/work`
and `var/tod/agent/inputs` as it does the sessions root, and the launch reaches `work/<task>` and `inputs/<task>` by
their paths. A program in an admitted unit writes at `work/<task>` on the unit's own file system alone, and no unit
shows it the inputs root. A session under the test variable has no unit, and its program writes in `work/<task>` on the
host. Another process of the service's user outside every unit, and root, can write under all three.

## The sentences this ends or narrows

The landed files keep their bytes. The first five are of
`513-a-session-is-launched-by-its-task-into-two-directories-made.md`.

- "The ticket that wires the launch into the service bounds the removal itself or runs it outside the worker's process,
  since a depth that is read ahead of the removal can grow behind the read." `session::launch_into_absent` meets it: the
  service's launch removes no tree, also not one that came behind the reads.
- "This ticket builds no bound in code: a depth and a device check on the handles of the removal are a row of the ticket
  that launches a session in such a unit." With no walk there is no depth and no device to check.
- "The ticket that wires the launch into the service reads these settings and judges them once, at its start." It does,
  as stated above.
- "That ticket's configuration also gives the two roots, and the removal of the directories of a task that ended is its
  work." The roots are fixed names. The removal is not built (limit L12 of issue 533): the files of ended tasks stay, at
  most about 240 KiB a task, and `var/tod/agent` grows with the count of tasks. A task's next launch replaces its own.
- "What stands at the task's two paths is removed by `std::fs::remove_dir_all`, which removes a symbolic link as a
  link." It stands for `session::launch`. The service calls `session::launch_into_absent`, which removes nothing.
- `545-a-session-of-a-real-program-runs-in-one-unit-behind-four-con.md`: "A path with a link in it, a hidden directory
  under a cover or a wrapper program under one ends the session with no step and no line of its own." On a service such
  a session leaves the line with the word `unit`, a link ahead of `var/tod` is resolved at the start, and a wrapper
  program under a fixed cover ends the start.
