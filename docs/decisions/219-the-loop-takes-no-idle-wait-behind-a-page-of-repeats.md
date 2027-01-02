# The loop takes no idle wait behind a page of repeats
Area: Service

The service's loop waits one idle period, or until a wake, behind a step that reads idle. From this change it
steps again at once behind an idle step that moved the stored cursor of the source `intake` while the cursor
still stands below the spool's last position: the step took in a page whose deliveries all repeat stored keys,
and the spool holds deliveries behind that page. The loop reads the cursor's position ahead of each step and,
behind an idle step, reads it again with the source's last position on the reader handle. The wait stays where
the cursor did not move, where it reached the last position, and where one of these reads fails, so a cursor
that cannot move still waits one idle period a step.

The reason: the intake answers 202 behind each append and signals the loop's wake once for it, and the wakes
that arrive during one step release one wait. Repeats that a sender posted ahead of a new delivery then held
that delivery for one idle period a page of 64, or until the next wake, although a 202 says that the delivery
will be handed to the kernel. Each step that takes no wait moved the cursor toward the spool's last position, so
the loop takes one step a page and waits once the cursor stands there; an append that arrives in that time
extends the walk as new work does.

## The text this narrows

The quoted text keeps its bytes where it stands.

- `216-the-limits-of-the-service-and-its-loop.md`: "Where no task is claimable, or under the pause, the step then
  reads idle and the loop waits one idle period, or until a wake, before it reads the next page." From this
  change that wait holds for a page behind which the spool holds no further delivery, and where the cursor's
  position or the spool's last position does not read; behind a page of repeats with a delivery behind it, the
  loop reads the next page at once. The two sentences before it stand: a seeking pass takes in at most one page
  of 64 deliveries a source, and a page whose deliveries all repeat stored keys stores nothing.
