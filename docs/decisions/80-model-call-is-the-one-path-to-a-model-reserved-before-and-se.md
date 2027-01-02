# model_call is the one path to a model, reserved before and settled after
Area: Kernel verbs

Decision 13 of the specification in issue 72. `Kernel::model_call(lease, run, policy, append, limit)`, in
`crates/tod-kernel/src/model/`, is a host verb and the one caller of `ModelAccess::call` and `quote`. It adds one
verb of the run's side to "Fifteen verbs on one handle, split between the run and the host"
(`7-fifteen-verbs-on-one-handle-split-between-the-run-and-the-ho.md`): the host calls it under the run's lease,
whose read comes first. A caller with no limit passes the largest `Cost`.

- **The caller's duties.** The caller mints a fresh `run` for each run of a task, and makes a run's turns one after
  another. The prefix guarantee of decision 14 holds for such turns: the later request starts with the earlier
  whole. A byte prefix is what the path keeps; whether a provider serves it from a cache is the provider's.
- **A continuation keeps the last recorded request's first part.** By the decision panel's ruling on this pull
  request (decision 14: request n + 1 keeps request n's bytes whole as its prefix), a turn behind a recorded
  request of its run is refused where its instruction text is not that request's first part. Behind the history
  and ahead of every part read and the quote, the path reads the request entry at the highest earlier position
  that holds one, then that entry's manifest blob in the task's compartment, and compares the manifest's first
  part with the blob reference of the policy's instruction text: its content hash, which fixes the text's length
  too, since a manifest names a blob part by its hash alone. Another text is `Contended`, this path's answer for
  a turn that cannot be made as asked: nothing is reserved, no id is minted, nothing is written and nothing is
  sent, and the same call with the request's text goes through. A host that changes its instruction text starts
  a new run, with a fresh `run` and a checkpoint of its own. A run's first turn, and a turn of a run whose
  earlier positions hold no request entry, take any text. The request entry read here names the task, the run
  and the label (`WrongTask` otherwise) and stands in the task's compartment with a stored payload (`Contended`
  otherwise); a manifest blob that is absent or does not decode is `MissingManifest` or `MalformedManifest`, and
  a port failure of that read is its kind alone. By the decision panel's ruling on finding C4 of this pull
  request's review run `20261214-043200-ahrav_tod_157`, the check binds that request whole: the pass that hashes
  the parts for the quote compares its running length and hash, at the count of parts that manifest names, with
  the manifest's `total_len` and `prompt_hash`, and a history that ends short of that count or differs there (a
  row that a host's `record_trace` put at an output id the request left out, a part put again with other bytes)
  is `Contended` ahead of the quote and the reservation, which proves agreement with the stored manifest alone,
  since the rows and that manifest stay writable by a versioned put at the store, as the steps below say.
- **Read authority at each call.** By the decision panel's ruling on this pull request (invariant 4 of issue 1:
  authority is computed from current scope records at each access), the lease read is followed by a judgment of
  the scope chain's read authority over the task's compartment, as `wake_context` judges it. A chain that does not
  read it answers `Denied(Read)` before the quote, with nothing written, no id minted and nothing sent. This step
  is added to the text of issue 80, whose step table lists no read check.
- **Whose entries.** Every entry the walk reads at one of the run's derived ids (the checkpoint, an input, an
  output, a fault or a late output beside an output, a sibling of the free position, and behind the history the
  last recorded request) must name the lease's task, the run and the label of its id. An entry there that names
  another is `WrongTask`, before the quote and before any write. The rule holds for the walk's reads: behind the
  request commit the turn reads its own request row, which must name the turn's task, run, compartment and
  manifest blob (`Contended` otherwise), and the rebuild reads each part's row again and checks its compartment
  and its stored payload.

- **The request.** Its parts are the instruction text, a blob part, then trace entries: the run's checkpoint, each
  earlier turn's input and, where it stands, its output, in order, then the new input. A fault entry is never a
  part. The manifest's breakpoints are the part counts 1 and the part count, so the request that `call` takes
  holds the instruction text's length and the request's length as end offsets.
