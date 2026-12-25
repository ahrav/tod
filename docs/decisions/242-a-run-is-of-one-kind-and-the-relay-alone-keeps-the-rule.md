# A run is of one kind and the relay alone keeps the rule
Area: Worker loop

Decision D5 of the specification in issue 239. A run makes model calls or provider calls, and never both.

- **The worker holds one policy of two kinds.** `relay::Policy` is a `ModelPolicy` or a `ProviderPolicy`, each with the
  run's wait budget. `Worker::with_model` sets the first and `Worker::with_provider` the second, and the later setter
  replaces the earlier. A run keeps the policy that its worker held in the pass that prepared it, as before.
- **The other kind's request reads `Refused(Invalid)`.** The relay compares the request with the run's policy ahead of
  every read, so it calls no verb and reads and writes nothing. The run goes on. A worker with no policy answers both
  kinds the same way.
- **The relay is the one place that keeps the rule.** `Kernel::model_call` and `Kernel::provider_call` check no kind. A
  host caller that mixed them in one run would leave `model_call` answering `Contended` for that run: it walks the
  run's positions by their `input` entries, and a provider call's position holds a `request` and no `input`.

The reason: each request of a run is rebuilt from the trace by the reader of its own kind. A model call's prompt is the
run's `input` entries under the policy's text. A provider call's body is a manifest of its own parts. One kind a run
keeps both readers exact with no new trace label.

Both kinds share the wait rule. `Rule::call` runs the verb of either kind under the limit that the rule gives, and adds
its charge to the run's one sum, so `84-the-wait-rule-of-a-run-lives-in-the-worker-for-one-run.md` and
`84-a-zero-wait-budget-hands-the-kernel-no-limit-and-the-kernel.md` hold for a provider call as they stand.
