# The status-1 line uses the calling thread for pipes, sockets and eligible regular-file fallbacks
Area: Service

The rule. `serve::said` prints the one line of an end of the service at status 1, `tod serve: <text>` and a line
end, whose texts `367-a-refused-start-and-a-loop-s-fault-print-one-line-that-names.md` gives. On Linux, where
standard error is a pipe that the process opens again or a socket, the calling thread writes the line, so the
line takes no thread. On Linux a regular file takes the one writer thread and its slot, as at the base, and where
the spawn of the writer fails, the calling thread writes the line through the duplicate if the process's soft
file-size limit reads `unlimited`. A terminal, any
other kind of standard error, a pipe whose empty write or second open fails, a duplicate whose metadata does not
read, a missing duplicate, and every kind on a target other than Linux take the one writer thread and its slot,
and where its spawn fails the line is lost. On the roads of a pipe, of a socket and of the writer thread one
deadline, `run::IDLE` (5 s) from the call's start, bounds the loop's tries again, the wait for the slot and the
wait for the writer's acknowledgement. The deadline bounds no read of the duplicate's metadata, which on Linux
the calling thread makes ahead of every road, and no write of a regular file on the calling thread where the
spawn fails, so `said` can return after it. On every road the line's bytes are those of today and `said` returns
1, and on every road the line can be lost: a full pipe or socket at the bound, an error of the write or the send,
a slot held to the bound, a writer's write that has not ended at the bound, or, for every kind but a regular file
on Linux whose metadata reads, a writer thread that does not start.

The four roads. `said` duplicates descriptor 2 at its start (the duplicate) and holds it as one shared handle,
an `Arc<File>`. On the roads of a pipe and of a socket it drops the duplicate, and the pipe's second handle, at
its return. On the writer thread's road the duplicate moves into the writer's closure: where the slot's wait ends
at the bound, `said` drops it at its return; where the spawn fails, the closure drops ahead of the return, and
for a regular file on Linux the clone that `said` kept drops at the return, behind the one write; where the
thread starts, the writer drops its handle when its write ends, which can be after the return, and the
duplicate closes when its last handle drops. On Linux `said` reads the duplicate's kind once, by the duplicate's
metadata, and takes one of four roads.

1. A pipe keeps its road: an empty write through the duplicate, a second open of the pipe through
   `/proc/self/fd/<n>` with the flag of a nonblocking open that `tod_host_os::nowait::open_flag` answers, and the
   loop below over that second handle. Where the adapter answers no flag, the empty write fails or the second
   open fails, the line takes the writer thread.
2. A socket. The calling thread sends the line through the duplicate by `tod_host_os::nowait::send`, one call of
   the platform's `send` with the flag `MSG_DONTWAIT` alone, so a send that would block returns at once and the
   socket's open file description keeps its flags, as the pipe's road keeps the pipe's. The pipe's write and the
   socket's send share one loop: a count of 0 ends the try, a count below the rest sends the rest, an interrupt
   inside the bound is tried again, a write or send that would block is tried again through `retry`, which waits
   at most 10 ms a turn, until the bound, and every other error ends the try.
3. A regular file takes the writer thread's road, with its slot and its bound, as at the base: the writer writes
   the line whole through the duplicate with `write_all`. Ahead of the slot `said` keeps a clone of the
   duplicate's handle and a copy of the line. If the spawn fails, the caller releases the slot and checks
   `/proc/self/limits`. It skips the write if the soft file-size limit is finite or cannot be read. Linux can
   terminate the process with `SIGXFSZ` on a write at the limit, before `write_all` returns an error. Checking
   the current file length alone would not account for another writer sharing the offset or appending to the file.
   With an unlimited soft limit the caller writes the copy once with `write_all` through the kept clone. An error, such as a
   full disk or a quota, ends the try. That write holds no bound: no thread can start, so nothing can wait in its
   place. It goes through the open file description whose kind `said` read, at its shared offset, takes no lock
   of the standard library's handle of standard error and needs no second copy of descriptor 2. Descriptor 2 itself,
   through `std::io::stderr()`, holds neither property: a thread other than the caller can hold that handle's
   lock with no bound, and descriptor 2 named again by number can stand for another file than the one whose kind
   `said` read.
