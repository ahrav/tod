# One host, one user; the three stores restore as one unit
Area: Intake spool

Producers and the kernel run on one host under one user, and the spool's owner-only modes hold that
boundary. `create` and `open` check names, not open files: the caller keeps the spool directory and its
ancestors in place and writable by the owner alone for each call and for each handle's life, and only this
crate's handles make or replace entries in the spool directory, its engine files among them. A replacement
after `open`'s checks reaches the engine unchecked. The spool, the record store and the blob store are one
unit for restore. For spool-only replacement, follow the timestamp and legacy high-water rules in
"Reserve a separate position range for each creation time". A later spool replaces an earlier one only once no
producer appends to the earlier spool and every one of its sources is acknowledged through its last position;
where the earlier spool is lost, its unacknowledged deliveries are lost with it.
