# The store wrapper forwards the four indexed reads
Area: Simulation rig

The record store port gained four indexed reads on the base this change merges: `event_by_delivery`,
`pending_event_summary`, `pending_events_by_correlation` and `open_waits_of_task`. The store wrapper forwards
each through the slot's gate as a store read of its own `Method`, with no keys in its call descriptor, so the
grant table treats it as it treats `get` and `scan`: a fail-before grant is legal and an apply-and-fail grant is
not. Of the two units that grew the port and wrapped it, the second to land forwards the new methods, and this
change is the second.
