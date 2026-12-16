# The working figures of the service
Area: Service

Each figure below is a working figure, which the first deployment's readings replace by a later decision file.

- The idle period, `serve::run::IDLE`: 5,000 ms. After a pass with nothing to do the loop waits this long or until
  a wake.
- The alerts' period, `serve::run::ALERTS_MS`: 30,000 ms of store time between two calls of `raise_alerts`.
- The run limits, `serve::run::LIMITS`: #72's figures of 200 turns, a deadline of 600,000 ms of store time and a
  page of 64. `82-the-worker-is-a-value-its-caller-steps-and-its-relay-answers.md` reads that the limits are the
  caller's working figures, "with no constant for them in `src/`"; that clause ends here, since the service is a
  caller under `crates/tod/src` and holds its figures as the constant `serve::run::LIMITS`.
- The staleness bound of the source `intake`, `serve::setup::STALE_AFTER_MS`: 60,000 ms.
- The old-work threshold: the cursor's constant `PENDING_AFTER_MS`, 60,000 ms.
- The scope's budget, `serve::setup::BUDGET`: a cap of 0, the smallest cap the record admits, since no run of this
  increment spends.
- The region's form: 1 to 32 lowercase ASCII letters, digits and hyphens, the first a letter or a digit.
- The count of leftovers that ends a start where `data` is not found: 8 (`serve::layout::LEFTOVERS`).
