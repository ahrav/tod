# The waking pass mints a run id and stores the run's checkpoint
Area: Worker loop

This adds to unit U7's entry on the waking pass. Behind `reconcile_task`, `wake_context` and the mint of the submit's correlation id, and before `submit`, the worker mints a `RunId` once a wake, calls `jobs(task)`, and calls `begin_run` with the lease, that id and the pair of each job's correlation id and presence. The worker keeps the id for the run and passes it to every `model_call`. An error of any of the three ends the wake with no run, as an error of `reconcile_task` does. `begin_run` runs for a worker with no model policy too.

The reason: a model call needs the run's stored checkpoint, and the run's context is rebuilt from the record (decision 14 of #72). The mint is one more entropy draw in the waking pass, so no case pins a minted id. `Worker::with_model` sets the model policy and the wait budget together, and a worker built without it holds no policy and answers every model call as invalid, calling nothing. `EndCause` gains `ModelStop` and `ModelRefused`.
