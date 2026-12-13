# `KernelError` gains `Refused` for a call the sandbox refuses
Area: Kernel verbs

Beside "Six asserted refusals and `NotBuilt`", `KernelError` gains the unit variant `Refused`: the sandbox refused
the call, or would refuse its command. Its text is "the sandbox refused the call or would refuse
its command". `run_tool` returns it for an
input that is empty or whose byte 0 is not `COMMAND_V1`, and for a submit the sandbox answers `Refused`, after the
cancel of the call's wait. `job_log` returns it where the sandbox's `log` answers `Refused`, a job the sandbox
does not hold or an offset past the log's end, and answers every other kind of a failed `log` as `Unavailable`.
`Refused` is a definite refusal and names no cause. Before `run_tool`'s commit it answers the input's encoding,
and the store holds nothing of the call. After the commit it answers a submit the sandbox refused, which also
covers an instance that ended or was released between the choice of the instance and the submit; the call's wait
is then `Cancelled` where its task is still `Running`, and the command may be called again as a new call. From
`job_log` it answers a job the sandbox holds no log of, because no submit was accepted or its instance ended, or a
`from` past the log's end, which a later read can pass once the log grows. The variant stays apart from
`IllegalTransition`, a state that refuses the call, and from `Unavailable`, a port that was not reached. `NotBuilt` stays, with no verb that returns
it. The relay's map of each kernel error, which unit U7 writes, answers `Refused` as the refusal invalid.
