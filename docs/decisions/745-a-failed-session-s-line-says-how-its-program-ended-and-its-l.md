# A failed session's line says how its program ended, and its last words stand in a file
Area: Service

Ticket 745, an addition to the service of issue #209. A program that ends at its start, one that a signal ends, one that
writes a line the link does not take and one that answers wrongly gave one line, and their error stream went to the null
device. Now the line names the end, and the last 2,048 bytes of the stream stand in a file that no session of the root
reads.

## The frame

The link gives the program a pipe as its error stream. One thread reads it for as long as the program runs and keeps the
last `WORDS_MAX` bytes, so a program that writes more than the pipe holds goes on. Behind the program's end the link takes
what the pipe still holds, at most 1 MiB, and waits for no end of the stream: a process that the program left behind can
hold it open. One row joins the table of `512-the-link-and-its-parent-speak-three-kinds-of-frame-with-no-v.md`.

| Direction | Kind byte | Kind | Body | Length in bytes |
|---|---|---|---|---|
| link to parent | 5 | a failed turn | one byte (0 a status, 1 a signal, 2 running), four bytes of the number, the words | 5 to 2,053 |

It is the last frame, in the place of an end frame, where the turn ended `Failed`. Where the system refuses the link its
kill or its wait, the link knows no end, and the landed end frame `failed` stands with no words. The peer reads the
frame's form, the end of the link's output and the link's exit ahead of any use. Each fault there is the landed word.
The course hears `TurnEnd::Failed` with no document, as before.

## The field and the file

| The line ends with | How the program ended |
|---|---|
| `failed program=exit-<status>` | it ended by itself with that status |
| `failed program=signal-<number>` | that signal ended it |
| `failed program=running` | it ran until the link ended it |

`Session::end_by_turn` looks with `try_wait`, then kills and waits. A status of a program that was ending stands, since a
kill behind it changes nothing. Signal 9 behind a look that found the program running reads as the link's own kill.

The peer, outside the unit, writes the words as they are to `<root>/var/tod/agent/errors/<task>`, a new file of mode 0600
in the place of the task's older one. With no words it removes the older one. A start makes `errors` at mode 0700 beside
`inputs`, and the launch names the file by `--errors`, behind `--inputs` and of the same task. A failed write changes
neither the line nor the end. The words are a program's text, and they can repeat what the prompt and the bundle hold.
They enter no line, document, alert, report or prompt, and no file below `sessions`, `work` or `inputs`.

## The limits

- Each session of this root has a unit that covers `<root>/var/tod/agent` and shows its own session directory alone. Mode
  0600 alone keeps out no process of the same user. The unit of one root covers no second root under the same user, and a
  copy of a root carries the files.
- A task has one file at most, and no rule ends a file by its age. Each other end, a session with its step among them,
  leaves an older file where it is. So a file belongs to the last line of its task that holds `program=`.
- A signal 9 from outside reads `running` where the program's end is not complete at the look: one that comes between the
  look and the kill, and one just ahead of the look. On one loaded host 37 of 400 programs that ended themselves by it did.
- A program that closes its output, lives on and would have ended by itself reads `running` where the kill meets it.
- A process that the program left behind meets a closed pipe at its next write once the link has ended.

## The sentences that end

- `546-a-session-with-no-result-leaves-one-line-with-its-task-and-o.md`: "The link's error stream and the program's stay at
  the null device." The link's own does.
- `551-the-launch-hook-the-error-stream-s-setting-and-the-triage-ar.md`: "The peer starts the unit's client, and the link
  starts the program, each with the null device, so no byte of a link, of a client or of a program reaches it." The
  client's stays there, and no byte of the three reaches the service's stream.
