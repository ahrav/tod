# A failed session's line says how its program ended, and its last words stand in a file
Area: Service

Ticket 745, an addition to the service of issue #209. A program that ends at its start, one that a signal ends, one that
writes a line the link does not take and one that answers wrongly gave one line, and their error stream went to the null
device. Now the line names the end, and the last 2,048 bytes of the stream stand in a file that no session reads.

## The frame

The link gives the program a pipe as its error stream. One thread reads it for as long as the program runs and keeps
the last `WORDS_MAX` bytes, so a program that writes more than the pipe holds goes on. Behind the program's end the link
counts once what the pipe holds, takes at most that much and waits for no end of the stream: a process that the program
left behind can hold it open and write on. No read of the stream waits for a byte, so a process that reads it too holds no
link. One row joins the table of `512-the-link-and-its-parent-speak-three-kinds-of-frame-with-no-v.md`.

| Direction | Kind byte | Kind | Body | Length in bytes |
|---|---|---|---|---|
| link to parent | 5 | a failed turn | one byte (0 a status, 1 a signal, 2 killed), four bytes of the number, the words | 5 to 2,053 |

Where the turn ended `Failed`, it is the last frame, in an end frame's place. With no end established, the landed end
frame `failed` stands. The peer uses the frame where its form holds, with a status of 0 to 255 or a signal of 1 to 64, the
link's output ends behind it, and the link ended with status 0. Once its kind is read, all else is the landed fault
`Frame`, the word `frame`: a length or a body that is cut or does not read, a form out of its bounds, a byte or a failed
read behind it, a refused wait, and a link that ended by a signal or another status. No file is written and an older one
stays. An output that ends ahead of any frame reads `link`, and so does a cut frame of another kind, by 546. Behind
another whole frame the link's status decides nothing. The course hears `TurnEnd::Failed` and no document.

## The field and the file

| The line ends with | How the program ended |
|---|---|
| `failed program=exit-<status>` | it ended by itself with that status |
| `failed program=signal-<number>` | that signal ended it, and for signal 9 the link's look had seen the end |
| `failed program=killed` | signal 9 ended it, and the look had seen no end: the link ended it, or something else did in that moment |

`Session::end_by_turn` looks with `try_wait`, then kills and waits. A status of a program that was ending stands, since
a kill behind it changes nothing. The ticket's word for the third was `running`. The lead ruled `killed`: the look can miss
an end that is under way, so the word says that the look saw no end, and not who sent the signal. Of programs that sent
themselves signal 9, 37 of 400 read so on one loaded host and none of 800 on the idle one.

The peer, outside the unit, writes the words as they are to `<root>/var/tod/agent/errors/<task>`, a new file of mode
0600 in the place of the task's older one. With no words it removes the older one. A start makes `errors` at mode 0700
beside `inputs`, and the launch names the file by `--errors`, behind `--inputs`: another path of the same task. Where the
write fails behind the create, the peer removes the new file. No failure here changes the line or the end. The words are
a program's text, and they can repeat what the prompt and the bundle hold. They enter no line, document, alert, report
or prompt, and no file below `sessions`, `work` or `inputs`.

## The limits

- Each session's unit covers `<root>/var/tod/agent` and shows its own session directory alone. That holds for this path
  and not for a second mount of the same files, and the controls of a deployment read that none stands. Mode 0600 alone
  keeps out no process of the same user. The unit covers no second root of that user, and a copied root holds the files.
- A task has one file at most, and no rule ends a file by its age. Each other end leaves an older file where it is, and
  so does a refused removal. Else a file belongs to the last line of its task that holds `program=`.
- A unit holds `OOMPolicy=continue` beside the list of 545. At its memory limit the kernel kills one process, and the
  others run on. Under the manager's own `stop` the link went too, in eight of eight plays. Now a program that filled the
  memory read `signal-9`, and one whose child did read its own `exit-3`, each in three of three with its words in the file.
  The unit ends with the link, at the run's limit or by a stop from outside, each played. Where the kernel takes the link,
  the line reads `link` with no file: three of three plays of a program that filled a file system in memory.

## The sentences that end

- `512-the-peer-stands-outside-the-program-inside-and-no-session-ru.md`: "two fresh pipes as its standard input and
  output, and its error stream dropped" and "Three threads and two locks." A third pipe, a thread and a lock join them.
- `546-a-session-with-no-result-leaves-one-line-with-its-task-and-o.md`: that the program's error stream stays "at the null
  device" and "is dropped." For kind 5, "A frame that is cut reads `link`" ends too.
- `551-the-agent-s-directories-are-fixed-names-under-the-judged-roo.md`: "A configured start makes the four directories
  where they are absent". It makes five.
- `551-the-launch-hook-the-error-stream-s-setting-and-the-triage-ar.md`: "the link starts the program, each with the null
  device". The client's stays there, and no byte of a program reaches the service's stream.
