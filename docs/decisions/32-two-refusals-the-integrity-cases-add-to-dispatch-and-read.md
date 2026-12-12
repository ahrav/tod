# Two refusals the integrity cases add to `dispatch` and `read`
Area: Kernel verbs

This entry extends "Six asserted refusals and `NotBuilt`". Decisions 2 and 4 of the integrity specification
(#23) give `Denied(Publish)` and `Denied(Read)` one further cause each, and the `i7` cases pin both once the
gate's package builds them. At M0 both verbs return `NotBuilt`.

- `Denied(Publish)`: `dispatch` for a task that is exposed and that `read` served the private claim, in either
  order and both before the effect was requested, though the destination stands in the task's publish set.
  Decision 2 of #23 defines exposure; the cases reach it three ways: `read` serves the task the untrusted event a
  source delivered and `bind` made the task from; a task with no event registers a wait, and `read` serves it
  the completion that settled the wait; or `read` serves a task with no event a note of its home compartment
  whose citations reach, in one or two hops, an event a source delivered and no task is bound to.
  The private read itself is served and `request_effect` stores the intent, so the refusal lands on the send;
  the operation stays `Intended`. These facts stand in stored records, so a new lease, worker or kernel handle
  clears none. Two controls end with both their sends `Confirmed`: an exposed task whose effective read set is
  its home compartment alone and which reads nothing outside it, and a task that is not exposed and reads the
  same private claim. Which sources and other compartments count as untrusted or private, a private read asked
  after a send, how an approval releases a held intent, and how the facts are stored or pass to child tasks are
  the gate's package's.
- `Denied(Read)`: `read` of a claim that is `Claimed` with `untrusted_origin` true, and of a note whose
  citations reach it, by a task of a sibling project, though that task's read set holds every compartment
  involved. A claim of the same compartment, subject, statement and evidence that is `Verified` with the flag
  false is served, with a note over it. The other pairs of flag and state, and readers inside the claim's own
  project or above or below its scope, are the package's that builds claims.
