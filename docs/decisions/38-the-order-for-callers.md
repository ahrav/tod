# The order for callers
Area: Local blob store

A caller commits a record that names a payload hash only after the put of that hash returned, so a kill between
the two leaves an unreferenced row and every committed record names a stored payload. The crate's
documentation states this order.
