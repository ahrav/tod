# A stop signal ends the service at the top of its next pass
Area: Service

The service ends at status 0 behind SIGTERM and SIGINT. The lead ruled this line into ticket 223 on 21 and 22
December, on the rows of an outside seat, since issue 456's emptying close runs at the drop of the spool's last
handle and a process that a signal ends drops nothing. A kill stays a kill.

## The form

- `crates/tod-host-os/src/signals.rs` holds one public function, `on_stop(wake)`. It makes a pipe, starts a thread
  that waits for one byte of it, and registers one handler for SIGTERM and SIGINT by `libc::sigaction`, with the flag
  `SA_RESTART` and an empty mask. It answers a function that reads the flag. A second call in one process answers
  `AlreadyExists`.
- The handler swaps one atomic flag to true and, where the flag read false before, writes one byte to the pipe. Both
  acts are safe inside a signal handler. One process writes at most one byte, so its write finds room. The thread reads
  the byte, calls `wake` once and ends. A child that is forked and has not yet called exec shares the pipe and the
  handler. A signal to that child can use the byte, so the thread ends early. Once every read end of the pipe is closed, the
  write of the service's own handler fails with `EPIPE`, since the Rust runtime sets `SIGPIPE` to be ignored before `main`.
  The flag is set all the same. An idle loop then reads it at the end of its period. A host that calls `on_stop` under the
  default action of `SIGPIPE` ends at that write, before its loop reads the flag, and the doc comment of `on_stop` asks each
  host to ignore the signal.
- The handler reads the thread's `errno` first and writes it back last, so a write that fails changes no error that the
  interrupted code is about to read. It does so on Linux, Android, FreeBSD, NetBSD, OpenBSD and Apple's systems, by the
  accessor that each C library has. On another Unix the handler leaves `errno` as its write left it. The case of it runs on
  Linux alone.
- A signal that the kernel hands to a worker of the listener interrupts its send. Linux answers `EINTR` there in spite of
  `SA_RESTART`, since each socket of the listener has a send timeout. The listener therefore writes again after such an
  answer, each time under the time that the connection's own deadline leaves. `an_interrupted_write_goes_on_until_its_deadline`
  of `crates/tod-listener-https/tests/listener.rs` holds it for the handshake and for the answer.
- A receive under the same timeout is interrupted in the same way, and the listener's `Timed::read` hands that error on. Two
  callers ask again: `complete_io` of rustls 0.23.49, the version that the lock file holds, and `read_head`. Each new read
  stands under the time that the connection's deadline leaves. `an_interrupted_read_goes_on_until_its_deadline` of the same file
  holds it for the handshake and for the rest of a body, so a version of rustls that hands the error on turns it red.
- The module holds five unsafe expressions in the build of one target: the zeroed value of `libc::sigaction`, the call of
  `libc::sigaction`, the call of the accessor of `errno`, and the read and the write of `errno`. The write to the pipe goes
  through the standard library's `PipeWriter`.
- `tod::serve::Host` gains the field `stop_asked`, the function that reads the flag. `run::run` calls it at the top of
  each pass, ahead of the first one too, and returns 0 where it reads true. The condition of the loop's idle wait
  stands as it was.
- `run::waking` makes the host's pair of wait and wake over a channel that holds one wake: a wake ahead of a wait or
  inside it ends that wait, and wakes that come during one pass end one wait. The wait also returns at once, each time,
  where every copy of the wake has been dropped.
- `Host::system` builds the host's own values: the record store's system clock, the pair of `run::waking`, the flag
  and its handler, no stop point, `HostFns::system`, the reader's deadline of 5 seconds and its real wait.

Both halves are needed. The loop calls its wait behind an idle pass alone, so a wake with no read of the flag at the
top of a pass leaves a loop with a backlog at work: the seat read returns 63.5 and 88.7 seconds behind the stop. The
read with no wake leaves an idle loop inside its wait: the seat read 3.6 seconds.

On the return the entry waits up to 100 ms for the receipt of the start line, as
`216-a-clean-service-exit-confirms-the-start-line.md` states. Where that receipt is absent it writes the status-1 line
through `serve::said`. It then joins the listener's workers, whose handler holds the producer's handle, and drops the
other handles. The drop of the spool's last handle empties and syncs its log. Arrivals that were answered 202
and that no pass took in stand in the spool's main file, and the next start takes them in.

## The cases

In `crates/tod/tests/deploy_contract.rs`:

- `a_stop_set_behind_a_busy_pass_ends_the_loop_at_the_top_of_the_next_pass`: over two arrivals, the
  stop reads set behind pass 1, 2, 3 or 4 of the first arrival's run, and the log of steps and waits equals that many of
  claimed, started, relayed and finished, with no wait. The store then holds one task that no pass claimed, so no
  further step ran. The next start ends both arrivals.