- **The steps and their commits.** The lease read comes first, as in `begin_run`; a missing checkpoint is
  `NotFound` of its key. The position is the first with no input entry, by key reads. A call whose request cannot
  be encoded is refused in that walk, before the hold and the input: a history whose parts leave the turn's own
  input no place among the 61,676 trace parts that a turn's manifest holds within `MAX_MANIFEST_LEN` at every
  prompt length answers `MalformedManifest(TooLong)` ahead of every part read, the quote, the reservation and
  the input entry, with nothing written and nothing sent. A run whose history stands at that bound answers the
  refusal at every further call and writes nothing, and the host starts a new run, with a fresh `run` and a
  checkpoint of its own. The path reads each stored
  part once and feeds the instruction text, the parts and `append` in order to an incremental hash and a checked
  length sum, so the only whole copy of the request is the rebuild's; it quotes the policy's model, that length and
  the output limit, and above `limit` it returns `OverLimit` with nothing written and no id minted. Then: commit 1,
  the reservation under a correlation id minted for the turn, with `reserve_spend`'s refusals returned as given,
  in the scope of the task row the quote read: each plan of the reservation reads the task again, and a task found
  in another scope or compartment is `Contended` before any write, so the hold and both settles name one scope;
  commit 2, the input entry, after the instruction text and `append` are put into the task row's compartment;
  commit 3, the request entry, through a form of `record_model_request` at the derived id with the same checks,
  then one read of that entry: it must name the turn's task, run and compartment and the manifest blob the turn
  wrote, or the turn is `Contended` before any blob read, and the rebuild uses that same row. The quote reads each
  stored part from the very row whose task, run and label it checked. The rebuilt prompt is sent once, and only where it is the request the turn
  quoted: its length, its whole hash, and its cuts at the instruction text's length and the request's length.
  Otherwise the turn is `Contended`, settles at nothing and sends nothing. This binds the bytes and cuts of this
  send; trace rows stay writable by a versioned put at the store, which decision 39 leaves to a later port change; commit 4, the output entry
  (the answer's cost, the model that served, the policy's instruction version) or the fault entry (the charge,
  the class's fixed name from `ModelFault::as_str`, the policy's two versions); commit 5, the settle by the charge,
  the answer's cost or `ModelFault::charge` of the hold.
- **A late output and the next input exclude each other.** History reads each input before the output of the
  position before it, so an output found absent behind a standing input can never commit later: its own commit
  checks that the next input is absent. The input commit of a turn therefore checks at most the previous
  position's output absent, beside the request, output, late-output and fault ids of its own position, which
  history also reads; a sibling standing there with no input is `Contended` before the reservation, so a damaged
  slot is neither filled nor skipped. A late output is a sibling like the others: a position that holds one was
  answered once, so no second turn takes it. An output commit checks that the next position's input is still
  absent.
  Of an output whose commit landed late and the next turn's input, the first to commit stands: an input that meets
  a left-out output settles at nothing, sends nothing and returns `Contended`, so a new call rebuilds with the
  output; an output that meets the next input goes to the late write, which stores it at the late-output id, and
  the turn settles by the outcome and returns the answer (`80-store-late-answers-outside-prompt-history.md`); an
  output that finds its own id taken settles by the outcome and returns the refused kind with an empty detail. So
  `Contended` always means that nothing was sent, and neither output enters a later prefix. A fault entry is no
  part.
- **A position holds an output or a fault.** By the decision panel's ruling on this pull request, history refuses
  a position that holds both. Derived ids and minted ids share one id space, so a row written outside the turn
  can stand at a faulted turn's output id with no row rewritten, while the kernel's own turn writes one of the
  two. Where history finds a position's output, it reads that position's fault id and its late-output id before
  the output joins the parts; a fault or a late output that stands there (and names the task, the run and the
  label, `WrongTask` otherwise) makes the turn `Contended`, ahead of the quote and the reservation, with nothing
  written and nothing sent. This costs two key reads for each answered position of a turn. The check refuses a
  pair that the walk reads, ahead of the quote. A row put at a sibling id behind those reads is met by the walk
  of a later turn: of an earlier position's ids the input commit checks the previous position's output absent,
  where the walk found none, and the request commit checks no id absent, so such a row stops no send of the turn
  under way, whose prompt bytes it leaves as quoted. Its write side stands in the terminal commit: the output
  write checks the
  position's fault id and late-output id absent beside the next input, the fault write checks the output id and
  the late-output id absent, and the late write checks the output id and the fault id absent, so a turn writes
  one terminal entry at most and never the second row of a pair. A conflict on the next input alone sends an
  answer to the late id. A conflict on a terminal id
  that a row from outside the turn took behind the request commit is a refused write behind the send: the turn
  settles by its outcome and returns the refused kind with an empty detail. The walk of a later turn of the run
  meets the pairs that hold an output: an output that a later store write puts beside a turn's fault or
  late output, and a fault or a late output put beside a turn's output. Where a position holds no output, its
  fault and its late output give the prompt no part, and history reads neither id.
