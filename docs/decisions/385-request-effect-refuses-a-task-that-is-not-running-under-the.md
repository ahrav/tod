# request_effect refuses a task that is not Running under the version it read
Area: Tasks, ledger and gate

`Kernel::request_effect` in `crates/tod-kernel/src/ledger/mod.rs` reads the leased task, then the stored
operation. A matching operation past `Intended` returns its id if the task version still matches, even when
the task is not `Running`. A new or replacement intent requires a `Running` task. Before this entry that refusal
was the answer of the row the lease read, whatever the row held by then. The refusals of `plan_step` and
`register_wait` go through `answer_under`, which reads the task row once more and plans again where the row
moved. The refusal of `request_effect` now goes through `answer_under` with the version `leased` read: where the
row still holds it the answer is `IllegalTransition` as before, and where it moved the call plans again from
fresh reads. A fresh plan reads the lease again, so a row that a takeover moved answers `LeaseLost` through the
lease's fence, as `commit_step` and `register_wait` answer.

**The state that reaches the refusal with a live lease value.** Six steps, each legal:

1. a worker claims the task;
2. a `Park` step under that lease answers `Unavailable` and has applied, so the task is `Waiting`;
3. the wait's settlement, a timeout or a completion, returns the task to `Pending`;
4. the task stands `Pending` under the same token: the settlement changes the task's state alone, and the token,
   the holder and the expiry stay as the claim wrote them;
5. the caller, which kept its lease value behind the step's `Unavailable`, asks `request_effect` under it, and
   `leased` grants the read, since it judges the token and the holder and never the state or the clock;
6. another worker's claim past the lease's expiry lands inside that call, at the read of the stored operation.

The worker of `crates/tod-kernel/src/worker/` does not reach the refusal by its own steps: a `Park` or `Finish`
step that answers `Unavailable` ends its run as `Unsettled`, and the run drops its lease value there. A host that
calls the verbs itself, as the roles of `tod-sim` do, reaches it. The verb test
`a_refused_request_checks_its_lease_again_after_a_peer_claims_the_task` of `crates/tod-kernel/tests/verbs.rs`
holds steps 1 and 3 to 6 with a park that answered `Ok`; on the code before this entry it reads
`Err(IllegalTransition)`.

**The cost.** One more `get` of the task row on this refusal alone. Where that read fails the answer is
`Unavailable`, and where the row moves in each of the call's plans it is `Contended`, as for every answer under a
version. The verb test reads the `LeaseLost` answer alone: no case of `crates/tod-kernel/tests/verbs.rs` reads the
fresh plan of a moved row under a lease that still holds, the `Unavailable` answer or the `Contended` answer of
this refusal.

**The two measured lines.** Each stands on a measurement branch whose case the default branch does not hold, and
each read as below on the unchanged kernel and `verdict=pass` with the changed line laid over it:

| Branch | Commit | Case | Seed |
|---|---|---|---|
| `tod/tod-1/outside/explore-rig-seed-search/bet-10` | `be454ce3` | `sim::i4::a_chain_tied_under_itself_blocks_a_send_and_a_finish` | 24879 |
| `tod/tod-1/outside/explore-rig-seed-search/bet-17` | `b082c8f0` | `sim::i1::a_call_on_an_absent_or_another_task_s_record_is_refused` | 16342 |

Each printed `failure: unclassified-error: IllegalTransition` on the unchanged kernel. `sim/seeds.txt` takes
neither seed here: a seed line holds a schedule only with its case, and each enters the list with the ticket
that lands its case.

**What was weighed.** A rule of the rig that takes the refusal where a state inside the call supports it was
weighed against the change of the kernel. It leaves a caller with `IllegalTransition` for a lease that is
already another worker's, where the neighbour verbs answer `LeaseLost`.
