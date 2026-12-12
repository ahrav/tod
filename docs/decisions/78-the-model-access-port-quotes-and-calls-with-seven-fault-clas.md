# The model access port quotes and calls, with seven fault classes
Area: Ports

This entry adds to "Six ports are called at M0 and thirteen are provisional", whose table gives `ModelAccess`
one submit method.

1. `ModelAccess` gains `quote(model, prompt_len, max_output) -> Cost` and a synchronous
   `call(correlation, &ModelRequest) -> Result<ModelAnswer, ModelError>`, additions that the provisional ports'
   rule allows (a method added later is free). `submit` keeps its repeat rule and has no caller. The module's
   sentence on the wait that an answer settles is true of `submit` alone. `quote` reads the model and the two
   sizes and needs no prompt byte, so a caller prices a request before it holds or sends one. It is a local
   calculation that sends no request and leaves the adapter's state as it was, and its result bounds the cost
   of every answer to such a request without being tight. It returns a bare `Cost`: a quote is the greatest
   possible cost, and the stand-in prices every model. A request that an adapter cannot price is the first
   real adapter's question, and a changed return type then takes its own entry.
2. `call` returns its answer, where the M0 contract has work that outlasts a call complete as an intake event.
   One model turn is one send, reserved before it and settled after it inside one kernel call, and a call that
   returns its answer needs no stored state for a request in flight. Its correlation id pairs one reservation
   with one attempt; it settles no wait, and no completion event follows it. The first `call` under an id
   makes one synchronous attempt and returns the answer or a fault that the adapter classifies, which can come
   with no reply from the provider; every later `call` under the id, overlapping the first or after it, sends
   nothing and answers `Invalid`. The spent ids are one adapter value's history, apart from `submit`'s, and no
   rule crosses the two: an `Invalid` for a spent id shows only that this call sent nothing, and a caller that
   lost the history keeps one send per reservation through its own records. The prompt's bytes before the
   first breakpoint are the host's instruction text, and the adapter gives every later byte no instruction
   role; with no breakpoint, or with offsets that do not rise inside the prompt, it gives no byte that role.
3. `call` returns an error type of its own, `ModelError`, as the record store's commit returns `CommitError`.
   This adds an exception to "One port error, in its own module" and to "Port traits are synchronous and
   object-safe", which say that every fallible port method but the commit returns `PortError`. The other way
   was seven kinds added to the `PortErrorKind` that every port shares, where six of them mean nothing to any
   other port and a caller would need a wildcard arm for the kinds of other ports. `ModelError::new` keeps its
   detail as `PortError::new` keeps one, so the bound of 1,024 bytes and its cut rule have one home. It has no
   `Display` and no `std::error::Error`; its detail is for a person at the adapter's side and enters no record
   and no reply. A later unit stores the class's fixed name with the charge in a fault entry, and the relay
   acts on the recovery.
4. The classes (`ModelFault`), the recoveries (`ModelRecovery`) and the stop reasons (`StopReason`) are closed
   enums with no `#[non_exhaustive]`, so a class added later fails the build at every match over the classes,
   in the core and outside it; `#[non_exhaustive]` binds only crates outside `tod-core`, where each match
   would carry a wildcard arm that picks a recovery or a charge for a class it has not seen. Each class has
   one recovery, one charge and one fixed name, each a total function of the core with no wildcard arm, which
   `#[deny(clippy::wildcard_enum_match_arm, clippy::match_wildcard_for_single_variants)]` keeps so; a unit
   table pins the seven rows. `charge(hold)` is the hold for `Server` and `Unknown` and zero for the rest, so
   a later unit passes its result to the settle. A refused answer is no class: it is an answer with
   `StopReason::Refused`, and it charges its cost as every answer does. An adapter that cannot show that a
   failed request went unbilled reports `Server` or `Unknown`. `Overloaded` covers a capacity refusal and a
   request that the adapter shows never left; a timeout after a possible send is `Unknown`. `BackOff`,
   `Compact` and `Retry` permit a new call under a fresh id and a fresh reservation, paced by the caller, and
   `Stop` ends the current run.
5. `InMemoryModelAccess` is a seeded stand-in and stays the port's one in-memory adapter. `new(seed)` beside
   `Default`, which is `new(0)`, departs from the rule of the provisional ports (#8) that an in-memory adapter
   derives `Default` and has no `new`: the seed is what a later unit passes from `InMemoryPorts::new(seed)`,
   and the stand-in holds it as a number and reads no entropy port, so no id that a seed mints moves. Its
   answer is a function of the seed and of the request's prompt, model and output limit: up to 32 bytes of a
   BLAKE3 digest framed as the operation id frames its fields. Its controls are one scripted fault
   (`fail_next`), a standing hook (`on_call`) and the log of every sent call (`calls`). A sent call logs
   itself and takes the scripted fault under the lock, then runs the hook with the lock released, so a hook
   can call `calls`, `quote` and `call`. A spent call is not sent: it adds no log entry, leaves the scripted
   fault armed and runs no hook. Its prices, `PRICE_IN` of 1,000 and `PRICE_OUT` of 4,000 billionths of a
   dollar a byte, are working values with no measurement behind them, and its quote reads lengths alone. The
   stand-in's answer costs at most its quote by construction; a real adapter owes that premise and measures
   it (OQ4 of the specification in #72).

The suite of the two methods, `conformance_calls(model, requests, run)`, stands beside `conformance`, which
keeps its parameters. It mints three correlation ids at time 0 from `run` with the draws `0x8000`, `0x8001`
and `0x8002`, apart from the submit helper's draws, and checks three rules through the trait: equal quotes for
equal arguments, before and after the calls; an answer under a fresh id that costs at most its quote; and
`Invalid` for each later call under a spent id. It sends the ids in the submit helper's order, the second, the
first and the third: it probes the second id with the request not yet sent, sends the first id, fresh below a
spent one, then the third, fresh above both, and probes each spent id twice, with both requests. An adapter
that keys spent calls by request, treats every id up to the highest or from the lowest as spent, or forgets an
id after one `Invalid` thus fails a single run, and a unit test runs the suite over such flawed adapters. The
ticket named two ids a run; the third id follows the lead's ruling on this ticket, since an adapter that
treats every id from the lowest spent one as spent passed one run with two ids.
