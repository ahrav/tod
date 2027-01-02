# The rig's worker makes provider calls and a judge of its own holds each charge
Area: Simulation rig

Issue 773, an addition to issue 19, behind `473-a-listed-case-steps-the-kernel-s-worker-over-the-plan-s-rows.md`. The
case `sim::i6::a_worker_s_provider_calls_are_paid_for_what_they_cost` makes provider calls under drawn faults, and
`charges::Charges` holds each charge against what the provider billed. No line of the kernel changes.

**The port.** `slot_ports` wraps `model_access`, with `Method::Forward` behind the other methods, so their draws keep
their values. A grant that fails the call ahead of its effect, a crash and a dead slot send nothing and answer
`Throttled`. One that applies and reports a failure sends, keeps the bill and answers `Unknown`. The engine keeps each
sent call's quote, bill and loss across a refill. A planted error to a sent call panics, since it tells no bill.

**The worker.** With `TaskPlan::calls` set, each run first makes two calls, of 64 and 128 bytes at an output limit of
64, and goes on behind each answer, a refusal too. The quotes are 320,000 and 384,000 billionths, the bills 192,000 and
256,000, and the wait budget is the largest cost. A step in which a call was asked for acts, also where no version
moved. The stream `cap` draws the source's cap, kind `0x0524` of the trace: 1,000,000,000, or 400,000, under which the
second call does not fit behind the first bill.

**The judge.** It reads the spend rows, scopes and trace entries that each applied commit put, the calls that were sent
and the end marks of the worker's passes. It calls no function of `tod-kernel` and derives no id from a position. The
caps are the fixture's. The run whose checkpoint was stored last reserves, ends and settles; every other hold is a dead
run's. What is known of a hold, its bill too, ends with its removal. A `request` entry is bound by its id, once, when
its commit applies, to the newest open hold of its run. Asked again later, that rule would hide the defect of issue 764.
With the oracle off no clause is evaluated, and the witnesses stay.
- **S1.** A row's first put settles nothing and holds one hold. Each later put removes one and raises the settled sum by
  0 or more, or appends one. Nothing else moves. A new hold names its run and a time since the run's checkpoint.
- **S2, never sent, no `request` entry.** The hold leaves at 0.
- **S3, a `request` entry and no send.** Its own run settles it at 0. A dead run's hold stands below an age of 60,000 ms
  and then leaves whole. Behind an end entry, which a throttled call writes at 0, it leaves at 0 at any age.
- **S4, sent.** Its own run settles it at the bill, or whole where the answer was lost, and never above the hold. An end
  entry holds that charge when its run stores it. A dead run's hold leaves at its end entry's cost, or without one whole
  from that age on. A start may write one `fault` with it, at that amount, which names the hold's own `request`.
- **S5.** The settled sum and the holds stay within the cap, and no put of a scope moves it. At each send one hold has
  the call's id and the provider's quote, its `request` entry stands as first put, and it has no send and no end yet.
- **S6.** A pass that started a run beside an open hold and met no fault stored its checkpoint. Behind it no hold of an
  earlier run of the task stands, but one with a `request` entry alone that was younger than 60,000 ms by then.

**The room.** `liveness::PER_CALL`, 30, is the port calls of a pass that relays an answered call; one refused by the cap
makes 21 with its note to write and 20 beside it. `liveness::PER_HOLD`, 11, is the most that a start makes for one dead
hold. The role asks for them once an ask, ahead of the pass that spends them, and a quiet pass hands its room on to the
next pass and its phase. A phase's room stops at two calls with a hold each for each claim of a row, 1,066 a row.

**The control.** With the oracle on, the case passes at each of the seeds 0 to 65,535, with at most 1,763 port calls, at
seed 10,309, and at least 34 of room under the liveness bound, at seed 19,026. Of the runs, 1,558 met a lost answer,
32,336 a refusal by the cap and 2,033 a hold that its own run left. A dead hold never sent left in 2,230 runs, one whose
settle was lost in 226 and one whose end was unknown in 251. Without issue 764, 451 runs fail by S2 and 30 by S6.

**The sentence that ends,** in `25-the-rig-interposes-at-the-six-called-ports.md`: "Each slot gets a `Ports` value whose
six fields are wrappers around the in-memory adapters of one `InMemoryPorts` value." Seven are. "No run of the
simulation makes a provider call" ends in the files of issues 528 and 665.

**Two passages of `764-a-position-that-an-open-hold-of-the-run-names-is-taken.md` are set right.**
- "Inside one millisecond the hold is charged whole." An entry strictly older than a hold is not that hold's request. An
  equal or newer one does not show that it is, by any span of time. Call A stamps its request at 100, in a delayed
  commit. Another handle settles A's hold, so the reading of 100 stays unstored. On that handle call B reserves the
  freed position at 90 and loses the reply. A's request lands, and B's hold, never sent, is charged whole at the bound.
- "Those of limit 4 stay true of a row that an earlier build left." Not of two holds that it left at one position with a
  `request` entry older than the second and no end. The pass charged both, and it now charges the first.

**Limits.** Each names the promise that it touches.
- **A call whose `request` entry stands and that was never sent is charged whole** once its run is dead and its age has
  reached the bound. This does not keep issue 764's "a call that was never sent is charged nothing". The pass cannot
  tell it from a call that was sent. The control met 51, in 51 seeds. B's hold above is a second road to one.
- **No commit that was refused lands later.** The judge would give an earlier call's late `request` entry to a later
  hold. Over that this does not keep issue 773's "holds each charge against what the provider billed".
- **No `model_call`, no second caller of a run, no wait budget that binds.** This leaves T1 of issue 239, "A scope's
  settled spend plus its holds never passes its cap" and T11's "a call that was sent is stored and charged once"
  unjudged.
- **The provider bills what its answer says.** An adapter that breaks the port's rule to report "a failed request under
  a class that charges zero only where it can show that the provider billed nothing for it" is not found here.
