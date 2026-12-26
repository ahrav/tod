# What the mutation runs of ticket 242 added
Area: Invariant tests

The mutation stage of this ticket ran cargo-mutants 27.1.0 with `.cargo/mutants.toml` over the production lines
of the ticket's diff against `408bd8f7`, each mutant judged by the tests of `tod-kernel`, and planted 34 defects
by hand, one build each, judged by the 792 cases of `tod-kernel` and `tod-runner-child`. The run figures stand
in the pull request's text. This entry records the two cases the stage added, the one plant that equals the
code, and the forms the tool generated no mutant for.

**The two cases.** Each answers a hand plant that passed all 792 cases.

- `a_provider_call_under_no_policy_is_refused_with_nothing_read`, in
  `crates/tod-kernel/tests/acceptance_p5_takeover.rs`: a worker built with no policy relays a `ProviderCall`.
  The reply is `Refused(Invalid)`, and the rows, the commits, the blob puts, the store's reads and the port's
  two logs are equal across the turn. The plant served the request under a policy that the relay made up.
  Under it the body reaches `forward` and the reply is `Model`.
- The last leg of `a_wait_budget_holds_the_quotes_and_the_charges_of_provider_calls`, in
  `crates/tod-kernel/tests/acceptance_p5_wait.rs`: `with_provider` sets a wait budget of `u64::MAX` billionths,
  `with_model` then sets a wait budget of zero, and a `ModelCall` under an open wait reads `Refused(Quiet)`
  with nothing sent. The plant made `with_model` keep the wait budget of the provider policy it replaces.
  Under it the call is answered.

**The plant that equals the code.** `provider_turn` returns `Some(ModelFault::Server)` beside an outcome that is
no fault. The twin has two callers. `provider_call` drops the class. `provider` in the relay answers
`Refused(Invalid)` for the class `Invalid` and hands the outcome to `handed` for every other class and for
`None`. So each caller gives the same reply for `Some(ModelFault::Server)` as for `None`, and the same holds for
each class but `Invalid`. The same plant with `Some(ModelFault::Invalid)` turns cases of three test files red.

**The forms the hand plants cover.** On this ticket's lines the tool replaced function bodies, the comparison
of a quote with its limit in `provider_turn`, the test of a positive budget in `Rule::call`, the comparison of
`fits` in `handed`, one `!` and one match arm: 22 mutants, 12 of which fail to compile. The hand plants cover
each arm of the class match in `provider`, the policy that `model` and `provider` accept, the limit and the sum
of `Rule::call`, the policy and the wait budget that each setter stores, the class and the count of sends in
the twin, and the bytes of the body that the relay hands on.
