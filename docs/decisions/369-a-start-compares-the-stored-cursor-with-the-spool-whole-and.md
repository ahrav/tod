# A start compares the stored cursor with the spool whole and refuses a finite file size limit
Area: Service

A start of the service checks its root before it serves. This entry adds two refusals to that check, each with
one line on standard error in the form of `367-a-refused-start-and-a-loop-s-fault-print-one-line-that-names.md`:
a stored cursor that the spool does not bear out, which ends the start `unhealthy` with the reason `spool`, and
a file size limit that is finite or does not read, which ends it `unhealthy` with `stores`. Both states passed
the check before. The first lost deliveries that no event holds and then read `quiet` and `healthy`. The second
let a write of the record store meet the limit, which cut a page of the store, and no later start opened that
root.

## The registration's check compares the cursor with the spool whole

The stored cursor of the source says which deliveries the record store has taken in, and the spool's
acknowledged position says which deliveries the spool has let go. The registration's check of
`crates/tod/src/serve/wire.rs` ends in three tests, each ahead of the reads of the references, of the bind and
of the first step:

1. The cursor stands at or under the source's last position, as before.
2. `covered(cursor, acked, last, left)` holds: the cursor stands at or above the acknowledged position, or the
   spool has acknowledged nothing. The reader handle's `acked` and `left` give the two values, and a failed read
   of either ends the start with `spool`, as a failed read of `last` does. A cursor that has taken nothing in
   stands at 0, and a source that has acknowledged nothing reads its base B, so the plain test `cursor >= acked`
   refuses every root between its set-up and its first pass. The base is read with no base in hand: B is a
   multiple of 2^20 and the acknowledged position lies in B to B + 2^20, so it equals B exactly where it is a
   multiple of 2^20 and the source is not at its ceiling with everything acknowledged (`acked == last` and
   `left == 0`). `run.rs` rests on the same fact for its count of appends, and its `POSITIONS` is the 2^20 of
   both. The check reads `left` before `last`: once `left` reaches zero, appends cannot advance `last`.
   A later spool beside a kept cursor of an earlier range is admitted, as
   `67-a-stored-source-row-stands-above-its-base-and-at-or-below-it.md` has it.
3. Each delivery between the acknowledged position and the cursor has an event. `held` reads the `cursor.saturating_sub(acked)`
   deliveries behind the acknowledged position through the port's own read, at most `COMMIT_BOUND` at a time,
   and asks the record store for each one's event by `event_by_delivery`. A delivery with no event ends the start
   with `spool` and the check reads no further; a read that answers another count of deliveries than it asked for,
   or a batch that ends at another position than the read's start plus that count, ends it with `spool`; a failed
   lookup ends it with `stores`. Positions of one spool are
   consecutive, one for each append, so these deliveries are those at or under the cursor, and no delivery above
   the cursor is read.

The two positions alone delay a loss and do not stop it. Where a spool was put back beside a kept record store from
an earlier copy whose last position stands under the cursor, the cursor stands above the last position and the
first test refuses the start. A producer
then appends while the service is down, the last position reaches the cursor, a test of positions passes, and the
take-in acknowledges, and so deletes, every delivery up to the cursor, deliveries that no event holds. The third
test refuses that root at its first delivery with no event.

The lines: `tod serve: spool: <data>/spool: the acknowledged position <acked> stands above the stored cursor
<cursor>`; `tod serve: spool: <data>/spool: the delivery at position <n>, under the stored cursor <cursor>, has no
event`; `tod serve: spool: <data>/spool: the read behind position <at> answers <read> of <count> deliveries and ends
at position <end>`, for a read that answers another count than `<count>` or a batch that ends at another position
than `<at> + <count>`; a failed read of the spool prints the line of a failed read of `last`, and a failed lookup
`tod serve: stores: <data>/records: <the error>`. No line holds a delivery's key or a payload byte. Behind the
first test the cursor stands at or under the last position, and `IntakeSpool` then answers each read with its
full count or with damage, which is a failed read; the line of the read behind a position stands for a reader of
the port that answers a short batch or a shifted window as a success. `IntakeSpool` answers a read that asks for
more deliveries than stand up to its last position with a short batch, which the first test keeps out of the
check.

