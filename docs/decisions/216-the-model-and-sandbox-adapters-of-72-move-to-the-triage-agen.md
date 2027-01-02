# The model and sandbox adapters of #72 move to the triage agent's cycle
Area: Service

#72 plans adapters for the model and the sandbox. The service of this increment wires the core's in-memory
stand-ins for the model, the sandbox and compute, which no run of the fixed peer calls, so those adapters move to
the triage agent's cycle, the first cycle whose runs make model and tool calls. The fields of `Ports` for them
stay filled with the in-memory stand-ins until then.
