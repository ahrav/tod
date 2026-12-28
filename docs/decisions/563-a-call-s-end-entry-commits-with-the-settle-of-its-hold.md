# A call's end entry commits with the settle of its hold
Area: Kernel verbs

Issue 563, an addition to issue 239. Behind the send of a model turn or a provider call, `Turn::settle` in
`crates/tod-kernel/src/model/mod.rs` picks the call's end entry (`output`, `fault` or `late-output`) and calls `Turn::end`,
which tries to commit the entry and the spend row that settles its hold in one transaction, the end commit. They were two
commits. Each commit of the record store is a synced write, so a call saves one. An answered provider call makes three
commits that put a row and its release guard, and an answered model turn four and its guard. A faulted provider call makes
three commits and a faulted turn four.

## The end commit

It puts the entry under `Expect::Absent` and the spend row at the version the plan read, and it checks the ids absent that
the entry's own commit checked: the two sibling end ids, and for an `output` the next position's `input` id. It carries no
fence, as neither of the two commits did, so the loss of a lease refuses no end commit.
`Kernel::settled_row` in `crates/tod-kernel/src/spend/mod.rs` plans the row for the end commit and for `settle_applied`
alike. So the rule of `528-a-run-s-start-clears-the-holds-that-dead-runs-left.md` for the hold that a turn placed stands
once: the first hold of the row under the call's id must equal that hold. Where the table below says that the row gives no
hold to settle, `settled_row` gave no row: the row or the hold is gone, or the hold stands behind another hold of its id.
`dead_holds::a_returning_call_behind_a_second_hold_of_its_id_settles_nothing` lays the last of these.

Each try plans the row, reads the store's clock for the entry's `created_at` and commits. A *first try* has no spend-row
conflict ahead of it in its own `Turn::end`. A *later try* has at least one. What each outcome leaves, with "the charge" for
the outcome's cost and "the amount" for the hold's:

| The end commit | What follows | The caller reads |
|---|---|---|
| applies | nothing | the outcome with the charge |
| conflicts on the spend row's key | a plan from a fresh read; each end commit is tried eight times at most | the last try's answer |
| has no row to carry: the row's read or its plan fails, the row gives no hold to settle, or eight tries conflicted | the entry commits alone, and no settle follows | the outcome with the amount |
| conflicts on the next `input` id | the late output, in an end commit of its own | that commit's answer |
| conflicts on the entry's id or a sibling's | the settle alone, at the charge | the refused error; as before at a first try |
| has an unknown outcome, the call's own entry stands, and no hold of the whole row equals the turn's hold | nothing | the outcome with the amount |
| has an unknown outcome, and another entry stands at the id, or the call's own beside the turn's hold or an unread row | the settle alone, at the charge | the unknown error; as before at a first try |
| fails in another way at a first try: an unknown outcome with no entry read at the id, or a definite refusal | the settle alone, at the charge | the try's error, as before |
| fails in that way at a later try | the entry commits alone, and no settle follows | the outcome with the amount |
| has no commit, since the first try's read of the store's clock failed: as `Unavailable` or `Refused`, or as `OutcomeUnknown` where the read-back finds no matching entry | the settle alone, at the charge | the clock's error with the port's own kind, as before |
| has no commit, since a later try's read of the store's clock failed | the entry commits alone behind a second read of the clock, and no settle follows | the outcome with the amount |

A read-back does not ask which call raised the unknown outcome: rows six and seven hold where the store's clock raised it too,
at a first try and at a later one, and `a_try_whose_clock_has_an_unknown_outcome_reads_a_matching_entry_back` holds row six.

"As before" is the answer that two commits gave. "The settle alone" is one attempt at the charge by `settle_applied`, under the
rule on the first hold, so it charges no peer's hold.

**The entry alone behind a failed try.** `Turn::end` commits it once, under `Expect::Absent` with the end commit's absence
checks. It uses the blob that the call of `Turn::end` put, and the model port takes no second send. Where it applies, no settle
follows. A hold that stood stays, and a run's start clears a provider call's at the entry's cost. Where the entry alone meets
the next `input` id, the late output follows in an end commit of its own. Where it meets a taken id of its position, or fails,
the caller reads the error of the try that failed, and the settle follows alone at the charge. So a try that was answered as
unknown and lands between the read-back and the entry alone is stored and charged once, and the caller reads the unknown error.
An entry that committed alone takes the id, so a try that lands behind it conflicts and charges nothing. `Turn::end` does not
read the entry alone back: where its own reply is lost, the entry stands, the hold is settled and the caller reads the error.

