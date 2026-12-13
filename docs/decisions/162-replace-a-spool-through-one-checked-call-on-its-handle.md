# Replace a spool through one checked call on its handle
Area: Intake spool

This records decisions 12 to 14 of the stores' specification. `IntakeSpool::replacement(dir, now)`, an inherent
method of the spool's handle, makes the spool that replaces the handle's spool. It answers `NowOutOfRange` as
`create` does, then `OpenError::NowNotLater { earlier }` where `now` is less than two milliseconds after the
handle's spool's creation time, both before any path is resolved, and otherwise runs `create(dir, now)` and
returns its answer. `earlier` is the base the handle holds in memory, shifted right by 20 bits. The floor comes
from the handle's own field, so a caller cannot pass a wrong earlier time; the call reads neither spool, runs no
statement on the old one, and answers on a handle that failed. `create` keeps its body and every private
function behind it, and checks no earlier spool. `dir` follows `create`'s rules for a spool directory and stands
outside the old spool's directory.

The floor is two milliseconds. A passed call gives a base of the old base plus 2^21 or more, strictly above the
old spool's ceiling, its base plus 2^20: no position is issued by both spools, and a read of the old spool after
a position of the new one answers `Refused` and changes nothing. The floor is stricter than the word "later" of
`create`'s earlier rustdoc. At one millisecond the new base would equal the old ceiling, and a kernel that read
the replacement too early and went back to an exhausted source would read an empty batch there and delete that
source's unread deliveries by its acknowledgement. `NowNotLater` carries `earlier` as a `Timestamp` and its text
states the floor and holds no path. A spool created in the last two milliseconds under 2^43 has no
replacement: every `now` answers one of the two refusals.

`IntakeSpool::left(source)` answers the source's ceiling less its last position, with the saturating sum that
`append`'s check uses: 2^20 for a source with no append (2^20 - 1 in a spool of the last millisecond under
2^43), one less after each accepted append, and 0 exactly when the source stands at its ceiling. A refused
append and an acknowledgement leave it, and its errors are those of `last`. The reading names one source and
lists none, so "each source" means each source a host names; it is a reading at the moment of the call, and it
reads nothing of the file's size.

The host's order, stated once in the rustdoc of `replacement`: (1) the host watches `left` of each source it
feeds, or meets a producer's `EXHAUSTED`, or meets a refusal of `append` that lasts because of the file's size;
(2) it calls `replacement` on a handle of the newest spool; (3) it points every producer at the new spool, and
each producer appends its kept arrival there under the same key, so that every later append goes to the new
spool; (4) the kernel drains the old spool with its `intake` verb, which acknowledges each chunk after that
chunk's events and cursor commit, until `acked` equals `last` for each source the host feeds; (5) the host
builds a new kernel value over the new handle. The handle `replacement` returns serves one producer, and each
further producer opens a handle of its own on the new spool's directory. Step (4) ends once every append that
started through a handle of the old spool before step (3) has returned, so a delivery that commits late is read
in the drain. Producers move first because an exhausted producer holds an arrival it can append nowhere else;
the floor keeps the two spools' positions apart while both hold deliveries, and the kernel stays on the old
spool until step (5).

The crate leaves four rules to the host, and states the state that follows a broken one. Every producer moves at
step (3): a producer that keeps the old handle appends to a drained old spool, and that delivery stays there
unread. The kernel moves at step (5) and no earlier: a kernel built over the new handle earlier leaves the old
spool's unread deliveries behind a refused read, stored and readable through a live handle on the old spool.
Each spool has one replacement, made on a handle of the newest spool: two calls on one old handle less than two
milliseconds apart give equal or adjacent position ranges. The host names every source it feeds: a source it
does not name is not watched, and step (4) does not wait for it. After a call that failed past its two
refusals, the host takes a new path and a time at least two milliseconds after the failed call's, and leaves the
directory the failed call made unused; a path that existed before the call keeps its use. Where no such time
stands below 2^43, the old spool has no replacement.

No verb, no record and no change of the position formula is added. For an arrival it admits, the kernel
acknowledges through its position after every chunk that commits, so it drains a spool to its end while its
advancing acknowledgements pass. A spool that refuses appends for `EXHAUSTED`, or for its size while an
acknowledgement's smaller reserve still fits, drains by the same calls. Where the file's page count leaves an
advancing acknowledgement no room even with an empty log, `ack` answers `LOG_FULL` and the drain halts there;
making the replacement leaves that answer of the old spool as it stands.

This file answers or replaces sentences of five entries:

- `67-an-exhausted-source-answers-a-pinned-detail.md` holds open whether the position rule takes a high-water
  floor for each source. The answer: the rule stays as it is and takes no such floor.
- `67-reserve-a-separate-position-range-for-each-creation-time.md` and
  `67-one-host-one-user-the-three-stores-restore-as-one-unit.md`: their sentences that have producers resume
  only after the old spool is drained are replaced by the host's order above, in which producers move first.
- `67-a-stored-source-row-stands-above-its-base-and-at-or-below-it.md`: its sentence "`create`'s later `now`
  is the whole replacement rule" is replaced. A replacement is made by `replacement`, two milliseconds later at
  the least, and `create` checks no earlier spool. `left` is a sixth call that answers a row outside the
  stored-row rule as damage, here and in the "each of the five calls" of
  `67-a-delivery-outside-its-source-s-acked-last-is-damage-in-ever.md` and
  `67-a-source-row-that-breaks-the-layout-s-rule-is-damage-in-ever.md`.
- `67-the-spool-takes-six-file-rules.md`: its sentence "`OpenError` has seven reasons" is replaced. `OpenError`
  has eight reasons; `NowNotLater` is the eighth, and only `replacement` answers it, while `create` and `open`
  answer the seven earlier ones.
