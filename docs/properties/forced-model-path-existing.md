# Property catalog: the forced model path, existing behavior

This is the second of the two files of one commit that make the property catalog of the specification "the forced model path". The first file, `docs/properties/forced-model-path.md`, holds the forms, the proposed obligations (FW, PC, RA, PS), what the three tickets must not break, the cases, the files and the planted defects by ticket and the decision files each ticket owes. This file holds the existing behavior: the implemented claims (EP, EM, ER, ES), the existing checks named, the decision files cited and the result of the fresh evaluation. Ids of R, T, D, A and OQ are the specification's. Where a record's line "The increment" names a proposed record, an `(added)` row or the section on rules that no case observes, that record, row or section stands in the first file.

The status of an implemented claim, the check semantics and the names are defined in the first file's head. Check semantics are **always** (holds at every observation while the named faults are active), **always-or-unreached** (holds wherever the state is reached, and a run may never reach it), **sometimes** (at least one run of the check shows it), **reachable** (a test must reach the named state) and **unreachable** (the named state or branch is never entered). No test was run and no mutant was tried while the catalog was written, so each existing check is `unaudited`: a reader read that the test asserts the claim and did not show that it fails on a defect. The commits read are `3aa8400` of the default branch and `1a2a3eb` of #84's branch, which has landed since on the default branch at `b57e712` with its head `8eb6bfc`; each record's evidence line names its branch. **Where a record and the landed code differ, a ticket follows the landed code and says so in its description.**

## Implemented claims

These records were read in the code at the default branch's commit `3aa8400` and at #84's branch at `1a2a3eb`. Each is a claim under test. No test was run and no mutant was tried in this work, so every existing check is `unaudited`. The line `The increment` says what the three tickets inherit, change or put at risk.

A decision file is cited by the start of its file name, cut with `...`; the table "Decision files cited" gives each name whole. A case is cited by its name; the table "Existing checks named in this catalog" gives its file.

### The model access port (EP)

The port is `crates/tod-core/src/ports/model_access.rs`: the trait `ModelAccess` (`submit`, `quote`, `call`), the stand-in `InMemoryModelAccess`, and the suites `conformance`, `conformance_calls` and `conformance_offsets`. The two branches differ there in one derive line of `ModelRecovery`. Stand-in values are in billionths of a dollar: `quote = 1,000 * prompt_len + 4,000 * max_output` and `cost = 1,000 * prompt_len + 4,000 * min(max_output, 32)`. A flawed adapter named in brackets is one that a control case of the same file (`the_call_suite_fails_each_flawed_adapter` or a neighbour) expects the suite to fail; that was read and not run.

- **EP-1. `quote` returns equal costs for equal arguments whatever came before, reads and changes no adapter state, and sends nothing.** (safety; high: the quote is the hold under the cap)
  - Check: a quote before a history equals the same quote after it. Stand-in: `quote(_, 15, 8) == 47,000`, `quote(_, 14, 64) == 270,000`, `quote(_, 100, 64) == 356,000`. `always`: a pure function.
  - Needs: a sent call, a spent call and a fault between the two quotes.
  - Evidence: the rustdoc of `quote`; `InMemoryModelAccess::quote`, `price`; `78-the-model-access-port...` point 1; the default branch; confidence high.
  - Held by: rule 1 of `conformance_calls` [`QuoteAlternates`, `QuoteGrows`], `conformance::model_access::in_memory`, `the_price_reads_lengths_alone_and_bounds_the_answer`, `unaudited`. "Sends nothing" is seen at the stand-in's log alone.
  - The increment: inherits, with `body.len()` as the length. At risk: a quote that moves with forwards. Held by the proposed FW-7.
- **EP-2. An answer of the first `call` under an id costs at most the quote of its request's model, prompt length and output limit.** (safety; high: `Spend::settle` adds the charge whatever the hold was)
  - Check: `answer.cost <= quote(request.model, request.prompt.len(), request.max_output)`. Stand-in: 15 bytes at limit 8 cost 47,000, the quote; 14 bytes at limit 64 cost 142,000 under 270,000. `always`.
  - Needs: an answer with `cost == quote`, which the stand-in gives at `max_output <= 32` alone; the suite does not require it. A refused answer or another served model is unreached through the trait.
  - Evidence: sentence 1 of `call`'s rustdoc; `InMemoryModelAccess::answer`; `Spend::settle` in `crates/tod-core/src/records/spend.rs`; `78-the-model-access-port...` point 5; the default branch; confidence high at the stand-in.
  - Held by: rule 2 of `conformance_calls` [`FirstCostAboveQuote`], `conformance_offsets` [`CostAboveQuoteAt`], `the_price_reads_lengths_alone_and_bounds_the_answer`, `a_shape_changes_the_next_answer_and_waits_behind_a_fault`, `a_shaped_cached_count_within_the_input_stands_as_scripted`, `unaudited`.
  - The increment: inherits, with `quote(model, body.len(), max_output)`. At risk: a forward whose output is not cut to `max_output`, or priced on another length; at limit 64 an excess up to 128,000 passes `<=`. Held by the proposed FW-2, at limit 8. The test wrappers `Free` and `FullAnswer` model no conforming adapter.
  - Open: does a real adapter's answer to a provider-shaped body cost at most a quote from the body's byte length (#72's OQ4)?
- **EP-3. Every `call` after the first under one correlation id on one adapter value returns the class `Invalid`, with any request.** (safety; high: a second send under one hold is paid twice)
  - Check: `call(id, any).err().map(|e| e.fault()) == Some(ModelFault::Invalid)`, for the same request or another and any count of repeats. `always`.
  - Needs: a repeat with another request; a second repeat, so that a set that forgets fails.
  - Evidence: sentence 3 of `call`'s rustdoc; the insert into `spent` in `InMemoryModelAccess::call`; `80-the-model-access-port-after...` point 2; the default branch; confidence high.
  - Held by: rule 3 of `conformance_calls` [`RequestKeyed`, `ForgetsAfterInvalid`, `SpentAnswersUnknown`], `conformance::model_access::in_memory`, `submit_and_call_keep_separate_histories`, `workers_share_the_model_stand_in`, `unaudited`.
  - The increment: changes: the reach widens from "`call` alone" to either method. At risk: a `forward` with a set of its own. Held by the proposed FW-3 and FW-4.
  - Open: does a first `forward` that the adapter refuses unsent under its second sentence spend its id? The stand-in refuses nothing locally but a spent id.
- **EP-4. A call under a spent id sends nothing: at the stand-in it adds no log entry, takes no pending fault or shape, and runs no hook.** (safety; high: every "nothing was sent" assertion reads it)
  - Check: `calls().len()` is equal across the call; the next fresh call still returns the armed fault; the hook's count is unchanged. `always`.
  - Needs: a fault or a shape armed and a hook installed at the spent call.
  - Evidence: `InMemoryModelAccess::call` returns ahead of its log push; the default branch; confidence high.
  - Held by: `conformance::model_access::in_memory`, `submit_and_call_keep_separate_histories`, `unaudited`. Through the trait, and for a pending shape across a spent call: none found.
  - The increment: inherits. At risk: a forward that takes the pending fault ahead of the spent check, or logs ahead of it. Held by the proposed FW-3 for the log; a spent forward with a fault armed has no row: the first file's section on rules that no case observes.
- **EP-5. The first `call` under an id is sent whatever other ids were spent and whether or not `submit` took the id.** (safety; medium: a refused fresh id stops every turn)
  - Check: `call(fresh, r).is_ok()` for the suite's three ids, sent in the order of the draws `0x8001`, `0x8000`, `0x8002`, the last after `submit` took it. `always`.
  - Needs: spent ids on both sides of the fresh one; a `submit` of the id ahead of its call.
  - Evidence: the set membership test in `InMemoryModelAccess::call`; `80-the-model-access-port-after...` point 5; the default branch; confidence high.
  - Held by: rule 2 of `conformance_calls` [`HighestIdSpent`, `LowestIdSpent`, `SubmitSpends`], `unaudited`. The three ids share time 0, so an adapter that keys an id by its low 80 bits passes.
  - The increment: inherits, for both methods. At risk: a forward that spends more than its own id, or refuses an id `submit` took. Held by the proposed FW-5.
- **EP-6. `submit` answers `New` once an id and `Duplicate` after, within one adapter value, in a history that `call` neither reads nor writes.** (safety; medium: a published sentence of the trait)
  - Check: `submit(id_spent_by_call, bytes) == Ok(New)`, a second such submit is `Ok(Duplicate)`, and `submits_once` holds: four first submissions `New`, eight repeats `Duplicate`, and of eight threads released together on one fresh id exactly one `New`. `always`.
  - Needs: an id that `call` spent before the submit; an id submitted before its call.
  - Evidence: `InMemoryModelAccess::submit`; `76-a-submit-port-s-acceptance-history...`; the default branch; confidence high.
  - Held by: rule 4 of `conformance_calls` [`SharedHistory`], `conformance` through `submits_once` [`the_submit_suite_fails_an_adapter_that_answers_new_to_a_repeat`], `conformance::model_access::in_memory`, `submit_and_call_keep_separate_histories`, `unaudited`.
  - The increment: inherits. At risk: a forward that inserts its id into `accepted`. Held by the proposed FW-5.
  - Open: the module header says the answer of `submit` settles a wait; no code settles a wait from `submit`.
- **EP-7. An id whose first call returned a fault is spent.** (safety; medium: a retry under the old id would send against a settled hold)
  - Check: after `fail_next(e)`, `call(id, r) == Err(e)`; then `call(id, any)` has the class `Invalid` and the log grew by one entry in all; for each of the seven classes. `always` at the stand-in; `always-or-unreached` through the trait, where a suite cannot set up a fault.
  - Needs: a scripted fault of each class on a fresh id.
  - Evidence: in `InMemoryModelAccess::call` the insert precedes the take of the scripted fault; `5-a-port-s-suite-asserts...`; the default branch; confidence high at the stand-in.
  - Held by: `conformance::model_access::in_memory`, `unaudited`; no flawed adapter leaves a faulted id fresh. For a real adapter: none found.
  - The increment: inherits. The second sentence of `forward` adds a fault that a caller can set up through the trait (a body refused unsent). The proposed FW-6 states the rule and reads that a failed `forward` returns its class as given and is logged; a second `forward` under the id of a faulted `forward` has no row: the first file's section on rules that no case observes.
  - Open: the question of EP-3.
- **EP-8. Of the calls under one fresh id that overlap, one is sent, and each other returns `Invalid` at once, waiting for no other call.** (safety, with a liveness clause; medium: one adapter value serves every worker)
  - Check: threads released together each `call` one fresh id; one is answered, each other returns `Invalid`, and the log holds one entry. `always`, with `sometimes`: two calls started before either inserted.
  - Needs: that race, which needs threads; a hook reaches less, since the first call has left its lock by then.
  - Evidence: one lock take around the check and the insert in `InMemoryModelAccess::call`; the default branch; confidence high at the stand-in.
  - Held by: none found for the race. `a_hook_finds_its_call_spent_and_arms_the_next_call` shows a repeat `Invalid` while the first call is in flight, on one thread; it passes on a check and an insert under two lock takes.
  - The increment: inherits, and widens to a `call` and a `forward` under one id. At risk: a forward that checks the set and inserts under two lock takes. An overlapping `forward` is no case of this increment; it comes back with a real adapter's suite run.
  - Open: does a suite owe a rule for a `call` and a `forward` that race under one id? `call` has none today.
- **EP-9. Spent and accepted ids are one adapter value's history: a second value starts empty, and the workers of one `InMemoryPorts` family share one stand-in.** (safety; medium: the port's `Invalid` is no durable record)
  - Check: a fresh value passes the submit suite under a `run` another value used; `call` through a second worker under an id the first worker spent has the class `Invalid`, and that worker's `calls().len() == 1`. `always`.
  - Needs: two adapter values; two workers of one family.
  - Evidence: `InMemoryPorts::new` and `worker` in `crates/tod-core/src/ports/wiring.rs`; `80-ports-gains-model-access...`; the default branch; confidence high.
  - Held by: `conformance::model_access::in_memory`, `workers_share_the_model_stand_in`, `unaudited`.
  - The increment: inherits. The suites run over one value under one `run`, so with one shared set the draws of `conformance_forward` stay clear of `0x8000` to `0x8002` and `0x8100` to `0x8105`; draws from `0x8200` up do.
  - Open: `80-ports-gains-model-access...` has the first simulation scenario that calls a model add a gated wrapper, one more implementor; whether the increment adds such a scenario was not checked.
- **EP-10. The seven fault classes are closed, and name, recovery and charge are total functions: `Throttled` and `Overloaded` back off and charge zero; `TooLong` compacts, zero; `Server` and `Unknown` retry and charge the hold; `Invalid` and `Unauthorized` stop, zero.** (safety; high: the kernel stores the name and settles the charge; the relay acts on the recovery)
  - Check: the exact table of seven rows; `charge(hold)` at holds 0, 7 and `u64::MAX` is the hold for `Server` and `Unknown` and zero for the rest; the names are distinct. `always`.
  - Needs: none for the table; through the verb, a scripted fault of each class.
  - Evidence: `ModelFault::recovery`, `charge`, `as_str`; `78-the-model-access-port...` point 4; #72's row P5-FAULT; the default branch; confidence high.
  - Held by: `each_class_has_one_name_recovery_and_charge`; the lint that denies a wildcard arm on the three functions; `provider_error_maps_to_one_recovery` at the verb; `unaudited`.
  - The increment: inherits unchanged where `forward` returns `ModelError`; a new class fails the build. `Invalid` stands for a spent id, a permanent rejection and each refusal of the second sentence, so the class tells a caller none of them apart. An answer over the bound that the verb stores as `Unknown` charges the whole hold. At risk in the verb: a fault of `forward` settled by another amount than `charge(hold)`. Held by the landed settle, which the verb reuses whole (`provider_error_maps_to_one_recovery`, EM-9); the proposed PC-11 reads one class charged zero at the verb, and PC-12 a fault charged the hold.
