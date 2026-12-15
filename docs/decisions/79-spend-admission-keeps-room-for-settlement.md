# Spend admission keeps room for settlement
Area: Kernel verbs

This replaces the admission rule in `79-reserve-spend-and-settle-spend-hold-a-request-s-spend-and-se.md`.
Each reservation needs a writable version for its put and one for each resulting hold. Otherwise the store
could accept a hold whose settlement would conflict forever. Admission returns `OutOfRange` without writing
if the resulting version plus the hold count exceeds the store's largest writable version. SQLite's signed
version column ends at `i64::MAX`; the in-memory store reaches `u64::MAX`.

An existing spend row must have the compartment of the scope that owns it. If the labels differ, reservation
returns `Unavailable`. Relabelling the row would expose historical charges in the new compartment; appending
under the old label would expose new holds there. Outstanding holds can still settle under their original label.

Before committing a hold or writing a new alert, the plan reads the task again. A renewal can change its
version while leaving it running under the same lease and scope. Parking keeps the token but ends that
eligibility. This check prevents combining an earlier running task with a cap raised only after it parked;
renewals still do not conflict with the reservation's commit.
