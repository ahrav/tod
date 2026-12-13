# A job read has two forms, and its log is cut to one frame
Area: Worker loop

This adds to the entry on the relay's map of requests (unit U7). `RunRequest::JobRead` with `max` 0 asks the job's presence: the relay calls `jobs(task)` and answers `RunReply::Presence` with that job's probe, or the refusal invalid where the list holds no such job, as for a job whose wait has settled. Every other `max` asks the log: the relay cuts it to `run::MAX_FRAME_BODY_LEN` less a margin of 16 bytes and calls `job_log`. Before either, the relay loads the job's wait as its other ownership loads do, so a wait stored with another task is answered wrong task and a failed load busy, each with nothing called. The wait rule refuses no job read.

The reason for the two forms: no request of unit U1 changes, and a read stays one host call. The reason for the cut: a log read that passes one frame would be refused by the adapter's `answer`, which ends the run. The arm keeps the wait's load and the presence answer apart from the log call and the reply's construction, so a later rendering of the log's bytes replaces the latter alone.