- **EP-11. A `ModelError` keeps its class and a detail of at most 1,024 bytes, cut as `PortError::new` cuts, and the outcome is the return value.** (safety; low: a bounded text for the adapter's operator)
  - Check: a 1,024-byte detail is kept; a 1,025-byte one keeps 1,021 bytes and the 3-byte mark, or 1,020 where a character spans the cut. `always`.
  - Needs: a detail over the bound; a character across the cut.
  - Evidence: `ModelError::new`; sentence 4 of `call`'s rustdoc; `78-the-model-access-port...` point 3; the default branch; confidence high.
  - Held by: `the_error_keeps_its_class_and_its_detail`, `unaudited`. The return-value clause has no observer.
  - The increment: inherits (the fourth sentence of `forward`). A provider's error text can hold bytes of the body; the rule that a detail reaches no record and no reply is the kernel's (EM-25).
- **EP-12. The stand-in's answer is a function of seed, model, prompt and limit, and of nothing else save a pending shape: the first `min(max_output, 32)` bytes of BLAKE3 over `0x01`, the seed (8 bytes, little-endian), the model's text and the prompt, each behind its 8-byte length.** (safety; medium: each exact figure of the kernel's cases rests on it)
  - Check: `output == blake3(framed)[..min(max_output, 32)]`, `usage == (len, 0, out)`, `cost == 1,000 * len + 4,000 * out`, the stop `OutputLimit` where `max_output < 32` and `End` otherwise, and equal answers for two ids, for two orders and behind a fault. `always`.
  - Needs: a fault and a spent call ahead of the call.
  - Evidence: `InMemoryModelAccess::answer`, `price`; `78-the-model-access-port...` point 5; the default branch; confidence high.
  - Held by: `the_price_reads_lengths_alone_and_bounds_the_answer`, `the_output_is_the_framed_digest`, `conformance::model_access::in_memory`, `workers_share_the_model_stand_in`, `unaudited`.
  - The increment: a second function stands beside it (the digest over the seed, the model and the body). The first two cases pin `call`'s side, so a change of the shared `answer` turns them red.
  - Open: does the stand-in's `forward` of bytes B give the output of `call` with the prompt B and the same model? The stand-in's rustdoc leaves a pending shape out of what determines the answer.
- **EP-13. A sent call, under the lock, spends its id, logs itself, takes the pending fault, and takes the pending shape only where no fault was pending; one fault and one shape are pending at most, and a later one replaces. A shape changes the stop reason, the served model and the cached count (at most the input) and never the cost.** (safety; medium: each scripted case depends on it)
  - Check: with both armed, call 1 returns the fault, call 2 the shaped answer, call 3 the seeded one; a cached count of 8 over 7 input bytes counts 7; a `submit` leaves the fault armed. `always`.
  - Needs: a fault and a shape armed together; two `fail_next`.
  - Evidence: `InMemoryModelAccess::call`; `80-the-model-access-port-after...` point 3; the default branch; confidence high.
  - Held by: `conformance::model_access::in_memory`, `submit_and_call_keep_separate_histories`, `a_shape_changes_the_next_answer_and_waits_behind_a_fault`, `a_shaped_cached_count_within_the_input_stands_as_scripted`, `unaudited`. A second `shape_next`: none found.
  - The increment: changes: the one fault and the one shape become shared by two methods. At risk: a forward that takes the shape while a fault is pending, or takes neither control. Held by the proposed FW-6 for a scripted fault and by PC-10 for a shape; a shape that waits behind a fault has no row for `forward`: the first file's section on rules that no case observes.
- **EP-14. Each sent call, answered or faulted, runs the installed hook once, after its id is spent and logged and with the lock released, so `calls`, `quote`, `fail_next`, `shape_next` and `call` made inside it return. What it arms waits for the next sent call; a later `on_call` replaces it, and the replaced hook drops with the lock released.** (safety, with a liveness clause; medium, and high for the increment: the guard rows of `provider_call` act inside the hook)
  - Check: the hook's `calls().last()` is the call in flight; its count rises by one for a sent call and by none for a spent call; a fresh `call` from it logs behind the outer call and runs the hook again. `always`, with `sometimes`: a faulted call ran the hook.
  - Needs: a hook that reads, arms and nests; a fault.
  - Evidence: `InMemoryModelAccess::call`, `on_call`; `80-the-model-access-port-after...` point 3; the default branch; confidence high.
  - Held by: `conformance::model_access::in_memory`, `a_hook_finds_its_call_spent_and_arms_the_next_call`, `a_fresh_call_from_the_hook_is_sent_and_runs_the_hook_again`, `a_replaced_hook_drops_with_the_lock_released`, `unaudited`. The run in a faulted call is checked for `Server` and `Throttled` alone. No case arms a shape inside the hook.
  - The increment: inherits. At risk: a forward that runs the hook under the lock, ahead of its log entry, or not at all on a fault. Existing hooks read the send in flight as the last entry of `calls()`; in a hook of a forward that read gives an older call or none. Held by the proposed PC-4 (a) and PC-7, which read the adapter from inside the hook of an answered forward; the hook's run on a faulted forward has no row: the first file's section on rules that no case observes.
- **EP-15. `calls()` returns a snapshot of every sent call in send order, each with its id and its request's fields as sent, and no spent call.** (safety; high for the increment: the sent bytes are checked against it)
  - Check: `calls()` equals the expected `Vec<Sent>` whole. `always`.
  - Needs: spent and faulted calls between sent ones.
  - Evidence: `InMemoryModelAccess::call` (its exhaustive destructure of `ModelRequest`), `calls`; `78-the-model-access-port...` point 5; the default branch; confidence high.
  - Held by: `conformance::model_access::in_memory`, `in_memory_answers_offsets_out_of_shape_within_the_quote`, `the_stand_in_answers_and_logs_any_offsets`, `workers_share_the_model_stand_in`, `unaudited`.
  - The increment: changes: a second log, `forwards()`, stands beside it, so `calls()` no longer holds every send, and the order of a call and a forward stands in neither log. At risk: a "nothing was sent" assertion that reads `calls()` alone (the kernel and runner cases of #84 read `calls()` on about 110 lines and `Quotes::invoked()` on 32); a test wrapper whose `forward` records less than its `call` (`Quotes::invoked` and its last answer, `Kept`'s read of the hold, each `Returned` log, `FullAnswer`'s padding). Held by the rule that "nothing sent" reads both logs, and by the proposed FW-1.
- **EP-16. `call` answers a request with any breakpoint offsets within its quote; offsets out of shape give no byte the instruction role.** (safety; low for the increment: a rule of `call` alone)
  - Check: each of six offset shapes for a nonempty prompt, and of four for an empty one, returns `Ok` with `cost <= quote`. `always`.
  - Needs: each shape sent once.
  - Evidence: sentence 2 of `call`'s rustdoc; `80-the-model-access-port-after...` points 2, 4 and 5; the default branch; confidence high for acceptance and price. The role has no observer.
  - Held by: `conformance_offsets` [six `Refuses*` flaws, `CostAboveQuoteAt`], `in_memory_answers_offsets_out_of_shape_within_the_quote`, `unaudited`.
  - The increment: not inherited. A `ProviderRequest` has no offsets and a forwarded body carries its own roles, so sentence 2 gives `forward` no instruction-role guarantee.
- **EP-17. An adapter reports a failed request under a class that charges zero only where it can show that the provider billed nothing for it, under `Server` or `Unknown` otherwise, and under `Overloaded` only where the provider accepted none of the request. This is a documented duty that no code holds.** (safety; high: a billed request under a zero-charge class leaves the spend record)
  - Check: for a failed attempt that may have reached the provider, the class is `Server` or `Unknown`. `always-or-unreached` through the trait: the stand-in models no bill and returns the scripted class as given, on a call it logged as sent.
  - Needs: a failure behind a possible send (a timeout, a reply cut short) at a real adapter.
  - Evidence: the rustdoc of `call` (sentence 1) and of `ModelFault`; `78-the-model-access-port...` point 4; `80-the-model-access-port-after...` point 1; the default branch; stated, not implemented.
  - Held by: none found.
  - The increment: inherits: "classed as `call` is" covers which class an adapter may choose, beside EP-10's table. The refusals of the second sentence are unsent, so `Invalid` fits them. At risk: an adapter's `forward` answers a zero-charge class behind a send it cannot show unbilled; no case relates a class to a send.
  - Open: #72's OQ4 (EP-2) and this duty widen to `forward`; both wait for the first real model adapter.

### The kernel's model call path (EM)

One `model_call` is `Kernel::turn` in `crates/tod-kernel/src/model/mod.rs` on #84's branch; a function named below with no path stands in that file. An answered turn makes six commits and a faulted turn five. On the default branch `model_call` holds the whole turn, takes `limit: Cost` and makes five commits with no release guard. The deterministic simulation calls no `model_call`, so its seed runs add no evidence here.

| Step | Puts | Guards | A refusal or failure |
|---|---|---|---|
| Reads, no commit | nothing | none | `running(lease)`: `NotFound`, `TaskCancelled`, `LeaseLost`, `NotLeased`, `IllegalTransition`; it reads no expiry. `turn_admission`: `Denied(Read)`, `Contended` where a scope row moved, `TooLarge` where the admission's length plus `INPUT_ROOM` (6) passes `TRANSACTION_BOUND` (64); it plans again, at most `ATTEMPTS` = 8, where the task row alone moved. The checkpoint read: `NotFound`. The `history` walk: `WrongTask`, `Contended`, `MalformedManifest(TooLong)`. Then `last_request`, one hashed pass over the stored parts, `quote`, `OverLimit` where the quote passes the limit or the limit is `None`, and one minted correlation id |
| 1, the hold (`reserve_placed`) | the scope's `Spend` row with one hold appended | `Fence(task, token)`, `Check(Scope, version)` | a task found in another scope or compartment: `Contended` before any write. Over the cap: `Denied(Budget)`; the first refusal of a scope version commits one alert `Note` under `Absent` with the same two guards, after putting the text `tod alert v1: budget` |
| 2, the `input` entry (`Turn::admit`) | blobs of the instruction text and of `append`; the entry | the admission, `[Fence(task, token), Check(Task, version), Check(Scope_i, version_i) ...]`, and absence checks of the position's `request`, `output`, `late-output` and `fault` and, where history found none, of the previous position's `output` | `settle_spend(scope, correlation, 0)` with its result dropped, then the error |
| 3, the `request` entry (`request_blob`, `Turn::admit`) | the manifest's blob, behind a read of every part, with a check of the summed length; the entry | the admission, with no absence check | as commit 2. Behind the commit the turn reads its row, rebuilds it and compares length, cuts and hash with the quote: `Contended` otherwise |
| The send | `ModelAccess::call`, once | none | none |
| 4, the terminal entry (`write_entry_at`) | `output` (the answer's cost, the model that served), or `fault` (the class's name, the cost `ModelFault::charge(hold)`), or `late-output` where the next input stands | no fence and no admission guard; absence checks alone (`output`: the next `input`, `fault`, `late-output`; `fault`: `output`, `late-output`) | a refused write is returned behind the settle as `Trace(Port(Refused, ""))` |
| 5, the settle (`settle_applied`) | the `Spend` row with the hold removed | `Expect::Version` alone, no fence | the charge is the amount asked where the settle returned `Ok(true)`, and the hold's amount otherwise |
| 6, the release guard (`Turn::admit_reply`; an answered turn alone; #84's branch alone) | nothing | the admission (`Turn::holds`) | on a conflict it reads the lease again, takes the snapshot again and commits that once; only then `Answered { output, stop, charge }` is returned |

- **EM-1. Every committed reservation leaves the scope row's `settled` plus its holds at or under the cap of the scope version the commit checked.** (safety; high: a breach spends past the cap, T1)
  - Check: at each applied `Spend` put with one more hold, `row.sum() <= cap(scope, checked version)` and the guards are exactly one `Fence` and one `Check(Scope, Version)`. `always`: at every commit, while other calls' holds stand.
  - Needs: another call's unsettled hold; a cap lowered between the reservation's read and its commit; the cap edge (`total == cap` admitted, one billionth more refused); a dead worker's hold.
  - Evidence: `Spend::admit` in `crates/tod-core/src/records/spend.rs`; `reserve_placed` in `crates/tod-kernel/src/spend/mod.rs`; the decision files `79-*`; #84's branch; confidence high.
  - Held by: the observer's `judge`, `judge_reserve` and `judge_settle` on every watched handle; `cap_holds_with_holds_in_flight_on_two_workers` and six more cases of `acceptance_p5_cap.rs`, through `reserve_spend` and `settle_spend` alone; `model_call_survives_a_kill_at_each_commit` (the cap edge); `unaudited`. A `model_call` refused because of another call's standing hold: none found.
  - The increment: inherits through `reserve_placed`. At risk: a provider case whose kernel the observer does not watch (`Observer::watch`). Held by the proposed PC-4.
- **EM-2. When the port's call runs, the row of the scope the quote read holds one hold under the call's correlation id, and its amount is the quote of the bytes sent.** (safety; high: a send with no hold is unmetered spend)
  - Check: inside the stand-in's `on_call` hook, `spend.holds == [(sent.correlation, quote(model, sent.prompt.len(), max_output))]`. A task row moved to another scope or compartment after the snapshot gives `Err(Contended)`, no hold on either row and `calls()` unchanged. `always`.
  - Needs: a sent call; a task row moved under its token between the quote and commit 1.
  - Evidence: `Kernel::turn` (quote, limit, mint, `reserve_placed`, then `send`); #84's branch; confidence high.
  - Held by: `model_call_is_charged_to_its_task`, `unaudited`.
  - The increment: inherits. At risk: a `forward` that runs no hook, or a verb that quotes one length and forwards another; the hook and `calls()` serve `call` alone. Held by the proposed PC-4 and PC-9.
- **EM-3. A call reaches the port only after its `request` entry committed; a call whose request commit did not succeed sends nothing.** (safety; high: the request commit admits the one send, T10)
  - Check: inside `on_call` the entry at `run_entry_id(run, Request, position)` stands; for every refusal of commit 2 or 3, `calls().len()` and `Quotes::invoked()` are unchanged. `always`.
  - Needs: a kill at commit 3; a takeover, a cancel or a moved scope row before commit 3.
  - Evidence: `Turn::send` (`admit(Request)` and the row's read-back precede `model_access.call`); `80-the-request-commit-admits...`; #84's branch; confidence high.
  - Held by: `model_call_is_charged_to_its_task`, `model_call_survives_a_kill_at_each_commit` (kills 3 and 4), `a_lease_lost_ahead_of_the_send_is_answered_as_lost`, `model_authority_takeover_before_send`, `unaudited`.
  - The increment: inherits: the `request` entry is the second commit of `provider_call`. Held by the proposed PC-7.
  - Open: a request commit that applies and answers `Unavailable` returns `Trace(Port(OutcomeUnknown, ""))`, settles at nothing and sends nothing, so a `request` entry can stand with no send and no terminal entry, for good. No case reaches that state for either verb; a kill at the terminal commit is its other cause.
- **EM-4. One call of the verb invokes the port at most once and makes no retry inside.** (safety; high: a second send is paid twice under one hold)
  - Check: `Quotes::invoked()` and `calls().len()` rise by exactly 1 for a call that returns `Answered` or `Faulted`, and by 0 for every refusal ahead of the send. `always`.
  - Needs: each of the seven fault classes; a renewal inside the turn; the late-output path.
  - Evidence: the one call site in `Turn::send`; `80-model-call-is-the-one-path...` ("No retry inside"); #84's branch; confidence high.
  - Held by: `model_call_is_charged_to_its_task`, `model_call_survives_a_kill_at_each_commit`, `context_rebuild_keeps_prompt_cache`, `provider_error_maps_to_one_recovery`, `a_renewal_inside_a_turn_is_planned_again`; rule 3 of `conformance_calls`; `unaudited`.
  - The increment: inherits. Held by the proposed PC-9 (one `forward` and no `call`).
- **EM-5. A call refused ahead of the reservation commits nothing, puts no blob, mints no id and sends nothing; a quote above the limit returns `OverLimit` the same way.** (safety; medium: a refusal must leave no row)
  - Check: `snapshot(observer)`, `blobs.puts().len()`, `draws.drawn()` and `calls().len()` are equal across the call, for `LeaseLost`, `NotFound` (the checkpoint), `WrongTask`, `Denied(Read)`, `TooLarge`, `Contended` (the history) and `OverLimit` at a limit one billionth under the quote. `always`.
  - Needs: a stale token; a missing checkpoint; another task's entry at a derived id; a revoked read; a chain of 57 scopes; a planted sibling; a limit under the quote; no limit (`None`).
  - Evidence: the order of `Kernel::turn`; `assert_refused` in `crates/tod-kernel/tests/support/refusal.rs`; #84's branch; confidence high.
  - Held by: `model_call_is_charged_to_its_task`, `a_continuation_keeps_the_last_recorded_request_as_its_prefix`, `a_position_holds_an_output_or_a_fault`, `a_scope_chain_past_the_input_commit_is_refused_ahead_of_the_quote`, `Sweep::run`; `over_cap_model_call_sends_nothing` (the one refusal that writes, the cap's alert); leg `zero_budget` of `wait_budget_reads_and_plans_only` (`None`); `unaudited`.
  - The increment: inherits where the verb reuses `turn_admission` and the limit test. At risk: a body part put ahead of a refusal. Held by the proposed PC-1 and PC-3.
- **EM-6. A failure between the hold and the send removes the hold, leaves `settled` as it was and sends nothing, where the store still commits.** (safety; high: the increment clears no hold (D11), so a leaked hold stays for good)
  - Check: after `Err(..)` from a call that reserved: `spend.holds.is_empty()`, `spend.settled` equal to its value before the call, `calls().len()` unchanged, and the commit attempts end with one applied settle. `always`.
  - Needs: a failed blob put; a failed part read in `request_blob`; a failed manifest get; an unreadable request row; a scope row moved or a lease lost before commit 2 or 3; a lost position; rebuilt bytes other than the quoted ones.
  - Evidence: `Kernel::turn` (`settle_spend(scope, correlation, 0)` with its result dropped); #84's branch; confidence high.
  - Held by: `model_call_is_charged_to_its_task`, four legs of `provider_error_maps_to_one_recovery`, `a_renewal_inside_a_turn_is_planned_again`, `a_lease_lost_ahead_of_the_send_is_answered_as_lost`, `unaudited`. A failed put of the manifest itself: none found.
  - The increment: inherits only if every early return of the new module behind the hold passes through that settle. At risk: a `?` on a part's put or on `request_blob` that returns with no settle. Held by PC-8's added row for a refused request commit (the hold settled at nothing); a failed put of a part or of the manifest behind the hold on a live store has no row: the first file's section on rules that no case observes.
- **EM-7. The commit that puts the `request` entry holds the lease's fence, the task's version and a version check of each scope row of the chain, as one snapshot read them; a renewal that moves the task row alone makes that commit again, at most 8 times, with the same position, hold and correlation id.** (safety; high: without these guards a takeover before the send still sends)
  - Check: the applied transaction that puts `run_entry_id(run, Request, p)` contains `Guard::Fence(task, token)` and `Guard::Check(key, Version(v))` for `Key::Task` and each `Key::Scope` of the chain. Before that commit a takeover answers `LeaseLost`, a cancel `TaskCancelled` and a moved scope row `Contended`, each with 0 sends; a peer's `renew` gives attempts `[.., Conflict(Task), Ok]`, one id drawn and each blob put once. `always`.
  - Needs: before commit 3: a second worker's claim past the expiry; a cancel; a scope row put again with equal authority; a moved parent row; a renewal.
  - Evidence: `reads_own`; `Turn::admit` (it compares `guards().get(2..)`, so it rests on the order fence, task, scopes); `80-the-request-commit-admits...`; #84's branch; confidence high.
  - Held by: `model_call_is_charged_to_its_task`, `a_renewal_inside_a_turn_is_planned_again`, `a_lease_lost_ahead_of_the_send_is_answered_as_lost`, `model_authority_takeover_before_send`, `unaudited`.
  - The increment: inherits only through `Turn::admit`. At risk: a `request` entry committed through `write_entry_at`, as the terminal entries are; it passes every existing case, and PR1's guard rows stand behind the request commit. Held by PC-8's added row: a second worker's claim planted between the hold and the request commit reads `LeaseLost`, with nothing sent and no `request` entry.
- **EM-8. A sent call writes at most one terminal entry at its position: an `output` with the answer's bytes, the answer's cost and the model that served, or a `fault` whose payload is the class's fixed name and whose cost is `ModelFault::charge(hold)`.** (safety; high: the trace records what was paid for)
  - Check: after `Answered`: `payload(output) == adapter.output`, `output.cost == adapter.cost`, `output.model_version == served`, and no `fault` stands. After `Faulted`: `payload(fault) == class.as_str()`, `fault.cost` is the hold for `Server` and `Unknown` and 0 for the other five, and no `output` stands. `always`.
  - Needs: each fault class; an answer served by another model; a row planted at a terminal id behind the request commit (the write is refused, the settle is still made).
  - Evidence: `Turn::settle`; #84's branch; confidence high.
  - Held by: `model_call_is_charged_to_its_task`, `provider_error_maps_to_one_recovery`, `a_turn_writes_one_terminal_entry_at_most`, `unaudited`.
  - The increment: inherits the settle whole: `provider_call` reuses `Turn::settle`, whose branch for a `late-output` is never taken in a run of one kind. One new branch stands in the verb: an answer over 1,048,577 bytes becomes a `fault` of class `Unknown` that costs the hold. The absence checks between `output` and `fault` must stay. Held by the proposed PC-10, by PC-11 for one class charged zero and by PC-12 for the answer over the bound; the payload and the cost by class are the settle's landed lines, which the cases named under "Held by" hold.
- **EM-9. A call that returns from a live store leaves no hold under its correlation id and has raised `settled` by exactly the outcome's amount, once.** (safety; high: the cap counts what was settled)
  - Check: the spend row's store version rises by 2; `holds.is_empty()`; `settled` grows by `adapter.cost` for an answer and by `fault.charge(hold)` for a fault; a settle raises `settled` by at most its hold. `always`.
  - Needs: an answer that costs less than its hold (an output limit of 33 to 48 against the stand-in's 32-byte answer); each fault class; a refused terminal write.
  - Evidence: `Turn::settle`; `settle_applied` in `crates/tod-kernel/src/spend/mod.rs`; #84's branch; confidence high.
  - Held by: the observer's `judge_settle`, `model_call_is_charged_to_its_task`, `provider_error_maps_to_one_recovery`, `unaudited`.
  - The increment: inherits: the verb reuses the landed settle whole. The proposed PC-13 reads the settle of an answered call, PC-11 that of one class charged zero and PC-12 that of a fault charged the hold. The settled plan's planted defects of the settle (the settle by the hold, a `Server` fault settled at zero) have no line in PR1's diff and are on no ticket's list: the cases named under "Held by" hold those lines.
- **EM-10. The reported charge is the amount the settle posted where the settle applied and said so, and the hold's amount in every other case; `charged_model_call` reports it also where the outcome behind the send is an error.** (safety; medium: the wait budget counts it)
  - Check: (a) a peer settles the hold inside the call: `charge == hold` and the row is `(holds 0, settled 0, version 2)`. (b) The settle applies and its reply is lost: `charge == hold` while the row holds `settled == the answer's cost`. (c) Through the relay, a sent call that returns an error still adds its charge to the run's sum. `always`.
  - Needs: a hold removed by another writer; a lost reply at commit 5; a kill at commit 5; a refused guard.
  - Evidence: `Turn::settle` (`*charged` is set before the write's result and the guard are judged); #84's branch; confidence high.
  - Held by: `model_call_is_charged_to_its_task`, `model_call_survives_a_kill_at_each_commit` (the lost reply), leg `errored` of `wait_budget_reads_and_plans_only`, `unaudited`. On #84's branch no kernel case reads the charge at kill 5.
  - The increment: PR2's crate-private twin returns the charge and an outcome whose fault holds the class in place of the recovery. At risk: a twin that sets the charge behind the guard, so a refused guard reports no charge to the wait rule. RA-7's added row holds that the twin reports a charge; a charge behind a refused guard has no row: the first file's section on rules that no case observes.
- **EM-11. A kill at any commit of a turn leaves rows from which the next turn of the run is answered on another handle, with one send and a prefix that holds exactly what the dead turn committed.** (safety; high: a crash at a commit boundary)
  - Check: for kill k in 1..=6 (`kill_after` refuses the turn's k-th commit and every later one): the answer is `Unavailable` at 1, 5 and 6 and `Trace(Port(OutcomeUnknown, ""))` at 2 to 4; the entries and sends are (none, 0), (none, 0), (`input`, 0), (`input` and `request`, 1), (all, 1), (all, 1); the hold stands at kills 2 to 5 and is gone at 1 and 6; `settled` grew at kill 6 alone. The successor on a second handle sends once, takes position p (kills 1, 2) or p + 1, rebuilds to the prefix the kill left plus its append, and raises `settled` by its own cost. `always` for each k, with the `reachable` companion that `records().killed()` is true for each k.
  - Needs: `kill_after(commits + k - 1)`; a second handle; a cap of `settled + hold + the successor's quote`. The control leaves out a torn write, a commit that applies and answers `Unavailable`, and a failed read.
  - Evidence: `5-the-kill-is-a-crash...`; #84's branch; confidence high. The default branch sweeps kills 1 to 5, and its kill 5 returns `Answered` with `charge` = the hold.
  - Held by: `model_call_survives_a_kill_at_each_commit`, `unaudited`.
  - The increment: changes: four commits and the guard give five kill points, with no `input`, and the successor runs under a new run id. No existing case reaches the new verb. Held by the proposed PC-19.
- **EM-12. A hold whose call died before its settle stays on the row and counts against the cap until a settle removes it.** (safety; high: the cap must count a dead call's hold)
  - Check: after kills 2 to 5, `holds == [(hold, reserved_at)]`; after the successor's turn the holds equal those the kill left; the successor is admitted under a cap of exactly `settled + hold + its quote`. `always`.
  - Needs: a kill between the hold and the settle. The refusal one billionth under that cap is set up and not asserted in the model case.
  - Evidence: `Kernel::turn` drops the settle's error; `80-model-call-is-the-one-path...` ("A kill leaves its hold"); #84's branch; confidence high.
  - Held by: `model_call_survives_a_kill_at_each_commit` ("the dead turn's hold still counts"); `over_cap_is_refused_and_puts_no_hold`, through `reserve_spend`; `unaudited`.
  - The increment: inherits; D11 builds no clearing rule. Held by the proposed PC-19.
- **EM-13. `rebuild_prompt` of a request entry that the verb wrote returns exactly the bytes the port was handed, or a typed refusal, and never other bytes.** (safety; high: T5, T10)
  - Check: `rebuild_prompt(run_entry_id(run, Request, p)).bytes() == sent.prompt` and `.breakpoint_offsets() == sent.breakpoints`, inside the call and after it. Refusals: a changed part `PartMismatch(i)`, an absent part `MissingPart(i)`, a changed manifest `MalformedManifest(NotItsHash)`, then `LengthMismatch`, then `PromptHashMismatch`. `always`.
  - Needs: for the refusals, a blob read that returns other bytes or nothing.
  - Evidence: `rebuild_entry` in `crates/tod-kernel/src/trace/mod.rs`; `Manifest::rebuild` in `crates/tod-core/src/trace.rs`; `39-a-model-request-is-a-trace-entry...`; #84's branch; confidence high.
  - Held by: `model_call_is_charged_to_its_task`, `model_call_survives_a_kill_at_each_commit`, `context_rebuild_keeps_prompt_cache`, `the_rebuild_checks_the_manifest_and_each_part_against_its_hash`, `rebuild_joins_the_parts_and_checks_length_and_hash`, `unaudited`. A manifest of blob parts alone, or one that lists one blob hash twice: none found.
  - The increment: inherits the rebuild; the manifest's shape changes (blob parts alone, no breakpoint, the offsets `[]`). At risk: `request_blob` trusts `prompt_hash` (EM-14), and `model_call` proves it by a rebuild ahead of its send; `provider_call` makes no such rebuild, so a wrong whole hash is seen only when a reader rebuilds. Held by the proposed PC-5: the case's rebuild and two planted defects.
- **EM-14. `request_blob` puts the manifest only after every part read in the context's compartment matched its hash and the parts' summed length equals `total_len`; it checks no `prompt_hash`.** (safety; medium: a recorded request must rebuild)
  - Check: with a blob port that changes one part's bytes on `get`: `PartMismatch(index)`, no put, no commit, and the manifest's hash absent from the store. With an absent part: `MissingPart(index)`. With another `total_len`: `LengthMismatch { stated, actual }`. `always`.
  - Needs: a `get` that returns other bytes, an absent blob, a failing `get`.
  - Evidence: `checked_manifest`, `read_part`, `verified_blob` in `crates/tod-kernel/src/trace/mod.rs`; #84's branch; confidence high.
  - Held by: `the_rebuild_checks_the_manifest_and_each_part_against_its_hash` and `a_part_is_read_in_the_requests_compartment_alone`, through `record_model_request`, which shares `checked_manifest` (the changed part there is a trace part); the leg "first part read" of `provider_error_maps_to_one_recovery`; `unaudited`. At recording, a changed blob part: none found.
  - The increment: relies on it (D6): one read a part, 129 parts at the frame's bound. A blob part takes 33 bytes of a manifest bounded at `MAX_MANIFEST_LEN` (1 MiB); `a_manifest_past_its_bound_is_refused_before_any_read` holds that bound. See the proposed PC-5.
- **EM-15. A turn puts no blob equal to its whole request.** (safety; medium: the source forbids a copy of the prompt)
  - Check: `!blobs.puts()[before..].contains(&sent.prompt)`. `always`.
  - Needs: a request of two or more non-empty parts.
  - Evidence: `Turn::send` puts the instruction text, `append` and the manifest alone; #84's branch; confidence high.
  - Held by: `model_call_is_charged_to_its_task`, `context_rebuild_keeps_prompt_cache` ("turn puts no copy of its whole request"), the module `prompt_rebuilt_exactly` ("no put holds a whole prompt"), `unaudited`.
  - The increment: changes. A body of at most 8,192 bytes is one part, and that part is the whole body (`39-a-model-request-is-a-trace-entry...`: "a prompt of one non-empty part is that part's blob"). The existing form of the check is false for such a body; the bounded form is that no blob the verb puts for a body is longer than 8,192 bytes. See the proposed PC-6.
- **EM-16. The same bytes put twice in one compartment return one hash and read back, and that hash is absent from every other compartment.** (safety; medium: shared leading parts rest on it)
  - Check: `put(home, b) == Ok(hash)` twice; `get(home, &hash) == Some(b)`; `get(other, &hash) == None`. `always`.
  - Needs: a second put of equal bytes; a second compartment.
  - Evidence: the port's sentence "A second put of the same bytes in the same compartment returns the same hash and keeps one blob" in `crates/tod-core/src/ports/blob_store.rs`; `InMemoryBlobStore::put`; #84's branch; confidence high for the hash and the read. That one blob is kept is each adapter's own claim: the port shows no count and no size.
  - Held by: the suite `conformance` of the blob store port, `unaudited`.
  - The increment: relies on it for the shared leading parts and for D6's sizes. At risk for stored size: nothing fails where an adapter stores an equal part twice; the parts case counts new blobs at the test's wrapper, which shows equal hashes and not stored bytes.
  - Open: which adapter case shows that equal puts keep one stored blob? The module text of `crates/tod-blob-fs/src/lib.rs` claims it; its tests were not read.
- **EM-17. An entry read at one of a run's derived ids must name the lease's task, the run and the label of its id; otherwise the call answers `WrongTask` ahead of the quote and of any write.** (safety; high: one task's run must not read or extend another's entries)
  - Check: with task B's lease and task A's run id, `model_call` and `begin_run` answer `Err(WrongTask)`, write nothing and mint no id; `run_entry_id` gives seven known answers. `always`.
  - Needs: another task's entries at the run's ids (one run id used under two tasks).
  - Evidence: `run_entry`; `run_entry_id` in `crates/tod-core/src/trace.rs`; #84's branch; confidence high.
  - Held by: `model_call_is_charged_to_its_task`, `context_rebuild_keeps_prompt_cache` (a rival's checkpoint), `the_known_answers_hold`, `unaudited`.
  - The increment: inherits if the verb's walk of positions reads through `run_entry`. At risk: a walk that loads rows by key with no such check. The settled plan's planted defect on a foreign task id is on the write side and is on no ticket's list: every entry takes its task from the lease's row of the call. PC-1's added row holds the checkpoint's read: a call under a run id whose checkpoint names another task reads `WrongTask`, with the store equal across it. The check of the checkpoint's task stands in the landed `run_entry`, so its planted defect is on no ticket's list either: the cases named under "Held by" hold it. The walk's own check stands in the first file's section on rules that no case observes.
- **EM-18. `model_call` refuses, as `Contended` ahead of the quote and the hold, a position that holds a `request`, an `output`, a `late-output` or a `fault` and no `input`.** (safety; medium: D5 rests on it)
  - Check: put a sibling with no input at position p; the call answers `Err(Contended)`; `(ids drawn, blob puts, quotes seen, port invoked)` and the spend row are unchanged; no `input` stands at p. `always`.
  - Needs: a row at a sibling id with no input, standing before the walk, or landing between the walk and the input commit.
  - Evidence: `history` lists the four labels; the row must name the lease's task, the run and the label (`WrongTask` otherwise); #84's branch; confidence high.
  - Held by: `model_call_survives_a_kill_at_each_commit`: it plants `output` and `late-output` alone ahead of the walk, and lands each of the four labels before the input commit (`Contended`, attempts `[Ok, Conflict, Ok]`); `unaudited`. A lone `request` or `fault` ahead of the walk: none found.
  - The increment: relies on it, and makes the state reachable by the kernel's own verb for the first time: a provider call's `request` at a position stops every later `model_call` of that run. The two verbs check no run's kind; the relay is the rule's one enforcer (the proposed RA-9).
  - Open: no case states what the public `provider_call` answers on a run that holds `input` entries.
- **EM-19. `Answered` is returned only after a transaction with no put committed under the lease's fence, the task's version and each scope row's version of the snapshot; after a conflict the snapshot is taken once more and committed once.** (safety; high: T11, a takeover or a revocation inside the call delivers no answer byte)
  - Check: a change made inside `on_call`, then the verb's answer: a takeover `LeaseLost`; a revoked read `Denied(Read)`; a budget edit `Answered` with the stand-in's bytes; a moved placement `OutcomeUnknown`; a second scope edit behind the fresh snapshot's read `OutcomeUnknown`; a dead store `Unavailable`. `always`.
  - Needs: each change inside the call, or between the settle and the guard.
  - Evidence: `Turn::holds`, `Turn::admit_reply`; `84-model-handoffs-check...`; #84's branch alone; confidence high.
  - Held by: the eight cases `model_authority_*`, all through the relay; `model_call_survives_a_kill_at_each_commit` (kills 5 and 6); `a_funded_model_turn_puts_no_scope` (the sixth commit puts nothing); `unaudited`. A cancel inside the call (`TaskCancelled` by the code) and a renewal inside the call (released behind the second commit, by the code): none found.
  - The increment: inherits through the landed settle, which the verb reuses whole and which calls `admit_reply` for an answer. At risk: the verb returns the answer with no call of it, or hands it another transaction; every guard case asks `RunRequest::ModelCall`. Held by the proposed PC-16 and PC-17.
  - Open: the guard can answer more errors than the check lists. A refused fence answers `TaskCancelled` where a fresh read finds the task cancelled and `LeaseLost` otherwise; behind a conflict the lease read answers `NotFound`, `TaskCancelled`, `LeaseLost`, `NotLeased` or `IllegalTransition`; the fresh snapshot's own `Contended` answers `OutcomeUnknown`. That snapshot comes from `admitted`, not `turn_admission`, so a chain that grew past 56 scopes inside the call still releases the answer. How `map` answers `IllegalTransition` from the guard was not read.
- **EM-20. A takeover, a revocation or a move behind the request commit leaves one send, one stored output in the placement that built the prompt, and the hold settled once at the answer's cost: the terminal write and the settle carry no fence.** (safety; high: a call that was paid for stays on record)
  - Check: `calls().len() == 1`; the task's outputs equal `[answer.output]`; the output's `(task, scope, compartment)` is the placement before the change; `spend.holds.is_empty()`; `spend.settled == answer.cost`. `always`.
  - Needs: a takeover, a revocation or a moved placement inside the call.
  - Evidence: `write_entry_at` in `crates/tod-kernel/src/trace/mod.rs` builds its guards from absence checks alone; `settle_applied` puts under `Expect::Version` alone; #84's branch; confidence high.
  - Held by: `one_call_stands`, called by the `model_authority_*` cases; `model_authority_changes_during_call`; `model_authority_takeover_before_send` (its third stage); `unaudited`.
  - The increment: inherits. At risk: a terminal entry or a settle put under the fence. Held by the proposed PC-16. For T11's wording: a fenced commit of a run that lost its lease applies nowhere; the terminal entry and the settle are unfenced by design and do apply after a takeover, and the hold's commit applied before it.
- **EM-21. The first refusal over the cap at a scope version commits one alert note at its derived id and puts the text `tod alert v1: budget`; every later refusal at that scope version commits and puts nothing.** (safety; medium: one alert a scope version)
  - Check: after the first refusal: exactly one new row, the note, at store version 1, and the blob puts are `[b"tod alert v1: budget"]`. After the second: the snapshot and the puts are unchanged. `always`.
  - Needs: a cap under the quote; two refusals at one scope version; two refusals that race for one note.
  - Evidence: `reserve_placed` in `crates/tod-kernel/src/spend/mod.rs`; `Alert::Budget { scope, onset, version }` in `crates/tod-core/src/records/alert.rs` (the note's id holds no verb and no task); #84's branch; confidence high.
  - Held by: `over_cap_model_call_sends_nothing`, `a_refusal_at_the_cap_alerts_once_a_scope_version`, `Sweep::run`, `unaudited`.
  - The increment: inherits. A `provider_call` refused at a scope version that a `model_call` already alerted is quiet, which binds the rows the verb gains in the sweep (EM-22). See the proposed PC-4.
- **EM-22. Each commit of `model_call` puts at most one row of `Spend`, `TraceEntry` or `Note` beside the five kinds every verb may put, and a funded answered turn commits `[Spend], [TraceEntry], [TraceEntry], [TraceEntry], [Spend], []`.** (safety; medium: the judged file of package 6)
  - Check: `assert_put_kinds` passes; `puts_of(&puts, "model_call")` equals two such turns; `answer.commits == 6` (5 on the default branch); no recorded commit puts a `Scope`. `always`, for the verbs in the hand-written list of `no_verb_puts_a_scope`.
  - Needs: a task with both held facts; a cap of one billionth; a sweep that calls the verb, funded and at the cap.
  - Evidence: `VERB_PUTS`, `assert_put_kinds`, `run_puts`, `Sweep::run` in `crates/tod-kernel/tests/acceptance_p6.rs`; #84's branch; confidence high.
  - Held by: `no_verb_puts_a_scope`, `a_funded_model_turn_puts_no_scope`, `unaudited`.
  - The increment: changes: the new verb needs its rows. At risk: a verb in neither the list nor the sweep is never judged. Three facts bind its rows. A `provider_call` at the cap that follows the sweep's `model_call` is refused with no commit and no note (EM-21). Placed ahead of `model_call` it writes the note, needs the excuse that `Sweep::run` grants the string `"model_call"` alone, and turns the rows of `model_call` red, which expect one commit, the note's. `run_puts` answers 0 for an unnamed verb. Held by the proposed PC-15.
- **EM-23. A chain of 56 scopes takes a turn, and a deeper chain answers `TooLarge` ahead of the quote, with nothing minted, put, quoted, sent or held.** (safety; medium: the store's transaction bound)
  - Check: at 56 scopes: `Answered`, for a first turn and for a turn behind a fault. At 57: `Err(TooLarge)` with the tuple of counters unchanged. `always`.
  - Needs: a chain at the bound; a readable parent added inside the turn.
  - Evidence: `turn_admission`; `INPUT_ROOM` = 6; `TRANSACTION_BOUND` = 64; `80-the-request-commit-admits...`; #84's branch; confidence high.
  - Held by: `a_scope_chain_past_the_input_commit_is_refused_ahead_of_the_quote`, `model_authority_checks_whole_scope_chain`, `unaudited`.
  - The increment: inherits where the verb reuses `turn_admission`. Beside the admission's guards the request commit of `provider_call` has room for six entries and adds four: its one put, the absence checks of the position's `output` and `fault` ids, and from PR3 on the check of the store's row. At risk: a seventh entry, or a pause check placed in the shared admission; a chain of 56 then fails at that commit, behind the hold, as `Trace(Port(Refused, ""))`. See the proposed PS-11.
- **EM-24. The lease read of a model call and `renew` judge the task's presence, its cancelled state, the token and the `Running` state, and no expiry: a current token renews an expired lease, and another worker's claim is granted once the store's clock passes the expiry.** (safety; high: D8's condition of one worker a store rests on it)
  - Check: with the store's clock at `expiry + 1 + d`: `renew(lease) == Ok(Lease { the same token, expires_at: now + 30,000 })` and the row's expiry moved; then a rival's `claim` returns a higher token and the old lease answers `LeaseLost`, and `TaskCancelled` after a cancel. `always`.
  - Needs: the clock past the expiry with no second worker, then with one.
  - Evidence: `renew`, `running`, `fenced` in `crates/tod-kernel/src/leases/mod.rs`; the store's fence compares tokens alone (`FencingToken::passes`); #84's branch; confidence high.
  - Held by: `renewal_keeps_token_and_moves_expiry`, `unaudited`. A model call longer than the lease's term with a second worker: none found.
  - The increment: relies on it; the leases module takes no line. See the proposed PC-16 and PC-18.
- **EM-25. A port fault's detail and a secret reach no put blob, stored record, rebuilt request or sent prompt, and a port failure leaves the path as its kind with an empty detail.** (safety; high: the repository's rule on secrets)
  - Check: a canary, set as a secret and placed in a fault's detail, is searched as text and as lowercase and uppercase hexadecimal in every put blob, every applied record (encoded and as `Debug` text), every stored row, every rebuilt request and every sent prompt: not found. A failed blob or store call returns `Err(Trace(Port(kind, "")))`. `always`.
  - Needs: a fault whose detail holds the canary; a blob or store failure that holds a detail.
  - Evidence: `kind_only` in `crates/tod-kernel/src/trace/mod.rs`; `Turn::settle` stores `fault.as_str()` alone; #84's branch; confidence high.
  - Held by: `canary_stands_in_no_stored_byte`, the failure legs of `provider_error_maps_to_one_recovery`, `unaudited`.
  - The increment: inherits for faults, the oversize answer's fault among them. Changes: a body is supplied by the run and is stored and sent as handed, so the canary scan does not carry over to a body's bytes. At risk: a new blob call of the verb that returns its error without `kind_only`. PC-11 reads the payload of one class's fault, whose scripted detail differs from the class's name; the line that stores the name is the landed settle's, which the verb reuses whole. A failed blob call of the new verb has no row and is held by a reviewer's read.
- **EM-26. A turn's terminal entry costs the amount the turn asked its settle to post, and its `input` and `request` entries cost 0; where every settle applied, a scope's `settled` equals the sum of the terminal entries' costs of its turns.** (safety; medium: D6 meters a task by a scan of its entries)
  - Check: for one turn: `output.cost == charge == adapter.cost`, or `fault.cost == charge`; `input.cost == request.cost == 0`; over the turns of a scope, `settled` equals the sum of the adapter's costs. `always`, under the stated condition.
  - Needs: several turns of one scope; a settle that failed or lost its reply (the entry holds the answer's cost and the reported charge is the hold); a kill between commits 4 and 5 (the entry and the hold both stand); a zero-charge fault whose settle failed (the entry costs 0 and the charge is the hold).
  - Evidence: `Turn::settle`; #84's branch; confidence high.
  - Held by: `model_call_is_charged_to_its_task` and `provider_error_maps_to_one_recovery`, one turn at a time (through `Case::holds`), `unaudited`. A scan of a task's entries that sums them: none found.
  - The increment: inherits. The proposed PC-14 states the rule and has no case of its own: PC-7 and PC-10 read that the `request` and the `output` entry name the call's task, run and scope, and the case named under "Held by" holds the sums for `model_call`. No case of the increment scans two tasks' entries: the first file's section on rules that no case observes. The oversize answer's fault costs the hold. A scan equals the row only where each settle applied.

### The relay and the run's requests (ER)

On #84's branch the relay's model arm is `model` over `Rule::call` and `map` in `crates/tod-kernel/src/worker/relay.rs`; a function named below with no path stands in that file or in `crates/tod-kernel/src/worker/mod.rs`. On the default branch the relay answers every `ModelCall` `Refused(Invalid)` and calls nothing. One pass relays at most one request. `MAX_FRAME_BODY_LEN` is 1,048,581 and `MAX_MODEL_BYTES` is 1,048,577.

| The outcome | The relay's reply to a `ModelCall` today | The run |
|---|---|---|
| the run's rule holds no policy | `Refused(Invalid)`, no load, no verb | goes on |
| the reload of a wait of the set fails | `Refused(Busy)`, no verb | goes on |
| `Answered`, stop other than `Refused`, output of at most 1,048,577 bytes | `Model(output)` | goes on |
| `Answered`, stop `Refused`, output fits | `Model(output)` | ends `ModelRefused` behind the accepted answer; `AnswerFailed` where `answer` fails |
| `Answered`, output over 1,048,577 bytes | `Refused(Invalid)` | goes on; with stop `Refused` ends `AnswerFailed` |
| `Faulted` with recovery `BackOff`, `Compact` or `Retry` | `Refused(Recover(recovery))`, `Turn::refused` is `None` | goes on |
| `Faulted` with recovery `Stop` (the classes `Invalid` and `Unauthorized`) | none | ends `ModelStop` |
| `OverLimit` (only under an open wait of the set) | `Refused(Quiet)` | goes on; the rule's state stays |
| `Err(LeaseLost)` or `Err(NotLeased)` | none | ends `LeaseLost` |
| `Err(TaskCancelled)` | none | ends `Cancelled` |
| `Err(Denied(_))`, of every kind | `Refused(Denied)` | goes on |
| `Err(Contended)` | `Refused(Busy)` | goes on |
| `Err(OutcomeUnknown)` or `Err(Unavailable)` | `Refused(OutcomeUnknown)` | goes on |
| `Err(WrongTask)` | `Refused(WrongTask)` | goes on |
| `Err` of `NotFound`, `TooLarge`, `Trace`, `OutOfRange` and nine more | `Refused(Invalid)` | goes on |

Each end calls the runner's `stop` once and commits nothing; the task stays `Running` under its lease, and the same `Worker` value seeks in its next pass. Under an open wait every return of the call but `OverLimit` adds its charge to the sum and starts the read-and-plan state.

- **ER-1. Each request that a poll hands over is one turn, whatever its kind and its answer, and a request numbered above `RunLimits::turns` ends the run `TurnCap` with no verb, no answer and no write.** (safety; high: the one bound on how many requests a run gets relayed)
  - Check: a relayed request has n <= turns; at n = turns + 1 the pass is `Ended(TurnCap)`, rows, submissions and model calls are equal across it, no `Answered(n)` event stands and `stop` ran once. `always`: the comparison runs on every poll.
  - Needs: a peer that asks more than `turns` requests, refused ones among them.
  - Evidence: `Worker::run` (`seq > u64::from(self.limits.turns)`, ahead of `relay::relay`); `82-the-worker-is-a-value...`; #72's P5-END; #84's branch; confidence high.
  - Held by: `turn_cap_ends_a_looping_run`, `turn_cap_ends_a_loop_on_tool_calls`, `canary_reaches_no_child` (the one case in which a model call is a counted turn at the cap), `unaudited`.
  - The increment: inherits by construction: the comparison stands ahead of the match on the request's kind. No unseen break was found. The proposed RA-12 states it and adds no case.
- **ER-2. A pass whose one reading of the store's clock has reached the run's deadline ends the run `Deadline` before a renewal, a poll or a relay; the deadline counts from the pass that started the run.** (safety; high: it stops a hanging or looping run)
  - Check: a reading >= the deadline implies `Ended(Deadline)` with `renewed == false`, the poll count and the hand-over count equal, the store equal and one stop; one ms earlier a read is relayed. `always`.
  - Needs: a peer that hangs; a peer that loops; the worker's own clock skewed either way.
  - Evidence: `Worker::advance` (its first arm), `Worker::wake` (`now + deadline_ms`); `82-the-worker-is-a-value...`; #72's OQ7 ("a call blocks a pass"); #84's branch; confidence high.
  - Held by: `deadline_ends_a_run_by_the_stores_clock`, `unaudited`.
  - The increment: inherits by construction, with the rule's limit: the deadline is judged before every poll, so a verb call in flight is not cut and no renewal is made inside it (#72 lists "a model call that outlives a third of the lease term" as observed by no case). No unseen break was found. See the proposed RA-12.
- **ER-3. While a wait that this run stored is `Open` with the lease's task, a model call whose quote is above the wait budget less the charged sum, and every model call under a zero budget that passes the kernel's own checks, is replied `Refused(Quiet)` with nothing reserved, written or sent, and the rule's state stays as it was.** (safety; high: it bounds model spend under an open wait, the first half of #72's P5-QUIET)
  - Check: a reply `Refused(Quiet)` implies `Turn::refused == None`, equal rows, blob puts, model calls, sends and submissions across the pass, and an effect behind it is admitted where the run was not already in read and plan. `always`.
  - Needs: a wait of the set stored `Open`; a budget of zero, or a rest below the quote; a model whose quote is zero.
  - Evidence: `Rule::call`; `Kernel::turn` (`limit.is_none_or(|limit| hold > limit)`, ahead of the mint and the reserve); `84-the-wait-rule...`; `84-a-zero-wait-budget...`; #84's branch; confidence high.
  - Held by: `wait_budget_reads_and_plans_only`, legs `zero_budget`, `free_model`, `budgeted` and `summed`, `unaudited`.
  - The increment: must inherit (R7, D9). At risk: the provider arm calls its verb with the largest limit, or outside `Rule::call`; every existing leg asks `ModelCall`. Held by the proposed RA-7 and its added row: with a wait open and a wait budget of 400,000, two calls of 100 bytes read `Model` and `Refused(Quiet)`, and one was forwarded.
- **ER-4. Under an open wait and a zero budget the relay makes no quiet answer of its own: the verb runs its lease, read-grant, checkpoint and history checks first, and each error is answered by `map`.** (safety, a regression target; medium: a run under a zero budget must still learn of a lost lease)
  - Check: a lost lease gives `Ended(LeaseLost)` and a revoked read gives `Refused(Denied)`, never `Refused(Quiet)`. `always`, with `sometimes`: a quiet call reached the port's `quote`.
  - Needs: a takeover or a revoked read grant while a wait of the set is open and the budget is zero.
  - Evidence: `Rule::call`; `84-a-zero-wait-budget...` ("before `599c17d` the relay answered quiet ahead of any kernel call"), which records the past defect; #84's branch; confidence high.
  - Held by: leg `free_model` of `wait_budget_reads_and_plans_only`, which asserts that the quote was reached, `unaudited`. A lost lease or a revoked read under a zero budget: none found.
  - The increment: must inherit. From PR3 on the pause read stands ahead of the quote, so a paused store under a zero budget answers by the pause and not quiet. At risk: a quiet short cut in the new arm. Held by the zero row of the proposed RA-7, whose added assertion reads that the quote was asked once: a quiet answer made ahead of the kernel asks no quote.
- **ER-5. Every return of a model call under an open wait of the set, other than `OverLimit`, adds the call's charge to a sum that never falls in the run and starts the read-and-plan state. In that state an effect request, a tool call, a question and a step with an effect are replied `Refused(Quiet)` with no verb, until a reload finds no wait of the set `Open`. A second wait adds no budget, and a failed reload replies `Refused(Busy)` with nothing called.** (safety; high: no effect is planned on budgeted spend, the second half of P5-QUIET)
  - Check: the charged sum is at most a positive budget; between the first such return and the first reload with no open wait, no `request_effect`, `run_tool`, `ask_person` or effect-bearing `commit_own_step` runs. `always`.
  - Needs: a fault that charges its hold (`Server`); a sent call whose output write fails; a cap refusal; a second wait; a failed `get` of a wait.
  - Evidence: `Rule::call`, `Rule::admit`, `Rule::reload`; `84-the-wait-rule...`; #84's branch; confidence high.
  - Held by: `wait_budget_reads_and_plans_only`, legs `budgeted`, `summed`, `faulted`, `errored`, `denied`, `failed_reload`, `uncounted` and `read_joins_nothing`; `an_absent_wait_before_a_refused_one_stays_joined`, `a_commit_that_lost_its_answer_leaves_its_wait_joined`, `a_run_reads_its_own_job_while_it_reads_and_plans`; `unaudited`.
  - The increment: must inherit: a provider call's charge joins the same sum, and its errors start the state. From PR3 on a `Paused` refusal under an open wait starts read and plan with a charge of zero, as `Denied(Budget)` does in leg `denied`. `Rule::admit` lists every request variant with no wildcard, so the new variant must be placed. At risk: the new arm keeps a sum of its own, or drops the twin's charge. RA-7's added row holds that the first call's charge of 228,000 joins the sum, since the second call reads `Refused(Quiet)` against the rest of 172,000, and, by an effect asked behind the two calls, the read-and-plan state. A faulted call's charge in the sum and a second served call's charge have no row: the first file's section on rules that no case observes.
- **ER-6. A run uses the policy and the wait budget that its worker held in the pass that prepared it, whatever `with_model` sets later, and a run whose rule holds no policy is replied `Refused(Invalid)` to every model call with no load and no verb.** (safety; medium: one instruction prefix and one wait budget a run)
  - Check: each sent call names the model, the instruction version, the text and the output limit of the wake's policy; under no policy `calls()` stays equal. `always`.
  - Needs: `with_model` called between the waking pass and the start, and between two calls of a running run; a worker built without `with_model`.
  - Evidence: `Worker::prepare` (`relay::Rule::new(run_id, self.model.clone())`); `model` (its first statement); `84-the-waking-pass-mints-a-run-id...`; #84's branch; confidence high.
  - Held by: `a_run_keeps_the_policy_and_budget_of_its_wake`, `a_run_keeps_its_charged_sum_across_a_replacement`, `stale_session_changes_nothing_after_a_takeover`, `unaudited`.
  - The increment: changes: the pair becomes one of two kinds, and the other kind's request takes the answer of the no-policy path. At risk: a `with_provider` call inside a run changes the kind that the running run is served by (the existing cases replace a model policy by a model policy alone); the other kind's request reloads the wait set or reaches a verb. Held by the proposed RA-9 for the other kind's request. A `ProviderCall` under a worker with no policy has no row: the first file's section on rules that no case observes.
- **ER-7. A faulted model call whose recovery is back off, compact or retry is replied `Refused(Recover(recovery))` and the run goes on; one whose recovery is stop gets no reply and ends the run `ModelStop` with one stop and the task left `Running` under its lease.** (safety, a protocol contract; high: the reply tells a run whether and how to call again)
  - Check: a recovery other than stop implies the reply `Refused(Recover(r))`, a `Relayed` pass and `refused == None`. Stop implies no `Answered` event for the request, `Ended(ModelStop)`, and the task's holder, token and expiry equal. No reply is `Refused(Recover(Stop))`. `always`.
  - Needs: each of the port's seven classes, through the relay.
  - Evidence: `model` (its two `Faulted` arms); `ModelFault::recovery`; `84-a-run-s-values-gain-presence-and-recover...`; #84's branch; confidence high.
  - Held by: through the relay, `Throttled` and `Server` (`lost_outputs_leg`, `fault_run`, `canary_reaches_no_child`) and `Unauthorized` (`model_stop_leg`, which arms that class alone); `unaudited`. `Overloaded`, `TooLong`, `Unknown` and `Invalid` through the relay: none found; `provider_error_maps_to_one_recovery` holds each class at the verb.
  - The increment: inherits for six classes and changes one (`Invalid` under the provider verb). At risk: under `ModelCall` the class `Invalid` must still end the run; the relay cannot tell the two stop classes apart today, and once a twin returns the class a shared function can change `ModelCall` with no case red. Held by RA-5's added row: a `ModelCall` whose call faults `Invalid` ends the run `ModelStop` with no reply. `Recover(Stop)` is a legal wire value (pinned as `[7, 3]`) that the relay never sends. A host-caused `Invalid` (a spent id) takes the same road under the provider arm as one caused by the body.
- **ER-8. A model answer whose stop reason is `Refused` is replied as `Model(output)`, and once the runner accepts that reply the run ends `ModelRefused`; where the runner's `answer` fails the run ends `AnswerFailed`, and no verb runs again.** (safety; medium: the run reads the refusal's bytes once)
  - Check: a refused answer that fits implies that the `Answered` event precedes `Stopped`, the reply's bytes equal the stored output, and the end is `ModelRefused`, or `AnswerFailed` with no `Answered` event where `answer` failed. `always`.
  - Needs: an answer shaped as refused; a failed `answer` call.
  - Evidence: `model` (`*then = Some(..)`); `Worker::run` (the order of `answer` and `then`); `84-a-refused-model-answer...`; #84's branch; confidence high.
  - Held by: `model_refused_leg`, with and without a failed `answer`, `unaudited`.
  - The increment: inherits. At risk: the provider arm sets no end, so a refused answer leaves the run going. Held by the proposed RA-3.
  - Open: what marks a provider-shaped answer as refused is the new verb's matter.
- **ER-9. `map` sorts every `KernelError` with no wildcard arm: `LeaseLost` and `NotLeased` end `LeaseLost`; `TaskCancelled` ends `Cancelled`; `Denied(_)` is `Denied`; `Contended` is `Busy`, or `OutcomeUnknown` behind a dispatch; `OutcomeUnknown` and `Unavailable` are `OutcomeUnknown`, and `Unavailable` ends `Unsettled` for a parking or finishing step; `WrongTask` is `WrongTask`; thirteen named variants are `Invalid`.** (safety; high: every error of a relayed verb reaches the run as one tag or one end)
  - Check: the reply or the end is the arm's, and `Turn::refused == Some(error)`. `always`; `always-or-unreached` for a variant that no relayed verb returns today.
  - Needs: each error variant, returned by a relayed verb.
  - Evidence: `map` (equal text on the two branches); `82-the-worker-is-a-value...`; D2 of #209; #84's branch; confidence high.
  - Held by: the lint that denies a wildcard arm in `map`; single arms in `cancel_and_lost_lease_stop_the_peer` and five more cases of `acceptance_p5_loop.rs`, `wait_budget_reads_and_plans_only`, `lost_outputs_leg`, `revoked_read_leg` and the `model_authority_*` cases; `unaudited`. A text search meets 15 of 21 variants (13 as replies, 2 as ends) and no relayed `NotBuilt`, `Unproven`, `LeaseHeld`, `SourceUnreadable`, `NotCorrelated` or `PayloadMissing`. A table test of `map`: none found.
  - The increment: inherits, and PR3 sets one arm: `Paused` reads `Denied`. At risk: the lint forces an arm and not its value, so `Paused` in the `Invalid` group compiles and passes every existing case. The wired world's bare driver fixture holds a copy of `map`, `refusal` in `crates/tod-runner-child/tests/support/world.rs`, which ends in `_ => RunRefusal::Invalid`, so a new error reads `Invalid` there while `map` says `Denied`, and `wrapped_peer_matches_bare_peer` stays green while no compared run meets the error. Held by the proposed PS-10.
- **ER-10. The relay replies `Model(output)` only for an output of at most `MAX_FRAME_BODY_LEN - 4` bytes (1,048,577), and replies `Refused(Invalid)` for a longer one, with the whole output stored and the hold settled at the answer's cost.** (safety, a resource boundary; high: a reply over the bound ends a child's run as `Broken`)
  - Check: each `RunReply` handed to `answer` encodes to at most `MAX_FRAME_BODY_LEN` bytes; an output at the bound is replied `Model`; one byte more is replied `Refused(Invalid)` in a `Relayed` pass; a refused answer one byte over ends `AnswerFailed`. `always`.
  - Needs: an answer of exactly the bound and of one byte more, each with a stop reason of `End` and of `Refused`.
  - Evidence: `model` (`MAX_MODEL_BYTES`, `fits`, and its compile-time assertion `MAX_MODEL_BYTES >= 1 << 14 && MAX_MODEL_BYTES < 1 << 21`); `84-a-refused-model-answer...`; #84's branch; confidence high.
  - Held by: `model_authority_reply_fits_encoded_frame`, `model_refused_answer_past_the_frame_ends_answer_failed`, `the_bound_is_legal_and_one_over_it_is_refused`, `unaudited`.
  - The increment: changes for the new arm: `provider_call` stores an answer over 1,048,577 bytes as the fault `Unknown`, so the provider arm differs from the model arm here in the verb and not in the arm. The two bounds agree only because both are `MAX_FRAME_BODY_LEN - 4`. At risk: the verb's bound written as a number of its own and later out of step with the frame; the existing cases ask `ModelCall`. Held by the proposed PC-12 with its added row (an answer of exactly 1,048,577 bytes is answered and stored) and RA-14.
- **ER-11. Where the verb returns an error behind a sent call (a lost lease, a revoked read, a moved placement, a second conflict), the relay answers by `map` and no byte of the answer reaches the run; the call was sent once, its output stands once and its hold is settled.** (safety, a security boundary; high: authority is checked when the answer is released)
  - Check: an `Err` from the verb implies that the reply is not `Model(_)`, `calls().len()` grew by one, one output entry stands and no hold stands. `always`.
  - Needs: a takeover or a scope edit planted in the stand-in's call hook or at a named commit.
  - Evidence: `Turn::admit_reply`, `Turn::holds` in the model module; `model` (its arm `Err(error)`); `84-model-handoffs-check...`; #84's branch; confidence high.
  - Held by: the eight cases `model_authority_*`, `unaudited`.
  - The increment: inherits by calling the same guard (D8). At risk: a twin that returns the answer's bytes beside the error, with an arm that reads the bytes first. Held by the proposed RA-10.
- **ER-12. Each request, reply and refusal variant keeps its number and its bytes, a new variant stands last in its enum, and the tests name each variant's number in a match with one arm a variant.** (safety, version compatibility; medium: a moved number makes a peer of another build read a wrong request)
  - Check: the encoding of one value of each variant opens with the variant's number and decodes to the value. On #84's branch `variant_count` is 10 for `RunRequest`, 11 for `RunReply` and 8 for `RunRefusal`, and the lists hold 10 requests, 10 replies and 11 refusals (9, 8 and 7 on the default branch). `Refused(Invalid)` is `[8, 6]`. `always`.
  - Needs: none at run time; a build with a variant inserted ahead of the last.
  - Evidence: the module text of `crates/tod-core/src/run.rs` ("a later variant stands at the end of its enum"); `84-a-run-s-values-gain-presence-and-recover...`; #84's branch; confidence high.
  - Held by: `every_request_reply_and_refusal_round_trips`, `row_keys_decode_to_themselves_and_stand_last`, `recover_decodes_to_itself_and_stands_last`, `presence_decodes_to_itself_and_keeps_its_number`, `the_wire_bytes_stay_pinned`, `unaudited`.
  - The increment: inherits. Two assertions turn red by design under PR2 and are named as changed: the list length 10 in `every_request_reply_and_refusal_round_trips`, and `variant_count::<RunRequest>() == 10` with its text "RowKeys stands last among the requests" in `row_keys_decode_to_themselves_and_stand_last`. The count becomes 11 and `ProviderCall` is pinned as number 10 and last (the proposed RA-1); it is number 10 only on a base that holds #84's `RowKeys`. No unseen break: a wrong place fails one of the two cases.
- **ER-13. A frame's body is at most `MAX_FRAME_BODY_LEN` bytes in both directions: the host judges a request's length from the five header bytes before it reads or allocates a body, and refuses a reply past the bound before a byte reaches the writer. A request fault ends the run `Broken` with no verb executed for that frame; a refused reply ends the run with the verb's commit standing.** (safety, a resource boundary; high: #72's P5-WIRE)
  - Check: a length over the bound gives `Fault::Length` with five bytes consumed; a reply over it gives `Fault::Encode` with the buffer within one frame; `ModelCall([7])` is `[1,3,0,0,0,7,1,7]`. `always`, with `sometimes`: a request of exactly the bound decodes.
  - Needs: a peer that writes a length one over; a reply one over; a request of exactly the bound.
  - Evidence: `read_body`, `Capped` in `crates/tod-runner-child/src/wire.rs`; `answer` and `read` in `crates/tod-runner-child/src/pump.rs`; `83-the-child-process-runner-s-frame...`; #84's branch; confidence high.
  - Held by: `the_bound_is_legal_and_one_over_it_is_refused`, `a_capped_frame_refuses_a_byte_past_the_bound_within_its_bound`, `a_model_call_frame_has_its_pinned_bytes`, `a_frame_read_in_pieces_with_interruptions_decodes`, `unaudited`. Over a real child, `frame_header_is_judged_before_the_body` was found by search and not read in full.
  - The increment: inherits. `ProviderCall(Vec<u8>)` under number 10 has the envelope of `ModelCall` (one byte of number, three of length at the bound), so the largest body a run can send is 1,048,577 bytes. At risk: the bound request of the existing case is a `ModelCall`, and no check pins the new variant's envelope until a case does. Held by the two frame legs of the proposed RA-13.

### The store's pause as verbs read it today (ES)

The store's row is the `Scope` at `Key::Scope(ScopeId::STORE)`: it is absent until the first pause, the operator's `pause` and `resume` alone write it (`set_paused` in `crates/tod/src/operator.rs`), and each write moves its version. Its readers are a `bind` that would create a task, the dispatch mark, `publish_denial` and `status`; `model_call` and `run_tool` call neither `load_store_scope` nor `judged_chain` on either branch, and the gate, ledger and router modules are equal on the two branches.

- **ES-1. `load_store_scope` answers `None` for an absent row, the row with its version otherwise, and `Unavailable` for a failed `get` and for a row whose fields other than `created_at` and `paused_at` differ from `Scope::store`'s; `bind` and the mark return that `Unavailable` with nothing written, drawn or sent.** (safety; high: a store whose pause cannot be read must not act)
  - Check: a failed or misshapen row implies the answer `Unavailable`, the store equal, no commit tried, no entropy draw and no destination call. `always`.
  - Needs: a failed `get` of `Key::Scope(STORE)`, of each port error kind; a row at the key in another shape, with and without a pause time.
  - Evidence: `load_store_scope`, `is_canonical_store` in `crates/tod-kernel/src/gate/mod.rs`; `70-the-store-s-own-scope...`; the default branch; confidence high.
  - Held by: `bind_propagates_pause_read_failure_before_minting`, `dispatch_propagates_pause_read_failure_before_mark_or_lookup` (the failed `get`); `paused_chain_binds_no_new_task`, `denial_names_the_rule_and_what_is_allowed` (another shape); `unaudited`.
  - The increment: relies on it and must keep it for three more readers (D7). At risk: a new reader that turns the loader's error into "not paused" and serves the call. Held by the proposed PS-5. Through the relay this `Unavailable` reads `Refused(OutcomeUnknown)` by `map`'s arm; the tag overstates there, since nothing was sent or reserved.
- **ES-2. A commit that rests on the store's row checks it by `expect_of`, at the version read or as `Absent` where the read found no row, so the first pause ever written and a pause behind a resume each fail a commit that was planned before them.** (safety, concurrency; high: the first pause of a store must win its race)
  - Check: a pause committed between a reading verb's read and its commit implies that the commit is refused with `Conflict(Key::Scope(STORE))` and nothing of that verb's plan is stored. `always`.
  - Needs: a store never paused (the row absent) with a pause planted ahead of the commit; a store paused and resumed (the row present with no time) with a pause planted there.
  - Evidence: `expect_of` in `crates/tod-kernel/src/gate/mod.rs`, called by `mark` in `crates/tod-kernel/src/ledger/mod.rs` and by `bind_event` in `crates/tod-kernel/src/router/mod.rs`; `70-bind-and-the-dispatch-mark...`; the default branch; confidence high.
  - Held by: `pause_racing_a_bind_wins`, `pause_racing_a_mark_wins` (the ways `FirstPause` and `AfterResume`), `unaudited`.
  - The increment: relies on the pattern for two commits: the model path's one request commit, which `model_call`, its charged twin and `provider_call` share, and `run_tool`'s commit that stores the wait. At risk: a check written as `Expect::Version` alone, with no check where the row is absent, guards nothing on a store never paused, which is the state of every test world that calls no `pause`. Held by the proposed PS-4, PS-6 and PS-8.
- **ES-3. An attempt of `bind` that would create a task and reads a paused chain leaves the event `Pending` and unbound, draws nothing and writes nothing, and a pause that lands between its reads and its commit fails that commit.** (safety; medium for the increment, which leaves it as it is)
  - Check: a pause at the read implies `Ok(None)`, equal draws, equal commit attempts and no task row. `always`.
  - Needs: a pause on the store, the root, an ancestor or the leaf; a pause that races the commit.
  - Evidence: `bind_event` in `crates/tod-kernel/src/router/mod.rs`; `70-bind-and-the-dispatch-mark...`; the default branch; confidence high.
  - Held by: `paused_chain_binds_no_new_task`, `pause_racing_a_bind_wins`, the three take-in cases of `acceptance_p5_loop.rs`, `unaudited`.
  - The increment: untouched; it is the pattern that PR3's cases copy. No break from the increment.
- **ES-4. A dispatch mark that reads a paused chain answers `Denied(Publish)` before any lookup, commit or destination call. A pause that fails a first send's commit is read by the next plan and denied; a send again whose commit a pause fails answers `Contended` behind its one lookup; a mark that committed before the pause makes its one delivery.** (safety; high: a paused store sends no new effect)
  - Check: an answer `Denied(Publish)` implies that the operation's row and the destination's log are equal. `always`, with `sometimes`: a mark that committed before a pause delivered.
  - Needs: a pause ahead of the mark; a pause planted ahead of the mark's commit, for a first send and a send again; a pause inside `deliver`.
  - Evidence: `mark` and `denied` in `crates/tod-kernel/src/ledger/mod.rs`; `admission` in the gate module, which takes a paused chain as `None`; the default branch; confidence high.
  - Held by: `pause_racing_a_mark_wins`, `paused_chain_sends_nothing_and_resumes`, `paused_store_takes_in_as_before`, `chain_depth_limits_hold`, `denial_names_the_rule_and_what_is_allowed`, `unaudited`.
  - The increment: untouched in the kernel. It is the precedent for two statements of PR3: a request sent before the pause runs on (the proposed PS-9), and the tag, since a paused mark already reaches a run as `Refused(Denied)` by `map`'s arm `Denied(_)`.
- **ES-5. `judged_chain` reads a chain as paused where the store's row holds a time or a scope of a resolved chain holds one; on a chain the walk cannot resolve, the store's pause alone counts, and the walk stops at the store's id before it loads that row.** (safety; medium: the increment must neither widen nor narrow which pause refuses)
  - Check: `paused` equals (the store's row holds a time) or (the chain resolved and one of its scopes holds a time). `always`.
  - Needs: a time on the task's own scope, an ancestor or the root; an unresolved chain with a time on a loaded scope; a root whose parent is the store's id.
  - Evidence: `judged_chain`, `scope_chain` in `crates/tod-kernel/src/gate/mod.rs`; the default branch; confidence high.
  - Held by: `paused_chain_binds_no_new_task`, `denial_names_the_rule_and_what_is_allowed`; the debug assertion of `publish_denial`, `debug_assert_eq!(paused.is_some(), judged.paused, ..)`; `unaudited`.
  - The increment: does not take this reading: its three verbs honor the store's pause alone (D7; #209: "A pause on a scope of the task's own chain refuses no claim."). After the increment a chain scope's pause stops a creating `bind` and the mark, and stops no claim, model call, provider call or tool call. At risk: a new reader built on `judged_chain`; no existing case serves a model or tool call under a chain scope's pause. Held by the proposed PS-3.
  - Open: no command of the binary writes a pause time on a chain scope: `set_paused` writes the store's row alone, and only test worlds put one. OQ10 holds the wider reading.
- **ES-6. Outside a creating `bind`, the dispatch mark and `publish_denial`, no kernel verb reads a pause: the verbs that `a_pause_changes_no_other_verb` lists answer equally and read the store's row 0 times with and without a pause, a reservation and a settle read none, and a run's model and tool calls go on under a pause.** (safety; high: PR3 changes it)
  - Check: for each listed verb the answer under a pause equals the answer on an open store, and the count of reads of `Key::Scope(STORE)` is 0. `always`.
  - Needs: a pause on the store's scope; a pause on the task's own scope.
  - Evidence: `70-bind-and-the-dispatch-mark...` ("No other verb reads a pause"); `82-a-pause-stops-no-worker...` ("a run's model and tool calls go on under a pause"); `186-the-denial-read-names-a-pause.md`, which narrows the sentence for the read; a search for "paus" in the model, tools, worker, spend, leases, trace and tasks modules finds nothing; both branches; confidence high.
  - Held by: `a_pause_changes_no_other_verb` (it calls `next_work`, `claim`, `renew`, `intake`, `bind`, `register_wait`, `request_effect`, `commit_step`, `read`, `record_trace`, `wake_context`, `settle_wait`, `reconcile_task` and `cancel_task`, and no `model_call`, `run_tool`, `ask_person` or `reserve_spend`); `over_cap_is_refused_and_puts_no_hold` ("a settle reads no pause", "a reservation of another scope reads no pause"); `unaudited`. `model_call` and `run_tool` under a pause: none found.
  - The increment: changes it for `model_call`, `provider_call` and `run_tool`, behind the change that #215 makes for `claim`. No existing case turns red on PR3, and none would notice a pause read placed on three paths that must keep running: `ask_person`, the model path's settle and the release guard. A read placed on `renew`, `register_wait` or `commit_step` turns `a_pause_changes_no_other_verb` red, and one placed inside `reserve_placed` turns `over_cap_is_refused_and_puts_no_hold` red. Held by the proposed PS-9 for the settle and the guard; `ask_person` under a pause has no row.
  - Open: `ask_person` reads no pause before and after the increment, and the relay serves it through the function that `run_tool` shares (`joined`); #72's blocking condition names model and tool calls alone.
- **ES-7. The store's scope row is written by the operator's `pause` and `resume` alone, each as a put that moves its version; no kernel verb puts a `Scope`.** (safety; medium: a verb that wrote the row could set or lift a pause)
  - Check: the row at `Key::Scope(STORE)` is equal across each kernel verb's call, each field and the version. `always`.
  - Needs: a paused store under every verb that `a_pause_changes_no_other_verb` lists.
  - Evidence: `set_paused` in `crates/tod/src/operator.rs`; `70-the-store-s-own-scope...`; C2 of #72 ("No kernel verb puts a `Scope`"); the default branch; confidence high.
  - Held by: `a_pause_changes_no_other_verb` ("the paused row stands, each field and the version, as the pause wrote it"); `a_refusal_at_the_cap_alerts_once_a_scope_version` ("no refusal pauses"); `unaudited`.
  - The increment: must keep it: the three verbs read and check the row and put nothing there. Only a pause or a resume moves the version, so a failed check of the row means that one of the two happened; the rule "read it again: `Paused` where it holds a time, `Contended` otherwise" rests on this (the proposed PS-7). No unseen break was found.
- **ES-8. A run whose effect meets a paused chain at the dispatch mark is replied `Refused(Denied)` and goes on, and a worker's take-in under a paused store binds nothing; every other request of the run is served as on an open store.** (safety; medium: the relay's side of the pause has no case today)
  - Check: for a relayed `RequestEffect` under a pause: `Turn::refused == Some(Denied(Publish))`, the reply `Refused(Denied)`, a `Relayed` pass and no delivery. `always`.
  - Needs: a pause committed while a worker holds a run.
  - Evidence: `effect_request` and `map` in `crates/tod-kernel/src/worker/relay.rs`; `82-a-pause-blocks-the-dispatch-mark.md`; `82-either-worker-entry-point...`; #84's branch; confidence medium: read in the code, held by no case.
  - Held by: the take-in's half, by the three take-in cases of `acceptance_p5_loop.rs`, `unaudited`. A relayed effect under a pause: none found; #72 lists "a pause while a worker runs" as observed by no case.
  - The increment: PR3's relay assertion is the first case of a pause through the relay (the proposed PS-10). It inherits two order facts: `Rule::admit` runs ahead of the verb, so in read and plan a tool call under a pause is replied `Quiet` and not `Denied`; and a refused `run_tool` returns no id, so nothing joins the run's wait set.

## Existing checks named in this catalog

Every check in this table is `unaudited`: it was read and not run, and no mutant was tried against it. A file cell that reads "same" names the file of the row above.

| Case or suite rule | File | What it asserts |
|---|---|---|
| `conformance_calls`, rule 1 | `crates/tod-core/src/ports/model_access.rs` | two quotes of one request are equal, before and after 3 sent calls, 6 spent calls and 3 submits |
| `conformance_calls`, rule 2 | same | the first call under each of three ids is `Ok` and costs at most its quote |
| `conformance_calls`, rule 3 | same | six calls under spent ids return `Invalid`, with the same request and with the other |
| `conformance_calls`, rule 4 | same | `submit` under two ids that `call` spent and one it has not sent answers `Ok(New)` |
| `conformance`, through `submits_once` of `crates/tod-core/src/ports/runner.rs` | same | one `New` an id and `Duplicate` after; one `New` among eight threads |
| `conformance_offsets` | same | six offset shapes (four for an empty prompt), each answered within its quote |
| `the_call_suite_fails_each_flawed_adapter`, `the_submit_suite_fails_an_adapter_that_answers_new_to_a_repeat` | same | the control cases: each expects its suite to fail a flawed adapter under the rule's message |
| `each_class_has_one_name_recovery_and_charge` | same | the table of seven classes; `charge` at holds 0, 7 and `u64::MAX` |
| `the_error_keeps_its_class_and_its_detail` | same | the 1,024-byte bound of a detail and its cut |
| `the_price_reads_lengths_alone_and_bounds_the_answer` | same | quote, usage, cost, stop and served model over 3 lengths, 6 limits, 2 models and 3 seeds |
| `the_output_is_the_framed_digest` | same | the output's bytes |
| `submit_and_call_keep_separate_histories` | same | the two id sets stay apart; a `submit` leaves a fault armed |
| `a_hook_finds_its_call_spent_and_arms_the_next_call` | same | inside the hook the id is spent and a repeat is `Invalid` |
| `a_shape_changes_the_next_answer_and_waits_behind_a_fault`, `a_shaped_cached_count_within_the_input_stands_as_scripted` | same | a fault and a shape armed together act in order; a shaped cached count is held to the input |
| `a_fresh_call_from_the_hook_is_sent_and_runs_the_hook_again`, `a_replaced_hook_drops_with_the_lock_released` | same | a nested call logs behind the outer call; a replaced hook drops outside the lock |
| `the_stand_in_answers_and_logs_any_offsets` | same | exact `Sent` values for any offsets |
| the lint that denies a wildcard arm on `ModelFault::recovery`, `charge` and `as_str` | same | a wildcard arm fails the gate's clippy run |
| `conformance::model_access::in_memory` | `crates/tod-core/tests/conformance.rs` | the suites on the stand-in; the log of six `Sent` values; each class scripted; equal seeds; the hook |
| `in_memory_answers_offsets_out_of_shape_within_the_quote` | same | the offsets suite over a 15-byte prompt; the log's six shapes |
| `workers_share_the_model_stand_in` | `crates/tod-core/src/ports/wiring.rs` | one seed, one log and one spent set across two workers |
| `conformance` of the blob store port | `crates/tod-core/src/ports/blob_store.rs` | equal bytes give one hash in a compartment and none in another |
| `rebuild_joins_the_parts_and_checks_length_and_hash` | `crates/tod-core/src/trace.rs` | four parts joined; the length is checked before the hash |
| `the_known_answers_hold` | `crates/tod-core/tests/run_entry_id.rs` | seven known answers of `run_entry_id` |
| `every_request_reply_and_refusal_round_trips` | `crates/tod-core/src/run.rs` | each listed value decodes to itself and opens with its variant's number; the list lengths |
| `row_keys_decode_to_themselves_and_stand_last`, `recover_decodes_to_itself_and_stands_last`, `presence_decodes_to_itself_and_keeps_its_number` | same | `variant_count` is 10, 11 and 8; the pinned bytes of `RowKeys`, `Recover` and `Presence` |
| `the_wire_bytes_stay_pinned` | same | pinned bytes, `Refused(Invalid)` as `[8, 6]` among them |
| the module `prompt_rebuilt_exactly` | `crates/tod/tests/acceptance.rs` | mixed parts rebuild to the composed bytes; "no put holds a whole prompt" |
| `the_rebuild_checks_the_manifest_and_each_part_against_its_hash` | `crates/tod-kernel/src/trace/mod.rs` | recording refuses a changed part before any write; a rebuild refuses a changed manifest or part |
| `a_part_is_read_in_the_requests_compartment_alone`, `a_manifest_past_its_bound_is_refused_before_any_read` | same | a part of another compartment is refused; a manifest past its bound is refused before any read |
| `a_request_of_no_parts_records_and_rebuilds_empty` | same | a manifest of no part is recorded and rebuilds to no bytes and no offsets |
| the observer's `judge`, `judge_reserve`, `judge_settle` | `crates/tod-kernel/tests/support/p5.rs` | on every applied commit of a watched handle: a reservation's sum is at most the cap, and a settle's charge at most its hold |
| `cap_holds_with_holds_in_flight_on_two_workers` | `crates/tod-kernel/tests/acceptance_p5_cap.rs` | a request that fits only without another worker's hold is `Denied(Budget)` |
| `over_cap_is_refused_and_puts_no_hold` | same | an over-cap refusal adds its note alone; a dead worker's hold counts; a reservation and a settle read no pause |
| `a_refusal_at_the_cap_alerts_once_a_scope_version` | same | one alert a scope version; "no refusal pauses" |
| `racing_reserves_are_ordered_by_the_row`, `settle_charges_the_answer_and_an_unknown_outcome_in_full`, `a_lowered_cap_racing_a_reserve_wins`, `a_reservation_leaves_a_store_version_for_each_hold` | same | the reservation and the settle, through `reserve_spend` and `settle_spend` alone |
| `model_call_is_charged_to_its_task`, with `Case::holds` | `crates/tod-kernel/tests/acceptance_p5_model.rs` | refusals ahead of the hold write nothing; inside the call the rebuild equals the sent bytes and one hold stands at the quote; the guards of the input and request commits |
| `model_call_survives_a_kill_at_each_commit` | same | the kill table for k in 1..=6 and the successor; a lost reply of the settle; planted siblings |
| `context_rebuild_keeps_prompt_cache` | same | each turn sends once, rebuilds to the sent bytes and starts with the request before |
| `provider_error_maps_to_one_recovery` | same | each class gives one `Faulted { recovery, charge }` and one `fault` entry; failed port calls settle at nothing |
| `over_cap_model_call_sends_nothing` | same | `Denied(Budget)`, the one alert note, `calls()` unchanged |
| `canary_stands_in_no_stored_byte` | same | a canary in a fault's detail stands in no stored or sent byte |
| `a_continuation_keeps_the_last_recorded_request_as_its_prefix`, `a_position_holds_an_output_or_a_fault` | same | another instruction text, and an output beside a fault or a late output, are `Contended` with `calls()` unchanged |
| `a_turn_writes_one_terminal_entry_at_most` | same | a terminal write that meets a planted id settles and returns the refused kind |
| `a_renewal_inside_a_turn_is_planned_again` | same | a renewal before commit 2 or 3: that commit is made again once, with one id |
| `a_lease_lost_ahead_of_the_send_is_answered_as_lost` | same | a takeover or a cancel before commit 2 or 3: `calls()` unchanged, the hold settled at nothing |
| `a_scope_chain_past_the_input_commit_is_refused_ahead_of_the_quote` | same | a chain of 56 scopes is served and one of 57 answers `TooLarge` |
| the eight cases `model_authority_*` (`model_authority_takeover_before_send`, `model_authority_changes_during_call`, `model_authority_budget_edit_preserves_reply_grant`, `model_authority_placement_moved_during_call_withholds_the_answer`, `model_authority_second_release_conflict_is_an_unknown_outcome`, `model_authority_revoked_at_final_observation`, `model_authority_checks_whole_scope_chain`, `model_authority_follows_a_parent_scope_alone`), with their shared function `one_call_stands` | `crates/tod-kernel/tests/acceptance_p5_takeover.rs` | through the relay: what a takeover, a revocation, a budget edit, a moved placement and a second conflict answer; one call, one output, the hold settled |
| `model_authority_reply_fits_encoded_frame`, `model_refused_answer_past_the_frame_ends_answer_failed` | same | an output at the frame's bound is replied `Model`; one byte more is `Refused(Invalid)`, or `AnswerFailed` for a refused answer |
| `turn_cap_ends_a_loop_on_tool_calls`, with its legs `model_stop_leg`, `model_refused_leg`, `lost_outputs_leg` and `revoked_read_leg` | same | the turn cap over `RunTool`; `Unauthorized` ends `ModelStop`; a refused answer; 64 `Throttled` faults replied `Recover(BackOff)`; `Denied(Read)` replied `Denied` |
| `stale_session_changes_nothing_after_a_takeover` | same | a worker with no policy replies `Refused(Invalid)` to a `ModelCall`, with no call sent |
| `takeover_leg`, the leg of that case for one verb | same | a claim planted ahead of the verb's lease check ends the stale run `LeaseLost` with no reply: nothing written, put, submitted, provisioned or sent, and one stop |
| `wait_budget_reads_and_plans_only`, with its legs `zero_budget`, `free_model`, `budgeted`, `summed`, `faulted`, `errored`, `denied`, `failed_reload`, `uncounted` and `read_joins_nothing` and its function `fault_run` | `crates/tod-kernel/tests/acceptance_p5_wait.rs` | the wait rule over four routes: a quiet reply touches nothing; every charged return joins the sum and starts read and plan |
| `a_run_keeps_the_policy_and_budget_of_its_wake`, `a_run_keeps_its_charged_sum_across_a_replacement` | same | a `with_model` replacement changes no call of a running run |
| `an_absent_wait_before_a_refused_one_stays_joined`, `a_commit_that_lost_its_answer_leaves_its_wait_joined`, `a_run_reads_its_own_job_while_it_reads_and_plans` | same | what joins the run's wait set |
| `turn_cap_ends_a_looping_run` | `crates/tod-kernel/tests/acceptance_p5_loop.rs` | request `turns + 1` ends `TurnCap` with no answer tried and the store equal |
| `deadline_ends_a_run_by_the_stores_clock` | same | at `started + deadline` the pass ends `Deadline` unrenewed, with no poll and one stop |
| `lease_is_renewed_by_the_stores_clock` | same | a pass renews the lease once the store's clock stands 10,000 ms past the grant or the last renewal, whatever the worker's own clock; the token stands and the expiry is the store's time plus the term |
| `cancel_and_lost_lease_stop_the_peer`, `unavailable_final_step_ends_the_run_unsettled`, `effect_contended_after_its_intent_answers_outcome_unknown`, `effect_contended_before_its_intent_answers_busy`, `relay_answers_a_refused_step_and_goes_on`, `settled_end_stands_when_its_answer_fails` | same | single arms of `map` and the ends `Cancelled`, `LeaseLost`, `Unsettled` and `AnswerFailed` |
| `take_in_binds_and_settles_what_was_left_pending`, `take_in_rereads_a_source_whose_pages_stay_full`, `take_in_scan_keeps_its_cursor_for_its_counted_pages` | same | the take-in binds nothing under a paused store and binds behind the resume |
| `refusal_legs` | `crates/tod-kernel/tests/acceptance_p5_tools.rs` | rows 1 and 2 of `run_tool`, and row 6: each refusal writes nothing, submits nothing and provisions nothing |
| `commit_legs` | same | row 7 of `run_tool`: a kill and a takeover before the commit leave no job, and a conflict plans the commit again |
| `no_verb_puts_a_scope`, with `Sweep::run`, `VERB_PUTS` and `assert_put_kinds` | `crates/tod-kernel/tests/acceptance_p6.rs` | each listed verb puts its listed kinds; a refusal writes nothing, save `"model_call"` under `Denied(Budget)` |
| `a_funded_model_turn_puts_no_scope` | same | a funded turn commits `[Spend]`, three `[TraceEntry]`, `[Spend]` and `[]` |
| `renewal_keeps_token_and_moves_expiry` | `crates/tod-kernel/tests/acceptance_p3.rs` | a current token renews past the expiry; a rival's claim raises the token |
| `paused_chain_binds_no_new_task` | `crates/tod-kernel/tests/acceptance_p8_alerts.rs` | a pause on the store, the root, an ancestor or the leaf: no task, no draw, no commit |
| `bind_propagates_pause_read_failure_before_minting`, `dispatch_propagates_pause_read_failure_before_mark_or_lookup` | same | a failed `get` of the store's row or of a chain row answers `Unavailable` |
| `pause_racing_a_bind_wins`, `pause_racing_a_mark_wins` | same | a pause planted ahead of the commit fails it with `Conflict`; the first pause and a pause after a resume are among the ways |
| `paused_chain_sends_nothing_and_resumes`, `paused_store_takes_in_as_before`, `chain_depth_limits_hold` | same | sends under a pause and behind the resume; the mark's commit at 63 and at 64 entries |
| `a_pause_changes_no_other_verb` | same | fourteen verbs answer equally and read the store's row 0 times, with and without a pause |
| `denial_names_the_rule_and_what_is_allowed` | `crates/tod-kernel/tests/acceptance_p6_denial.rs` | `publish_denial` names the paused scope; a misshapen row or a failed `get` answers `Unavailable` |
| `paused_row`, a row function of that case | same | the denial read names the store's scope ahead of a paused chain scope; its rows "the store's row in another shape" and "a failed get of the store's scope" answer `Unavailable` |
| the debug assertion of `publish_denial` | `crates/tod-kernel/src/gate/mod.rs` | in debug builds the read's paused scope and `judged_chain`'s flag agree |
| the lint that denies a wildcard arm in `map` | `crates/tod-kernel/src/worker/relay.rs` | a wildcard arm fails the gate's clippy run; a missing arm fails the build |
| `the_bound_is_legal_and_one_over_it_is_refused` | `crates/tod-runner-child/src/wire.rs` | a body at the bound encodes and decodes; one byte over is `Fault::Encode`, and a header length one over is `Fault::Length` |
| `a_capped_frame_refuses_a_byte_past_the_bound_within_its_bound`, `a_model_call_frame_has_its_pinned_bytes`, `a_frame_read_in_pieces_with_interruptions_decodes` | same | the encoder's buffer stays within one frame; the pinned bytes of `ModelCall([7])`; a cut frame is a fault |
| `frame_header_is_judged_before_the_body` | `crates/tod-runner-child/tests/acceptance.rs` | the header's judgment over a real child (found by search, not read in full) |
| `canary_reaches_no_child` | `crates/tod-runner-child/tests/acceptance_wired.rs` | over a child process with `turns: 3`: request 4 ends `TurnCap`; a `Throttled` model call is replied `Recover` |
| `wake_context_at_the_frame_bound_crosses_a_child_frame` | same | over a child process: a wake context that fills a frame to its bound is relayed and read whole in one frame; one byte more is refused behind the verb's answer, and the run finishes |
| `wrapped_peer_matches_bare_peer` | same | the outcomes of a bare and a wrapped peer are equal |

## Decision files cited

The files stand under `docs/decisions/`. A file's number is the issue number of the ticket that made the decision, so one number holds several files. By `docs/decisions/README.md` a later change to a recorded decision adds a new file that names the file it replaces and says why. The files `84-*` stand on #84's branch alone.

| File | Subject | Records that cite it |
|---|---|---|
| `5-a-port-s-suite-asserts-what-the-port-s-own-methods-can-set-u.md` | what a port's suite can set up and assert | EP-7 |
| `5-the-kill-is-a-crash-at-a-commit-boundary.md` | the in-memory store's kill control | EM-11 |
| `39-a-model-request-is-a-trace-entry-whose-payload-is-a-manifest.md` | the manifest of a model request | EM-13, EM-15 |
| `70-bind-and-the-dispatch-mark-honor-the-store-s-pause.md` | which verbs read a pause | ES-2, ES-3, ES-6 |
| `70-the-store-s-own-scope-is-the-last-scope-id.md` | the store's own scope row | ES-1, ES-7 |
| `76-a-submit-port-s-acceptance-history-is-one-adapter-value-s.md` | the history of `submit` | EP-6 |
| `78-the-model-access-port-quotes-and-calls-with-seven-fault-clas.md` | `quote`, `call`, the seven classes, the stand-in | EP-1, EP-2, EP-10, EP-11, EP-12, EP-15, EP-17 |
| the six files `79-*.md` | the reservation, the settle and the budget alert | EM-1 |
| `80-model-call-is-the-one-path-to-a-model-reserved-before-and-se.md` | `model_call` as the one path to a model | EM-4, EM-12 |
| `80-ports-gains-model-access-with-its-first-caller.md` | the port's entry in `Ports` | EP-9 |
| `80-the-model-access-port-after-its-first-caller.md` | the port's rules after its first caller | EP-3, EP-5, EP-13, EP-14, EP-16, EP-17 |
| `80-the-model-policy-is-the-host-s-and-its-instruction-version-n.md` | the host's model policy | none above; PR1's provider policy stands beside it |
| `80-the-request-commit-admits-the-model-send.md` | the request commit's guards and the chain's depth | EM-3, EM-7, EM-23 |
| `82-a-pause-blocks-the-dispatch-mark.md` | the dispatch mark under a pause | ES-8 |
| `82-a-pause-stops-no-worker-in-this-increment.md` | a pause and a running worker | ES-6 |
| `82-either-worker-entry-point-requires-pause-enforcement.md` | when a pause must stop a run's calls | ES-8 |
| `82-the-worker-is-a-value-its-caller-steps-and-its-relay-answers.md` | the worker's passes and the relay's answers | ER-1, ER-2, ER-9 |
| `83-the-child-process-runner-s-frame-its-faults-and-its-strict-d.md` | the frame and its faults | ER-13 |
| `84-a-refused-model-answer-longer-than-one-frame-is-answered-inv.md` | a refused answer and an answer past one frame | ER-8, ER-10 |
| `84-a-run-s-values-gain-presence-and-recover-and-two-derive-line.md` | the run's new values and their numbers | ER-7, ER-12 |
| `84-a-zero-wait-budget-hands-the-kernel-no-limit-and-the-kernel.md` | the zero wait budget | ER-3, ER-4 |
| `84-model-handoffs-check-the-task-and-scope-versions-together.md` | the release guard | EM-19, ER-11 |
| `84-the-wait-rule-of-a-run-lives-in-the-worker-for-one-run.md` | the wait rule | ER-3, ER-5 |
| `84-the-waking-pass-mints-a-run-id-and-stores-the-run-s-checkpoi.md` | the waking pass and the run's policy | ER-6 |
| `186-the-denial-read-names-a-pause.md` | `publish_denial` reads a pause | ES-6 |

## The result of the fresh evaluation

A session that wrote none of this catalog and saw none of the work behind it evaluated it as it stands: all 118 records and every table. It recomputed each figure of the proposed records from the stand-in's prices, read 25 of the 64 implemented claims against the code at the two named commits, and checked each planted defect against the row it names. Nothing was built or run.

Balance: all 64 implemented claims and 52 of the 54 proposed obligations are safety, two are reachability witnesses and none is liveness. The design accounts for that: each verb is one synchronous attempt with no retry, and no check may read elapsed time. Each surface holds rows that require service, so no set of its checks passes on a system that refuses every call. Two liveness hazards stand as stated limits: a standing hold at a full cap, and a call whose length nothing bounds.

Found, high (3). A failed put of a part or of the manifest behind the hold must settle the hold at nothing: no row reached it, and the landed cases credited with it run another function. A provider call under an open wait must start the read-and-plan state, and a faulted call's charge must join the sum: the wait budget's rows read neither. One wrong fact: a landed case does guard `renew`, `commit_step` and `register_wait` against a pause read, where ES-6 said none did.

Found, medium (9). "No quote asked, no id drawn" under a pause, which PS-1's row did not read. Two inherited risks whose `The increment` line named no record: a quiet answer ahead of the kernel under a zero budget, and a charge behind a refused guard. The request commit's guards beside the fence. The two-worker case's ledger row, which passes on any system. The tool call's commit check, which named no store state. Eight rows with no companion row showing that their state occurred. Three clauses of the stand-in's control order with no row. Two planted defects of the relay that a landed case turns red first.

Found, low (13): labels of check semantics, no type or weight on proposed records, gaps in the tables, small disagreements of wording. No wrong value, no miscounted total and no planted defect without a record was found. Unverified: no case, suite or probe exists yet, so no check was seen to fail on its defect and no state of the map was seen to be reached. Every existing check stays unaudited, and what is said of #84 holds for its branch at the named commit.

What became of the findings. The three high findings and the nine medium ones were applied to the catalog as fixes of wording, pointers and single assertions; none changed a settled form. The failed put behind the hold and a faulted call's charge under a wait budget stay rules that no case observes, and are named so in the first file's section on those rules. The thirteen low findings were applied as labels, table rows and wording. A last reader then compared the catalog with the specification's body, record by record and value by value, and its findings were applied as pointers, table rows and one assertion.

After the evaluation. The catalog was one file when it was evaluated and is two files now; the split itself changed no record. Two added rows then left: a `forward` under a faulted `forward`'s id, and a `ProviderCall` under a worker with no policy. One added row was halved: the wait budget's row is two calls under a wait budget of 400,000. Three planned groups folded into their neighbours: each fault class, two tasks and the positions. The planted defects that have no line in a ticket's diff left the tickets' lists. Each rule stands in the first file's section on rules that no case observes. The count of 118 records stands: 54 proposed obligations in the first file and 64 implemented claims in this one.
