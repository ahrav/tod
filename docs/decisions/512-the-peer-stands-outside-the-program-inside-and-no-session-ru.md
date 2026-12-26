# The peer stands outside, the program inside, and no session runs outside a test
Area: Sessions

A session is one run of three processes for one task. `tod peer` stands on the host's side as the child of the
child-process runner and holds the run's pipe. `tod link` stands beside the wrapped agent program: it starts the
program, runs one prompt with it and takes its provider requests. The program is the third (KTD13 of #509). The word
`link` is built here. The word `peer` is a later ticket's, which builds its half of this decision and adds no file for
it.

**The trust line.** The peer is host code. The link and the program stand on the far side: the link has the program's
authority, so every frame of the link is the program's word. The link therefore holds no guard. Every guard is the
peer's or the kernel's. The peer hosts the link from its own image, with an environment of one pair, two fresh pipes and
its error stream dropped. The hosting is a parameter of the peer's loop, so a case plays the link over pipes.

**What the program is given.** The link starts it with a cleared environment that holds the configured pairs alone, the
working place as its working directory, two fresh pipes as its standard input and output, and its error stream dropped.
`{port}` in a pair's value or in a word reads as the listener's port in decimal digits; a pair's name and the program's
path stay as written. The program is an absolute path, so no name is searched on a path. Each pair and each word behind
the two directories is UTF-8 text, a name is not empty, and a line out of that form reads the word's own usage text,
`LINK_USAGE`, as an error of `cli::line`. The two directories keep their bytes. A working place that is relative or not
UTF-8 text parses, and the program starts there; the front then fails the turn ahead of its first line.

**No session runs outside a test.** `TOD_SESSION_TEST_NO_UNIT` is on for the value `1` and off for every other value
and where it is absent. `main` reads it once, on one line, and hands the word's run whether it holds `1`. The read
stands in the arm of `link`, and the ticket of `peer` moves it ahead of both arms. Without it `tod link` writes
`tod link: no session runs outside a test` to its standard error and exits with the failed status, ahead of every other
act: it reads no file, binds nothing and starts nothing. The variable is a switch and no credential. It authenticates
no caller, and a process that can start `tod link` can set it. Under it alone the peer hosts a link, and it hands the
link the variable as the one pair of its environment. The link hands the program the configured pairs alone, so the
variable stops at the link.

**Three threads and two locks.** F runs the prompt on the program's lines. A serves the listener, one connection at a
time. S reads the peer's answer frames. One lock covers the link's output for a whole frame. The other covers the
program's handle across its kill and its wait. S takes the handle's lock alone, so a blocked write of F or A cannot
hold it. An answer frame passes to A through a place for one frame, behind a mark that A sets under the output's lock
ahead of the call frame's first byte; the peer's answer follows its read of that frame, so S finds the mark set. The
link writes its frames to an unbuffered copy of its standard output's descriptor, with close-on-exec set, so an exit
writes no part of a frame.

**What the mark does not see.** The mark names no call and no frame holds a call's number, so the pairing of an answer
with its call rests on the peer's one answer for each call frame. A second answer to one call ends the link only where
S reads it while no call is marked; where the next call is marked by then, that call takes it. With one answer for
each call, the late answer to a client that left is taken by that client's own exchange and reaches no later
connection.

**The two ends.** Each ends the process and joins no thread.

- *By the turn (F).* It takes the output's lock and holds it to the exit, closes the program's input, kills the program,
  waits for it, reads the result file behind a stop reason alone, writes the end frame and exits. No call frame follows
  the end frame. An error that `http::serve` returns ends the link in the same steps on A, as a failed turn; the
  program's input is F's there and closes with the process. Among these are a failed accept, a failed write of a call
  frame, a read of an admitted body that fails or ends short of the stated length, or a start of S that fails. A head
  that does not read is a 400, and a failed write of an answer to the program is passed over; the listener goes on
  behind both. A start of A that fails ends the link in the same steps on F. No case forces a failed start of A or S.
- *By the turn, where the program may not be killed.* Where the kill is refused and the program's status still reads as
  running, the turn's end is failed: the link does not wait, reads no result file, writes the end frame and exits, and
  the program runs on. A wait that finds no child, as under an inherited ignored SIGCHLD, is no such case: the program
  has ended, and its stop reason and document stand. The link ends the program itself and none of its descendants.
- *From outside (S).* The input's end, a frame out of its form, or an answer with no call outstanding kills the program
  and exits, with no wait for the program and no frame. S keeps the handle's lock from its kill to the exit. The kill
  ends F's read too, and F then waits at that lock, so no end frame "failed" follows an end from outside.

**The exit status.** 0 where the link wrote an end frame, the failed status 1 at every other end of its run, and the
usage status 2 for a line that does not parse. The status decides nothing: the peer waits for the exit and reads none.
Where the peer closes the link's input behind the end frame, S can reach its exit in the moment between F's write and
F's exit, and the status is then 1. A failure ahead of the turn writes one fixed line (the prompt did not read, the
listener did not bind, the program did not start) and no frame. The last line also stands for a failed copy of the
link's output descriptor, which the link makes just ahead of that start.

**Rules that no doc comment holds.** The comment check refused the wordings of these docs, so they stand here:

- `cli::line` returns `LINK_USAGE` for a line of the word `link` out of its form.
- `link::run::run` returns an `Unstarted` where no session started. Once the program has started it does not return: it
  ends the calling process.
- In `tod::link`, the front, `TurnEnd` and the frame functions compile under no feature. `http` and `run` compile where
  `intake-spool`, `host-os`, `destination-file` and `listener-https` are all on.

**The sentences this decision narrows.** Both stand in `381-a-command-on-a-held-root-goes-through-the-named-front.md`,
which keeps its bytes.

- "`main` reads four names, `TMPDIR` for the load and the drill, and `TOD_FRONT_FOR`, `TOD_FRONT` and `TOD_FRONT_REGION`
  for a command on a held root alone." Narrowed: `main` also reads the name `TOD_SESSION_TEST_NO_UNIT`, for the words of
  a session.
- "the closed list holds four reads in `src/main.rs`, that read and then `std::env::var_os("TOD_FRONT_FOR")`,
  `std::env::var_os("TOD_FRONT")` and `std::env::var_os("TOD_FRONT_REGION")`, each found once." Narrowed: the list also
  holds the read `std::env::var_os("TOD_SESSION_TEST_NO_UNIT")` in `src/main.rs`, found once.

**A precondition of the host.** The link opens no descriptor with close-on-exec clear, so the program holds its three
standard streams and what the host's own process passed on. That the host passes on none is the precondition of
`84-the-child-process-runner-is-built-behind-a-descriptor-check.md` ("the host holds no descriptor above 2 with
close-on-exec clear"), which the ticket that wires the runner into the service holds through
`descriptors::child_runner`. The scripted program of the cases takes its protocol's stream at descriptor 9: the
listener has the number 3 in the link, and a shell redirection onto 3 would replace a listener that reached the
program before the program lists its descriptors. The redirection onto 9 hides a leak at 9 in the same way. The
listener and the output's copy take the first two free numbers above 2, so on a host that passes on descriptors 3 to 7,
or 3 to 8, the case does not see that one of them reached the program.

**The limits.** No sandbox unit stands. The program runs as the host's user, reads that user's files and reaches any
network address. Nothing ends a descendant of the program, or a program whose link was killed. That no configured pair
holds a credential is stated and not checked: the words of a process are readable by every local user, so no pair
names a key.
