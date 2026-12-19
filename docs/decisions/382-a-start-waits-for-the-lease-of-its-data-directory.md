# A start waits for the lease of its data directory
Area: Service

**The wait.** Where the data directory stands, `setup::set_up` takes its lease through `stores::lock_within`,
which opens the directory once and asks the lock on that one descriptor. Where another open holds it, the set-up
calls the host's pause and asks again, at most `LEASE_TRIES` more times, and then ends with the reason `stores`
as before. `LEASE_TRIES` is 2,000 and `LEASE_PAUSE` 1 ms: two seconds of pauses and 2,001 asks of the lock. The
two seconds are the sum of the requested pauses: with the system's pause a start held to the bound waits at least
that long, and the count of pauses is the only cap on the wait. The
two figures are working figures, read against runs outside this repository: with `tod pause` and `tod resume`
run back to back beside a service that was being restarted, in 36 rows of 48 no later start came up; each word
of a loop ran for 5 to 12 ms, and one `tod pause` that was the first open behind a kill outlasted four to six
restarts 0.1 s apart. The pause of 1 ms is about the time between one word's end and the next word's lock in such
a loop, and two seconds is about three times the longest hold in those rows. An error of the lock call that is
no held lock ends the wait at once with `Unlocked::Failed`, and the set-up answers `stores`. With the lease in
hand the start goes on with the stores' open as on a free lease.

**A poll.** The wait takes no place in a queue: a try wins where it lands between two words. Beside words run
back to back a try can miss every gap, and a word that still holds the lease at the last ask ends the start with
`stores`, status 1 and a retry by the unit. A blocking lock on the descriptor is fewer lines, has no bound, and
no case could tell its wait from a free lease without a sleep.

**One descriptor.** The wait asks on the one descriptor that its open made, so a start opens the data directory
once whether it waits or not. The landed case
`a_start_beside_a_held_data_directory_ends_unhealthy_with_stores_and_opens_no_store` of
`crates/tod/tests/serve.rs` reads one open and one close of the data directory around a refused start; a loop over
`stores::lock` would open the directory once a try.

**A lease won behind a pause.** The one descriptor stands on the directory that the name `data` named at the
open, before the wait, and between two words the name can come to denote another directory. Where a try wins the
lease behind a pause, `stores::lock_within` reads the device and inode of the descriptor and of the path and
answers `Unlocked::Failed` with `NotFound` where they differ, so the set-up ends with `stores` and opens no store;
the case `a_lease_won_on_a_moved_data_ends_the_set_up_with_stores` of `crates/tod/tests/serve_parts.rs` swaps the
name inside a pause. A win at the first ask reads nothing more, as `stores::lock` does. The comparison holds at the
moment it is read: the opens by name that follow keep the window between the lease and the open that entry 305
names under "The limit", and the operator keeps the data directory in place while a process holds it.

**What a start holds while it waits.** Through the entry a waiting start holds the service's lock on `var/tod`,
has written `starting`, and has opened no store. The first start of a root builds in a staging directory, whose
lease is `stores::lock` and takes no wait. The service's lock takes none: a start that meets it ends at once with
`tod serve: another process holds the root`, as before. The loads and the drills run the set-up on directories
of their own, which no word holds, so they never pause. `stores::lock` keeps its signature and is
`stores::lock_within` with `tries` 0, so each of the four words asks once.

**The pause among the host's functions.** `tod::serve::host::HostFns` gains `pause: fn(Duration)`, which is
`std::thread::sleep` in `HostFns::system`, the crate's one sleep. The cases' helpers of the host's functions give
a pause that returns at once, so every landed start runs as before, a refused one with 2,001 asks of the lock and
no sleep, and the cases of the wait count the calls of a pause of their own.

**The sentences this decision ends or narrows.** Each quote stands on one line below; every landed entry keeps
its bytes.

- `305-a-root-has-one-owning-process.md`, "The set-up never waits for the lease.": ended. The set-up waits, for at most `LEASE_TRIES` pauses, where the data directory stands.
- `305-a-root-has-one-owning-process.md`, "A lease that another process holds ends the set-up with the reason `stores`, as a `data` that does not open does.": narrowed to a lease that is held at the bound.
- `305-a-root-has-one-owning-process.md`, "it writes `starting` and then `unhealthy` with `stores`, ends at status 1, opens no store, and a later start of the unit takes the lease where no other process holds it by then": narrowed to a lease that is held at the bound. A lease that its holder drops within the bound is taken by the same start, which goes on with the stores' open.
- `305-a-root-has-one-owning-process.md`, "A start that meets a running command ends `unhealthy` with `stores` and is retried by the unit alone": narrowed to a command that holds the lease at the bound.
- `305-a-root-has-one-owning-process.md`, "a data directory whose lease another process holds (`unhealthy` with `stores`, status 1)": narrowed to a lease that is held at the bound.
- `305-a-root-has-one-owning-process.md`, "A command does not wait for the lease: a wait would hold an operator's command for the life of a service, and a bounded wait would sleep": it stays for a word. A start differs: its wait is bounded, so it holds a start for at most `LEASE_TRIES` pauses, and its pause is one of the host's functions, which a case replaces by one that returns at once. A start is run by the unit, and beside a word an end at once costs a restart for each meeting, which a loop of words can repeat for as long as it runs.
- `305-a-root-has-one-owning-process.md`, "Each is a value of `stores::lock`": narrowed. The set-up's lease of a standing data directory is a value of `stores::lock_within`, which asks on one open and pauses between asks; the service's lock, the staging lease and a word's lease stay values of `stores::lock`, with no wait.
- `305-a-root-has-one-owning-process.md`, "a second start and a start beside a held data directory bind nothing": narrowed, for the data directory, to a lease that is held at the bound. A start whose holder drops the lease within `LEASE_TRIES` pauses goes on with the stores' open, as on a free lease, and then reaches its bind; a start beside the service's lock on `var/tod` still binds nothing.
- `304-a-start-refuses-four-states-of-a-root-and-the-set-up-s-syncs.md`, "The two reads and the sync are one `Copy` value of three plain functions, `tod::serve::host::HostFns`": the value gains the pause, one more plain function, and stays one `Copy` value of plain functions.
