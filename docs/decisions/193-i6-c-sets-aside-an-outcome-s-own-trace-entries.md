# `i6_c` sets aside an outcome's own trace entries
Area: Invariant tests

By the decision panel's ruling `ask:i6c-outcome-entries`, this entry amends the first sentence of the bullet on
`i6_c` in decision 8 of the specification of the simulation rig (#17). That sentence now reads:

> `i6_c` exempts a difference in which exactly one record changes beside new trace entries that carry the
> operation's task and name the operation among their inputs: an operation that the snapshot before it holds as
> `Dispatched` or `Unknown`, and stores another state.

The second sentence of that bullet stands: that commit records what the destination answered and carries no fence,
since a receipt settles an operation whatever the lease has become.

This entry replaces one sentence of "The oracle stays neutral where the contract is open"
(`docs/decisions/24-the-oracle-stays-neutral-where-the-contract-is-open.md`): the first sentence of its bullet on
`i6_c`, which begins "`i6_c` exempts a difference that changes exactly one record". That sentence now reads:
"`i6_c` exempts a difference in which exactly one record changes beside new trace entries of the operation's task
that name the operation among their inputs: an operation that the snapshot before holds as `Dispatched` or `Unknown`
with no receipt and that the later one stores in another state." Every other sentence of that entry stands, the
conditions on the operation's owner, on its outcome, on its fields and on the destination's log among them.

## The rule

The exemption holds for a difference where exactly one key is an operation's key, each other key names a new trace
entry whose `task` is that operation's task and whose `inputs` hold that operation's key, and the operation meets
every condition the exemption asked of it before. A new trace entry is one that the snapshot before the difference
lacks and the snapshot after it holds. The rule reads of an entry its key's presence in the two snapshots, its
`task` and whether its `inputs` hold the operation's key; it reads no kind label, no cause and no outcome. The count
of entries set aside has no bound. An exempt difference counts no premise, as before, and `i6_c` keeps its
signature, its premise count and its clause ids.

## The reason

Invariant 11 asks, among its facts, that each receipt and each error has a trace entry with a complete path to the
event that started its task (#189). The kernel's verbs will therefore put the entries of an outcome in the commit
that stores the outcome, so that no state holds a receipt or an error without its entry. By the writer rules W5 and
W6 of `TraceEntry`, those entries carry the operation's task and name the operation in `inputs`. That commit's
difference will hold the operation and one or two new trace entries, so under the earlier rule the exemption would
no longer apply, and a holder that marked a send before a cancel or a takeover and stores the outcome after it
would be judged against the fence. A writer that puts an outcome's entry in a commit of its own keeps the
difference at one record, and it leaves a state with a receipt or an error and no entry between its two commits,
which invariant 11 forbids. A change of the judge stands apart from the change it judges, so this rule lands ahead
of the ticket that makes the verbs write those entries, and the first tree that holds both the rig's cases and that
writer judges them by this rule.

## What the rule does not admit

Each of these leaves the commit judged against the fence, as before: a trace entry put again; a trace entry that
the later snapshot lacks; a new trace entry of another task, also one that names the operation; a new trace entry
of the operation's task whose `inputs` lack the operation's key, such as one that names another operation or none;
a changed record of any other kind; a second operation.

## What it widens

The entries set aside take the form that W5 and W6 give the entries of a receipt and an error: new entries of the
operation's task that name the operation among their inputs. The rule reads no kind label, no cause and no
outcome, so it sets aside every new entry of that form beside a late outcome, and a clean `i6_c` tally shows
nothing on invariant 11. Such an entry may name further keys, another operation's key among them; a change to that
other operation's record stays judged, since the difference then holds a second operation. A rule on the task
alone would also set aside an entry for another operation of the task, and a rule that set aside every new trace
entry whatever its task would let a holder behind a lost fence store an entry for another task beside a late
outcome unseen. The rule still widens what the oracle exempts: a holder behind a lost fence may store new trace
entries that name its operation beside a late outcome, and `i6_c` no longer reports them.
