# The request commit admits the model send
Area: Kernel verbs

This replaces the read-authority and send-admission rules of
`80-model-call-is-the-one-path-to-a-model-reserved-before-and-se.md`. A delegated read requires
all grants to hold together. To establish that snapshot, the host reads the task and the scope
chain, then checks that every row read before the final scope still has its observed version.
It validates the snapshot before reading the prompt parts. The number of authority reads depends
on the depth of delegation, not the number of prompt parts.

The spend reservation holds budget. The input and request commits each require the lease token
and the task and scope versions of the snapshot they rest on, which a renewal inside the turn
replaces as stated below. The successful request commit admits one
send. Replacement or revocation before that commit prevents admission; replacement or revocation
after it does not recall the admitted send. Rebuilding and verifying the recorded prompt can
still prevent that send. These guards use the existing commits, so a completed turn takes five
commits. Settlement remains independent of the lease so an admitted turn can account for its cost.

**The chain's depth.** A turn's largest commit is the input commit: the fence, the task's check, one check
for each scope of the chain, at most five absence checks (the previous position's output and the four siblings
of its own position) and the put. Right behind the snapshot and ahead of the quote, `model_call` compares that
worst case with the store's `TRANSACTION_BOUND` of 64 and answers `TooLarge` where it would pass the bound, with
nothing quoted, minted, reserved or written. A chain of 56 scopes is the deepest that takes a model turn. The
comparison uses the worst case whatever the run's history holds, so a run's first turn and a turn behind a
fault get the same answer. `begin_run` makes no such commit and stores a checkpoint under a deeper chain.

**A lost lease.** Where the store's fence refuses the input commit or the request commit, the lease was lost
before the send. The turn settles its hold at nothing, sends nothing and answers `LeaseLost`, or
`TaskCancelled` where a fresh read finds the task cancelled, as `renew` answers. The port refusal with an empty
detail stays the answer of a write refused behind the send, so a host tells a lost lease with nothing sent from
a sent turn whose entry was refused. The trace's public methods commit under no fence and keep their refusals.

**A renewal inside a turn.** `renew` puts the task row again under the same token, so each renewal moves the
row's version. By decision 57 a verb whose rows changed under it plans again from fresh reads, and `ATTEMPTS`
(8) bounds the plans of one transaction. The model path follows that rule at three points. Where the snapshot's
recheck finds the task row alone moved, the path reads the lease again and takes the snapshot again, for
`ATTEMPTS` snapshots at most. Where the input commit or the request commit meets a conflict on the task's key,
the path reads the lease again, requires the row's scope and compartment to be the ones the quote and the hold
used, takes the snapshot again, which judges the chain's read authority and its depth again, requires the fresh
snapshot's scope checks (every guard behind the fence and the task's check) to equal those of the snapshot it
replaces, and makes that one commit again under the fresh task version and the kept scope versions of that
snapshot with the same absence checks, for `ATTEMPTS` commits of each entry at most. The retried commit keeps
the turn's position, hold and correlation id, and the entry's blob is put once.
On the fresh read a stale token answers as the lease read answers it, a task found in another scope or
compartment is `Contended`, a revoked read is `Denied(Read)`, a chain found past the depth of 56 scopes is
`TooLarge`, and past the bound of `ATTEMPTS` the turn is `Contended`; each settles the hold at nothing and sends
nothing. A moved scope row is `Contended` with no further plan. A renewal
changes no answer to a moved scope row into a send: beside a renewal the fresh snapshot's scope checks differ
from the kept ones, so the turn is `Contended` as it is for the moved row alone, or `Denied(Read)` where the
fresh snapshot finds the read revoked, or `TooLarge` where it finds the chain past the depth: the fresh snapshot
judges the read and the depth ahead of the comparison of the scope checks, so a chain of 56 scopes that gains a
readable parent inside the turn is `TooLarge` beside a renewal and `Contended` with no renewal. The repeat path
of `begin_run` takes its snapshot the same way.
