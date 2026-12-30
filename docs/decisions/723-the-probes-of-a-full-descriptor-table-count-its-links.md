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

**The count.** `unlinked` counts the numbers below the child's limit of 256 for which a read of `/proc/self/fd/<number>`
gives no link. That is each free number and each that a worker holds inside `accept`. The count stays as it is when a
worker takes a number or gives it back, rises by one for each descriptor that the process closes and falls by one for each
that it opens. At the fill it is the count of the workers, and 0 where none has a number. `full` holds where the count is
at most that, and the mark `written free=` prints the difference with its sign. `TABLE` is both the limit that `capped`
sets and the bound of the count.

**The fill ends with a number for each worker.** An open of the fill can take a number that a worker has just given back.
That worker asks again every 100 ms, and it can take the number that a health write gives back between the close of its
file and the next staging, a limit that `410-the-staged-health-file-and-a-write-that-needs-no-free-slot.md` names. The
count then stands one higher, and the next `cleared` reads `full=false` of a table with no free number. A build with the
count alone read so in 1 of 200 runs of one case at a load average above 60. So `filled` closes one file for each worker
that lacks a number and ends when an open is refused, where the count has to equal the workers. A fill that stays open for
half of the parent's deadline ends the child with the count that it saw.

`filled` is given `WORKERS` where the listener runs: in `fault full`, and in `fault behind a full settle` behind a bind.
It is given 0 in three places: `fault behind a full settle` where the wiring refuses ahead of the bind, `no user`, and
`full at bind`, which fills the table ahead of the workers' start, so that each `accept` is refused while it is full.

**It is no weaker than the landed probe,** which `663-four-repairs-of-test-code.md` asks of a later repair. At the fill no
number is free, and one descriptor closed past the fill turns `full` to `false`. The forms that ticket 663 took back let up
to eight pass, since they did not know how many workers held a number.

**What the count does not say.**

- A number that the process closed and another thread opened reads as no change.
- The 256 reads are no snapshot: a descriptor that opens or closes while they run can be counted or missed.
- An accepted connection would lower the count by one. No client connects to these children, so no rule holds for one.
- Each failed read counts as a number with no link, whatever its error.

**What stays open.** The gap of the worker without a number is closed for these cases alone, by the fill. In a service
whose table is full by other means, such a worker can still take the number that the writer of the health file gives back
ahead of its create. No case observes it, and its cure is a worker that waits ahead of `accept`, which is production code.

**The role `limited at the clear` keeps its open of `/dev/null`.** Its soft limit is 0 at that mark, so the system refuses
every open whatever number is free, and no gap can serve it. The links show the numbers in use and nothing of the limit.
