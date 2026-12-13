# The kept connection checks the file again
Area: Intake spool

This replaces the sentence "A first open reuses the base checked under exclusive admission" of "Validate the
first handle without changing a refused directory". After the side-effect-free check passes, `open` turns the
directory lock shared, opens the connection it keeps and, with the close checkpoint held on it, reads the
application id, the layout number and the base again in one read transaction there; it refuses a base that
differs from the one the check read with `Failed` at the check and code 0, and the held checkpoint leaves a
refused file's log as it found it. This holds for a first handle and for a joiner whose check passed, and
`create` compares the base it laid in the same way. The check and the kept connection each resolve `spool.db`
by name, so the second read binds the id, the layout and the base to the file the handle keeps; the mode bits
and the link checks stay bound to the name, under the one-user rule of "One host, one user; the three stores
restore as one unit". A private `enter`, which takes the function that opens the kept connection, lets a unit
test move another spool over the file between the two reads.
