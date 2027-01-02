# The launcher refuses a bad call and keeps its own checkout
Area: Formal evidence

This entry replaces, for `verification/judges/formal.sh` alone, the rule of "The enrollment's statements come
from its companion issues byte for byte" that the five contract files keep the companion issues' bytes. Round 1
of the review panel on the first ticket found three defects of the launcher. C1: for a relative `$0`, its `cd`
followed `CDPATH`, so it could enter another checkout of the same layout and print that path on standard output.
C2: it replaced itself with cargo, so cargo's own statuses, such as 101 for a failed build and 127 for an absent
command, came back outside the launcher's statuses 0, 1 and 2. C3: it dropped every argument after the row id.
By the decision panel's ruling `ask:c9-launcher-bytes` of 2026-12-11, which the campaign's lead carried, the
launcher takes a new text of eleven lines: a call without exactly one nonempty row id ends with status 2; a
failed `dirname` ends the launcher with status 2; the `cd` clears `CDPATH` and discards its output; and the
runner runs as a child, whose statuses 0 and 1 pass through and whose every other status becomes 2. The launcher
no longer replaces itself with the runner, so a caller that limits the run's time signals the process group. Its
sha256 moves from `78186ab5b7b85e4fb13fca5df0ce7b87259a8de6d0fd0cc473f9af159010e220` to
`2c96fca8b2275a90478fd1276d18193c2b391a2184b153c856787522bb4b4547`. The published companion issue keeps the
earlier text, and no other contract file changes. This commit holds the launcher and this entry alone.
