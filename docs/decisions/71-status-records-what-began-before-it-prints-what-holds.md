# Status records what began before it prints what holds
Area: Operator commands

`tod status` reads the fleet's value for its list of sources, calls `raise_alerts` for each source, where a failed
call stops no other, reads the value again, and prints that second value; every `raise_alerts` call is made before
the first line is printed. So a line prints `recorded=yes` where the note stands as the store shows it, and a second
run in one episode prints the same alert as recorded and leaves one note. A run whose read fails prints no line and
exits 1, so a failed read never prints as an empty fleet. A run that read but could not record an alert prints every
line, each alert as its record stands, and exits 1. `recorded` reflects the second read: a stale-intake or old-work condition that first holds at that read
prints `recorded=no` on a run that exits 0, and a later run records it where the condition still holds with
the same onset when that run raises alerts and its commit succeeds. A source condition whose onset no status
run observes is not recorded; a scheduled `tod status` is the watch of this increment. `tod pause` records the
pause's own alert in its commit.
