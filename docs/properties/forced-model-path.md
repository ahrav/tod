# Property catalog: the forced model path

This catalog lists the properties that the forced model path rests on and must hold, so that the implementation and the tests of its three pull requests (PR1 to PR3) reuse one set of checks. It is the companion of the specification "the forced model path", whose issue names it at its commit. The catalog is two files of one commit on a branch of its own; it is a dated document, written on 15 December 2026, and does not land in the default branch. This file, the first file, holds what a ticket cites: the forms, what the three tickets must not break, the proposed obligations (FW, PC, RA, PS), the cases, the files and the planted defects by ticket, and the decision files each ticket owes. The second file, `docs/properties/forced-model-path-existing.md`, holds the implemented claims (EP, EM, ER, ES) with the existing checks named, the decision files cited and the result of the fresh evaluation. Requirement ids (R), invariant ids (T), decision ids (D), unit ids (U), criterion ids (A) and open-question ids (OQ) are the specification's.

The forced model path is the way a run's provider-shaped model request takes through the host. A run sends the request's bytes on its own pipe as `RunRequest::ProviderCall`. The relay calls the kernel verb `provider_call`. The verb reserves the call against the scope's spend cap, stores the body by parts through the trace's manifest, hands the bytes to the model access port's method `forward`, stores the answer or the fault, settles the hold, and releases an answer behind the release guard. Three verbs that start a call for a run, `model_call`, `provider_call` and `run_tool`, refuse under the store's pause.

A record has one of two statuses.

- An **implemented claim** was read in the code and is a claim under test; its record stands in the second file. No test was run and no mutant was tried while this catalog was written, so each existing check is `unaudited`: a reader read that the test asserts the claim and did not show that it fails on a defect.
- A **proposed obligation** is a design statement for code that does not exist yet, with a legal witness and its smallest falsifier; its record stands in this file. It is no fact and no proof.

Implemented claims were read at the default branch's commit `3aa8400` and at the branch of #84 (the relay's model arm, the wait budget and the release guard) at `1a2a3eb`, which was an open pull request then. While this catalog was written the default branch moved to `9479c91`, and #84 then landed on it at `b57e712` with its head `8eb6bfc`; the diffs move no fact the catalog rests on: the default branch gained the stored records of invariant 11 at their second form level, the outcome entries, the walk of a trace entry's causal path with the test file of invariant 11, and the intake's stamp on an event; on #84's branch the charged twin of `model_call` now answers `OutcomeUnknown` in place of `Contended` behind a committed `input` entry, the release guard answers `OutcomeUnknown` for a fresh admission past the transaction's bound, and the relay's rule calls the charged twin in both of its branches. Every landed case this catalog names still stands under its name. The evidence scope is the one recorded in the increment's brief: the settled plan and that brief, the repository, the build plan and its programs, the security policy, the published specifications #1, #72, #189, #196, #209 and #212 and those of the tasks, the ledger and the gate, and the public abstract of the benchmark named for abstaining. The base the three tickets start on also holds #184, which is open at the time of writing. A record that says "on #84's branch" names where it was read; the landed #84 holds the same text for every function and case this catalog names. Places of the code are named by file and by function, type, arm or case, and by no line number, because the base moves.

**Which records were read where.** Each implemented claim's evidence line names where it was read. Read on #84's branch at `1a2a3eb`, which has landed since with its head at `8eb6bfc`: every record of EM and of ER, and ES-8; and every landed case or function that a proposed record names from the model path, the relay, the takeover test file (`acceptance_p5_takeover.rs`), the wait test file (`acceptance_p5_wait.rs`) or the wired world. The records of EP and ES-1 to ES-7 were read on the default branch at `3aa8400`, where the two branches hold the same text but for one derive line of the port's file. **Where a record and the landed code differ, a ticket follows the landed code and says so in its description.**

Check semantics: **always** (holds at every observation while the named faults are active), **always-or-unreached** (holds wherever the state is reached, and a run may never reach it), **sometimes** (at least one run of the check shows it), **reachable** (a test must reach the named state), **unreachable** (the named state or branch is never entered).

Issues: #72 is the specification of package 5, the host's side; #84, which landed while this catalog was written, and #184, which is open, are its tickets on the relay and on a run's task; #209 is the specification of the service, and #215 is its first ticket, which makes `claim` refuse under the store's pause and adds the error `KernelError::Paused`.

Id prefixes: `EP-` the model access port as it stands; `EM-` the kernel's model call path as it stands, with the spend cap, the trace and the release guard; `ER-` the relay and the run's requests as #84 has them; `ES-` the store's pause as verbs read it today; `FW-` the port's `forward` and its suite (PR1, U1); `PC-` the verb `provider_call` (PR1, U2); `RA-` the request and the relay's arm (PR2, U3); `PS-` the pause read (PR3, U4). The records of `EP-`, `EM-`, `ER-` and `ES-` stand in the second file, and those of `FW-`, `PC-`, `RA-` and `PS-` in this one. Ids are stable. A row marked `(added)` was added by the specification to a case of the settled plan.

Names: a *run* is one session of an agent on a task, under a lease; its *peer* is the program at the other end of the run's pipe. A *provider call* is a model call whose request body the run supplied; a *model call* is one whose prompt the host built. The *stand-in* is `InMemoryModelAccess`, the in-memory adapter of the model access port; its logs are `calls()` and, from PR1 on, `forwards()`. A *hold* is a reservation on a scope's spend row, and to *settle the hold* is to replace it with the charge. The *release guard* is the check behind the settle that lets an answer reach its run (`Turn::admit_reply` on #84's branch). The *store's pause* is the pause time on the store's own scope row. The *model path's turn* is the private type `model::Turn`; the worker's public `Turn` is another type. A *kill* is a crash at a commit boundary. The *grader* is the program that accepts a package from a run other than its builder's.

## Surfaces

| Surface | Classification | Implemented claims | Proposed obligations | Pull requests |
|---|---|---|---|---|
| The model access port: `quote`, `call`, `submit`, the stand-in, the conformance suite | mixed: implemented; PR1 adds the method `forward`, one shared set of spent ids and a suite of five rules | EP | FW | PR1 |
| The kernel's model call path: the admission, the reservation and the settle, the trace entries and the manifest, the release guard | mixed: implemented (the guard on #84's branch); PR1 adds the verb `provider_call` | EM | PC | PR1, PR3 |
| The relay and the run's requests: the request and reply values, the model arm, the wait budget, the refusal map, the frame | mixed: implemented on #84's branch; PR2 adds the variant `ProviderCall`, its arm, one kind a run and the twin of the verb | ER | RA | PR2, PR3 |
| The store's pause as verbs read it | mixed: `bind`, the dispatch mark, `publish_denial` and `status` read it today; PR3 adds three readers | ES | PS | PR3 |

No affected surface has trivial invariants.

## Values and conventions of every check

- **Prices.** The stand-in prices 1,000 billionths of a dollar a body byte and 4,000 an output byte, and answers a digest of 32 bytes cut to the output limit. The prices are constants; the seed changes the digest's bytes alone.
- **The fixed inputs of the provider cases.** The policy's output limit is 64, and the bodies are exactly 100 and 200 bytes unless a row says otherwise. So a body of 100 bytes quotes 100,000 + 256,000 = 356,000 and its answer of 32 bytes costs 100,000 + 128,000 = 228,000; a body of 200 bytes quotes 456,000 and costs 328,000. The family's own fixture draws a limit from 8 to 48; at a limit of 32 or less the cost equals the quote, and a settle by the hold would turn no row red. The provider cases therefore fix the limit.
- **The bodies' bytes** are drawn from the case's stream before its first write, so a body is no text and no provider form. A verb or a relay that decoded a body would fail on it.
- **A scripted fault's detail** differs from its class's name, so a `fault` entry whose payload were the detail would turn a row red.
- **"Nothing sent"** means that the stand-in's `calls()` and `forwards()` are both unchanged. A refusal that is asserted with one log alone proves half.
- **"The store equal across the call"** is the family's snapshot form: every stored row and the count of commits are the same before and after.
- **Derived figures.** A limit of 355,999 is one below the quote. A cap of 400,000 holds one quote of 356,000 and not two. A successor's cap of 712,000 holds a dead hold of 356,000 and a new quote. Two tasks that settle 228,000 and 328,000 leave the scope at 556,000. A body of 20,000 bytes is parts of 8,192, 8,192 and 3,616 bytes. A body at the frame's bound, 1,048,577 bytes, is 128 parts of 8,192 bytes and one part of 1 byte.
- **Seeds.** A case of package 5's family runs on #72's seed set, `TOD_SEED` 0 to 63, 4294967296 and 18446744073709551615, and keeps #72's rules for seeded cases: it draws its whole workload before its first write, branches on no seed value, prints nothing on standard output, shows that each fault it places fired, and asserts no wall time.

## The forms the specification names

### The ten steps of one provider call

Each step names the function it reuses, by its name on #84's branch, and what it refuses. A refusal at a step leaves nothing sent.

| Step | What | Reuses | Refusal |
|---|---|---|---|
| 1 | The lease read and the admission snapshot; from PR3 on, behind them, the read of the store's pause | `running` of `crates/tod-kernel/src/leases/mod.rs`; `turn_admission` of `crates/tod-kernel/src/model/mod.rs`; `load_store_scope` of `crates/tod-kernel/src/gate/mod.rs` | `LeaseLost`, `TaskCancelled`, `Denied(Read)`, `TooLarge`, `Contended` and the lease read's other refusals (`NotFound`, `NotLeased`, `IllegalTransition`); from PR3 on, `Paused`, `Unavailable` |
| 2 | The run's checkpoint stands and names the task and the run | `run_entry` | `NotFound`, `WrongTask` |
| 3 | The position: the first with no `request` entry of the run. Ahead of the quote the verb reads the position's `output` and `fault` ids; the request commit checks both absent again (step 6) | `run_entry_id` | `WrongTask`; `Contended` where an `output` or a `fault` stands at the position |
| 4 | The quote, from the body's length and the policy's limit | the port's `quote` | the outcome `ModelOutcome::OverLimit` above `limit`: nothing written, no id minted |
| 5 | Commit 1: the hold, under a minted correlation id | `reserve_placed` of `crates/tod-kernel/src/spend/mod.rs` | `Denied(Budget)`, with one alert note at the first denial under a version of the scope's row; `Contended` |
| 6 | The body's parts are put as blobs, then the manifest, each part checked against its hash. Commit 2: the `request` entry, whose payload is the kernel's own hash of the manifest's bytes, under the fence and the admission's guards, with the position's `output` and `fault` ids checked absent; from PR3 on, the check of the store's scope row | `Kernel::request_blob` of `crates/tod-kernel/src/trace/mod.rs`; `Turn::admit` for the label `Request`, the model path's one request commit | `LeaseLost`, `TaskCancelled`, `Contended`, a failed put; `Contended` ahead of the commit where the blob store answers another hash for the manifest than the kernel's own; from PR3 on, `Paused`, and `Unavailable` where the row cannot be read again. Each settles the hold at nothing |
| 7 | The one send, of the bytes the run handed over | the port's `forward` | none: the outcome is the return value |
| 8 | Commit 3: the `output` entry (the answer's body, its cost, the model that served) or the `fault` entry (the class's name, the charge). An answer over 1,048,577 bytes is the fault `Unknown`, charged the hold | `Turn::settle` of `crates/tod-kernel/src/model/mod.rs`, the one function reused for steps 8 to 10; it writes the entry through `write_entry_at` of `crates/tod-kernel/src/trace/mod.rs` | a refused write settles by the outcome |
| 9 | Commit 4: the settle by the charge | `Turn::settle`, which settles through `settle_applied` of `crates/tod-kernel/src/spend/mod.rs` | a failed settle reports the hold's amount as the charge |
| 10 | For an answer alone, the release guard: one check-only commit on the fence, the task's version and each scope row of the chain | `Turn::settle`, which calls `Turn::admit_reply` with `Turn::holds` for an answer alone, as #84 landed them | `LeaseLost`, `TaskCancelled`, `Denied(Read)`, `OutcomeUnknown`: the run reads the refusal and no byte of the answer; the entry and the settle stand |

An answered call applies five commits: four that put and the guard. A faulted call applies four and takes no guard. The store counts the guard as an applied commit, as the landed case of a funded model turn counts six for `model_call`.

### What the relay answers a `ProviderCall`

Every row but the class `Invalid` is the model arm's or the landed refusal map's, unchanged; an answer over the bound differs in the verb, which stores it as the fault `Unknown`. The last column says whether a request may have left the host for the call, and what was charged; a reply's tag alone does not tell a run.

| The verb's outcome | The relay's reply | The run | Sent, and charged |
|---|---|---|---|
| an answer | `Model(bytes)` | goes on; a refused answer is handed over and the run then ends `ModelRefused` | sent; the answer's cost |
| a fault of class `Throttled` or `Overloaded` | `Refused(Recover(BackOff))` | goes on | may be; 0 |
| a fault of class `TooLong` | `Refused(Recover(Compact))` | goes on | may be; 0 |
| a fault of class `Server` or `Unknown`, and an answer over the bound | `Refused(Recover(Retry))` | goes on | may be; the whole hold |
| a fault of class `Invalid` | `Refused(Invalid)` | goes on | may be; 0 |
| a fault of class `Unauthorized` | none | ends `ModelStop` | may be; 0 |
| the outcome `OverLimit`, under the wait budget | `Refused(Quiet)` | goes on | not sent; nothing |
| `Denied(Budget)`; from PR3 on, `Paused` | `Refused(Denied)` | goes on | not sent; nothing |
| `Denied(Read)` | `Refused(Denied)` | goes on | ahead of the hold: not sent. At the release guard: sent, stored and charged, the answer withheld |
| `Unavailable` | `Refused(OutcomeUnknown)` | goes on | ahead of the send, PR3's unreadable pause row among those: not sent. Behind the send: the records decide |
| `OutcomeUnknown`, at the release guard | `Refused(OutcomeUnknown)` | goes on | sent once; stored and charged once; the answer withheld |
| `Contended` | `Refused(Busy)` | goes on | not sent; a hold, where one stood, settled at nothing |
| `LeaseLost` | none | ends `LeaseLost` | ahead of the request commit: not sent. At the release guard: sent, stored and charged |
| `TaskCancelled` | none | ends `Cancelled` | as for `LeaseLost` |
| `WrongTask` | `Refused(WrongTask)` | goes on | not sent |
| `NotFound`, `TooLarge`, a failed write of the trace | `Refused(Invalid)` | goes on | a failed request commit: not sent. A failed terminal write behind the send: sent, and settled by the outcome |
| the other kind's request, or either kind under a worker with no policy | `Refused(Invalid)`, no verb called | goes on | not sent; nothing read or written |

Three tags stand on both sides of a send: `Refused(Invalid)`, `Refused(Denied)` and `Refused(OutcomeUnknown)`. `Refused(Invalid)` is the tag of every refusal that no other tag names; it tells a run that the call was not served and nothing of the cause. `Refused(Busy)` and `Refused(Quiet)` always mean that nothing was sent. For an unreadable pause row the tag `OutcomeUnknown` overstates: nothing was sent, and a hold, where one stood, was settled at nothing.

### The kill sites of one answered call

A kill is a crash at a commit boundary. One answered provider call of a 100-byte body:

| Kill ahead of | The spend row | The trace and the blobs | The stand-in's `forwards()` |
|---|---|---|---|
| commit 1, the hold | no hold | nothing | empty |
| commit 2, the request entry | one hold of 356,000 | no entry; the manifest and the body's part may stand as unreferenced blobs | empty |
| commit 3, the terminal entry | one hold of 356,000 | the `request` entry alone; the answer's blob may stand unreferenced | one entry: the provider may have billed |
| commit 4, the settle | one hold of 356,000 | the `request` entry and the `output` entry (228,000) | one entry |
| the guard | no hold; `settled` 228,000 | the `request` entry and the `output` entry | one entry; the run read no answer |

A successor begins a run with a new id and asks again under a new reservation. Its call is answered where the cap holds the dead hold and the new quote: under a cap of 712,000 at the first four sites, and at the guard's site 228,000 + 356,000 = 584,000 fits it too. The dead call stays as it stands (D11).

### How to read one call from the trace

A deployment holds no log of what an adapter sent, and no stored record pairs a hold with its call: a hold holds a correlation id, an amount and a time, and a trace entry holds no correlation id. So a reader classes one call, a run id with a position, from the trace alone:

| `request` entry | Terminal entry | Class | What a reader may say |
|---|---|---|---|
| absent | absent | known not sent | nothing left the host for this position |
| stands | absent | unknown | the body the manifest rebuilds may have been sent and billed; the bill is at most the call's quote. This also covers a request commit that applied with nothing sent behind it |
| stands | a `fault` of a class charged 0 (`throttled`, `overloaded`, `too-long`, `invalid`, `unauthorized`) | rejected, or refused unsent | billed nothing, by the port's first sentence; the bytes may never have left the host |
| stands | a `fault` named `server` or `unknown` | failed, bill unknown | charged the whole hold, which bounds the bill. An answer over the bound reads the same as a lost reply |
| stands | `output` | complete | the answer's bytes and its cost stand |

What the spend row adds and cannot add: a standing hold shows that some call of the scope was not settled, and a reader cannot name the call. The kill sites 2, 3 and 4 leave the same spend row. A task's metered cost, the sum of its entries' costs, is exact where every `request` entry has a terminal entry and a lower bound otherwise; the upper bound adds the quote of each such request, from the body's length in the manifest and the limit of the policy version the entry names. The scope's `settled` can stand above the sum of its entries' costs and never below.

### The length of a part

The source's own example is a session of 200 turns of about 4,000 bytes a turn in which each body begins with the one before. Stored bytes by form: 80.4 MB by whole copies; 1.90 MB by parts of 4,096 bytes; 1.98 MB by parts of 8,192 bytes (1.63 MB of parts and 0.35 MB of manifests at about 34 bytes a part); 2.63 MB at 16,384 bytes; 7.32 MB at 65,536 bytes; 0.8 MB by references to events, the form of the project's plan. 8,192 stands within a twentieth of the least and makes half the store calls of 4,096. One call makes one put and one read a part, one put of the manifest and one put of the answer, 2n + 2 blob calls for n parts: 4 for a body of 100 bytes, 76 for 300,000 bytes (37 parts) and 260 at the frame's bound (129 parts). These counts hold for a body that crossed a frame; the verb sets no bound on a body (R8), and the manifest's own bound of 1 MiB would refuse a far longer body only after its parts were put. A body of no bytes is a manifest of no parts; a body of 8,192 bytes is one part. A manifest is at most 160 bytes and 34 a part by its type's stated bound, 4,546 bytes at 129 parts; an encoded blob part takes 33. So one run that shares no part stores at most its turn cap times a body of 1,048,577 bytes with that manifest, and as much again for the answers: about 401 MiB at #72's working turn cap of 200.

### The forms taken

Four forms that the design held as pairs are fixed (D3, D9), each as a compiled sketch of the tickets took it.

1. **The settle (PR1).** The verb reuses the landed settle whole (`Turn::settle`): it writes the terminal entry, settles the hold and, for an answer, calls the release guard. Its branch for a late output is never taken in a run of one kind.
2. **The request commit (PR1).** The verb commits its `request` entry through the model path's one request commit (`Turn::admit` for the label `Request`), so PR3's check has one place for `model_call`, its charged twin and `provider_call`.
3. **The turn's policy (PR1).** The turn's policy is a `ModelPolicy` with an empty instruction text, made from the provider policy's two versions.
4. **The twin's fault (PR2).** The twin's fault holds the class in place of the recovery.

A ticket that finds another form smaller says so in its description and asks before it takes that form.

The figures. Production lines are those of a sketch of each ticket that compiled on #84's branch with no test and no suite: about 245 for PR1, with the suite's 55 to 84 lines stated apart, about 176 for PR2 and about 34 for PR3. They replace the settled plan's estimates of 365 to 400 (the suite included), 95 and 45. PR2's count stands above its estimate because the model arm's answer branch moves into a function both arms share and the worker's policy becomes a value of two kinds.

## What the three tickets must not break

Each row is a change that breaks an implemented claim of the second file while every existing case stays green, since every existing case calls `model_call`, asks `RunRequest::ModelCall` or reads a pause through `bind` and the mark. The last column is the state a new case must reach to see it. The weight column weighs the unseen break, so it can differ from the weight of the record itself.

