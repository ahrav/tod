# A write that meets a full log truncates it by a checkpoint and tries once more
Area: Intake spool

This replaces the sentence of "The spool's writes keep the log within the frame bound" that has the refusal hold
until the last handle's close. The engine keeps a log's length when it reuses the log from its start, and the
kernel keeps its handle open, so once the log's length reached the bound every handle answered `LOG_FULL` until
every handle closed, which no holder could bring about. `append` and the advancing `ack` now run their write
transaction through the private `spare`: where the transaction answers `LOG_FULL`, it has ended with no write, and
`spare` runs `PRAGMA wal_checkpoint(TRUNCATE)` on the handle's connection and then the whole transaction once more,
which reads the source's positions and the log's room again under a new write lock. The checkpoint folds the log's
frames into `spool.db` and cuts the log to zero bytes once no reader uses it; it waits for readers and writers up
to the busy timeout. A checkpoint held back past that answers `LOG_FULL`, as does a second refusal, and the
handle goes on; a failed checkpoint fails the handle as another engine error does. The call retries no commit, so
an `OutcomeUnknown` answer stays the caller's. The spool's deliveries and positions stay as they were on every
`LOG_FULL` answer, while `spool.db` can take the checkpointed frames. A repeated or earlier acknowledgement still
takes no write lock.

The case `a_full_log_is_truncated_and_the_write_goes_through_beside_an_idle_handle` holds a second, idle handle
open. While a reader's snapshot holds the checkpoint back, an append and an acknowledgement at the bound answer
`LOG_FULL` and the log keeps its length; once the reader ends, the append takes the next position and the log is
shorter, and an acknowledgement at the bound goes through, both read through the idle handle. On the parent the
append after the reader's end answered `LOG_FULL`. The log-room case holds a reader's snapshot through its
refusals.