- `a_stop_that_stands_ahead_of_the_first_pass_ends_the_loop_with_no_pass`: the loop itself, called with a stop that
  stands and an arrival in the spool, returns 0 with no logged step and no wait, and the store holds no event of the
  arrival.
- `a_stop_signal_behind_a_pass_ends_the_host_at_0_with_an_empty_log_and_keeps_each_accepted_arrival`: a child runs
  `Host::system` and holds its first pass open. Three posts are answered 202, the log holds bytes, and the signal
  comes. The child ends at status 0 after that one pass, the log holds 0 bytes, no arrival has an event, and the next
  start leaves one event and one finished task for each.
- `a_request_in_service_at_a_stop_signal_settles_before_the_final_store_health_check`: a connection has sent its
  request but the last byte when the signal comes. The child prints a mark at the loop's read of the stop, and the last
  byte follows that mark. The answer is 202, the child ends at status 0, the log holds 0 bytes, and the next start leaves
  one event and one finished task of the arrival. When the same append kills the producer handle, the answer is 503,
  the health file reads `unhealthy` with `stores`, and the process names the failed producer and exits 1.
- `an_arrival_and_then_a_stop_signal_each_end_an_idle_wait_with_no_period`: the child's wait is the host's own, called
  with the longest period. A post ends the first wait and the signal the second, so an intake whose wake is lost, or a
  handler that sets the flag and does not wake the wait, leaves the child to the case's hang guard.
- `a_wake_ahead_of_a_wait_and_a_later_wake_each_end_a_wait_and_so_does_a_period`: the pair of `run::waking`. That a wait
  stands until its wake is read by `a_wait_with_no_period_stands_until_a_wake_reaches_it`, a unit case of
  `crates/tod/src/serve/run.rs`, over a channel with no room, which takes a wake only while a wait receives.
  `a_wait_with_no_period_ends_where_every_wake_is_dropped`, beside it, reads the wait behind the drop of the last wake.
- `the_host_s_own_values_open_the_two_ends_of_one_pipe_and_no_other_descriptor`: a child compares its table of
  descriptors around `Host::system`. Both ends close on exec.
- `the_host_s_own_read_wait_ends_a_read_that_stands_at_its_deadline`: a child runs `Host::system` with a deadline of 0 and
  a key read that has no answer. The start ends at status 1 with `the key reference: late`.
- `stop_signals_that_cannot_be_set_up_end_a_start_at_status_1_and_a_wrong_line_at_2`: a second set-up in one process. Its
  child also reads the reader's deadline of the first set-up, 5 seconds, and ends that host's own wait by its period.

In `crates/tod-host-os/tests/signals.rs`, `each_stop_signal_sets_the_flag_and_wakes_once_and_ends_no_process` raises
each signal in a child of its own and reads the registered action back: of the flags that POSIX and Linux name,
`SA_RESTART` alone, and no signal in the mask. `a_later_signal_writes_no_byte` keeps the pipe's read end open and finds it
empty behind two later signals. `a_write_that_fails_in_the_handler_leaves_the_thread_s_errno` lets the handler write to a
pipe with no reader. The cases of the service that send a signal send SIGTERM and SIGINT.

`crates/tod/tests/serve_kill.rs` holds `sigterm_ends_a_child_with_no_stop_handler_and_the_next_start_recovers`,
which stood as `the_stop_signal_ends_the_child_by_its_default_action_and_the_next_start_recovers` before this ticket.
Its host is the fixtures' own, which registers no handler, so the case holds SIGTERM as a kill of such a host. The
service's own answer to the signal is held by the cases above, which run `Host::system`.

## Limits

- A signal inside the start is read ahead of the loop's first pass, so the start runs to its end first.
- The bound of a stop is a sum: the rest of the start or of the current pass, up to 100 ms for the receipt of the start
  line, the join of the listener's workers and the close of the stores. Where the receipt is absent, the status-1 line of
  `serve::said` stands ahead of the join. It tries again on a full pipe or socket, and waits for its writer, until 5
  seconds from its call. Its read of the duplicate's metadata, and its write to a regular file where the writer's thread
  does not start, stand outside that deadline, as
  `427-the-status-1-line-is-written-on-the-calling-thread-to-a-pipe.md` has it. The join waits for each connection in service.
  `217-the-working-figures-of-the-listener.md` gives it as up to 40 seconds from the accept and the handler's time for an
  admitted connection. A silent peer holds it for up to 10 seconds, the deadline of a head. The deployment's unit states a
  stop timeout of 60 seconds, by the lead's ruling of 22 December. That is the grace the unit gives, and no promise that
  a stop ends inside it. A unit at a shorter timeout ends a stop behind a stalled
  admitted connection by a kill, with no accepted arrival lost and the log keeping its frames. The seat read 8 of 8 kills at
  a timeout of 3 seconds against a start of 5.
