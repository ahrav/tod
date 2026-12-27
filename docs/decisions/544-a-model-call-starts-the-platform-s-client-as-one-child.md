# A model call starts the platform's client as one child
Area: Model access adapter

Ticket 544. `crates/tod-model-cli/src/child.rs` holds `ChildClient`, the one implementation of the crate's seam
`Client` that starts a process. It starts the platform's command-line client once for each attempt.

**What this ends.** `543-tod-model-cli-joins-the-workspace-fourteen-crates.md` says: "The crate starts no process and
reads no environment variable, no file and no credential." The crate now starts a process, in `ChildClient` alone. The
rest of that sentence stands. `543-an-answer-costs-at-most-its-quote-and-each-ending-has-a-clas.md` says: "`Killed` is
every ending of a started client that gave no exit status". An attempt whose output pipe outlives its deadline, or whose
body was not written whole, now also ends `Killed`, where the client's status may have been read.

**Four given values.** `path` is the client's file, `home` the client's home, `deadline_ms` the milliseconds of one
attempt and `clock` a `Clock` of the core. The adapter reads the path from no environment variable, no configuration
file and no search path. A relative path or a relative home starts nothing and ends `NotStarted`. The caller hands a
constant path, and it makes the home and judges it.

**The deadline's value is the caller's.** No call of an adapter may outlast the kernel's bound on one call's time. Issue
528 adds that bound, with 60,000 ms as its working figure, and has not landed. This crate fixes no deadline. The ticket
that constructs the adapter holds the deadline under the bound by the room that "The wait" names.

**The child's arguments,** in order: `bedrock-runtime invoke-model --body fileb:///dev/stdin --content-type
application/json --accept application/json --output off --no-cli-pager --cli-error-format json --cli-read-timeout 0
--region <region> --model-id <model> /dev/stdout`.

- The region is the one the adapter chose, and the model is the request's `model`. No byte of the body stands in an
  argument.
- `--cli-read-timeout 0` turns the client's own read timeout off, so the deadline is the one bound on the wait for an
  answer. The client keeps its own connect timeout, 60 seconds by default.
- The command's priced options, `--service-tier` and `--performance-config-latency` among them, are never passed.

**A model or a region outside its form is refused.** The client reads some values otherwise than as a name. Read with
version 2.38.0:

- A value that opens with `file://` or `fileb://` is the content of the file it names. On loopback the client sent a
  file's content as the `--model-id`.
- A word that opens with `-` is an option. With `--version` as the model the client printed its version, ended with
  status 0 and sent nothing.
- `fips-` and `-fips` leave a region's name by the client's source, and the call goes to the base region. So two names
  of one region would have two budgets.
- An empty region gives an invalid endpoint, and the client sends nothing.

Two functions of `child.rs` judge the two values:

- `fits_region`: 1 to 63 bytes, each a lowercase ASCII letter, a digit or a hyphen, no hyphen at either end, and neither
  `fips-` nor `-fips` at any place.
- `fits_model`: not empty, no `-` at its start, and no `://` at any place. A name with dots, colons, slashes and
  hyphens, such as an inference profile's or a resource's, passes.

They stand in two places. `ModelCli` judges the request's model and then every given region, ahead of the budget. Where
one fails, `forward` and `call` answer `Invalid`, the budget records nothing, no child starts and the correlation id
stays spent. So a region of a wrong form refuses each call, whatever the list's order and the window's records.
`ChildClient` judges the region and the model of its attempt, and where one fails it starts nothing and ends
`NotStarted`.

A region of the right form can still be no region of the service. The body's word `fileb:///dev/stdin` is the adapter's
own literal, and neither function judges it.

**The child's environment** is cleared and then holds eight pairs. Seven are those of
`218-the-reader-of-referenced-values-is-a-child-of-the-platform-s.md` for the same client: `AWS_CONFIG_FILE`,
`AWS_SHARED_CREDENTIALS_FILE` and `BOTO_CONFIG` at `/dev/null`, `AWS_METADATA_SERVICE_NUM_ATTEMPTS`,
`AWS_METADATA_SERVICE_TIMEOUT` and `AWS_MAX_ATTEMPTS` at `1`, and `AWS_CLI_SESSION_ID_DISABLED` at `true`. The eighth is
`HOME` at the home, which is also the working directory.

