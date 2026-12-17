# Shadow start checks producer access and publish grants
Area: Service

This replaces the startup admission list in `216-the-service-s-entry-is-library-code-of-the-package-tod.md`
by adding two conditions for a healthy shadow/private service.

An intake producer must be able to open the spool while the reader runs. When the reader holds the spool
directory exclusively, a separate descriptor cannot take a shared lock. The service checks once at startup
and reports `unhealthy/spool` if it cannot obtain that lock.

Shadow/private setup creates a scope with an empty publish set. Reopening a scope with a publish grant
would give the worker authority outside that configuration. Startup reports `unhealthy/stores` and leaves
the registered grant unchanged.