An entry that commits alone with no failed try ahead of it, and meets the next `input` id, is followed by the late output too.
Where it fails in another way, or the put of the entry's blob fails, the settle follows alone at the charge and the caller
reads that error. Where the caller would read an answer, the release guard still stands ahead of it, and where the guard fails
the caller reads the guard's error. No path of the end commit settles at nothing where the outcome has a charge, and none adds
a `Contended`.

`Turn::end` names what it saw by the private type `EndWrite`: the acknowledged end commit, the entry alone, the read-back of the
table's sixth row, or a refusal with the key in conflict. `EndWrite::Alone` says nothing of the hold, which can be gone or stand
behind another hold of its id. `EndWrite::ReadBack` says what the two rows showed and names no writer.

**The two answers that change.**

1. *A lost reply is read back.* An end entry whose commit applied and whose reply was lost read as an error, with the answer
   paid and stored. `Turn::end` now reads the entry back behind an unknown outcome, at a first try and at a later one. It takes
   the entry for the call's own where the task, the run, the kind, the cost and the payload are the call's. It then reads the
   spend row, and no hold of the whole row may equal the turn's hold, in its id, its amount, its time and its call. A plan of
   `settled_row` is no such proof: it gives no row where another hold of the id stands ahead of the turn's hold. The caller
   reads the outcome, with the amount as the charge. That is the figure a settle with a lost reply reported already. Under an
   open wait the amount joins the run's charged sum, where the error added the charge. If the read-back finds no entry or
   cannot read its id, a first try returns the unknown error. A later try attempts the entry alone as described above.
   An entry that a peer put at the id with another payload stays the peer's.
2. *A later try can lose what the first commit had stored.* With two commits the entry stood ahead of every conflict on the
   spend row. Now a peer can move the row under a first try, and the entry waits for a later try or for the entry alone. Where
   the later try fails and the entry alone fails too, the caller reads the later try's error, and the trace can hold no end
   entry. Where a peer's entry lands at the call's id or a sibling's between two tries, the call is refused or reads the later
   try's error, and where the next `input` lands there, the answer is stored as a `late-output`. The charge can differ too:
   behind a failed read of the clock the entry alone reports the amount, where the old settle read no clock and could apply at
   the charge.

**What the one transaction costs.** On a scope whose spend row peers move, an end entry stands behind up to eight refused
commits, where it stood at its first. A late output has eight tries of its own behind those of the output. No end entry stands
in three states:

- A death between two tries leaves *end unknown*, where it left the entry.
- A first try that fails unapplied ends in the settle alone, as before.
- A later try that fails unapplied, and whose entry alone fails unapplied too, ends in the settle alone.

In the last two the scope can pay the charge while the trace holds the `request` entry alone. So the entry alone stores an answer
for a worker that lives long enough to commit it, on a store that takes that commit.

The cases stand under `acceptance::p5::`. `an_end_commit_that_fails_unapplied_is_settled_alone` fails a first try, a later try, an
entry that commits alone and a late output. `an_end_entry_whose_try_fails_behind_a_peer_s_hold_commits_alone` reads the entry, the
row, the commits, the send and the answer of a later try, under a release guard that passes and one that is fenced.
`a_lone_end_entry_that_meets_a_peer_s_entry_hands_on_the_next_input_alone`,
`a_failed_try_that_lands_ahead_of_its_lone_entry_reads_its_own_error` and
`a_clock_that_fails_behind_a_peer_s_hold_ends_its_try_ahead_of_a_commit` hold what the entry alone meets.
`a_matching_entry_beside_the_turn_s_standing_hold_is_no_read_back` holds the rule on the whole row.

A settle that applies alone moves the spend row, so an end commit that lands behind it conflicts and stores no entry. In the
SQLite store a later recovery of the file can apply a transaction whose sync failed inside `COMMIT`
(`38-after-a-failed-sync-inside-commit.md`). The handle that answered `Unavailable` there refuses the entry alone and the settle
too, so the recovery lands the entry and the charge together, or the hold stands.

**No end commit is refused for the row's length.** `528-the-spend-record-rises-to-form-level-3-for-a-hold-s-call.md` has a
row that is `TooLarge` at level 3. The call's own hold was put at level 3 within `MAX_BODY_LEN`, and so was each later put of
the row. A settle removes at least 18 bytes of a hold and adds at most 9 to `settled`, so its row fits too.

## What a kill leaves

A kill ahead of each commit of an answered provider call:

