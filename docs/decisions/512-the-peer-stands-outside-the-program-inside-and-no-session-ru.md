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

**The prompt.** It is the file `prompt.md` in the session directory, the first word behind `link`; the working place,
the second, is where `result.json` is written. The parent writes the prompt ahead of the start. The link reads it once,
whole, as UTF-8 text, behind the test variable and ahead of the bind, and the program receives the text in
`session/prompt`. The open is a plain one and can block, on a FIFO at that path for one, and the read has no bound: the
file is host code's, and its writer, the launch of the later ticket, is to judge its length (section 2.10 of the
companion of #509). A file that does not read so is a failure ahead of the turn, with its fixed line and no frame.

**The program's process id.** The link signals its program by the process id that the standard library's handle holds.
A caller can hand down an ignored SIGCHLD, under which the system frees that id at the program's exit. So behind the
test variable and just ahead of the start the link restores the default action, by
`tod_host_os::sigchld::restore_default`. An exited program then stays a zombie and keeps its id until the link's own
wait, so each kill of the link reaches this program alone. Where the call fails, no program starts, and the program's
fixed line is written. The program inherits the default action.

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
program's handle across a kill. Behind a sent kill, or a refused one of a program that has ended, F takes the handle
out, leaves the lock and then waits, so S is not held by a killed program that the system does not yet hand to the
wait, one that a tracer holds for one. F's own wait has no bound. S takes the handle's lock alone, so a blocked write
of F or A cannot hold it. An answer frame passes to A through a place for one frame, behind a mark that A sets under
the output's lock ahead of the call frame's first byte; the peer's answer follows its read of that frame, so S finds
the mark set. The link writes its frames to an unbuffered copy of its standard output's descriptor, with close-on-exec
set, so an exit writes no part of a frame.

**What the mark does not see.** The mark names no call and no frame holds a call's number, so the pairing of an answer
with its call rests on the peer's one answer for each call frame. A second answer to one call ends the link only where
S reads it while no call is marked; where the next call is marked by then, that call takes it. With one answer for
each call, the late answer to a client that left is taken by that client's own exchange and reaches no later
connection.

**The two ends.** Each ends the process and joins no thread.

- *By the turn (F).* It takes the output's lock and holds it to the exit, closes the program's input, kills the program,
  releases the handle's lock before waiting, reads the result file behind a confirmed stop reason alone, writes the end frame and
  exits. No call frame follows
  the end frame. An error that `http::serve` returns ends the link in the same steps on A, as a failed turn; the
  program's input is F's there and closes with the process. Among these are a failed accept, a failed write of a call
  frame, a read of an admitted body that fails or ends short of the stated length, or a start of S that fails. A head
  that does not read is a 400, and a failed write of an answer to the program is passed over; the listener goes on
  behind both. A start of A that fails ends the link in the same steps on F. No case forces a failed start of A or S.
- *By the turn, where the program may not be killed.* A refused kill preserves the stop reason only when the status
  check returns the child's exit status. A running child or an error from that check makes the turn failed without a
  blocking wait. A failed wait after a successful kill also makes the turn failed. In each failure case the link reads
  no result file. The link signals the program itself and none of its descendants.
- *From outside (S).* The input's end, a frame out of its form, or an answer with no call outstanding tries to kill the
  program and exits, with no wait for the program and no frame. It does not judge the kill: where the system refuses
  it, the status and the output are the same, and the program can run on. Where F has taken the handle out, its kill
  succeeded or the status check confirmed exit. S keeps the handle's lock to the exit. A kill ends F's read too, and F then waits at
  that lock, so no end frame "failed" follows an end from outside.

**The exit status.** 0 where the link wrote an end frame, the failed status 1 at every other end of its run, and the
usage status 2 for a line that does not parse. The status decides nothing: the peer waits for the exit and reads none.
The peer supplies a pipe of fixed capacity, with the link as its only writer. F writes the end frame except for its
last byte and waits for write space without the handle's lock. S can still terminate the process during that wait.
Once the pipe has space, F takes the handle's lock, writes the last byte and holds both locks through exit. A peer
that closes input after receiving the complete frame therefore sees status 0. Output redirected to a non-pipe uses
the ordinary frame writer and does not provide this ordering. A failure ahead of the turn writes one fixed line (the prompt did not read, the
listener did not bind, the program did not start) and no frame. The last line also stands for a failed copy of the
link's output descriptor, which the link makes just ahead of that start.

**Rules that no doc comment holds.** The comment check refused the wordings of these docs, so they stand here:

- `cli::line` returns `LINK_USAGE` for a line of the word `link` out of its form.
- `link::run::run` returns an `Unstarted` where no session started. Once the program has started it does not return: it
  ends the calling process.
- In `tod::link`, the front, `TurnEnd` and the frame functions compile under no feature. `http` and `run` compile where
  `intake-spool`, `host-os`, `destination-file` and `listener-https` are all on.

