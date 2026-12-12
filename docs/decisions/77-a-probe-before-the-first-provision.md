# A probe before the first provision
Area: Ports

This clarifies "The sandbox runs jobs on compute instances and declares recovery". For a never-issued handle,
Tod follows #77's probe table. It supersedes the sentence in that ticket limiting `Gone` to `Live` transitions
to jobs. A caller can construct `Instance::new(1)` before the first provision. Its workspace and cache are
absent then and live after provision, even without a job. Treating the first `Gone` as permanent would make a
later probe contradict the backend's live set. A handle of an issued instance that ended never reads `Live`
again because the backend never reuses it. A probe still returns `Unknown` while the authority is out of reach.
