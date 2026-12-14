# The kill case plans one kill beyond D + 2C
Area: Invariant tests

Ticket 68 counts D + 2C kills for the planned chunks: one behind the read and each put of every chunk, and
one behind the record commit or the acknowledgement of each chunk in turn. The case also kills the kernel
child of the last window chunk behind its record commit, so that the final restart reads nothing and must
commit the cursor and acknowledge on an empty read. The harness's tally therefore plans D + 2C + 1 kills and
requires each reached, killed and checked. No kill is dropped to make the two counts agree.

Each kernel child is a new process, and the seam counts its calls from 1 for each kind. The first read,
commit and acknowledgement of a child therefore belong to the chunk after the stored cursor, and a put's
ordinal names the put within that chunk. A chunk's `p0` is the stored cursor before it and `p1` its last
delivery. The parent's expected acknowledgement can stand below `p0`: behind a commit kill the cursor has
moved and the acknowledgement has not.