**The sentences this decision narrows.** Two stand in `381-a-command-on-a-held-root-goes-through-the-named-front.md`,
one in `491-tod-replace-spool-replaces-a-drained-spool-on-a-stopped-root.md` and three in
`427-the-status-1-line-is-written-on-the-calling-thread-to-a-pipe.md`. The three files keep their bytes. The sentences
of 381 and 491 come first:

- "`main` reads four names, `TMPDIR` for the load and the drill, and `TOD_FRONT_FOR`, `TOD_FRONT` and `TOD_FRONT_REGION`
  for a command on a held root alone." Narrowed: `main` also reads the name `TOD_SESSION_TEST_NO_UNIT`, for the words of
  a session.
- "the closed list holds four reads in `src/main.rs`, that read and then `std::env::var_os("TOD_FRONT_FOR")`,
  `std::env::var_os("TOD_FRONT")` and `std::env::var_os("TOD_FRONT_REGION")`, each found once." Narrowed: the list also
  holds the read `std::env::var_os("TOD_SESSION_TEST_NO_UNIT")` in `src/main.rs`, found once.
- "so four library files of the workspace hold `unsafe`, three of them modules of the host adapter." Narrowed: five, and
  four of them modules of the host adapter. `crates/tod-host-os/src/sigchld.rs` holds one block, the call of
  `libc::signal`, under its own `#[allow(unsafe_code)]` and a `SAFETY` comment. No manifest changes for it, and the
  source of the crate `tod` still holds no unsafe code.

A second `unsafe` block enters `tod-host-os` beside that one: the call of `libc::poll` in `wait_writable` of
`crates/tod-host-os/src/nowait.rs`, under the module's own `#[allow(unsafe_code)]` and a `SAFETY` comment. The link
waits there, with no bound, until the peer's pipe takes a byte, so that F writes the last byte of the end frame under
the handle's lock with no wait there. The call is sound for the reason its `SAFETY` comment gives: "`event` is one
writable pollfd and `fd` keeps its descriptor open throughout the call." Ahead of this decision the crate's sources
held six `unsafe` blocks: four in `cache.rs`, one in `exchange.rs` and one in `nowait.rs`. They now hold eight: four in
`cache.rs`, one in `exchange.rs`, two in `nowait.rs` and one in `sigchld.rs`. No manifest changes for the second block
either. It narrows these three sentences of `427-the-status-1-line-is-written-on-the-calling-thread-to-a-pipe.md`:

- "`crates/tod-host-os/src/nowait.rs` holds two public functions." Narrowed: three, `send`, `open_flag` and
  `wait_writable`. The third stands on every Unix system and on no other.
- "The module `nowait` stands beside `cache`, each under its own `#[allow(unsafe_code)]`, and holds one unsafe block,
  the call of `libc::send`, under a `SAFETY` comment." Narrowed: two blocks, the call of `libc::send` and the call of
  `libc::poll`, each under a `SAFETY` comment.
- "`crates/tod-host-os/src/nowait.rs` holds `unsafe` too, one block, the third library file of the workspace that does."
  Narrowed: two blocks. The file is one of the five library files counted above.

**A precondition of the host.** The link opens no descriptor with close-on-exec clear, so the program holds its three
standard streams and what the host's own process passed on. That the host passes on none is the precondition of
`84-the-child-process-runner-is-built-behind-a-descriptor-check.md` ("the host holds no descriptor above 2 with
close-on-exec clear"), which the ticket that wires the runner into the service holds through
`descriptors::child_runner`. The test shell lists its open descriptor numbers before it copies standard output to
descriptor 9 for the protocol and redirects standard output to standard error. The case checks that the list contains
0, 1 and 2 and that every other number, including 9 if present, was inherited by the test. It separately checks the
scripted program's descriptor targets after redirection.

**Three preconditions of the cases.** They bind the host of a test run and not the link. The cases of a refused kill
set `PR_SET_NO_NEW_PRIVS` and install a seccomp filter that answers EPERM to the system call `kill`, so they need a
kernel that takes such a filter from a process with no privilege. A host that refuses it fails them with a line that
names the filter. They run on aarch64, arm, riscv64, x86 and x86_64 and show as ignored elsewhere. The case of a killed
program that a tracer holds needs `PTRACE_SEIZE` on a process of the same user that permits it by `PR_SET_PTRACER`,
which a host whose Yama level is 2 or 3 refuses. The case of a pair's name and the program's path runs `/bin/cp`.

**The limits.** No sandbox unit stands. The program runs as the host's user, reads that user's files and reaches any
network address. Nothing ends a descendant of the program, a program whose link was killed, or one that its link may
not kill. That no configured pair
holds a credential is stated and not checked: the words of a process are readable by every local user, so no pair
names a key. An end from outside has two limits of its own:

- Where the link's input closes while the link waits for a traced program behind its kill, the link exits with status 1
  and writes no end frame. The killed program is left to whoever inherits it; the link does not reap it.
- Where the input closes behind the end frame less its last byte, and ahead of F's hold on the handle's lock for that
  byte, a reader of the peer's pipe gets the frame less its last byte, with status 1.

The order of the last byte and the exit holds where the output is a FIFO alone.
