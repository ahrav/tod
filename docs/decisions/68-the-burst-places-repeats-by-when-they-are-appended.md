# The burst places repeats by when they are appended
Area: Invariant tests

The burst places each repeat in one of three places: inside its original's read, in a later read, and after
an acknowledgement that covered the original. Every later read of the kernel follows the acknowledgement of
the chunk before it, so the second and third places differ by when the producer appends the repeat. A
repeat in a later read is appended in its original's wave and read after the original's acknowledgement. A
repeat after the acknowledgement is appended in a later wave, once the call that acknowledged the original
has returned; the case checks the spool's `acked` after each call, before the next wave is appended.

The draws stand on the kernel's chunk of 30 (`COMMIT_BOUND`, pinned in the test). The first source's first
read holds 1 to 15 distinct bundles and the repeats placed in it, at most 27 deliveries, so the call with
`max` below 30 takes its whole read. At least 31 later bundles stay on the first source, and the call with
`max` above 30 draws its `max` from 31 up to one below the deliveries waiting, so one delivery stays past
`max` and a call that consumed more than `max` fails the exact count. The second source keeps at least one
bundle in each of its first two waves.
