# A cancel with no task on a laid root is read by its arrival's time, and an absent spool.lock gets a new empty file
Area: Service

Outside plays and measurements met two ends of `docs/runbook/a-start-refused-by-the-word-rows.md` whose act no entry
gave. This entry decides both. A step is a step of that page, and each measured row stands there under "The later rows"
with its commit and its setting.

**The cancel, step 6.** On a laid root `tod cancel` ends at status 1 with `no task stands at the id` for an id that was
never a task, for a task bound behind the copy and for a task whose arrival came behind the copy (`cancel`,
`crates/tod/src/operator.rs`). The line does not tell the three apart, so the operator reads it against the deployment's
record of the cancel. An arrival behind the copy makes it a good end: the laying took the arrival and its task together,
so the laid root holds neither. The cancel covers no later sending of that delivery, which the laid root takes in as new,
under another task id. So the cancel goes with the key of the delivery and its source to whoever owns the deployment at
once, ahead of the start. That hand-over holds back no sender.

Two ends stay a stop. One is an arrival ahead of the copy: the laid root can hold it without its task, and a start can bind
it to a new task id that the cancel does not name. The other is a record that does not show the side.

The arrival's time is when this root, or a root that its data was copied from, first took the delivery in, since a later
sending of it is folded into that arrival (`take_chunk`, `crates/tod-kernel/src/intake/mod.rs`). A time read too late lets
the cancelled work run. The start of the sender's first sending, answered or not, is never behind the arrival. So the
record shows an arrival behind the copy only where it shows each of these five, and a record that lacks one ends in the
stop, whatever the others show:

1. The delivery's key, which is the `id` of the posted body (`arrival`, `crates/tod/src/serve/endpoints/intake.rs`), with
   the source that took it in, beside the task id.
2. The start of the first sending of that delivery to this root or to any root that its data was copied from, directly or
   through other copies, and that no earlier sending can stand. The time of an answer, of a timeout, of a closed connection
   or of a later sending is not that start.
3. That start behind the end of the copy's read back, by more than the rounding of the two times and the error that each
   clock had when it wrote its time. Each time is in UTC or holds its offset. A comparison of the clocks at the recovery
   does not show that error.
4. That start not behind the time at which the cancel was first said by more than the same margin: the task stood by then.
   The cancel's time shows nothing else.
5. No sending of that delivery as answered while the unit stood stopped for the copy, from that stop to the first start
   behind it, as far as the record gives that start: no service answered then. A first sending with no answer in that time
   does not break this.

The record of the copy holds the time of the end of the read back. The time in a copy's name is set ahead of the stop, so a
copy can hold an arrival of a later time. Ticket 630 adds the arrival's time to the record of a cancel, in
`docs/runbook/a-copy-of-the-data-directory.md`. That time does not show the side by itself, since it can be that of a later
sending: for the good end the record has to hold the five. No line and no code gives a command that names the delivery of a
task. The rule was not played.

**The lock file, step 5.** A start on a root with no `spool/spool.lock` ends with
`hold the live spool failed with code 0`, the line that a holder of the spool also gives. A start opens the spool twice
(`open`, `crates/tod/src/serve/wire.rs`), and with no such file the first handle keeps the second out. The case
`shadow_reopen_refuses_a_missing_producer_lock` (`crates/tod/tests/serve.rs`) asserts the refused start, its reason
`spool` and that the start makes no such file. The remedy is the one that
`docs/decisions/161-an-opener-holds-spool-lock-for-the-length-of-open.md` states for a copy: "A copy of a spool directory
carries `spool.lock` or a new empty file of that name." Here it answers a refused start too: with the unit stopped, the
operator makes a new empty file of that name, a regular file of mode 0600 with no second hard link. It belongs to the
user that the service runs as, since a file that this user cannot open counts as absent (`gate`,
`crates/tod-intake-spool/src/lib.rs`). The remedy rests on one root, read at `c3beb43abe59`: its starts were refused with
the file moved away, and a start entered with an empty file there. It claims nothing for a root of another state.
