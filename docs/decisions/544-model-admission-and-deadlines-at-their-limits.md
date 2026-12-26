# Model admission and deadlines at their limits
Area: Model access adapter

This decision replaces the unit-sum rule in `544-a-region-s-budget-admits-a-call-before-its-child-starts.md`.
Admission uses the exact sum of length, framing and output limit. A sum above the greatest `u64` exceeds every
possible regional budget and returns `Invalid` before recording a start. A sum equal to that maximum still fits
an empty region with that budget. The cost quote keeps its saturating arithmetic.

Two rules replace the corresponding parts of `544-a-model-call-starts-the-platform-s-client-as-one-child.md`.
A model reference containing NUL is invalid before admission because a process argument cannot contain NUL.
If the start time plus the deadline exceeds the clock's range, the last representable timestamp is the deadline.
This lets an unfinished attempt time out even when the clock has reached its maximum.
