# `KernelError` gains `Refused` for a call the sandbox refuses
Area: Kernel verbs

Beside "Six asserted refusals and `NotBuilt`", `KernelError` gains the unit variant `Refused`: the sandbox refused
the call, or would refuse its command. Its text is "the sandbox refused the call or would refuse
its command". `run_tool` returns it for an
input that is empty or whose byte 0 is not `COMMAND_V1`, and for a submit the sandbox answers `Refused`, after the
cancel of the call's wait. `job_log` returns it where the sandbox's `log` answers `Refused`, a job the sandbox
does not hold or an offset past the log's end, and answers every other kind of a failed `log` as `Unavailable`.
The variant stays apart from `IllegalTransition` and `Unavailable`, so a run tells a command it should change from
a state that refuses the call and from a port that was not reached. `NotBuilt` stays, with no verb that returns
it. The relay's map of each kernel error, which unit U7 writes, answers `Refused` as the refusal invalid.
