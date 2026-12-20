# The status-1 line is written on the calling thread to a pipe, a socket or a regular file
Area: Service

The rule. `serve::said` prints the one line of an end of the service at status 1, `tod serve: <text>` and a line
end, whose texts `367-a-refused-start-and-a-loop-s-fault-print-one-line-that-names.md` gives. On Linux, where
standard error is a pipe that the process opens again, a socket or a regular file, the calling thread writes the
line, so the line takes no thread. A terminal, any other kind of standard error, a pipe whose empty write or
second open fails, a duplicate whose metadata does not read, a missing duplicate, and every kind on a target
other than Linux take the one writer thread and its slot. On the roads of a pipe, of a socket and of the writer
thread the bound is `run::IDLE` (5 s) from the call's start; a regular file's write holds no bound. On every road
the line's bytes are those of today and `said` returns 1, and on every road the line can be lost: a full pipe or
socket at the bound, an error of the write or the send, or a writer thread that does not start.

The four roads. `said` duplicates descriptor 2 at its start (the duplicate). On the first three roads it drops
the duplicate, and the pipe's second handle, at its return. On the writer thread's road the duplicate moves into
the writer's closure: where the slot's wait ends at the bound, `said` drops it at its return; where the spawn
fails, the closure and the duplicate drop ahead of the return; where the thread starts, the writer drops the
duplicate when its write ends, which can be after the return. On Linux `said` reads the duplicate's kind once, by
the duplicate's metadata, and takes one of four roads.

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
3. A regular file. The calling thread writes the line whole through the duplicate with `write_all`, and an error,
   such as a full disk or a quota, ends the try.
4. A terminal, a character device, any other kind, a duplicate whose metadata does not read, and a missing
   duplicate keep the writer thread and its slot, byte for byte: where the duplicate cannot be had, the writer
   writes through the standard library's handle of standard error, and where the spawn of the thread fails, the
   slot is freed and nothing is written.

The first three roads start no thread and take no slot. Their bytes go through the duplicate, or the pipe's
second handle, so they take no lock of the standard library's handle of standard error, and no descriptor of
standard error's object stays open behind the call. The health file and status 1 stand on every road.

Why. Under a service unit standard error is the journal's stream socket. A refused start that names threads
which did not start, and a host at its limit of threads or of memory, leave no thread for the writer, so the
line was lost there and an operator read status 1 and the health file's `unhealthy` alone. A write to a regular
file waits on no reader. A write to a terminal can block on flow control, and the bound of the writer thread is
its guard. The send carries `MSG_DONTWAIT` alone: the processes that call the entry run under the Rust
runtime's ignored `SIGPIPE`, where a peer that closed answers an error, as it does for the pipe's road and the
writer thread. The call stands in the host adapter and the choice of road stands in `said`, so the service's
modules take a binding of system calls from no crate.

The adapter's module. `crates/tod-host-os/src/nowait.rs` holds two public functions. `send(socket, bytes)`
takes a borrowed descriptor and the bytes, makes one call of `libc::send` with `libc::MSG_DONTWAIT`, and answers
the count of bytes taken or the call's error as an `io::Error`; it reads no state and keeps none. `open_flag()`
answers `Some(libc::O_NONBLOCK)` on Linux. On every other Unix system `send` makes no call and answers an error of
the kind `Unsupported`; on a system without `std::os::fd`, such as Windows, the module holds no `send`. On every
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

The cases. Three cases of `sv_27_the_listeners_rows` in `crates/tod/tests/serve.rs` stand beside the two landed
cases of the pipe's road, under their `cfg` (Linux, 64-bit), and run the role `stacks` through `stack_command`
with the child's standard output a pipe.

- `a_held_root_is_reported_on_a_socket_without_a_spare_thread` holds the root's lock and gives the child, at a
  limit of 2 stacks of 1 GiB where no further thread starts, one end of a stream socket pair as its standard
  error. The case hands the other end to the guard of the child through `Child::attach` with the capture's bound,
  so `ended()` reads it to its end of stream inside the guard's deadline, with no sleep and no bound of the case's
  own. Expected: status 1, the first mark `fit 0` and the bytes `tod serve: another process holds the root` and
  a line end.
- `a_held_root_is_reported_in_a_regular_file_without_a_spare_thread` does the same with a new file under the
  case's root as standard error, in two rows: at 2 stacks with the first mark `fit 0`, and at 10 stacks with the
  first mark `fit 8`, where the writer thread can start, so a second write of the line shows. In each row the
  file's bytes behind the child's end, read through a handle opened ahead of the child with a bound of the
  line's length and one byte, are that line, and the case's clone of the child's handle stands at the line's
  length, so the line went through the duplicate's shared offset.
