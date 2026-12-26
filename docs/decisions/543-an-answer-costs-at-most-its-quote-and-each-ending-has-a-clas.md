# An answer costs at most its quote and each ending has a class
Area: Model access adapter

Ticket 543. This entry holds what the adapter of `crates/tod-model-cli` returns, and the forms of its `call`, `submit`
and `quote`. The check of a forwarded body is `543-a-forwarded-body-is-checked-against-a-closed-form.md`.

**The seam.** The trait `Client` has one function, `attempt(region, model, body)`. It returns an `Exchange`: how the
client ended (`Exited(status)`, `Killed` or `NotStarted`), its output and its error text. `ModelCli::new(values,
client)` takes a boxed client, so the adapter has no type parameter. `Killed` is every ending of a started client that
gave no exit status: a signal, a deadline, a failed read or a failed wait. `Exchange` has no `Debug`, since its bytes
are an answer's and a client's error text. No lock is held while `attempt` runs, so a second `forward` or `call` under
the id of an exchange in flight answers `Invalid` at once.

**Four given values,** none a secret. `price_in` and `price_out` are billionths of a dollar a token, each a ceiling
over every rate the service bills on that side, cache writes among them, for every model that a policy can name. Each
is a `NonZeroU64`, since a price of 0 takes its side out of the bound and a quote of 0 passes every cap. `framing` is
the most tokens the service counts beyond a body's bytes, a working figure until a host run measures it. `regions`
holds the service's regions in order, and an exchange goes to the first. No source file holds a price or a model's
name.

**The quote** is `price_in * (len + framing) + price_out * max_output`, saturating, from the given values alone. It is
the same for every model.

**The answer.** The client's status is 0, its output is at most 1,048,577 bytes, and that output is one JSON object
with `content` (a list), `stop_reason` and `usage` with the integers `input_tokens` and `output_tokens`.
`cache_creation_input_tokens`, `cache_read_input_tokens` and `model` are absent, `null` or of their own type. One of
those members twice makes it no answer. Other members are passed over.

- The stop is `End` for `end_turn`, `stop_sequence` and `tool_use`, `OutputLimit` for `max_tokens` and
  `model_context_window_exceeded`, and `Refused` for `refusal`. Another word is no answer.
- `output` is the client's output as received. `model` is the answer's where its text is a valid `ModelVersion`, else
  the model asked. `usage.input` is the sum of the three input counts, and `cached` is the cache reads.
- The bound is `MAX_ANSWER_LEN`, the core's `run::MAX_FRAME_BODY_LEN` less 4: the reply's one tag byte and the three
  bytes of its length in the wire form. `Kernel::provider_call` stores no longer answer. An implementor of the seam
  bounds the bytes it holds while it reads a client, and hands over at least the bound plus one byte of a longer
  output. An output cut at the bound itself could read as a whole answer.

**The cost** is `price_in * usage.input + price_out * usage.output`, saturating, held to `quote(model, body.len(),
max_output)`. Where the service's counts price above the quote, the adapter returns the quote as the cost and the
counts as given. The kernel posts the cost as given, and a cost above the hold would take settled spend past the cap
(T1 of the specification in issue 239). Settled spend can then read less than the service bills, and no code of the
kernel reads the counts that show it. A price set below the service's rate lowers the quote and the cost together, and
shows against the service's bill alone. A `framing` set too low shows where the counts of an answer are compared with
the body's length.

**The class of each other ending.** The client's structured error is one JSON object on its error output, over several
lines, with the texts `Code` and `Message` and further members that the reader passes over. `Exchange::error` is
`Some(bytes)` only for complete stderr within the client's bound. A truncated or failed read yields `None`; at status
254 this returns `Server` and charges the hold, even if the retained prefix alone looks like a service refusal.

