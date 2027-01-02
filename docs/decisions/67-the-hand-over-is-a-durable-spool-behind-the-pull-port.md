# The hand-over is a durable spool behind the pull port
Area: Intake spool

A producer hands a delivery over by `append(source, arrival)` on a spool handle, and the kernel's `intake` pulls
from the spool through the `Intake` port as it stands. This closes OQ3 of the M0 contract (issue 1). Accepted
means `append` returned a position: from then on the delivery stands in the spool until an acknowledgement at
or past it commits. An append opens neither the record store nor the blob store and needs no kernel process,
so a stopped kernel stops no producer. The spool keeps every append as a delivery with a position of its own,
also when its key repeats, and the kernel alone drops a repeat, by delivery id. A producer that cannot
establish an append's outcome appends again under the same key. The events of one source are stored in
position order; nothing orders two sources.