- A unit that signals its whole group, the default of systemd, and an interrupt from a terminal also reach the platform's
  client while the start reads a reference. The client then ends by the signal, the read fails, and the start ends at
  status 1 with `listener`, or `gate` for the anchor. A unit that signals its main process first (`KillMode=mixed`) keeps
  the client.
- Behind the first of these signals each later SIGTERM and SIGINT does nothing, so neither ends a pass or a close that
  hangs. The unit's SIGKILL does.
- After the listener workers join, the entry checks the store handles before returning a clean stop. This includes
  faults from requests that completed after the last pass. A failure inside a handle's destructor comes after this check.
- Where every copy of the wake that `run::waking` returns has been dropped, each wait returns at once and an idle loop
  takes no rest. The service keeps a copy for the loop's life: `Host::system` gives one to the thread of the stop signal,
  and the entry gives one to the listener's handler. So no guard is built for that state. A later caller that drops
  every copy meets it.
- No case holds that wakes which come during one pass end one wait, since a wait answers the same for a wake and for its
  period.
- A port call inside a pass keeps the stop for the rest of that call. The seat read 2.0 seconds with a held run of a
  peer in a process of its own, and the answer of that run is lost with the run.
- A stop between two passes of one run leaves the task leased. The next start takes it over once 30,000 ms of store
  time have passed, as behind a kill.
- Behind a clean return the health file still reads `healthy` under the gone process's id. A reader tells a stopped
  service by the process that the file names.
- A kill inside the close's own checkpoint and the unit manager's own timeout are untested.
- The figures above are the outside seat's rows on its scratch form as the lead read them. No step of this ticket ran
  them.

## The texts this ends or narrows

Each quoted text keeps its bytes where it stands.

- `216-the-service-s-entry-is-library-code-of-the-package-tod.md`: "and 0 where its wait answers that the caller is
  done, which the service's own wait never does". The loop also returns 0 at the top of a pass where the stop reads
  set. The service's own wait still never answers done.
- `456-a-sole-owner-s-last-close-empties-the-spool-s-log.md`: "The emptying close is the drop of the spool's last
  handle, and the service reaches that drop where its loop returns, at the host's wait that answers `Woke::Done`. No
  production code builds that answer today, and no handler of a signal stands in the service's crate or in the host's,
  so a stop of the unit by its stop signal is a kill and leaves the log as a kill does". The handler stands in the
  host's crate, the loop returns at the stop, and a stop signal that the loop reads leaves the log at 0 bytes. No
  production code builds `Woke::Done`.
- The same file: "by its manager's default of 90 s behind the stop signal". The deployment's unit states 60 seconds, which
  also cover the pass, the receipt of the start line, the status-1 line where that receipt is absent, and the join of the
  listener's workers. The rest of that sentence
  stands.
- `427-the-status-1-line-is-written-on-the-calling-thread-to-a-pipe.md`: "with the two modules that allow it, `cache`
  and `nowait`", and "the modules `cache` and `nowait` stand under `#[allow(unsafe_code)]`, each under its own". The
  modules are five, `cache`, `dumps`, `exchange`, `nowait` and `signals`, each under its own attribute.
- The same file: "`crates/tod-host-os/src/nowait.rs` holds `unsafe` too, one block, the third library file of the
  workspace that does." Six library files do: `crates/tod-runner-child/src/status.rs` and those five modules. Of the three
  that came behind `nowait.rs`, `exchange.rs` is issue 491's and holds one block, `signals.rs` holds five in the build of
  one target, and `dumps.rs` holds three. `223-the-sentences-that-the-word-serve-ends.md` gives the command of the count.
- The same file's reading of the crate's role in `216-tod-host-os-joins-the-workspace-eleven-crates.md`, which quotes
  the manifest's `description`: the description also names the stop signals and their one handler, and the end of core dumps.
- SV-30 of the catalog `docs/properties/tod-serve-first-deployment.md` at the commit `91bc08de`: "the stop signal ends the
  process by its default action". A process that `serve::start` runs ends at status 0 at the top of its next pass. A host
  that registers no handler still ends by the default action.
- Issue #223: "No file of the core, the kernel or an adapter crate changes." Two adapter crates change.
  `456-a-sole-owner-s-last-close-empties-the-spool-s-log.md` leaves the clean stop to the deploying ticket, and the lead ruled
  its handler into `tod-host-os`. `tod-listener-https` gains the repeated write, which that handler makes needed.