| Kill ahead of | The spend row | The trace | Sent |
|---|---|---|---|
| the hold | no hold | nothing | no |
| the `request` entry | the hold | nothing; the parts and the manifest can stand as blobs that no entry names | no |
| the end commit | the hold | the `request` entry | yes |
| the release guard | the charge | the `request` and the `output` entry | yes, and the run read no answer |

One state leaves for a kill: an end entry whose hold still stands. In the words of #528's entry a kill of this change leaves
*never sent* or *end unknown*. *Settle lost* arises from the rows of an earlier binary and from an end entry that committed
alone. A run's start still clears it at the entry's cost, so `Kernel::clear_dead_holds` and its class stay as they are.

The cases of that class lay it by a stored row. At kill 4 the call's end commit applies, and
`loses_its_settle` in `crates/tod-kernel/tests/acceptance_p5_takeover.rs` puts the spend row back as it stood ahead of it.

## The judge of package 5

The `Observer` of `crates/tod-kernel/tests/support/p5.rs` held "a transaction that puts a Spend row puts nothing else" and
"a settle carries no guard". Each keeps its words for every commit but one shape, which is checked whole:

- two puts: one end entry under `Expect::Absent`, and one spend row at a version;
- the row is the row before it with one hold settled at the entry's cost, and nothing else of it changed;
- the hold was placed under the entry's task. For a provider hold, the judge checks the run and derives the expected entry
  id directly from the hold's position. For an unnamed hold it searches positions 0 to 65,535 for the entry id;
- the guards are exactly the absence checks of the entry's two sibling end ids and, for an `output` with a successor
  position, of the next `input` id.

The judge refuses an end commit with a further record, a fence or a further check, a settle of a hold of another task or of
another provider call, a spend put with no version, and an end entry beside a put that adds a hold. The fixture checks the
two put expectations before the store can return a conflict. The observer checks the change to the spend row after the
store applies the transaction. `the_judge_refuses_each_end_commit_out_of_its_shape` submits the malformed transactions
against the existing spend row.

A model turn's hold and a hold of `reserve_spend` name no call. Such a hold skips the rule on the run and the position, and
every other rule binds it. So the judge cannot tell a call's own hold from another hold of its task that names no call and
whose amount is at least the entry's cost, in the end commit of a model turn and of a provider call alike.
`acceptance::p5::model_call_survives_a_kill_at_each_commit` holds the model turn's side of that.

## The sentences this file replaces

In `241-a-dead-run-s-hold-is-left-standing.md`:

- "Three things leave the hold of a `Kernel::provider_call` on the scope's row: a kill between the hold and the settle, a
  commit of the hold that applied and whose reply was lost, and a settle that did not apply, through a store failure or eight
  version conflicts." The first is a kill between the hold and the end commit. The third is an end entry that committed
  alone, or a settle behind an entry not written that did not apply.
- The table under "What a kill ahead of each commit of an answered call leaves:", whole. The table above stands for it.

  | Kill ahead of | The spend row | The trace | Sent |
  |---|---|---|---|
  | the hold | no hold | nothing | no |
  | the `request` entry | the hold | nothing; the parts and the manifest can stand as blobs that no entry names | no |
  | the terminal entry | the hold | the `request` entry | yes |
  | the settle | the hold | the `request` and the `output` entry | yes |
  | the release guard | the charge | the `request` and the `output` entry | yes, and the run read no answer |

In `241-provider-call-is-a-second-caller-of-the-model-access-port.md`:

- "Then it makes four commits that put a row:" with its list: "1. the hold of the quote, under a minted correlation id;
  2. the `request` entry, once the body's parts and the manifest are put. Its commit carries the fence, the admission's
  checks, and the absence of the position's `output`, `fault` and `late-output` ids; 3. behind the one send, the `output`
  entry, with the answer's bytes, its cost and the model that served, or the `fault` entry, with the class's name and the
  charge; 4. the settle of the hold by the charge." It makes three. The first two stand, and the third puts the end entry
  and the settled row.
- "**One settle on every return behind the hold.**" and "Behind the send every return settles by the outcome's charge, which
  is 0 for five of the seven fault classes, and none answers `Contended`." Ahead of the send the title stands. Behind it a
  return settles at the charge at most once, and an end entry that committed alone leaves the hold whole.

In `528-a-run-s-start-clears-the-holds-that-dead-runs-left.md`:

- "In `241-a-dead-run-s-hold-is-left-standing.md`, whose table of what each kill leaves stands:" The table under "What a kill
  leaves" above stands for that table. An end entry of an earlier binary, or one that committed alone, can still leave its
  hold.