**One attempt and no pager.** The class table of `543-an-answer-costs-at-most-its-quote-and-each-ending-has-a-clas.md`
charges zero for the statuses 252 and 253 and for ten codes at status 254. That is safe where no such ending can
follow an attempt that the service billed. `AWS_MAX_ATTEMPTS=1` keeps the client to one attempt: the client's page of
configuration variables counts the first attempt in that number and gives 3 as its default. `--no-cli-pager` keeps a
pager from standing between the client and the pipe. The cleared environment holds neither `AWS_PAGER` nor `PAGER`. One
case reads the child's start for each of the two settings.

**The three streams** are pipes. The body goes to standard input unchanged, and the pipe is then closed. Three threads
serve the pipes, so a child that writes before it reads blocks nothing.

**The wait.** The clock is read once ahead of the start. The child and then the clock are read every millisecond. An
attempt ends with the child's status once the child has exited, the body's write has ended and both output pipes have
ended. Where the clock reads the deadline or more past the first reading, the attempt ends `Killed`. So does a child
that a signal ended, a failed write of the body, a failed read of standard output, a failed wait, and a thread that
could not start. The adapter's table reads `Killed` as `Unknown`, which charges the hold. On every way out, a panic of
the clock among them, the child's state is read, the child is killed where it still runs, and its exit is then polled
every millisecond, at most 1,000 times. Behind a refused kill nothing is polled. So an attempt can outlast its deadline
by the start and by the reap, and the ticket that constructs the adapter leaves room for both under the kernel's bound.
The reap's bound counts polls: it is about one second on an idle host and longer on a loaded one. No case observes that
bound.

**The kill follows a reading of the child's state.** Where the wait failed because the system holds no such child, the
reading fails again and no signal goes out. No case observes that, nor the return behind a refused kill: a case would
have to count the signals or refuse one, which takes a new seam. A trace of the system calls under an ignored `SIGCHLD`
read it once: no kill behind the failed wait. Two cases observe that a child that still runs is killed, at the deadline
and behind a panic of the clock.

**A client that does not take the body whole gives no answer.** Where it closes its standard input ahead of the body's
end, the write fails, and the attempt reads `Unknown` whatever the client printed and whatever its status, 252 to 254
among them. A body that fits the pipe's buffer is written whole also where the client reads none of it, so the write
does not show that.

**The bytes held.** Of standard output at most 1,048,578 bytes are held: the answer's bound of ticket 543 and the one
byte that shows a longer answer. Of standard error at most 16,385 are held: 16,384, a working figure for one structured
error until a host run records the longest, and the one byte that shows a longer text. Bytes past a bound are read and
dropped, so a full pipe never blocks a child. Both figures are lengths of one attempt. The buffer behind a length grows
by doubling, so its capacity can be about twice as large, and attempts that overlap each hold their own.

**No credential passes through the adapter.** The client reads the host's role and signs by itself. No code of the
workspace reads a credential for a model call, so the core's port `Secrets` keeps no caller. A credential could leak in
two places: the child's environment, which a case compares whole, and a fault's detail, which a case of ticket 543
holds to fixed texts.

**A sentence that stays true.** Requirement R12 of issue 209 says: "the reader of referenced values is the one member
that reaches outward, at start alone". Nothing constructs this adapter at this head. The ticket that does restates the
sentence.

**Read on loopback** with the client at version 2.38.0, with a stand-in on the loopback in the service's place. The
builder ran `ChildClient` over a wrapper that adds an address and a made-up key and passes each word through.

- Bodies of 75 bytes and of 1,048,577 bytes reached the stand-in byte for byte, each in one send.
- The answer's body reached the pipe byte for byte, with nothing beside it and nothing on standard error.
- Behind an error answer the status was 254, standard output was empty, and standard error held one JSON object with
  `Code` and `Message`.
- An answer that came 70 seconds behind the request was read whole. The client's default read timeout is 60 seconds.
- Behind a connection that the stand-in closed with no answer, the client sent once and ended with status 255, which
  reads `Unknown`.

**Unread against the model service:** the service's codes and messages, the longest error text, and the credential with
which the client signs on a host. Three of these can move a charge. The class table charges zero for
`ValidationException`, and the service could answer it behind work that it bills, as under a filter on its output. A
code that the table does not list charges the hold. An error text past 16,384 bytes charges the hold at status 254,
whatever its code.

