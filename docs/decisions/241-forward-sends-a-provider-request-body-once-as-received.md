# forward sends a provider request body once as received
Area: Ports

Decision D4 of the specification in issue 239. `ModelAccess` gains one required method,
`forward(correlation, &ProviderRequest { body, model, max_output }) -> Result<ModelAnswer, ModelError>`. A wrapped
agent program hands its provider one whole request a turn, a message list with tool definitions, and `call` takes
a flat prompt that the host builds. `forward` carries that request. Its contract is four sentences:

1. The first `forward` under a correlation id makes one synchronous attempt and returns an answer or a fault of the
   seven classes, classed and charged as `call` classes and charges them. An answer costs at most
   `quote(model, body.len(), max_output)`.
2. "The adapter sends the body's bytes as it received them. It refuses unsent, as `Invalid`, a body that names another
   model than the policy's, a body whose output limit stands above `max_output` or is absent, and a body that asks
   for a stream."
3. `correlation` pairs one reservation with one attempt of either method: a `forward` or a `call` under an id that
   either spent, overlapping the first or after it, sends nothing and answers `Invalid` at once, and `submit` keeps
   ids of its own.
4. The outcome is the return value, and the answer's output is the provider's answer body as received.

This file holds the four sentences in the specification's words. The method's rustdoc holds each of them too: 1 and 3 in
shorter words, 2 and the first half of 4 in words of duty, and its item 2 names this file.

- **No default body.** A default body lets an adapter that forgot the method pass the build. With none, the build names
  every implementor.
- **The bytes are sent or refused, and never rewritten.** An adapter that wrote the policy's model and limit over the
  body's would send other bytes than the trace holds.
- **What each real adapter owes.** The second sentence binds each real adapter through cases of its own crate, under
  the port's conformance prefix. Three bindings belong to it: a body out of the provider's form is refused; a member
  that the check reads and that stands twice in the body is refused, since the check and the provider could read
  different ones; and other members that the provider prices are refused or bounded, since the quote reads the length
  and the output limit alone.
- **What no test of this increment holds.** The stand-in checks no form, and no real adapter implements `forward`. So
  the second sentence is unobserved here. The suite `conformance_forward` checks five rules on the quote and the ids:
  equal quotes, an answer within its quote, a spent id answered `Invalid`, one set of ids for `call` and `forward`,
  and a history of `submit`'s own. A pass shows those and nothing about a body's members. No real adapter is wired
  under a provider policy before its own cases hold the second sentence and the three bindings.
- **The stand-in's row.** `InMemoryModelAccess::forward` takes the controls of `call` in the same order: the id, the
  log, the scripted fault or the shape, then the hook with the lock released. It computes its answer through the
  function that `call` uses, with the body in the prompt's place, and no case pins an equality between the two
  methods. `forwards()` returns an owned snapshot of a second log. The sentence of point 5 of
  `78-the-model-access-port-quotes-and-calls-with-seven-fault-clas.md`, "the log of every sent call (`calls`)", stays
  true of `call`, and a reader that asserts "nothing sent" reads both logs.
- **The suite's inputs and ids.** A caller passes two requests whose bodies differ and that the adapter answers, a `call`
  request that it answers, and a first body that `submit` takes as a payload. `conformance_forward` mints its ids from
  `run` with the draws `0x8200` to `0x8203`, apart from those of `conformance_calls` and `conformance_offsets`, so the
  three suites can run over one adapter value under one `run`. A second run of this suite over that value takes a fresh
  `run`. The suite panics at the first broken rule, and its rule numbers are its own and not the sentence numbers above:
  1, equal quotes; 2, a fresh id answered within its quote; 3, a spent id answered `Invalid`; 4, one set of ids for
  `call` and `forward`; 5, a history of `submit`'s own.

This adds to `78-the-model-access-port-quotes-and-calls-with-seven-fault-clas.md` and
`80-the-model-access-port-after-its-first-caller.md`. The sentences of `quote` and `submit` keep their bytes.
