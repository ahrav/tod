# A session's result is one document, read inside and checked outside
Area: Sessions

A wrapped agent program writes `result.json` into its working place, ahead of its answer to the prompt. `tod link` reads
it once and hands its bytes to the parent in the end frame, and the parent checks them (KTD16 of #509). This file holds
the whole decision. The read is built here; the check is built with `tod peer`, a later ticket's word.

**The read, inside.** Behind the prompt's response the link kills the program and waits for it. It then reads the file
with `tod::link::run::result` where the end that it is to write is a stop reason. It reads because it has the
program's authority, and the parent opens no path under the working place. Behind a failed turn it reads nothing. Where
the kill fails, only a status check that returns the child's exit status permits the stop reason to stand. A failed
status check or wait makes the turn failed and the link reads no document. The decision on the peer and the program
states that end.

- The file is opened read-only with the package's no-follow and no-block open flags, `SINK_FLAGS` of the service's
  set-up module, which this change makes visible to the crate. A symbolic link does not open, and a FIFO with no
  writer does not block. A target whose flags the package does not know hands no document.
- The opened file is judged, and not its path: a regular file of 1 to `DOCUMENT_MAX` bytes.
- The read goes through `DOCUMENT_MAX` and one byte more, and a count outside 1 to `DOCUMENT_MAX` hands no document. A
  file that grew past `DOCUMENT_MAX` behind the judgment is so refused and never cut. The landed `last_word` of the
  service's health module is the pattern of the open and of the judgment alone, since it cuts at its bound.

Every other case hands no document: an absent file, an empty one, a longer one, a directory, a FIFO, a link. The end
frame then holds the turn's end alone. The link's judgment is no guard, since the link's word is the program's. The
guard of the document's bound is the parent's frame reader.

**The check, outside.** The form is `{"act":"quiet"}`, with or without JSON white space around and inside it. The
refusals are judged in this order:

| Refusal | When |
|---|---|
| `Turn` | the turn's end is not `end_turn` |
| `Form` | the bytes are not UTF-8, not one JSON object, not exactly the member `act`, hold a member twice, or hold an `act` that is no text |
| `Act` | the act is another word than `quiet`, compared with regard to case |

The check takes an object alone: it judges the first byte behind white space as `{` ahead of a derived reader that
denies unknown members, since a derived reader alone would take a list by position. A session with no valid document
commits no step.

**What the check judges.** It judges form and nothing of whether ending the task was right. The act `quiet` turns the
task `Done` and the pending events of the parent's wake context handled. It sends no effect, registers no wait and
touches no other task, and the document names none. A program that cannot judge writes no valid document, and its task
is granted again at the restart bound's pace.

**The limit.** The document is the word of whatever wrote `result.json`. Until the sandbox unit stands, that can be any
process of the host's user, a descendant of an ended program among them.

**A precondition of the start.** The working place holds no `result.json` when `tod link` starts. The link neither
looks for one nor removes one, so where its end frame holds a stop reason it hands over a file that stood there before
the program started and that passes the judgment above.
The launch of the later ticket makes the place new for each session (R15 of #509), and a test that starts the link
itself owes the same. A new place keeps an earlier session's file out. It does not show who wrote a later one.
