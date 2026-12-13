# model_call is the one path to a model, reserved before and settled after
Area: Kernel verbs

Decision 13 of the specification in issue 72. `Kernel::model_call(lease, run, policy, append, limit)`, in
`crates/tod-kernel/src/model/`, is a host verb and the one caller of `ModelAccess::call` and `quote`. A caller
with no limit passes the largest `Cost`.

- **The request.** Its parts are the instruction text, a blob part, then trace entries: the run's checkpoint, each
  earlier turn's input and, where it stands, its output, in order, then the new input. A fault entry is never a
  part. The manifest's breakpoints are the part counts 1 and the part count, so the request that `call` takes
  holds the instruction text's length and the request's length as end offsets.
- **The steps and their commits.** The lease read comes first, as in `begin_run`; a missing checkpoint is
  `NotFound` of its key. The position is the first with no input entry, by key reads. The path reads the stored
  parts once, joins them with the instruction text and `append` for the request's length and hash, and quotes the
  policy's model, that length and the output limit; above `limit` it returns `OverLimit` with nothing written and
  no id minted. Then: commit 1, `reserve_spend` under a correlation id minted for the turn, whose refusal is
  returned as given; commit 2, the input entry, after the instruction text and `append` are put into the task
  row's compartment; commit 3, the request entry, through a form of `record_model_request` at the derived id with
  the same checks, then the rebuild of that entry and one send of the rebuilt bytes; commit 4, the output entry
  (the answer's cost, the model that served, the policy's instruction version) or the fault entry (the charge,
  the class's fixed name from `ModelFault::as_str`, the policy's two versions); commit 5, the settle by the charge,
  the answer's cost or `ModelFault::charge` of the hold.
- **Every return after commit 1 settles once.** A failed put, write or rebuild before the send settles at nothing
  and returns its error, and the input stays where it was written. A failed output or fault write settles by the
  outcome and then returns the write's error. A failed settle returns the outcome with the hold's amount as its
  charge, and the hold stays. A kill leaves its hold, which counts until a settle: the store's kill refuses the
  handle's own settle too.
- **The lost position, by design.** A turn whose input id another turn took first has lost its position: it
  settles at nothing, writes no trace entry and returns `Contended`, and a new call takes the next position. It
  leaves two commits on the spend row and `append` as an unreferenced blob, so it commits by design (C6). A
  conflict on the entry's own key is the only refusal the write at a given id answers as taken.
- **A port error's kind, never its detail (decision 18).** A port failure of a trace write, a part read or a
  rebuild, and every failed blob put or get the two verbs make themselves, is
  `KernelError::Trace(TraceError::Port(PortError::new(kind, "")))`; every other trace refusal stands as the trace
  gives it. An error of `reserve_spend` or `settle_spend` is returned as that verb gives it. A failed key read of
  an entry is `Unavailable`, as the kernel's `load` answers. A fault's detail reaches no record, blob, payload or
  outcome. The base holds no relay, so no relay arm is added.
- **The host parses no byte a run supplied.** The two verbs decide from their typed arguments, the port's typed
  answer (the stop reason, the cost, the model that served, the fault's class) and stored rows. They hash, measure,
  store and send `append`, an output and a stored part, and match on no byte of them.
- **No retry inside.** `model_call` sends once. A recovery other than stop permits a new call under a fresh id and
  a fresh reservation, which the caller makes as a new turn.