| Record | Weight | The smallest change that breaks it unseen | What a new case must reach |
|---|---|---|---|
| EP-3 | high | `forward` inserts its id into a set of its own | a `call` under an id that `forward` spent, and the reverse |
| EP-4, EP-13 | high | `forward` takes the pending fault ahead of the spent check, or takes the shape while a fault is pending | reached by no case (the section on rules that no case observes): a spent forward with a fault armed; a fault and a shape armed together under `forward` |
| EP-2 | high | `forward` builds its output without the cut to `max_output`, or prices another length | a forward at a limit below 32; a case at 32 or above does not see it |
| EP-1 | high | `quote` reads a count that a forward moves | one quote before forwards and one after them |
| EP-15 | high | a "nothing was sent" assertion reads `calls()` alone | each refusal of `provider_call`, and each pause refusal of PR3, read through both logs |
| EP-15 | high | a test wrapper's `forward` records less than its `call` (`Quotes::invoked` and its last answer, `Kept`'s read of the hold, each `Returned` log, `FullAnswer`'s padding) | the wrapper's record read for a forward, so that a case that reads it does not pass empty |
| EP-10 | high | in the verb, a fault of `forward` settled by another amount than `charge(hold)` | one class charged zero (PC-11) and one fault charged the hold, the answer over the bound (PC-12), through `provider_call`, with `settled` grown by `charge(hold)`. The other classes at the verb are reached by no case (the section on rules that no case observes): the landed settle, reused whole, holds the charge by class |
| EP-17 | high | an adapter's `forward` answers a zero-charge class behind a send it cannot show unbilled | a real adapter; no case at the stand-in relates a class to a send |
| EM-7 | high | the verb commits its `request` entry through `write_entry_at` in place of `Turn::admit`, so a takeover, a cancel or a revocation between the hold and the request commit still sends | a claim, a cancel or a revocation planted between the hold and the request commit |
| EM-6 | high | one early return behind the hold (a part's put, `request_blob`, the manifest's put) leaves by `?` with no settle at nothing | reached by no case (the section on rules that no case observes): a failed blob call behind the hold on a live store, with no hold standing and `settled` unchanged |
| EM-19, EM-20 | high | the answer is returned with no call of `admit_reply`, or the guard gets a transaction other than the admission, or the terminal write or the settle gains the fence | a takeover and a revocation inside a `provider_call` |
| EM-2, EM-3 | high | the verb quotes one length and forwards another, or forwards ahead of the hold or of the request commit | inside the hook of a forward: the hold under the forward's id at the quote of the body's length, and the `request` entry standing |
| EM-13, EM-14 | high | the manifest holds a whole hash of other bytes, or lists the parts out of order; `request_blob` accepts both, since the length still agrees | a rebuild of a body of several parts that differ pairwise |
| ER-3, ER-5 | high | the provider arm calls its verb outside `Rule::call`, or with the largest limit, or keeps a sum of its own | a provider call under an open wait of the run: the quote above the rest is quiet; a served one starts read and plan and joins the one sum (RA-7's added row). A faulted one is reached by no case (the section on rules that no case observes) |
| ES-2 | high | the commit checks the store's row only where a row was read (`Expect::Version` alone) | the first pause of a store, planted between the read and the commit, for each of the three verbs |
| ES-1 | high | a reader takes the loader's error as "not paused" | a failed `get` of the store's row and a row in another shape, for each verb, with nothing sent, reserved or provisioned |
| ER-9 | high | `Paused` joins the `Invalid` group of `map`; the `refusal` of the wired world's bare driver fixture keeps its wildcard | the relay's reply to a `Paused` verb, by its exact tag |
| ER-7 | high | a function shared by both arms replies `Refused(Invalid)` to a `ModelCall`, or replies anything to `Unauthorized` | a `ModelCall` with the class `Invalid` armed ends `ModelStop`; both classes under each verb |
| ER-11 | high | the twin hands back the answer's bytes beside the guard's refusal | a revocation and a takeover inside a provider call: no `Model` reply |
| EP-5, EP-6 | medium | `forward` inserts its id into `accepted`, or refuses an id that `submit` took | `submit` under a forwarded id; a `forward` under a submitted id |
| EP-7 | medium | `forward` spends its id on an answer alone, so the id of a faulted forward stays fresh | reached by no case (the section on rules that no case observes): a second `forward` under the id of a faulted `forward` |
| EP-8 | medium | `forward` checks the set and inserts into it under two lock takes | two calls under one fresh id that start before either inserts; it needs threads and is no case of this increment |
| EP-14 | medium | `forward` runs the hook under the lock, ahead of its log entry, or not at all on a fault | a hook under `forward` that reads the adapter and finds its own forward as the log's last entry; a faulted forward, whose hook is reached by no case (the section on rules that no case observes) |
| EP-3, EP-9 | medium | `conformance_forward` draws an id in `0x8000` to `0x8002` or `0x8100` to `0x8105`, which the landed suites spend on the same adapter value under the same `run` | draws from `0x8200` up |
| EP-4, EP-13, EP-14 | medium | a function that `call` and `forward` share changes one of three clauses that no case holds: a pending shape across a spent call, a second `shape_next`, a shape armed inside the hook | each clause, on either method; the landed cases of `call` pin the rest of such a function |
| EM-17, EM-18 | medium | the verb's walk of positions loads rows by key with no `run_entry`, so another task's `request` at a derived id counts as the run's own. A verb that takes a position of a run that holds `input` entries is no break: it is allowed by the verbs, and the relay refuses it (RA-9) | a call under a run id whose entries name another task. A `model_call` behind a lone `request` is reached by no new case |
| EM-22, EM-21 | medium | the verb is left out of the list of `no_verb_puts_a_scope` and of the sweep, so nothing judges its puts | the verb's rows in `VERB_PUTS` and in the sweep, placed behind `model_call`, where the cap's refusal commits nothing and writes no note |
| EM-23 | medium | the request commit of the new verb, with PR3's check, holds more than six entries beside the admission | a provider call on a chain of 56 scopes |
| EM-1 | medium | a provider case builds its kernel on a handle that the observer does not watch | every provider case on a watched handle; two overlapping calls at the cap |
| EM-10 | medium | the twin sets the charge behind the guard, so a refused guard reports no charge to the wait rule | reached by no case (the section on rules that no case observes): under an open wait, a provider call whose guard is refused |
| EM-19, EM-23 | medium | PR3's pause check is placed in the shared admission in place of the request commit alone; it then also runs in the input commit and in the release guard, so a pause that lands inside a call withholds the answer | a pause planted inside a call: the answer is released. `a_scope_chain_past_the_input_commit_is_refused_ahead_of_the_quote` would turn red, since the deepest chain would fall to 55 scopes |
| ES-6 | medium | the pause read lands on a path that must run under a pause and that no landed case guards: `ask_person`, the model path's settle, the release guard | a call sent before the pause settles and releases its answer |
| ER-6 | medium | `with_provider` inside a run changes the running run's kind; the other kind's request reloads the wait set or reaches a verb | a replacement by the other kind in a waking and in a running pass; the other kind's request with a failing wait load armed |
| ER-8 | medium | the provider arm sets no end behind a refused answer | a refused provider answer: handed over, then `ModelRefused` |
| ER-10, ER-13 | medium | the verb's answer bound is a number of its own; no check pins `ProviderCall`'s envelope at the bound | an answer at 1,048,577 bytes and one over; a `ProviderCall` body of `MAX_FRAME_BODY_LEN - 4` bytes through the frame |
| ES-5 | medium | a new reader is built on `judged_chain` | each verb served under a pause on the task's own scope |
| ER-4 | medium | the new arm answers quiet before it calls the verb | a zero budget and an open wait: the quote is asked once (RA-7's zero row). A lost lease there, which ends the run `LeaseLost`, is reached by no case |
| EM-25 | low | a new blob call of the verb returns the adapter's detail | a failed blob call of the verb: its kind with an empty detail |
| ES-7 | low | a verb puts the store's row | the row equal across each call |

ER-1 and ER-2 stand ahead of the match on the request's kind, and a wrong place of the new variant fails a case of ER-12, so the three are at no unseen risk. Existing cases see the admission's guards on `model_call`'s own commits, the versions each entry holds (`Case::holds`), the counts of commits and the kill table, so a refactor against those is seen by those cases, as read. `a_pause_changes_no_other_verb` keeps passing under PR3, since it calls none of the three verbs; #215 changes its line for `claim`. The wired world gains three compile-forced arms (`kind_name`, `request_kind`, `Bare::answer`), since `RunRequest` and `RequestKind` are matched there with no wildcard.

## Published sentences that turn inexact, and the ticket that ends each

A landed decision file keeps its bytes; a ticket ends one of its sentences in a new decision file that names the file. "PR1 reads it" marks a line that no list of PR1's decision files holds yet.

| The sentence | Where it stands | Made inexact by | What ends it |
|---|---|---|---|
| "`Kernel::model_call` is the one caller of `quote` and `call`"; "`model_call` is the kernel's one caller of `ModelAccess::call`"; "`Kernel::model_call` is its one caller." | the module headers of `crates/tod-core/src/ports/model_access.rs` and `crates/tod-kernel/src/model/mod.rs`; the rustdoc of the field `Ports::model_access` in `crates/tod-core/src/ports/wiring.rs` | PR1: `provider_call` is a second caller of `quote` and the one caller of `forward` | three changed rustdoc lines, with PR1's decision file on `provider_call` as the second caller |
| the title "model_call is the one path to a model, reserved before and settled after" and "is a host verb and the one caller of `ModelAccess::call` and `quote`" | `80-model-call-is-the-one-path-to-a-model-reserved-before-and-se.md` | PR1 | the same decision file of PR1, which names this file |
| "Its reach is one adapter value and `call` alone"; "Every later `call` under a spent id" | sentence 3 of the rustdoc of `ModelAccess::call` | PR1: `call` and `forward` spend ids in one set | a changed rustdoc line (the sentence gains the second method), with PR1's decision file on that sentence; the other sentences of `call` and those of `quote` and `submit` keep their bytes |
| "The reach of a spent id is one adapter value and `call` alone" | `80-the-model-access-port-after-its-first-caller.md`, point 2 | PR1 | PR1's decision file on the second method in the third sentence of `call`, which names this file |
| "the log of every sent call (`calls`)" | `78-the-model-access-port-quotes-and-calls-with-seven-fault-clas.md`, point 5 | PR1: `forwards()` is a second log | PR1 reads it: its decision file on `forward` names this file |
| "A call under a spent correlation id also yields `Invalid`."; "`BackOff`, `Compact` and `Retry` permit a new `call` with a fresh correlation id and reservation." | the rustdoc of `ModelFault::Invalid` and of `ModelRecovery` | PR1: a `forward` under a spent id yields `Invalid` too, and a recovery permits a new `forward` | PR1 reads it: a changed rustdoc line, or a reason why it stays |
| "A call under a spent id is not sent: it adds no log entry, takes no control and runs no hook."; "4, separate histories of `submit` and `call`" | the rustdoc of `InMemoryModelAccess` and of `conformance_calls` | PR1: the stand-in gains `forward` and a second log | PR1 reads the stand-in's text. The suite's text stays as read: `conformance_calls` keeps its rules, and `conformance_forward` states its own |
| "What one model turn of `Kernel::model_call` came to." | the rustdoc of `ModelOutcome` in `crates/tod-core/src/verbs.rs` | PR1: `provider_call` returns the same type | PR1's decision file on `provider_call` as the second caller; the type gains no field |
| "A model call faulted with the recovery `Stop`, and the request had no answer." | the rustdoc of `EndCause::ModelStop` in `crates/tod-kernel/src/worker/mod.rs` | PR2: under a provider call the class `Invalid` has the recovery `Stop`, is answered `Refused(Invalid)` and ends no run | PR2's decision file on the class `Invalid` as the one exception to the rule that a stop class ends a run |
| "The model call faulted, and the recovery permits a new call, which is a new turn."; the two mentions of "the model call" under `Quiet` | the rustdoc of `RunRefusal::Recover` and `RunRefusal::Quiet` in `crates/tod-core/src/run.rs` | PR2: a provider call takes both tags | stays as read: PR2 adds no tag and no variant of a reply or a refusal, and changes no sentence of one |
| "The gate or the cap denied the call." | the rustdoc of `RunRefusal::Denied` in `crates/tod-core/src/run.rs` | PR3: a call refused under the store's pause reads `Denied` | stays as read: PR3 changes no line of the run's values. Its decision file says that the store's pause is read through the gate's loader and is covered by the sentence |
| "The call may have committed." | the rustdoc of `RunRefusal::OutcomeUnknown` in `crates/tod-core/src/run.rs` | PR3: an unreadable store's row answers `Unavailable`, which reads this tag though nothing was sent or reserved | stays as read: it is the landed arm of `map` for `Unavailable`, and PR3 sets the arm of `Paused` alone. The specification says where the tag overstates |
| "No other verb reads a pause: intake, claims, steps, waits, effect requests, receipts, `reconcile`, `cancel_task` and `read` run as before" | `70-bind-and-the-dispatch-mark-honor-the-store-s-pause.md` | PR3, behind `186-the-denial-read-names-a-pause.md` (for `publish_denial`) and #215 (for `claim`) | PR3's decision file, which quotes the sentence as those two leave it and names this file |
| "a run's model and tool calls go on under a pause" | `82-a-pause-stops-no-worker-in-this-increment.md` | PR3 | PR3's decision file, which names this file |
| "Before either can land, a pause must stop worker claims and the run's model and tool calls." | `82-either-worker-entry-point-requires-pause-enforcement.md` | PR3 meets its half on model and tool calls; #215 meets the half on claims | PR3's decision file, which names this file and states #72's blocking condition on a pause as met |
| the case name `a_pause_changes_no_other_verb` | `crates/tod-kernel/tests/acceptance_p8_alerts.rs` | PR3 | stays as read: the name stays true of the verbs the case lists, and the case calls none of the three verbs |

## Proposed obligations

Each record below is a design statement for code that does not exist yet: a rule, the record or the part of the design that decides it, a check with exact values, one legal witness and the smallest falsifier. It is no fact of the repository and no proof, and a ticket's cases must still establish it. Values are those of the section "Values and conventions": the stand-in at seed 0, a policy limit fixed at 64 and bodies of exactly 100 and 200 bytes drawn from the case's stream, so that a 100-byte body quotes 356,000 and its answer costs 228,000, and 200 bytes quote 456,000 and cost 328,000.

Type, weight and state. Every proposed record is a safety rule, except PC-6 and PC-18, whose checks witness a reachable state. A proposed record's weight is that of the implemented claim it extends. No liveness record stands in this catalog: each verb is one synchronous call with one attempt and no retry inside (EM-4), the worker is stepped pass by pass by its caller, and R22 forbids a check on elapsed time. Progress is stated as rows of single operations: the successor at each of the five kill sites (PC-19), each verb behind a resume (PS-4), the renewal behind a long call (RA-11) and the run that goes on behind `Invalid` (RA-5). Two liveness hazards stand as named limits and not as records: a standing hold at a full cap refuses every call of the scope until a later rule clears it (D11), and nothing bounds one call's length (RA-12). Every record of this catalog, implemented or proposed, is exercised "not yet": no case, suite or probe of the increment exists, and nothing was run for this catalog.

### PR1, U1: the port's `forward` and its suite (FW)

Landed cases and functions named in the records of all four units were read on #84's branch. A falsifier in double quotes is a planted defect of the settled plan's list for the unit, word for word. A planted defect that has no line in the ticket's diff is on no ticket's list: its record says so and names the landed case that holds it, and the section on the planted defects gives each ticket's list. `(added)` marks a row, a single assertion inside a planned row, or a planted defect that this specification adds. `(added; in no unit's list)` marks a record's own smallest falsifier that no probe plants. In a record's header, a scenario is a test scenario of the settled plan's unit, by its number or its name; the table of cases by ticket names its group.

The stand-in's landed controls `fail_next`, `shape_next` and `on_call` serve both methods. No control scripts an answer's bytes: a test that needs a provider-shaped answer wraps the port, as #84's `Returned` does. The suite `conformance_forward` takes the caller's two bodies, one `ModelRequest` for rule 4 and `run`. It draws its ids from `0x8200` up, and a caller over a shared adapter passes a fresh `run`, as the two landed suites state it.

- **FW-1. The first `forward` under a fresh id makes one attempt, and the stand-in logs the body, the model and the limit exactly as handed.** (U1; R4, R5, T10; D4, sentences 1 and 4; scenario 1)
  - Authority: the port's first and fourth sentence (D4). For the stand-in, its own log `forwards()`.
  - Check: given the stand-in at seed 0, a 100-byte body of drawn bytes and limit 64; when `forward` runs under a fresh id; then `forwards()` is one `Forwarded { correlation, body, model, max_output }` with the fresh id, a body equal to the handed bytes, the handed model and `max_output` 64, `calls()` is empty, and the answer is 32 bytes with stop `End` and cost 228,000, under the quote of 356,000.
  - `always`: the log is the one observer of what a caller handed. Needs: a body that is no provider form and no text, so that a stand-in that parsed, trimmed or rewrote it would differ.
  - Witness: one forward of 100 bytes at 64: one log entry, 228,000 under the quote of 356,000.
  - Falsifier: "the log leaves out the limit"; the first row reads a limit of 0 where 64 is due. An absent field would fail the build, so the defect is a wrong value.
  - Extends: EP-5, EP-12, EP-15.
- **FW-2. An answer of `forward` costs at most `quote(model, body.len(), max_output)`.** (U1; R5, T1; D4, sentence 1; suite rule 2, the suite's case, the flawed adapter that answers above its quote)
  - Authority: the port's first sentence. The adapter alone keeps it: the kernel posts an answer's cost unchanged (`Turn::settle` in `crates/tod-kernel/src/model/mod.rs`).
  - Check: given a 100-byte body at limit 8; when forwarded; then the output is 8 bytes, the stop is `OutputLimit` and the cost is 132,000, equal to the quote. The suite asserts `answer.cost <= quote` for both of the caller's bodies, the first at limit 8.
  - `always`. Needs: a limit below the digest's 32 bytes. At 32 and above the seeded answer never passes its quote, and the check is vacuous.
  - Witness: 100 bytes at limit 8: quote 132,000, cost 132,000.
  - Falsifier: "the stand-in's answer ignores `max_output`"; the answer is 32 bytes and costs 228,000 against a quote of 132,000, and rule 2 turns red. The probe plants it on `forward`'s own path: in a function shared with `call`, the landed `conformance_calls` turns red first and the new case shows nothing.
  - Extends: EP-2. The cap's settle rule "a charge at most its hold" rests on it.
- **FW-3. A `forward` under an id that `forward` spent sends nothing and answers `Invalid`, with the same body or another, every time.** (U1; R5; D4, sentence 3; scenario 2, suite rule 3, the flawed adapter that forgets a spent id after one `Invalid`)
  - Authority: the adapter value's set of spent ids (the port's third sentence).
  - Check: given an id spent by one forward; when forwarded again with the same body and then with another body; then each answers `Invalid` and `forwards()` keeps one entry. The suite repeats twice under its spent id.
  - `always`: no second attempt is made under one id. Needs: two repeats, since a flaw that forgets the id after one `Invalid` passes a single repeat; another body, since a flaw keyed by the body passes the same one.
  - Witness: fresh, then `Invalid`, then `Invalid`.
  - Falsifier: "the stand-in forwards again under a spent id"; the log reads two entries where one is due.
  - Extends: EP-3, EP-4 (rule 3 of `conformance_calls`).
- **FW-4. `call` and `forward` spend ids in one set: each refuses an id the other spent, in both orders.** (U1; R5, T9; D4, sentence 3; scenario 3, suite rule 4, the flawed adapter that keeps `forward`'s ids apart)
  - Authority: the same set of the adapter value. The port's third sentence grows from `call` alone to both methods: one reservation pairs with one attempt of either.
  - Check: given id A spent by `forward`; when `call` runs under A; then `Invalid`, and `calls()` stays empty. Given id B spent by `call`; when `forward` runs under B; then `Invalid`, and `forwards()` gains no entry (on one adapter value it holds A's entry alone).
  - `always`. Needs: both orders on one adapter value.
  - Witness: `forward(A)` answers, `call(A)` is `Invalid`, `call(B)` answers, `forward(B)` is `Invalid`.
  - Falsifier: "`forward` keeps a set of its own beside `call`'s"; `call` under A answers, and `calls()` holds one entry.
  - Extends: EP-3, EP-4.
- **FW-5. `submit` keeps ids of its own: it takes an id that `call` or `forward` spent as new, and a submitted id stays fresh for `forward`.** (U1; R5; D4, sentence 3; scenario 3, last sentence; suite rule 5, the flawed adapter that shares its ids with `submit`)
  - Authority: the adapter value's two sets.
  - Check: given A spent by `forward` and B by `call`; when `submit` runs under each; then `Ok(New)` twice, and a second `submit` under A is `Duplicate`. `(added)` Given C submitted first; when `forward` runs under C; then it answers, so rule 5 holds in both orders.
  - `always`. Needs: an id submitted ahead of its forward, and an id forwarded ahead of its submit.
  - Witness: the suite's order over three ids.
  - Falsifier: "the stand-in spends a forwarded id in `submit`'s set"; `submit` under A reads `Duplicate` where `New` is due.
  - Extends: EP-6 (`submit_and_call_keep_separate_histories`).
- **FW-6. A failed `forward` returns one of the seven fault classes as given and spends its id, and a sent forward takes the stand-in's controls in `call`'s order: the id, the log, the scripted fault or the shape, then the hook with the lock released.** (U1; R5; D4, sentence 1; scenario 1, second half)
  - Authority: the port's fault classes (`ModelFault`, with `charge` and `recovery`) and the stand-in's stated control order.
  - Check: given `fail_next` with one class and a detail that differs from the class's name; when `forward` runs under a fresh id; then `Err` of that class as given, and the log holds the entry. The stand-in holds one scripted error for either method. U2 reads the control order and the released lock: one class at the verb (PC-11), a shape (PC-10) and the adapter read from inside the hook (PC-4, PC-7); PR2's table runs the seven classes through the relay (RA-4 to RA-6). That a faulted forward spends its id is stated and has no row (the section on rules that no case observes).
  - `always`. Needs: a scripted fault on a fresh id; for the order, a hook that reads the adapter.
  - Witness: `fail_next` of `Overloaded` and one forward: `Err(Overloaded)`, one log entry.
  - Falsifier: `(added; in no unit's list)` "`forward` passes a scripted fault by"; the row reads an answer where `Err` of the class is due. No planted defect of U1's list answers this row.
  - Extends: EP-7, EP-10, EP-13, EP-14 (`a_hook_finds_its_call_spent_and_arms_the_next_call`).
- **FW-7. `quote` stays a function of the model, the length and the limit alone: no forward changes it.** (U1; R5, T9; D4; suite rule 1)
  - Authority: the sentences of `quote`, which keep their text.
  - Check: the suite reads two quotes of one length and limit before its sends and one after them; all are equal.
  - `always`. Needs: none is planned. No flawed adapter of U1's four fails this rule; the section on rules that no case observes names what holds it.
  - Witness: the stand-in: 356,000 before the sends and after them.
  - Falsifier: `(added; in no unit's list)` "the quote grows by one billionth with each forward" (the landed `Flaw::QuoteGrows`, counted on `forward`); the quote after the sends differs.
  - Extends: EP-1 (rule 1 of `conformance_calls`).
- **FW-8. Every implementor of the port defines `forward`, and the suites and sentences of `quote`, `submit` and `call` keep their text apart from the second method in `call`'s third sentence.** (U1; T9, R23; D4: no default body)
  - Authority: the trait. D4 gives the method no default body, since one lets an adapter that forgot the method pass the build.
  - Check: the trait declares `forward` with no body. The stand-in and the seven test types each define it: `Flawed`, `Quotes`, `FullAnswer`, `Kept`, `Free`, and `Returned` twice. `conformance`, `conformance_calls` and `conformance_offsets` pass over the stand-in unchanged. `conformance::model_access::in_memory_forwards_within_the_quote` prints and passes.
  - `always`, held by the build. Needs: none: no runtime state reaches it.
  - Witness: the workspace builds with eight `forward` bodies.
  - Falsifier: `(added; in no unit's list)` "a default body that answers `Invalid`"; no case turns red, and a reading of the trait shows it.
  - Extends: EP-1 to EP-6, whose suites keep their text.

### PR1, U2: the verb `provider_call` (PC)

The release guard `Turn::admit_reply` stands on #84's branch alone. The state after each commit of one call, where S0 is the state before the call, c the minted correlation id and p the position the call takes:

| After | State | A refusal here leaves |
|---|---|---|
| steps 1 to 4, no write | S0 | S0: no id minted, no blob put |
| commit 1, the hold | S1 = S0 + a hold of the quote under id c | a denial: S0 + the alert's note, at the first denial of that scope version |
| the parts and the manifest are put; commit 2, the `request` entry | S2 = S1 + the `request` at position p, cost 0 | S0 + unreferenced blobs: the hold is settled at nothing |
| the one send under c | S2 | none: the outcome is the return value |
| commit 3, the terminal entry | S3 = S2 + `output` (the answer's cost) or `fault` (the charge) | S2, then the settle by the outcome |
| commit 4, the settle | S4 = S3 less the hold, `settled` grown by the charge | S3: the hold stands, and the verb reports the hold's amount as the charge |
| the release guard, one transaction with no put, for an answer alone | S4 | S4: the run reads the refusal and no byte of the answer |

A kill may stop the call in S0, S1, S2, S3 or S4. Each is a legal resting state with `settled` plus holds at most the cap. An answered call makes four commits that put and one check-only commit, the release guard. A faulted call, the answer over the bound among them, makes the four commits and takes no guard: it holds no byte of an answer, so T11 holds either way. Every return behind commit 1 makes one settle: at nothing ahead of the send, and by the outcome's charge behind it.

What an outcome tells the caller: `OverLimit` and a refusal of steps 1 to 5, nothing applied or charged; a refusal of commit 2, the hold released; `Answered` and `Faulted`, applied and charged as stated; a refusal of the guard, applied and charged with the answer withheld; a store error at commit 2, 3, 4 or the guard, unknown, and the records decide. `LeaseLost` and `Denied(Read)` therefore carry two certainties: from step 1 nothing happened, and from the guard the call is stored and charged.

- **PC-1. A call that the lease read, the admission, the checkpoint or the position refuses changes no record, puts no blob, asks no quote, mints no id and sends nothing.** (U2; R3, T6, T8, T11; D3, steps 1 to 3)
  - Authority: the task row (state and token), each scope row of the chain (the read grant), and the run's checkpoint entry.
  - Check: `(added)` given a lease of one task and a run id whose checkpoint names another task; when `provider_call` runs; then `WrongTask`, the store's snapshot equal across the call, `blobs.puts()`, `quotes.seen()` and `draws.drawn()` unchanged, and nothing sent. `LeaseLost` at the lease read is read by the last row of PC-16. The other refusals of these steps have no row in this unit and stand in the section on rules that no case observes: `TaskCancelled`, `Denied(Read)`, `TooLarge` for a chain past the commit's room, `NotFound` of the checkpoint's key where no `begin_run` ran, and `Contended` at a planted `output` or `fault` at the position to take: ahead of the quote the verb reads the position's `output` and `fault` ids and answers `Contended` where one stands, and the request commit checks both absent again.
  - `always`. Needs: the state set ahead of the call.
  - Witness: the same call behind `begin_run` under the live lease is answered.
  - Falsifier: `(added)` "the verb skips the read of the run's checkpoint"; the added row is answered where `WrongTask` is due. `(added)` "the checkpoint is read with no check of its task" shows the same wrong value and is on no ticket's list: the check stands in the landed `run_entry`, and `model_call_is_charged_to_its_task` holds it for `model_call` (EM-17).
  - Extends: EM-5, EM-17, EM-23, EM-24 (the refusals of `model_call` in the first block of `model_call_is_charged_to_its_task`).
- **PC-2. A call takes the first position of its own run that holds no `request` entry, and reads and writes no entry of another run.** (U2; T6; D3, step 3; scenario "a second call of one run takes position 1", folded into the parts' case and the kill sweep)
  - Authority: the run's entries, found by their derived ids. The verb checks no kind of a run: the relay is that rule's one enforcer (RA-9).
  - Check: no case of its own; two rows of its neighbours read it. (a) In the parts' case (PC-6) the second body is a second call of one run: it is answered only at position 1, so the run then holds a `request` and an `output` at position 1 beside those at position 0. (b) In the kill sweep (PC-19) the successor is a fresh run of the same task: its entries stand at position 0 of its own run, and each trace entry of the dead run equals its row before, the store version included.
  - `always`. Needs: a run with one answered position (the parts' first body); a second run of the same task (the kill sweep's successor).
  - Witness: the parts' run holds positions 0 and 1; the successor's run holds position 0.
  - Falsifier: "the second call of a run takes position 0 again"; the parts' second body reads `Contended` where `Answered` is due.
  - Extends: EM-17, EM-18. Implied, with no row: behind a dead position (a `request` with no terminal entry) the same run takes the next one.
- **PC-3. The quote is taken from the policy's model, the body's length and the policy's limit, and a quote above `limit` returns `OverLimit` with nothing written and no id minted.** (U2; R2, R4, T2, T3; D3, step 4; scenario 1, first leg)
  - Authority: the host's policy value and the caller's `limit`; the port's `quote`.
  - Check: given 100 bytes at limit 64; when `limit` is 355,999; then `OverLimit`, the snapshot equal, `blobs.puts()` and `draws.drawn()` unchanged, nothing sent, and `quotes.seen()` one entry: the policy's model, 100, 64, 356,000. When `limit` is 356,000; then the call is served.
  - `always`; the served row is `reachable`. Needs: a limit one below the quote and a limit equal to it.
  - Witness: `limit` 356,000: answered.
  - Falsifier: "`OverLimit` mints an id"; the draw count grows by one. "the hold is quoted with an output limit of 0"; the quote seen is 100,000 at limit 0, the hold inside the hook is 100,000 where 356,000 is due, and the observer's "a charge at most its hold" fails on 228,000.
  - Extends: EM-5, EP-1. #84's wait budget passes its remainder as `limit` (RA-7).
- **PC-4. The hold commits under the minted id before any blob of the body is put and before the send, and a call whose quote does not fit under the cap puts the alert alone.** (U2; R2, T1, A2; D3, step 5; scenario 1 inside the hook, scenario 2)
  - Authority: the scope row's cap and the scope's spend row, in commit 1 under the lease's fence and the scope row's version (the reservation of #79).
  - Check: (a) given one call; when the stand-in's hook runs; then the spend row holds one hold of 356,000 whose id equals the logged forward's id, and `settled` is 0; `(added)` the hook ran once. (b) Given cap 400,000 and two tasks of one scope; when the second calls from the first's hook; then `Denied(Budget)`; that handle's `blobs.puts()` is the alert's text alone; no entry stands at position 0 of its run; the row holds the first hold alone; `forwards()` holds one entry; one budget alert note stands. After the first returns: no hold, `settled` 228,000. (c) Every commit that puts the spend row passes the family's observer: the sum is at most the cap at each reservation.
  - `always`, judged at each commit. Needs: an overlap from inside the hook; a cap between one quote and two (400,000 stands at or above 356,000 and below 712,000); the first denial of that scope version, since a later one puts no note.
  - Witness: cap 712,000: both calls are admitted.
  - Falsifier: "the send stands ahead of the reservation's commit"; row (a) reads no hold inside the hook.
  - Extends: EM-1, EM-2, EM-21 (`over_cap_model_call_sends_nothing`, `over_cap_is_refused_and_puts_no_hold`).
- **PC-5. The manifest lists the body's consecutive parts of 8,192 bytes in order, the last part 1 to 8,192 bytes, with no breakpoint, the body's length and the body's hash, and the rebuild returns the body.** (U2; R3, T5; D6; scenario "the parts", first body)
  - Authority: the `request` entry's manifest. Each part's reference is the kernel's own hash of the handed bytes of that part, and the manifest's hash is the kernel's hash of the whole handed body. The entry's payload is the kernel's own hash of the manifest's bytes; where the blob store answers another hash for the manifest, the call ends ahead of the request commit as `Contended`, with the hold settled at nothing.
  - Check: given a 100-byte body; then one part of 100 bytes. Given a 20,000-byte body of drawn bytes; then three part blobs equal to `body[..8192]`, `body[8192..16384]` and `body[16384..]` (3,616 bytes), no breakpoint, `total_len` 20,000, `prompt_hash` the body's, and `rebuild_prompt` returns the 20,000 bytes with no offset.
  - `always`. Needs: parts that differ pairwise: with equal parts a changed order rebuilds the same bytes.
  - Witness: 20,000 = 8,192 + 8,192 + 3,616.
  - Falsifier: "the parts are listed out of order"; the rebuild of the 20,000 bytes refuses `PromptHashMismatch`. "the manifest's hash is of other bytes"; the same refusal for the 100 bytes.
  - Extends: EM-13, EM-14. `request_blob` checks each part, checks the summed length and trusts the whole hash, which the rebuild proves (`checked_manifest` in `crates/tod-kernel/src/trace/mod.rs`).
- **PC-6. Two bodies that begin with the same k times 8,192 bytes list the same first k part hashes, the later call stores no new blob for them, and no call puts a copy of a whole body beside its parts.** (U2; R3, T5; D6; scenario "the parts", second body)
  - Authority: the fixed cut from the body's start, and the blob store's rule of one blob for equal bytes in a compartment.
  - Check: given a first body of 20,000 bytes and a second that repeats its first 16,384 bytes and then differs; then the two manifests agree at parts 0 and 1 and differ at part 2; of the second call's five puts three carry bytes that no earlier put carried (one part, the manifest, the answer); and no put carries the 20,000 bytes whole. The second body is the second call of the same run: it is `Answered`, and its `request` and `output` stand at position 1 (PC-2).
  - `always`, over the case's two fixed bodies; the state, two bodies with an equal aligned start, is `reachable`: sharing shows only for such bodies. Needs: a body that shares its first parts and differs in its tail.
  - Witness: the two bodies above.
  - Falsifier: `(added; in no unit's list)` "the verb also puts the whole body as one blob"; the second call makes six puts, and four carry new bytes, the body among them.
  - Extends: EM-15, EM-16 (the landed row "puts no copy of its whole request" of `model_call_is_charged_to_its_task`).
- **PC-7. The `request` entry commits before the send, under the fence and the admission's guards, with cost 0, the policy's model and version, and the call's task, run and scope.** (U2; R2, R3, T10; D3, step 6, commit 2; scenario 1 inside the hook)
  - Authority: the request commit, the last store transaction ahead of the port (#80's decision: "The successful request commit admits one send"). Beside the admission's guards it has room for six entries and adds four: its one put, the absence checks of the position's `output` and `fault` ids and, from PR3 on, the check of the store's row. The entry's payload is the kernel's own hash of the manifest's bytes; where the blob store answers another hash for the manifest, the call ends ahead of the request commit as `Contended`, with the hold settled at nothing.
  - Check: given one call; when the hook runs; then the `request` entry stands at position 0 with cost 0, the call's task, run, scope and compartment, the policy's model and the policy's `instructions`; no `output` and no `fault` stands at position 0; `rebuild_prompt` of the entry equals the logged body; `(added)` the hook ran once.
  - `always`. Needs: the hook, which observes between the send and commit 3.
  - Witness: the 100-byte call.
  - Falsifier: "the `request` entry is committed behind the send"; the entry is absent inside the hook.
  - Extends: EM-3, EM-7.
- **PC-8. A refused request commit sends nothing, stores no entry and settles the hold at nothing.** (U2; R2, T1, T11; D3, step 6, its refusals)
  - Authority: the lease's fence and the admission's guards in commit 2.
  - Check: `(added)` given a second handle that moves the clock past the term and claims between the caller's hold and its request commit; then `LeaseLost`, nothing sent, no `request` entry, no hold, `settled` 0, and the caller's commit attempts read `Ok`, `Fenced`, `Ok`. A cancel at that place (`TaskCancelled`) and a refused put of a part (the port's kind) leave the same state and have no row.
  - `always`. Needs: a takeover between commit 1 and commit 2.
  - Witness: the same call with no takeover is answered.
  - Falsifier: `(added)` "the `request` entry is committed with no fence", planted as a commit through `write_entry_at`, with no fence and no admission guard; `forwards()` holds one entry and the `request` entry stands where nothing sent is due. Where the fence alone is dropped and the task's version check stays, the claim's put of the task row still refuses the commit and the row stays green. `(added)` "a refused request commit leaves its hold"; the row reads one hold of 356,000.
  - Extends: EM-6, EM-7 (`a_lease_lost_ahead_of_the_send_is_answered_as_lost`).
- **PC-9. One call makes one `forward` and no `call`: of the handed bytes, the policy's model and the policy's limit, under the hold's id. Nothing the verb does depends on the body's content.** (U2; R4, T2, T3, T10; D3, step 7; scenario 1, the log)
  - Authority: the host's policy value for the model and the limit; the handed bytes for what is sent and hashed; #80's decision "The host parses no byte a run supplied". The verb makes no rebuild ahead of the send: it sends the handed bytes, and the rebuild of PC-5 with its two planted defects holds that the stored bytes are those bytes.
  - Check: (a) after one call `forwards()` is one entry: the hold's id, the body, the policy's model, 64; `calls()` is empty. (b) By the conventions every body of a provider case is drawn from the case's stream and is no text; each such call is served as its rows state.
  - (a) `always`; (b) `always` over the cases' bodies. Needs: a body that is no text, so that a verb that read it would differ.
  - Witness: the 100-byte call.
  - Falsifier: "`forward` is handed a limit other than the policy's"; the log's limit differs from 64. `(added)` "the verb or the relay decodes the body as text"; a call with a drawn body is refused where it is served.
  - Extends: EM-4, EM-13, EP-15.
- **PC-10. An answered call leaves one `output` entry at its position: the answer's bytes, the answer's cost, the model that served.** (U2; R3; D3, step 8, the answer; scenario 1 after the call)
  - Authority: the port's answer as returned (its fourth sentence).
  - Check: given a shape whose `served_by` is another model; when the call returns; then `Answered` with 32 bytes and a charge of 228,000; the `output` entry's payload equals those bytes; its cost is 228,000; its model is the one that served; its instruction version is the policy's; the entry names the call's task, run and scope, as the `request` entry does (PC-14); no `fault` stands at the position.
  - `always`. Needs: an answer served by another model than the one asked.
  - Witness: the 100-byte call.
  - Falsifier: `(added; in no unit's list)` "the `output` entry names the policy's model"; the model row reads the policy's.
  - Extends: EM-8.
- **PC-11. A fault leaves one `fault` entry whose payload is the class's name and whose cost is the charge, and the call returns `Faulted` with the class's recovery and that charge.** (U2; R3, R5, R26; D3, step 8, the fault; scenario "each fault class", one leg)
  - Authority: `ModelFault::charge` and `ModelFault::recovery`, as `call` has them. The verb reuses the landed settle whole (`Turn::settle`), so the entry's payload and the charge by class are landed lines.
  - Check: given one class charged zero, `Throttled`, scripted with a detail that differs from its name, hold 356,000; then `Faulted` with back off and a charge of 0; a `fault` entry whose payload is `throttled` and whose cost is 0; the model is the policy's; no `output` stands; no hold; `settled` unchanged; `forwards()` grown by one; four commits and no guard. The other six classes have no leg at the verb (the section on rules that no case observes): `provider_error_maps_to_one_recovery` holds the payload and the charge by class in the landed settle, the case of the answer over the bound runs one charged fault through the verb (PC-12), and PR2's table runs all seven classes through the relay (RA-4 to RA-6).
  - `always`. Needs: `fail_next` with `Throttled` and a detail that differs from the class's name.
  - Witness: `Throttled`: `Faulted` with back off and 0.
  - Falsifier: "a `Server` fault settles at zero" and `(added)` "the fault entry's payload is the detail". Both sit in the landed settle and are on no ticket's list: `provider_error_maps_to_one_recovery` holds the charge by class and the payload, and `canary_stands_in_no_stored_byte` holds that a detail reaches no stored byte (EM-8, EM-9, EM-25). At the verb the one leg reads the detail's bytes where `throttled` is due; the charge of `Server` has no leg here.
  - Extends: EM-8, EM-9, EM-25, EP-10 (`provider_error_maps_to_one_recovery`).
- **PC-12. No answer longer than 1,048,577 bytes is stored or returned: it becomes the fault `Unknown`, charged the hold.** (U2; R3, T10; D6; scenario "an answer over the bound")
  - Authority: the verb. The figure is the wire's, the frame's bound less 4 by one named constant (`MAX_FRAME_BODY_LEN - 4`); no sentence of the port states a bound.
  - Check: given a wrapper that pads the next answer to 1,048,578 bytes at a cost under the quote; then `Faulted` with retry and 356,000; a `fault` entry with payload `unknown` and cost 356,000; no put of the padded bytes among `blobs.puts()`; no `output`; no hold; `settled` grows by 356,000. `(added)` Padded to exactly 1,048,577 bytes, the call is `Answered`, the returned output is 1,048,577 bytes and the `output` stands.
  - `always`: no answer over the bound is stored or returned. The row at the bound is `reachable`. Needs: an answer padded one byte past the bound, and one padded to it.
  - Witness: an answer of 1,048,577 bytes.
  - Falsifier: "an answer one byte over the bound is stored"; the `output` stands and `Answered` returns. `(added)` "the bound refuses an answer of exactly 1,048,577 bytes"; the added row reads `Faulted` where `Answered` is due.
  - Extends: EM-8, ER-10 (the relay's check of an answer against the frame, `MAX_MODEL_BYTES`, compared with `<=`).
- **PC-13. The settle removes the call's hold and adds the outcome's charge to `settled`, and a settle that is not seen to apply reports the hold's amount as the charge.** (U2; R2, T1; D3, step 9; scenario 1 after the call)
  - Authority: the scope's spend row. "A charge at most its hold" rests on the port (FW-2).
  - Check: given the answered call; then no hold, `settled` 228,000, the returned charge 228,000, and the spend row's version moved by two. The observer judges each settle: one hold gone, the charge at most it, no guard on the commit. The lost reply of a settle has no row (the section on rules that no case observes).
  - `always`. Needs: a limit above 32, so that the cost differs from the hold.
  - Witness: 356,000 held, 228,000 settled.
  - Falsifier: "the settle posts the hold in place of the answer's cost"; `settled` reads 356,000. The defect sits in the landed settle, which the verb reuses whole, and is on no ticket's list: `model_call_is_charged_to_its_task` holds it for `model_call` on the seeds whose drawn limit stands above 32 (EM-9).
  - Extends: EM-9, EM-10. PR2's wait budget counts the reported charge.
- **PC-14. Each entry of a call names the call's own task, run and scope, so a task's metered cost is the sum of its entries' costs.** (U2; R3, the meter; scenario "two tasks", folded into the first case)
  - Authority: the trace entries for the meter; the scope's spend row for the cap. The sum by task is derived: it can read lower than `settled` and never higher, and it is a lower bound where a `request` entry has no terminal entry.
  - Check: no case of its own. "Metered by task" is read where each entry names the call's task, run and scope: PC-7 reads it on the `request` entry and PC-10 on the `output` entry of the first case. The landed `model_call_is_charged_to_its_task` holds the sums for `model_call`. Two tasks' sums side by side (228,000 and 328,000 beside a `settled` of 556,000) have no row (the section on rules that no case observes).
  - `always`. Needs: none of its own: the first case's answered call.
  - Witness: the first case's call: its `request` entry (cost 0) and its `output` entry (228,000) name its task, run and scope.
  - Falsifier: "an entry of the second task carries the first task's id". It is on no ticket's list: no line of the ticket exists where it can be planted, since every entry takes its task from the lease's row of the call. `model_call_is_charged_to_its_task` holds the entries' task for `model_call` (EM-17).
  - Extends: EM-17, EM-26. "Metered by task" is a scan in host code; no index by task exists.
- **PC-15. An answered call applies five transactions in this order: puts of `Spend`, `TraceEntry`, `TraceEntry`, `Spend`, then the release guard with no put; and a call puts only the kinds its rows of `VERB_PUTS` allow.** (U2; D3, D8; scenario 1, the funded case of `crates/tod-kernel/tests/acceptance_p6.rs`)
  - Authority: D3 (four commits that put) and D8 (the guard, which the landed settle calls for an answer alone).
  - Check: given the funded world; when the sweep calls the verb; then the commits recorded under `provider_call` read `[Spend]`, `[TraceEntry]`, `[TraceEntry]`, `[Spend]`, `[]`, five a call, and `assert_put_kinds` passes with the verb's rows `Spend`, `TraceEntry` and `Note`. The rows stand in `crates/tod-kernel/tests/acceptance_p6.rs` under the module `acceptance::p6`, the one exception to "inside `acceptance::p5`", and run by that prefix. `crates/tod-kernel/tests/acceptance_p6.rs` is under no seal. The sweep calls the verb behind `model_call`, where the second denial of that scope version writes nothing.
  - `always`, for an answered call. Needs: a funded scope.
  - Witness: one funded call.
  - Falsifier: "the guard stands ahead of the settle, so a refused guard leaves the hold"; the last two read `[]`, `[Spend]`. "the answer is returned with no guard"; four transactions. Both sit in the landed settle, which the verb reuses whole, and are on no ticket's list: `a_funded_model_turn_puts_no_scope` holds the order and the count of commits for `model_call` (EM-22), and the `model_authority_*` cases hold the guard (EM-19).
  - Extends: EM-22 (`a_funded_model_turn_puts_no_scope`, which reads six for `model_call`).
- **PC-16. Where another worker's claim is granted inside the call, the entry and the settle stand once, the verb returns `LeaseLost` and no byte of the answer, and no later verb under the old lease writes or sends.** (U2; R24, T11, A8; D8; D3, step 10; scenario "the guard", first row)
  - Authority: the lease's fence, judged by `admit_reply` behind the settle. The limit itself stands in a decision file of PR1 (D8).
  - Check: given a hook that moves the clock by 31,000 and a second handle that claims there: granted, token 2. When the call returns; then `LeaseLost`; the `output` entry costs 228,000; no hold; `settled` 228,000; the caller's commit attempts read four `Ok` and then `Fenced`; its `renew` and its next `provider_call` read `LeaseLost` with the snapshot equal; `forwards()` holds one entry.
  - `always`, with the `reachable` companion that the second claim was granted inside the call (token 2): it needs two workers and a call past the term. Needs: a second worker's claim inside the call, behind a clock moved past 30,000 ms.
  - Witness: the history above: charged once to this run, the answer withheld.
  - Falsifier: "the answer is returned with no guard"; `Answered`. "the terminal entry or the settle is put under the fence, so a call that lost its lease stores nothing"; the `output` is absent where the entry is fenced, and the hold of 356,000 stands where the settle is. "the guard stands ahead of the settle, so a refused guard leaves the hold"; one hold of 356,000 and `settled` 0. All three sit in the landed settle and are on no ticket's list: `model_authority_changes_during_call`, with `one_call_stands`, holds them through the relay's model arm (EM-19, EM-20).
  - Extends: EM-19, EM-20, EM-24 (`model_authority_changes_during_call`; #72's line on a takeover).
- **PC-17. Where the task's read grant is taken inside the call, the verb returns the read's refusal and no byte of the answer, and the entry and the settle stand once.** (U2; R24, T11, A8; D3, step 10; scenario "the guard", second row)
  - Authority: each scope row of the task's chain, at the version the guard checks.
  - Check: given a hook that puts the task's scope row again without the read of the task's compartment; when the call returns; then `Denied(Read)`; the `output` entry costs 228,000; no hold; `settled` 228,000. A scope row that moved and still grants the read (a cap edit) has no row (the section on rules that no case observes).
  - `always`, with the `reachable` companion that the read was revoked between the send and the guard, which the refusal itself shows. Needs: a revoked read between the send and the guard.
  - Witness: the history of the check: stored and settled once, the answer withheld.
  - Falsifier: "the guard is handed a transaction that holds the fence alone, so a revoked read still releases the answer"; the call is `Answered`. The defect sits in the landed settle, which hands the guard its transaction, and is on no ticket's list: the second leg of `model_authority_changes_during_call` holds it (EM-19).
  - Extends: EM-19, EM-20 (`model_authority_changes_during_call`, second leg).
- **PC-18. With no other claim, a call that outlasts the lease's term is answered, and the holder renews its lease afterwards.** (U2; R24; D8: one worker a store)
  - Authority: the fence compares the token alone, and `renew` judges the token and the task's state and no expiry (`crates/tod-kernel/src/leases/mod.rs`).
  - Check: stated at the verb: given a hook that moves the clock by 31,000 and no second claim; when the call returns; then `Answered` with 32 bytes, five applied transactions, and `renew` returns the lease under token 1. No case of U2 reads it; RA-11 reads it through the relay in PR2.
  - `reachable`: the condition that the decision file states needs its witness. Needs: a clock past the expiry with no second claim.
  - Witness: the history above.
  - Falsifier: `(added; in no unit's list)` "the guard refuses a lease whose expiry has passed"; the call reads `LeaseLost`.
  - Extends: EM-24 ("a current token can renew an expired lease").
- **PC-19. A kill ahead of any of the call's five transactions returns no answer and leaves the named state with `settled` plus holds at most the cap, and a successor under a new run id is answered while the dead call stays as it stands.** (U2; R21, T1, T6, A7; D11; scenario "a kill ahead of each commit", the kill sites of D11)
  - Authority: the scope's spend row for the cap; #5's decision that a kill is a crash at a commit boundary; D11: a kill, or a store failure at the hold's commit or at a settle, leaves a hold, which counts against the cap until a settle removes it. At a full cap the scope's calls read `Denied(Budget)`.
  - Check: given a 100-byte call and `kill_after` set ahead of its transaction n; then the call returns an error and: n = 1, the hold: no hold, no entry, the log empty, no blob put. n = 2, the `request` entry: one hold of 356,000, no entry, the log empty (the manifest and its part may stand as unreferenced blobs). n = 3, the terminal entry: the hold, the `request` entry alone, one log entry. n = 4, the settle: the hold, the `request` and the `output` (228,000), one log entry. n = 5, the guard: no hold and `settled` 228,000, both entries, one log entry. When a successor with a new run id calls under a cap of 712,000; then `Answered` at position 0 of its own run, and each trace entry of the dead run equals its row before, the store version included (PC-2). Afterwards n = 1 reads `settled` 228,000; n = 2 to 4 read the dead hold of 356,000 and `settled` 228,000; n = 5 reads `settled` 456,000.
  - `always`, at each of the five sites. Needs: a kill ahead of transaction n; a cap of exactly 712,000: the successor is answered where the cap holds the dead hold and the new quote. The row reads the dead hold on the spend row; that a standing hold counts is PC-4 (b)'s and the observer's.
  - Witness: n = 3: 356,000 + 356,000 = 712,000 admits the successor.
  - Falsifier: "the `request` entry is committed behind the send"; at n = 2 the log holds one entry. `(added; in no unit's list)` "a failed request commit is followed by the send"; the same row.
  - Extends: EM-11, EM-12 (`model_call_survives_a_kill_at_each_commit`, whose sites are six).
- **PC-20. The verb adds no stored record form and no trace label and leaves `model_call` as it is: for a run that the relay keeps of one kind, a provider position holds a `request` and one terminal entry and nothing else.** (U2; T9, R23; D3)
  - Authority: the sealed files; the published forms of #80 and #84.
  - Check: every landed case of the touched test files passes with its assertions unchanged; the sealed files keep their digests; in each provider case `calls()` is empty and no `input` or `late-output` entry stands in the run.
  - `always`. Needs: none.
  - Witness: the landed cases at the ticket's head.
  - Falsifier: `(added; in no unit's list)` "the provider path writes an `input` entry"; PC-15 reads three `TraceEntry` commits.
  - Extends: EM-18, EM-22 (#80's decision that what a verb puts gains the trace entries of the model path). A `model_call` on a run that holds a lone `request` entry answers `Contended` by the landed walk.

### PR2, U3: the request and the relay's arm (RA)

What a case reads is named as the landed files name it: `turn(did, kind).refused`, `answered(seq)`, `reply(seq)`, `stops()`, `PassKind::Ended(cause)`, `forwards()`, `calls()`, `spend()`.

- **RA-1. A provider call is the request `RunRequest::ProviderCall(Vec<u8>)`, the last variant, number 10. It holds the body's bytes alone, and no variant of `RunReply` or `RunRefusal` is added or renumbered.** (U3; R1, T3, T9; D2; the tag tables of `crates/tod-core/src/run.rs`)
  - Authority: the core's run values: the wire form writes a variant as its number in declaration order (D2, T9).
  - Check: (a) given `ProviderCall(vec![7; 3])`; when `postcard` encodes it; then the bytes are `[10, 3, 7, 7, 7]` and decode to the value. (b) `variant_count::<RunRequest>()` is 11, `variant_count::<RunReply>()` stays 11 and `variant_count::<RunRefusal>()` stays 8. (c) `RowKeys { after: None }` still encodes `[9, 0]`. (d) `request_tag` holds the arm `ProviderCall(_) => 10` and `requests()` holds 11 values. Two landed assertions change by design: the count 10 in `row_keys_decode_to_themselves_and_stand_last` and in `every_request_reply_and_refusal_round_trips` becomes 11, and `ProviderCall` is pinned as number 10 and last.
  - `always`: the bytes are a pure function of the type's declaration. Needs: none. The count of 11 in row (b) bounds the enum; no row decodes a number 11.
  - Witness: the test tables of the file with one `ProviderCall` value added to `requests()`.
  - Falsifier: `(added; in no unit's list)` "the variant is declared ahead of `RowKeys`"; row (a) reads `[9, ..]` and row (c) reads `[10, 0]`. `(added; in no unit's list)` "the variant holds a second field, such as a model name"; row (a) turns red, and the form itself would break T3.
  - Extends: ER-12.
- **RA-2. The relay serves a `ProviderCall` by the provider verb's twin alone, as the lease's task and the rule's run, with the policy's model and limit. The frame names none of them.** (U3; R1, T3, T8; D2, D9; scenarios "the outcomes through the relay", "a malformed body", the wired case)
  - Authority: the worker's lease and the run's `Rule` (run id, policy); T8, one caller a channel. The relay calls the twin for every provider call.
  - Check: given a worker `with_provider(policy, 0)` with a limit of 64 and a run whose peer asks `ProviderCall(body)` of 100 bytes; when the pass relays it; then `turn.request` is `ProviderCall`, `turn.refused` is `None`, `answered(seq)` is `Model` of 32 bytes, `forwards()` holds one entry with that body, the policy's model and 64, `calls()` is empty, and the `request` and `output` entries name the hand's task and the run's id. Given two tasks (the malformed-body case); then each entry names its own task and `forwards()` holds both bodies.
  - `always`. Needs: a cap that admits the quote of 356,000; a second task, so that a mix-up of tasks would show.
  - Witness: the first pass of the long-call case: one `ProviderCall`, the reply `Model`.
  - Falsifier: "the relay calls `model_call` for a `ProviderCall`, so `calls()` is not empty"; `calls()` holds one entry and `forwards()` none.
  - Extends: ER-6, EM-17 (the relay acts on behalf of the lease's task).
- **RA-3. An answer is handed over as `Model(bytes)`, the bytes the port returned. Where the answer's stop reason is `Refused`, the run reads it and then ends `ModelRefused`.** (U3; D9; reply table, row 1; scenario "the outcomes through the relay", second run)
  - Authority: the relay's arm, on the lines it shares with the model arm (D9).
  - Check: (a) given a served call; then `answered(seq)` is `Model(b)`, `b` equals the `output` entry's payload and the bytes that `Returned` kept, and the pass is `Relayed`. (b) Given the stand-in shaped to answer with the stop reason `Refused`; when the task's second run asks `ProviderCall`; then `answered(1)` is `Model(bytes)`, the pass is `Ended(ModelRefused)`, `stops()` is 1, and the task stays `Running` under its lease.
  - `always`. Needs: `shape_next` with the stop reason `Refused`; a second run of the task, since the first ended `ModelStop` and the clock stands past the lease's expiry.
  - Witness: the history of row (b).
  - Falsifier: "a refused answer is handed over and the run goes on"; row (b) reads `Relayed` in place of `Ended(ModelRefused)`. The defect sits in the lines both arms share and is on no ticket's list: `model_refused_leg` holds it (ER-8).
  - Extends: ER-8 (`model_refused_leg`, `model_authority_budget_edit_preserves_reply_grant`).
- **RA-4. A fault of class `Throttled`, `Overloaded`, `TooLong`, `Server` or `Unknown` answers `Refused(Recover(..))` with the class's recovery, and the run goes on. An answer over 1,048,577 bytes reaches the relay as the class `Unknown`.** (U3; R7; D9; reply table, rows 2 to 4; scenario "the outcomes through the relay", first run)
  - Authority: the port classes the fault (`ModelFault::recovery`), and the relay maps the recovery (D9). The answer over the bound differs from the model arm in the verb, and the arm's lines are the same.
  - Check: given `fail_next` with each class in that order, each with a detail that differs from its name; when the first run asks five times; then the replies are `Recover(BackOff)`, `Recover(BackOff)`, `Recover(Compact)`, `Recover(Retry)`, `Recover(Retry)`. Each pass is `Relayed` with `refused` `None`, `forwards()` grows by one a call, `settled` grows by 0, 0, 0, the hold, the hold, and each call leaves a `fault` entry named for its class.
  - `always`. Needs: one scripted fault a call; a cap that holds two settled holds and a further hold.
  - Witness: the first five requests of the table's first run.
  - Falsifier: `(added; in no unit's list)` "the arm answers `Recover(Retry)` for every fault"; the rows of `Throttled`, `Overloaded` and `TooLong` turn red.
  - Extends: ER-7, EP-10 (`lost_outputs_leg`, the model arm with `Throttled` alone).
- **RA-5. A fault of class `Invalid` answers exactly `Refused(Invalid)` and does not end the run. The relay never answers `Refused(Recover(Stop))`.** (U3; R7; D9; reply table, row 5; scenarios "the outcomes through the relay" and "a malformed body")
  - Authority: the relay's arm, from the class the twin returns. D9 makes it the one exception to "a stop class ends a run", by name under the lint that forbids a wildcard arm, because the class judges bytes that a program supplied. The tag tells the run that the call was not served and nothing of the cause: a host-caused `Invalid` (a spent id, a policy the provider no longer serves) takes the same road.
  - Check: given `fail_next` with `Invalid`; when the run asks `ProviderCall`; then `answered(seq)` is `Refused(Invalid)`, the pass is `Relayed` with `refused` `None`, `stops()` is 0, `forwards()` holds the body, a `fault` entry named `invalid` costs 0, and the run's next request is relayed. Given one worker and two tasks; when the first task's run has ended by its own step; then the worker claims the second task and its call reads `Model`: "the worker steps other tasks" is observed as the run not ended and another task's call answered. `(added)` Given a worker `with_model` and a `ModelCall` whose call faults `Invalid`; then the pass is `Ended(ModelStop)` and the request has no reply.
  - `always`. Needs: a scripted `Invalid`; a peer that holds a further request behind the refused one; a second claimable task.
  - Witness: the scenario "a malformed body leaves the worker stepping other tasks".
  - Falsifier: "the class `Invalid` ends the run"; the first task's pass reads `Ended(ModelStop)` and `reply(seq)` is `None`. The second task's rows stay green under it, because the worker seeks again behind every ended run. `(added)` "the model arm answers a stop class `Refused(Invalid)`"; the model arm reads the recovery and no class, so the defect answers both stop classes: the landed `model_stop_leg` turns red for `Unauthorized`, and the added row for `Invalid` reads `Refused(Invalid)` and `Relayed` where `Ended(ModelStop)` is due.
  - Extends: ER-7, narrowed for the provider kind (`model_stop_leg`).
- **RA-6. A fault of class `Unauthorized` ends the run `ModelStop`, and that request has no reply.** (U3; R7; D9; reply table, row 6; scenario "the outcomes through the relay")
  - Authority: the relay's arm, from the twin's class. The class judges the host's own credential (D9).
  - Check: given `fail_next` with `Unauthorized`; when the run asks `ProviderCall`; then the pass is `Ended(ModelStop)`, `reply(seq)` is `None`, `stops()` is 1, `forwards()` holds the body, a `fault` entry named `unauthorized` costs 0, and the task stays `Running` under its lease.
  - `always`. Needs: a scripted `Unauthorized` as the run's last request, behind the `Invalid` row, so that one run shows both classes apart.
  - Witness: the last request of the table's first run.
  - Falsifier: "the class `Unauthorized` is answered `Recover(Retry)`"; the pass reads `Relayed` and a reply stands. The defect sits in the lines both arms share and is on no ticket's list: `model_stop_leg` holds it (ER-7). `(added; in no unit's list)` "the twin drops the class and the arm reads the recovery"; both stop classes then act alike, and the row of RA-5 or this row turns red.
  - Extends: ER-7 (`model_stop_leg`).
- **RA-7. With a wait of this run open, a provider call is admitted only within the run's wait budget less what its calls charged under it. At a budget of zero it reads `Refused(Quiet)` with nothing sent, reserved or stored.** (U3; R7; D9; reply table, row 7; scenario "a wait and a wait budget of zero")
  - Authority: the relay's `Rule` (`reload`, `call`), from the waits this run stored and the charge the twin returns (#84's wait rule).
  - Check: given a worker `with_provider(policy, 0)` and a run that stored a wait (`RegisterWait`, the reply `Wait(Open)`); when it asks `ProviderCall`; then the reply is `Refused(Quiet)`, `turn.refused` is `None`, `forwards()` is empty, `spend()` is unchanged, no entry stands at position 0 and no blob was put; `(added)` the quote was asked once, so the verb's own checks ran ahead of the quiet reply. `(added)` Given a wait open and a wait budget of 400,000; when the run asks two calls of 100 bytes; then the first is served and reads `Model` (its limit is 400,000, its quote 356,000, its charge 228,000), the second reads `Refused(Quiet)` (its limit is the rest, 172,000, below the quote of 356,000), and `forwards()` holds one entry. An effect that the run asks behind them reads `Refused(Quiet)`, which shows the read-and-plan state.
  - `always`, with the `reachable` companion that a wait of the run's set stands `Open` before the call (the reply `Wait(Open)`): the rule binds only while one is. Needs: the wait stored `Open` with the run's task before the call; without it the call runs under the largest limit and the row shows nothing.
  - Witness: the scenario itself. Behind the wait's settle the same call is served.
  - Falsifier: "a provider call passes the wait budget by"; the reply reads `Model` and `forwards()` holds one entry. `(added)` "the twin reports no charge"; the second call of the added row is served at a limit of 400,000: it reads `Model` and `forwards()` holds two. An arm that calls its verb outside `Rule::call` turns the same row red: the second call is served.
  - Extends: ER-3, ER-4, ER-5 (`zero_budget`, `wait_budget_reads_and_plans_only`).
- **RA-8. A refusal of the verb is answered by the landed refusal map `map` as for every verb: `Denied(_)` reads `Refused(Denied)` and the run goes on, `Contended` reads `Refused(Busy)`, `Unavailable` reads `Refused(OutcomeUnknown)`, `LeaseLost` ends the run `LeaseLost` and `TaskCancelled` ends it `Cancelled`.** (U3; D9; reply table, rows 8 to 14)
  - Authority: `map` in `crates/tod-kernel/src/worker/relay.rs`, under its lint that forbids a wildcard arm. PR2 changes no arm of it.
  - Check: no row of U3 of its own. RA-10 reads the arm's error path for `LeaseLost`; from PR3 on PS-10 reads `Paused` through `ModelCall`. `Denied(Budget)` through the provider arm has no row (the section on rules that no case observes).
  - `always`. Needs: an error of the verb on a relayed `ProviderCall`; RA-10 gives `LeaseLost`.
  - Witness: a `ProviderCall` under a cap of 355,999 reads `Refused(Denied)` with nothing sent, and under a cap of 356,000 it reads `Model`.
  - Falsifier: `(added; in no unit's list)` "the provider arm answers every error of the verb as `Invalid`"; the first worker's pass of RA-10 reads `Relayed` with `Refused(Invalid)` where `Ended(LeaseLost)` is due.
  - Extends: ER-9 (`revoked_read_leg`, where `Denied(Read)` reads `Refused(Denied)` through the model arm).
- **RA-9. A run is of one kind. The relay answers the other kind's request `Refused(Invalid)` with no verb called, and a run keeps the kind of its wake.** (U3; R6, T5; D5; reply table, the last row; scenario "a run is of one kind")
  - Authority: the relay, from the rule's policy, which `prepare` fixes at the run's wake (D5). The worker holds one policy of two kinds, so the later of `with_model` and `with_provider` replaces the earlier. The kernel's two verbs check no kind. The refusal stands ahead of any read. A worker with no policy answers either kind's request `Refused(Invalid)` with no verb called, as the landed leg holds for `ModelCall`; a `ProviderCall` under such a worker has no row (the section on rules that no case observes). One kind a run keeps T5: a run's positions hold `input` entries or lone `request` entries and never both, so each request is rebuilt by its kind's own reader.
  - Check: (a) given a worker `with_provider`; when its run asks `ModelCall(bytes)`; then the reply is `Refused(Invalid)`, `turn.refused` is `None`, the pass is `Relayed`, nothing sent, `spend()` is unchanged and no entry stands. (b) Given a worker `with_model`; when its run asks `ProviderCall(body)`; then the same.
  - `always`. Needs: a cap that would admit the call, so that a served call would show in a log.
  - Witness: a run under a provider policy that makes two provider calls, at positions 0 and 1.
  - Falsifier: "both kinds are served in one run"; row (a) or row (b) reads `Model` and a log holds an entry.
  - Extends: ER-6, EM-18 (`takeover_leg` for a worker with no policy; `a_run_keeps_the_policy_and_budget_of_its_wake`).
- **RA-10. An answer whose release guard was refused reaches no run. The output and the charge stand once. With two workers on one store the provider request is sent twice and paid twice, and no ledger operation is dispatched twice.** (U3; R24, T6, T11, A8; D8; reply table, the row of `LeaseLost`; scenario "two workers on one store")
  - Authority: #84's guard, whose first check is the fence (`Turn::admit_reply` and `holds`); the limit as PR1's decision file states it (D8).
  - Check: given two `Worker` values on one store, each with a peer that asks one `ProviderCall` of 100 bytes and then the task's one effect; when the first call's hook moves the clock by 31,000 and steps the second worker (`Claimed`, `Started`, the task row at token 2); then the first worker's pass is `Ended(LeaseLost)`, `reply(1)` is `None`, `stops()` is 1, one `output` entry of the first run costs 228,000 and no hold stands. When the second worker steps on; then its call reads `Model`, `(added)` `forwards()` holds two entries and `settled` is 456,000, its effect's reply holds `Confirmed`, a scan of the operations holds one of the task and the destination holds one write.
  - `always`. Needs: the second claim granted inside the call, so the clock stands past the expiry; without it the guard holds and the row is vacuous.
  - Witness: the scenario itself.
  - Falsifier: "the relay hands over an answer whose guard was refused"; `reply(1)` reads `Model`. The relay holds no byte of a refused answer, so the probe plants it in the twin. The twin and the verb are one body, and the guard stands in the settle they share, so this is U2's defect "the answer is returned with no guard" at the same line, read here through the relay. It is on no ticket's list: the line is the landed settle's, and the `model_authority_*` cases hold it through the model arm (ER-11). The ledger's row turns red under no planted defect of U3: the first run ends `LeaseLost` before it asks its effect, so the row shows the second run's one dispatch alone. That a fenced commit of the run that lost its lease applies nowhere rests on PC-16 (the old lease's `renew` and its next `provider_call` read `LeaseLost` with the snapshot equal) and on the landed `stale_session_changes_nothing_after_a_takeover`.
  - Extends: ER-11, EM-19, EM-20 (`model_authority_changes_during_call`, `stale_session_changes_nothing_after_a_takeover`).
- **RA-11. With one worker on a store, a provider call longer than the lease's term is answered, and the worker's next pass renews the lease and relays the next request.** (U3; R24, A8; D8; scenario "one worker, and a call longer than the lease's term")
  - Authority: `renew`, which judges the token and the task's state and no expiry. One worker a store is the increment's condition (D8).
  - Check: given one worker and a peer that asks `ProviderCall` and one further request; when the call's hook moves the clock by 31,000; then the pass is `Relayed` and `answered(1)` is `Model`. When the worker passes again; `(added)` the store's clock stands past the lease's first expiry before that pass; then `renewed` is true, `did` is `Relayed`, and the task row holds token 1 and an expiry of the store's time plus 30,000. The case reads `renewed` from the worker's own pass, since the hand's `did` drops it.
  - `always`, with the `reachable` companion that the store's clock passed the lease's first expiry inside the call: it holds while no other worker claims the task. Needs: the clock passes the expiry inside the call: 31,000 is above the term of 30,000.
  - Witness: the scenario itself.
  - Falsifier: `(added; in no unit's list)` "the release guard compares the lease's expiry with the store's clock"; the pass reads `Ended(LeaseLost)`. No planted defect of U3 answers this row: it observes the stated condition.
  - Extends: EM-24 (`lease_is_renewed_by_the_stores_clock`), PC-18.
- **RA-12. A provider call counts as one request against `RunLimits::turns` and runs under the run's deadline.** (U3; R7; D9; no new case)
  - Authority: the worker. `Worker::run` compares `seq` with `limits.turns` ahead of `relay::relay`, and `advance` compares the pass's reading of the store's clock with the deadline ahead of the poll. Neither reads the request's variant. The deadline ends a run at the first pass at or past it; a call in flight is not cut.
  - Check: none new. The landed cases pass unchanged: `turn_cap_ends_a_looping_run`, `deadline_ends_a_run_by_the_stores_clock` and `turn_cap_ends_a_loop_on_tool_calls`. PR2 adds no line between the poll and the relay.
  - `always`, by the code's structure. Needs: none.
  - Witness: the first run of RA-4 to RA-6: seven requests under a cap of 64 turns.
  - Falsifier: `(added; in no unit's list)` "a path that relays a `ProviderCall` ahead of the check on `seq`"; no case of PR2 turns red. A case with `turns` 3 and four asks (three answers, then `TurnCap`, three log entries) is the row that would.
  - Extends: ER-1, ER-2.
- **RA-13. A body of at most 1,048,577 bytes crosses the run's pipe in one frame and reaches the port byte for byte. A longer body is never framed.** (U3; R1, R8, T8, A1; D2; scenario "the wired case" with its two frame legs)
  - Authority: the runner's encoder: a frame's body is at most `MAX_FRAME_BODY_LEN`, 1,048,581 bytes, which is one tag byte, three length bytes and 1,048,577 bytes (`request_frame` in `crates/tod-runner-child/src/wire.rs`). The body's bound is the frame's: the verb sets none.
  - Check: (a) given `ProviderCall(vec![0; 1_048_577])`; when `request_frame` encodes it; then it is `Ok` and reads back equal. (b) Given one byte more; then `Err(Fault::Encode)`, so no frame exists to write. (c) Given the wired world under a provider policy and a child peer that sends the body of 1,048,577 bytes; when the worker is driven; then a pass relays `ProviderCall` with `refused` `None`, `forwards()` holds one entry equal to the body, and the effect the peer then asks holds the bytes that `Returned` kept.
  - `always`. Needs: a cap of at least the quote, 1,048,833,000 at a limit of 64 (the wired world's `CAP` is 2^50); a child process on a real pipe. The guards of the landed wired world can fail a hung case and make no case pass.
  - Witness: row (c).
  - Falsifier: for (c), "the relay calls `model_call` for a `ProviderCall`, so `calls()` is not empty"; `forwards()` is empty. For (a), `(added; in no unit's list)` "the variant holds a second field"; the body at the bound no longer fits and (a) reads `Fault::Encode`.
  - Extends: ER-12, ER-13 (`the_bound_is_legal_and_one_over_it_is_refused`, `wake_context_at_the_frame_bound_crosses_a_child_frame`).
- **RA-14. Under a `ProviderCall` the arm's branch for an answer longer than one frame (`Refused(Invalid)`, or `AnswerFailed` behind a refused answer) is never taken, because the verb stores an answer over 1,048,577 bytes as the fault `Unknown`.** (U3; D6, D9; reply table, row 4)
  - Authority: the verb's bound (D6) ahead of the relay's bound (`MAX_MODEL_BYTES` and `fits` in the model arm).
  - Check: none can reach the branch through the verb. The lines stay covered by `model_authority_reply_fits_encoded_frame` and `model_refused_answer_past_the_frame_ends_answer_failed` where both arms run one function.
  - `unreachable`: the verb never returns `Answered` with more than 1,048,577 bytes. Needs: PR1's case of an answer padded to 1,048,578 bytes shows the verb's side (PC-12).
  - Witness: an answer of 32 bytes is relayed, and the padded answer reads `Recover(Retry)` by RA-4.
  - Falsifier: `(added; in no unit's list)` "the provider arm is a copy of the model arm"; the mutation stage over the arm's lines leaves a mutant of the copied length branch alive, and each surviving mutant is a ticket of type `defect`.
  - Extends: ER-10.
- **RA-15. The crate-private twin and `Kernel::provider_call` are one body. The public verb is the twin with the class and the charge dropped, and no published type gains the class.** (U3; T9; D9)
  - Authority: D9: the public verb keeps `ModelOutcome`.
  - Check: given PR2's head; then PR1's cases of the verb pass unchanged and `ModelOutcome` keeps its variants. The class is read through the relay alone, by RA-5 and RA-6: a test file under `tests/` cannot call a crate-private function.
  - `always`. Needs: none.
  - Witness: `model_call` and `charged_model_call`, which share `turn`.
  - Falsifier: `(added; in no unit's list)` "the twin copies the verb's body with no call of the guard"; the first rows of RA-10 turn red (`reply(1)` reads `Model`), and PR1's guard cases stay green, since they call the public verb.
  - Extends: EM-10 (#84's charged twin of `model_call`).

### PR3, U4: the pause read (PS)

#215 has no code yet, so the form of `KernelError::Paused` and of its arm in `map` is read from that specification. The store is paused exactly while the row `Key::Scope(ScopeId::STORE)` holds a time (`paused_at` is `Some`; a pause time of zero is a pause). The illegal state is a `forward`, a `call` or a tool job's submission whose checked commit applied while the store's row held a time.

- **PS-1. Under the store's pause `provider_call` and `model_call` answer `Paused` ahead of the quote, with nothing sent, reserved or stored.** (U4; R9, T7, A3; D7; scenario "the first read")
  - Authority: the store's scope row, read through `load_store_scope` (D7). The lease read stands ahead of the pause read, so a run that lost its lease reads `LeaseLost` under a pause too. The pause read stands ahead of the quote, so a paused call reads `Paused` ahead of `OverLimit` and `Denied(Budget)` and writes no budget alert note. The read stands behind the lease read and the admission snapshot and ahead of the checkpoint's read: `Denied(Read)`, `TooLarge` and the admission's `Contended` read ahead of `Paused`, and `Paused` reads ahead of the checkpoint's `NotFound` and `WrongTask`.
  - Check: given the store's row with a pause time; when `provider_call` of 100 bytes is called; then `Err(Paused)`, the store's snapshot and the caller's commit count equal across the call (the family's `assert_refused`), nothing sent, no `request` entry, no blob put, holds empty and `settled` 0; `(added)` `quotes.seen()` and `draws.drawn()` unchanged. Given the same store; when `model_call` is called; then the same, with nothing sent, no `input` entry and, `(added)`, `quotes.seen()` and `draws.drawn()` unchanged.
  - `always`. Needs: a live lease, a standing checkpoint and a cap that admits the call, so that the pause alone refuses.
  - Witness: pause, a call that reads `Paused`, resume, the same call served (PS-4).
  - Falsifier: "the pause is read behind the quote, so a hold stands"; `quotes.seen()` grows by one, and behind the reservation the snapshot and the commit count turn red too. The row "holds empty and `settled` 0" alone can stay green under it: behind the reservation the verb's error path settles the hold at nothing.
  - Extends: ES-1, ES-6, which PR3 narrows (#70's decision that bind and the dispatch mark honor the store's pause).
- **PS-2. Under the store's pause `run_tool` answers `Paused` ahead of the compute port's provision: nothing is provisioned, stored or submitted.** (U4; R9, T7, A3; D7; scenario "the tool call", first row)
  - Authority: the store's scope row, read ahead of `sandbox_of`, since no kernel code releases an instance (D7).
  - Check: given a task that holds no instance and the store's row with a pause time; when `run_tool` is called with a command of the first form; then `Err(Paused)`, `live()` is empty, no `Wait` and no call note stand, the store's snapshot is equal and `submitted()` is empty. The tools' world holds no counter of draws, so this row reads nothing provisioned alone.
  - `always`. Needs: a task that holds no live instance. Where it holds one, `sandbox_of` provisions nothing and a late read is invisible to `live()`.
  - Witness: pause, the refused call, resume, the call served with one instance and one submission.
  - Falsifier: "`run_tool` reads the pause behind the provision"; `live()` holds one instance of the task.
  - Extends: ES-6 (`refusal_legs`: "rows 1 and 2 refuse before any held read").
- **PS-3. A pause time on a scope of the task's own chain refuses none of the three verbs.** (U4; OQ10; D7; rows "a pause on the task's own scope")
  - Authority: the store's row alone, as `claim` reads it in #215 (#209: "A pause on a scope of the task's own chain refuses no claim").
  - Check: given the task's own scope row put with a pause time, `(added)` which the row read back holds, and the store's row absent; when each verb is called; then each is served: `provider_call` answers 32 bytes and `forwards()` holds one entry, `model_call` the same in `calls()`, and `run_tool` returns an id and `submitted()` holds one.
  - `always`. Needs: the scope's put stands before the verb's first read. A put inside the verb moves a chain row and reads `Contended`, which is another rule.
  - Witness: the row itself.
  - Falsifier: "a paused chain scope refuses"; each row reads `Paused`, as a read through `judged_chain` would give.
  - Extends: ES-5. It differs by design from `bind` and the dispatch mark, which count a chain's pause.
- **PS-4. The store counts as paused exactly while its row holds a time. An absent row and a row with no time both serve, and the checked commit expects `Absent` for the first and the version read for the second.** (U4; D7; rows "after `resume` each is served")
  - Authority: `load_store_scope` and `expect_of` in `crates/tod-kernel/src/gate/mod.rs`.
  - Check: (a) given a store that was never paused; then each verb is served: every landed case of the three verbs. (b) Given a pause and then a resume, so that the row stands with no time, `(added)` which the row read back shows; when each verb is called; then it is served and its log holds one entry.
  - `always`. Needs: for row (b), the row standing with no time, which a resume alone produces.
  - Witness: rows (a) and (b).
  - Falsifier: "the check expects a version where the row is absent"; row (a) turns red, so a landed case already turns it red. `(added; in no unit's list)` for row (b): "the check expects `Absent` where the row stands with no time, or any stored row counts as paused"; row (b) reads `Contended` or `Paused`.
  - Extends: ES-2 (the ways `FirstPause` and `AfterResume` of `pause_racing_a_bind_wins`).
- **PS-5. A store's row that cannot be read, or that stands out of the store's own shape, answers `Unavailable` from each of the three verbs, with nothing sent, reserved or provisioned.** (U4; R9; D7; rows "the store's row in another shape")
  - Authority: `load_store_scope`, which answers `Unavailable` for a row whose fields other than `created_at` and `paused_at` differ from `Scope::store`. The read fails closed.
  - Check: given the store's row put with another authority, paused or not; when each verb is called; then `Err(Unavailable)`, the store's snapshot equal, nothing sent and `live()` empty. A failed `get` of the row has no row here (the section on rules that no case observes).
  - `always`. Needs: a misshapen row with no pause time is the stronger row: a verb that reads the time alone would serve it.
  - Witness: the row put back in the store's shape, then the call served.
  - Falsifier: "a failed read of the row serves the call"; the snapshot differs where the first read alone takes the error as no pause, since the checked commit then expects `Absent` against the standing row and refuses the call behind the hold. Where the check is dropped too, the call is served and a log holds an entry.
  - Extends: ES-1 (the row "the store's row in another shape" of `paused_row`). Through the relay this refusal reads `Refused(OutcomeUnknown)` by the landed refusal map. The tag overstates here: nothing was sent or reserved.
- **PS-6. A pause that commits behind the first read and ahead of the request commit fails that commit. The call answers `Paused`, sends nothing, and its hold settles at nothing.** (U4; R9, T7; D7; scenario "the check in the commit")
  - Authority: the request commit, which checks the store's row at the version read or as `Absent`. The check stands at one place for the three calls of the model path, `model_call`, its charged twin and `provider_call`: the model path's one request commit (`Turn::admit` for the label `Request`). It stands behind the admission's guards, so a pause planted with a lost lease reads `LeaseLost`, and a commit planned again keeps the check.
  - Check: given a store that was never paused (way 1) and one that was paused and resumed (way 2), and a pause planted by a hook ahead of the request commit itself (commit 2 of `provider_call`, commit 3 of `model_call`, by the model file's `before_commit(store, n, hook)`); when the verb is called; then `Err(Paused)`, that commit's attempt reads `Err(Conflict(Key::Scope(ScopeId::STORE)))`, nothing sent, no `request` entry at the position, holds empty and `settled` 0. The leg over `provider_call` stays beside the leg over `model_call`: it turns red where a later change gives the provider verb a request commit of its own.
  - `always`. Needs: the hook ran once inside the window (`ran().before_commit` is 1). What a refusal at the commit leaves: nothing sent, no `request` entry, the hold settled at nothing; the spend row moved, and the body's parts and manifest and, for `model_call`, the `input` entry may stand.
  - Witness: the same call with no hook is served.
  - Falsifier: "the pause is read at the first read alone"; the call returns `Ok` and a log holds one entry. `(added; in no unit's list)` "a second read ahead of the hold in place of a check inside the commit"; red only where the hook stands at the request commit itself.
  - Extends: ES-2, EM-3, EM-6 (`pause_racing_a_bind_wins`, `pause_racing_a_mark_wins`).
- **PS-7. Behind a failed check of the store's row a model verb reads the row again. It answers `Paused` only where the row holds a time, and `Contended` where the row moved and holds none. Nothing is sent either way.** (U4; D7; scenario "a pause and a resume both planted")
  - Authority: the second read of the store's row (D7), which stands with the check at one place for the three calls of the model path, the model path's one request commit. A row that cannot be read at the second read answers `Unavailable`. `run_tool`, whose commit plans again on every conflict, also reads the row again: `Paused` where it holds a time; otherwise the commit is planned again at the row's new version and the call is served.
  - Check: given ways 1 and 2 of PS-6 and a pause and a resume both planted by the hook ahead of the request commit; when each model verb is called; then `Err(Contended)`, that commit's attempt reads `Err(Conflict(Key::Scope(ScopeId::STORE)))`, the logs are empty, holds are empty and `settled` is 0. `run_tool` has no row for this state (the section on rules that no case observes).
  - `always`. Needs: both puts inside one hook, so that the row's version moved and its time is `None` at the second read.
  - Witness: the row itself, and then the same call served.
  - Falsifier: "a failed check of the row answers `Paused` where the row holds no time"; the row reads `Paused`.
  - Extends: ES-2, ES-4 (a send again raced behind its lookup answers `Contended`). Through the relay `Contended` reads `Refused(Busy)`.
- **PS-8. A pause that commits behind `run_tool`'s first read fails the commit that stores the wait: the call answers `Paused`, no wait stands and nothing is submitted.** (U4; R9, T7; D7; scenario "the tool call", second row)
  - Authority: the one transaction of `run_tool` that puts the task row, the wait and the call note under the fence, with the check of the store's row added.
  - Check: given a store that was never paused and a pause planted between `run_tool`'s first read and its commit; when the verb is called; then `Err(Paused)`, `(added)` the commit attempt that stores the wait reads `Err(Conflict(Key::Scope(ScopeId::STORE)))`, no `Wait` and no call note of the call stand, the task row's `exposed` is unchanged and `submitted()` is empty.
  - `always`. Needs: the hook ran once, inside the window. One provisioned instance and the input's blob may stand behind the refusal, since the provision stands ahead of the commit. The instance stands until its term: the task's next `run_tool` reuses it, and once a pause outlasts the term `run_tool` reads `Unavailable` for that task, since no kernel code releases an instance.
  - Witness: the same call with no hook returns an id, and `submitted()` holds one.
  - Falsifier: "the pause is read at the first read alone", at `run_tool`; the call returns an id. `(added; in no unit's list)` "the check reads the row's version once, outside the loop that plans the commit"; the loop plans the same refused commit again and the call reads `Contended`.
  - Extends: ES-2 (the hook block of `commit_legs`).
- **PS-9. A call whose request commit applied before the pause committed is sent, stored, settled and released. A tool call whose wait committed before the pause is submitted.** (U4; R9; D7, the boundary; scenario "a call sent before the pause runs on"; no planted defect)
  - Authority: the checked commit is the last place that reads the pause, and it is the boundary of "runs on". The release guard checks the fence, the task's version and the chain's rows, and the store's row is none of them.
  - Check: (a) given a pause put from inside the stand-in's hook; when `provider_call` of 100 bytes returns; then `Answered` with 32 bytes and a charge of 228,000, holds empty, `settled` 228,000 and the `output` entry stands; `(added)` the store's row holds the pause time when the call returns, and the hook ran once. (b) Given a pause planted by the callback of `Hooked::record_commits`, which runs behind `run_tool`'s applied commit and ahead of its submit; then the verb returns an id, `submitted()` holds one job of that id and the wait stands `Open`; `(added)` the store's row holds the pause time when the call returns, and `ran().recorded` shows that the callback ran for that commit.
  - `always`. Needs: the pause lands behind the checked commit: inside the port's hook for (a), behind the commit for (b).
  - Witness: rows (a) and (b).
  - Falsifier: `(added; in no unit's list)` "the release guard also checks the store's row"; row (a) returns `Paused` or `OutcomeUnknown` with the charge paid. `(added; in no unit's list)` for (b): "the verb reads the pause again ahead of the submit and cancels the call"; `submitted()` is empty.
  - Extends: ES-4 ("A mark that committed before a pause still makes its one delivery"), EM-19.
- **PS-10. Through the relay a call that the pause refused reads `Refused(Denied)`, and the run goes on.** (U4; R9, T9; D7; scenario "through the relay")
  - Authority: the arm of `map` for `Paused`, which PR3 sets to `Denied`; no tag is added and no other arm changes. The tag keeps its sentence "The gate or the cap denied the call": PR3's decision file says that the store's pause is read through the gate's loader and is covered by it. `KernelError::Paused` needs an arm in three exhaustive matches of the kernel: `Display`, the step's `is_refusal` and the relay's refusal map. #215 adds the three, and PR3 changes the map's arm alone. Under an open wait of the run a `Paused` starts the wait rule's read-and-plan state, as every error of a charged call does; no row reads that (the section on rules that no case observes).
  - Check: given a hand built by `model_hand` and the store's row with a pause time; when the pass relays `ModelCall`; then `turn.refused` is `Some(Paused)`, `answered(1)` is `Refused(Denied)`, the pass is `Relayed`, nothing sent and `spend()` is unchanged.
  - `always`. Needs: the pause stands before the pass.
  - Witness: the row, then a resume and the run's next `ModelCall` served.
  - Falsifier: "`map` answers `Invalid`"; the reply reads `Refused(Invalid)`.
  - Extends: ER-9, ES-8 (`revoked_read_leg`).
- **PS-11. The store's row is checked in the request commit alone. The deepest chain that takes a turn stays 56 scopes, and a chain row that moved with no pause still answers `Contended`.** (U4; R23; D7; the cut group "a chain's scope row that moved")
  - Authority: #80's decision "A chain of 56 scopes is the deepest that takes a model turn". The admission leaves room for six entries: the request commit of `provider_call` adds its one put, two absence checks and the check of the store's row, so its deepest chain is 56 scopes too.
  - Check: given PR3's head; then `a_scope_chain_past_the_input_commit_is_refused_ahead_of_the_quote` and the leg of `a_renewal_inside_a_turn_is_planned_again` that puts each chain row again pass unchanged.
  - `always`. Needs: a chain at the file's `DEEPEST`.
  - Witness: a turn at depth 56 is served on a store that was never paused.
  - Falsifier: "the check joins the shared admission, so a chain of 56 is refused"; the landed case of the deepest chain turns red, by design.
  - Extends: EM-7, EM-23.

## Requirements and invariants, with the records that observe them

A proposed record observes a rule where its check reads it. An implemented claim is listed where the rule rests on landed behavior that the increment reuses; each is a claim under test.

| Id | In short | Proposed records | Implemented claims it rests on |
|---|---|---|---|
| R1 | one request on the run's own pipe, answered as the lease's task | RA-1, RA-2, RA-13 | ER-9, ER-12, ER-13 |
| R2 | reserved before the send and settled after it; over the cap nothing is sent or stored | PC-3, PC-4, PC-7, PC-8, PC-13 | EM-1, EM-2, EM-5, EM-6, EM-9, EM-21 |
| R3 | a `request` and one terminal entry a call, named by task, run and scope; the parts; the answer's bound | PC-1, PC-5 to PC-7, PC-10 to PC-12; PC-14 through PC-7 and PC-10 | EM-8, EM-13 to EM-17, EM-26 |
| R4 | the body is not read for its meaning; the policy's model and limit; the handed bytes are sent | FW-1, PC-3, PC-9 | EM-4, EM-13, EP-15 |
| R5 | `forward` makes one attempt an id, classed and charged as `call` | FW-1 to FW-7; at the verb, PC-11 for one class charged zero and PC-12 for a fault charged the hold | EP-1 to EP-7, EP-10, EP-13, EP-14; EM-8 and EM-9 for the charge by class in the landed settle |
| R6 | a run is of one kind | RA-9 | ER-6, EM-18 |
| R7 | one turn, the deadline and the wait budget; `Invalid` goes on and `Unauthorized` ends the run | RA-4 to RA-7, RA-12 | ER-1, ER-2, ER-3, ER-5, ER-7 |
| R8 | a body over 1,048,577 bytes is never framed | RA-13 | ER-13 |
| R9 | the three verbs refuse under the store's pause | PS-1, PS-2, PS-5, PS-6, PS-8, PS-9, PS-10 | ES-1, ES-2, ES-6, ES-8, ER-9 |
| R21 | a kill at each commit leaves the scope under its cap; a successor is answered | PC-19 | EM-11, EM-12 |
| R22 | no live call, sleep, elapsed time or rate over trials | the form of every check: PC-16, RA-10 and RA-11 move the store's clock by 31,000 in a hook, and RA-13's case runs under the guards of the landed wired world, which can fail a hung case and make no case pass | none: a rule of the cases' form |
| R23 | the checks pass; the sealed files and the measures keep | FW-8, PC-20, PS-11 | EM-22, EM-23, ER-12 |
| R24 | the answer behind #84's guard; one worker a store; the limit with two | PC-16 to PC-18, RA-10, RA-11 | EM-19, EM-20, EM-24, ER-11 |
| R26 | the host writes no secret of its own on this path, and a fault's detail reaches no record, payload, reply or log | PC-11, whose one leg reads the class's name as the payload where the scripted detail differs | EM-8, EM-25. A canary leg under a provider policy is a rule that no case observes (the section on rules that no case observes) |
| T1 | settled spend plus holds at most the cap | FW-2, PC-4, PC-8, PC-13, PC-19 | EP-2, EM-1, EM-2, EM-9, EM-12 |
| T2 | the kernel parses no byte a run supplied | PC-3, PC-9 | EM-13; #80's decision "The host parses no byte a run supplied" |
| T3 | the model and the output limit are the policy's | PC-3, PC-9, RA-1, RA-2 | ER-6 |
| T5 | a request is rebuilt byte for byte; no copy of a body beyond its parts | PC-5, PC-6, RA-9 | EM-13 to EM-16 |
| T6 | a task finishes from the record alone | PC-1, PC-19, RA-10; PC-2 through rows of PC-6 and PC-19 | EM-11, EM-17 |
| T7 | the store's pause stops a run's calls | PS-1, PS-2, PS-6, PS-8 | ES-1, ES-2, ES-6 |
| T8 | one caller a channel | PC-1, RA-2, RA-13 | EM-17, ER-13 |
| T9 | sealed files, stored forms and the port's other sentences keep their bytes | FW-4, FW-7, FW-8, PC-20, RA-1, RA-15, PS-10 | EP-1, EP-6, EM-22, ER-12 |
| T10 | the stored bytes are the bytes handed to the port; no stored answer is longer than the wire carries | FW-1, PC-7, PC-9, PC-12 | EM-3, EM-13, EM-14, ER-10 |
| T11 | an answer reaches a run only while its fence, its task's version and its read grant stand | PC-1, PC-8, PC-16, PC-17, RA-10 | EM-7, EM-19, EM-20, ER-11 |

R25, the stop conditions, is a rule of process: no record is due.

Seven proposed records stand in no row above. Each observes a decision and no requirement or invariant of its own: PC-15 (D3, D8), RA-3 (D9), RA-8 (D9), RA-14 (D6, D9), PS-3 (D7, OQ10), PS-4 (D7) and PS-7 (D7).

## The cases by ticket: place, counted lines and the obligation of each group

Counted lines are the settled plan's: each case is a landed case's counted lines, less the legs it drops, plus what it adds. `(added)` rows are this specification's, and three planned groups of PR1 fold into their neighbours. The lines of the added rows and of the folds are estimates and are not counted on a landed twin's fixture. Production lines are the sketch's, as "The forms taken" states them: about 245, about 176 and about 34. The figures of this section replace the settled plan's. Test files of the kernel stand under `crates/tod-kernel/tests/`.

Every kernel case stands inside its file's module `acceptance::p5`, with one exception: the verb's rows of package 6's table stand in `acceptance_p6.rs` under the module `acceptance::p6` and run by that prefix. The grader runs the increment's cases when package 5 is accepted again, at the increment's last head, on the holdout seeds and by a run other than the builders'. Whether the child path's process cases stand in this family is ruled in their own increment.

Each ticket is of class `kernel`, with the formal and mutation lanes. The class is named by what a mistake would cost most. In PR1 a mistake spends above the cap or stores other bytes than were sent. In PR2 it lets a run's request pass a rule of the relay, or lets one program stop the worker. In PR3 it lets a call start under a pause. All three change the core and the kernel on the path of every model call.

Four cases or groups of rows, 154 counted lines, have no landed twin and are built from counted pieces: two of PR1, the cap's overlap and the parts (105 lines), the second task of PR2's first group (40) and PR3's rows on the store's pause alone (9). The about 19 lines that PR1's two folded groups keep, the two tasks' assertion and the positions' rows, have no twin either.

A fixture note for PR1: the model path's `Case` holds one run, so PC-1 and PC-19 take further run ids with a `begin_run` each. The rows of PC-2 stand inside the parts' case and the kill sweep and take no run id of their own, and PC-14 has no case. PC-19's successor begins its run on the second handle, since the first is dead.

**PR1** (U1 276 counted lines; U2 743 counted lines, about 644 with the three folds).

| Group | Test file | Observes | Lines | Counted on |
|---|---|---|---|---|
| A forward under a fresh id, with its scripted fault | the tests of `crates/tod-core/src/ports/model_access.rs` | R4, R5; D4; FW-1, FW-6 | 43 | `the_stand_in_answers_and_logs_any_offsets` |
| The spent ids in both orders | the same | R5; D4; FW-3, FW-4, FW-5 | 45 | `submit_and_call_keep_separate_histories` |
| The suite fails four flawed adapters | the same | R5, T1; D4; FW-2 to FW-5 | 84, of which `Flawed::forward` is 30 | `the_call_suite_fails_each_flawed_adapter` |
| The suite's case | `crates/tod-core/tests/conformance.rs` | R5; D4; FW-2, FW-7, FW-8 | 42 | `in_memory_answers_offsets_out_of_shape_within_the_quote` |
| Six `forward` bodies of the other test types | `support/p5_model.rs` (`Quotes`), `acceptance_p5_takeover.rs` (`Returned`, `FullAnswer`), `acceptance_p5_wait.rs` (`Kept`, `Free`), `crates/tod-runner-child/tests/support/world.rs` (`Returned`) | D4, no default body; FW-8 | 62 | each at its `call` body's count |
| `(added)` One precision in the rows above: rule 5 of the suite in both orders | the tests of `model_access.rs` | R5; FW-5 | about 4 | an estimate |
| One call is reserved before it is sent and settled after, with `OverLimit` and the answer of another model as legs | `acceptance_p5_model.rs` | R2, R3, R4; D3; PC-3, PC-4 (a), PC-7, PC-9, PC-10, PC-13 | 158 | the setup, hook, turn loop and check of `model_call_is_charged_to_its_task` |
| The cap admits one of two overlapping calls | the same | R2, T1, A2; PC-4 (b), (c) | 60 | no twin: the racing leg and the over-cap asserts of that file |
| One fault class, `Throttled`: the planned group of seven classes, 55 lines, folds to one leg | the same | R3, R5; PC-11 | about 10 | an estimate; one class of the first leg of `provider_error_maps_to_one_recovery` |
| Two tasks: the planned case, 43 lines, folds into the first case as one assertion that the `output` entry names the call's task, run and scope | the same | R3; PC-14, through PC-7 and PC-10 | about 4 | an estimate |
| The positions: the planned case, 30 lines, folds into the parts' case (the second body is the run's second call) and the kill sweep (the successor's position and the dead run's rows) | the same | T6; PC-2, through rows of PC-6 and PC-19 | about 15 | an estimate |
| The parts | the same | R3, T5; D6; PC-5, PC-6 | 53 | no twin: `Case::stores` |
| An answer over the bound | the same, with one control of `Quotes` in `support/p5_model.rs` | R3, T10; D6; PC-12 | 38 | `model_authority_reply_fits_encoded_frame` |
| The guard, two rows | the same | R24, T11, A8; D8; PC-16, PC-17 | 67 | `a_lease_lost_ahead_of_the_send_is_answered_as_lost` |
| The kill sweep | the same | R21, T1, A7; D11; PC-19 | 164 | the sweep of `model_call_survives_a_kill_at_each_commit` |
| The verb's rows of `VERB_PUTS`, the sweep's call and the funded case's kinds | `acceptance_p6.rs`, under the module `acceptance::p6` | D3, T9; PC-15, PC-20 | 60 | the rows of `model_call` in that file |
| The fixture: `Handle::provide` and a provider policy | `acceptance_p5_model.rs` | | 15 | |
| `(added)` A second worker's claim between the hold and the request commit: a third row of the guard's case, on that case's setup, planted by the store's hook ahead of the commit | the same | T11; D3, step 6; PC-8 | about 30 | an estimate; nearest: `a_lease_lost_ahead_of_the_send_is_answered_as_lost` |
| `(added)` An answer of exactly 1,048,577 bytes | the same | R3; PC-12 | about 8 | an estimate |
| `(added)` A run id whose checkpoint names another task | the same | R3, T8; PC-1 | about 8 | an estimate |

PR1 totals: the settled plan's 1,019 counted lines, less about 99 for the three folds (45, 39 and 15), plus about 50 added (30, 8, 8 and 4): about 970 in all. By the sketch's count of about 245 production lines, which leaves the suite's 55 to 84 lines out, that is about 4.0 test lines a production line. PR1 stands above three to one, and the column "Observes" names the obligation of each group. PR1's remedy: where its draft passes 500 production lines, U1 leaves as a pull request of its own; every ticket stops at 600. The verb's rows of `VERB_PUTS`, the sweep's call and the funded case's kinds stand in `acceptance_p6.rs` under the module `acceptance::p6`, the one exception to "inside `acceptance::p5`", and run by that prefix. Two cases have no landed twin and are the least firm: the cap's overlap and the parts. Of the 178 lines that the settled plan counts as built with no twin, 105 stay in these two cases; the cap's case takes its over-cap asserts from a landed case.

**PR2** (U3).

| Group | Test file | Observes | Lines | Counted on |
|---|---|---|---|---|
| The arm's outcomes, and a malformed body in one task | `acceptance_p5_takeover.rs` | R7; D9; RA-2, RA-4, RA-5, RA-6 | 86: the table less its refused answer 46, the second task 40 | `lost_outputs_leg` and `model_stop_leg`; the second task has no twin. No landed case observes the rule: under a model call both classes end the run |
| A refused answer | the same | D9; RA-3 | 13: a row of the table, 8, and its run's start, 5 | `model_refused_leg`, through the lines both arms share |
| The wait budget | the same | R7; D9; RA-7 | 25 | the first leg of `zero_budget`; the twin's call with the limit is new |
| One kind a run | the same | R6; D5; RA-9 | 22 | the leg of `takeover_leg` for a worker with no policy |
| The lease and a long call | the same | R24, A8; D8; RA-10, RA-11 | 93: the long call 33, the two workers 60 | `model_authority_budget_edit_preserves_reply_grant`; `model_authority_changes_during_call` |
| The wired request and the frame bound | `crates/tod-runner-child/tests/acceptance_wired.rs` | R1, R8, A1; RA-2, RA-13 | 83: the wired case 71, the two frame legs 12 | `wake_context_at_the_frame_bound_crosses_a_child_frame` with its peer; the request leg of `the_bound_is_legal_and_one_over_it_is_refused` |
| The fixture: `World::hand` takes either policy; `provider_hand` beside `model_hand` | `acceptance_p5_takeover.rs` | | 25 | |
| The variant's number and the two counts | the unit tests of `crates/tod-core/src/run.rs` | R1, T9; D2; RA-1 | in no counted figure: one value a table and two changed figures | the landed tables of that file |
| `(added)` A wait open and a wait budget of 400,000, two calls | `acceptance_p5_takeover.rs` | R7; RA-7 | about 20 | an estimate; the row sets the budget by `with_provider(policy, budget)` on the hand's worker, about 3 lines |
| `(added)` A `ModelCall` under a model policy that faults `Invalid` | the same | R7, the one exception; RA-5 | about 8 | an estimate |

PR2 totals: 347 counted lines, about 28 added (20 and 8), about 375 in all. By the sketch's count of about 176 production lines that is about 2.1 test lines a production line (2.0 on the counted lines alone). The 93 lines of the lease cases observe a limit that PR1's decision file states and that no line of PR2 makes, and they stand in PR2 because the relay's arm is PR2's. The wired case costs 71 lines because the wired world plays one fixed script and takes a second policy and three forced arms.

**PR3** (U4).

| Group | Test file | Observes | Lines | Counted on |
|---|---|---|---|---|
| The first read | `acceptance_p5_model.rs` for the model verbs, `acceptance_p5_tools.rs` for `run_tool` | R9, A3; PS-1, PS-2, PS-4 | 50 | the denied leg of `model_call_is_charged_to_its_task`; a row of `refusal_legs` |
| A row that cannot be read | the same two | D7; PS-5 | 14 | the row "the store's row in another shape" of `paused_row` in `acceptance_p6_denial.rs` |
| The check in the commit | the same two | R9; D7; PS-6, PS-7, PS-8 | 64 | the two rows and the race block of `pause_racing_a_bind_wins`; the hook block of `commit_legs` |
| A chain's scope row that moved with no pause | none: cut | D7; PS-11 | 0 | the leg of `a_renewal_inside_a_turn_is_planned_again` that puts each of three chain rows again and reads `Contended` |
| A call sent before the pause runs on | the same two | R9; D7, the boundary; PS-9 | 28 | `model_authority_budget_edit_preserves_reply_grant`; the third block of `commit_legs` |
| The store's pause alone | the same two | D7, OQ10; PS-3 | 9 | no twin |
| The tag | `acceptance_p5_takeover.rs` | R9; PS-10 | 12 | the denied block of `revoked_read_leg` |
| The tool case's wrapper and the pause's helpers | `acceptance_p5_tools.rs` 6; `support/rig.rs` 20 (`pause`, `resume`, `pause_hook`) | | 26 | four helpers of `acceptance_p8_alerts.rs` |

PR3 totals: 203 counted lines, none added, 203 in all. By the sketch's count of about 34 production lines that is about 6.0 test lines a production line. What keeps it above three to one: the check stands at one place for the three calls of the model path, the model path's one request commit, so the production lines are few. The settled plan's words are "seven places", a read and a commit check in each of three verbs and one arm of `map`; they are five in the diff: the first reads of `model_call` and of `provider_call`, that one commit, `run_tool` with its read and its check, and the arm of `map`. Its planted defects reach each of them, and the cases stand in three test worlds, the model verbs', the tools' and the relay's. The group "a call sent before the pause runs on" answers to no planted defect; without it PR3 stands at 175 lines, about 5.1 to one, and the decision file's sentence on that limit has no case.

The increment: about 1,548 test lines (about 970, about 375 and 203) against about 455 production lines by the sketch (245, 176 and 34): about 3.4 test lines a production line.

## Files by ticket

One production file is new: `crates/tod-kernel/src/model/provider.rs`, a child module of the model path's module, which reaches the private turn type and the release guard with no change of visibility. Every other file is changed in place, and the kernel gains no test file (D19).

| File | What changes | Ticket |
|---|---|---|
| `crates/tod-core/src/ports/model_access.rs` | `ProviderRequest`, `forward`, the stand-in's `forward` with its log, `conformance_forward`, the unit cases | PR1 |
| `crates/tod-core/src/ports/wiring.rs` | one sentence on the method's caller | PR1 |
| `crates/tod-core/src/verbs.rs` | `ProviderPolicy` | PR1 |
| `crates/tod-core/src/run.rs` | `RunRequest::ProviderCall` and the tag tables | PR2 |
| `crates/tod-core/tests/conformance.rs` | one case | PR1 |
| `crates/tod-kernel/src/model/provider.rs` (new) | `Kernel::provider_call` (PR1); its crate-private twin (PR2); the first pause read of `provider_call` (PR3) | PR1, PR2, PR3 |
| `crates/tod-kernel/src/model/mod.rs` | the module line and the header; the turn's policy is a `ModelPolicy` with an empty instruction text, made from the provider policy's two versions (PR1); the first pause read of `model_call` and the check in the model path's one request commit, which is the one place for `model_call`, its charged twin and `provider_call` (PR3) | PR1, PR3 |
| `crates/tod-kernel/src/tools/mod.rs` | the pause read of `run_tool` and the check in the commit that stores the wait | PR3 |
| `crates/tod-kernel/src/worker/mod.rs`, `crates/tod-kernel/src/worker/relay.rs` | `RequestKind::ProviderCall`, `Worker::with_provider`, the provider arm, and the model arm's use of the model path's constant for the answer's bound (PR2); the arm of `map` for `Paused` (PR3) | PR2, PR3 |
| `crates/tod-kernel/tests/acceptance_p5_model.rs` | the verb's cases (PR1); the pause's cases of the model verbs (PR3) | PR1, PR3 |
| `crates/tod-kernel/tests/acceptance_p5_takeover.rs` | a `forward` body twice (PR1); the relay's cases (PR2); the pause's tag (PR3) | PR1, PR2, PR3 |
| `crates/tod-kernel/tests/acceptance_p5_wait.rs` | a `forward` body twice | PR1 |
| `crates/tod-kernel/tests/acceptance_p5_tools.rs` | the pause's case of `run_tool` | PR3 |
| `crates/tod-kernel/tests/acceptance_p6.rs` | the rows of `VERB_PUTS`, the sweep's call, the funded case's kinds | PR1 |
| `crates/tod-kernel/tests/support/p5_model.rs` | `Quotes::forward` and one control | PR1 |
| `crates/tod-kernel/tests/support/rig.rs` | `pause`, `resume`, `pause_hook` | PR3 |
| `crates/tod-runner-child/tests/acceptance_wired.rs` | the wired case and the two frame legs | PR2 |
| `crates/tod-runner-child/tests/support/world.rs` | a `forward` body (PR1); a provider policy and three arms (PR2) | PR1, PR2 |
| `docs/decisions/` | one file a decision, in the ticket that makes it | PR1, PR2, PR3 |

**Shared files.** `crates/tod-kernel/src/model/provider.rs` (PR1, then PR2 and PR3); `crates/tod-kernel/src/model/mod.rs` (PR1, then PR3); `crates/tod-kernel/src/worker/relay.rs` (PR2 and PR3); `crates/tod-kernel/tests/acceptance_p5_takeover.rs` (PR1, then PR2 and PR3); `crates/tod-kernel/tests/acceptance_p5_model.rs` (PR1, then PR3); `crates/tod-runner-child/tests/support/world.rs` (PR1, then PR2). PR2 and PR3 stand beside each other: the later of the two to land takes the other by a merge and keeps every line of the earlier. In the takeover test file each adds its cases at the module's end, and PR3's one assertion stands on `model_hand`, which PR2's change keeps.

**What a merge of PR2 and PR3 must keep.** PR2 moves the verb's body into the function behind the twin, and PR3 adds its read in that body. So the later of the two to land keeps the read in the one body, ahead of the quote. PR3 adds a field to the model path's turn where it carries the row's version, so each place that builds the turn sets it. #215 and PR2 both change the relay's file, with no overlap: an arm of `map`, and the provider arm.

**Matches the new variant forces.** In the relay's source, three: `Rule::admit`, the dispatch match of `relay` and `kind_of`, with the enum `RequestKind`. In tests, four: `request_tag` in `crates/tod-core/src/run.rs`, and `kind_name`, `request_kind` and the match of the wired world's bare driver fixture in `crates/tod-runner-child/tests/support/world.rs`. None stands in a source file of the child-process runner.

**Landed test code that the build changes** beyond the two unit assertions: the typed length of `VERB_PUTS`, an arm in `run_puts` and in the funded case's match, and a call in `every_verb`; a `forward` body in seven test types; an arm for each new flaw in `Flawed::call`; `request_tag` and `requests()`; `kind_name`, `request_kind` and the match of the wired world's bare driver fixture. No landed assertion changes its expected value but the two.

## The planted defects by unit

The probe plants each defect of a ticket's list at the ticket's head, in a session that built none of it. The rule of the list: a defect with no line in the ticket's diff is not on the ticket's list, and this section names the landed case that holds it. Each table keeps every defect of the settled plan's list for its unit, word for word. A row names the record whose check turns red, the wrong value or reply that shows, and whether the defect is on the ticket's list. Each landed case named in the last column is `unaudited`; the implemented claim in brackets, in the second file, names it under "Held by".

**U1** (5; all five on PR1's list).

| Defect | Record and row | What shows | On the ticket's list |
|---|---|---|---|
| "the stand-in forwards again under a spent id" | FW-3, the repeats | `forwards()` holds two entries where one is due | yes |
| "the stand-in's answer ignores `max_output`" | FW-2, the row at limit 8; suite rule 2 | 32 bytes at 228,000 against a quote of 132,000 | yes |
| "`forward` keeps a set of its own beside `call`'s" | FW-4, the first order | `call` under A answers; `calls()` holds one entry | yes |
| "the stand-in spends a forwarded id in `submit`'s set" | FW-5, the first row | `submit` under A reads `Duplicate` where `New` is due | yes |
| "the log leaves out the limit" | FW-1 | the logged limit reads 0 where 64 is due | yes |

**U2** (16; nine on PR1's list).

| Defect | Record and row | What shows | On the ticket's list |
|---|---|---|---|
| "the send stands ahead of the reservation's commit" | PC-4 (a) | no hold inside the hook | yes |
| "the hold is quoted with an output limit of 0" | PC-3; PC-4 (a) | the quote seen is 100,000 at limit 0; the hold in the hook is 100,000 where 356,000 is due | yes |
| "`forward` is handed a limit other than the policy's" | PC-9 (a) | the logged limit differs from 64 | yes |
| "the `request` entry is committed behind the send" | PC-7; PC-19 at n = 2 | no `request` entry inside the hook; one log entry at n = 2 | yes |
| "the settle posts the hold in place of the answer's cost" | PC-13 | `settled` reads 356,000 where 228,000 is due | no: the line is the landed settle's; `model_call_is_charged_to_its_task` holds it (EM-9) |
| "a `Server` fault settles at zero" | PC-11; the planned row of `server` left with the fold, so no leg of the verb reads it | `settled` grows by 0 where 356,000 is due | no: the line is the landed settle's; `provider_error_maps_to_one_recovery` holds it (EM-9) |
| "`OverLimit` mints an id" | PC-3, the row at 355,999 | the draw count grows by one | yes |
| "the second call of a run takes position 0 again" | PC-2, at the second body of the parts' case (PC-6) | `Contended` where `Answered` is due | yes |
| "the manifest's hash is of other bytes" | PC-5, the 100 bytes | the rebuild refuses `PromptHashMismatch` | yes |
| "the parts are listed out of order" | PC-5, the 20,000 bytes | the rebuild refuses `PromptHashMismatch` | yes |
| "an answer one byte over the bound is stored" | PC-12, the row at 1,048,578 | the `output` stands and `Answered` returns | yes |
| "an entry of the second task carries the first task's id" | PC-14, which has no case of its own | an entry names the other task | no: no line of the ticket exists where it can be planted, since every entry takes its task from the lease's row of the call; `model_call_is_charged_to_its_task` holds the entries' task for `model_call` (EM-17) |
| "the answer is returned with no guard" | PC-15; PC-16 | four transactions where five are due; `Answered` where `LeaseLost` is due | no: the line is the landed settle's; the `model_authority_*` cases and `a_funded_model_turn_puts_no_scope` hold it (EM-19) |
| "the guard stands ahead of the settle, so a refused guard leaves the hold" | PC-15; PC-16 | the last two commits read `[]`, `[Spend]`; one hold of 356,000 and `settled` 0 | no: the line is the landed settle's; `model_authority_changes_during_call`, with `one_call_stands`, holds it (EM-20) |
| "the guard is handed a transaction that holds the fence alone, so a revoked read still releases the answer" | PC-17 | `Answered` where `Denied(Read)` is due | no: the line is the landed settle's; the second leg of `model_authority_changes_during_call` holds it (EM-19) |
| "the terminal entry or the settle is put under the fence, so a call that lost its lease stores nothing" | PC-16 | no `output` where the entry is fenced; the hold of 356,000 stands where the settle is | no: the line is the landed settle's; `model_authority_changes_during_call`, with `one_call_stands`, holds it (EM-20) |

Two conditions bind U2's probe. First, the rows that tell the hold from the cost (PC-13, PC-16, PC-17, PC-19) need a limit above 32, so the provider cases fix the limit at 64: at limits of 8 to 32 the cost equals the quote. Second, `provider_call` reuses the landed settle whole, as "The forms taken" states, so six defects of the settled plan's list have no line in PR1's diff and are not on PR1's list: the settle by the hold, the `Server` charge, no guard, the guard ahead of the settle, the fence-only guard, and the fenced terminal entry or settle. The rows of PC-13 and PC-15 to PC-17 stay as the settled plan's scenarios, and the landed cases named in the table hold the lines. "An entry of the second task carries the first task's id" is the seventh that is not on the list: no line of the ticket exists where it can be planted.

**U3** (7; four on PR2's list).

| Defect | Record and row | What shows | On the ticket's list |
|---|---|---|---|
| "the relay calls `model_call` for a `ProviderCall`, so `calls()` is not empty" | RA-2; RA-13 (c) | `calls()` holds one entry and `forwards()` none | yes |
| "a provider call passes the wait budget by" | RA-7, the row at a budget of zero | the reply reads `Model`; `forwards()` holds one entry | yes |
| "a refused answer is handed over and the run goes on" | RA-3 (b) | the pass reads `Relayed` where `Ended(ModelRefused)` is due | no: the line is one both arms share; `model_refused_leg` holds it (ER-8) |
| "the class `Invalid` ends the run" | RA-5, the first task's rows | the pass reads `Ended(ModelStop)`; `reply(seq)` is `None` | yes |
| "the class `Unauthorized` is answered `Recover(Retry)`" | RA-6 | the pass reads `Relayed` and a reply stands | no: the line is one both arms share; `model_stop_leg` holds it (ER-7) |
| "both kinds are served in one run" | RA-9 (a) or (b) | the reply reads `Model`; a log holds an entry | yes |
| "the relay hands over an answer whose guard was refused" | RA-10, the first worker's rows | `reply(1)` reads `Model` | no: it is U2's defect "the answer is returned with no guard" at the same line of the landed settle; the `model_authority_*` cases hold it (ER-11) |

Three defects of U3 have no line in PR2's diff. "The relay hands over an answer whose guard was refused" is U2's "the answer is returned with no guard" at the same line of the settle, since the twin and the verb are one body; RA-10 reads it through the relay. "A refused answer is handed over and the run goes on" and "the class `Unauthorized` is answered `Recover(Retry)`" sit in lines that the two arms share, which `model_refused_leg` and `model_stop_leg` hold. The rows of RA-3, RA-6 and RA-10 stay as the settled plan's scenarios.

**U4** (9; all nine on PR3's list).

| Defect | Record and row | What shows | On the ticket's list |
|---|---|---|---|
| "the pause is read at the first read alone" | PS-6; PS-8 | the call returns `Ok` and a log holds one entry; `run_tool` returns an id | yes |
| "the pause is read behind the quote, so a hold stands" | PS-1, the quote count; the snapshot and the commit count | the quote count grows; behind the reservation the commit count grows too; "holds empty and `settled` 0" alone can stay green | yes |
| "the check expects a version where the row is absent" | PS-4 (a) | a call on a store never paused is refused; a landed case turns red first | yes |
| "the check joins the shared admission, so a chain of 56 is refused" | PS-11 | the landed case of the deepest chain turns red | yes |
| "a paused chain scope refuses" | PS-3 | each row reads `Paused` where served is due | yes |
| "`run_tool` reads the pause behind the provision" | PS-2 | `live()` holds one instance | yes |
| "`map` answers `Invalid`" | PS-10 | the reply reads `Refused(Invalid)` where `Refused(Denied)` is due | yes |
| "a failed read of the row serves the call" | PS-5 | the snapshot differs, or the call is served where the check is dropped too | yes |
| "a failed check of the row answers `Paused` where the row holds no time" | PS-7 | `Paused` where `Contended` is due | yes |

**Added by the specification** (10; seven on a ticket's list, five on PR1's and two on PR2's). Each turns red a row that is `(added)` or a fixed input of the conventions.

| Defect | Unit | Record and row | What shows | On the ticket's list |
|---|---|---|---|---|
| "a faulted forward leaves its id fresh" | U1 | FW-6; its added assertion left, so no row reads it | a second forward under the id answers where `Invalid` is due | no: its row left, and the rule stands in the section on rules that no case observes; `conformance::model_access::in_memory` holds the like rule for `call` (EP-7) |
| "the `request` entry is committed with no fence", planted as a commit through `write_entry_at`, with no fence and no admission guard | U2 | PC-8, the added row | `forwards()` holds one entry and the `request` entry stands | yes, PR1's |
| "a refused request commit leaves its hold" | U2 | PC-8, the added row | one hold of 356,000 where none is due | yes, PR1's |
| "the bound refuses an answer of exactly 1,048,577 bytes" | U2 | PC-12, the added row | `Faulted` where `Answered` is due | yes, PR1's |
| "the verb skips the read of the run's checkpoint" | U2 | PC-1, the added row | the call is answered where `WrongTask` is due | yes, PR1's |
| "the checkpoint is read with no check of its task" | U2 | PC-1, the added row | the same | no: the check stands in the landed `run_entry`; `model_call_is_charged_to_its_task` holds it (EM-17) |
| "the fault entry's payload is the detail" | U2 | PC-11, the one leg | the payload reads the detail's bytes where `throttled` is due | no: the line is the landed settle's; `provider_error_maps_to_one_recovery` and `canary_stands_in_no_stored_byte` hold it (EM-8, EM-25) |
| "the verb or the relay decodes the body as text" | U2, U3 | PC-9 (b); RA-2 | a call with a drawn body is refused where it is served | yes, PR1's, for the verb; RA-2 reads the relay's side in PR2 |
| "the twin reports no charge" | U3 | RA-7, the added row | the second call reads `Model`; `forwards()` holds two | yes, PR2's |
| "the model arm answers a stop class `Refused(Invalid)`" | U3 | RA-5, the added row, for `Invalid`; the landed `model_stop_leg`, for `Unauthorized` | `Refused(Invalid)` and `Relayed` where `Ended(ModelStop)` is due | yes, PR2's |

The added row of FW-5 answers to no defect of its own.

**The counts that bind.** PR1's list holds 19 defects: U1's five, nine of U2's sixteen and five added. PR2's list holds 6: four of U3's seven and two added. PR3's list holds 9: U4's nine. That is 34 in all. Thirteen rows of the tables above are on no ticket's list: seven of U2, three of U3 and three added. Those in landed lines come back with a provider verb or arm that stops sharing the settle or the arms' common function.

## The fault and state map

A check is vacuous where its fault or state is not reached. Each row names the records whose checks need the state and the case that reaches it.

| Fault or state | Records | Reached by |
|---|---|---|
| Two overlapping calls of one scope, the second made from inside the first's send | PC-4 (b) | PR1, the cap's case: cap 400,000 and two tasks |
| A kill ahead of each of the four commits and ahead of the guard | PC-19 | PR1, the kill sweep: `kill_after` at n = 1 to 5 |
| Each of the seven fault classes, each with a detail that differs from its name | RA-4, RA-5, RA-6; PC-11 and FW-6 for one class each | PR2, the table of the arm's outcomes. PR1 scripts one class at the verb, `Throttled` (PC-11), and one at the port, `Overloaded` (FW-6) |
| An answer at the bound (1,048,577 bytes) and one byte over | PC-12 | PR1, at the verb alone: the case of an answer over the bound; the row at the bound is `(added)`. RA-4 and RA-14 rest on that case, and no case of PR2 reaches the state through the relay |
| Two bodies that share leading parts | PC-5, PC-6 | PR1, the parts' case: 20,000 bytes and a second body with the same first 16,384 |
| A second worker's claim inside a call, with the clock moved past the lease's term | PC-16, RA-10 | PR1, the guard's first row; PR2, the case of two workers |
| A second worker's claim between the hold and the request commit | PC-8 | PR1, the `(added)` row |
| A read revoked inside a call | PC-17 | PR1, the guard's second row |
| A spent id under each method in both orders | FW-3, FW-4, FW-5 | PR1, the case of the spent ids; suite rules 3 to 5 |
| A run id of another task | PC-1 | PR1, the `(added)` row |
| A wait open with a wait budget of zero and with one of 400,000 | RA-7 | PR2, the wait budget's case; the row of two calls at 400,000 is `(added)` |
| A clock past the lease's term with no second claim | PC-18, RA-11 | PR2, the case of one worker and a long call |
| An answer whose stop reason is `Refused`; an answer served by another model | RA-3; PC-10 | PR2, the table's second run; PR1, the first case's shape |
| A pause ahead of the first read | PS-1, PS-2, PS-10 | PR3, the first-read case, the tool case and the relay's assertion |
| A pause planted between the first read and the commit, on a store never paused and on one paused and resumed | PS-6, PS-8 | PR3, the case of the check in the commit (both ways); the tool case's second row, on a store never paused |
| A pause and a resume both planted | PS-7 | PR3, the case of the check in the commit |
| A pause behind the checked commit | PS-9 | PR3, the case of a call sent before the pause: from the port's hook, and behind `run_tool`'s commit |
| A pause on the task's own scope | PS-3 | PR3, rows of the first-read case and of the tool case |
| A store row out of its shape | PS-5 | PR3, rows of the first-read case and of the tool case |
| A row of the store standing with no time, behind a resume | PS-4 (b) | PR3, the rows "after `resume` each is served" |
| A body at the frame's bound and one byte over | RA-13 | PR2, the wired case and the two frame legs |
| A forward at a limit below 32 | FW-2 | PR1, the row at limit 8 and the suite's case, whose first body runs at limit 8 |
| An id submitted ahead of its forward | FW-5 | PR1, the `(added)` row of the spent ids; suite rule 5 |
| A `ModelCall` under a model policy whose call faults `Invalid` | RA-5 | PR2, the `(added)` row |
| A task that holds no live instance | PS-2 | PR3, the tool case's first row |
| A run answered once, and a second run of the same task | PC-2 | PR1, inside two neighbours: the second body of the parts' case is a second call of one run, and the kill sweep's successor is a second run of the same task |
| A second task; a second claimable task behind a run that goes on | RA-2, RA-5 | PR2, the malformed body in one task. Two tasks of one scope called side by side for PC-14 are reached by no case (the section on rules that no case observes) |
| The other kind's request under each policy | RA-9 (a), (b) | PR2, one kind a run |
| A limit one below the quote, and one equal to it | PC-3 | PR1, the first case's `OverLimit` leg |

## Rules stated that no case of the increment observes

Each rule below is stated by the specification and read by no row of the three tickets. The table names what holds it today and what brings a case back.

| Rule | Stated in | Held today by | A case comes back with |
|---|---|---|---|
| The port's second sentence: an adapter sends the body as received and refuses unsent, as `Invalid`, a body that names another model, whose output limit stands above `max_output` or is absent, or that asks for a stream | D4, sentence 2; R4, T10 | nothing in this increment: no real adapter implements `forward`, the stand-in checks no form, and a pass of `conformance_forward` shows the quote and the ids alone | the next increment's real adapter, as cases of its own crate under the port's conformance prefix |
| A call that crosses the run's deadline is not cut: the run ends at the first pass at or past it. No rule bounds one call's length or the bytes an adapter holds of an answer. A provider call past the turn cap ends the run `TurnCap` | R7, D9 (RA-12) | the worker's checks ahead of the poll and of the relay, which read no request's kind: `deadline_ends_a_run_by_the_stores_clock`, `turn_cap_ends_a_looping_run`, `turn_cap_ends_a_loop_on_tool_calls`; a reviewer's read that PR2 adds no line between the poll and the relay | a named limit, until the next increment's adapter bounds one call; a path that relays a `ProviderCall` ahead of those checks |
| `run_tool` with a pause and a resume both planted: the commit is planned again at the row's new version and the call is served | D7 (PS-7) | the verb's landed loop, which plans again on every conflict; the mutation stage reads the pause's lines of `run_tool` | a surviving mutant of those lines |
| A commit planned again keeps the check: a pause planted with a moved task row reads `Paused` | D7 (PS-6) | `a_renewal_inside_a_turn_is_planned_again` for the planning again; the mutation stage for the check's lines | a surviving mutant |
| The orders: `LeaseLost` ahead of `Paused`; `Denied(Read)`, `TooLarge` and the admission's `Contended` ahead of `Paused`; `Paused` ahead of the checkpoint's `NotFound` and `WrongTask`; `Paused` ahead of `OverLimit` and `Denied(Budget)`, with no alert note; the other kind's request ahead of any read; the check behind the admission's guards | D5, D7 (PS-1, PS-6, RA-9) | the step order of D3 and the record store's rule that a commit answers its first failed guard in guard order; the mutation stage | a surviving mutant |
| The part edges: bodies of 0, 8,192 and 8,193 bytes, and a second shared body of another length | D6 (PC-5, PC-6) | the rebuild's equality on 100 and 20,000 bytes; `a_request_of_no_parts_records_and_rebuilds_empty` for a manifest of no part | a defect at a part edge |
| Rule 1 of `conformance_forward` has no flawed adapter of its own; a spent `forward` takes no armed fault and runs no hook; a shape waits behind a fault; the hook runs on a faulted forward; an overlapping `forward` from the hook sends once | D4 (FW-3, FW-6, FW-7; EP-4, EP-13, EP-14) | rule 1 passes over the stand-in; the landed flawed adapters and unit cases hold each for `call` (`Flaw::QuoteGrows`, `a_hook_finds_its_call_spent_and_arms_the_next_call`, `a_shape_changes_the_next_answer_and_waits_behind_a_fault`) | a real adapter's suite run |
| The guard's `TaskCancelled` and `OutcomeUnknown` through the new verb, and with them T11's "its task's version": a task row that moved inside the call and cannot be admitted again | D8; D3, step 10; T11 | the shared guard: `model_authority_placement_moved_during_call_withholds_the_answer` and `model_authority_second_release_conflict_is_an_unknown_outcome` hold `OutcomeUnknown` through the model arm. No landed case cancels a task behind the send, so `TaskCancelled` at the guard is a reviewer's read of the fence check | a provider verb that stops sharing the guard |
| No stored record pairs a hold with its call: the correlation id stands in the hold alone, and `settled` can stand above the sum of the entries' costs. A task's metered sum is a lower bound where a `request` entry has no terminal entry, and the call's quote bounds what is missing: the rows that read PC-14's rule (PC-7, PC-10) read a complete call alone | R3, D11, as a named limit | the reading rule for one call from the trace; a dead hold stays on the safe side of the cap (PC-19) | the next increment's rule that clears a dead run's hold |
| A budget edit inside a call still releases the answer; a lost reply of the settle reports the hold as the charge; a terminal write refused behind the send settles by the outcome; a position holds one terminal entry | D3, D8 (PC-4, PC-13, PC-17) | landed cases through the shared guard, settle, entry writer and reservation: `model_authority_budget_edit_preserves_reply_grant`, the lost-reply leg of `model_call_survives_a_kill_at_each_commit`, `a_turn_writes_one_terminal_entry_at_most`, `a_position_holds_an_output_or_a_fault`, `over_cap_model_call_sends_nothing` | a provider verb that stops sharing that code |
| The refusals of steps 1 to 3 other than the checkpoint's `WrongTask` and `LeaseLost`, the walk's own `WrongTask` among them; a cancel, a revoked read or a moved scope row between the hold and the request commit | D3 (PC-1, PC-7, PC-8); EM-7, EM-17 | the shared admission (the first block of `model_call_is_charged_to_its_task`); `Turn::admit`, through which the verb commits its `request` entry; the mutation stage for the position walk, which is new code | a surviving mutant of the walk; a `request` entry committed outside `Turn::admit` |
| One settle on every return behind the hold: a failed put of a part or of the manifest on a live store settles the hold at nothing | D3; EM-6 (PC-8) | a reviewer's read of each return behind the hold in the new module; no landed case runs them | a blob port that refuses a part's put behind the hold: no hold stands and `settled` is unchanged |
| A blob store that stores other bytes for a part is refused ahead of the request commit | D3, T10 (PC-9) | `request_blob`, which reads each part back and checks it against its hash (EM-14) | the fast follow that stores the manifest with no read-back |
| A count of blob calls: 2n + 2 for n parts, so 4, 76 and 260 | D6 | no row | the base reading of that fast follow |
| `Denied(Budget)`, `Unavailable` and `Contended` through the provider arm | D9 (RA-8) | the landed refusal map with no wildcard arm; `revoked_read_leg` | a changed arm of the map beyond `Paused` |
| A policy replaced between two passes of a run; a failed `get` of the store's row; `provider_call` at the deepest chain with PR3's check; the count "one more get" | D5, D7 (RA-9, PS-5, PS-11) | `a_run_keeps_the_policy_and_budget_of_its_wake` for a model policy; the row "a failed get of the store's scope" of `paused_row`, through `load_store_scope`; the count of four entries in a room of six; PR3's description | a surviving mutant, or a measure that reads worse |
| No ledger operation is dispatched twice: the stale run asks no effect, so RA-10's ledger row shows the second run's one dispatch alone | D8, R24 (RA-10) | the rows of RA-10 on each call apart; for the fenced commit, PC-16 (the old lease's `renew` and its next `provider_call` read `LeaseLost` with the snapshot equal) and `stale_session_changes_nothing_after_a_takeover` | a deployment with two workers on one store; a case whose stale run asks its effect behind the takeover |
| A fault's detail and a secret reach no record of the new path, on a canary leg under a provider policy | D3 (PC-11) | the scripted detail of PC-11's one leg, at no added line; `canary_stands_in_no_stored_byte` for `model_call` | a new blob call of the verb that returns an adapter's detail |
| `forward` has no default body | D4 (FW-8) | the build, and a reviewer's read of the trait | none planned |
| A faulted provider call's charge joins the run's one sum under an open wait | R7, D9 (RA-7; ER-5) | nothing: the landed legs `faulted` and `errored` of `wait_budget_reads_and_plans_only` ask `ModelCall` | a row with a fault that charges its hold (`Server`) under an open wait and a wait budget above zero |
| A charge behind a refused guard still joins the wait rule's sum | R7 (EM-10) | leg `errored` of `wait_budget_reads_and_plans_only`, for `model_call`; a twin of the provider verb that sets the charge behind the guard is unseen | a provider call under an open wait whose guard is refused |
| Under an open wait a `Paused` starts the wait rule's read-and-plan state | D7 (PS-10; ER-5) | `Rule::call`, which starts the state for every error of a charged call; leg `denied` of `wait_budget_reads_and_plans_only` holds it for `Denied(Budget)` | a wait rule that excepts `Paused` |
| A `model_call` whose request commit applied before the pause committed runs on | R9, D7 (PS-9) | PS-9 (a), which reads `provider_call`, since both model verbs release through one guard | a model verb that stops sharing that guard |
| A pause time of zero is a pause | D7 (the preamble of PS) | a reviewer's read that the verbs judge the presence of a time and no value; the mutation stage reads the pause's lines | a surviving mutant |
| A position with a `request` entry and no terminal entry is passed over and never filled | D3 (PC-2) | a reviewer's read of the verb's walk of positions; every successor of PC-19 and RA-10 takes a new run id | a case whose run asks again behind a call that a kill left with no terminal entry |
| Another hash for the manifest than the kernel's own ends the call as `Contended` ahead of the request commit, with the hold settled at nothing | D3 (PC-5, PC-7) | a reviewer's read; the landed send of `model_call` compares the two hashes | a blob store that answers another hash for a put |
| A store row that cannot be read at the second read answers `Unavailable` | D7 (PS-7) | `load_store_scope`, which every reader shares; a reviewer's read of the second read | a surviving mutant in the pause's lines |
| A `model_call` on a run that holds a provider `request` answers `Contended` | D5 (RA-9; EM-18) | the landed walk of `model_call`, which refuses a `request` with no `input`; the relay keeps a run of one kind | a host caller of the two verbs beside the relay |
| `ask_person` reads no pause before and after the increment | D7 (ES-6) | nothing: no case asks a person under a pause | a pause read that lands in the function that `run_tool` and `ask_person` share |
| The adapter's duty on a zero-charge class, for `forward`: a failed request that may have been billed is classed `Server` or `Unknown` | D4, sentence 1 (EP-17) | nothing in this increment: the stand-in models no bill and returns the scripted class as given | the next increment's real adapter |
| A faulted `forward` spends its id: a second `forward` under the id of a faulted `forward` answers `Invalid` | D4, sentence 3 (FW-6; EP-7) | the stand-in's landed order for `call`, where the id is spent ahead of the take of the scripted fault (`conformance::model_access::in_memory`); a reviewer's read that `forward` takes the controls in that order. The kernel mints a fresh id for each call, and the port's suite can script no fault | a real adapter whose suite run can make a fault, or a kernel path that sends again under one correlation id |
| A `ProviderCall` under a worker with no policy reads `Refused(Invalid)` with no verb called | D5 (RA-9; ER-6) | the arm both kinds share, which `stale_session_changes_nothing_after_a_takeover` holds for `ModelCall`; the verb takes its policy as an argument, so a worker with none cannot call it | a service wiring that can start a worker with no policy and relay a request, or a reply for that state that leaves the arm both kinds share |
| A third call under the wait budget: a second served call's charge joins the sum (three calls under a wait budget of 800,000 read `Model`, `Model`, `Refused(Quiet)`) | R7, D9 (RA-7; ER-5) | RA-7's row of two calls under 400,000, which turns red on a twin that reports no charge and on an arm that calls its verb outside `Rule::call`; legs `budgeted` and `summed` of `wait_budget_reads_and_plans_only`, for `ModelCall` | a defect of the twin's charge or of the rule's sum that two calls do not turn red |
| The six classes at the verb beside the one leg: the `fault` entry's payload and the charge of `Overloaded`, `TooLong`, `Server`, `Unknown`, `Invalid` and `Unauthorized` | D3, step 8; R5 (PC-11; EM-8, EM-9) | the landed settle, which the verb reuses whole: `provider_error_maps_to_one_recovery`. PC-12 runs one charged fault through the verb, and RA-4 to RA-6 run all seven classes through the relay | a verb that stops sharing the settle |
| Two tasks as a case of their own: two tasks of one scope whose entries sum to 228,000 and 328,000 beside a `settled` of 556,000 | R3 (PC-14; EM-26) | PC-7 and PC-10, which read the call's task, run and scope on the `request` and the `output` entry; `model_call_is_charged_to_its_task` for the sums of `model_call` | a metering function or an index of entries by task in production code, or a turn that takes its task from anything but the lease's row of the call |
| The positions as a case of their own: one run answered twice beside a fresh run of the same task | D3, step 3; T6 (PC-2) | the second body of the parts' case (PC-6) and the kill sweep's successor (PC-19) | a defect of the walk that the two legs do not show |
| The planted defects in landed lines: six of the settle, the fault entry's payload, the checkpoint's check of its task, two of the lines both arms share and the refused guard read through the relay | D3, D9 (PC-1, PC-11, PC-13, PC-15 to PC-17, RA-3, RA-6, RA-10) | the landed cases that the section on the planted defects names for each | a provider verb or arm that stops sharing the settle or the arms' common function |

## What the specification states beyond the settled plan

The settled plan fixes every form of the increment. This section lists what the specification states beyond it: statements the plan left open, wording made exact, rows added to planned cases and planned groups that fold. None changes a settled form.

**What the settled plan left open and the specification now states.** Each follows the code as #84 lands it, or a rule the plan already holds.

| What the specification states | Why |
|---|---|
| An answered provider call makes four commits that put and one check-only commit, the release guard. A faulted call, the answer over the bound among them, makes four commits and takes no guard. The store counts the guard as an applied commit | D3 has the verb reuse the settle of `model_call`, where the guard is called for an answer alone; a fault holds no byte of an answer, so T11 holds either way |
| PR2 names two landed unit assertions of the run's values as changed: the count of request variants becomes 11, and the new variant is pinned as number 10 and last | They pin ten request variants and "RowKeys stands last among the requests", so they turn red by design |
| The seven classes are the port's fault classes (`ModelFault`); `OverLimit` is an outcome of the verb and no error; `KernelError::Paused` is added by #215 | The names as the code holds them |
| The reply table holds the rows that the landed refusal map gives, unchanged: `Unavailable` reads `Refused(OutcomeUnknown)`, `Contended` reads `Refused(Busy)`, and so on. PR3 sets the arm of `Paused` alone. For an unreadable pause row the tag `OutcomeUnknown` overstates: nothing was sent or reserved | PR3 changes no other arm (R25) |
| Beside the admission's guards the request commit of `provider_call` has room for six entries and adds four: its one put, the absence checks of the position's `output` and `fault` ids and, from PR3 on, the check of the store's row. So the deepest chain that takes a provider call is 56 scopes, as for a model turn | The landed admission refuses a chain that leaves no room of six; #80's figure keeps |
| This catalog lists each published sentence that turns inexact and the ticket whose decision file ends it. PR3 changes no line of the run's values: the tag `Denied` keeps its sentence "The gate or the cap denied the call", and PR3's decision file says that the store's pause is read through the gate's loader and is covered by it | A changed sentence of a tag would put a core file into PR3 and would touch the stop condition on the refusal type; the gate module's loader reads the pause |
| The increment's cases run on #72's seed set (0 to 63, 4294967296 and 18446744073709551615) and keep #72's rules for seeded cases, where the settled plan names seeds 0 to 63 | They stand in package 5's family, which #72's rules bind |
| The simulation gate runs at a head that holds the seed list and the binary. `provider_call` writes its entries through the functions `model_call` uses and fills the causal fields they fill | The seed list and the binary stand in an open pull request; the open tickets on the causal path leave the entries of `model_call` as they were |
| The specification names a decision by its ticket and subject; the second file lists the decision files cited by file name | A decision's number is its ticket's, and one ticket has several files |
| "The compute port's provision" stands in place of "the sandbox's provision". The relay calls the twin for every provider call | `run_tool` provisions through the compute port; the public verb returns no class |
| No rebuild ahead of the send. Each part's reference is the kernel's own hash of the handed bytes of that part, the manifest's hash is the kernel's hash of the whole handed body, and the verb sends the handed bytes. The case's rebuild and two planted defects hold it | D3's sentence that the verb sends the bytes the run handed over; D6's count of blob calls leaves no room for a rebuild |
| The kernel's two verbs do not check a run's kind: the relay is the rule's one enforcer (PR2). A `model_call` on a run that holds a lone `request` entry answers `Contended` by the landed walk | D5 places the rule at the worker |
| A worker with no policy answers a `ProviderCall` `Refused(Invalid)` with no verb called, as the landed leg holds for `ModelCall`. The worker holds one policy of two kinds, so the later of the two setters replaces the earlier | The landed rule for a worker with no policy; one field of two kinds |
| `run_tool`, whose commit plans again on every conflict, reads the store's row again behind a failed check: `Paused` where it holds a pause time; otherwise the commit is planned again at the row's new version and the call is served | The verb's landed loop. The settled plan states `Contended` for the two model verbs alone. The loop is landed; the outcome under a pause and a resume is new, and no case observes it |
| Orders. The lease read stands ahead of the pause read, so a run that lost its lease reads `LeaseLost` under a pause too. The pause read stands behind the admission snapshot and ahead of the quote, so a paused call reads `Paused` ahead of `OverLimit` and `Denied(Budget)` and writes no budget alert note. The other kind's request is refused ahead of any read. In the commit the check stands behind the admission's guards, and a commit planned again keeps it | Guard order is the record store's rule; each follows the settled plan's step order |
| The body's bound is the frame's: the verb sets none. The figures of 129 parts and 260 blob calls hold for a body that crossed a frame. R8 states that the verb sets no bound on a body and names the evidence that brings one back: a second runner adapter, or a host caller of the verb beside the relay | The one production runner frames every request; a bound in the verb is new behavior |
| The tag `Refused(Invalid)` tells a run that the call was not served and nothing of the cause. The landed refusal map stands for a store failure. A host-caused `Invalid` (a spent id, a policy the provider no longer serves) takes the same road, and PR2's decision file says so with the reading that tells the two apart | No tag, variant or arm changes; the settled rule on `Invalid` stands |
| The secrets clause of R26: the host writes no secret of its own on this path, and a body's and an answer's bytes are data, stored in the task's compartment and read under its grant | The brief's kept rule on secrets, in the form that holds for bytes the host never reads |
| The entry's payload is the kernel's own hash of the manifest's bytes, with `Contended` ahead of the request commit where the blob store answers another hash. Ahead of the quote the verb reads the position's `output` and `fault` ids and answers `Contended` where one stands | Both follow the landed forms of `model_call` |
| D7 states the second read's `Unavailable`, the read-and-plan state behind a `Paused` under an open wait, and one place of the check for the three calls of the model path, since the provider verb commits its request through the model path's one request commit | The gate's loader answers `Unavailable` for a row it cannot read; the wait rule starts that state for every error of a charged call; the model verbs commit their request through one function |
| PR2's decision files stand under the areas "Ports" and "Worker loop", where the settled plan names "Kernel verbs" | They follow where #84 files the like decisions |
| The port's third sentence keeps the words of `call`, "overlapping the first or after it" | The landed sentence of `call` holds them |
| Where #84 or #184 lands in another form than the one read, the ticket's description says so in one line and follows the landed form, where the settled plan asks for a row of the specification | A published issue is not edited |

The four forms that the specification fixes (D3, D9) stand under "The forms taken".

**Wording made exact.** No behavior changes.

| What the specification states |
|---|
| R9 and D7 split the pause's two refusals. At the first read: nothing sent, reserved, provisioned or stored. At the commit: nothing sent or submitted, no `request` entry and no wait, the hold settled at nothing; the body's parts and manifest, an `input` entry of `model_call` and a provisioned instance with its input's blob may stand. The boundary is the checked commit, where the settled plan says that a request sent or a job submitted before the pause committed runs on |
| A reading rule for one call from the trace, five rows, stands in this catalog, and R3 says that a task's metered cost is a lower bound where a `request` entry has no terminal entry. T10 reads "the bytes the port was handed, and an adapter sends those bytes or none". No stored record pairs a hold with its call: named as a limit |
| D8 states what `OutcomeUnknown` tells a run, and that no ledger operation is dispatched twice while the provider request is sent twice and paid twice. D3 states that every return behind commit 1 makes one settle, at nothing ahead of the send and by the outcome's charge behind it |
| D11: a kill, or a store failure at the hold's commit or at a settle, leaves a hold. Standing holds count against the cap for good; at a full cap the scope's calls read `Denied(Budget)`. R21's successor is answered where the cap holds the dead hold and the new quote. D6: the bound of stored bytes is one run's, the cap bounds no stored byte, and no rule removes a blob |
| R7 and D9: the deadline ends a run at the first pass at or past it; a call in flight is not cut. No rule bounds one call's length or the bytes an adapter holds of an answer: both are the next increment's adapter's |
| The outcome reads "every provider call a run sends"; mediation is a rule of host code held by review. T1 gains "where an answer costs at most its quote, which is the port's first sentence". A fault's detail reaches no record, payload, reply or log on the new path. The exception for `Invalid` is by name, under the lint that forbids a wildcard arm. The limit on the port's second sentence is stated among the increment's limits, and PR1's decision file on `forward` carries the three bindings on a real adapter |
| The answer over the bound differs from the model arm in the verb and not in the arm. "The worker steps other tasks" is observed as: the run is not ended, and another task's call is answered. The verb's bound is the frame's bound less 4, by a named constant of the model path |
| The provider cases fix the policy's limit at 64 and the bodies' lengths, and draw the bodies' bytes from the case's stream, so a body is no text. Each scripted fault carries a detail that differs from its class's name |

**Rows added to planned cases.** Five rows and one precision, about 78 test lines: about 50 in PR1 and about 28 in PR2. Each observes a rule that no landed case observes.

| Ticket | Row | Rule | Lines, about | New planted defect |
|---|---|---|---|---|
| PR1 | A second worker's claim planted between the hold and the request commit: `LeaseLost`, nothing sent, no `request` entry, the hold settled at nothing (PC-8) | D3, step 6; T11 | 30 | "the `request` entry is committed with no fence"; "a refused request commit leaves its hold" |
| PR1 | An answer of exactly 1,048,577 bytes is answered and stored (PC-12) | R3 | 8 | "the bound refuses an answer of exactly 1,048,577 bytes" |
| PR1 | A call under a run id whose checkpoint names another task: `WrongTask`, the store equal across it (PC-1) | R3, T8 | 8 | "the verb skips the read of the run's checkpoint" |
| PR2 | A wait open and a wait budget of 400,000: two calls of 100 bytes read `Model` and `Refused(Quiet)`, one was forwarded, and an effect asked behind them reads `Refused(Quiet)` (RA-7) | R7 | 20 | "the twin reports no charge" |
| PR2 | A `ModelCall` under a model policy whose call faults `Invalid` ends the run `ModelStop` with no reply (RA-5) | R7, the one exception | 8 | "the model arm answers a stop class `Refused(Invalid)`" |

The one precision stands inside a planned row of PR1, about 4 lines: rule 5 of the suite holds in both orders, so a `forward` under an id that `submit` took is served (FW-5).

Single assertions were also added to planned rows, each marked `(added)` in its record: the hook ran once (PC-4, PC-7); the returned length at the bound (PC-12); the quote asked once (RA-7); two forwards and a settled spend of 456,000 behind the second worker's call (RA-10); the clock past the lease's first expiry (RA-11); the quote and draw counts (PS-1); the rows read back (PS-3, PS-4); the conflict of the commit attempt (PS-8); the pause time at the return and the hook's run (PS-9). Their lines stand in no figure of this catalog.

Seven added planted defects bind on a ticket's list, and the table "Added by the specification" holds them: five on PR1's list (two of PC-8, PC-12 at the bound, "the verb skips the read of the run's checkpoint" and "the verb or the relay decodes the body as text") and two on PR2's ("the twin reports no charge" and "the model arm answers a stop class `Refused(Invalid)`"). Three more were added and are on no ticket's list: "a faulted forward leaves its id fresh", whose row left, and "the checkpoint is read with no check of its task" and "the fault entry's payload is the detail", which have no line in a ticket's diff. The rule of the list is this specification's: a defect with no line in the ticket's diff is not on the ticket's list, and the section on the planted defects names the landed case that holds it.

**Planned groups that fold.** Three planned groups of PR1 fold into their neighbours, about 99 test lines less. They follow from the settle reused whole: the verb's own lines are few, so each group's rule is read on a neighbouring row or held by a landed case. Each comes back as a case of its own with the evidence its row names.

| Group | Planned lines | Lines now, about | Where the rule is read | Back with |
|---|---|---|---|---|
| Each fault class (PC-11) | 55 | 10: one leg, `Throttled` | the one leg; PC-12 for a charged fault; RA-4 to RA-6 for the seven classes through the relay; `provider_error_maps_to_one_recovery` for the settle's lines | a verb that stops sharing the settle |
| Two tasks (PC-14) | 43 | 4: one assertion on the `output` entry | PC-7 and PC-10; `model_call_is_charged_to_its_task` for the sums of `model_call` | a metering function or an index of entries by task in production code, or a turn that takes its task from anything but the lease's row of the call |
| The positions (PC-2) | 30 | 15: rows inside the parts' case and the kill sweep | the second body of the parts' case (PC-6); the kill sweep's successor (PC-19) | a defect of the walk that the two legs do not show |

## Where the settled plan reads its sources otherwise

The rows keep the settled plan's numbers, 1 to 6, 11 to 17, 19 and 21 to 27; the gaps name rows of the child path, which stand outside this specification. Each row is a place where the plan departs from a sentence of the increment's brief, of the project's plan or of an earlier text, and says what it does. None was chosen silently.

| # | What the source, the brief or a ruling says | What the code or another document shows | What the plan does |
|---|---|---|---|
| 1 | The increment names a baseline commit | That commit holds no crate; the source describes code of the default branch | The code was read at the default branch (`3aa8400`) and at the branches of #84 (`1a2a3eb`) and #184 (`44a1b27`), each named with its commit |
| 2 | The brief's first ruling: how a wrapped agent's model calls reach the model access port is a fact of the deployment | The port takes one host-built prompt (`ModelAccess::call`); a program's own call holds a credential and leaves no reservation | The path is built (this increment) |
| 3 | An early addition: the first run is the host's own peer with a fixed course | A later ruling held the first runner as a wrapped agent | Nothing of the fixed-course peer is built |
| 4 | The brief's size: five to eight tickets, the first from a bundle to a verdict and a report | Written for the whole package; no ticket of this increment reaches a verdict | Three tickets; the next increment lists its own |
| 5 | An addition names a listener with a caller check | A listener of the host needs a minted secret, against the rule that the host's code mints none, or a peer-credential check that races a reused process id | The host opens no listener: a provider call is a run's request on the run's own pipe (D2) |
| 6 | The same addition places the pause read inside the model path's turn | The last store transaction ahead of the send is the request commit | The place is named by what it is: the request commit (D7) |
| 11 | The project's plan: "A model request is recorded as a list of event references and cache breakpoints, never as a copy of the prompt" | A wrapped program hands the host one whole body a call; the kernel reads no byte of it | A body is stored as parts of 8,192 bytes through the manifest: a shared leading part once, no reference to an event. The decision file states the departure and the measurement that decides the rest (D6, OQ7) |
| 12 | The brief: "The spend cap bounds a run" | One spend row a scope; a hold names no task | The cap bounds a scope's life; a task's cost is a sum over its trace entries (D6) |
| 13 | The request enum was read as holding nine variants | #84's branch holds a tenth, `RowKeys`, as variant 9 | The new variant stands last, as variant 10 (D2) |
| 14 | A ruling asked how a call in flight keeps the lease | The form that keeps it gives the lease's expiry a third writer and leaves a task unclaimable for up to the call's term, fifteen minutes at the request's working figure, behind a host killed inside a call | No line keeps the lease. One worker a store is the stated condition, and the limit with two workers stands in a decision file with a case (D8) |
| 15 | The ruling on the class `Invalid` assumed that no tag, variant or sentence is added | `ModelOutcome::Faulted` holds no class, so the relay cannot tell `Invalid` from `Unauthorized` | A crate-private twin of the verb returns the class; no published type changes (D9) |
| 16 | The pause read was estimated at about 15 production lines; a ruling names "the store's scope row" | Three verbs read it, `run_tool` at two places; the dispatch mark also counts a pause on a scope of the chain | About 45 lines; the store's pause alone, as `claim` does in #215 (D7, OQ10) |
| 17 | The brief's criterion on acceptance names cases under `acceptance::p7::` | The grader accepts a package where its family ran at least one case and none failed | No case of this increment stands under that prefix; its kernel cases stand in package 5's family (D19) |
| 19 | An addition put the child path of a wrapped program into this increment | No criterion of the brief reads the child path, and the one agent program that fits the path takes no whole answer | Three tickets; the child path is the next increment's |
| 21 | #72's open question 5: clearing a dead run's hold, latest at the first real provider | This increment runs a scripted provider | The next increment's ticket, ahead of its deployment ticket (D11) |
| 22 | The source lists five open pull requests | Four have landed since, #84 among them; #184 stays open; two further pull requests, on the causal path of a trace entry, opened since and were not read | `provider_call` writes its entries through the functions `model_call` uses and fills what they fill |
| 23 | The brief: no new test "sleeps to pass" | The runner's landed wired cases pace a poll of a port that does not block, under a hang guard that no case asserts | PR2's wired case waits the same way; R22 words the rule as it is held |
| 24 | A review of the plan asked for a function that stores a manifest with no read-back of its parts | `Kernel::request_blob` already stores a manifest of blob parts and checks each of the parts against its hash | The verb stores the manifest through that function as it stands; the function with no read-back is a fast follow (D6) |
| 25 | The source and the brief: the tickets are published and placed behind the first milestone's gate | An earlier round planned for two bases | One base: a default branch that holds #84 and #184. PR1 calls #84's release guard and builds none |
| 26 | Test lines were first given from estimates, 2.8 to one | Six landed tickets of this family cost 2.8 to 10.1 test lines a production line | Each unit's test lines are counted against its nearest landed cases |
| 27 | The three kernel test files were first planned as new files | No shared module holds the world a case needs; the three worlds stand inside three landed test files | No new kernel test file; the cases stand in the landed files, inside `acceptance::p5`, except the verb's rows of package 6's table, which stand under `acceptance::p6` (D19). The three files come back at 613 moved lines where a later decision orders them |

## Decision files each ticket owes

A decision file is `docs/decisions/<ticket>-<slug>.md`, with the title on its first line, `Area: <area>` on its second and an empty third line, and the ticket is the issue number of the ticket that makes the decision. A later change to a recorded decision adds a new file that names the file it replaces and says why. The areas used here stand in the directory's list: "Ports", "Kernel verbs" and "Worker loop".

| Ticket | Decision | Area | It names or replaces |
|---|---|---|---|
| PR1 | The method `forward` with its four sentences; why it has no default body; the three bindings on a real adapter (a body out of its form, a member the check reads standing twice, other priced members), which each real adapter's own cases hold and the port's suite does not; that no real adapter is wired under a provider policy before those cases hold | Ports | adds to the decisions of #78 and #80 on the port |
| PR1 | The second method in the third sentence of `call`: one set of spent ids for `call` and `forward` | Ports | replaces the sentence "`call` alone" of #80's decision on the port after its first caller |
| PR1 | The verb `provider_call` as the second caller of the port's `quote` and of a sending method; its four commits; the release guard for an answer alone; one settle on every return behind the hold; the position as the call's identity; an authority table for one call (the model and limit: the policy; the body's bytes: the run; the body's form: each real adapter; the cost: the adapter's answer as reported; the hold, the settle, the entries and the release: the kernel) | Kernel verbs | replaces the title and the sentences that name `model_call` as the port's one caller: #80's decision "model call is the one path to a model", the module text of the port and of the model path, and the port's line in the wiring |
| PR1 | The policy type `ProviderPolicy`: `max_output` is in the adapter's unit, and `instructions` names the policy whole and no text inside a body | Kernel verbs | adds to #80's decision on the model policy |
| PR1 | The body's parts: what the form holds of the project's plan (a shared leading part once) and what it does not (references to events); that the manifest goes through `request_blob` with each part checked; the arithmetic for 8,192 bytes; the measurement that decides the rest; that the bound of stored bytes is one run's, the cap bounds no stored byte and no rule removes a blob | Kernel verbs | adds to #39's decision on a request's manifest |
| PR1 | The answer's bound of 1,048,577 bytes, in the verb and in no sentence of the port, by a named constant of the model path (PR1), which PR2 has the relay's model arm use; that such a fault reads the same as a lost reply | Kernel verbs | new |
| PR1 | The limit with two workers on one store: the provider request is sent and paid twice, and no ledger operation is dispatched twice; the form that keeps the lease as the way back | Kernel verbs | quotes #72's line on a takeover |
| PR1 | A dead run's hold: a kill, or a store failure at the hold's commit or at a settle, leaves it; no stored record pairs a hold with its call, which the next increment's clearing rule must weigh | Kernel verbs | adds to #79's decisions on the reservation |
| PR2 | The variant `ProviderCall`, number 10 and last, and its sentence | Ports | adds to #84's decision on the run's values |
| PR2 | A run is of one kind; the worker holds one policy of two kinds; a worker with no policy refuses both kinds; the relay is the rule's one enforcer | Worker loop | new |
| PR2 | The answer to the class `Invalid` as the one exception to the rule that a stop class ends a run, by name; that the tag `Refused(Invalid)` tells no cause; that an `Invalid` the host caused takes the same road, with the reading that shows it | Worker loop | adds to #84's decisions on the relay's model arm |
| PR3 | The three verbs read the store's pause: the place of each read and of each check; that the check joins the request commit alone; what each refusal leaves; that the boundary is the checked commit; `run_tool` plans its commit again; the store's pause alone; that the tag `Denied` covers the pause, which the gate's loader reads | Kernel verbs | replaces "No other verb reads a pause" of #70's decision on `bind` and the dispatch mark, and #82's two decisions by which a pause stops no worker and either worker entry point requires pause enforcement; quotes the sentences of #215 on `claim`; states #72's blocking condition on a pause as met for the store's pause |

## Weighed and not built

| Form | Why not |
|---|---|
| `ModelCall` under a policy mode, in place of a new variant | It changes that variant's published sentence, and a peer cannot see the mode |
| A listener of the service with a caller check | 250 to 400 lines, a minted secret or a racing process-id check, a second holder of the lease's rules and a second link out |
| `model_call` with a second entry | A changed published signature and every call site, for two bodies that share three steps |
| A marker on the model request; a new port; a default body for `forward` | The first changes a sentence of `call`; the second changes the frozen port list; the third lets an adapter that forgot the method pass the build |
| An adapter that writes the policy's model and limit over the body's | The recorded bytes would differ from the sent bytes |
| `forward` with correlation ids of its own | `call` and `forward` would each serve an id the other spent |
| New trace labels, so that one run may mix both kinds | New label variants and a second reader of entries |
| The body as one blob, or its hash and length alone | The first is a copy of the prompt for each call; with the second nobody can read what a run sent |
| A bound on the answer in a sentence of the port | The bound stands in the verb |
| A renewal beside the call by a second thread; `claim` refusing a task with a call in flight | The kernel's first thread and wall-clock wait; a change of `claim` for every caller |
| A call that keeps its lease: the request commit puts the task row with the expiry at the store's time plus a constant term, and the verb renews behind the settle | A third writer of the lease's expiry, and a task left unclaimable for up to the call's term, fifteen minutes at the request's working figure, behind a host killed inside a call. The form is deferred with its evidence and needs a ruling of its own (D8) |
| A read of the store's pause in the service's loop, in place of the read in the kernel | It was weighed beside the read in the kernel, and both share the limit: a request sent or a job submitted before the pause committed runs on (D7) |
| The public outcome type with a fault's class | A changed published type; the crate-private twin returns the class to its one caller |
| A release guard built in the new module | #84's guard is that guard |
| Three new kernel test files | The worlds stand inside three landed files and in no shared module. New files on fixtures moved into shared modules cost 613 moved lines and 110 header lines more; on copied fixtures, about 815 lines more. A new file that includes a landed file by path would run the landed cases twice inside the family (D19) |
| A bound on the body in the verb | The bound is the frame's; a bound in the verb is new behavior (R8). Back with a second runner adapter, or a host caller of the verb beside the relay |
| The settle by its parts: `write_entry_at`, `settle_applied` and `Turn::admit_reply`, each called apart | About 45 lines more than the landed settle reused whole. Back with a need to drop the late-output branch from a provider run, or with a measured cost of the settle's absence checks on a provider call |
| A rebuild of the request ahead of the send, as `model_call` makes | The verb hashes the bytes it sends, and the count of blob calls leaves no room for it; the case's rebuild and two planted defects hold the equality |
| A provider call that answers `OutcomeUnknown` for a store failure behind the send | The landed refusal map stands; the tag `Refused(Invalid)` tells no cause |
| A count of blob calls as an assertion | It left the plan with the function that has no read-back; it is the base reading of that fast follow |

## Open questions

The specification's open questions, with the records each touches. An implemented claim's own question stands in its `Open` line, in the second file. None blocks a ticket. What PR3 needs of #215 is settled: #215 exists and is PR3's entry. Whether the verb bounds a body stands in R8, with the evidence that brings a bound back, and under "Weighed and not built". The forms a ticket takes stand under "The forms taken".

| # | Question | The decision written, and what brings it back | Records |
|---|---|---|---|
| OQ7 | The length of a body's parts | 8,192 bytes, by the arithmetic of "The length of a part". Replaced when the measurement is read: the bytes of consecutive request bodies of the placed agent program, as handed to the port, and the length of the prefix they share, from a scripted loopback session | PC-5, PC-6 |
| OQ10 | Does a pause on a scope of the task's chain stop a run's calls too? | No: the three verbs honor the store's pause alone, as `claim` does in #215. No command of the binary writes a pause time on a chain scope today. Back with the first operator who pauses one scope and finds its runs still calling | PS-3, ES-5 |

Questions that the next increment settles and that this catalog only names: a rule that clears a standing hold, which must tell a hold whose call was never sent from one whose call may have been billed, though no stored record pairs a hold with its call; a real adapter's refusal of a body that asks the provider to run a tool of its own or to fetch from an address; the attempt's time bound and the bytes an adapter holds of an answer; whether the simulation rig gates the model port's methods once a scenario calls a model.
