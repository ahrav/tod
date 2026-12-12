# The rig interposes at the six called ports
Area: Simulation rig

Each slot gets a `Ports` value whose six fields are wrappers around the in-memory adapters of one
`InMemoryPorts` value. Every fallible port method of a live slot first asks the engine, through one trait, what
happens, and the engine answers with a grant: the call proceeds, fails before its effect, applies and reports
failure, or the slot crashes. A dead slot's calls take the path of the next entry. The legal grants follow the
port contracts:

| Method | Fail before the effect | Apply and report failure |
|---|---|---|
| store `now`, `get`, `scan` and the four indexed reads; intake `read`, `ack` | yes | no |
| store `commit` | yes | yes: an applied commit returns `Unavailable` |
| `deliver` | only as a dropped request | only as a lost answer |
| `lookup`, blob `put` and `get` | no | no |

A crash grant is legal on every row. `Clock::now` and `Entropy::next_u128` pass through, since they touch no
shared state. A live slot's `deliver` under a proceed, fail-before or apply-and-fail grant reaches the adapter,
so a dropped request and a lost answer both stand in `sends`; a crash grant or a dead slot's `deliver` reaches
no adapter and adds no send. A `Kernel`
handle holds nothing between calls, so every effect on shared state passes a wrapper and the kernel runs
unchanged. `Method::allows` holds this table once: the wrapper asserts each grant against it and panics with a
text that starts with the public constant `ILLEGAL_GRANT` on a grant the table rules out, since such a grant is
a defect of the rig, and the fault plan can draw its grants through the same function.

The engine trait has four methods, all `&self` on a `Send + Sync` value: `before` returns the grant; `after`
receives the status of the adapter's own result, `Done` for a commit that applied under an apply-and-fail
grant, for each fallible call whose adapter returns, a dropped delivery included, and for no call stopped before
the adapter, no adapter panic and no clock or entropy call; `start` marks a verb's start with the verb value and
its lease where the
verb takes one; `end` marks a verb's end with the verb, and for `intake_health` the answer and whether the probe
is judged. A role step nests inside `before` only: `after` and the marks run no role step and call no wrapper.
The engine runs on the rig's one thread and keeps decision 2 of the specification for every slot with a frame
on the call stack: a nested step enters no such slot, and the engine crashes none between verbs and refills
none. The wrappers check the dead flag once, before `before`, so the engine, the unit that schedules slots,
keeps that rule. `Gate` holds the engine as an `Arc`. A cycle forms if the engine retains a strong path back to
the gate through a slot's `Ports`, a `Kernel` over those ports, the `Arc<Gate>` from `slot_ports`, or a queued
step or callback that captures one of them. The engine drops those references when a run ends, on its
normal return and after a caught panic alike. The scripted engine's `release` drops its queued steps and its
watch for the same reason.
The verb value carries the arguments that name records (the source, the task, the event id, the correlation id
or the operation id; for `settle_wait` the core's `Settlement`, a completion's event id or a timeout; for
`commit_step` the handled event ids, the waits' correlation ids and the intents'
destinations). The call descriptor carries the method, from which the port follows, and the call's keys: the
operation's id and destination for `deliver` and `lookup`, the keys of the puts for `commit`, the source for an
intake call. The keys enter no trace record.

One wrapper call runs in this order. A dead slot's fallible call counts toward the bound of 64 and returns the
port's unavailable error with no call on the engine or the adapter; the call that received the crash grant
stands outside the count, and `Clock::now` and `Entropy::next_u128` neither fail nor count. The 65th dead call
panics with the public constant `DEAD_SLOT_PANIC` as its payload, a `&'static str`. Otherwise the wrapper calls
`before` and asserts the grant against `Method::allows`, panicking with a `String` that starts with
`ILLEGAL_GRANT` on a grant the table rules out. On a crash grant it sets the slot's dead flag
and returns unavailable; on a legal fail-before grant of any method but `deliver` it returns unavailable; neither
calls the adapter or `after`. Otherwise it calls the adapter, then `after` once with the adapter's true result,
then returns that result, except that a commit that applied under an apply-and-fail grant returns
`Unavailable`. A commit the store refused under that grant returns its true result.

For `deliver`, a dropped request arms `drop_next_request` and a lost answer arms `lose_next_response` after
`before` has returned and just before the adapter call, so a nested step inside `before` cannot use up the
armed control. The controls are reached through the slot's `InMemoryPorts` value, which `slot_ports` takes.
`slot_ports` builds the `Ports` value field by field, so a port that later joins `Ports` fails to compile until
it has a wrapper.