- "A `Kernel::provider_call` that dies between its hold and its settle leaves the hold on its scope's spend row, and the hold
  counts against the cap." It is a death between the hold and the end commit.
- "A call's own settle and `settle_spend` carry none, and the `Observer` of `crates/tod-kernel/tests/support/p5.rs` asserts
  "a settle carries no guard" of every settle it sees." An end commit carries its entry's absence checks and no fence, and
  the `Observer` checks them. A call's settle that stands alone and `settle_spend` carry no guard.
- "A first worker that lost its task between its end entry and its settle also finds no matching hold, at any age, and the
  row holds the entry's cost." That needs an end entry committed alone.
- "No case holds that order for a returning call; `a_returning_call_settles_its_own_hold_where_a_second_hold_shares_its_id`
  holds the order with its own hold first." and "The decision panel bound when the missing leg is owed: ahead of the ready
  mark of the first change that touches `settle_applied` or `Spend::settle`, or that adds a production put of a spend row
  whose holds came from neither `Spend::admit` nor `Spend::settle`." This change touches `settle_applied`, so it brings the
  leg: `dead_holds::a_returning_call_behind_a_second_hold_of_its_id_settles_nothing`.

In `528-what-the-mutation-runs-of-ticket-528-added.md`, of the case where a second hold stands behind the call's own:

- "`settle_applied` settles the hold of `Settlement::Reserved`, and the second hold stays reserved." The end commit settles
  the call's own hold, by the row that `Kernel::settled_row` plans, and the second hold stays reserved. `settle_applied`
  still settles a `Settlement::Reserved` hold ahead of the send and behind an end entry that was not written.

In `547-a-provider-call-that-contends-behind-its-send-answers-outcom.md`:

- "The answer's entry is an `output`, or a `late-output` in a run that mixed the two model verbs, as
  `241-provider-call-is-a-second-caller-of-the-model-access-port.md` has it, and a hold whose settle does not apply stands as
  `241-a-dead-run-s-hold-is-left-standing.md` says." It stands. A hold can also stand beside an end entry that committed
  alone, with no settle behind it.

In `80-model-call-is-the-one-path-to-a-model-reserved-before-and-se.md`:

- "commit 4, the output entry (the answer's cost, the model that served, the policy's instruction version) or the fault
  entry (the charge, the class's fixed name from `ModelFault::as_str`, the policy's two versions); commit 5, the settle by
  the charge, the answer's cost or `ModelFault::charge` of the hold." Commit 4 puts both.
- "**Every return after commit 1 settles once.**", "A failed output or fault write settles by the outcome and then returns
  the write's error.", "A failed settle returns the outcome with the hold's amount as its charge." and "A settle refused
  before it applied leaves the hold; a settle answered `Unavailable` may have applied, so the row holds either the hold or
  the charge, and the outcome's amount is the conservative one in both cases." Behind the send the first table above stands
  for these four.
- "So `charge` has one meaning here, in the rustdoc of `ModelOutcome` and in "The model policy is the host's, and its
  instruction version names it whole" (`80-the-model-policy-is-the-host-s-and-its-instruction-version-n.md`): what the turn
  settled against its hold, and the hold's amount where its settle failed." It is the hold's amount too where the end entry
  committed alone and where the end commit's reply was lost.
- "A kill leaves its hold, which counts until a settle: the store's kill refuses the handle's own settle too." A kill
  between the hold and the end commit leaves it.
- "The crate-private write at a given id reports a conflict on a key that one of its guards checks as `Written::Guarded`
  with that key, for an entry checked absent and for the version of a task or a scope alike, and a fence the store refused
  as `Written::Fenced`." `Kernel::commit_entry` reports so for a key that its transaction puts too.
- "A `settle_spend` error never reaches the caller: before the send the path drops it and returns the earlier error, and after
  the send it becomes the hold's amount as the charge." It stands for a settle that follows alone. The end commit carries the
  settle too, and an unknown outcome of it reaches the caller as the unknown error where it is not read back and no entry
  commits alone behind it.

In the other entries of ticket 80 and of ticket 84:

- `80-store-late-answers-outside-prompt-history.md`: "The turn sends once and attempts settlement once, including when the
  late write fails." It settles at most once. The refused output and the late output are an end commit each, and a settle
  alone follows a late write that fails. And "A taken output, fault or late-output key or a failed write still returns a trace
  error." It stands, but where an end commit's reply was lost and its entry was read back, and where an entry committed alone
  behind a failed try: the call goes on with its outcome.
- `80-the-request-commit-admits-the-model-send.md`: "These guards use the existing commits, so a completed turn takes five
  commits." It takes four, and an answer's guard is the fifth.