4. A terminal, a character device, any other kind, a duplicate whose metadata does not read, and a missing
   duplicate keep the writer thread and its slot, byte for byte: where the duplicate cannot be had, the writer
   writes through the standard library's handle of standard error, and where the spawn of the thread fails, the
   slot is freed and nothing is written.

The roads of a pipe and of a socket start no thread and take no slot. Their bytes go through the duplicate, or
the pipe's second handle, and so do the bytes of the one write of a regular file where the spawn fails, so they
take no lock of the standard library's handle of standard error, and no descriptor of standard error's object
stays open behind the call. The writer thread retains its existing behavior, including the process's signal
disposition on a file-size-limit violation; the limit check applies only to the failed-spawn fallback.

Why. Under a service unit standard error is the journal's stream socket. A refused start that names threads
which did not start, and a host at its limit of threads or of memory, leave no thread for the writer, so the
line was lost there and an operator read status 1 and the health file's `unhealthy` alone. A write to a regular
file waits on no reader, and it can still stall, as on a hard network mount, a user-space file system whose
server hangs or a frozen file system, so on Linux a regular file keeps the writer thread's bound on its write
where a thread can start; the read of the duplicate's metadata ahead of every road stands on the calling thread
with no bound and can stall on the same file systems. Where no thread can start, the one write on the calling
thread is the one way the line reaches the file. A write to
a terminal can block on flow control, and the bound of the writer thread is its guard. The send carries
`MSG_DONTWAIT` alone: the processes that call the entry run under the Rust
runtime's ignored `SIGPIPE`, where a peer that closed answers an error, as it does for the pipe's road and the
writer thread. The call stands in the host adapter and the choice of road stands in `said`, so the service's
modules take a binding of system calls from no crate.

The adapter's module. `crates/tod-host-os/src/nowait.rs` holds two public functions. `send(socket, bytes)`
takes a borrowed descriptor and the bytes, makes one call of `libc::send` with `libc::MSG_DONTWAIT`, and answers
the count of bytes taken or the call's error as an `io::Error`; it reads no state and keeps none. `open_flag()`
answers `Some(libc::O_NONBLOCK)` on Linux. On every other Unix system, under `cfg(unix)`, `send` makes no call and
answers an error of the kind `Unsupported`; on every system outside the Unix family, such as Windows, the module
holds `open_flag` alone and no `send`. On every
system other than Linux `open_flag` answers `None`, so no value is guessed for a platform or an architecture;
there `said` runs no Linux block and every line takes the writer thread. The constant `NONBLOCK` of
`said`, a value by the name of the architecture, leaves, and the pipe's second open takes the adapter's flag,
which on the targets that the workspace's checks build for is `0o4000`, the value the table gave. The copy of
that table in `fill_within` of `crates/tod/tests/service/support.rs` stays as it is.

The dependency and the unsafe code. `crates/tod-host-os/Cargo.toml` holds `libc = { version = "0.2.191",
default-features = false }`, the line that `386-a-start-drops-the-logs-cached-pages-under-a-sole-write-lease.md`
landed for the module `cache`; this change adds no dependency line. Its reason for `nowait`: the send with a
flag and the two platform constants have no form in the standard library. `cargo tree -p libc` prints one line,
its license is `MIT OR Apache-2.0`, and the version stands in `Cargo.lock`, which this change leaves as it is.
The crate's lint `#![deny(unsafe_code)]` stands as #386 set it. The module `nowait` stands beside `cache`, each
under its own `#[allow(unsafe_code)]`, and holds one unsafe block, the call of `libc::send`, under a `SAFETY`
comment. The source of the crate `tod` holds no unsafe code. The crate's manifest `description` names the send
beside the clock, the entropy and the lease calls.

