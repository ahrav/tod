# Either worker entry point requires pause enforcement
Area: Worker loop

This replaces the last sentence of `82-a-pause-stops-no-worker-in-this-increment.md`. The blocking condition in
#72 (Out of Scope, OQ2) has two independent triggers: the first binary command that runs a worker, even with a
scripted peer, or the first wiring of a real agent, even without a command. A real agent is any run whose requests
are chosen by model output, including a native runner loop. Before either can land, a pause must stop worker claims
and the run's model and tool calls. C3 holds S10 only while neither entry point exists.

Until then the pause still blocks task creation by `bind` and each new dispatch mark on a paused chain. A mark
committed before the pause can still deliver; claims and the worker's relay continue as in the original decision.
