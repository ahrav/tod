# A set of cases is varied on four axes for its keeper alone
Area: Eval rig

Ticket 848, an addition to the eval and replay rig (#212), adds `crates/tod-sim/src/eval/vary.rs` and the word
`tod-sim vary`. It turns a directory of recorded cases into another one with the same failures, so that a score which
rests on the form of a set shows itself. `228-a-recorded-case-is-one-json-file-at-v-1.md` gives a case's file, and
`511-a-case-set-is-bounded-at-its-admission.md` the bounds of a set: both hold for what goes in and for what comes out.

**The form.** One file `<id>.json` a case: the seven members of `v` 1, and the keeper's `part` and `finding`, each a text.
Every case but a `quiet` one names its finding; a `quiet` one that names one is no sighting of it. No member stands twice.
A scope is one `part` with one `project`, and the cases arrive in the order of their ids. The first input is the case's
own event, and the later ones are exactly the events of the earlier cases of its scope with its build, seed and invariant.
An event that is no bundle has no such triple, so its case has one input. A case holds at most 16 inputs and 2^22 bytes of
them, the room of 16 events of 256 KiB. A directory out of this form is refused, since a guess would be a label of its own.

**What an axis may not touch.** `names` moves the envelope's `id`, each build and each directory ahead of `crates/`, and
nothing else: an invariant, a function, a seed, a key and a number are what a reader of the failure goes by, and the binary
is the address of the program. `detail` adds lines of the report's own tail, from its last line `words:` on, so the
failure's block keeps its lines and their places. `order` and `pauses` change no event. The values are cut out of an
event's bytes and put back at their places, so every other byte stays, white space and unknown members among them.

**Where the results stand.** The new root has mode 0700. `cases` holds the labels, `order.json` the pauses, `map.json` the
old ids, and `kept.json` the changed cases of each axis or the cause of a refusal. All four are the keeper's. Both streams
stay empty and the status is 0 or 2, since a count or a cause on a stream would tell of a held-back set. Two refusals
leave no root: a line with no two paths, where a text that opens with `-` is none, or with an argument that is no Unicode
text; and a root that could not be made.

**The proof.** Ahead of its first file the word reads its result by the reader of the old directory. It then puts each
changed value back into each new event and compares the bytes with the old event's.

**The limits.** Each names the promise that it touches.

- An axis varies what a case looks like. Whether a real project's failures look so, it does not say. It touches none.
- The names that the source fixes stay, so a program that learned an invariant's name by heart is not found out by this.
  It touches none: the ticket keeps those names.
- The source and the binary that a case names stand elsewhere, under the hash of the binary, and keep the old build's name
  where they hold one. So does an artifact's locator. It touches none: the ticket moves two places of a build alone.
- The events go one behind the other, and a burst is no part of this. It touches none.
- A shortened build in a print stays, and so does a host's path that does not lead to `crates/`. It touches none: the
  ticket moves a build that stands as a whole word, and the directory ahead of `crates/`.
- `names` refuses a directory with a build that can be a number or a name of a print: one of fewer than 7 bytes, or one
  with no digit or no letter. It also refuses one where the text ahead of `crates/` does not open with `/`, such as the end
  of a directory with a space in its name. Both refusals keep the promise "Nothing else changes" and "every number".
- A process that the system ends, such as one with no memory left, can print the runtime's own line and has another
  status. This does not keep "The word prints nothing on either stream" and "its status is 0 or the landed `REFUSED`".
