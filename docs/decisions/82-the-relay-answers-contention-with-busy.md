# The relay answers contention with Busy
Area: Worker loop

This replaces the dispatch exception in `82-the-worker-is-a-value-its-caller-steps-and-its-relay-answers.md`.
The relay follows #82's error table: every `KernelError::Contended` maps to `RunRefusal::Busy`, including from
`dispatch` after `request_effect` returned the operation ID. The refusal describes the contended call; an earlier
commit of the intent still stands. `Turn::refused` records `Contended`, and `Turn::dispatched` records whether the
relay called `dispatch`. A stored `Unknown` remains an operation state in the reply, distinct from a busy refusal.
