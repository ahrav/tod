# provider_call is a second caller of the model access port
Area: Kernel verbs

Decisions D3 and D8 of the specification in issue 239. `Kernel::provider_call(lease, run, policy, body, limit)`, in
`crates/tod-kernel/src/model/provider.rs`, is a host verb beside `model_call`. It is the one caller of
`ModelAccess::forward` and the second caller of `quote`. This replaces the title of
`80-model-call-is-the-one-path-to-a-model-reserved-before-and-se.md` and its sentence "is a host verb and the one caller
of `ModelAccess::call` and `quote`": `model_call` stays the one caller of `call`. The rest of that file stands for
`model_call`, and the module text of the port and the line on the port in the wiring now name both verbs.

**One call.** The verb reads the lease and takes the admission snapshot, requires the run's checkpoint, takes the
position and asks the quote of the policy's model, the body's length and the policy's limit. A quote above `limit`
returns `OverLimit` with nothing written and no id minted. Then it makes four commits that put a row:

1. the hold of the quote, under a minted correlation id;
2. the `request` entry, once the body's parts and the manifest are put. Its commit carries the fence, the admission's
   checks, and the absence of the position's `output`, `fault` and `late-output` ids;
3. behind the one send, the `output` entry, with the answer's bytes, its cost and the model that served, or the
   `fault` entry, with the class's name and the charge;
4. the settle of the hold by the charge.

An answer then takes the release guard that `model_call` uses, one check-only commit. A fault takes none, since it holds
no byte of an answer. Where the guard fails, the caller reads the refusal, and the output and the charge stand once.

The reservation checks placement when it reads the task. Its commit checks the fence and scope version. If the task
moves between that read and the commit without changing its token, the old scope can briefly hold the quote. The
request commit detects the move and prevents the send, but the body can already have been put in the old compartment.
The verb attempts to settle the hold at zero; a failed settlement can leave it standing.

- **The code it shares with `model_call`.** The landed `run_entry`, `reserve_placed`, `request_blob` and `Turn::admit`
  serve both verbs. `begun`, `Turn::put`, `Turn::close` and `malformed` are new with this change and hold lines moved out
  of the landed model path. `begun` takes the admission and reads the run's checkpoint. `Turn::put` stores one blob and
  keeps a failure's kind alone. `Turn::close` settles a reply through the landed `Turn::settle` and an error ahead of the
  send at nothing. The branch of `Turn::settle` for a late output needs a later `input` entry, and a run of provider
  calls has none. The verb writes no `input` entry, since the body is the whole request.
- **One settle on every return behind the hold.** Ahead of the send every return settles the hold at nothing: a failed
  put or read-back of a part, a manifest over its own bound or whose put failed, another hash than the kernel's own for
  the manifest, and a request commit that was refused or whose outcome is unknown. In the last case the `request` entry
  can stand with nothing sent. Behind the send every return settles by the outcome's charge, which is 0 for five of the
  seven fault classes, and none answers `Contended`. A commit of the hold whose own outcome is unknown returns ahead of
  this rule with no settle, and its hold can stand: `241-a-dead-run-s-hold-is-left-standing.md` holds that case.
- **The position is the call's identity in its run.** It is the first position with no `request` entry. An `output`, a
  `fault` or a `late-output` that stands there with no request is `Contended`, ahead of the quote. The request commit
  checks the three absent again. A position whose request has no terminal entry is passed over and never filled.
- **The third absence check adds to D3,** which names the `output` and the `fault` id. `Turn::settle` writes a terminal
  entry only where the `late-output` id is absent too. So a `late-output` row that stood at the position was met behind
  the send: the provider was paid and the answer had no place in the trace. No path of the kernel writes such a row in a
  run of provider calls, so it takes a damaged or edited store. The request commit now adds four entries to the
  admission, one put and three checks, within the six it has room for, and a later check of the store's row makes five.
  The check reaches as far as the request commit. A terminal row that lands during the send still refuses the call's own
  terminal entry, behind the charge.
- **The deepest chain.** A chain of 56 scopes takes a provider call, as it takes a model turn, and there the request
  commit holds 62 of the 64 entries of a transaction. A case reads that length, so an entry added to the commit fails it.
- **The fourth id of the settle is not looked for ahead of the send.** `Turn::settle` writes an answer as an `output`
  entry where the `input` id of the next position is absent, and as a `late-output` entry where that input stands. A run
  that mixed the two verbs can hold it: a `model_call` committed its input at a position and no request, and a later
  `model_call` took the next position. A provider call then takes the earlier position. Its answer is stored whole as a
  `late-output` entry, charged once at its cost and released, and a reader who pairs the request with an `output` or a
  `fault` entry finds neither. The same holds where the input lands during the send. The verb does not refuse such a run,
  since D5 leaves the rule on a run's kind to the relay. A refusal would also answer `Contended` to every later provider
  call of the run, because the walk always takes the same gap, and its check would leave the later check of the store's
  row the last of the six entries. A case holds the outcome.
- **What the walk to the position reads.** With k `request` entries at the run's first positions, a call reads those k
  rows, one absent `request` id and the three terminal ids: k + 4 reads of the record store by key. The verb sets no
  bound on k. The worker's turn cap bounds it for a run that comes through the worker.
- **No kind of a run is checked.** `model_call` answers `Contended` where the run's first position with no `input` holds a
  `request`, and where the run's latest `request` is a provider call's. So a host that mixed the two verbs in one run
  would as a rule stop its later model calls. One such run goes on: a provider call that fills a gap ahead of a whole
  model turn stops none. The relay is to keep a run of one kind.

**Who decides each value of one call.**

| Value | Authority |
|---|---|
| the model and the output limit | the host's policy |
| the body's bytes | the run |
| the body's form | each real adapter, by sentence 2 of the file on `forward` |
| the cost | the adapter's answer, as it reports it; the hold where the answer is longer than the verb's bound |
| the hold, the settle, the entries and the release | the kernel |

The kernel reads the body's length and hash, cuts it at fixed offsets and reads no byte of it for its meaning.
