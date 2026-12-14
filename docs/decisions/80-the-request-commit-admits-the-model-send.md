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
