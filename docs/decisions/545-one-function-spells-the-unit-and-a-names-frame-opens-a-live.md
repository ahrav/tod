# One function spells the unit and a names frame opens a live session
Area: Sessions

These are the other choices of the ticket of the session's unit. The unit itself, the caller's authentication and the
link's port each have a file of their own.

**One function spells a unit.** `tod_sandbox_unit::unit::Unit::words` goes from a typed description to the argument
vector of the manager's client, whose absolute path is the constant `CLIENT` beside it. Each word is a literal of the
function or a word of the description. The package `tod` calls it for the session's unit and holds no second list. The
crate starts no program: `tod` starts the client.

- The function answers `None` for a description it cannot spell. The manager splits a property's value at white space
  and `:`, reads quotes and backslashes in it and expands `%`. So each path is absolute, is made of ASCII letters,
  digits and `/._-+@`, and holds no empty part, no `.` and no `..`, or no unit starts. A wrapper word or a word of the
  command outside UTF-8 is refused too. The unit's name and its run limit are written as the caller gives them.
- The function also judges how the paths of one description stand to each other, by the table in the file on the
  session's unit. The session's directory and Tod's binary are members of their own, since a rule for a shown path would
  refuse both: the first stands below the cover, and a build's binary can stand below a fixed cover, as
  `/tmp/target/tod` does. A description holds both, and a command of at least one word.
- Of a cover and a bind at one path the manager keeps the bind, so a bind at a covered path would cancel the cover. No
  bind, and neither the covered directory nor the working place, is a fixed cover or a home itself.
- `/usr/bin/env -i` stands ahead of the wrapper words and again ahead of the command. It reads a leading
  `<name>=<value>` as a pair and a leading `-` as an option of its own. So the first wrapper word and the command's first
  word each have the form of a path above, which is absolute and holds no `=`. A description with no wrapper word or no
  command is refused by the same rule.
- The manager expands `$NAME` in a command's words from the unit's environment, and reads `$$` as one `$`. So each `$`
  behind `--` is doubled, and the link reads its words as they were configured.
- The unit's description is its name. With no `--description` the client joins the command's words into one, which
  reaches the manager's log and its unit file, a line end in a word included.

**The client's process.** Its environment is `XDG_RUNTIME_DIR=/run/user/<id>` alone, where `<id>` is the owner of a pipe
that the peer makes, read by `stores::run_user` as elsewhere in the package. The package reads no further name of its
environment. Its standard error is the null device, which `--pipe` hands on to the unit. The image is resolved ahead of
the start, since `/proc/self/exe` would name another program inside the unit. The user's id, the resolver of the
configured paths and the client's path are members of `SessionUnit`, which a case replaces by a value. The peer's own
names come from `Hosting::own_names`, which a case's hosting answers with a value.

**The fourth frame.** One row joins the table of `512-the-link-and-its-parent-speak-three-kinds-of-frame-with-no-v.md`,
and one row gains a second use.

| Direction | Kind byte | Kind | Body | Length in bytes |
|---|---|---|---|---|
| link to parent | 4 | names | the link's user, mount, network and process namespaces, in that order | 1 to `NAMES_MAX` |
| parent to link | 3 | an answer | 0 bytes behind a `names` frame | 0 |

`NAMES_MAX` is 256. A name is the text of one link under `/proc/self/ns`: the kind's word (`user`, `mnt`, `net`, `pid`),
`:[`, a number, `]`, and here one line end. `names::all_differ` reads both texts to that form and compares the numbers.
So `user:[01]` is out of the form, and no spelling makes an equal number read as another.

`read_names` is a reader of its own. The reader of the link's other frames keeps refusing kind 4, so a second `names`
frame, or one behind a call, ends the session as any other frame out of its order does.

**The rows of the peer's loop.** `Hosting` gains `own_names`, whose default is `None`: a hosting under the test variable
expects no `names` frame. A live hosting that kept the default would end each session at its first frame, since that
frame is of kind 4. The table of `513-one-loop-reads-one-frame-at-a-time-and-one-refusal-ends-the.md` gains one state.

| State | Event | What the peer does | Next |
|---|---|---|---|
| `AwaitContext` | the context, a hosting that answers `own_names` | keeps the pending events, reads its own names, starts the link | `AwaitNames` |
| `AwaitNames` | a `names` frame, both texts in their form, all four differ | writes one answer frame of 0 bytes | `Serving` |
| `AwaitNames` | every other event, a failed read of its own names and a failed write of that answer included | ends the link, plain | the exit, no step |

The wait in `AwaitNames` covers the start of the unit. It has no bound of its own, as the loop's other waits: the run's
end from outside ends it.

**The wait at an ending.** In a unit hosting `Hosting::end` waits for the manager's client and not for the link. The
client waits for the unit, so while it lives its exit stands for the unit's end. Where the client left first, for one
behind a signal, the wait returns at once, and the plain ending does not show that the unit ended. A link that reads its
input's end still ends the unit, and the run limit ends it otherwise. The ending behind an end frame also reads the end
of the link's output, which does not rest on the client.

**The sentences this decision narrows.** Each file keeps its bytes.

- `512-the-link-and-its-parent-speak-three-kinds-of-frame-with-no-v.md`, its title: "The link and its parent speak three
  kinds of frame with no version". They speak four.
- The same file: "The frames are private to the package `tod`, and `tod::link` holds a writer and a bounded reader of
  each direction (section 2.3 of the companion of #509)." The direction from the link has two readers, by kind.
- The same file: "**The reader** takes the kinds of its direction alone.", and its table's row "an unknown kind, or a kind
  of the other direction" for `Kind`. `read_names` takes kind 4 alone and `read_link` kinds 1 and 2, so each also answers
  `Kind` for a kind of its own direction that the other one takes.
- The same file: "`tod peer` is to start the link from its own image, so one build writes and reads every frame. A second
  build on either end brings a version byte." A live link starts from the path that the peer's image resolves to. A file
  replaced between that read and the manager's start would be another build. No version byte is added for it: the
  window is one start of a unit, and a frame that the other build reads otherwise ends the session with no step.
- `513-the-word-peer-stands-behind-the-feature-runner-child-in-one.md`: "`main` is that caller in the binary, and builds
  one only where `in_test` holds." `main` now hands a `LinkProcess` and what `in_test` read to `peer::host::run`, which
  starts it only where that is `true`.
- `513-one-loop-reads-one-frame-at-a-time-and-one-refusal-ends-the.md`, row 2: "keeps the pending events, starts the
  link", next `Serving`. A live hosting goes to `AwaitNames`.
- The same file: "The hosting starts the link and waits for its exit." A live hosting starts the manager's client and
  waits for that client's exit. So where the file says "the link is reaped" and that the plain form "waits for the
  exit", a live peer reaps the client.
- The same file: "In `Serving`, `InCall` and `EndTaken` it ends the link, plain, and exits." So it does in `AwaitNames`.
- The same file: "The peer does not read its host in `Serving` and `EndTaken`, so it does not see its input's end while
  it waits on a silent link." Nor does it in `AwaitNames`.

**The feature.** `sandbox-unit` of the package `tod` names the adapter's crate, and `runner-child` names `sandbox-unit`.
It also names `intake-spool` and `destination-file`, since the unit's run limit is the service's constant and the
service compiles under those two. No default feature reaches it.
