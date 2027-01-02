# The rig's worker makes provider calls and a judge of its own holds each charge
Area: Simulation rig

Issue 773, an addition to the rig of issue 19, behind
`473-a-listed-case-steps-the-kernel-s-worker-over-the-plan-s-rows.md`. Every session spends money by provider calls, and
no role of the rig made one. The case `sim::i6::a_worker_s_provider_calls_are_paid_for_what_they_cost` makes them under
drawn faults, and `charges::Charges` holds each charge against what the provider billed. No line of the kernel changes.

**The port.** `slot_ports` wraps `model_access`, and `Method::Forward` stands behind the other methods, so their draws
keep their values. A grant that fails the call ahead of its effect sends nothing and answers the class `Throttled`, and
so do a crash and a dead slot. A grant that applies and reports a failure sends, keeps the bill, drops the answer and
answers `Unknown`. `submit`, `quote` and `call` pass through. `Engine::sent` hands the engine the correlation id, the bill
and the loss of each call that was sent, and the engine keeps them across a refill.

**The worker.** With `TaskPlan::calls` set, each run first makes two calls, of 64 and 128 bytes at an output limit of 64,
and then asks as before. The peer goes on behind each answer, a refusal too, and repeats none. The in-memory port quotes
320,000 and 384,000 billionths and bills 192,000 and 256,000. Each hired worker has a provider policy whose wait budget is
the largest cost. A step in which a call was asked for acts, also where no version moved. The source's scope has a cap of
1,000,000,000 or of 400,000, under which the second call does not fit behind the first bill. The draw takes the stream
`cap`, and the trace holds it as kind `0x0524`. Every other fixture keeps its cap of 0.

**The judge.** It reads what each applied commit put of the spend rows and the trace entries, the calls that were sent
and the end marks of the worker's passes. It calls no function of `tod-kernel`, neither `Spend::admit` nor
`Spend::settle`, and derives no id from a position. A `request` entry is bound once, when its commit applies, to the newest
open hold of its run. Asked again later, that rule would give a second call's entry to the first hold and hide the defect
of issue 764. The run whose checkpoint was stored last settles its own holds; every other hold is a dead run's.
- **S1.** The first put of a row settles nothing and holds one hold. Each later put adds one hold at the end, or removes
  one and raises the settled sum by 0 or more. Nothing else of the row moves.
- **S2, never sent, no `request` entry.** The hold leaves at 0.
- **S3, a `request` entry and no send.** Its own run settles it at 0. A dead run's hold stands below an age of 60,000 ms
  and then leaves whole. Behind an end entry, which a throttled call writes at 0, it leaves at 0 at any age.
- **S4, sent.** Its own run settles it at the bill, or whole where the answer was lost. An end entry holds that charge.
  A dead run's hold leaves at the cost of its end entry, which is at most the hold. With no end entry it leaves whole from
  that age on. The entry that a start writes beside a whole charge names an input and is no end entry.
- **S5.** The settled sum and the holds stay at or under the scope's cap. At each send one hold has the call's id, and
  its `request` entry stands.
- **S6.** Behind a pass that started a run and met no fault, no hold of an earlier run of the task stands, but one with a
  `request` entry alone that was younger than 60,000 ms when the run's checkpoint was stored.

**The room.** `liveness::PER_CALL`, 30, is the port calls of a pass that relays an answered call. A call refused by the cap
makes 21 with its note to write and 20 beside it. `liveness::PER_HOLD`, 11, is the most that a start makes for one dead
hold. The role asks the engine for them ahead of the pass that spends them, in that pass's phase. A phase's room stops at
two calls with a hold each for every claim that the restart rule grants each planned row, 1,066 a row. No other term moves.

**The control.** With the oracle on, the case passes at each of the seeds 0 to 65,535. The largest count of port calls is
1,763, at seed 10,309. The least room under the liveness bound is 34, at seed 19,026, and the largest room asked for in one
phase is 660. Of the runs, 1,558 met a lost answer, 32,336 a refusal by the cap and 2,033 a hold that its own run left. A
dead hold that was never sent left in 2,230 runs, one whose settle was lost in 226 and one whose end was unknown in 251.
The same rig over the kernel without issue 764 fails at 481 of these seeds, 451 by S2 and 30 by S6.

**The sentence that ends,** in `25-the-rig-interposes-at-the-six-called-ports.md`: "Each slot gets a `Ports` value whose six
fields are wrappers around the in-memory adapters of one `InMemoryPorts` value." Seven are. In
`528-a-run-s-start-clears-the-holds-that-dead-runs-left.md`, "No run of the simulation makes a provider call, so `PER_WAKE`
counts a start beside no such hold." ends in its first half, and so does "No run of the simulation makes a provider call, so
its count of a start stands." in `665-tod-status-prints-each-scope-s-spend-and-a-dead-call-s-charg.md`.

**Two passages of `764-a-position-that-an-open-hold-of-the-run-names-is-taken.md` are set right.**
- "Inside one millisecond the hold is charged whole." An entry that is strictly older than a hold is not that hold's
  request. One that is equal or newer does not show that it is, and no span of time bounds the doubt. Call A stamps its
  request at 100, and the commit is delayed. Another handle settles A's hold, so A's own cleanup commits nothing and the
  reading of 100 stays unstored. Call B reserves the freed position at 90 under the same lease and loses the reply. A's
  request lands, and at the bound B's hold is charged whole, though B was never sent.
- "Those of limit 4 stay true of a row that an earlier build left." Not of two holds that such a build left at one
  position with a `request` entry older than the second and no end. The pass charged both, and it now charges the first.

**Limits.** Each names the promise that it touches.
- **A call whose `request` entry stands and that was never sent is charged whole** once its run is dead and its age has
  reached the bound. This does not keep the words of issue 764, "a call that was never sent is charged nothing". The pass
  cannot tell such a call from one that was sent, and the rig changes no kernel. The control met 51 such charges, in 51 of
  its 65,536 seeds. B's hold of the first passage above is a second road to such a charge, and no case of the rig reaches it.
- **The case makes no `model_call`, no two callers of one run at once and no wait budget that binds.** There it leaves
  unjudged T1 of issue 239, "A scope's settled spend plus its holds never passes its cap", and T11's "a call that was sent
  is stored and charged once". It allows nothing that either forbids.
- **The provider bills what its answer says.** An adapter that breaks the port's rule to report "a failed request under a
  class that charges zero only where it can show that the provider billed nothing for it" is not found here.
