# Four fields beyond the build plan's table
Area: Records

Four fields stand beyond the build plan's table, each read from the record by a verb or an invariant, so that a
successor works from the record alone: `Task.lease_expires_at`, the store's time after which another worker may
claim (I6); `Event.task`, the binding of an event to its task (I1); `Event.correlation_id`, by which a wait finds
a completion that arrived before it registered (I3); and `Operation.destination`, from which a successor
reconciles an operation without the request that made it (I2, I4). No other field is added.
