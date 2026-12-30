# The probes of a full descriptor table count its links
Area: Invariant tests

Four cases of `crates/tod/tests/serve.rs` fill the descriptor table of a child and ask at later marks whether it is still
full. They now read the table's links and open no file for the reading. This entry gives a new end to the last part of
`663-four-repairs-of-test-code.md`, "The probes of a full descriptor table stand as they landed, with a gap", which keeps
its bytes: the gap that it names is closed.

**Why an open cannot be exact.** Each of the listener's eight idle workers takes a number at the start of `accept`, holds
it with no file in it, and gives it back when its wait of 100 ms ends. An open that falls between two waits gets that
number and reads a full table as free. The open also changes what it reads: the worker that finds no number is refused at
`accept` and sleeps 100 ms, and the number stands free once the probe has closed it.

**The count.** `linkless` counts the numbers below the child's limit of 256 for which a read of `/proc/self/fd/<number>`
gives no link. That is each free number and each that a worker holds inside `accept`. The count stays as it is when a
worker takes a number or gives it back, rises by one for each descriptor that the process closes and falls by one for each
that it opens. At the fill it is the count of the workers, and 0 where none runs. `filled` stores it in `AT_FILL` behind
its last assertion, once in a child. `full` holds where the count is at most the stored one, and the mark `written free=`
prints the difference from it with its sign. `TABLE` is both the limit that `capped` sets and the bound of the count, so
the count is exact only in a child with that limit.

**One mark has a threshold of its own.** `stepped full=` of `full at bind` expects `false` once the files are closed. The
fill there stored 0, and from then on up to eight workers can hold a number with no link. The mark therefore reads `true`
at a count of at most `WORKERS`. Against the stored 0 it would read `false` of a full table in which a worker waits, and
the case could not turn red.

**The fill leaves a number for each worker.** A fill that opens files until it is refused can take a number that a worker
has just given back. That worker asks again every 100 ms, and it can take the number that a health write gives back
between the close of its file and the next staging, a limit that
`410-the-staged-health-file-and-a-write-that-needs-no-free-slot.md` names. The count then stands one higher, and the next
`cleared` reads `full=false` of a table with no free number. A build with such a fill read so in 1 of 200 runs of one case
at a load average above 60. So `filled` opens one file for each number with no link beyond the count of the workers, waits
until an open is refused, and asserts that the count equals the workers. The wait's own open can take the number of a
worker for a moment, which sends that worker into its pause of 100 ms, and the wait then goes on.

**The wait's bound is a guard against a hang.** A passing run ends at the refused open, whatever the time. Behind half of
the parent's deadline of 60 s the child ends with the count that it saw and the one that it was given. The bound is a time
and no number of turns, since the length of a turn follows the host's load: a number of turns can be over before a worker
wakes, or last past the parent's deadline, which kills the child with no words of its own. It starts with the wait, so a
child that fills later than 30 s into its run can still be killed first. Each turn reads the links behind its open. That
read leaves the number untaken for most of the turn, so that a worker that wakes can take it.

**The role names the phase.** A listening socket does not show that the workers run: it stands from the bind, and they
start at `serve`. `filled` is given `WORKERS` in `fault full`, and in `fault behind a full settle`, whose second clear is
that of the settled write behind `serve`. It is given 0 in three places: `full ahead of the bind`, which runs the same
hook where the wiring refuses, `no user`, and `full at bind`, which fills at a clock read between the bind and `serve`, so
that each `accept` is refused while the table is full. A later case that clears between the two has to fill for 0. A fill
for too many workers ends at the wait's bound, and one for too few is refused an open or finds another count.

**It is no weaker than the landed probe,** which `663-four-repairs-of-test-code.md` asks of a later repair. At the fill no
number is free, and one descriptor closed past the fill, with none opened, turns `full` to `false`. At `stepped`, a table
with no free number has at most eight numbers with no link, so the mark reads `true` wherever an open is refused. The forms
that ticket 663 took back let up to eight pass, since they did not know how many workers held a number.

**What the count does not say.**

- A number that the process closed and another thread opened reads as no change.
- The 256 reads are no snapshot: a descriptor that opens or closes while they run can be counted or missed.
- An accepted connection would lower the count by one. No client connects to these children, so no rule holds for one.
- Each failed read counts as a number with no link, whatever its error.
- It does not tell a free number from one that a worker holds. If a worker ended for good while the listening socket stayed
  open, its number would be free and `full` would still read `true`. No mark of these cases reaches that state: a
  worker that runs ends at the stop flag alone, which the drop of `Serving` sets, and that drop closes the listening
  socket as well, so the count rises by one.

**What stays open.** The gap of the worker without a number is closed for these cases alone, by the fill. In a service
whose table is full by other means, such a worker can still take the number that the writer of the health file gives back
ahead of its create. No case observes it, and its cure is a worker that waits ahead of `accept`, which is production code.

**The role `limited at the clear` keeps its open of `/dev/null`.** Its soft limit is 0 at that mark, so the system refuses
every open whatever number is free, and no gap can serve it. The links show the numbers in use and nothing of the limit.
