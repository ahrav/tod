# Without its store watch the burst fails unless TOD_P2_WAIVED_ARMS lists store-watch
Area: Invariant tests

The case `acceptance::p2::burst_with_the_kernel_stopped_loses_nothing` of the package `tod` watches the stores'
directories while a producer of its second or third wave runs. For each such producer, `Burst::produce` of
`crates/tod/tests/p2/burst.rs` makes a `StoreWatch` ahead of the child and requires an empty queue behind the
child's exit, so a producer that opens a store fails the case. `StoreWatch` of `crates/tod/tests/p2/shared.rs` is
one Linux inotify queue over the stores' root, the record store's directory and the blob store's directory. The
watch stands on Linux targets alone, and with it its control and the lock `CASES`, which runs the binary's cases
one after the other. The test target `acceptance_p2` is built for Unix targets, so a Unix target other than Linux
builds the case without the watch. On such a target the case fails unless the environment variable
`TOD_P2_WAIVED_ARMS` lists the key `store-watch`.

**The variable.** `TOD_P2_WAIVED_ARMS` holds a list of keys separated by commas. Each key is trimmed of white
space at both ends and compared whole, so `store-watching` is another key, and a key that names no arm waives
nothing. An unset variable, an empty value and a value that is not Unicode each read as a list with no key. The
package 2 acceptance tests alone read the variable. Its one reader is `unwatched` of `shared.rs`, which
`burst::run` calls on every target other than Linux, behind the dispatch of a producer child and ahead of the
case's directory. A producer child ends inside that dispatch, so the case's own process reads the variable once a
run, and a failing run makes no scratch directory. On a Linux target the case leaves the variable unread, and the
watch runs whatever the list holds.

**The key and its arm.** The variable has one key, `store-watch`. It names one arm: the burst case's watch of the
stores' directories while a later producer runs, which stands on Linux targets alone.

**Without the key** the case fails at its start, with a message that names the variable, the key, the case and
the arm:

```text
TOD_P2_WAIVED_ARMS does not list the key store-watch: acceptance::p2::burst_with_the_kernel_stopped_loses_nothing: the watch of the stores while a producer runs: it stands on Linux targets alone
```

**With the key** the case prints one line to standard error and then runs the checks it held before the watch:
its producers, its intake calls, its probes and its end conditions, with no watch, no control and no lock. The
line names the case and the arm in the failure's words. The case formats the line whole, with its line end, and
writes it with one `eprint!`:

```text
passed over: acceptance::p2::burst_with_the_kernel_stopped_loses_nothing: the watch of the stores while a producer runs: it stands on Linux targets alone
```

**Why the case fails.** The watch is the case's one check of a producer's opens, so a run without it passes a
producer that opens the record store. On a target without the watch the case therefore fails, and a run goes on
there only with the key in its environment. The key stands in the run's environment and the line in its standard
error, so a waived run states the check it gave up. A reader on the host reads a run, at one seed, with:

```sh
cargo test -p tod --test acceptance_p2 -- acceptance::p2:: --nocapture 2>&1 | grep -e 'passed over: ' -e '^test result: '
```

Where the result line counts both cases as passed and no other line is printed, the watch ran. A `passed over: `
line ahead of that result line stands for a waived watch. Where the result line counts a failed case, the command
without its `grep` shows the failure's message, which is the message above on a target without the watch and
without the key.

**The variable is package 2's own.** Ticket 244 adds a variable for the acceptance cases of the stores, package
1, and `TOD_P2_WAIVED_ARMS` takes that variable's form and rule: a list of keys, a failure that names the variable
and the key, and one `passed over: ` line where the list holds the key. The key `store-watch` stands in package
2's list alone, since a waiver of one package's arm does not pass for another's. A host that waives arms of the
stores' cases has waived nothing of the burst: on a target without the watch the burst fails until
`TOD_P2_WAIVED_ARMS` lists `store-watch`. The burst reads no other variable for its arm, and no case outside
package 2 reads this one.

**The limit that stays.** One limit of the watch stands on Linux, and no key waives it. An event of the queue
holds its watch, its mask, a cookie and a name, and names no process, so the watch cannot tell whose open it saw:
an open by another process under the same root reads the same as the producer's. Such an open fails the case with
a correct producer, and the producer check's message says so beside each event's path and mask kinds. It passes
no wrong producer, since the check requires an empty queue.
