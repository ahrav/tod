# A returned call's pipe threads are counted and a passing start failure is held
Area: Model access adapter

Ticket 569, the second part of the addition whose first part is ticket 568. It takes two further limits of
`544-a-model-call-starts-the-platform-s-client-as-one-child.md`. The code stands in
`crates/tod-model-cli/src/attempts.rs`.

**What this ends.** In `544-a-model-call-starts-the-platform-s-client-as-one-child.md`:

1. "Nothing counts what such attempts leave, so their processes, threads, descriptors and buffers add up across calls
   with no bound." The threads now count against the bound of ticket 568, and with them the pipe end and the copy of the
   body that a thread holds. The buffers go with their attempt. The processes themselves still have no bound: those that
   keep a thread of one call from finishing share one entry.
2. "A start that fails for a passing shortage of the host, such as too few processes, descriptors or memory, ends
   `NotStarted`. It reads `Invalid`, whose recovery is `Stop`, as a start that can never succeed does." Such a start now
   ends `Held` and reads `Overloaded`, whose recovery is `BackOff`.

In `543-an-answer-costs-at-most-its-quote-and-each-ending-has-a-clas.md`:

3. "A failed start is `Invalid` whatever its cause, a passing one of the host among them." It is `Invalid` for each
   cause outside the four numbers below.

In `568-a-child-that-a-model-call-gives-up-is-kept-counted-and-colle.md`:

4. "The three threads of a child's pipes stay uncounted until the ticket behind this one. A process that the client
   started can hold a pipe, and with it a thread and its buffer, after the client itself was collected." The threads are
   counted, and the buffer goes at the return.
5. "A start that fails for a passing shortage of the host still ends `NotStarted`, as each failed start does." It now
   ends `Held` where its error has one of the four numbers below.

**What this narrows.** In the class table of entry 543, the first row "not started; status 252 (the client refused its
input)" still holds status 252 and, of the failed starts, now those outside the four numbers alone. The row that entry
568 added, "held ahead of the client's start", now holds two causes: a call at the bound and a start that failed with one
of the four numbers. No row changes a word.

In entry 544:

- "Such a process also keeps the thread of the pipe that it holds, the input's thread with its copy of the body among
  them." It still does while that thread has not finished. Behind the attempt's return a thread that reads a pipe keeps
  its read buffer of 8,192 bytes alone, which can hold bytes of its last reads. An append under way at the return can
  hold as many again until it ends.
- "Of standard output at most 1,048,578 bytes are held: the answer's bound of ticket 543 and the one byte that shows a
  longer answer. Of standard error at most 16,385 are held: 16,384, a working figure for one structured error until a
  host run records the longest, and the one byte that shows a longer text." Each of the two readers also has a read
  buffer of 8,192 bytes.

In entry 568:

- "`Held` says that the implementation sent nothing, for a cause that passes." A start that fails with one of the four
  numbers ends `Held` also where its cause never passes.
- "The rest of the sentence stands for the threads of a pipe and for a process that the client started." It stands for a
  process that the client started.
- "It names no cause, since a later ticket ends a second cause `Held`." This is that ticket.
- "The fault's detail tells the three apart, to the port's caller alone." It does not tell the two causes of `Held`
  apart.
- "Then, under one lock, it serves the kept children and compares the attempts in flight plus the kept children with the
  bound." It serves the kept entries and compares the attempts in flight plus those entries.
- "On every way out, a failed start and a panic among them, it leaves the count, or its child becomes one kept entry in
  the same step." What becomes the one entry is the child, the threads that have not finished, or both.
- "The entry holds the child's handle and whether a kill of it succeeded. It holds no pipe end, since an attempt takes
  all three from the handle ahead of its first thread." It holds the threads' handles too, and it can stand with no
  child. The child's handle still holds no pipe end. A thread that has not finished holds its own.
- "One that has exited is collected and its entry goes." The entry goes once its threads have finished as well.
- "A place falls free only behind an exit code, a signal that ended the child, or the error `ECHILD`, which says that
  the system holds no such child." It also waits for the end of the entry's threads.
