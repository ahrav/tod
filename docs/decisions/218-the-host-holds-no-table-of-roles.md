# The host holds no table of roles
Area: Listener and gate

IAM at the front is the one place of truth for who may do an action (D6 of issue #209). The front authorizes each
method by IAM before it forwards a request, and the host holds no table of roles, no mapping from a principal to
an action and no default caller. An admitted request carries its principal, which no handler reads in this
increment.

What speaks against it: one wide IAM statement at the front admits a role to `operator`, and the host cannot see
that statement or refuse the role. A table on the host would be a second place of truth that the deployment's
stack and the host must keep equal, and the host would still admit whatever the front forwards under a role the
table names.
