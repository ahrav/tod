# The health document counts the spool's unread deliveries
Area: Service

The source object of the health document gains the member `unread`: the count of deliveries that the intake
spool holds for the source and the loop has yet to take in, a number, or null where a read it needs fails. It
is the figure that the `spool` line of `tod status` prints since #370, by one function for both:
`render::unread` takes the source's last position, its acknowledged position and the cursor's position, and
answers the last position less the greater of the other two, saturating at 0, or `None` where one of the three
is absent. `render::spool` calls it for the line, and `Stepper::figures` calls it for the document, so the line
and the document read one figure and no second formula stands beside the first. The member stands last in the
source, behind `append_failure_age_ms`, and the board's first document, built ahead of the loop, holds it as
every later one does. The file `health` keeps its members.

## The read and its cost

`Stepper::figures` reads the acknowledged position by `IntakeSpool::acked` on the loop's handle, behind the
reads of `accepted`, which hands out the last position it read, so `unread` adds no read of the last position.
The cursor's position is `IntakeHealth::position` of the answer of `intake_health` that `figures` already reads.
Each call of `figures`, which `Board::post` makes once a pass beside the statements of the pass's step, makes one
more statement on the spool than before: two in the place of one for a source with 1 to 1,048,575 appends, three
in the place of two for a source with no append, and four in the place of three for a source with 1,048,576
appends, where `accepted` reads the last position a second time behind what is left of the range.
Each runs under the handle's own lock on the loop's thread and takes no write lock of the engine; the listener
appends on its own handle.

The statement is taken because a monitor cannot compute the count from the document: `accepted` is the last
position less the spool's base, neither the cursor's position nor the acknowledged position stands in the
document, and `accepted` less `pending` still counts handled events and dropped repeats. Under a seeking pass that
claims behind each chunk of its take-in, a pass with a task claimable takes at most 30 deliveries ahead of its
claim, so with a peer that takes seconds a run most of a backlog stands unread in the spool, where neither
`pending` nor the age counts it. An independent measurement read it through the listener with a peer of 2 s, 24
posts a second and one new key in 24, for 240 s, on one host with one run for each order, a release build, the
new order as a scratch form and a default branch without #364:

| At the feed's end | The default branch's order | A claim behind each chunk |
|---|---|---|
| unread in the spool | 0 | 2,093 |
| `pending` | 121 | 30 |
| `oldest_pending_age_ms` | 119.2 s | 46.3 s |

No delivery was lost under either order: 240 events, 240 tasks and 240 done tasks in both. On the default
branch's order the same blind spot shows above 32 deliveries a second: at 100 appends a second with one new key
in 100 and a peer of 2 s, for 60 s, in a case that steps the loop in its own process, the document read 1
pending while 3,068 deliveries stood unread.

## A failed read and the limit of one pass

A failed read of the acknowledged position, of the last position, of what is left of the range or of
`intake_health` reads `unread` null. `accepted` reads what is left for a source with no append and for a source
with 1,048,576 appends, and a failed read of it there also reads `accepted` null and `state` `unreadable`.
`state` keeps its rule: it reads `unreadable` for the reads that the entry of #219 names, and a failed read of the
acknowledged position alone leaves it as the other reads give it in the document of that pass, so a watch of
`state` sees no new verdict for a figure that is no health verdict. A busy answer keeps the loop's handle; any
other failure of the read closes it, as it does for every read of the spool, and the loop's check of its faults
behind that pass finds the dead handle and ends the loop with status 1.

The three values come from three reads. The loop's thread alone takes in and acknowledges, so between the reads
of one pass only the last position can rise: `unread` can fall short by the appends that arrive inside the
pass's reads. The next pass counts those deliveries only if they remain unread when it samples the spool.

## The two uses of the name

`unread` of the document and of the status's `spool` line is a count of deliveries. The names of #392 in
`crates/tod/src/serve/run.rs` are of a failed read of the store's scope: `Faults::unread` counts the steps in a
row whose read of the store's scope failed, and `UNREAD` is the bound of 8 such steps at which the loop ends
the host. Neither is a figure of the spool.

## The reader's rule

`oldest_pending_age_ms` counts from the store's time of the oldest pending event, so a delivery that the spool
holds unread has no age. A reader that judges whether the service keeps up with its feed reads `unread` beside
`oldest_pending_age_ms`, and an `unread` that grows from one read to the next is a backlog in the spool whatever
the age reads. This entry sets no threshold and adds no alert: the status's line has none for `unread` (#370),
and a deployment's runbook takes its figures from its own feed.

## The order of the status's reads

`serve::status::read` reads what is left of the source's range ahead of its last position, as
`wire::spool_extent` does by the entry `369-a-start-compares-the-stored-cursor-with-the-spool-whole-and.md`:
once `left` reaches zero, appends cannot advance the last position. An append between the two reads therefore
appears in `last` beside a positive `left`. It contributes to `unread` only if neither the sampled cursor nor
the sampled acknowledgement covers it. The acknowledged position is read behind both extent reads. The order is a ruling of the
campaign's lead for this ticket.

## The sentences this entry ends or narrows

- `219-the-health-document-is-built-by-the-loop-from-its-last-pass.md`: the text "a delivery that the spool
  holds and the loop has yet to take in counts in `accepted` alone, and no member of the document gives the
  spool's backlog or shows a drain" is ended: such a delivery counts in `accepted` and in `unread`, and `unread`
  gives the spool's backlog. A falling `unread` shows the take-in working through that backlog. `unread` reads 0
  once the greater of the cursor's and the acknowledged position reaches the last position, which can come ahead
  of the spool's drained state, `acked` equal to `last`, while an acknowledgement fails. The list of the members
  of `sources` gains `unread`, behind the two members that the entry of #370 added. The sentence "A figure whose
  read fails at a pass reads null in that document, and `state` then reads `unreadable`" holds for the reads
  that it names; a failed read of the acknowledged position reads `unread` null and leaves `state`.
- `370-tod-status-judges-a-service-s-data-directory-as-a-start-does.md`: the sentence "The health document gains
  no `left` and no `unread`: each would add a statement on the spool to every pass, and its `accepted` already
  counts the range's use." is ended for `unread`, which the document now holds at the cost of one statement a
  pass. `left` stays out of the document.
- `392-the-loop-ends-unhealthy-at-the-eighth-failed-read-of-the-sto.md`: the clause "the alerts' raising and the
  health document's figures are reads that the document already shows as `unreadable`" is narrowed: it holds
  for the reads of the figures that the entry of #219 names, and a failed read of the acknowledged position
  reads `unread` null and leaves `state`.
