# A returned call's pipe threads are counted and a passing start failure is held
Area: Model access adapter

Ticket 569, the second part of the addition whose first part is ticket 568. It takes the two limits of
`544-a-model-call-starts-the-platform-s-client-as-one-child.md` that ticket 568 left standing. The code stands in
`crates/tod-model-cli/src/attempts.rs`, and the reader's function `hold` in `child.rs`.

**What this ends.** In `544-a-model-call-starts-the-platform-s-client-as-one-child.md`:

1. "Such a process also keeps the thread of the pipe that it holds, the input's thread with its copy of the body among
   them." The thread still stands, and the input's thread still holds its copy of the body. A thread that reads a pipe
   now holds none of the answer or of the error text behind the attempt's return.
2. "Nothing counts what such attempts leave, so their processes, threads, descriptors and buffers add up across calls
   with no bound." The threads now count against the bound of ticket 568, and with them the pipe end and the copy of the
   body that a thread holds. The two buffers go with their attempt. A process that the client started is counted for as
   long as it holds a pipe of the call.
3. "A start that fails for a passing shortage of the host, such as too few processes, descriptors or memory, ends
   `NotStarted`. It reads `Invalid`, whose recovery is `Stop`, as a start that can never succeed does." Such a start now
   ends `Held` and reads `Overloaded`, whose recovery is `BackOff`.

In `543-an-answer-costs-at-most-its-quote-and-each-ending-has-a-clas.md`:

4. "A failed start is `Invalid` whatever its cause, a passing one of the host among them." It is `Invalid` for a lasting
   cause alone.

In `568-a-child-that-a-model-call-gives-up-is-kept-counted-and-colle.md`:

5. "The three threads of a child's pipes stay uncounted until the ticket behind this one. A process that the client
   started can hold a pipe, and with it a thread and its buffer, after the client itself was collected." The threads are
   counted, and the buffer goes at the return.
6. "A start that fails for a passing shortage of the host still ends `NotStarted`, as each failed start does."

**What this narrows.** In the class table of entry 543, the first row "not started; status 252 (the client refused its
input)" now holds the lasting causes of a failed start alone. The row that entry 568 added, "held ahead of the client's
start", now holds two causes: a call at the bound and a start that failed for a passing one. No row changes a word.

In entry 568:

- "The rest of the sentence stands for the threads of a pipe and for a process that the client started." It stands for a
  process that the client started and that holds no pipe of the call.
- "Then, under one lock, it serves the kept children and compares the attempts in flight plus the kept children with the
  bound." It serves the kept entries and compares the attempts in flight plus those entries.
- "On every way out, a failed start and a panic among them, it leaves the count, or its child becomes one kept entry in
  the same step." What becomes the one entry is the child, the threads that have not finished, or both.
- "The entry holds the child's handle and whether a kill of it succeeded." It holds the threads' handles too, and it can
  stand with no child.
- "One that has exited is collected and its entry goes." The entry goes once its threads have finished as well.
- "A place falls free only behind an exit code, a signal that ended the child, or the error `ECHILD`, which says that
  the system holds no such child." It also waits for the end of the entry's threads.

**Limits.**

- A kept thread of the input holds its copy of the body. One value holds at most eight such copies.
- A process that holds a pipe and never ends keeps its entry for the value's life. Eight of them refuse every call until
  the host process ends.
- An entry can stand one attempt longer than its child, until its threads have finished. So an attempt killed at its
  deadline can hold one place of the bound for one further attempt. Eight attempts that end at one moment can so refuse
  a call that starts right behind them. The landed case `kept_children_fill_the_bound_until_they_end` asks that the
  threads of one of its eight ended children have finished when its next attempt starts.
- A kept thread keeps its own part of 8,192 bytes, which can hold the bytes of its last read.
- The threads are not ended with the call. That needs a read that does not block or a kill of the process group. Both
  need `unsafe` code or a dependency, and the crate forbids the first and takes no such dependency.
- A process that the client started and that holds no pipe of the call is counted by nobody.
- A client value that is dropped lets its kept threads go uncounted. They end with their pipes.
- Error 26, a client's file that is open for writing, is no shortage of the host. It stays `NotStarted`.
- A shortage that never passes, such as a limit set too low for one child, reads `Overloaded` at each call.
- The numbers are those of Linux. Another Unix can give one of them another meaning, or a shortage another number.
- No case makes the host run short, so none observes which number a real shortage gives. No case makes the start of a
  thread fail either.
- No case observes a thread in the middle of an append at its attempt's return. A case holds the buffer's handle in such
  a thread's place and reads it empty.
- Tod's trace stores the class alone, so it does not tell a start held for a shortage from a call at the bound. The
  fault's detail is the same for both.
