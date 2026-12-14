# The long outage reads Unreadable and the stale alert counts good checks
Area: Kernel verbs

This settles the sentence of "The verbs' types are plain values in `tod_core::verbs`" that left to package 8 whether
a failed attempt counts as a sign of life, and the matching item of "Three behaviors of the reference kernel's own
choice". `intake_health` stays as the reference kernel has it, by the decision panel's ruling: `Stale` when the
newest attempt, good or failed, is more than `stale_after_ms` before the store's clock, with the cursor's creation
standing in before any attempt; else `Unreadable` where a failure is stored; else `Busy` with pending events; else
`Quiet`. So a long outage whose failed reads keep arriving within the bound reads `Unreadable`, and `Stale` once no
attempt ran within it.

The stale-intake alert is judged apart, from the last good check alone, or the cursor's creation before one, so a
source whose reads fail for a day reads `Unreadable` and still raises it. The case
`long_outage_reads_unreadable_then_stale` observes both answers beside the one stale note.
