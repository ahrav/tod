# A clean service exit confirms the start line
Area: Service

This replaces the start-line exit rule in `216-the-limits-of-the-service-and-its-loop.md` and the normal
return rule in `216-the-service-s-entry-is-library-code-of-the-package-tod.md`.
The service starts the output thread before publishing `healthy`. A thread creation error therefore cannot
leave a healthy service with no writer. Only a successful health-file write releases the output thread.

The worker can process events while standard output is blocked. At a normal stop the entry requires the
writer's flush acknowledgment before returning 0. A failed write or an acknowledgment that does not arrive
within 100 milliseconds gives status 1. Requiring the acknowledgment only at shutdown keeps output latency
off the per-event path. Status 0 confirms the line was flushed.
