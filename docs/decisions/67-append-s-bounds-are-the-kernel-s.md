# `append`'s bounds are the kernel's
Area: Intake spool

An arrival's payload is at most 1,048,576 bytes, the core's body bound, and it names at most 65,280 subjects,
the spool's fixed limit, which at 16 bytes a subject leaves 4,096 bytes of an event's stored body for its other
fields. `append` refuses anything past either bound, so it accepts nothing the kernel cannot commit, and no
accepted delivery blocks every later `intake` of its source. `read` answers a stored row past either bound as
damage.
