# The record store's contract after review
Area: Ports

This entry adds to "The record store has four methods and one batch commit", "The kill is a crash at a commit
boundary" and "A port's suite asserts what the port's own methods can set up". It narrows the first entry's
failure guarantee, states when a fired kill stays fired, and widens what the suite asserts.

The failure guarantee. `Conflict`, `Fenced` and `Invalid` mean the transaction applied none of its puts.
`Unavailable` says the store could not take the commit, or lost the answer to a commit that may have applied, so
its outcome can be unknown; it covers what `PortErrorKind` splits into `Unavailable` and `OutcomeUnknown`. It
takes precedence over every judged result; a commit the store judges keeps the order validity, then guards, then
puts. The in-memory store returns it from its kill alone, before judging, and applies nothing. A read after an
`Unavailable` that shows the puts proves they applied; a read that lacks them does not prove they never will,
so a caller reconciles through the adapter's own guarantees and through stable ids and guards. This replaces the
earlier rustdoc sentence that every failed commit leaves the store unchanged, which a networked adapter cannot
keep. A put under `Version(u64::MAX)` conflicts even when its key holds that version, so a retry cannot land.

Isolation, the shared view and durability. A commit judges and applies in one atomic step against every other
commit, so a guard on an absent key or on a task's token still holds when the puts land. A commit that returns
`Ok(())` on one handle is visible to every later read and commit on every handle of the store. One scan reads one
committed state, so it holds all or none of an overlapping commit's puts of its kind; separate reads share no
snapshot. Readings of `now` that do not overlap never decrease, across handles too. A read changes nothing, and
an `Err` from a read says nothing about the key. A store that outlives its process returns `Ok(())` only once the
whole commit survives a restart of that store; the in-memory store's rows live as long as the store value, and
its kill models a worker's crash, not the store's. The suite runs on one thread, so it checks neither isolation
nor durability: the ticket of the first persistent adapter adds a test that races two handles on its engine,
one that overlaps a scan with a multi-row commit, and one that reopens the store after an abrupt stop.

What a caller of the suite provides. The suite leaves its rows in the store. A fresh `run` keeps two calls
apart; it reserves nothing against other writers, so every key the suite mints, probed keys included, is unused
when the call starts: a caller runs the suite on a store of its own or keeps other writers clear of those keys.
`other` comes from the adapter's own way of opening a handle. The fence case gives its task a lease whose
deadline is 0, which lies in the past on a store whose clock reads above 0 and equals the reading at 0; a store
whose clock reads 0 still conforms. `Versioned::new` takes any version, 0 included, so a test can build the row it
expects; a store returns only versions its puts stored, each 1 or more.

What the suite asserts beyond the twelve rules' first form: every scan returns its kind only and each key once,
in key order, with cursor keys that differ by case sorted by their bytes; for every kind one record as its
constructor builds it and one with its optional fields, lists and states set, landed by two commits and found by
one scan, then changed under `Version(1)` and refused under a stale `Version(1)` and under `Absent`; a task and a
subject minted with the same id bits keep their own rows; versions past 2; checks against a row that moved on;
empty, guard-only and fence-only transactions; a passing guard before a failing one; failures listed against key
order; a passing update that a later failure rolls back, read back through get and scan; a fence on a lapsed and
on a live lease, on a retired token, on a token the same commit puts, on a task the same commit inserts, after an
unfenced put that lowers or raises the token, and through a second handle that passed the old token; stale puts
and checks from a handle that read the old version; a cached miss and updates in both directions across handles;
oversized transactions of puts alone, of guards alone, with a fence and with a failing guard; versioned puts that
collide; the clock read before the first commit. `RecordKind::ALL` is written by hand beside the enum, and the
build forces only a fixture arm for a new kind. The core's case compares `ALL` with a list of its own and pins the
bound at 64, so a kind added to one list and not the other, a repeated kind or a wrong order fails the case;
adding a new kind to both lists is a manual step.

The in-memory kill has three states: unarmed, armed with a limit, and fired. `kill_after` leaves a fired kill
unchanged, so a crashed handle stays refused. Before the kill fires, a later `kill_after` replaces the limit,
which counts the handle's applied commits since it was made; an empty or guard-only commit counts as one.
