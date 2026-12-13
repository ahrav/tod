# A task's facts do not follow the rows it writes, in package 5
Area: Tasks, ledger and gate

Decision 10 of the runner and sandbox specification, by the decision panel's ruling `ask:c8-facts-follow-rows`
(three seats of three), keeps the sentence of "Two facts on a task record what it took in and read, and `read`
commits them" that a wait or an operation one task stores is served to another task of its compartment with no
fact. It settles the tasks, ledger and gate specification's OQ7 for this increment and no further, on three
conditions that this entry binds:

- **The bound is stated, and it is a row's.** Through a row that another task stored, a second task of the
  compartment can take in 24 bytes of a wait, 288 bytes of an operation and the hash of a trace entry or a note,
  beside the numbers of a hold's amount and an entry's cost. A request that names a correlation id also tells a
  run whether any task holds a wait under it. No request serves a blob's bytes by hash. No bound limits the
  count of rows, so the path carries any amount from an exposed task that read private data to a sibling task
  that may send.
- **No run of this increment can use the path against the owner.** Every peer is scripted, and no command of
  the binary starts a run or a worker.
- **The trigger is the specification's blocking condition.** The first ticket that adds a command that runs a
  worker, or that wires a real agent, waits for a pause that stops a worker's claims and a run's calls, for the
  decision panel's ruling on the join of a task's facts across the rows it writes, and for a bound on a task's
  restarts. That ruling also takes the state answers. Since the staged finish of
  `docs/decisions/58-the-staged-finish-a-completion-beside-its-settled-wait-and-a.md`, `register_wait` refuses
  another task's correlation id with `WrongTask`, which shows that the wait exists and not its state. A step's
  completion check still tells another task's settled wait from one that is absent or `Open`, and `settle_wait`'s
  `AlreadySettled` answer returns its exact settled state.

`run_tool` and `ask_person` follow this entry: the wait and the note they store carry no fact of their task, and
`jobs` reads a task's waits and notes with no fact of its own.