The cases. Seven cases of `sv_27_the_listeners_rows` in `crates/tod/tests/serve.rs` stand beside the two landed
cases of the pipe's road, under their `cfg` (Linux, 64-bit), and run the role `stacks` through `stack_command`
with the child's standard output a pipe.

- `a_held_root_is_reported_on_a_socket_without_a_spare_thread` and
  `a_held_root_is_reported_on_a_socket_with_a_spare_thread` run the helper `held_on_a_socket`, which holds the
  root's lock and gives the child one end of a stream socket pair as its standard error: the first at a limit of
  2 stacks of 1 GiB, with the first mark `fit 0`, where no further thread starts; the second at 10 stacks, with
  the first mark `fit 8`, where a thread starts. The helper hands the other end to the guard of the child
  through `Child::attach` with the capture's bound, so `ended()` reads it to its end of stream inside the guard's
  deadline, with no sleep and no bound of the case's own. Expected in each: status 1, the first mark and the
  bytes `tod serve: another process holds the root` and a line end. A socket's road that goes on to the writer
  thread shows in the second as a second line.
- `a_held_root_ends_at_status_1_on_a_socket_whose_peer_closed` holds the root's lock and gives the child, at a
  limit of 2 stacks, one end of a stream socket pair whose other end the case closed ahead of the start.
  Expected: status 1 and the first mark `fit 0`. It passes on the base, where the line is lost with no wait. A
  build that tries a failed send again with no end runs the child past the guard's deadline.
- `a_held_root_is_reported_in_a_regular_file_without_a_spare_thread` and
  `a_held_root_is_reported_in_a_regular_file_with_a_spare_thread` run the helper `held_in_a_file`, which holds
  the root's lock and gives the child a new file under the case's root as standard error, into which the case
  wrote `an earlier line` and a line end ahead of the child: the first at 2 stacks, with the first mark `fit 0`,
  where the spawn of the writer fails and the calling thread writes the line; the second at 10 stacks, with the
  first mark `fit 8`, where the writer thread starts and writes it. In each the file's bytes behind the child's
  end, read through a handle opened ahead of the child with a bound of their length and one byte, are checked by
  two equalities: the earlier line first, then the refusal's line once behind it, so a file that holds nothing
  behind the earlier line reads `""` on the left of the second. The case's clone of the child's handle stands at
  the end of both, so the line went through the shared offset. A write on the calling thread ahead of the spawn
  shows in each as a second line.
- `a_held_root_returns_status_1_with_no_thread_and_stderr_at_the_file_limit` sets a finite file-size limit
  and points stderr at a regular file opened for append at that limit or above it. The child reports `fit 0`,
  exits with status 1, and leaves the file length unchanged.
- `a_failed_listener_spawn_returns_with_a_full_stderr_socket` gives the child, at a limit of 10 stacks where the
  listener's eight workers start and the thread of the start line does not, one end of a stream socket pair that
  the case filled until a write would block, with the end set nonblocking and then set back, and holds the other
  end open and unread until the child ends. Expected: status 1, the health file `unhealthy` with `listener`, and
  the `flags:` line of `/proc/self/fdinfo` for the case's clone of that end the same behind the child's end as
  ahead of its start, so the socket's open file description keeps its flags.
  It passes on the base, where the line is lost with no wait. It is the one guard against a socket written by a
  plain `write_all`, and one of two guards of the send's flag, beside the adapter's case: a send whose flag is 0
  and a socket written by a plain `write_all` each never return on the full socket, and the guard of the child
  fails the case at its deadline. With the change the child ends behind the bound, as in the landed case of the
  full pipe.

