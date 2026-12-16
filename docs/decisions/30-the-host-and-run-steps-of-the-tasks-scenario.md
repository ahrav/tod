# The host and run steps of the tasks scenario
Area: Simulation rig

A slot of the `tasks` scenario loops three roles: the pump of `roles::intake`, and the host and the run steps of
`roles::tasks`. The engine tries a slot's roles in list order from the one behind the role that acted last. Each
host and run step draws, from the slot's workload stream, the order in which it tries its actions (one draw below
the factorial of their count, read as a Lehmer code and recorded under kind `0x0500` for the host and `0x0501`
for the run step), and does the first enabled one. A fixed order would let the pump or the host starve the run
step under some plans. Every choice among candidates lists them by plan ordinal (task, then row) and records
the count and the chosen ordinal, as the role core's rules give; the kinds of this unit stand from `0x0500` to
`0x05ff`.

**The host step** does one enabled thing of:

- `bind` for a first row's event that is not bound.
- `reconcile` or `record_receipt`, by a draw, with the held write's receipt, where the
  destination holds the write, the operation is not `Confirmed` and the plan does not cancel its task. A receipt
  verb is enabled in no other state, since a `reconcile` that finds no write changes nothing and would keep the
  slot busy for ever.
- `record_receipt` once more for a `Confirmed` operation with a held write, once for each operation and slot,
  where the run enables `duplicate`.
- The three receipt calls are one action over the held writes; its pick (kind `0x0503`) is followed by one draw
  for the verb (kind `0x0504`), also where the form fixes the verb.
- The planned `cancel_task`, once `sends` holds an operation of the task, on a task that is neither `Done` nor
  `Cancelled`. A `deliver` that a dead slot's wrapper refused never reached the adapter and does not count.
- Once the cancelled task reads `Cancelled`: for each of its operations with a held write that is not
  `Confirmed`, the plan's closing verb, enabled until the operation reads `Confirmed`. No other host call closes
  such an operation. The run step dispatches an operation of a task that the plan cancels only while its write
  is not held and no slot's `dispatch` of it is in flight: the run roles of one scenario share a set of
  operation ids, a `dispatch` of such an operation holds its id in the set from ahead of its fenced call until
  the call returns, and the selection skips an id that the set holds. A run step's `dispatch` then confirms no
  write that a lost answer left held, so such a write of a cancelled task waits for the closing verb and row
  4's witness stands for it. A first send whose answer arrives confirms its own write, and row 4 counts
  nothing there.

**The run step** does one enabled thing of:

- `claim`, by the role core's rule.
- The step for the first row whose event is not handled, once that event reads as bound to the lease's task and
  `Pending`. The step lists that event alone as handled, never a completion, and carries the row's intent. By a
  draw (kind `0x0508`), or always where the plan says so, the intent is first requested with `request_effect`
  ahead of the step; the step then names the stored intent again, since the kernel refuses a `Continue` step that
  marks an event handled and names neither a wait of its own task nor an intent (the decision panel's ruling
  `ask:c6-continue-mark`).
- `dispatch` of a stepped row's operation that is `Intended` or `Dispatched`.
- Finish, by the role core's rule, which finishes a task only while every row is closed, so with no `Open` wait.
- Where the run enables `duplicate`: a request made again with new bytes for a row that already has an
  operation, once for each row and slot. Each intent's bytes start with the 16 bytes of the building worker's
  id, then the row and the slot's count of intents, so two workers never build one payload and a successor's
  request can be told from its own worker's.

A role action that is a form of the fault table runs only where the run enables its word, and reports the word
through the slot context where it changed an event: the request made again and the receipt recorded again after
`Confirmed` report `duplicate` where their call answered `Ok` and the state they see moved inside it. For the
receipt recorded again that state is the operation's store version on the two sides of the whole
`record_receipt` call. The word follows the version and not the call's own put, so it is also reported where a
callback nested inside the call put the operation again and `record_receipt` wrote nothing.

The role steps test no lease's token or expiry: the kernel judges, so a stale holder calls whichever fenced verb
its row needs next. A verb's error is classified by the role core's `classify`, with `moved` read from the store
after the call: the lease's task no longer `Running`, or for `dispatch` the operation past `Dispatched`, for
`cancel_task` the task `Done` or `Cancelled`, and for a receipt verb the operation `Confirmed`.

The finish rule of the role core sets a lease value aside where the stored task is other than `Running`. The
rig adds no fenced call for such a value before it is set aside, so the kernel's fence meets a stale lease only
where a stale holder's next verb is fenced; rows 10 and 13 count those answers, and the change gains no
stale-lease answer.
