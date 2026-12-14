# Store late answers outside prompt history
Area: Kernel verbs

This replaces the late-output refusal in `80-model-call-is-the-one-path-to-a-model-reserved-before-and-se.md`
and extends the labels in `80-two-run-labels-and-a-run-s-derived-entry-id.md`. Once the next input commits,
adding the preceding answer to history would change a prefix the next turn already chose. Refusing that answer
also loses the trace of what the model returned, even though the turn settles its cost.

When the next input wins the output guard, the kernel records the answer under `late-output` at the original
turn's position. The write requires the ordinary output key, the fault key and the late-output key of that
position to be absent, and only a conflict on the next input's key leads to it. The entry
holds the answer bytes, cost and serving model in the same context as an ordinary output. A reader can recover
it by derived id. Ordinary history looks up `output` for each preceding answer. Where an output stands, the
walk of the history also reads that position's fault id and its late-output id, and a pair that the walk reads,
an output beside either, is `Contended` ahead of the quote, as
`80-model-call-is-the-one-path-to-a-model-reserved-before-and-se.md` states. A row put at one of those ids
behind the walk's reads is met by the walk of a later turn. Where no output stands, history
reads neither id, so a lone late output costs it no read and the run goes on.

A successful late write returns the answer. A taken output, fault or late-output key or a failed write still
returns a trace error.
The turn sends once and attempts settlement once, including when the late write fails.
