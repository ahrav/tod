# A source row that breaks the layout's rule is damage in every call
Area: Intake spool

The layout keeps each source's row at `1 <= acked <= last`. A file that another program altered can hold a row
outside that rule. `last`, `acked`, `read` and `ack` check the row they read, and `append` checks the row it
raised before it inserts, so each of the five calls answers such a row as damage: `Unavailable`, with the
handle closed and nothing written. Before this entry a `read` or an `ack` compared its position with a `last`
below 1 and answered `Refused`, which told the kernel that its cursor stood past the spool, and an `append`
stored a delivery that no `read` could return. A planted-defect run of the crate's tests found the difference.
