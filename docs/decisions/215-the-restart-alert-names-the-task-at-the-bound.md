# The restart alert names the task at the bound
Area: Records

`AlertKind` gains its fifth kind, `RestartBound`, with the code 5 and the text `tod alert v1: restart bound`.
`Alert::RestartBound { task, onset, token }` is about a task: its subject is `Key::Task(task)`, its onset is the
task's creation time, and `token` is the task's fencing token at the refusal, the token of its last grant. Its
note id is `NoteId::mint(onset, draw)`, where the draw hashes, in the frame of the other kinds, the version byte,
the code, the task's key and the token in 8 little-endian bytes, so a later stand of the task, at another token,
has another id. The onset is no refusal's time, so every refusal of one stand derives one id. The note stands in
the task's scope and compartment, with the hash of the kind's text as its body and the task's key as its one
source, the text's blob stored first. The core's unit case `a_restart_alert_s_frame_is_the_written_bytes` pins the
code, the text and the frame's bytes, and `the_four_kinds_keep_their_codes_and_texts` lists the fifth kind. The
code 5 stands apart from the call note codes 16 and 17, which `the_call_codes_stand_apart_from_the_alert_codes`
checks over every kind.

The binary renders the alert as `alert kind=restarts subject=<task id> onset_ms=<the task's creation time>
recorded=yes|no`, with `recorded` `yes` where the read's lookup finds the stand's note, which the first note commit
of the stand that applies writes.

`Task` gains `grants_since_step: u32`, its count of grants since its last committed step, whose writers
`215-claim-refuses-a-task-at-the-restart-bound.md` names. Its place in the stored form is
`215-task-s-count-of-grants-joins-its-level-1-shape.md`.
