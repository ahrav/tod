# A running pass with a renewal left due hands out no provider call
Area: Worker loop

A *renewal left due* is one that a running pass asked for and that the store answered in that pass as busy or as
unavailable. This entry calls both answers a refusal. By the port's contract an unavailable commit may have applied. The
worker then keeps its old lease all the same, so the renewal is still due by that lease. Such a pass takes nothing in
(#276), and before this entry it still relayed its run's request. The service's loop is one thread, so no source is
checked while a call runs. One refused renewal between two long calls joined them: on a made clock, with calls of
44,999 ms, a source read 89,998 ms old against its bound of 60,000 ms, and two stale alerts were stored for a sound
service (#671).

This entry makes that pass keep a provider call back, has the build hold the time between two checks of a source, and
replaces the rule for a cursor's bound where a service is configured for the agent.

## The pass

A running pass reads the store's clock at its top and asks for the renewal where it is due. `Worker::run` judges
`renewal_due` by that reading and by the lease as the renewal left it, so the judgment is true only where this pass's
renewal was refused. A poll that then gives a `ProviderCall` or a `ModelCall` ends the pass as `Quiet`.

- The pass hands the request to no port, writes no reservation and answers nothing to the runner. The phase, the lease,
  `taken_at` and the run's wait rule stay as they were.
- By the runner's contract each later poll returns the unanswered request again, equal. The next pass renews first. Once
  the renewal stands, that pass takes in by the rule of #276 and relays the call.
- Every other request is relayed in the pass of the refused renewal, as before.
- The checks ahead keep their order: the deadline, the ends that a renewal reports, an ended run, the cap of turns. A
  call numbered above the cap ends the run in that pass too.
- A call of the kind that the run's policy does not serve waits as well, and is refused in the pass that relays it.

While the store refuses each renewal, the run makes no paid call and ends at its deadline. Otherwise the call goes out
later by one wait between two passes for each refused renewal. In the service's loop that wait is at most 5,000 ms.

**The two other forms.** Each changes a judged case, so neither is taken:

- *A take-in in the pass of the refused renewal.* `renewal_refused_for_now_is_due_again` holds that pass to the
  renewal's own commit attempts, and `held_run_takes_in_at_its_bound_and_in_no_pass_before` holds the cursor's row as it
  stood, its version included.
- *No relay at all in that pass.* Both cases ask that the pass relay a read.

## The sum that the build holds

In a build with the feature `agent`, an assertion in `crates/tod/src/serve/agent.rs` requires that these five figures
together lie under `STALE_AFTER_MS`, 60,000 ms:

| Term | Constant | ms |
|---|---|---|
| one provider call | `DEADLINE_MS` | 45,000 |
| the reap of a killed client | `REAP_MS` of `tod-model-cli` | 2,000 |
| an end of a run | `END_BOUND_MS` | 10,000 |
| the age below which a running pass takes nothing in | `TAKE_IN_MS` of the kernel | 1,000 |
| the age that a seeking pass spares | `STALE_AFTER_MS / FRESH_SHARE` | 937 |
| together | | 58,937 |

The longest way runs through all five. A seeking pass spares a check that is 937 ms old and claims a task. A running
pass less than 1,000 ms later takes nothing in and relays the call. The call uses its whole deadline, and its client is
killed and reaped. The next pass ends the run ahead of its take-in. The seeking pass behind it checks the source.

The assertion with two terms stays in every build, since a build that holds this module can lack `tod-model-cli`.

No constant bounds these, and the sum leaves them out: the commits of the stores, the loop's own work between two
passes, the take-ins of the projects' sources, and the start of the client's process. The deadline counts from ahead of
that start, so the start adds to the way only where it alone outlasts the deadline. The 1,063 ms between the sum and the
bound are arithmetic. They are no room promised to the stores.

## The sentences that this entry changes

The landed files keep their bytes. Each sentence is quoted whole.

**`276-a-held-run-s-pass-takes-in-at-a-bound-of-1-000-ms.md`**

- Old: "| the reading stands 1,000 ms or more past it, and the renewal is left due (the store refused it in this pass) |
  nothing more than before; the next pass judges again |".
  New: the pass still takes nothing in, and it also holds back a `ProviderCall` or a `ModelCall` that its poll gives. It
  holds that call at any age of `taken_at`, so also under 1,000 ms.
- Old: "The renewal comes first: a pass whose renewal the store refused as busy or unavailable takes nothing in, and the
  pass that renews does."
  New: the sentence stands. The pass that renews is now also the first that relays a held call.
- Old: "The bound is the private constant `TAKE_IN_MS`, beside the renewal's constant."
  New: the constant is public, and the kernel exports it for the service's sum. Its figure and its place stand.
- Old, the rule for a cursor's bound: "A host registers a cursor whose `stale_after_ms` stands above 1,000 ms plus three
  of its longest store times between two passes of a worker, seeking passes included, plus the longest time one pass
  spends inside its port calls." and "Three, since a waking pass takes nothing in and a pass that ends the run by its top
  judgment (the deadline by the top reading, or a cancel or a lost lease that the renewal reports) returns ahead of its
  take-in: a seeking pass, the waking pass, a first running pass that ends the run, and the next seeking pass." and
  "Each further waking pass behind an unknown submit, at most two a wake, and each pass whose renewal the store refused
  adds one more step." and "Under the specification's C10 (a pass at least every 10,000 ms), with seeking passes at the
  same rate, a bound above 31,000 ms plus the longest pass serves, but for unknown submits and refused renewals." and
  "The service of #216 keeps the rule: its bound is 60,000 ms and its longest wait between two passes is 5,000 ms."
  New: the rule stands for a service with no agent configuration. For a configured one the sum above takes its place,
  within the limit on a stored bound below.

**`606-one-intake-path-a-project-behind-the-gate-and-the-path-alone.md`**

- Old: "The 5,000 ms hold for a call behind a take-in of its own running pass, which commits each source's cursor. Behind
  a claiming pass that spared its commit by file 589, the stored check of `triage` or of a project's source can be 937 ms
  older than that pass, which leaves 4,063 ms. The running pass takes in again only 1,000 ms behind the claiming one, so a
  call that is relayed ahead of that take-in can start 999 ms later, which leaves 3,064 ms. The take-ins of the projects'
  sources stand inside this room. The figures are arithmetic and no reading. The room is claimed for two projects. A third
  to an eighth has no measurement."
  New: the reap of a killed client takes 2,000 ms of that room, so 1,064 ms are left. The sum counts the take-in's age as
  1,000 ms and leaves 1,063 ms. This entry claims that room for no take-in and for no number of projects.
- Old: "The assertion beside `END_BOUND_MS` in `crates/tod/src/serve/agent.rs` compares the 55,000 ms with the 60,000 ms
  and holds neither the 937 ms nor the 999 ms."
  New: a second assertion beside it holds the 937 ms, 1,000 ms for the 999 ms, and the 2,000 ms of the reap.
- Old: "The longest pass of a configured one is the 55,000 ms above, so it does not keep that rule, and its room is the
  one of the entry above."
  New: a configured service follows the sum of this entry.

**`550-the-agent-s-names-the-construction-site-and-its-working-figu.md`**

- Old: "The deadline and the runner's end bound, a third of the core's lease term, take 55,000 ms. That stands under the
  source's stale bound of 60,000 ms, which a compile-time assertion holds."
  New: both sentences stand. With the reap, the take-in's age and the spared age the sum is 58,937 ms, and a second
  compile-time assertion holds that one in a build with the feature `agent`.

## Limits

- **A wait behind a refused renewal.** Each pass of a refused renewal behind a call adds one wait of the loop, up to
  5,000 ms, to the age of the check of each source that the worker lists, as #276's entry says. In a configured service
  those are `triage` and each project's source, and the figures here are theirs. The loop itself tries `intake` at the
  top of each step, whatever the renewal answers. The sum holds no such wait. With one, the age is 53,937 ms where the
  next pass renews. Where that next pass ends the run, it is 63,937 ms by the stated bound on an end, which is over the
  stale bound. By reading the code, an end under the service's launch reaches 6,000 ms, which makes 59,937 ms: `finish`
  of the child-process runner gives its first attempt the default grace and the reap, 2,000 ms each, and a second attempt
  the reap alone.
- **Each renewal refused.** While the store refuses each renewal of a run whose call is held back, `triage` and each
  project's source go unchecked until the run's deadline, 600,000 ms, where the build before this entry relayed the call
  and read them at 89,998 ms; each refusal adds one wait of 5,000 ms, so on a made clock, with calls of 44,999 ms, a
  source reads `stale` from the fourth refusal in a row on, at 64,999 ms.
- **The form of the second assertion.** Seven weaker forms of it have no case, since the present 58,937 ms satisfies
  each: one without each of the five terms, one with `<=`, and one with the figure 60,000 in the place of
  `STALE_AFTER_MS`.
- **A take-in that fails.** `taken_at` moves in every pass that runs the take-in, so one that fails between two calls
  joins them as before. One that fails in a seeking pass joins the calls of two runs in the same way. Both hold for the
  sources that the worker lists, are read from the code, and no case was run.
- **The clocks of the sum.** The call's deadline, the reap and an end of a run count the monotonic clock. The take-in's
  age, the spared age and the stale bound count the store's time. The sum compares intervals over clocks that advance
  together, and it is no bound on the age that `status` prints. A forward step of the system's clock by X raises that
  age by `max(0, X - D)`, where the store stood ahead of the host by D (file 368). A reap whose first 250 polls take
  longer than `REAP_MS` is bounded by those polls (file 568).
- **A stored bound.** The assertions read the constant `STALE_AFTER_MS`. A seeking pass spares a check, and a source
  reads `stale`, by the `stale_after_ms` that the source's cursor stored at its registration. No start compares the two
  or writes the stored one again. The constant has been 60,000 ms since it was introduced, and each registration stores
  it, so the sum describes each root registered so far. With the other four figures as they are, it holds for each stored
  bound of 58,921 ms or more. A later change of the constant leaves a registered cursor at its old bound, and one root
  can then hold two figures, so that change has to treat the stored cursors too.
- **The lease under a long call.** A running task's lease has expired by 30 s into a long call. What guards the answer
  is the lease's fencing token.
- **A kill of the service alone** leaves the client's call running.
