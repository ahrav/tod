# A failed session's line says how its program ended, and its last words stand in a file
Area: Service

Ticket 745, an addition to the service of issue #209. A program that ends at its start, one that a signal ends, one that
writes a line the link does not take and one that answers wrongly gave one line and left no word. Now the line names the
end, and the last 2,048 bytes that the link took from the error stream stand in a file that no session reads at its path.

## The frame

The link gives the program a pipe as its error stream. One thread reads it for as long as the program runs and keeps
the last `WORDS_MAX` bytes, so a program that writes more than the pipe holds goes on. Where that thread cannot read, the
turn ends. Behind the program's end the link counts once what the pipe holds, takes at most that much and waits for no
end of the stream: a process that the program left behind can hold it open and write on. No read of it waits for a byte.

Such a process can hold the program's output too. So the link waits for a line in steps of 1 s, `STEP`, and looks at the
program behind a step that brought no byte. Where the program has ended by a signal or by another status than 0, and the
next step brings none either, the output counts as ended. The turn then ends 1 to 2 s behind the program, with its words.
A program that ended with status 0 can have left the last answer to a helper, so its turn goes on.

One row joins the table of `512-the-link-and-its-parent-speak-three-kinds-of-frame-with-no-v.md`.

| Direction | Kind byte | Kind | Body | Length in bytes |
|---|---|---|---|---|
| link to parent | 5 | a failed turn | one byte (0 a status, 1 a signal, 2 killed), the number as a little-endian `i32`, which is 0 behind 2, and the words | 5 to 2,053 |

Where the turn ended `Failed`, it is the last frame, in an end frame's place. With no end established, the landed end
frame `failed` stands. The peer uses the frame where its form holds, with a status of 0 to 255 or a signal of 1 to 64 (to
126 on MIPS), the link's output ends behind it, and the link ended with status 0. In a unit that is the status of the
manager's client, so a wrapper has to hand on the link's own. Once its kind is read, all else is the landed fault `Frame`,
the word `frame`: a length or a body that is cut or does not read, a form out of its bounds, a byte or a failed read
behind it, a refused wait, and a link that ended by a signal or another status. No file is written and an older one stays.
Behind the names an output that ends ahead of any frame reads `link`, and so does a cut frame of another kind, by 546.

## The field and the file

| The line ends with | How the program ended |
|---|---|
| `failed program=exit-<status>` | it ended by itself with that status |
| `failed program=signal-<number>` | that signal ended it, and for signal 9 the link's look had seen the end |
| `failed program=killed` | signal 9 ended it, and the look had seen no end: the link ended it, or something else did in that moment |

`Session::end_by_turn` looks, then kills and waits. The look takes an end alone: a program can have the link trace it, and
its stop then answers `try_wait`. A status of a program that was ending stands, since a kill behind it changes nothing.
The ticket's word for the third was `running`. The lead ruled `killed`: the look can miss an end that is under way.

The peer, outside the unit, writes the words as they are to `<root>/var/tod/agent/errors/<task>`, a new file of mode
0600 in the place of the task's older one. With no words it removes the older one. A start makes `errors` at mode 0700
beside `inputs`, and the launch names the file by `--errors`. The peer opens that directory ahead of the session and
writes by this handle, for the task of its line alone. It writes nothing where the directory is not the `errors` of the
unit's cover or the file is the one of the inputs. Where the write fails behind the create, the peer removes the new file.
No failure here changes the line or the end. The words are a program's text and can repeat the prompt and the bundle.
They enter no line, document, alert, report or prompt, and no file below `sessions`, `work` or `inputs`.

## The limits

- Each session's unit covers `<root>/var/tod/agent` and shows its own session directory alone. That holds for this path
  and not for a second mount of the same files. That none stands is a deployment's precondition: DH-2 to DH-7 show it not.
  Mode 0600 alone keeps out no process of the same user. The unit covers no second root of that user or copy of the root.
- A task has one file at most, and no rule ends it by its age. Each other end leaves an older file where it is, and so
  does a refused removal; behind a failed write that leaves a part of the new one. Else the file is of the task's last
  session that ended with the new frame. The peer writes it ahead of the line, so a peer that is killed can leave no line.
- A unit holds `OOMPolicy=continue` and `MemorySwapMax=0` beside the list of 545. Behind a kill at its memory limit the
  manager stops no other process. Under its own `stop` the link went too, in eight of eight plays. Now a program that
  filled the memory read `signal-9`, and one whose child did read its own `exit-3`, each in three of three with its words
  in the file. Where the kernel takes the link, the line reads `link` with no file, in three of three plays.

## The sentences that end

- 512, the link and its parent: `Cut`, "a header or a body that did not read whole", and `End`, "an end byte that is none
  of the six". For kind 5 the first is `FailedCut`, and `End` is also its end out of the form. 512, the peer: "its error
  stream dropped", "Three threads and two locks." and "The status decides nothing". 513: "The status that the wait for the
  link returns decides nothing". Both hold behind each other whole frame. 512, the front: "A silent program holds the turn
  in a read the same way." One that has failed no longer does. 545: "The list bounds no swap".
- 546: "The link's error stream and the program's stay at the null device." The link's own does. "the program's error
  stream is dropped." And for kind 5 "A frame that is cut reads `link`". 551: "A configured start makes the four directories
  where they are absent", now five, and "the link starts the program, each with the null device", now the client alone.