| The exchange ended | Class |
|---|---|
| not started; status 252 (the client refused its input) | `Invalid` |
| status 253 (no credentials found) | `Unauthorized` |
| status 254 with the code `ThrottlingException` or `TooManyRequestsException` | `Throttled` |
| status 254 with `ServiceUnavailableException` or `ModelNotReadyException` | `Overloaded` |
| status 254 with `ValidationException` or `ResourceNotFoundException` | `Invalid` |
| status 254 with `AccessDeniedException`, `ExpiredTokenException`, `UnrecognizedClientException` or `InvalidSignatureException` | `Unauthorized` |
| status 254 with any other code, or with error text that is no structured error | `Server` |
| any other status; killed; status 0 with no answer or with output past the bound | `Unknown` |

`Server` and `Unknown` charge the hold and the rest charge zero, as the port's `charge` has it. So a code that the
table does not list charges the hold, and the seam's implementor returns `NotStarted` only where it sent nothing. The
adapter charges zero for statuses 252 and 253 from the status alone, so an implementation must return either status
only where its client sent nothing and billed nothing. A refusal ahead of the exchange (a spent id, a body outside the
form, a prompt that is no text, no region) is `Invalid`.

A fault's detail is fixed words chosen by the row. No byte of a body, of an answer or of the client's error text
stands in it, and the crate writes no log and no trace. The statuses and the error object were read on a loopback
stand-in with the client at version 2.38.0. A host run reads the service's own codes and messages.

**`call`** serves the port's suites, and the configured service never calls it. It builds a body of the form from its
prompt where `max_output` is at least 1, and takes `forward`'s road from the exchange on.

- With offsets in shape, the bytes before the first breakpoint are the `system` text and the rest is one user turn.
  With none, or with offsets out of shape, the whole prompt is the user turn. Later breakpoints mark nothing in the
  body.
- An empty instruction text gives no `system`. An empty data part gives a user turn of the fixed text `(no data)`,
  since the form takes no empty turn (an assumption).
- The body holds the version member, `max_tokens` at the request's `max_output`, the turn and the `system` text, and
  no `model`. The request's instruction version is not sent. The body built is not run through the check, so a
  `max_output` of 0 is sent. This is an exception for `call` alone: `forward` refuses the same body without sending it.
- A part outside UTF-8, a first cut inside a character among them, is `Invalid` with no exchange, and its id is spent.
- Its `output` is the texts of the answer's `text` parts, joined in order. A part of another `type`, such as
  `thinking`, is passed over. `call` answers `Unknown` where an entry of `content` is no object, where its `type` is
  absent, doubled or no text, and where the `text` of a `text` part is absent, doubled or no text. `forward` reads no
  entry of `content`, so it returns such an answer. The quote of `call` reads the prompt's length, and its cost is held
  to that quote. The body's own members lie beyond that length, so `framing` has to cover them too.

**`submit`** keeps the repeat rule in a set of its own and starts no work. The port says: "`submit` sends `request` to
the model under `correlation` and returns without waiting for the answer". The adapter departs from that sentence:
`submit` has no caller, and a send would owe a completion that nothing reads. A ticket that gives `submit` a caller
replaces this paragraph.

**Limits.**

- No ending is classed `TooLong`. A request past the model's context window reads `Invalid`, by the code
  `ValidationException`, until a host run reads what the service answers to one.
- A failed start is `Invalid` whatever its cause, a passing one of the host among them.
- The endings at status 254 that charge zero rest on the seam's contract of one attempt: a client that tries again
  behind a request that was billed could end with a code of the table that charges zero.
- The zero charge at statuses 252 and 253 rests on the implementor's duty: an implementation must return either status
  only where its client sent nothing and billed nothing. The adapter reads the status alone, so a billed request that
  ends with one of the two is charged zero.
- The adapter keeps each spent id for its life, as the port's third sentence asks, and forgets none. The set of
  `submit` keeps each of its ids too. Each set gains one entry for a distinct id, and an id is 16 bytes ahead of what
  the set itself takes.
- One region serves. The regions behind the first are held for the adapter's second ticket.
- No case reads the service. Each case runs over a scripted client.
