# Model handoffs check the task and scope versions together
Area: Worker loop

This replaces the send check in `84-a-model-call-checks-the-read-grant-before-it-sends.md` and the five-commit sequence in `80-model-call-is-the-one-path-to-a-model-reserved-before-and-se.md`. Individual version reads can observe the task and its ancestors at different times. A guard-only record-store transaction checks the task version, lease token and all scope versions together. Its success admits the external call; the store and the external service do not share a transaction. A scope chain too deep to fit the transaction is refused before reserving spend.

An answered turn reserves spend, commits the input and request under the task fence, admits the send after rebuilding the stored request, records the output, settles spend, and admits release of the answer. Recording the late outcome and accounting for its cost do not require the old worker to retain read authority. If reply admission fails, no model bytes reach the peer. An answer that exceeds the child frame limit remains intact in the trace; the relay returns `Invalid` instead of sending a truncated answer.
