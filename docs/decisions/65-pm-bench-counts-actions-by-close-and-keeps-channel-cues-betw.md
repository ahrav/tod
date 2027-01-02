# PM-Bench counts actions by close and keeps channel cues between steps
Area: Benchmarks

This replaces the miss rule and the channel cue fallback in
`65-pm-bench-keeps-a-seeded-week-by-a-stored-wait-a-ledger-and-a.md`.

A live commitment is a miss if no action for it occurs by 22:00 of its due day.
An early or past-window action before close prevents a miss and counts as a false
alarm. It earns no hit and does not prevent a later on-time or late action from
earning one. This keeps the ticket's miss count separate from its count of wrong actions.

Every channel cue lies strictly between two activity steps of its day. If the
draw fills every slot from opening through the last step, the generator moves
that last step to the first unused non-routine slot. Its former slot becomes
available for a cue. This preserves the step count, the four routine minutes
and the number of random draws.

The host checks that a correlated arrival binds to its announcement's task before
offering settlement. This also checks redeliveries, for which an already-settled
answer alone does not establish which task received the new event.