**The bound of the lookup and its cost on a sound root.** The check reads no deliveries when `cursor <= acked`.
Otherwise it reads up to `cursor - acked` deliveries, makes one lookup per delivery examined and stops at the
first that has no event. On every admitted root the count is `cursor.saturating_sub(acked)`, at most
`last - acked` and so at most 2^20, and on a root whose spool was
put back from an earlier copy it is the copy's count of deliveries under the cursor. The worker
acknowledges behind each commit of at most `COMMIT_BOUND` (30) events, so on a sound root the count is 0 behind a
pass whose acknowledgement landed, and one commit's deliveries, at most 30, for each commit whose acknowledgement
did not land: a kill between the commit and the acknowledgement, or a spool that was busy. A cap at one commit
was weighed and set aside, since a spool busy at two acknowledgements in a row leaves a sound root with more. A
start costs two more reads of the reader handle and, in that case, one read of the spool and at most 30 indexed
reads of the record store for each such commit. A read holds at most 30 arrivals with payloads of at most 1 MiB
each, as the worker's own chunk does. The check writes nothing. The six benches of the measure gate call
`tod::burst::bench`, `tod::footprint::bench`, `tod::recovery::bench` and `tod::print_budget_line`, and none of
them runs a start, so the measure gate's readings hold no figure of this cost. The figure this check feeds is the
start's time to `healthy` under R5 of issue 209's specification, which the first deployment's stages read; this
change measured no start.

**What a start detects of a restore that broke the three stores' unit.** `67-one-host-one-user-the-three-stores-restore-as-one-unit.md`
has the three stores restored as one unit. A start now refuses a record store put back from a copy older than the
spool's acknowledged position, where the spool has acknowledged past its base, and a spool put back from an
earlier copy, with or without appends past the cursor, where a delivery under the cursor has no event. Three
restores pass the check: a record store put back from a copy that holds the same cursor, whose later records of
other kinds are gone with no position to show it; an older blob store, whose missing payloads the registration's
check does not read; and a spool put back from an earlier copy whose last position stands at or above the stored
cursor while each delivery under the cursor has its event, where the deliveries appended after the copy and not
yet taken in are gone with no position to show it. A start that passes the check leaves the rule of entry 67 as it
stands: the three stores restore as one unit.

## A start reads the process's file size limit

A process under a file size limit whose store file reaches the limit cuts a page of the record store, and no
later start opens that root. `tod::serve::host::HostFns` gains a fourth function, `file_limit`, beside `umask`,
and `HostFns::system` names the host's own, `host::file_limit`, which reads `/proc/self/limits` through the pure
parser `host::limit`. The parser reads the soft limit of the first line that opens with `Max file size`: the first
field behind the name. `unlimited` answers `UNLIMITED` (`u64::MAX`), one or more decimal digits that fit a `u64`
answer their value in bytes, and every other form answers `None`. The digits of `u64::MAX` answer `UNLIMITED` too,
and the set-up admits them as no limit. The limit is a function of the host's functions
because a read with no seam would refuse the landed cases that wire a host under a limit on purpose, and the
set-up's cases need an answer they choose.

The set-up refuses every answer other than `Some(UNLIMITED)` with `stores`, behind the mask's check and ahead of
`Layout::make`, with the line `tod serve: stores: the process's file size limit: <n> bytes`, or `tod serve:
stores: the process's file size limit: unreadable`. Through the entry such a start leaves `var`, `var/tod` and a
health file that reads `starting`, then `unhealthy` with `stores`, ends at status 1, makes no `data` on a root
with none and opens no adapter on a built root. `tod load concurrent` and each drill run the set-up on the host's
own functions, so each refuses under a finite limit too: the load prints its line with the word `workload`, and a
drill's world is not built. The deployment's unit sets no file size limit, and the sentence of `AGENTS.md` on
where `cargo nextest run --workspace` passes holds the same condition.

What the check leaves: a limit that is set on a running service from outside, and a limit under the length of the
health file's line, at which the write of `starting` meets the limit ahead of the set-up. In both a write past the
limit sends the process the signal whose default action ends it. Ignoring that signal stays with a later ticket.
A process that writes the root's stores with no set-up reads no limit: the operator commands `status`, `pause`,
`resume` and `cancel` on a free data lease open the stores through `leased` in `crates/tod/src/main.rs`, so a
limit in the operator's shell can cut a page where a write of such a command reaches it. A command sent to the
running service through `/v1/operator` runs in the service's own process, which read its limit at its start.

## The table of a start's states

The closed table of a start's states of issue 209's specification (SV-27 of its catalog) gains two rows, each at
status 1 with no reference read and no bind: a stored cursor that the spool does not bear out, `unhealthy` with
`spool`; a file size limit that is finite or does not read, `unhealthy` with `stores`. The health file keeps its
eight members and its six reason words.

## What this entry ends or narrows

- `304-a-start-refuses-four-states-of-a-root-and-the-set-up-s-syncs.md`: "in the set-up, first the mask,
  then `Layout::make` again" is narrowed: the file size limit is read between the two. "The two reads and the
  sync are one `Copy` value of three plain functions, `tod::serve::host::HostFns`" is ended: `HostFns` is four
  functions, three reads and the sync.
- `219-the-handlers-handles-are-fields-of-the-wired-value.md`: the sentence on the registration's check that
  "reads the source's last position on the reader handle" is extended: the check also reads the acknowledged
  position, what the source has left and, between the acknowledged position and the cursor, each delivery's
  event.