- `a_failed_listener_spawn_returns_with_a_full_stderr_socket` gives the child, at a limit of 10 stacks where the
  listener's eight workers start and the thread of the start line does not, one end of a stream socket pair that
  the case filled until a write would block, with the end set nonblocking and then set back, and holds the other
  end open and unread until the child ends. Expected: status 1, the health file `unhealthy` with `listener`, and
  the `flags:` line of `/proc/self/fdinfo` for the case's clone of that end the same behind the child's end as
  ahead of its start, so the socket's open file description keeps its flags.
  It passes on the base, where the line is lost with no wait. It is the one guard of the send's flag: a send
  whose flag is 0 and a socket written by a plain `write_all` each never return on the full socket, and the
  guard of the child fails the case at its deadline. With the change the child ends behind the bound, as in the
  landed case of the full pipe.

The adapter's case. `nowait::tests::a_send_answers_its_count_and_would_block_on_a_full_socket` in
`crates/tod-host-os/src/nowait.rs`, on Linux: `send` answers 5 for the 5 bytes of `line\n` on an empty stream
socket pair, whose peer reads the same bytes; then, on the end filled until a nonblocking write of 4096 bytes
would block and set back to blocking, with the peer open and unread, `send` of 4096 bytes answers an error of the
kind `WouldBlock`.

The seed. With the head's test file laid over the base at `6b60672a` in a scratch copy that changed no other
file, each of the first two cases failed in 20 of 20 runs, each run a process of its own under nextest, at the
line's equality with `""` on the left, the file's case in its row of 2 stacks; the status and the mark held. At
the head each passed in 20 of 20 runs. The third case passed on the base and at the head, in 20 of 20 runs each.
The runs were made again with the test file of the first review round. In a scratch copy of the head whose
send's flag was 0, the third case failed at the guard's deadline of 60 s: `the child of the role stacks ran past
its deadline`.

Limits. What no case of this entry observes: a datagram socket, or a socket whose peer has closed, as standard
error; a send that takes part of the line; that a send which would block is tried again inside the bound (the
full socket's case ends at status 1 either way); a regular file on a full disk; the journal's own socket under a
service unit; a count of the handles of standard error's object behind the new roads, and a caller that holds
the standard library's lock while standard error is a socket or a regular file (the landed cases of both run
over pipes); and any target other than Linux, where both new roads fall to the writer thread. What stays as it
is: a terminal's road, so a terminal as standard error with no thread to spare still loses the line; the writer
thread and its slot; a line for any end other than status 1; the start line's thread (`announce`); every other
writer of the service; the copy of the flag's table in the test support; and standard error closed at the
process's start, which has no road of its own. A regular file's `write_all` holds no bound: a write that blocks,
as on a hung network or user-space file system, holds the calling thread past `run::IDLE`, where the base left
that write to the writer thread and returned at the bound.

The places of landed entries that this entry amends, each quoted as the base holds it:

1. `367-a-refused-start-and-a-loop-s-fault-print-one-line-that-names.md`, the passage on the roads of `said`
   (lines 28 to 37). "Other destinations share one fallback writer slot per process." now reads: "On Linux, a
   terminal, any other kind of standard error, a pipe whose empty write or second open fails, a duplicate whose
   metadata does not read and a missing duplicate share one fallback writer slot per process, and on every other
   target every destination does; on Linux a socket takes the line by sends with `MSG_DONTWAIT` on the calling
   thread inside the same bound, and a regular file by one `write_all` on the calling thread with no bound." "If
   the slot, the writer thread, or the output is unavailable, delivery is not guaranteed." now reads: "For a
   terminal, any other kind of standard error, a pipe whose empty write or second open fails, a duplicate whose
   metadata does not read and a missing duplicate, if the slot, the writer thread, or the output is unavailable,
   delivery is not guaranteed; on Linux a socket that stays full to the bound, a send that fails and a regular
   file's write that fails lose the line as well."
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
   `unsafe` (lines 156 to 163), which #386 narrowed to two with `crates/tod-host-os/src/cache.rs`:
   `crates/tod-host-os/src/nowait.rs` holds `unsafe` too, one block, the third library file of the workspace that
   does.
5. `386-a-start-drops-the-logs-cached-pages-under-a-sole-write-lease.md`, lines 100 to 101: "the module `cache`
   alone stands under `#[allow(unsafe_code)]`" now reads: "the modules `cache` and `nowait` stand under
   `#[allow(unsafe_code)]`, each under its own".

Every landed entry keeps its bytes.
