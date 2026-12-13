# The operator's value types stand in the kernel
Area: Operator commands

`Kernel::status()` returns `FleetStatus { at, paused_at, sources, alerts }`, with `SourceStatus { source, state,
health }`, `StandingAlert { alert, recorded }` and the closed enum `SourceState { Quiet, Busy, Stale, Unreadable,
Paused }` with `as_str()`. They stand in the kernel's `operator` module beside `raise_alerts` and are exported from the
kernel's root, since nothing in the core reads them; the outcome types of the verbs stand in the core, and these are
the values of a host read. Each struct is `#[non_exhaustive]` and built by `new`.

`SourceState::of(health, paused)` keeps `Stale` and `Unreadable` as the health answer gives them and puts `Paused` in
place of `Busy` and `Quiet` where the chain of the cursor's scope is paused, so a pause never hides a broken intake,
and a source whose reads fail never reads as an idle one. It answers `None` for a health state this kernel does not
know, and `status` then answers `Unavailable`; no test can build such a state, so that arm stays unobserved.

The read, in order: the store's clock once, which is `at` and judges every age and alert condition; the store's scope
once, through the gate's `load_store_scope`, for `paused_at` and the pause's alert, built with `expected` set to the
stored record's version less one, where a row out of `Scope::store`'s shape answers `Unavailable`; every
page of `IndexEntry::Source`; then for each cursor in name order `intake_health` as it stands, the chain's pause
through `judged_chain`, the helper `bind` uses, with the store's scope as read once (the chain walk stops at the
store's id before it loads that row, so a cursor whose scope is the store's own, or a chain that reaches it, takes its
pause from that one read), and the two cursor conditions
through `conditions`, the function `raise_alerts` uses, from the health answer's last good check and oldest pending
time and the page's row for the cursor's creation, its two bounds and its stored old-work onset, so the alert and the
printed check age rest on one check; then, for each condition that holds, a read of the note at its id, where an id out of range reads as not
recorded. An old-work alert takes the onset stored in `pending_alert_at` where it is set. `alerts` holds the pause's
alert first, then each source's stale-intake and old-work alerts in name order. The read commits nothing and calls no
`scan`.

The state word and the stale-intake alert read different facts, as the decisions of the long outage state: the health
answer's `Stale` is judged from the newest attempt, good or failed, and the alert from the last good check alone. So
a source whose reads keep failing after an old good check prints `state=unreadable` beside a stale-intake alert.

`Kernel::store_scope_row()` returns the store's scope with its store version through that loader, `None` where no row
stands, for the commands `pause` and `resume` of the package `tod`, so the status read, `bind`, the dispatch mark and
the two commands read one shape of the row.
