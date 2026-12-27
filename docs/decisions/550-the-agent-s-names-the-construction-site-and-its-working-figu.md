# The agent's names, the construction site and its working figures
Area: Service

Ticket 550, beside `550-a-service-configured-for-the-agent-holds-two-sources-and-ano.md`.

## The nine names

`main` reads each, and `tod::serve::start` hands them on as one array in this order. `serve::agent::judged` judges them
in this order, ahead of the root's making, and names the first that fails. Each value is UTF-8 text and public
configuration. A refusal prints the name and never the value: `tod serve: agent: TOD_MODEL: absent`, or `outside its
form` in the place of `absent`.

| Name | Form | Needed |
|---|---|---|
| `TOD_AGENT` | words split at single spaces, none empty, the first an absolute path | yes |
| `TOD_AGENT_ENV` | pairs `NAME=value` split at single spaces, each name not empty | no |
| `TOD_UNIT_WRAP` | as `TOD_AGENT` | yes |
| `TOD_MODEL` | a `ModelVersion` that the adapter's `fits_model` admits | yes |
| `TOD_SPEND_CAP` | billionths of a dollar, a decimal `u64` of 1 or more | yes |
| `TOD_MODEL_REGIONS` | the adapter's regions in order, split at single spaces, each admitted by its `fits_region` | yes |
| `TOD_REGION_UNITS` | the units that one region admits in a window, a decimal `u64` above 3,024, the framing and the output limit | yes |
| `TOD_PRICE_IN`, `TOD_PRICE_OUT` | billionths of a dollar a token, a decimal `u64` of 1 or more | yes |

The last four rows are this ticket's own names. A price stands in no source file. A sign, a space or a fraction in a
number is outside its form. `fits_model` and `fits_region` of `tod-model-cli` become public for this: the adapter refuses
every call while one region is outside its form, so a start that let such a list pass would refuse each session. The
floor of `TOD_REGION_UNITS` has the same ground: the adapter counts a call as its body, the framing and the output
limit, and refuses a call above its region's units.

The first three values are judged and dropped here. The launch's ticket is the first to use them.

**The feature.** The feature `agent` of the package `tod` names `runner-child` and `model-cli`, the feature of the
optional dependency on `tod-model-cli`. It stands outside the default features. A build without it refuses a start with
any name set, by the line `tod serve: agent: the feature agent: absent from this build`.

## The construction site

`Agent::made` makes the child-process runner through `descriptors::child_runner`, the worker's policy and the model
access adapter. `wire::wire` calls it behind the bind, so the descriptor check reads a table that holds the stores, the
spool and the listener, and ahead of the comparison of the stored cap. A refused check ends the start `unhealthy` with
`stores`, as the process's mask and its file size limit do.

The adapter gets the entry's path of the platform's client, made absolute, and the landed home `var/tod/client`, which is
absolute and the service's own.

**Its clock.** The site hands the adapter a clock that reads the system's time once and then counts the monotonic clock. A
step of the wall clock moves neither a deadline nor a window. The landed `OsClock::system` stands still behind a step
back, so a deadline over it would come late by the step's length.

## The working figures

Each is a named constant of `serve/agent.rs`. No measurement stands behind one yet, and a changed figure is a new
decision file.

| Constant | Value | Its ground |
|---|---|---|
| `DEADLINE_MS` | 45,000 | the deadline of one provider call: 5,000 ms to an answer's head and 2,000 tokens at 50 a second |
| `MAX_OUTPUT` | 2,000 tokens | what that deadline admits at that rate. At 40 tokens a second they take 55,000 ms |
| `FRAMING` | 1,024 tokens | the public page on tool use, read on 27 December 2026, adds at most 804 tokens for a request with tools; the rest is room for the message's own frame |
| `WINDOW_MS` | 105,000 | the service's minute and the deadline |
| `WAIT_BUDGET` | 0 | ruled: a call beside an open wait of its run reads `Quiet` with nothing sent |

**The deadline against its three bounds.** The deadline and the runner's end bound, a third of the core's lease term,
take 55,000 ms. That stands under the source's stale bound of 60,000 ms, which a compile-time assertion holds. It stands
under the kernel's bound on one call's time too, 60,000 ms as built. No line of the service names that bound. A case of
the target `start` compares the two, with 1,000 ms for the child's start and the adapter's `REAP_MS`, 2,000 ms, for its
reap. The deadline is a constant and no value of the configuration, so the construction site has nothing to refuse; a
refusal there comes with the ticket that makes it a configured value. The deadline stands 15,000 ms over the lease term,
so a call past the term is renewed behind an expiry. That is safe under one worker a store alone.

**The window.** The adapter records a call at its admission, and the service counts it at the request. The delay between
them is at most the deadline, since a client is killed there. With the window longer by the deadline, two requests that
the service counts in one minute were recorded inside one window. The cost is room: a region admits its units once in 105
seconds. A provider whose minute is not a sliding one, or that counts a request later than it arrives, can still see two
budgets in one of its minutes.

**The instruction version** is the hash of the goal and the output limit, `<64 hex digits>.<limit>`, so a build that moves
the limit shows as another version. The site hands an empty goal until the launch's ticket hands the goal file in, and no
call is made under that version.

**The turn cap.** A triage run makes at most 36 requests (issue #517), and a compile-time assertion holds the worker's
turn cap above that.

## Two forms

- `Args` carries the judged configuration with the host's function, and `Layout` the configured cap. So `wire::wire` and
  `setup::set_up_named` keep the signatures that landed cases call.
- The held take-in reads one page a pass. Where the page was full, its repeats counted, the loop takes no idle wait, so a
  backlog drains.

## Limits

- A cap under the quote of one call passes the start, and the kernel then denies each call. The root keeps that cap, so
  the cure is a fresh root.
- `TOD_AGENT_ENV` is the one optional name, so a start that lost it prints no line.
- A count of units just above the floor of `TOD_REGION_UNITS` passes the start and refuses each call whose body it does
  not hold too.
- `TOD_MODEL` may hold a space or a control character, as `fits_model` lets it. What the platform answers to such a name
  was not read.
- No case of the repository steps the wall clock under the adapter's clock. The case on the deadline hands the site a
  clock of its own.