The adapter's case. `nowait::tests::a_send_answers_its_count_and_would_block_on_a_full_socket` in
`crates/tod-host-os/src/nowait.rs`, on Linux: `send` answers 5 for the 5 bytes of `line\n` on an empty stream
socket pair, whose peer must read the same bytes without blocking; then, on the end filled until a nonblocking write of 4096 bytes
would block and set back to blocking, with the peer open and unread, `send` of 4096 bytes answers an error of the
kind `WouldBlock`. The scoped thread owns the channel's only sender, so a panic disconnects the receiver. The
case waits up to 10 s for the reply. If the worker has not replied, the case closes the peer. A send whose
flag is 0 blocks until the close; the resulting socket error fails the equality with `WouldBlock`. The case
observes the adapter's function alone; a socket written by a plain `write_all` in `said` is the full socket's
case's to catch.

The seed. With the probe's test file laid over the base at `6b60672a` in a scratch copy that changed no other
file, each run a process of its own under nextest, `a_held_root_is_reported_on_a_socket_without_a_spare_thread` and
`a_held_root_is_reported_in_a_regular_file_without_a_spare_thread` each failed in 20 of 20 runs at the line's
equality with `""` on the left; the status and the mark held, and in the file's case the equality of the earlier
line held. There the other four cases passed in 20 of 20 runs each, since on the base the writer thread writes
the line of a socket and of a regular file once where it starts, and the base loses the line of a full socket
and of a socket whose peer closed with no wait. At the probe's head the six cases passed in 20 of 20 runs each. In a
scratch copy of
the implement step's tree whose send's flag was 0, the full socket's case of that tree failed at the guard's
deadline of 60 s: `the child of the role stacks ran past its deadline`.

