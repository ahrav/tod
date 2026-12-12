# Intake admits only an event that a binder can bind
Area: Tasks, ledger and gate

This entry extends the `intake` bullet of "The reference kernel's verb bodies" and the entry "The staged finish,
a completion beside its settled wait, and a handled mark that names its continuation", whose decision 7 needs
each stored completion to reach its wait. Intake refuses an unbound arrival whose stored event would pass
`MAX_BODY_LEN` once a task is bound to it. Binding an event sets its `task` from `None` to `Some`, which adds the
16 bytes of a task id to the body. Each binder (`register_wait`, a step's new wait, `settle_wait` and `bind`) puts
the bound event, and the store answers a body past the limit `Invalid`, so an event stored without that room
could never be bound: every binding answered `TooLarge`, the event stayed `Pending`, and as the first match of
its correlation id in key order it also stood ahead of that id's later completions.

- The check builds the event as the chunk stores it, sets a task on a copy and encodes the copy through the
  public `encode`, keeping none of its bytes. The count is exact, so an arrival whose bound body is
  `MAX_BODY_LEN` bytes long is admitted and one a byte longer is refused. An arrival that names its task is
  charged nothing more, since no binder changes its body.
- The refusal is `TooLarge`, the answer intake gives an arrival too large to store at all. After a chunk of more
  than one arrival answers it, the call reads one arrival for each chunk, so the arrivals ahead of the refused
  one commit and are acknowledged, and the refused one ends the call: it is stored nowhere and the source is
  acknowledged no further. The chunk's payloads stand in the blob store, as they do for every chunk whose commit
  fails, and the arrival stays at the source's position, so the source's later arrivals wait behind it as they
  do behind an arrival too large to store.
- The rule covers new arrivals alone. A store written before it can hold an unbound event without that room; its
  bindings still answer `TooLarge`.
