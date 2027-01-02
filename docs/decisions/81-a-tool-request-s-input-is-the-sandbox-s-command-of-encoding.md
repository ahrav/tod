# A tool request's input is the sandbox's command, of encoding version 1
Area: Kernel verbs

This entry closes the open sentence of "The verbs' types are plain values in `tod_core::verbs`" that left the
encoding of a `ToolRequest` to the package that builds `run_tool`. `ToolRequest.input` is the sandbox's command,
as `Sandbox::submit` takes it: byte 0 is the encoding's version, `COMMAND_V1`, which is 1, and the bytes after it
are the sandbox adapter's. `run_tool` refuses an input that is empty or whose byte 0 is not 1 with
`KernelError::Refused`, before it reads the store's clock, and stores nothing. The kernel reads byte 0 alone: the
whole input goes into the blob store of the task's compartment, the call note holds its hash, and the sandbox
receives it as the run supplied it. A later version of the encoding takes a new value of byte 0 and a new entry.
