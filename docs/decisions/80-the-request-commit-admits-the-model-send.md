# The request commit admits the model send
Area: Kernel verbs

This replaces the read-authority and send-admission rules of
`80-model-call-is-the-one-path-to-a-model-reserved-before-and-se.md`. A delegated read requires
all grants to hold together. To establish that snapshot, the host reads the task and the scope
chain, then checks that every row read before the final scope still has its observed version.
It validates the snapshot before reading the prompt parts. The number of authority reads depends
on the depth of delegation, not the number of prompt parts.

The spend reservation holds budget. The input and request commits each require the lease token
and the exact task and scope versions from the snapshot. The successful request commit admits one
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