- `80-what-a-verb-puts-gains-the-trace-entries-of-the-model-path.md`: "`begin_run` puts one `TraceEntry`, the checkpoint,
  and `model_call` puts up to three a turn (the input, the request and one terminal entry: the output, the fault or the late
  output) beside the two spend commits of `reserve_spend` and `settle_spend`, and, at a budget refusal, the alert's `Note`."
  The second put of the spend row stands in the terminal entry's commit. And of its sentence on
  `p6::a_funded_model_turn_puts_no_scope`: "each turn commits five times, by kind a `Spend`, three times a `TraceEntry` and a
  `Spend`: the turn's hold, input, request, output and settle." By kind it is a `Spend`, two times a `TraceEntry`, a `Spend`
  with a `TraceEntry`, and the release guard with no put.
- `80-the-model-policy-is-the-host-s-and-its-instruction-version-n.md`: "`charge` is what the turn settled against its hold,
  and the hold's amount where the settle failed." It is the hold's amount too where the end entry committed alone and where
  the end commit's reply was lost.
- `84-the-wait-rule-of-a-run-lives-in-the-worker-for-one-run.md`: "What a call under an open wait charged joins the sum
  whatever it returns: a call that ends in an error after its send adds the charge that settled, or the hold where the settle
  failed." It stands, and two more calls add the hold: one whose end entry committed alone, and one whose end commit applied
  and whose reply was lost, with its outcome or its error.
- `84-model-handoffs-check-the-task-and-scope-versions-together.md`: "An answered turn therefore takes six commits where the
  entry above counts five, and a faulted turn takes five." An answered turn takes five and a faulted turn four. And "Ticket
  80's cases that count a turn's commits hold six for an answered turn, and `model_call_survives_a_kill_at_each_commit` cuts
  between the settle and this commit." They hold five, and the case cuts between the end commit and this commit. And "The
  kernel attempts the settle of the call's hold at the answer's cost, and where that settle fails the hold's amount stands as
  the charge." The end commit makes that attempt. The hold's amount is the charge too where the end entry committed alone and
  where the end commit's reply was lost and the entry was read back. In the last case the spend row holds the answer's cost.
- `84-a-refused-model-answer-longer-than-one-frame-is-answered-inv.md`: "In each case the model call and its stored output
  entry stand, and no verb runs again: the kernel wrote the output and attempted to settle the hold at the answer's cost
  before the relay judged the length. Where that settle fails, the turn reports the hold's amount as the charge." An output
  that committed alone had no settle tried behind it. The turn reports the hold's amount there too, and where the end
  commit's reply was lost and the entry was read back, with the answer's cost on the spend row.

In issue 239:

- The first ticket's row: "`Kernel::provider_call` with its four commits and the release guard". Its three commits.
- D3: "Its order is the hold, the `request` entry, the one send, the `output` or `fault` entry and the settle: four commits
  that put." Three commits put, the last of them two rows. And "Every return behind commit 1 settles the hold once: at
  nothing ahead of the send, a failed put of a part or of the manifest among those returns, and by the outcome's charge
  behind it." Ahead of the send it stands. "No path behind the send settles at nothing or answers `Contended`." stands
  whole.
- D11: "A kill between the hold and the settle, or a store failure at the hold's commit or at a settle, leaves the hold on
  the scope's row, on the safe side of the cap: the scope can spend less than its cap and never more." The kill is one
  between the hold and the end commit, and an end entry committed alone leaves the hold too. And "The companion holds the
  rows that a kill ahead of each of the four commits and ahead of the guard leaves (PC-19)." The kill table above holds them.
- A7: "A kill ahead of each of the four commits and ahead of the guard leaves the rows that PC-19 states, and a successor
  under a new run id is answered under a cap of 712,000, beside the dead hold where one stands (PC-19)." It is each of the
  three commits. The sweep keeps its five legs, and its fourth has a failed read of the spend row for its cause.

## Rustdoc that this entry holds

Two texts stand in files outside this change, and a follow-up corrects both. The rustdoc of `ModelOutcome` in
`crates/tod-core/src/verbs.rs` says that `charge` is "the hold's amount where the settle failed". It is that amount too where
the end entry committed alone, and where the end commit's reply was lost and the entry was read back. The amount is the
cautious figure: the spend row alone says whether the hold stands and what was charged. The rustdoc of
`Kernel::provider_call` sends a reader for the commit order to the entry of ticket 241. That entry keeps the order ahead of
the send, and the order behind it is this entry's.
