# Burst traces identify source-scoped deliveries
Area: Simulation rig

This replaces the key assignment and repeat trace encoding in
`29-the-burst-cases-their-plan-and-the-probe-step.md`. When both sources receive deliveries, each source's
first delivery uses `k0`. All other originals retain their ordinal keys. This lets the intake case distinguish
a store indexed by delivery key alone from one indexed by source and key, without drawing extra random values
or changing the number or order of pushes.

Each source decision records an original delivery's key and source. A repeat decision names its original by
index in that ordered list. The index distinguishes the two `k0` deliveries, so replay preserves the source of
each repeat.
