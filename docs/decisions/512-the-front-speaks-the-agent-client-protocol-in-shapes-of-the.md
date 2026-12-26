# The front speaks the Agent Client Protocol in shapes of the workspace
Area: Sessions

The front is the host's side of the Agent Client Protocol: `tod::link::acp::turn` runs one prompt with a wrapped agent
program over two streams and answers how the turn ended. The managed front of a deployment, which
`218-a-managed-front-names-the-caller-and-the-gate-authenticates.md` describes, is another thing of the same name. The
message shapes of this front and its line loop are written in the workspace, and no crate of the protocol joins a
manifest (KTD12 and KTD20 of #509).

**The session is one prompt.** The front writes three requests under the ids 0, 1 and 2, one open at a time:
`initialize` with protocol version 1 and no file system and no terminal capability, `session/new` with the working place
as `cwd` and no MCP server, and `session/prompt` with the prompt as one text block. The outgoing lines are fixed text,
and `serde_json` escapes each variable text. An incoming line is parsed as one JSON value and read by its members. Of
the lines that parse (point 4 below), the front drops every notification in every phase and every response under an id
that is not open. It answers every request, a permission request from its options and every other with the error
`-32601`, and fails the turn on a line that is no message of the protocol. The turn's end is one of six values: failed,
or one of the protocol's five stop reasons.

**The answer to a permission request.** An options list is readable where it is an array and every entry holds a text
`optionId` and a text `kind`. From a readable list the front selects the first option of the kind `reject_once`, and
where none has that kind the first of the kind `reject_always`; so a `reject_once` wins over a `reject_always` that
stands ahead of it. A readable list with neither kind, an empty one included, is answered with the outcome `cancelled`,
which cancels the request and not the turn. Params with no readable list are answered with the error `-32602`, and one
unreadable entry makes the whole list unreadable.

**How a line is sorted.** A line with a text `method` and an `id` is a request, whatever else it holds: one with a
`result` beside them is answered and ends nothing. A response's id is compared as a number, so the text `"2"` is
another id than the open 2. The front does not read the member `jsonrpc`.

**What fails a turn.** A working place that is no absolute UTF-8 path, ahead of the first line. A failed read or write,
a failed flush among them. The end of the program's output ahead of the prompt's response, inside a line too. A line
longer than `LINE_MAX`. A line that is no message: no JSON, no object, neither `method` nor `id`, a `method` that is no
text, or a request whose id is neither a text nor a whole number in the range of a signed 64-bit integer. And a
response to the open request that holds an `error`, one of `null` included, or no `result`; for `initialize` a
`protocolVersion` that is absent or is not the whole number 1, such as a text or 1.0; no text `sessionId`; or no
`stopReason` of the five. An id of `null` reads as absent.

**The turn sets no timer.** It writes each line on the thread that reads the program's lines, so it reads nothing while
a write waits for room. Where a program has filled its own output and reads no input until that drains, and the front's
line is longer than the room left in the program's input, each side waits in a write. A program that keeps reading its
input while it writes does not meet this. The wait covers each line of the front: an answer, `session/new` and
`session/prompt`. A silent program holds the turn in a read the same way. The caller ends such a turn from outside, by
ending the program or its streams.

**Why no crate.** The need is 197 lines of code: the three files under `crates/tod/src/link/acp`, without comments,
blank lines and unit tests. The schema crate `agent-client-protocol-schema`, as a plain
dependency of `tod`, asks the shared JSON parser for features that change its key order and that a landed guard of the
eval rig refuses. Behind a feature it would add a second feature set of that parser, on which the workspace's whole test
run is never made. Every update is dropped unread, so what the crate's parse of an update gives has no reader.

**The sentences this decision meets.**

- A ruling of 15 December 2026, which stands in no landed file, says that the front "uses the schema's types alone, with
  the line loop written in the workspace under a stated bound, and no runtime enters". This file is its first record in
  the repository, and it changes the first clause: the types are the workspace's too. The line loop, its bound
  (`LINE_MAX`, 1,048,576 bytes with the line feed excluded) and the absent runtime stand as ruled.
- `83-the-protocol-crate-for-an-existing-agent-stays-deferred.md` ends with "A front for the crate arrives with a real
  agent, behind its own check of the crate at that time." That entry keeps its sense: the program of this increment is
  scripted, and this front is no front for the crate.

**Where the bytes come from.** The case `one_turn_writes_the_three_requests_and_the_five_answers_byte_for_byte` is the
record of the protocol's forms. Its eight lines are printed in #509 under KTD12. They were taken once, outside the
repository, from a build of the front on the types of the schema crate at 1.26.1. The protocol's pages print their
examples over several lines, so they give member names and no bytes.

**What the shapes give up against the crate's types.**

1. A permission request is judged by its options list alone.
2. An update is dropped unread, so no update's shape is exercised.
3. A working place that is no UTF-8 fails the turn. A relative or empty one fails it too, since the protocol says of
   `cwd` that it "MUST be an absolute path". The companion of #509 does not list that second failure; it is added here.
   The front reads the path's text alone, so whether the directory exists is the caller's to know.
4. The whole line is parsed as one JSON value ahead of its sort. So any line fails the turn where it holds an unpaired
   surrogate escape (`\ud83d` alone), a number outside the range of 64-bit floats, or 128 nested containers, the
   message's own object counted as the first (127 pass). This holds for content that the front never reads: the params
   of a notification or of a request, a response under an id that is not open, and the members of the awaited response
   that the front does not name.

The first ticket that reads an update by its kind, or a second front, brings the crate back to the table.

**Five notes.**

- The member `version` of the `initialize` line is the package's, so a version change turns no case red. Every other
  byte of that line is the crate's literal.
- The line reader takes at most `LINE_MAX` + 1 bytes of a line from the buffered reader it is given, so it holds the
  bound and one byte for a moment ahead of a refusal.
- The parsed value of a line is bounded by `LINE_MAX` and the parser's depth, by which a line of 128 nested containers
  fails (point 4). It can take many times the line's bytes, and it stands while the line's answer is written. One
  observation: a line of 1,048,369 bytes, whose params list 1,672 chains of 125 nested objects with one empty-named
  member each, took 132,154,181 bytes, 126 times its own. Counted are the bytes that the parser asked of the allocator
  for the value alone, on aarch64 with `serde_json` 1.0.157 and its feature `alloc`. It is the greatest of seven
  shapes compared, and no bound.
- The parser reads the integer `-0` as a float, and gives `-0.0` the same value. The front therefore writes a bare `-0`
  outside a string as ` 0` ahead of the parse. An id written `-0` is the whole number 0: a request under it is answered
  under the id `0`, and a response under it answers `initialize`. An id written `-0.0` or `-0e0` stays no whole number.
- When the front was built outside the repository, the test targets `serve` and `features` alone ran over its files. A
  landed source check of any other target is first judged by this ticket's own checks.

**What is exercised of the build plan's sentence on this protocol.** The sentence asks a sandboxed local runner to
"Exercise streamed updates, permission requests, cancellation and capability-checked resume." Two of the four are
exercised, against a scripted program: updates, parsed whole, sorted by `method` and `id` and dropped, and permission
requests, with one case each of a selected option, the outcome `cancelled` and the error `-32602`. Cancellation and resume wait for a placed program. The front sends `session/new` whatever a program
advertises and writes no cancel notice.

**The rule on the binary's commands.** `220-load-concurrent-is-the-binary-s-first-command-that-steps-a-w.md` states it:
"No command of the binary calls `descriptors::child_runner` or builds a `ChildRunner`, which holds #72's rule S12 for
the binary's commands (R11 of issue #209)". It holds with the word `link`, which this ticket's second part adds to every
build. `tod link` starts the program that its words name, with its caller's own authority, and builds no runner. A
session is started by `tod peer` alone, a later ticket's word that a default build refuses. `tod link` itself binds
nothing and starts nothing without the test variable.
