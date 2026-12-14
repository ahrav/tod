# A model call's input guards only the newest absent output
Area: Kernel verbs

This replaces one clause of `80-model-call-is-the-one-path-to-a-model-reserved-before-and-se.md`, the clause "A late output and the next input exclude each other" in its first half: that the input commit of a turn checks that each output its request leaves out is still absent. Every other clause of that entry stands, the output commit's check that the next position's input is still absent among them.

The input commit now checks the absence of one output alone, the newest position's. The history walk reads each position's input, then its output; where the previous position's output was absent and this position's input stands, the walk reads that output again, and where it is now present the call answers `Contended` and sends nothing. Once an input stands, its predecessor's output can no longer commit, since the output commit checks that input absent, so the second read is that output's final state and the output needs no guard. The newest position's output has no successor input yet, so the input commit keeps its guard and a late output and the new input still exclude each other, the first to commit standing.

The reason: a store commit holds at most `TRANSACTION_BOUND` (64) checks and puts, and with a guard for every absent output a run whose 64 calls ended in a fault had every later model call refused. The rule rests on the output writer's check of its successor input, which every write of the model path makes; it makes no promise about a trace row put by another writer.
