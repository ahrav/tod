# Three behaviors of the reference kernel's own choice
Area: Kernel verbs

These three are no contract; the sealed file observes none of them, and the later package named with each fixes
it.

- The `dispatch` call that first meets an outcome it cannot establish stores `Unknown` and returns `Ok` with the
  state `Unknown`; a later call returns `OutcomeUnknown`. Package 4 fixes what the first call returns.
- A failed intake attempt counts as a sign of life beside a good check: `intake_health` judges staleness from the
  later of `checked_at` and the last failure's time, so a long outage of a source reads `Unreadable` while failed
  reads keep arriving within `stale_after_ms` of each other, and `Stale` once the newest attempt, good or failed,
  is older than that bound. Package 8 fixes it.
- The order of `dispatch`'s refusals beyond the contract pair (a cancelled task is refused with `TaskCancelled`
  before the fence is consulted) stands in "A send mark takes three store versions of its operation", which
  places `OutOfRange` in it. Package 4 fixes it.