- "After polling, the attempt takes the state lock to release its place or transfer its child." It can also transfer its
  threads.
- "Without one, a child that has exited stays uncollected." So does an entry whose threads have finished.

**The buffer is the attempt's.** Each of a child's three pipes has one thread and one buffer. The attempt owns the
buffer, and the thread holds a weak handle of it. A reader reads at most 8,192 bytes at a time into a read buffer of its
own. Where the attempt's buffer still stands, the reader takes it for the length of one append. Where it does not, the
bytes are dropped. Bytes past the bounds of entry 544 are read and dropped, as before, so a child never blocks on a full
pipe. The input's thread puts nothing into its buffer.

| The way out | Who has the bytes |
|---|---|
| an exit status or a signal, with the three threads finished, the body written and standard output read to its end | the attempt takes those of standard output, and those of standard error where that read succeeded and stayed under 16,385 bytes |
| a failed write, or a failed read of standard output | nobody: the threads have finished, and the buffers are dropped |
| the deadline, a failed wait, a status that is no end of the child, a thread that cannot start, a panic of the clock | nobody: the attempt empties each buffer and lets it go |

The attempt empties a buffer under its lock, because a reader in the middle of an append holds the buffer too. Such a
reader can still append its last read behind the return. It then holds that read twice, until the append ends.

The reason for a weak handle is the reader that the limit names: it waits in its read. A flag that tells it to drop its
bytes would reach it only behind that read, so the attempt lets the bytes go itself.

**The kept threads.** At its return an attempt looks at its three threads. The handles of those that have not finished
go into the attempt's one entry, beside its child where that still runs. Each later attempt that passes the checks of
form serves the entries: it drops the handle of each thread that has finished, and an entry with nothing left goes. An
attempt counts as one entry whatever it left, so the bound that holds children also holds threads and bodies. One client
value holds at most eight entries, each with at most one child, three threads and one copy of a body.

**A start that fails for a passing cause.** The cause is read from the number of the system's error:

| Number | Name | What the host lacks |
|---|---|---|
| 11 | `EAGAIN` | a further process: a limit on processes or threads is reached |
| 12 | `ENOMEM` | memory |
| 23 | `ENFILE` | a further open file of the whole system, or memory for this user's pipes |
| 24 | `EMFILE` | a further descriptor of the host process |

Such a start ends `Held` and leaves the count at once. The call reads `Overloaded`, charges zero, keeps its units in its
region's window, and its id stays spent. The adapter tries nothing again. Nothing was sent, since a start that fails has
run no client. Every other failed start ends `NotStarted` and reads `Invalid`: no file at the path or no directory at
`home` (2), no permission to run the file or to enter `home` (13), a file of no known form (8), an error with no number,
and each check of form ahead of the start.

So a cause whose number is outside the four is never reported as passing. Under a model call `Invalid` ends the run, and
the run does not try again without end. Under a provider call the relay answers `Refused(Invalid)` and the run goes on,
as `242-a-fault-of-class-invalid-ends-no-run-under-a-provider-call.md` says, up to its turn cap.

The number is read, and not the kind that the standard library gives the error. The library gives 23 and 24 one kind,
`TooManyOpenFiles`, which is unstable, so the crate cannot name it. The child-process runner reads an error's number the
same way. Off Unix every failed start ends `NotStarted`.

**Two test seams,** each a switch under `#[cfg(test)]` that a unit case reads or sets for its own thread. One lists a
weak handle of each buffer that the thread's attempts gave their pipes. The other makes the next start fail with a given
number, since no case makes the host run short. It stands behind the admission and ahead of the command's start.

**Limits.**

- A kept thread of the input holds its copy of the body. One value holds at most eight such copies.
- An entry stands while a process holds an output pipe, or the input's pipe while a part of the body is still unwritten.
  A process that holds a pipe this way and never ends keeps its entry for the value's life. Eight such entries refuse
  every call until the host process ends.