- **Every return after commit 1 settles once.** A failed put, write or rebuild before the send settles at nothing
  and returns its error, and the input stays where it was written. A failed output or fault write settles by the
  outcome and then returns the write's error. A failed settle returns the outcome with the hold's amount as its
  charge. A settle refused before it applied leaves the hold; a settle answered `Unavailable` may have applied, so
  the row holds either the hold or the charge, and the outcome's amount is the conservative one in both cases. A
  hold that another writer removed before the settle is found as no hold: the turn's settle posts nothing and
  counts as failed, and the outcome reports the hold's amount, the same conservative figure, which is no receipt
  of what that writer posted. So `charge` has one meaning here, in the rustdoc of `ModelOutcome` and in "The
  model policy is the host's, and its instruction version names it whole"
  (`80-the-model-policy-is-the-host-s-and-its-instruction-version-n.md`): what the turn settled against its hold,
  and the hold's amount where its settle failed. The public `settle_spend` still answers `Ok(())` for a missing
  row or hold; the turn reads whether its put applied from the same plan and commit. A kill leaves its hold,
  which counts until a settle: the store's kill refuses the handle's own settle too.
- **The lost position, by design.** A turn whose input id another turn took first has lost its position: it
  settles at nothing, writes no trace entry and returns `Contended`, and a new call takes the next position. It
  leaves two commits on the spend row and `append` as an unreferenced blob, so it commits by design (C6). A
  conflict on the entry's own key is the only refusal the write at a given id answers as taken.
- **A port error's kind, never its detail (decision 18).** A port failure of a trace write, a part read or a
  rebuild, and every failed blob put or get the two verbs make themselves, is
  `KernelError::Trace(TraceError::Port(PortError::new(kind, "")))`; every other trace refusal stands as the trace
  gives it. A refusal of the reservation is returned as `reserve_spend` gives it. A `settle_spend` error never
  reaches the caller: before the send the path drops it and returns the earlier error, and after the send it
  becomes the hold's amount as the charge. A failed key read of the checkpoint or of a position's entries is
  `Unavailable`, as the kernel's `load` answers. The trace's own methods (`record_trace`, `record_model_request`,
  `rebuild_prompt`) keep returning the adapter's detail; the kind alone is the model path's rule. A fault's detail reaches no record, blob, payload or
  outcome. The base holds no relay, so no relay arm is added.
- **Answers the two verbs reuse.** `model_call` and `begin_run` return five answers for causes that the rustdoc
  of the variants states for other paths; this entry and the entries it names hold the causes of this path.
  `KernelError::WrongTask`: an entry at one of a run's derived ids names another task, run or label, or, in
  `begin_run`, an operation or a wait of the task stands in a compartment other than the task row's.
  `KernelError::Contended`: beside records that kept changing, a turn that cannot be made as asked, which is an
  instruction text other than the first part of the run's last recorded request, a history whose prefix does not
  give that request's length and hash, a position that holds an output
  beside a fault or a late output, a sibling entry at a position with no input, a task found in another scope or
  compartment than the quote's, or a rebuilt prompt other than the quoted one; each such answer comes before the
  send.
  `TraceError::PromptTooLarge`: in `begin_run`, a refused reservation of the checkpoint's buffer.
  `TraceError::MalformedManifest` and `TraceError::MissingManifest`: the manifest a turn builds, and the stored
  manifest of the run's last recorded request, which the path reads ahead of the quote. The crate-private write
  at a given id reports a conflict on a key that one of its guards checks as `Written::Guarded` with that key,
  for an entry checked absent and for the version of a task or a scope alike, and a fence the store refused as
  `Written::Fenced`.
- **The host parses no byte a run supplied.** The two verbs decide from their typed arguments, the port's typed
  answer (the stop reason, the cost, the model that served, the fault's class) and stored rows. They hash, measure,
  store and send `append`, an output and a stored part, and match on no byte of them.
- **No retry inside.** `model_call` sends once. A recovery other than stop permits a new call under a fresh id and
  a fresh reservation, which the caller makes as a new turn.