Limits. What no case of this entry observes: a datagram socket as standard error; what a socket whose peer has
closed takes of the line (its case reads the status and the first mark alone); a send that takes part of the
line; that a send which would block is tried again inside the bound (the
full socket's case ends at status 1 either way); a regular file on a full disk; the journal's own socket under a
service unit; a count of the handles of standard error's object behind the new roads, and a caller that holds
the standard library's lock while standard error is a socket or a regular file (the landed cases of both run
over pipes), or a thread other than the caller that holds that lock while the one write of a regular file, where
no thread starts, goes through the duplicate; that this write goes through the open file description whose kind
`said` read where descriptor 2 is replaced between that read and the write; that the calling thread writes
nothing for a kind other than a regular file where the spawn of the writer fails; that the slot is free again
behind a spawn that failed (each case's child calls `said` once); a read of the duplicate's
metadata that stalls, which holds the calling thread with no bound ahead of every road; and any target other
than Linux, where a socket and a regular file take the writer thread alone. No case observes the bound on a
regular file, since no case can stall a write to a regular file without a seam that the service does not have,
nor the one write with no bound, where no thread can start
and that write stalls and holds the calling thread past `run::IDLE`. What stays as it is: a terminal's road, so
a terminal as standard error with no thread to spare still loses the line; the writer
thread and its slot; a line for any end other than status 1; the start line's thread (`announce`); every other
writer of the service; the copy of the flag's table in the test support; and standard error closed at the
process's start, which has no road of its own.
On Linux, where the writer cannot start for a regular file and the soft file-size limit reads finite or cannot
be read, the calling thread writes nothing, so the line is lost there and the status stays 1. No case observes
the arm in which the limit cannot be read:
`a_held_root_returns_status_1_with_no_thread_and_stderr_at_the_file_limit` observes the finite limit, and
`a_held_root_is_reported_in_a_regular_file_without_a_spare_thread` the limit that reads `unlimited`.

The places of landed entries that this entry amends, each quoted as the base holds it:

1. `367-a-refused-start-and-a-loop-s-fault-print-one-line-that-names.md`, the passage on the roads of `said`
   (lines 28 to 37). "Other destinations share one fallback writer slot per process." now reads: "On Linux, a
   regular file, a terminal, any other kind of standard error, a pipe whose empty write or second open fails, a
   duplicate whose metadata does not read and a missing duplicate share one fallback writer slot per process,
   and on every other target every destination does; on Linux a socket takes the line by sends with
   `MSG_DONTWAIT` on the calling thread inside the same bound, and for a regular file whose duplicate's metadata
   reads, where the spawn of the writer fails and the soft file-size limit reads `unlimited`, the calling thread tries one `write_all` through the duplicate with
   no bound." "If the slot, the writer thread, or the
   output is unavailable, delivery is not guaranteed." now reads: "On Linux for a terminal, any other kind of
   standard error, a pipe whose empty write or second open fails, a duplicate whose metadata does not read and a
   missing duplicate, and on every other target for every destination, a pipe, a socket and a regular file among
   them, if the slot, the writer thread, or the output is unavailable, delivery is not guaranteed; on Linux
   a socket that stays full to the bound and a send that fails lose the line as well, and a regular file whose
   duplicate's metadata reads can lose it when the slot stays held to the deadline, the failed-spawn fallback
   skips the write, or the write fails. If the writer starts, the deadline ends only the caller's wait. The
   writer can still deliver the line after the caller returns."
2. `216-the-host-s-clock-and-entropy-stand-in-one-adapter-crate.md`, the clause "with `tod-core` as its one
   dependency and `#![forbid(unsafe_code)]`" (lines 4 to 5), which #386 replaced with "`tod-host-os` has
   `tod-core` and `libc` as its dependencies, and holds `#![deny(unsafe_code)]` with the one module that allows
   it", now reads: "`tod-host-os` has `tod-core` and `libc` as its dependencies, and holds
   `#![deny(unsafe_code)]` with the two modules that allow it, `cache` and `nowait`". Its sentence of line 20,
   "`system_millis` makes the conversion of the record store's `tod_store_sqlite::system_clock`, which stays in
   its crate, since the crate depends on `tod-core` alone.", now ends "since the crate depends on `tod-core` and
   `libc` alone." Its sentence of lines 17 to 18, "The service's wiring of the stacked second pull request of issue
   216 is its one user", which #386 narrowed by the start's step through `HostFns::system()`, is narrowed again:
   the crate's users also include `serve::said`, through `nowait::send` and `nowait::open_flag`.
3. `216-tod-host-os-joins-the-workspace-eleven-crates.md`, lines 7 to 11, for both modules. The role "the host's
   clock and entropy: readings of the system's time that never go back for one clock value, and draws of 16
   bytes of the system's random device" now reads as the crate's manifest `description`: "Tod's host clock, host
   entropy, lease calls and send with no wait: readings of the system's time that never go back for one clock
   value, draws of 16 bytes of the system's random device, a write lease on a file, the advice that asks the
   kernel to drop its cached pages and the read of its lease, and one send on a socket that returns at once and
   the flag of a nonblocking open". "The lock file gains the crate's own entry and no crate from outside the
   workspace." now reads: "The lock file holds the crate's own entry, which names `libc` and `tod-core`; `libc`
   stood among the lock file's packages through `tod-runner-child`, so no crate from outside the workspace
   entered."
4. `83-the-child-process-runner-reads-a-child-s-state-by-one-waitid.md`, the count of library files that hold
   `unsafe` (lines 156 to 163). The effective count in `386-a-start-drops-the-logs-cached-pages-under-a-sole-write-lease.md`
   reads: "`crates/tod-host-os/src/cache.rs` holds `unsafe` too, the second library file of the workspace that does."
   `crates/tod-host-os/src/nowait.rs` holds `unsafe` too, one block, the third library file of the workspace that
   does.
5. `386-a-start-drops-the-logs-cached-pages-under-a-sole-write-lease.md`, lines 100 to 101: "the module `cache`
   alone stands under `#[allow(unsafe_code)]`" now reads: "the modules `cache` and `nowait` stand under
   `#[allow(unsafe_code)]`, each under its own".

Every landed entry keeps its bytes.
