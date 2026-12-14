# Ports gains model_access with its first caller
Area: Ports

This entry adds to "The wiring is three types" (the file `7-the-wiring-is-three-types.md`), whose rule is that a
provisional port takes a field of `Ports` when a verb first calls it, and to "Six ports are called at M0 and
thirteen are provisional". `Kernel::model_call` is the first caller of `ModelAccess`, so `Ports` gains
`pub model_access: Arc<dyn ModelAccess>` and the called ports are seven.

- `InMemoryPorts::new(seed)` builds `InMemoryModelAccess::new(seed)` and draws nothing from a worker's entropy
  stream, so no id a seed mints moves. `worker()` shares the adapter as it shares the blob store, so a second
  kernel handle's calls reach the same log and the same history of spent ids. `model_access()` gives the shared
  adapter as an `Arc`, so a case's hook holds a weak handle to it: the adapter owns the hook `on_call` installs,
  so a strong clone inside that hook keeps the adapter and its log alive until the hook is replaced.
- The binary's `main` and the `Ports` value of `no_command_calls_an_unused_port` take the stand-in's default
  value, and the command test counts no call on it: no command calls a model.
- The simulation rig's `slot_ports` passes the adapter as the core's ports hold it, behind no gate: no scenario of
  the rig calls a model, and the rig's interposition at the six other ports stays as the entry "The rig
  interposes at the six called ports" states. The rig's grant, crash and dead-call guarantees cover those six
  ports alone; the first scenario that calls a model adds the model port's methods to the gate and a gated wrapper
  in the same change.
- The texts that count the called ports say seven: the header of `Ports`, the kernel's `kernel_over` and the
  header of the port's own file, which no longer calls the port provisional.