**The error text is given whole or not at all.** `Exchange::error` is `Some` where standard error was read to its end
and holds at most 16,384 bytes. It is `None` where the hold of the text reached 16,385 bytes, where its read failed, and
where the attempt ended `Killed` or `NotStarted` with no text read. The adapter reads `None` as an empty text, so 16,384
bytes is the longest error text that is read as a structured error. A failed read of standard error leaves the client's
status and its answer as they are. The case `a_failed_read_of_a_childs_error_text_keeps_its_status_and_gives_no_text`
makes that read fail for a child at the statuses 252, 253 and 254: it sets the pipe's read end nonblocking through a
duplicate of the descriptor, so the read behind the text answers `WouldBlock` while the child still runs. The case's
file `tests/child/attempt.rs` holds one `unsafe` block for that duplicate, and the library keeps
`#![forbid(unsafe_code)]`.

**Four facts that no case observes.** Each is a line of a deployment's host run.

1. `AWS_MAX_ATTEMPTS=1` keeps the client to one send. On loopback, behind an answer of status 500, the client sent once
   with the variable and three times without it.
2. `AWS_CLI_SESSION_ID_DISABLED=true` keeps the client from writing under its home. On loopback the home stayed empty
   with the variable, and the client wrote `.aws/cli/cache/session.db` without it.
3. How a later version of the client reads its standard input. Where it reads otherwise, `ChildClient::start` and its
   case change, by a decision file.
4. The ending behind one missed read of the host's role. The run holds a valid role as the only credential and fails the
   request for the role's name or for its credential once. By the client's source at version 2.38.0 the status is 253
   and nothing is sent.

The cases hold the first two variables as pairs of the environment alone.

**A start of its own,** weighed against the start in `crates/tod-reference-reader`. An adapter crate depends on no other
adapter crate. That start also hands its child no standard input and reads no error text. One start for both crates
comes back with a third crate that starts the client or a change of the environment's list.

**Limits.**

- The kill reaches the client alone. A process that the client started and that holds an output pipe, or the input's
  pipe with the body unread, keeps the attempt until the deadline, and the attempt then ends `Killed` although the
  client's own status was read. Such a process also keeps the thread of the pipe that it holds, the input's thread with
  its copy of the body among them. Nothing counts what such attempts leave, so their processes, threads, descriptors and
  buffers add up across calls with no bound.
- A child that the system holds in an uninterruptible wait past the reap's last poll, or whose kill was refused, is
  reaped by nobody until the host process ends.
- The host keeps the default action of `SIGCHLD` and collects no child of this adapter, as `tod-runner-child` also asks.
  Under an ignored `SIGCHLD` each answered call reads `Unknown`. A child can then still end between the reading of its
  state and the kill, and in that gap the kill can name a process id that is free again.
- The host ignores `SIGPIPE`, as the Rust runtime sets before `main`. Under its default action, a client that ends ahead
  of its input's end would end the host process with it.
- The child inherits each descriptor of the host that is open across a start. The standard library opens each of its own
  as closed at a start.
- The start itself runs on the calling thread with no bound.
- A start that fails for a passing shortage of the host, such as too few processes, descriptors or memory, ends
  `NotStarted`. It reads `Invalid`, whose recovery is `Stop`, as a start that can never succeed does.
- Each call's client reads the host's role anew, with one attempt and a timeout of one second, by the pairs that entry
  218 chose for a reader at a start alone. One missed read ends the client with status 253, as on a host with no role.
  The call then reads `Unauthorized`, whose recovery is `Stop`, although the role is valid.
- `Unknown` reads the same for a deadline, a signal, a failed write of the body, a failed read of standard output,
  status 255 and an answer that does not parse. Tod's trace stores the class alone, so it does not show how many calls
  the deadline ended.
- A host process that ends inside an attempt leaves its client running until the client ends by itself.
- The deadline is as good as the given clock. Under a wall clock a step forward ends an attempt early as `Unknown`. The
  clock of `tod-host-os` stands still behind a step back until the wall clock has caught up, so the deadline then comes
  late by the length of the step. The ticket that constructs the adapter chooses the clock's source.
- One thing is judged of the home here, that it is absolute, where entry 218's start judges its home ahead of each
  child. The client reads command aliases and service models under its home. An absolute home that runs through a link
  of each process, such as `/proc/self`, can name another directory in the child than its working directory.
- No case starts the platform's client. Each case over a child runs a script in its place.
