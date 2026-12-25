# A run is of one kind and the relay alone keeps the rule
Area: Worker loop

Decision D5 of the specification in issue 239. A run makes model calls or provider calls, and never both.

- **The worker holds one policy of two kinds.** `relay::Policy` is a `ModelPolicy` or a `ProviderPolicy`, each with the
  run's wait budget. `Worker::with_model` sets the first and `Worker::with_provider` the second, and the later setter
  replaces the earlier. A run keeps the policy that its worker held in the pass that prepared it, as before. One sentence
  of `84-the-waking-pass-mints-a-run-id-and-stores-the-run-s-checkpoi.md` says of `with_model` that "a worker built
  without it holds no policy". A worker built with `with_provider` alone holds one, and still answers every model call as
  invalid.
- **The other kind's request reads `Refused(Invalid)`.** The relay compares the request with the run's policy ahead of
  every read, so it calls no verb and reads and writes nothing. The run goes on. A worker with no policy answers both
  kinds the same way.
- **The relay is the one place that keeps the rule.** `Kernel::model_call` and `Kernel::provider_call` check no kind. A
  host caller that mixed them in one run would leave `model_call` answering `Contended` for the rest of that run.

The reason is how each verb finds its position in a run. `model_call` walks the run's `input` entries, builds the next
prompt from what stands there, and refuses a position that holds a `request` with no `input`. `provider_call` walks the
`request` entries and writes no `input`. One kind a run keeps both walks exact with no new trace label. The rebuild of a
stored request is one function for both kinds, since each manifest lists its own parts.

Both kinds share the wait rule. `Rule::call` runs the verb of either kind under the limit that the rule gives, and while
a wait of the run's set stands `Open` it adds the charge to the run's one sum. So
`84-the-wait-rule-of-a-run-lives-in-the-worker-for-one-run.md` and
`84-a-zero-wait-budget-hands-the-kernel-no-limit-and-the-kernel.md` hold for a provider call as they stand.
