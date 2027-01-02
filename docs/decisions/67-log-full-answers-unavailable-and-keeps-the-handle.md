# LOG_FULL answers Unavailable and keeps the handle
Area: Intake spool

This replaces the kind of the answer in "The spool's writes keep the log within the frame bound", where `append`
and the advancing `ack` answered `Refused` with the detail `LOG_FULL`. The port's `Refused` is a definitive
rejection, and the log's room is a condition that can pass: the last handle's close folds the log into the file
and removes it, and the same write then goes through. A producer that follows the port drops a refused arrival,
so the answer is now `Unavailable` with the same detail, which tells it to keep the arrival and append it again
under the same key. The handle goes on, as after a busy lock, since the transaction ends with no write. No type
of the frozen contract gains a variant; the crate's private `Fault` gains `Full`. `EXHAUSTED` and the refusals
of an arrival's sizes stay `Refused`. A failed read of the log's metadata or header still fails the handle.

The case `a_write_that_could_carry_the_log_past_the_bound_is_refused_before_it_writes` now expects `Unavailable`
for both calls, which failed on the parent, and after a refusal at the bound it drops the last handle, finds the
log removed, and opens a handle that takes the same append at the next position and an acknowledgement.
