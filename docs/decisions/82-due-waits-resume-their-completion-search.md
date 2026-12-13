# Due waits resume their completion search
Area: Worker loop

This replaces the rule for failed completion offers in
`82-the-pending-count-bounds-each-source-s-scan.md` and the completion retry state described in
`82-the-worker-keeps-the-submitted-run-and-each-source-s-scan.md`. Keeping a list of failed offers and
draining it before the next source page lets one unreadable wait block unrelated bindings and retirements.

Each take-in continues the source scans and defers the due offer for a correlation ID whose binding or
settlement failed transiently on that pass. Due processing walks open waits in deadline and key order.
When a full correlation page contains no eligible completion, the worker saves its position rather than
treating that page as proof that the wait timed out. A later pass resumes the search. A short page without
a match permits a timeout; settlement still checks the wait in the store. Source scan positions, the due
position and the position within a long correlation search are local to the worker. A replacement starts
from the durable rows and can find the pending completion without its predecessor's memory.

The public `next_work` continues to offer candidates from its first page. The worker uses the same store
indexes and eligibility rules, but may need additional passes to rule out a completion. This distinction
lets source processing continue during a settlement failure and keeps each pass's reads bounded.

These reads do not share a snapshot. A concurrent arrival inserted behind the saved correlation key can be
missed by that walk. A correlation index that keeps adding later unmatched rows can delay that wait and
later due waits; a due index that keeps adding later rows need not wrap. With a finite index, a worker that
continues to receive passes reaches its end. A failed correlation read or settlement releases the due slot.
