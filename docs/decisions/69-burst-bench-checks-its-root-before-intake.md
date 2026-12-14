# Burst bench checks its root before intake
Area: Measures

This replaces the scratch-root admission and error display rules in
`69-burst-intake-and-oldest-pending-age-are-measured-the-budget.md`. The bench checks the scratch root before
creating a run: it must be a directory with no group or other write permission. Before opening the spool or
stores, the bench also checks that the new run directory and the root have the same owner. A refusal prints no
measurement; a refused root and an owner mismatch each print a text of its own, apart from a failed creation.
Both checks precede the timed interval. Cleanup still checks the directories at deletion time.

Push, clock and acknowledgement-read errors retain their typed port errors for the caller. The diagnostic
prints only the operation and error kind because a port can include private data in its detail string.