- An entry can outlast its child until its threads have finished, and each later attempt that comes ahead of that counts
  it. So an attempt killed at its deadline can hold one place of the bound for one further attempt, or for more that
  come at once, although nothing holds its pipes. Attempts in flight and such entries that reach eight together refuse a
  call.
- A kept thread of an output pipe keeps its own read buffer of 8,192 bytes, which can hold bytes of its last reads. Each
  kept thread also keeps its stack.
- The threads are not ended with the call. For a thread that waits, that needs a read or a write that does not block, or
  a kill of the process group. The standard library has no stable direct call for either on a child's pipe or group. The
  crate forbids `unsafe` and takes no dependency for it. On Linux, safe calls of the pinned library can set a pipe
  nonblocking through a duplicate of its descriptor: `try_clone_to_owned`, `UnixStream::from` and `set_nonblocking`. A
  case of entry 544 does so to make a read fail, and its `unsafe` block only borrows a descriptor by its number. The flag
  wakes no thread that already waits, so each thread would have to poll its pipe and a word to end. This ticket chose to
  keep the threads that block and to count them. A second open of the pipe through `/proc` is Linux's alone and is not
  taken. A reader whose pipe still brings bytes reads on and drops them, so the process that writes is not blocked.
- Nothing counts a process that the client started once the three threads of its call have finished. A process that holds
  the input's pipe alone, with the body written whole, is such a process.
- A client value that is dropped, or whose `attempts` is replaced, lets its kept threads go uncounted. They end with
  their pipes, and the input's thread also once the rest of its body is written. The new value counts from zero.
- Error 26, a client's file that is open for writing, is no shortage of the host. It stays `NotStarted`, although it can
  pass.
- A shortage that never passes, such as a limit set too low for one child, reads `Overloaded` at each call.
- On Linux two causes that are no shortage and do not pass by themselves also give these numbers. A start gives 12 where
  the first process of the process-id namespace for new children has ended, and 11 where the caller runs under
  `SCHED_DEADLINE` with no reset-on-fork flag. Both end `Held` and read `Overloaded` at each call. Other such causes can
  exist, since the number alone does not tell them from a shortage.
- A call that ends `Held` keeps its units in its region's window, and they leave by the budget's clock alone. So fresh
  calls that the budget admits during a shortage, or at the bound, can fill the window with nothing sent. The budget can
  then refuse a call as `Overloaded` also behind the end of the cause.
- A shortage that stops the start of a pipe's thread comes behind the child's start. That attempt ends `Killed`, reads
  `Unknown` and charges the hold, as before.
- The numbers are those of Linux. Another Unix can give one of them another meaning, or a shortage another number. On
  macOS and the BSDs `EAGAIN` is 35 and 11 is `EDEADLK`. A start that a process limit stops there ends `NotStarted`.
- No case makes the host run short, so none observes which number a real shortage gives. No case makes the start of a
  thread fail either.
- No case observes a reader in the middle of an append at its attempt's return. A case holds the buffer in such a
  reader's place and reads it empty behind the attempt's release.
- No case can read a thread's own memory. A build whose reader keeps a private copy of all its bytes beside the buffer
  turns `a_thread_that_reads_on_keeps_no_copy_of_the_bytes_that_its_attempt_let_go` red, by the resident size of the
  whole process. A private copy that stays well under that case's 32 MiB, or that goes at the first read behind the
  attempt's return, turns no case red.
- One case refuses memory to a reader, by an address-space limit on its own process. The reader reserves room ahead of an
  append, so a refusal is a failed read there. A build that aborts instead turns
  `a_reader_that_the_host_refuses_memory_ends_with_the_error` red. That case runs a reader with no attempt around it, so
  none observes how an attempt ends when its reader is refused memory.
- Tod's trace stores the class alone, so it does not tell a start held for a shortage from a call at the bound. The
  fault's detail is the same for both.
