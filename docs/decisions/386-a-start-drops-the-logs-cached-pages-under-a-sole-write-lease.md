# A start drops the logs' cached pages under a sole write lease
Area: Service

A start obtains write leases before it asks the kernel to drop cached log pages. After it advises the logs,
it opens the stores only if every lease still reports a write lease. The step guards a process that breaks
constraint C6 of the specification of
package 1 (#19), which says that only the engine compiled into the workspace opens a live store: an engine's
shell, or a tool that copies
or hashes a file. It covers the record store, each compartment of the blob store and the spool of the durable
intake (#53).

The step and its callers. A start is one run of `setup::set_up` or of one of the four words, from the root's lock
to the opened stores. The step runs once for a start, in the process that holds the root's lock, behind the
start's checks by name and ahead of the open of every store. `setup::judge` runs it behind `listed` and ahead of
`stores::open_on`, over `stores::main_files(data)` and then the spool's main file, and `setup::open` and
`wire::judged` both call `setup::judge`. Each of its two refusals names an entry, the main file that the step's error
names or the data directory for a failed `main_files`, with the error's text; the reason is `spool` for the spool's
main file and `stores` for every other. `leased` of `crates/tod/src/main.rs` runs it between `stores::lock` and
`stores::open`, over `stores::main_files(root)`, on the road that opens the stores through `stores::open`, and maps
both errors to `Unopened::Failed`, as it maps the open's. The service's entry, `tod load concurrent`,
`tod drill <name>` and a `status` on a service's data directory, which takes `wire::judged`, reach the first, and the
four words on every other root the second; a word on the second road opens no spool. The step is no part of
a store's `open` and no part of `stores::open_on`, since a host may hold many handles of one store in one
process. `wire::open` reaches the step through `setup::set_up`; the producer's `IntakeSpool::open` inside it, the
drill's `holder` and the recovery driver's `drive` do not run it: each is a second handle beside a live one.

The proof. `stores::drop_logs(mains, sole, advise, leased)` takes the host's functions as plain function
pointers, so `crates/tod/src/stores.rs` names no host crate; both callers reach it through `HostFns::drop_logs`,
which hands in the value's own three members. `stores::main_files` first judges the root as `stores::open` does:
a root that is a link, another file or a directory a group or other user can write, and a `records` or `blobs`
entry that is a link or another file, end it with an error, and it lists nothing beneath such a root. Over the
main files in their order (each compartment by name, the record store, the spool) the step first passes by a
store whose log (`-wal`) is absent or holds no byte, with no file opened; a log whose length does not read goes
on to `sole`. For every other store it calls `sole` on the main file and then on the log and keeps both
descriptors: an error ends the step with `stores::Error::Held`, and `Ok(None)` ends it with `Ok`, since nothing
was proven. After obtaining both leases for every nonempty log, it calls `advise` on each log's descriptor in the same order, and
an error ends it with `stores::Error::Log`. Then it calls `leased` on every descriptor it keeps, and `Ok(false)` or
an error ends it with `Held`. Every descriptor closes at the step's return. So a start that the proof refuses has
advised no log, and a refused advice or a lost lease ends a start behind one or more advices. Every advice runs
while the step holds every descriptor it leased, and no descriptor of the step outlives the step. The step reads no
byte of a file, calls no sync and waits for no write.

A write lease of the kernel (`fcntl` with `F_SETLEASE` and `F_WRLCK`) conflicts with another open for reading
or writing, with or without a lock. Linux does not count an `O_PATH` descriptor as a reader or writer: it can
coexist with the lease and cannot read or write the file's contents. While the write lease stands, a conflicting
open waits for release or a forced lease break; a nonblocking conflicting open fails at once with `EWOULDBLOCK`.
Each conflicting open marks the lease as
breaking, so its read back (`F_GETLEASE`) no longer answers a write lease: on Linux 6.18 over XFS a nonblocking
open of the leased file by the holder's own process, or by another, turns the read back to `F_RDLCK`. The read
back behind the last advice ends the start with the store's reason where any open met a lease during the step,
and where the break time passed and the kernel removed or downgraded a lease. If the starting process stalls
past the break timeout, a waiting reader can enter before an advice. Readback then prevents Tod from opening
the stores; it cannot undo advice already issued. The kernel tells a lease's holder of a waiting
open by a signal, `SIGIO` by default, whose default action ends the process; `sole` sets the descriptor's signal
to `SIGURG` (`F_SETSIG`), whose default action ignores it, ahead of the lease. The setting changes no signal's
action and ends with the descriptor. No crate of the workspace installs a handler for `SIGURG`.

The order is lease, advice, read back, release, open. Release is the close of the step's descriptors ahead of the
first store's open, for two reasons. The holder's own open of a leased file is a break like any other, and stands
for the break time. And a close of any descriptor of a file drops the process's record locks on that file, the
engine's among them. So a process that holds an engine connection on the stores' files never runs the step with
the kernel's calls. Both callers meet the rule; a test's process meets it by the functions it hands in, and the
two full literals `fns()` of `crates/tod/tests/serve_parts.rs` and `crates/tod/tests/service/root.rs` hand in
functions that prove nothing.

The lease covers the main file and the log. Every engine connection holds a descriptor of the main file from its
open to its close, whatever locks it holds. The engine's index (`-shm`) is left out: it adds no engine connection,
and behind a kill its lease is refused for a stretch, since the engine maps the index, so a lease on it would
refuse the restart that the step is for. The engine makes an index that no connection holds again at the store's
open. A compartment's log keeps its bytes until a call names that compartment, so each start and each word leases
and advises it again until then.

The starting form was a scratch patch of the second measurement of the ticket (#386): every store proven first,
then the advice, then the release at the function's return. This form differs in six points: it reaches a start
through `HostFns`, where the patch read a switch of the environment; it reads each lease back; it sets the
descriptor's signal, where the patch ignored `SIGIO` for the process's life; it tells a live holder from a call
that proves nothing, where the patch ended the start for both; it leaves the index out; and its calls stand in the
host adapter, where the patch named `libc` in the binary crate.

The three functions of the host adapter. `crates/tod-host-os` holds a module `cache` with three public functions.
`sole(path)` opens `path` read-only with `O_NOFOLLOW` and `O_NONBLOCK`, sets the descriptor's signal and asks for
the write lease: `Ok(Some(file))` holds the lease until `file` drops or the kernel breaks it, an error of the kind
`WouldBlock` answers errno 11 (`EAGAIN`) of the open or of the lease, and `Ok(None)` answers every other refusal
and every system other than Linux. `drop_cached(file)` calls `posix_fadvise` with offset 0, length 0 and
`POSIX_FADV_DONTNEED`, answers `Ok(true)` where the call returned 0 and the system's error for the number it
returned otherwise, and `Ok(false)` on another system. `leased(file)` answers whether `F_GETLEASE` reports a
write lease on the descriptor, and `Ok(false)` on another system. `HostFns` of `crates/tod/src/serve/host.rs` gains
three members for them, `sole`, `advise` and `leased`. `HostFns::system()` names the host adapter's functions
where the feature `host-os` is on and functions that prove nothing (`Ok(None)`, `Ok(false)`, `Ok(false)`) where it
is off, since the test target `serve_parts` builds without that feature. This narrows the sentence of
`304-a-start-refuses-four-states-of-a-root-and-the-set-up-s-syncs.md` on the host's functions, lines 101 to 102:
`HostFns` stays one `Copy` value of plain functions, and these three are members of it.

The binding is `libc`, in the form `crates/tod-runner-child` uses: `libc = { version = "0.2.191",
default-features = false }`, the second dependency of `tod-host-os`, with a comment that names its use. Its reason
in one line: no crate of the lock file wraps the three calls. `libc` 0.2.191 stood among the packages of
`Cargo.lock` with no dependency of its own, so `Cargo.lock` gains one line and no package, and `cargo tree -p libc`
prints one line. Its license is `MIT OR Apache-2.0`, and `cargo deny check` under the kit's configuration passes
with it. That release names no `F_SETSIG` for the workspace's targets, so the module names the kernel's number for
it, 10. The crate's lint line goes from `#![forbid(unsafe_code)]` to `#![deny(unsafe_code)]`, and the module
`cache` alone stands under `#[allow(unsafe_code)]`, as `status` does in `crates/tod-runner-child/src/lib.rs`. Each
unsafe block is one call of the system under a `SAFETY` comment. This replaces two clauses of
`216-the-host-s-clock-and-entropy-stand-in-one-adapter-crate.md`, lines 4 to 5: `tod-host-os` has `tod-core` and
`libc` as its dependencies, and holds `#![deny(unsafe_code)]` with the one module that allows it. It narrows line 20
of that entry: the crate's users now also include the start's step, through `HostFns::system()`. It narrows the
count of files that hold `unsafe` of `83-the-child-process-runner-reads-a-child-s-state-by-one-waitid.md`, lines
156 to 163: `crates/tod-host-os/src/cache.rs` holds `unsafe` too, the second library file of the workspace that does.

The refusal. A start that meets a main file or a log open elsewhere, where that store's log holds bytes, ends as a
start ends where a store does not open: under the service's entry the health file reads `unhealthy` with `stores`
(the record store, a compartment) or `spool` and the status is 1; under a word on the road through `stores::open`,
`tod <word>: the stores did not open` and status 1; a `status` on a service's data directory prints
`tod status: the stores did not open: <refusal>` and status 1, for example
`stores: <records main>: no sole lease stood on <records main> or its log`. The health document keeps its members
and its six reason words. Four refusals are new, each
only where the store's log holds bytes; the first three hold for as long as the other descriptor stays:

1. Beside another process's engine connection that has only read. The record store's open and a compartment's open
   go on beside it without the step, and the spool's open refuses it behind five seconds of retries.
2. Beside a live handle of the spool's own crate in another process, which `IntakeSpool::open` joins without the
   step. A deployment with a producer in a process of its own has that producer close its handle across the
   service's start; the first deployment has no such producer, and a producer that opens behind the start joins.
3. Beside any other process that holds the main file or the log open for I/O or mapped, a copy or a hash among them.
4. Behind any conflicting open of a leased main file or log between the grant of its lease and its read back, by any process
   and the start's own among them, a nonblocking open that failed included: the read back then answers no write
   lease, and the start ends behind its advices.

A file that is a link or that the caller does not own answers "nothing proven", and the store's own open answers
for it. An advice that answers an error ends the start with the store's reason.

What no case shows. No case reads the cached pages of a store's log, and no case has a device refuse a sync; the
kill rows of the
first deployment's chaos stage (#223) show on a host that a kill behind a refused sync ends whole. No case sees a
read or a sync inside the step, which passes no seam. The cases reach the kernel's calls through `HostFns`, the
process's own descriptors and their `lock:` lines in `/proc/self/fdinfo`, and a child of the test binary as a holder and as a
killed owner; they do not reach a file system without leases or a file of another owner. One case of the host
adapter reads the page cache, `drop_cached_leaves_no_page_of_a_synced_file_resident`: over a synced file of its
own, `mincore` counts resident pages above 0 ahead of `drop_cached` and 0 behind it.

`clean_empty_log` of `crates/tod-store-sqlite/src/lib.rs` is no part of the step, since as written it refuses
behind a kill with frames in the log. The comparison of the log with the engine's index at the first use (#347,
#348 and #349) stands beside this step, and neither replaces the other.

Limits:

1. The advice leaves a page that is dirty or mapped when it runs: in the first measurement every page of an
   unsynced commit stayed cached in 71 rows of 95, with no row damaged. On Linux the advice itself starts the
   writeback of the log's dirty pages and waits for none of it, and a page that is dirty, under writeback, locked
   or held elsewhere by the kernel when the drop reaches it stays cached. `drop_cached` answers `Ok(true)` where
   the call answered 0: the kernel took the advice, and the answer names no page that left the cache. The step
   covers the kill inside or behind a refused sync, and no other. It syncs no log ahead of the advice: such a sync
   shut the file system down in 12 rows of 12.
2. The stretch behind the release. A process that waited in its open of a store's file opens it when the step
   releases, and may stand in the store ahead of the store's own open: in the second measurement it was in first in
   20 runs of 30. It reads the log, from the device where the advice dropped its pages, and the spool's own open
   refused beside it in 10 runs of 10, so
   such a start may end with the store's reason. The waiting open also turns the read back to a refusal.
3. A start that refuses does not make the other holder's quit safe: with no drop at all, a second process through
   the engine that holds a store while the refused commit's pages leave the cache costs the store at its quit, 28
   damaged of 28. This entry adds no code for it.
4. A reader with no engine is refused like an engine: a copy or a hash of a store's file at a start, where the log
   holds bytes, ends the start with the store's reason, and a handle of the spool's own crate in another process
   alike. The first deployment takes its copies with the service stopped.
5. A refusal other than `EAGAIN` during acquisition leaves all logs untouched and the start goes on. On Linux
   6.18, `generic_add_lease` checks conflicting opens before checking `/proc/sys/fs/leases-enable`. Even with
   leases disabled, a conflicting reader can therefore produce `EAGAIN` and a refused start. With no conflict,
   a disabled lease request returns `EINVAL`, so the start skips advice and proceeds.
   A condition of the step on a host is that `/proc/sys/fs/leases-enable` reads 1; the host-run lines of the first
   deployment (#223) are where a host shows it. Beside an absent or an empty log the step asks nothing.
6. The step holds two descriptors for each store whose log holds bytes, all at once. Where the process's limit of
   descriptors ends an open, nothing is proven and nothing is dropped.

Standing sentences this entry narrows, by file and line: `crates/tod/src/stores.rs`, lines 6 to 7, whose module
text now adds that the caller holds the root's lock while it runs `drop_logs` ahead of `open` or `open_on`;
`216-the-host-s-clock-and-entropy-stand-in-one-adapter-crate.md`, lines 4 to 5 and line 20, as stated above;
`305-a-root-has-one-owning-process.md`, lines 137 to 139, since a start now reaches `fcntl` and `posix_fadvise`
through the host adapter's `cache`, while the service's own modules name no binding; `83-the-child-process-runner-reads-a-child-s-state-by-one-waitid.md`, lines 156 to 163, as
stated above; and limits 8 and 13 of `293-the-first-use-step-writes-the-log-again-before-it-copies-a-f.md` (lines
305 to 310 and 326 to 341), whose window this step narrows at a start behind a kill.
