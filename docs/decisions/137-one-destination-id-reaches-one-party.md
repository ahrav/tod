# One destination id reaches one party
Area: Tasks, ledger and gate

The build plan's second addition of 12 December 2026 orders, as its rule S14: "Sending a message to anyone other
than the owner is its own authority. It is denied by default and granted per destination." The kernel already
enforces this much, and S14 adds no authority kind, field or check:

- A publish set starts empty and grows by one exact destination id for each grant.
- At each `dispatch` that reaches the publish check the destination id is a member, by byte equality, of the
  publish set of every scope from the task's scope to the root. The state-only answers of an `Unknown`,
  `Confirmed` or `Failed` operation come ahead of that check.
- A failed check returns `Denied(Publish)` before any lookup, commit or send.

So a grant of `tracker` or of `owner` is a grant of neither `mail` nor any other id, and a grant in the task's own
scope alone grants nothing while an ancestor lacks the id.

**The host's rule.** What makes "per destination" mean "per party" is the host's: one destination id reaches one
party or one fixed channel, and an adapter takes no recipient, address or channel from bytes a run chose. No
kernel case can observe the host's rule.

**The bytes.** A message to another party carries the run's bytes with no header and no strip; the envelope and
the strip belong to `owner` alone ("The message rule", `137-the-message-rule.md`).

**Weighed.** An authority kind for a message to another party, which would duplicate what a publish set already
grants one destination at a time and change the frozen contract.
